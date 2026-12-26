//! Every job has its own stream beside the log's, so following one never hides the end of
//! another. A single runtime consumer publishes bounded windows and sticky completion state. A slow
//! consumer sees a gap instead of silently losing lines. Deliver the completed renewal and its own
//! refresh together. Dropping the receiver cancels the transport, including its heartbeat task.
//! Losing a stream says nothing about the job: it stays running and the stream is opened again.
//! A reconnect probes the old order ID before observing the latest one. Only
//! an explicit lookup miss permits switching to an unrelated order. The agent sends that miss as a frame.
//! An order that lost its stream has lost its owner too, so it is only observed from then on.
//! The plugin run has the same stream but no queue: its output is a bounded tail, and its end needs the list of plugins
//! (`plugins.rs`).

use super::*;
use rokan_core::collect::plugins::PluginChunk;
use std::collections::VecDeque;
use tokio::sync::mpsc;

const REOPEN: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stream {
    Log,
    Package,
    Order,
    Renewal,
    Plugin,
}

#[derive(Clone, Debug)]
pub enum FollowUpdate {
    Issue {
        state: IssueState,
        pending: bool,
    },
    Journal {
        page: JournalPage,
    },
    File {
        range: LogRange,
    },
    Renew {
        chunk: RenewChunk,
        refreshed: Option<CertView>,
        refresh_error: Option<ManageFailure>,
    },
    Install {
        chunk: InstallChunk,
    },
    Gap,
    Ended,
    Lost {
        error: ManageFailure,
    },
    Failed {
        error: ManageFailure,
    },
}
impl FollowUpdate {
    fn finished(&self) -> bool {
        match self {
            Self::Issue { .. } => !self.active(),
            Self::Install { chunk } => matches!(chunk, InstallChunk::Idle | InstallChunk::Done { .. }),
            Self::Renew { chunk, .. } => matches!(chunk, RenewChunk::Idle | RenewChunk::Done { .. }),
            Self::Failed { .. } => true,
            _ => false,
        }
    }
    fn droppable(&self) -> bool {
        match self {
            Self::Install { chunk } => matches!(chunk, InstallChunk::Output { .. } | InstallChunk::Slow),
            Self::Renew { chunk, .. } => matches!(chunk, RenewChunk::Output { .. }),
            Self::Journal { .. } | Self::File { .. } | Self::Gap => true,
            _ => self.active(),
        }
    }
}

#[derive(Default)]
pub(super) struct Follow {
    pub(super) resuming: bool,
    pub(super) job: Option<AbortHandle>,
    queue: VecDeque<(usize, FollowUpdate)>,
    bytes: usize,
    gap: bool,
    started: bool,
    package: Option<(Package, PackageAction)>,
}

impl Follow {
    pub(super) fn stop(&mut self) {
        if let Some(job) = self.job.take() {
            job.abort();
        }
        *self = Self::default();
    }

    pub(super) fn active(&self) -> bool {
        self.job.is_some() || self.resuming
    }

    fn push(&mut self, size: usize, update: FollowUpdate) {
        self.bytes += size;
        self.queue.push_back((size, update));
        while self.bytes > 2 * 1024 * 1024 || self.queue.len() > 1000 {
            let Some(index) = self.queue.iter().position(|(_, u)| u.droppable()) else {
                break;
            };
            if let Some((n, _)) = self.queue.remove(index) {
                self.bytes -= n;
                self.gap = true;
            }
        }
    }
}

impl ManageModel {
    pub(super) async fn package(&self, package: Package, action: PackageAction) -> Result<(), ManageFailure> {
        let access = self.access()?;
        let link = if matches!(package, Package::Fail2ban { .. }) && matches!(action, PackageAction::Install | PackageAction::InstallWithUpgrade) {
            Some(self.inner.ssh_link(access).await.ok_or_else(ManageFailure::unavailable)?)
        } else {
            None
        };
        let req = ManageRequest::Package { package, action, link };
        self.request_on::<()>(access, req).await.map(|_| ())
    }

