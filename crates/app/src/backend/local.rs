//! UniFFI can poll refresh and signal futures outside Tokio. Use the backend runtime.
use super::{BackendError, BoxFuture, Filesystem, Info, Listing, MonitorError, MonitorLink, Past, Reading, Signal, Signalled, System, Target};
use std::future::ready;
use std::time::Duration;

pub(super) struct LocalLink(pub(super) tokio::runtime::Handle);

impl LocalLink {
    fn collect<T: Send + 'static>(&self, read: impl FnOnce() -> T + Send + 'static) -> BoxFuture<'_, Result<T, MonitorError>> {
        Box::pin(async move { self.0.spawn_blocking(read).await.map_err(|_| MonitorError::Failed(BackendError::Unavailable)) })
    }
}

impl MonitorLink for LocalLink {
    fn slow(&self) -> bool {
        false
    }

    fn current(&self) -> BoxFuture<'_, bool> {
        Box::pin(ready(true))
    }

    fn sample(&self) -> BoxFuture<'_, Result<Reading, MonitorError>> {
        self.collect(rokan_host::reading)
    }

    fn disks(&self) -> BoxFuture<'_, Result<Option<Vec<Filesystem>>, MonitorError>> {
        self.collect(|| Some(rokan_host::filesystems()))
    }

    fn processes(&self) -> BoxFuture<'_, Result<Listing, MonitorError>> {
        self.collect(rokan_host::listing)
    }

    fn signal(&self, target: Target, signal: Signal) -> BoxFuture<'_, Result<Signalled, MonitorError>> {
        self.collect(move || rokan_host::signal(&target, signal))
    }

    fn past(&self) -> BoxFuture<'_, Result<Option<Past>, MonitorError>> {
        Box::pin(ready(Ok(None)))
    }

    fn system(&self) -> BoxFuture<'_, Result<System, MonitorError>> {
        self.collect(rokan_host::system)
    }

    fn info(&self) -> BoxFuture<'_, Result<Info, MonitorError>> {
        self.collect(rokan_host::info)
    }

    fn ping(&self) -> BoxFuture<'_, Result<Duration, MonitorError>> {
        Box::pin(ready(Err(MonitorError::Unsupported)))
    }
}
