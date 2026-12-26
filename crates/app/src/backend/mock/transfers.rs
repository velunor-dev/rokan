//! Test-driven transfers leave the fake file tree untouched. Allow events after stop to
//! exercise stale attempt handling. Held progress advances on reads, independent of time.

use super::*;
use crate::backend::LeftPart;

pub struct MockTransfer {
    pub request: TransferRequest,
    pub interactive: bool,
    pub(super) events: TransferEvents,
    pub(super) progress: Mutex<TransferProgress>,
    pub(super) held: Mutex<Option<u64>>,
    pub(super) started: AtomicBool,
    pub(super) published: AtomicBool,
    pub(super) stops: Mutex<Vec<bool>>,
}

impl MockTransfer {
    pub fn emit(&self, event: TransferEvent) {
        match &event {
            TransferEvent::Started { .. } => self.started.store(true, Ordering::SeqCst),
            TransferEvent::Finished(Ok(())) => self.published.store(true, Ordering::SeqCst),
            _ => {}
        }
        (self.events)(event);
    }

    pub fn set_progress(&self, moved: u64, total: u64) {
        *self.progress.lock().unwrap_or_else(PoisonError::into_inner) = TransferProgress { moved, total };
    }

    pub fn hold(&self, rate: u64) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(rate);
    }

    pub fn stops(&self) -> Vec<bool> {
        self.stops.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

pub(super) struct TransferHandle {
    pub(super) transfer: Arc<MockTransfer>,
    pub(super) mock: Weak<MockBackend>,
}

impl TransferLink for TransferHandle {
    fn progress(&self) -> TransferProgress {
        let held = *self.transfer.held.lock().unwrap_or_else(PoisonError::into_inner);
        let mut progress = self.transfer.progress.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rate) = held {
            progress.moved = progress.moved.saturating_add(rate).min(progress.total);
        }
        *progress
    }

    fn stop(self: Box<Self>, keep: bool) -> BoxFuture<'static, Option<Box<dyn LeftPart>>> {
        let TransferHandle { transfer, mock } = *self;
        Box::pin(async move {
            if let Some(mock) = mock.upgrade() {
                let _ = mock
                    .call(method::STOP_TRANSFER, Some(format!("{} keep={keep}", method::STOP_TRANSFER)))
                    .run(async { Ok(()) })
                    .await;
            }
            transfer.stops.lock().unwrap_or_else(PoisonError::into_inner).push(keep);
            let left = keep && transfer.started.load(Ordering::SeqCst) && !transfer.published.load(Ordering::SeqCst);
            left.then(|| {
                let request = transfer.request.clone();
                Box::new(MockPart { request, mock }) as Box<dyn LeftPart>
            })
        })
    }
}

struct MockPart {
    request: TransferRequest,
    mock: Weak<MockBackend>,
}

impl LeftPart for MockPart {
    fn discard(self: Box<Self>) -> BoxFuture<'static, ()> {
        let MockPart { request, mock } = *self;
        Box::pin(async move {
            if let Some(mock) = mock.upgrade() {
                let discarded = async {
                    mock.lock().discards.push(request);
                    Ok(())
                };
                let _ = mock.call(method::DISCARD_PART, None).run(discarded).await;
            }
        })
    }
}

impl MockBackend {
    pub fn transfer_links(&self) -> Vec<Arc<MockTransfer>> {
        self.lock().transfer_links.clone()
    }

    pub fn discards(&self) -> Vec<TransferRequest> {
        self.lock().discards.clone()
    }

    pub fn transfer_limit(&self) -> u64 {
        self.lock().transfer_limit
    }
}