    pub(super) fn watch_jobs(&self, section: ManageSection) {
        let mut all = false;
        self.change(|s| {
            all = !std::mem::replace(&mut s.jobs_read, true);
            false
        });
        use ManageSection::*;
        for (stream, shown) in [
            (Stream::Package, matches!(section, Sites | Security | Firewall)),
            (Stream::Order, matches!(section, Sites | Certs)),
            (Stream::Renewal, section == Certs),
        ] {
            if all || shown {
                self.watch_job(stream, false);
            }
        }
    }
    pub(super) fn watch_job(&self, stream: Stream, restart: bool) {
        if restart || self.inspect(|s| s.streams[stream as usize].active()) == Some(false) {
            let _ = self.follow(
                stream,
                match stream {
                    Stream::Package => ManageRequest::PackageView,
                    Stream::Order => ManageRequest::CertIssueView { id: None },
                    Stream::Plugin => ManageRequest::PluginView,
                    _ => ManageRequest::CertRenewView,
                },
            );
        }
    }

    pub(super) fn follow(&self, stream: Stream, request: ManageRequest) -> Result<(), ManageFailure> {
        let access = self.access()?;
        let mut state = self.inner.state.lock().unwrap();
        if !self.valid(&state) || state.epoch != access.epoch || state.line != Some(access.line) {
            return Err(ManageFailure::unavailable());
        }
        let follow = &mut state.streams[stream as usize];
        let shown = stream == Stream::Log && !follow.active();
        follow.stop();
        let inner = self.inner.clone();
        let runtime = &self.inner.core.runtime;
        let job = runtime.spawn(async move {
            if stream == Stream::Plugin {
                inner.clone().run_plugins(access, request).await;
            } else {
                inner.clone().run_stream(access, stream, request).await;
            }
            inner.release(access, |s| {
                let follow = &mut s.streams[stream as usize];
                if follow.job.as_ref().is_none_or(|job| job.id() != tokio::task::id()) || !follow.queue.is_empty() {
                    return false;
                }
                follow.job = None;
                true
            });
        });
        follow.job = Some(job.abort_handle());
        drop(state);
        if shown {
            self.inner.core.notify(ModelId::Manage);
        }
        Ok(())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn package_check(&self, package: Package) -> Option<PackageCheck> {
        self.inner.core.snapshot(
            || {
                let s = self.inner.state.lock().unwrap();
                s.checks.get(&(s.host?, package)).cloned()
            },
            |value| *value = None,
        )
    }
}

#[cfg(test)]
impl ManageModel {
    pub(super) fn consume_batch(&self, stream: Stream, updates: impl IntoIterator<Item = (usize, FollowUpdate)>) {
        let access = self.access().unwrap();
        let id = {
            let mut s = self.inner.state.lock().unwrap();
            let f = &mut s.streams[stream as usize];
            for (n, u) in updates {
                f.push(n, u);
            }
            f.job.as_ref().unwrap().id()
        };
        self.inner.clone().consume(access, stream, id);
    }
    pub(super) fn take_follow(&self) -> Vec<FollowUpdate> {
        std::mem::take(&mut self.inner.state.lock().unwrap().observed)
    }
    pub(super) fn streaming(&self, stream: Stream) -> bool {
        self.inner.state.lock().unwrap().streams[stream as usize].active()
    }
}

fn whole<T: serde::de::DeserializeOwned>(body: &[u8], partial: impl FnOnce(&T) -> bool) -> Result<(T, bool), ManageFailure> {
    match decode(body) {
        Ok((value, cut)) if !cut || partial(&value) => Ok((value, cut)),
        result => Err(result.err().map_or_else(ManageFailure::invalid, |e| e.0)),
    }
}

impl Inner {
    async fn frame(self: &Arc<Self>, access: Access, stream: Stream, journal: bool, body: &[u8]) -> Result<bool, ManageFailure> {
        let mut gap = false;
        let update = match stream {
            Stream::Log if journal => FollowUpdate::Journal {
                page: whole(body, |_| true)?.0,
            },
            Stream::Log => FollowUpdate::File {
                range: whole(body, |_| true)?.0,
            },
            Stream::Order => FollowUpdate::issue(whole(body, |_| false)?.0),
            Stream::Plugin => {
                let (chunk, cut) = whole(body, |c| matches!(c, PluginChunk::Output { .. }))?;
                return Ok(self.plugin_frame(access, chunk, cut).await);
            }
            Stream::Package => {
                let (chunk, cut) = whole(body, |c| matches!(c, InstallChunk::Output { .. }))?;
                gap = cut;
                FollowUpdate::Install { chunk }
            }
            Stream::Renewal => {
                let (chunk, cut) = whole(body, |c| matches!(c, RenewChunk::Output { .. }))?;
                gap = cut;
                let (refreshed, refresh_error) = match self.renewal_done(access, &chunk).await {
                    Ok(view) => (view, None),
                    Err(error) => (None, Some(error)),
                };
                FollowUpdate::Renew {
                    chunk,
                    refreshed,
                    refresh_error,
                }
            }
        };
        if gap {
            self.publish(access, stream, 0, FollowUpdate::Gap);
        }
        let finished = update.finished();
        self.publish(access, stream, body.len(), update);
        Ok(finished)
    }

