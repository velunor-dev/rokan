//! Remote forwarding on a Transport. Match by port alone because servers report bind addresses
//! in different forms. Cancel with the original bind and effective port, including on
//! collisions.
//!
//! Activate fixed ports before requesting them to queue early opens. Dynamic ports cannot admit
//! until a valid answer is registered. Deliver only after success and outside russh's session
//! loop. Each queued channel holds its own registration. Withdrawal stops new admissions
//! without revoking channels already handed out.
//!
//! On timeout cancel fixed ports immediately. For port zero wait for the assigned port or disconnect.
//! A refused or timed-out cancel reserves the port until disconnect because a surviving listener could reach a new rule.
//!
//! shortcut: a caller that leaves between the task's check that it is still waiting and the
//! handoff makes the task drop the finished `RemoteForward`, which withdraws and cancels it like
//! any dropped forward, but a channel queued by then can still reach `accept`; start delivering
//! only when the caller takes the grant once admission, delivery and withdrawal share one ordering
//! point.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::ChannelOpenFailure;
use russh::client;
use tokio::sync::mpsc::{self, OwnedPermit};
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;

use crate::channel::{ChannelError, ChannelOwner, Owners, Registration};
use crate::handler::ClientHandler;
use crate::stream::StreamChannel;
use crate::transport::{Disconnect, Transport};

const QUEUE: usize = 64;

pub struct Forwarded {
    pub stream: StreamChannel,
    pub originator: (String, u32),
}

type Done = oneshot::Sender<Result<(), ChannelError>>;

pub struct RemoteForward {
    port: u16,
    forwards: Forwards,
    stop: Option<oneshot::Sender<Done>>,
    _registration: Registration,
}

impl RemoteForward {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub async fn cancel(mut self) -> Result<(), ChannelError> {
        self.forwards.withdraw(self.port);
        let (done, result) = oneshot::channel();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(done);
        }
        result.await.unwrap_or(Err(ChannelError::TransportLost))
    }
}

impl Drop for RemoteForward {
    fn drop(&mut self) {
        if self.stop.is_some() {
            self.forwards.withdraw(self.port);
        }
    }
}

enum Slot {
    Pending,
    Active { owner: ChannelOwner, deliver: mpsc::Sender<Forwarded> },
}

#[derive(Clone, Default)]
pub(crate) struct Forwards {
    pub(crate) owners: Arc<Owners>,
    ports: Arc<Mutex<HashMap<u16, Slot>>>,
}

impl Forwards {
    pub(crate) fn admit(&self, port: u32) -> Result<(OwnedPermit<Forwarded>, Registration), ChannelOpenFailure> {
        let ports = self.ports.lock().unwrap();
        let Some(Slot::Active { owner, deliver }) = u16::try_from(port).ok().and_then(|port| ports.get(&port)) else {
            return Err(ChannelOpenFailure::AdministrativelyProhibited);
        };
        let permit = deliver.clone().try_reserve_owned().map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => ChannelOpenFailure::ResourceShortage,
            mpsc::error::TrySendError::Closed(_) => ChannelOpenFailure::AdministrativelyProhibited,
        })?;
        let registration = Registration::new(&self.owners, *owner).ok_or(ChannelOpenFailure::AdministrativelyProhibited)?;
        Ok((permit, registration))
    }

    fn open(&self, port: u16, owner: ChannelOwner, deliver: mpsc::Sender<Forwarded>) -> bool {
        match self.ports.lock().unwrap().entry(port) {
            Entry::Occupied(_) => false,
            Entry::Vacant(slot) => {
                slot.insert(Slot::Active { owner, deliver });
                true
            }
        }
    }

    fn withdraw(&self, port: u16) {
        if let Some(slot) = self.ports.lock().unwrap().get_mut(&port) {
            *slot = Slot::Pending;
        }
    }

    fn remove(&self, port: u16) {
        self.ports.lock().unwrap().remove(&port);
    }

    fn reserve_grant(&self, requested: u16, granted: u32) -> u16 {
        if requested == 0
            && let Ok(port @ 1..) = u16::try_from(granted)
            && let Entry::Vacant(slot) = self.ports.lock().unwrap().entry(port)
        {
            slot.insert(Slot::Pending);
            return port;
        }
        requested
    }

    async fn cancel(&self, port: u16, request: impl Future<Output = Result<(), ChannelError>>) -> Result<(), ChannelError> {
        request.await?;
        self.remove(port);
        Ok(())
    }
}

