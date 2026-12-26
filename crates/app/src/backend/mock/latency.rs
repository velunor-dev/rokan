//! The latency targets of each host as its agent keeps them, with the three requests. `edit_latency` changes them
//! as another computer would. The clock of a server is the clock of the test moved by `skew`. Conflicts and unknown
//! IDs are refused as the agent does it; of its checks of a list only those for the count and for duplicates exist.
//! The app polls these requests by itself, so they are counted apart from the other calls of `manage`.

use super::MockBackend;
use super::manage::data;
use crate::latency::canonical;
use rokan_core::collect::latency::{LATENCY_TARGETS, LatencyHistory, LatencyLayer, LatencyPoint, LatencyRow, LatencyState, LatencyTarget};
use rokan_core::collect::manage::{ManageError, ManageRequest};
use rokan_core::ssh::ManageFault;
use uuid::Uuid;

#[derive(Default)]
pub struct MockLatency {
    pub revision: u64,
    pub skew: i64,
    pub epoch: u64,
    pub targets: Vec<MockTarget>,
    pub requests: Vec<ManageRequest>,
    pub fault: Option<ManageFault>,
    pub set_fault: Option<ManageFault>,
    pub history_fault: Option<ManageFault>,
    next: u32,
}

#[derive(Clone)]
pub struct MockTarget {
    pub row: LatencyRow,
    pub fine: Vec<LatencyPoint>,
    pub coarse: Vec<LatencyPoint>,
}

impl MockLatency {
    pub fn now(&self) -> u64 {
        (crate::monitor::now() / 1000).saturating_add_signed(self.skew)
    }

    pub fn add(&mut self, target: LatencyTarget) -> &mut MockTarget {
        let target = LatencyTarget {
            address: canonical(&target.address),
            ..target
        };
        self.next += 1;
        self.revision += 1;
        let row = LatencyRow {
            address: target.address.parse().ok(),
            target: LatencyTarget { id: self.next, ..target },
            fault: None,
            last: None,
            recent: Vec::new(),
        };
        self.targets.push(MockTarget {
            row,
            fine: Vec::new(),
            coarse: Vec::new(),
        });
        self.targets.last_mut().unwrap()
    }

    pub(super) fn call(&mut self, request: ManageRequest) -> Result<Result<Vec<u8>, ManageError>, ManageFault> {
        let own = match request {
            ManageRequest::LatencySet { .. } => self.set_fault,
            ManageRequest::LatencyHistory { .. } => self.history_fault,
            _ => None,
        };
        self.requests.push(request.clone());
        if let Some(fault) = self.fault.or(own) {
            return Err(fault);
        }
        Ok(self.reply(request))
    }

    fn reply(&mut self, request: ManageRequest) -> Result<Vec<u8>, ManageError> {
        let now = self.now();
        let since = |points: &[LatencyPoint], after| points.iter().filter(|p| p.at > after && p.at < now).copied().collect::<Vec<_>>();
        match request {
            ManageRequest::LatencyList { after } => {
                let row = |target: &MockTarget| LatencyRow {
                    recent: since(&target.fine, after.max(now - 3600)),
                    ..target.row.clone()
                };
                data(self.state(row))
            }
            ManageRequest::LatencyHistory { id, layer, after } => {
                let target = self.targets.iter().find(|target| target.row.target.id == id).ok_or(ManageError::NotFound)?;
                data(LatencyHistory {
                    now,
                    epoch: self.epoch,
                    points: since(if layer == LatencyLayer::Fine { &target.fine } else { &target.coarse }, after),
                    more: false,
                })
            }
            ManageRequest::LatencySet { revision, mut targets } => {
                for target in &mut targets {
                    target.address = canonical(&target.address);
                }
                if revision != self.revision {
                    return Err(ManageError::Conflict);
                }
                let twice = |(i, a): (usize, &LatencyTarget)| targets[..i].iter().any(|b| a.method == b.method && a.address == b.address);
                if targets.len() > LATENCY_TARGETS || targets.iter().enumerate().any(twice) {
                    return Err(ManageError::Invalid);
                }
                let old = std::mem::take(&mut self.targets);
                for target in targets {
                    let same = |old: &&MockTarget| {
                        old.row.target.id == target.id && old.row.target.address == target.address && old.row.target.method == target.method
                    };
                    if let Some(kept) = old.iter().find(same) {
                        let mut kept = kept.clone();
                        kept.row.target = target;
                        self.targets.push(kept);
                    } else {
                        let id = target.id;
                        let added = self.add(target);
                        if id != 0 {
                            added.row.target.id = id;
                        }
                    }
                }
                self.revision = revision + 1;
                data(self.state(|target| target.row.clone()))
            }
            _ => Err(ManageError::Invalid),
        }
    }

    fn state(&self, row: impl FnMut(&MockTarget) -> LatencyRow) -> LatencyState {
        LatencyState {
            revision: self.revision,
            now: self.now(),
            rows: self.targets.iter().map(row).collect(),
        }
    }
}

impl MockBackend {
    pub fn edit_latency<T>(&self, host: Uuid, edit: impl FnOnce(&mut MockLatency) -> T) -> T {
        edit(self.lock().latencies.entry(host).or_default())
    }
}