    pub(super) async fn receive(self: &Arc<Self>, access: Access, stream: Stream, request: &ManageRequest) -> Result<bool, ManageFailure> {
        let journal = matches!(request, ManageRequest::JournalFollow { .. });
        loop {
            let lookup = if stream == Stream::Order {
                self.state
                    .lock()
                    .unwrap()
                    .orders
                    .get(&access.host)
                    .and_then(|o| o.replay.clone().or_else(|| o.task.clone()))
            } else {
                None
            };
            let target = match &lookup {
                Some(id) => ManageRequest::CertIssueView { id: Some(id.clone()) },
                None => request.clone(),
            };
            let (tx, mut rx) = mpsc::channel(4);
            let transfer = self.core.backend.manage(access.host, access.line, target, Some(tx));
            let frames = async {
                while let Some(body) = rx.recv().await {
                    if lookup.is_some() && matches!(decode::<IssueState>(&body), Err((_, "manage-not-found"))) {
                        return Ok(None);
                    }
                    if self.frame(access, stream, journal, &body).await? {
                        return Ok(Some(true));
                    }
                }
                Ok(Some(false))
            };
            tokio::pin!(transfer, frames);
            let (result, ended) = tokio::select! {
                result = &mut transfer => (Some(result), frames.await?),
                ended = &mut frames => (None, ended?),
            };
            if ended == Some(true) {
                return Ok(true);
            }
            if ended.is_none() {
                let mut s = self.state.lock().unwrap();
                if s.streams[stream as usize].job.as_ref().is_none_or(|j| j.id() != tokio::task::id())
                    || s.orders.get(&access.host).and_then(|o| o.replay.as_ref().or(o.task.as_ref())) != lookup.as_ref()
                {
                    return Ok(true);
                }
                s.recover_order();
                drop(s);
                self.core.notify(ModelId::Manage);
                continue;
            }
            let result = match result {
                Some(result) => result,
                None => transfer.await,
            };
            return match result {
                Ok(_) if stream == Stream::Log => Ok(false),
                Ok(body) => Err(decode::<RenewChunk>(&body).err().map_or_else(ManageFailure::unavailable, |e| e.0)),
                Err(fault) => Err(self.fault(access, fault)),
            };
        }
    }