impl Transport {
    pub async fn forward_remote(
        &self,
        owner: ChannelOwner,
        bind: &str,
        port: u16,
        accept: Box<dyn FnMut(Forwarded) + Send>,
    ) -> Result<RemoteForward, ChannelError> {
        let registration = self.register(owner)?;
        let (deliver, queue) = mpsc::channel(QUEUE);
        if port != 0 && !self.forwards.open(port, owner, deliver.clone()) {
            return Err(ChannelError::Rejected("port already forwarded".to_owned()));
        }
        let handle = self.handle.clone();
        let forwards = self.forwards.clone();
        let bind = bind.to_owned();
        let wait = self.timeouts.handshake;
        let mut transport = self.closed();
        let (reply, answer) = oneshot::channel();
        tokio::spawn(async move {
            let asking = handle.tcpip_forward(bind.clone(), port.into());
            tokio::pin!(asking);
            let granted = match timeout(wait, &mut asking).await {
                Ok(Ok(granted)) => {
                    if port == 0 {
                        granted
                    } else {
                        port.into()
                    }
                }
                Ok(Err(error)) => {
                    let _ = reply.send(Err(match error {
                        russh::Error::RequestDenied => {
                            forwards.remove(port);
                            ChannelError::Rejected("tcpip-forward request rejected".to_owned())
                        }
                        _ => ChannelError::TransportLost,
                    }));
                    return;
                }
                Err(_) => {
                    forwards.withdraw(port);
                    drop((queue, deliver, accept, registration));
                    let _ = reply.send(Err(ChannelError::Timeout));
                    let actual = if port == 0 {
                        tokio::select! {
                            result = asking => match result {
                                Ok(late) => late,
                                Err(_) => return,
                            },
                            _ = transport.wait_for(Option::is_some) => return,
                        }
                    } else {
                        port.into()
                    };
                    let reserved = forwards.reserve_grant(port, actual);
                    let _ = forwards.cancel(reserved, unforward(handle.clone(), bind, actual, wait)).await;
                    return;
                }
            };
            if reply.is_closed() {
                forwards.withdraw(port);
                drop((queue, accept, registration));
                let reserved = forwards.reserve_grant(port, granted);
                let _ = forwards.cancel(reserved, unforward(handle.clone(), bind, granted, wait)).await;
                return;
            }
            let Some(actual) = u16::try_from(granted).ok().filter(|actual| *actual != 0) else {
                drop(registration);
                let _ = reply.send(Err(ChannelError::Rejected("invalid forwarded port".to_owned())));
                let _ = unforward(handle.clone(), bind, granted, wait).await;
                return;
            };
            if port == 0 && !forwards.open(actual, owner, deliver) {
                drop(accept);
                let _ = unforward(handle.clone(), bind, granted, wait).await;
                let _ = reply.send(Err(ChannelError::Rejected("port already forwarded".to_owned())));
                return;
            }
            let (stop, stopped) = oneshot::channel();
            let cancelling = unforward(handle.clone(), bind, actual.into(), wait);
            tokio::spawn(run(queue, stopped, transport, accept, cancelling, forwards.clone(), actual));
            let _ = reply.send(Ok(RemoteForward {
                port: actual,
                forwards,
                stop: Some(stop),
                _registration: registration,
            }));
        });
        answer.await.unwrap_or(Err(ChannelError::TransportLost))
    }
}

async fn unforward(handle: Arc<client::Handle<ClientHandler>>, bind: String, port: u32, wait: Duration) -> Result<(), ChannelError> {
    match timeout(wait, handle.cancel_tcpip_forward(bind, port)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(russh::Error::RequestDenied)) => Err(ChannelError::Rejected("cancel-tcpip-forward request rejected".to_owned())),
        Ok(Err(_)) => Err(ChannelError::TransportLost),
        Err(_) => Err(ChannelError::Timeout),
    }
}

async fn run(
    mut queue: mpsc::Receiver<Forwarded>,
    mut stop: oneshot::Receiver<Done>,
    mut transport: watch::Receiver<Option<Disconnect>>,
    mut accept: Box<dyn FnMut(Forwarded) + Send>,
    unforward: impl Future<Output = Result<(), ChannelError>>,
    forwards: Forwards,
    port: u16,
) {
    let mut open = true;
    let stopped = loop {
        tokio::select! {
            biased;
            stopped = &mut stop => break stopped.ok(),
            _ = transport.wait_for(Option::is_some) => return,
            forwarded = queue.recv(), if open => match forwarded {
                Some(forwarded) => accept(forwarded),
                None => open = false,
            },
        }
    };
    drop(queue);
    drop(accept);
    let result = forwards.cancel(port, unforward).await;
    if let Some(done) = stopped {
        let _ = done.send(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn withdrawn_port_refuses_forwarded_channels() {
        let forwards = Forwards::default();
        let owner = ChannelOwner::Forward(uuid::Uuid::nil());
        let (deliver, _queue) = mpsc::channel(QUEUE);
        assert!(forwards.open(2222, owner, deliver.clone()));
        assert!(forwards.admit(2222).is_ok());
        assert!(!forwards.open(2222, owner, deliver.clone()));
        forwards.withdraw(2222);
        assert_eq!(forwards.admit(2222).err(), Some(ChannelOpenFailure::AdministrativelyProhibited));
        forwards.remove(2222);
        assert!(forwards.open(2222, owner, deliver));
    }
}
