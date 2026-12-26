//! Shared transfer bandwidth budget. Reserve downloads before writing, but charge
//! uploads only after reading because the returned length is unknown. Uploads can
//! lead by one read each and SFTP can prefetch a pipeline of download blocks.
//! Idle time earns no credit. Changing the rate cannot shorten a wait already begun.
//! shortcut: the budget is process-wide, which is what one app needs; make it per manager if one
//! process ever runs managers that need their own limits.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Sleep, sleep};

pub(super) struct RateLimit(Mutex<Budget>);

struct Budget {
    rate: u64,
    next: Option<Instant>,
}

pub(super) struct Throttled<'a, T> {
    inner: T,
    limit: &'a RateLimit,
    wait: Option<Pin<Box<Sleep>>>,
    paid: Option<usize>,
}

pub(super) static TRANSFERS: RateLimit = RateLimit::new();

pub fn limit_transfers(bytes_per_second: u64) {
    TRANSFERS.set(bytes_per_second);
}

impl RateLimit {
    const fn new() -> RateLimit {
        RateLimit(Mutex::new(Budget { rate: 0, next: None }))
    }

    fn set(&self, rate: u64) {
        *self.0.lock().unwrap() = Budget { rate, next: None };
    }

    fn charge(&self, bytes: u64) -> Duration {
        let mut budget = self.0.lock().unwrap();
        if budget.rate == 0 {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let next = budget.next.map_or(now, |next| next.max(now)) + Duration::from_secs_f64(bytes as f64 / budget.rate as f64);
        budget.next = Some(next);
        next - now
    }
}

impl<'a, T> Throttled<'a, T> {
    pub(super) fn new(inner: T, limit: &'a RateLimit) -> Self {
        Throttled {
            inner,
            limit,
            wait: None,
            paid: None,
        }
    }

    fn pay(&mut self, cx: &mut Context<'_>, bytes: usize) -> Poll<usize> {
        let paid = *self.paid.get_or_insert_with(|| {
            let delay = self.limit.charge(bytes as u64);
            if !delay.is_zero() {
                self.wait = Some(Box::pin(sleep(delay)));
            }
            bytes
        });
        if let Some(wait) = &mut self.wait {
            ready!(wait.as_mut().poll(cx));
            self.wait = None;
        }
        Poll::Ready(paid)
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Throttled<'_, T> {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.pay(cx, 0));
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        this.limit.charge((buf.filled().len() - before) as u64);
        this.paid = None;
        Poll::Ready(Ok(()))
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Throttled<'_, T> {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let paid = ready!(this.pay(cx, data.len()));
        let written = ready!(Pin::new(&mut this.inner).poll_write(cx, &data[..paid.min(data.len())]))?;
        this.paid = Some(paid - written).filter(|left| *left > 0);
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, repeat, sink};

    const MB: u64 = 1024 * 1024;

    async fn read(limit: &RateLimit, bytes: u64) {
        let mut from = Throttled::new(repeat(0).take(bytes), limit);
        tokio::io::copy(&mut from, &mut sink()).await.unwrap();
    }

    async fn write(limit: &RateLimit, bytes: usize) {
        let mut to = Throttled::new(sink(), limit);
        for _ in 0..bytes / 32768 {
            to.write_all(&[0; 32768]).await.unwrap();
        }
    }

    fn near(elapsed: Duration, seconds: f64) -> bool {
        (elapsed.as_secs_f64() - seconds).abs() < 0.1
    }

    #[tokio::test(start_paused = true)]
    async fn reads_and_writes_follow_rate_changes() {
        let limit = RateLimit::new();
        let start = Instant::now();
        read(&limit, 8 * MB).await;
        write(&limit, 8 * MB as usize).await;
        assert_eq!(start.elapsed(), Duration::ZERO);

        limit.set(MB);
        let start = Instant::now();
        read(&limit, 3 * MB).await;
        let elapsed = start.elapsed();
        assert!(near(elapsed, 3.0), "{elapsed:?}");
        let start = Instant::now();
        write(&limit, 2 * MB as usize).await;
        let elapsed = start.elapsed();
        assert!(near(elapsed, 2.0), "{elapsed:?}");

        let start = Instant::now();
        read(&limit, MB).await;
        limit.set(0);
        read(&limit, 64 * MB).await;
        let elapsed = start.elapsed();
        assert!(near(elapsed, 1.0), "{elapsed:?}");
        limit.set(4 * MB);
        let start = Instant::now();
        read(&limit, 8 * MB).await;
        let elapsed = start.elapsed();
        assert!(near(elapsed, 2.0), "{elapsed:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_transfers_and_small_writes_share_the_budget() {
        let limit = RateLimit::new();
        limit.set(2 * MB);
        let start = Instant::now();
        tokio::join!(read(&limit, 3 * MB), write(&limit, 3 * MB as usize), read(&limit, 2 * MB));
        let elapsed = start.elapsed();
        assert!(near(elapsed, 4.0), "{elapsed:?}");

        limit.set(MB);
        let start = Instant::now();
        for _ in 0..16 {
            write(&limit, 32768).await;
        }
        tokio::join!(write(&limit, 32768), write(&limit, 32768), write(&limit, 32768), write(&limit, 32768));
        let elapsed = start.elapsed();
        assert!(near(elapsed, 0.625), "{elapsed:?}");
    }
}