    async fn owned(self: &Arc<Self>, access: Access) -> Option<FollowUpdate> {
        let task = {
            let s = self.state.lock().unwrap();
            let order = s.orders.get(&access.host);
            if order.is_some_and(|o| o.replay.is_some()) {
                return None;
            }
            order.and_then(|o| o.task.clone())
        };
        let mut job = self.owned_issue(access, task.as_deref())?;
        loop {
            let update = job.borrow_and_update().clone();
            if !update.active() {
                self.forget_finished(access);
                return Some(update);
            }
            self.publish(access, Stream::Order, 0, update);
            if job.changed().await.is_err() {
                return Some(FollowUpdate::Lost {
                    error: ManageFailure::unavailable(),
                });
            }
        }
    }

    async fn run_stream(self: Arc<Self>, access: Access, stream: Stream, request: ManageRequest) {
        loop {
            if !self.current(access) {
                return;
            }
            let owned = if stream == Stream::Order { self.owned(access).await } else { None };
            let last = match owned {
                Some(update) => update,
                None => match self.receive(access, stream, &request).await {
                    Ok(true) => return,
                    Ok(false) => FollowUpdate::Ended,
                    Err(error) if stream == Stream::Log => FollowUpdate::Failed { error },
                    Err(error) => FollowUpdate::Lost { error },
                },
            };
            let lost = matches!(last, FollowUpdate::Lost { .. });
            self.publish(access, stream, 0, last);
            if !lost {
                return;
            }
            if !self.state.lock().unwrap().job_running(stream) {
                return self.publish(access, stream, 0, FollowUpdate::Ended);
            }
            tokio::time::sleep(REOPEN).await;
        }
    }

