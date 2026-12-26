//! Mock pins and forwards. Allow late forward events after stop to exercise run generation
//! checks. Traffic fixtures synthesize channels without opening sockets.

use super::*;
use rokan_core::ssh::ForwardChannel;

pub(crate) struct MockPinLink {
    #[cfg(test)]
    pub(super) stop_gate: Mutex<Option<Gate>>,
    #[cfg(test)]
    pub(super) events: SessionEvents,
    pub(super) reconnects: AtomicU32,
    pub(super) stops: AtomicU32,
}

#[cfg(test)]
impl MockPinLink {
    pub(crate) fn hold_stop(&self) -> Gate {
        let gate = Gate::new(method::STOP_PIN, 1);
        *self.stop_gate.lock().unwrap() = Some(gate.clone());
        gate
    }

    pub(crate) fn emit(&self, event: SessionEvent) {
        (self.events)(event);
    }
    pub(crate) fn reconnects(&self) -> u32 {
        self.reconnects.load(Ordering::SeqCst)
    }
    pub(crate) fn stops(&self) -> u32 {
        self.stops.load(Ordering::SeqCst)
    }
}

impl PinLink for Arc<MockPinLink> {
    fn reconnect_now(&self) {
        self.reconnects.fetch_add(1, Ordering::SeqCst);
    }

    fn stop(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            #[cfg(test)]
            {
                let gate = self.stop_gate.lock().unwrap().take();
                if let Some(gate) = gate {
                    gate.wait().await;
                }
            }
            self.stops.fetch_add(1, Ordering::SeqCst);
        })
    }
}

pub struct MockForwardLink {
    pub forward: Forward,
    pub interactive: bool,
    pub(super) stops: AtomicU32,
    pub(super) stats: Mutex<ForwardStats>,
    pub(super) channels: Mutex<Vec<ForwardChannel>>,
    pub(super) started: SystemTime,
    pub(super) events: SessionEvents,
}

impl MockForwardLink {
    pub fn stops(&self) -> u32 {
        self.stops.load(Ordering::SeqCst)
    }

    pub fn set_stats(&self, stats: ForwardStats) {
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner) = stats;
    }

    pub fn set_channels(&self, channels: Vec<ForwardChannel>) {
        *self.channels.lock().unwrap_or_else(PoisonError::into_inner) = channels;
    }

    pub fn set_traffic(&self, stats: ForwardStats) {
        let share = |bytes: u64| bytes / u64::from(stats.open.max(1));
        self.set_channels(
            (0..stats.open)
                .map(|n| ForwardChannel {
                    client: format!("127.0.0.1:{}", 51000 + n),
                    opened: self.started + Duration::from_secs(n.into()),
                    sent: share(stats.sent),
                    received: share(stats.received),
                })
                .collect(),
        );
        self.set_stats(stats);
    }

    pub fn emit(&self, event: SessionEvent) {
        (self.events)(event);
    }
}

pub(super) struct ForwardHandle {
    pub(super) link: Arc<MockForwardLink>,
    pub(super) mock: Weak<MockBackend>,
}

impl ForwardLink for ForwardHandle {
    fn port(&self) -> u16 {
        self.link.forward.draft.port
    }

    fn stats(&self) -> ForwardStats {
        *self.link.stats.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn channels(&self) -> Vec<ForwardChannel> {
        self.link.channels.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn stop(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            if let Some(mock) = self.mock.upgrade() {
                let _ = mock.call(method::STOP_FORWARD, None).run(async { Ok(()) }).await;
            }
            self.link.stops.fetch_add(1, Ordering::SeqCst);
        })
    }
}

impl MockBackend {
    #[cfg(test)]
    pub(crate) fn pin_links(&self) -> Vec<Arc<MockPinLink>> {
        self.lock().pin_links.clone()
    }

    #[cfg(test)]
    pub(crate) fn after_pin_start(&self, hook: impl FnOnce() + Send + 'static) {
        self.lock().after_pin_start = Some(Box::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn arm_pin_host_key(&self, kind: HostKeyKind) {
        self.lock().armed = Some((kind, MockKnownSource::Rokan));
    }

    #[cfg(test)]
    pub(crate) fn arm_pin_interaction(&self) {
        self.lock().pin_interaction = true;
    }

    #[cfg(test)]
    pub(crate) fn set_incomplete_pin_route(&self, id: Uuid, hop: Uuid) {
        let mut state = self.lock();
        state.connections.iter_mut().find(|p| p.id == id).unwrap().jump = vec![hop];
        state.connections.iter_mut().find(|p| p.id == hop).unwrap().incomplete = vec![Incomplete::MissingUser];
    }

    pub fn forward_links(&self) -> Vec<Arc<MockForwardLink>> {
        self.lock().forward_links.clone()
    }
}
