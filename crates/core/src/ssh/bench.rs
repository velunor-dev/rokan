//! Admit two links before starting so cancellation never reuses a partially read status frame, even across a vault lock. Never retry
//! a start or a status request: a lost reply may already have started work or consumed a result.

use std::sync::Arc;

use rokan_bench::{Outcome, Progress, Spec, decode_outcome, decode_progress};
use rokan_collect::Request;
use rokan_collect::agent::BenchSpec;
use tokio::time::timeout;

use super::agent::Link;
use super::collect::{DEADLINE, on_runtime};
use super::{ConnectionManager, Line, ManageFault, ManagerError};

#[derive(Debug, Clone, PartialEq)]
pub enum BenchState {
    Idle,
    Running(Progress),
    Done(Box<Outcome>),
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BenchFault {
    NoAgent,
    Outdated,
    Busy,
    Link(String),
}

impl From<ManagerError> for BenchFault {
    fn from(error: ManagerError) -> Self {
        Self::Link(error.to_string())
    }
}

impl From<ManageFault> for BenchFault {
    fn from(error: ManageFault) -> Self {
        match error {
            ManageFault::Busy => Self::Busy,
            ManageFault::NeedsUpdate | ManageFault::AppOutdated => Self::Outdated,
            _ => Self::Link("unavailable".into()),
        }
    }
}

fn state(body: &[u8]) -> Option<BenchState> {
    let text = std::str::from_utf8(body).ok()?;
    let (name, rest) = text.split_once('\n').unwrap_or((text, ""));
    match name {
        "idle" if rest.is_empty() => Some(BenchState::Idle),
        "cancelled" if rest.is_empty() => Some(BenchState::Cancelled),
        "running" => decode_progress(rest).map(BenchState::Running),
        "done" => decode_outcome(rest).map(Box::new).map(BenchState::Done),
        _ => {
            let word = name.strip_prefix("failed ")?;
            (rest.is_empty() && (1..=16).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase())).then(|| BenchState::Failed(word.into()))
        }
    }
}

pub struct BenchRun {
    id: u64,
    poll: Link,
    cancel: Link,
}

impl BenchRun {
    pub async fn status(&mut self) -> Result<BenchState, BenchFault> {
        status(&mut self.poll, self.id).await
    }

    pub async fn cancel(&mut self) -> Result<(), BenchFault> {
        cancel(&mut self.cancel, self.id).await
    }
}

fn invalid() -> BenchFault {
    BenchFault::Link("invalid".into())
}

async fn ask(link: &mut Link, request: Request) -> Result<Vec<u8>, BenchFault> {
    link.ask(request, DEADLINE)
        .await
        .map_err(|_| BenchFault::Link("closed".into()))?
        .map_err(|word| if word == "busy" { BenchFault::Busy } else { BenchFault::Link(word) })
}

async fn start(link: &mut Link, spec: Spec) -> Result<u64, BenchFault> {
    let spec = BenchSpec {
        items: spec.items.into_iter().map(rokan_bench::Item::name).collect(),
        dir: spec.dir,
    };
    let body = ask(link, Request::Bench(spec.encode().ok_or_else(invalid)?)).await?;
    std::str::from_utf8(&body).ok().and_then(|s| s.parse().ok()).ok_or_else(invalid)
}

async fn status(link: &mut Link, id: u64) -> Result<BenchState, BenchFault> {
    state(&ask(link, Request::BenchStatus(id)).await?).ok_or_else(invalid)
}

async fn cancel(link: &mut Link, id: u64) -> Result<(), BenchFault> {
    if ask(link, Request::BenchCancel(id)).await?.is_empty() {
        Ok(())
    } else {
        Err(invalid())
    }
}

impl ConnectionManager {
    pub async fn bench_start(self: &Arc<Self>, line: Line, spec: Spec) -> Result<u64, BenchFault> {
        start(&mut self.bench_link(line).await?, spec).await
    }

    pub async fn bench_run(self: &Arc<Self>, line: Line, spec: Spec) -> Result<BenchRun, BenchFault> {
        let cancel = self.bench_link(line).await?;
        let mut poll = self.bench_link(line).await?;
        let id = start(&mut poll, spec).await?;
        Ok(BenchRun { id, poll, cancel })
    }

    pub async fn bench_status(self: &Arc<Self>, line: Line, id: u64) -> Result<BenchState, BenchFault> {
        status(&mut self.bench_link(line).await?, id).await
    }

    pub async fn bench_cancel(self: &Arc<Self>, line: Line, id: u64) -> Result<(), BenchFault> {
        cancel(&mut self.bench_link(line).await?, id).await
    }

    async fn bench_link(self: &Arc<Self>, line: Line) -> Result<Link, BenchFault> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            timeout(DEADLINE, async {
                let entry = manager.held(line).await?;
                let link = Link::if_present(&entry).await?.ok_or(BenchFault::NoAgent)?;
                manager.held(line).await?;
                Ok(link)
            })
            .await
            .map_err(|_| BenchFault::Link("timeout".into()))?
        })
        .await
    }
}