    fn publish(self: &Arc<Self>, access: Access, stream: Stream, size: usize, update: FollowUpdate) {
        if !self.current(access) {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if state.streams[stream as usize].job.as_ref().is_none_or(|job| job.id() != tokio::task::id()) {
            return;
        }
        #[cfg(test)]
        state.observed.push(update.clone());
        let mut completion = None;
        if let FollowUpdate::Install { chunk } = &update {
            match chunk {
                InstallChunk::Started { package, action, installer } => {
                    state.installer = Some(*installer);
                    state.invalidate_checks(access.host, *package, *action);
                    state.streams[stream as usize].package = Some((*package, *action));
                }
                InstallChunk::Done { failure, version, .. } if let Some((package, action)) = state.streams[stream as usize].package => {
                    if let (None, Some(version)) = (failure, version) {
                        state.checks.insert(
                            (access.host, package),
                            PackageCheck {
                                package,
                                version: version.clone(),
                                at: std::time::SystemTime::now(),
                            },
                        );
                    }
                    if let Some(job) = state.packages.remove(&access.host)
                        && (job.package, job.action) == (package, action)
                    {
                        completion = Some((job.label, job.target, failure.is_some()));
                    }
                }
                _ => {}
            }
        }
        let finished = update.finished();
        let follow = &mut state.streams[stream as usize];
        let schedule = follow.queue.is_empty() && !follow.gap;
        follow.push(size, update);
        if finished {
            follow.push(0, FollowUpdate::Ended);
            #[cfg(test)]
            state.observed.push(FollowUpdate::Ended);
        }
        drop(state);
        if let Some((label, target, failed)) = completion {
            self.record_result(access, label, target, failed, None);
        }
        if schedule {
            let inner = self.clone();
            let id = tokio::task::id();
            self.core.spawn(async move {
                inner.consume(access, stream, id);
            });
        }
    }

    fn consume(self: Arc<Self>, access: Access, stream: Stream, id: tokio::task::Id) {
        if !self.current(access) {
            return;
        }
        let mut s = self.state.lock().unwrap();
        let follow = &mut s.streams[stream as usize];
        if follow.job.as_ref().is_none_or(|job| job.id() != id) {
            return;
        }
        let mut changed = false;
        let mut installed = None;
        let mut refresh_order = false;
        let mut reload = false;
        let gap = std::mem::take(&mut follow.gap);
        follow.bytes = 0;
        let events = std::mem::take(&mut follow.queue);
        for event in gap.then_some(FollowUpdate::Gap).into_iter().chain(events.into_iter().map(|(_, e)| e)) {
            match event {
                FollowUpdate::Journal { page } => changed |= s.page.append_journal(page),
                FollowUpdate::File { range } => {
                    reload = !s.page.append_file(range);
                    changed = true;
                }
                FollowUpdate::Gap if stream == Stream::Log => {
                    reload = s.page.files || self.monitor.agent_details(access.host).0 != ManageSystem::Linux;
                    changed |= !reload
                        && s.page.error(ManageFailure::Failed {
                            message: crate::i18n::t("ui-manage-gap"),
                        });
                }
                FollowUpdate::Gap => changed |= s.jobs.cut(stream),
                FollowUpdate::Issue { .. } if s.order_without_id() => {}
                FollowUpdate::Issue { state, pending } => {
                    let follow = &mut s.streams[stream as usize];
                    follow.started |= matches!(state, IssueState::Running { .. } | IssueState::WaitingDns { .. });
                    let started = follow.started;
                    let version = s.page.order_version;
                    refresh_order |= s.order_event(state, pending, started);
                    changed |= version != s.page.order_version;
                }
                FollowUpdate::Install { chunk } => {
                    let version = s.sites.as_ref().and_then(|v| v.version.clone());
                    let (update, done) = s.jobs.install(version, chunk);
                    changed |= update;
                    installed = done.or(installed);
                }
                FollowUpdate::Renew {
                    chunk,
                    refreshed,
                    refresh_error,
                } => {
                    let days = if let RenewChunk::Done { name, .. } = &chunk {
                        refreshed
                            .and_then(|v| v.certs.into_iter().find(|c| c.certbot.as_ref().is_some_and(|b| b.name == *name)))
                            .map(|c| c.days)
                    } else {
                        None
                    };
                    changed |= s.renew(chunk, days, refresh_error);
                }
                FollowUpdate::Lost { error } if stream == Stream::Renewal => changed |= s.jobs.renewal_lost(error),
                FollowUpdate::Lost { error } => {
                    changed |= stream == Stream::Order && s.observe_order();
                    changed |= s.job_running(stream) && s.page.error(error);
                }
                FollowUpdate::Failed { error } if stream == Stream::Order => changed |= s.order_failed(error.to_string()),
                FollowUpdate::Failed { error } => changed |= s.page.error(error),
                FollowUpdate::Ended => {
                    s.streams[stream as usize].job = None;
                    changed |= stream == Stream::Log;
                }
            }
            if reload {
                break;
            }
        }
        drop(s);
        let model = ManageModel {
            inner: self.clone(),
            bound: Some((access, 0, Scope::Connection)),
        };
        if reload {
            model.reload_gap(id);
            return;
        }
        if installed.is_some() || refresh_order {
            self.core.spawn(async move {
                if let Some(package) = installed {
                    model.installed(package).await;
                }
                if refresh_order {
                    model.refresh_order().await;
                }
            });
        }
        if changed {
            self.core.notify(ModelId::Manage);
        }
    }
}

impl State {
    pub(super) fn invalidate_checks(&mut self, host: Uuid, package: Package, action: PackageAction) {
        match action {
            PackageAction::Check => (),
            PackageAction::Install => {
                self.checks
                    .retain(|(id, checked), _| *id != host || std::mem::discriminant(checked) != std::mem::discriminant(&package));
            }
            PackageAction::Update | PackageAction::InstallWithUpgrade => self.checks.retain(|(id, _), _| *id != host),
        }
    }
}

pub(super) fn other_failure(action: PackageAction) -> &'static str {
    match action {
        PackageAction::Check => "manage-check-failed-other",
        PackageAction::Update => "manage-update-failed-other",
        _ => "manage-install-failed-other",
    }
}
