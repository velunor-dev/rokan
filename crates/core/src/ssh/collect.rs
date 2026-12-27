//! Collect Linux resources on a fixed SSH Line via the agent, SFTP or exec.
//! A collector never redials or follows a profile edit (see ConnectionManager::held).
//! On Windows only the agent answers and nothing else is tried. The choice ends `Unsupported` if there is no agent or its
//! protocol does not fit, and `Paused` if it did not answer this time.
//! Drop it when idle: an agent stream or SFTP session keeps the transport alive.
//!
//! Lock order: async turn, entry collection state, SFTP slot. Never await with state
//! or a slot locked. Serialize agent exchanges and private session work per collector,
//! rechecking the pause after acquiring the turn. Stepping aside takes no turn:
//! the aside generation invalidates existing collectors, including pending registration.
//! Race admitted work against that change. Recreate after a sampling pause or a lost
//! agent stream. A process request refusal alone must not pause shared SFTP readings.
//! A refusal of a single sample pauses nobody: the monitoring of the host may still have its channel.
//!
//! Return an agent link only after a complete exchange. History uses a separate stream
//! so slow or cancelled reads cannot block sampling or desynchronize the live link.
//! An agent's timeout or unavailable reply holds back disk queries for a pause. The one after that has a stream of its
//! own, since it can take as long again and samples would wait for it. An agent has at most one query that is stuck.
//! SFTP timeouts and exec deadlines end disk queries for the transport: each more could leave another stuck process there.
//! An agent that does not list processes never will, so that is not asked again. The script lists them instead.
//! Prefer private statvfs sessions: a stuck mount can stall all OpenSSH SFTP requests.
//! Return handles only to their original session. Abandon them only when collection
//! appears to own it exclusively: a concurrent new holder can leave them open until
//! session close, but waiting for CLOSE would delay a terminal needing the channel.
//!
//! Reaffirm trust on the bound line before signalling and again before writing to
//! an exec channel. Never retry an ambiguous signal or fall back after sending it:
//! cancellation or a lost reply does not imply non-delivery. The exec fallback retains
//! both PID reuse races in rokan_collect's kill_script.
//! shortcut: one at a time holds only on this side; the close of a channel whose work timed out or
//! was dropped is sent in the background, so the server may not have freed its place when the next
//! one opens; upgrade when rokan-ssh can report that a channel's close was sent.
//! shortcut: a refusal is only a hint that the server may be full; neither its real limit nor when
//! sshd frees a place is known, hence the terminal's three fixed retries and a fixed 30 s pause;
//! when session keeping holds a session of its own, add it to the order of stepping aside
//! (terminal, file browsing, session keeping, collection).
//! shortcut: when an empty SFTP reading makes the choice go on to exec, the dropped session's
//! channel close is sent in the background, so on a server at its session limit at that moment the
//! exec open can be refused and the choice ends `Paused` for one pause (the caller tries again);
//! upgrade when rokan-ssh can report that a channel's close was sent.
//! shortcut: the six small reads of a reading take no part of the data budget, so on a session
//! shared with a large transfer they queue behind outstanding requests. Measure that latency
//! before changing how these reads are scheduled.

use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use rokan_collect::{
    COMMAND, Filesystem, GPU_SCRIPT, INFO_SCRIPT, Info, Listing, Mount, PROC_FILES, PROCESS_SCRIPT, Past, Raw, Reading, Request, SYSTEM_SCRIPT, Signal,
    Signalled, Space, System, Target, decode_filesystems, decode_history, decode_info, decode_listing, decode_reading, decode_signalled, df, disk_script,
    encode_signal_request, filesystems, gpu_readings, info, kill_script, listing, mounts, reading, script, sections, sh_input, signalled, system,
};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, SessionChannel};
use rokan_ssh::sftp::{Extension, Handle, Sftp, SftpError};
use tokio::runtime;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::{MutexGuard, watch};

use super::agent::Link;
use super::exec::limited;
use super::manage::ManageFault;
use super::manager::{AbortOnDrop, Entry, Line, PAUSE, Turn, changed};
use super::sftp::{open_sftp, shared};
use super::windows::{needs_agent, refuse_sh};
use super::{CommandLimit, ConnectionManager, ManagerError};
use crate::vault::open::random_uuid;

const LIMIT: usize = 1024 * 1024;
const MOUNTS: usize = 64;
#[cfg(not(test))]
pub(super) const DEADLINE: Duration = Duration::from_secs(10);
#[cfg(test)]
pub(super) const DEADLINE: Duration = Duration::from_secs(1);
const DISKS_WAIT: Duration = DEADLINE.saturating_add(Duration::from_secs(5));
#[cfg(not(test))]
const GPU_WAIT: Duration = Duration::from_secs(3);
#[cfg(test)]
const GPU_WAIT: Duration = Duration::from_millis(400);
const HISTORY_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Agent,
    Sftp,
    Exec,
}

#[derive(Debug)]
pub enum CollectError {
    Unsupported,
    Unavailable,
    Paused,
    Sftp(SftpError),
    Manager(ManagerError),
}

impl From<ManagerError> for CollectError {
    fn from(error: ManagerError) -> Self {
        CollectError::Manager(error)
    }
}

pub struct Collector(Arc<Bound>);

pub(super) struct Held {
    sftp: Arc<Sftp>,
    files: [Option<Handle>; PROC_FILES.len()],
}

pub(super) type Slot = Mutex<Option<Held>>;

struct Bound {
    manager: Arc<ConnectionManager>,
    entry: Arc<Entry>,
    proc: String,
    sftp: Option<Arc<Slot>>,
    agent: Option<Agent>,
    born: u64,
    single: bool,
    turn: Turn,
}

struct Agent {
    link: Mutex<Option<Link>>,
    disks_after: Mutex<Option<Instant>>,
    processes_off: AtomicBool,
}

struct Admitted<'a> {
    entry: &'a Entry,
    aside: watch::Receiver<u64>,
}

impl ConnectionManager {
    pub async fn sample_once(
        self: &Arc<Self>,
        connection: uuid::Uuid,
        route: &super::Route,
    ) -> Result<(rokan_collect::Sample, Option<Vec<Filesystem>>), CollectError> {
        let attached = self
            .attach(connection, Some(&route.0), super::Mode::Unattended, move |entry| async move {
                entry.transport.hold(ChannelOwner::Command(connection))
            })
            .await?;
        let collector = match self.chosen(Line(attached.entry.id), "/proc", true).await {
            Err(CollectError::Unsupported) if attached.entry.transport.windows() => return Err(needs_agent().into()),
            found => found?,
        };
        let before = collector.sample().await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let after = collector.sample().await?;
        Ok((rokan_collect::sample(Some(&before), &after), collector.disks().await?))
    }

    pub async fn collector(self: &Arc<Self>, line: Line) -> Result<Collector, CollectError> {
        self.chosen(line, "/proc", false).await
    }

    #[cfg(test)]
    async fn collector_in(self: &Arc<Self>, line: Line, proc: &str) -> Result<Collector, CollectError> {
        self.chosen(line, proc, false).await
    }

    async fn chosen(self: &Arc<Self>, line: Line, proc: &str, single: bool) -> Result<Collector, CollectError> {
        let choosing = choose(self.clone(), line, proc.to_owned(), single);
        Ok(Collector(Arc::new(on_runtime(&self.runtime, choosing).await?)))
    }
}

async fn choose(manager: Arc<ConnectionManager>, line: Line, proc: String, single: bool) -> Result<Bound, CollectError> {
    let entry = manager.held(line).await?;
    let admitted = Admitted::new(&entry, None)?;
    let born = *admitted.aside.borrow();
    let bound = |sftp: Option<Arc<Sftp>>, found: Option<Link>| Bound {
        manager: manager.clone(),
        entry: entry.clone(),
        proc: proc.clone(),
        sftp: sftp.map(|sftp| {
            Arc::new(Mutex::new(Some(Held {
                sftp,
                files: Default::default(),
            })))
        }),
        agent: found.map(|link| Agent {
            processes_off: AtomicBool::new(false),
            link: Mutex::new(Some(link)),
            disks_after: Mutex::new(None),
        }),
        born,
        single,
        turn: Default::default(),
    };
    admitted
        .race(async {
            match discover(&entry).await {
                Ok(Some(found)) => return bound(None, Some(found)).registered(),
                Ok(None) | Err(ManageFault::AppOutdated | ManageFault::NeedsUpdate) if entry.transport.windows() => return Err(CollectError::Unsupported),
                Err(_) if entry.transport.windows() => {
                    pause(&entry, single);
                    return Err(CollectError::Paused);
                }
                _ => {}
            }
            match shared(&entry).await {
                Ok(sftp) => {
                    let bound = bound(Some(sftp), None);
                    if !bound.reading().await?.is_empty() {
                        return bound.registered();
                    }
                    drop(bound.sftp.as_ref().and_then(|slot| slot.lock().unwrap().take()));
                }
                Err(ChannelError::Refused(_)) => {
                    pause(&entry, single);
                    return Err(CollectError::Paused);
                }
                Err(ChannelError::Rejected(_)) => {}
                Err(error) => return Err(ManagerError::Channel(error).into()),
            }
            let bound = bound(None, None);
            match bound.run(script(&proc)).await {
                Ok(output) if sections(&output).is_some_and(|found| !reading(&found.raw).is_empty()) => return bound.registered(),
                Ok(_) | Err(CollectError::Manager(ManagerError::Channel(ChannelError::Rejected(_)))) => {}
                Err(error) => return Err(error),
            }
            Err(CollectError::Unsupported)
        })
        .await
}

async fn discover(entry: &Entry) -> Result<Option<Link>, ManageFault> {
    let finding = async {
        let Some(mut link) = Link::if_present(entry).await? else { return Ok(None) };
        let answer = link.ask(Request::Reading, DEADLINE).await.map_err(|_| ManageFault::Unavailable)?;
        let read = agent_reading(answer).is_some_and(|found| !found.is_empty());
        read.then_some(Some(link)).ok_or(ManageFault::Unavailable)
    };
    tokio::time::timeout(DEADLINE, finding).await.unwrap_or(Err(ManageFault::Timeout))
}

fn agent_reading(answer: Result<Vec<u8>, String>) -> Option<Reading> {
    decode_reading(std::str::from_utf8(&answer.ok()?).ok()?)
}

fn pause(entry: &Entry, single: bool) {
    if !single {
        entry.collect.lock().unwrap().until = Some(Instant::now() + PAUSE);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let_go(&self.sftp, std::mem::take(&mut self.files));
    }
}

fn let_go(sftp: &Arc<Sftp>, files: [Option<Handle>; PROC_FILES.len()]) {
    let files: Vec<Handle> = files.into_iter().flatten().collect();
    if Arc::strong_count(sftp) == 1 + files.len() {
        files.into_iter().for_each(Handle::abandon);
    } else {
        drop(files);
    }
}

impl<'a> Admitted<'a> {
    fn new(entry: &'a Entry, born: Option<u64>) -> Result<Admitted<'a>, CollectError> {
        let mut state = entry.collect.lock().unwrap();
        if state.until.is_some_and(|until| Instant::now() < until) || born.is_some_and(|born| born != *state.aside.borrow()) {
            return Err(CollectError::Paused);
        }
        state.until = None;
        state.work += 1;
        Ok(Admitted {
            entry,
            aside: state.aside.subscribe(),
        })
    }

    async fn race<T>(mut self, work: impl Future<Output = Result<T, CollectError>>) -> Result<T, CollectError> {
        tokio::select! {
            biased;
            _ = self.aside.changed() => Err(CollectError::Paused),
            done = work => done,
        }
    }
}

impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        self.entry.collect.lock().unwrap().work -= 1;
    }
}

impl Collector {
    pub fn agent_protocol(&self) -> Option<u32> {
        self.0.agent.as_ref().map(|_| rokan_collect::PROTOCOL)
    }

    pub fn endpoint(&self) -> &super::Endpoint {
        &self.0.entry.endpoint
    }

    pub fn source(&self) -> Source {
        match (&self.0.agent, &self.0.sftp) {
            (Some(_), _) => Source::Agent,
            (None, Some(_)) => Source::Sftp,
            (None, None) => Source::Exec,
        }
    }

    pub async fn sample(&self) -> Result<Reading, CollectError> {
        let bound = self.0.clone();
        let sampling = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.sample()).await };
        on_runtime(&self.0.manager.runtime, sampling).await
    }

    pub async fn disks(&self) -> Result<Option<Vec<Filesystem>>, CollectError> {
        let bound = self.0.clone();
        let asking = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.disks()).await };
        on_runtime(&self.0.manager.runtime, asking).await
    }

    pub async fn processes(&self) -> Result<Listing, CollectError> {
        let bound = self.0.clone();
        let listing = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.processes()).await };
        on_runtime(&self.0.manager.runtime, listing).await
    }

    pub async fn signal(&self, target: &Target, signal: Signal) -> Result<Signalled, CollectError> {
        let (bound, target) = (self.0.clone(), target.clone());
        let signalling = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.signal(&target, signal)).await };
        on_runtime(&self.0.manager.runtime, signalling).await
    }

    pub async fn info(&self) -> Result<Info, CollectError> {
        let bound = self.0.clone();
        let asking = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.info()).await };
        on_runtime(&self.0.manager.runtime, asking).await
    }

    pub async fn system(&self) -> Result<System, CollectError> {
        let bound = self.0.clone();
        let asking = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.system()).await };
        on_runtime(&self.0.manager.runtime, asking).await
    }

    pub async fn ping(&self) -> Result<Duration, CollectError> {
        let bound = self.0.clone();
        let pinging = async move { bound.entry.transport.ping().await.map_err(|e| CollectError::from(ManagerError::Channel(e))) };
        on_runtime(&self.0.manager.runtime, pinging).await
    }

    pub async fn past(&self, after: u64) -> Result<Option<Past>, CollectError> {
        let bound = self.0.clone();
        let asking = async move { Admitted::new(&bound.entry, Some(bound.born))?.race(bound.past(after)).await };
        on_runtime(&self.0.manager.runtime, asking).await
    }

    pub async fn current(&self) -> bool {
        let bound = self.0.clone();
        let asking = async move { Ok::<_, CollectError>(matches!(bound.manager.held(Line(bound.entry.id)).await, Ok(_) | Err(ManagerError::Locked))) };
        on_runtime(&self.0.manager.runtime, asking).await.unwrap_or(false)
    }
}

impl Bound {
    fn registered(self) -> Result<Bound, CollectError> {
        let mut state = self.entry.collect.lock().unwrap();
        if *state.aside.borrow() != self.born {
            return Err(CollectError::Paused);
        }
        if let Some(slot) = &self.sftp {
            state.held.retain(|held| held.strong_count() > 0);
            state.held.push(Arc::downgrade(slot));
        }
        drop(state);
        Ok(self)
    }

    async fn sample(&self) -> Result<Reading, CollectError> {
        let mut sample = self.reading().await?;
        if self.sftp.is_some() {
            let probe = async {
                let turn = self.turn().await.ok()?;
                let after = self.entry.collect.lock().unwrap().gpu_after;
                if after.is_some_and(|after| Instant::now() < after) {
                    return None;
                }
                let rows = self.exec(&turn, GPU_SCRIPT.to_owned()).await.ok()?;
                gpu_readings(&rows)
            };
            sample.gpu = tokio::time::timeout(GPU_WAIT, probe).await.unwrap_or_default();
        }
        Ok(sample)
    }

    async fn reading(&self) -> Result<Reading, CollectError> {
        self.manager.ensure_active()?;
        if let Some(agent) = &self.agent {
            return self.ask(&self.turn().await?, agent, Request::Reading, DEADLINE, agent_reading).await;
        }
        let Some(slot) = &self.sftp else {
            let output = self.run(script(&self.proc)).await?;
            let found = sections(&output).ok_or(ManagerError::Channel(ChannelError::Closed))?;
            let mut sample = reading(&found.raw);
            sample.gpu = found.gpu.and_then(gpu_readings);
            return Ok(sample);
        };
        let (sftp, files) = {
            let mut held = slot.lock().unwrap();
            let held = held.as_mut().ok_or(CollectError::Paused)?;
            (held.sftp.clone(), std::mem::take(&mut held.files))
        };
        let read = |name: &str, file: Option<Handle>| {
            let (sftp, path) = (&sftp, format!("{}/{name}", self.proc));
            async move {
                let file = match file {
                    Some(file) => file,
                    None => match present(sftp.open_read(&path).await)? {
                        Some(file) => file,
                        None => return Ok((None, None)),
                    },
                };
                Ok::<_, CollectError>(match present(file.read_to_eof(LIMIT).await)? {
                    Some(bytes) => (Some(String::from_utf8_lossy(&bytes).into_owned()), Some(file)),
                    None => (None, None),
                })
            }
        };
        let reads = PROC_FILES.into_iter().zip(files).map(|(name, file)| read(name, file));
        let mut texts = PROC_FILES.map(|_| None);
        let mut handles = PROC_FILES.map(|_| None);
        for (i, result) in join_all(reads).await.into_iter().enumerate() {
            (texts[i], handles[i]) = result?;
        }
        put_back(slot, &sftp, handles);
        Ok(reading(&Raw::from(texts.each_ref().map(Option::as_deref))))
    }

    async fn disks(&self) -> Result<Option<Vec<Filesystem>>, CollectError> {
        self.manager.ensure_active()?;
        if let Some(agent) = &self.agent {
            let decoded = |body: Vec<u8>| decode_filesystems(&String::from_utf8_lossy(&body));
            let hold = || Some(Instant::now() + PAUSE);
            let after = *agent.disks_after.lock().unwrap();
            if let Some(after) = after {
                if Instant::now() < after || self.manager.is_locked() {
                    return Ok(None);
                }
                let asking = async { Link::open(&self.entry).await.ok()?.ask(Request::Disks, DISKS_WAIT).await.ok()?.ok() };
                let body = tokio::time::timeout(DISKS_WAIT, asking).await.ok().flatten();
                *agent.disks_after.lock().unwrap() = if body.is_some() { None } else { hold() };
                return Ok(body.map(decoded));
            }
            let answered = |answer: Result<Vec<u8>, String>| match answer {
                Ok(body) => Some(Some(decoded(body))),
                Err(word) => {
                    if matches!(word.as_str(), "timeout" | "unavailable") {
                        *agent.disks_after.lock().unwrap() = hold();
                    }
                    Some(None)
                }
            };
            return self.ask(&self.turn().await?, agent, Request::Disks, DISKS_WAIT, answered).await;
        }
        if self.entry.collect.lock().unwrap().disks_off {
            return Ok(None);
        }
        let found = match &self.sftp {
            Some(slot) => self.by_statvfs(&*session(slot)?).await,
            None => self.by_df().await,
        };
        match found {
            Err(CollectError::Manager(ManagerError::CommandLimit(CommandLimit::Deadline))) => {
                self.entry.collect.lock().unwrap().disks_off = true;
                Ok(None)
            }
            Err(CollectError::Sftp(SftpError::Timeout)) => {
                self.entry.collect.lock().unwrap().disks_off = true;
                Err(CollectError::Sftp(SftpError::Timeout))
            }
            found => found,
        }
    }

    async fn past(&self, after: u64) -> Result<Option<Past>, CollectError> {
        self.manager.ensure_active()?;
        if self.agent.is_none() {
            return Ok(None);
        }
        self.manager.ensure_unlocked()?;
        let asking = async {
            let mut link = Link::open(&self.entry).await.ok()?;
            let body = link.ask(Request::History(after), HISTORY_WAIT).await.ok()?.ok()?;
            decode_history(std::str::from_utf8(&body).ok()?)
        };
        let past = tokio::time::timeout(HISTORY_WAIT, asking).await.ok().flatten();
        Ok(Some(past.ok_or(ManagerError::Channel(ChannelError::Closed))?))
    }

    async fn ask<T>(
        &self,
        _turn: &MutexGuard<'_, ()>,
        agent: &Agent,
        request: Request,
        limit: Duration,
        answer: impl FnOnce(Result<Vec<u8>, String>) -> Option<T>,
    ) -> Result<T, CollectError> {
        let lost = || ManagerError::Channel(ChannelError::Closed);
        let mut link = agent.link.lock().unwrap().take().ok_or_else(lost)?;
        let answered = answer(link.ask(request, limit).await.map_err(ManagerError::Channel)?).ok_or_else(lost)?;
        *agent.link.lock().unwrap() = Some(link);
        Ok(answered)
    }

    async fn by_statvfs(&self, shared: &Sftp) -> Result<Option<Vec<Filesystem>>, CollectError> {
        if !shared.supports(Extension::Statvfs) {
            return Ok(None);
        }
        let turn = self.turn().await?;
        if self.manager.is_locked() {
            drop(turn);
            return self.statvfs(shared).await;
        }
        match open_sftp(&self.entry, DEADLINE).await {
            Ok(own) => self.statvfs(&own).await,
            Err(ChannelError::Refused(_)) => {
                drop(turn);
                self.statvfs(shared).await
            }
            Err(error) => Err(ManagerError::Channel(error).into()),
        }
    }

    async fn statvfs(&self, sftp: &Sftp) -> Result<Option<Vec<Filesystem>>, CollectError> {
        let Some(table) = present(sftp.read_all(&format!("{}/mounts", self.proc), LIMIT).await)? else {
            return Ok(None);
        };
        let mounts = local(&String::from_utf8_lossy(&table));
        let answers = join_all(mounts.iter().map(|mount| sftp.statvfs(&mount.path))).await;
        if answers.iter().any(|space| matches!(space, Err(SftpError::Timeout))) {
            return Err(CollectError::Sftp(SftpError::Timeout));
        }
        let mut spaces = Vec::new();
        for (mount, space) in mounts.into_iter().zip(answers) {
            if let Some(space) = present(space)? {
                let space = Space {
                    fragment: space.fragment,
                    blocks: space.blocks,
                    free: space.free,
                    available: space.available,
                    id: space.id,
                };
                spaces.push((mount, space));
            }
        }
        Ok(Some(filesystems(spaces)))
    }

    async fn processes(&self) -> Result<Listing, CollectError> {
        let turn = self.turn().await?;
        if let Some(agent) = &self.agent
            && !agent.processes_off.load(Ordering::SeqCst)
        {
            self.manager.ensure_unlocked()?;
            match self.ask(&turn, agent, Request::Processes, DEADLINE, Some).await? {
                Ok(body) => return std::str::from_utf8(&body).ok().and_then(decode_listing).ok_or(CollectError::Unavailable),
                Err(word) if word == "unsupported" => agent.processes_off.store(true, Ordering::SeqCst),
                Err(_) => return Err(CollectError::Unavailable),
            }
        }
        match self.exec(&turn, PROCESS_SCRIPT.to_owned()).await.map_err(refused) {
            Ok(output) => listing(&output).ok_or(CollectError::Unsupported),
            Err(CollectError::Manager(ManagerError::Channel(ChannelError::Rejected(_)))) => Err(CollectError::Unsupported),
            Err(error) => Err(error),
        }
    }

    async fn info(&self) -> Result<Info, CollectError> {
        self.manager.ensure_unlocked()?;
        if let Some(agent) = &self.agent {
            let answer = self.ask(&self.turn().await?, agent, Request::Info, DEADLINE, Some).await?;
            let body = answer.map_err(|_| CollectError::Unsupported)?;
            return std::str::from_utf8(&body).ok().and_then(decode_info).ok_or(CollectError::Unsupported);
        }
        let turn = self.turn().await?;
        let output = self.exec(&turn, INFO_SCRIPT.to_owned()).await.map_err(refused)?;
        sections(&output).ok_or(CollectError::Unsupported)?;
        Ok(info(&output))
    }

    async fn system(&self) -> Result<System, CollectError> {
        let turn = self.turn().await?;
        Ok(system(&self.exec(&turn, SYSTEM_SCRIPT.to_owned()).await.map_err(refused)?))
    }

    async fn signal(&self, target: &Target, signal: Signal) -> Result<Signalled, CollectError> {
        let turn = self.turn().await?;
        self.affirmed().await?;
        if let Some(agent) = &self.agent {
            self.manager.ensure_unlocked()?;
            let request = Request::Signal(encode_signal_request(target, signal).into_bytes());
            let body = self.ask(&turn, agent, request, DEADLINE, Some).await?.map_err(|_| CollectError::Unavailable)?;
            return std::str::from_utf8(&body).ok().and_then(decode_signalled).ok_or(CollectError::Unavailable);
        }
        let (channel, received) = self.open(&turn).await.map_err(refused)?;
        self.affirmed().await?;
        let script = sh_input(&[kill_script(target, signal).as_bytes()]);
        Ok(signalled(&self.manager.finish(channel, received, Some(script), DEADLINE).await?.0))
    }

    async fn affirmed(&self) -> Result<(), CollectError> {
        match self.manager.held(Line(self.entry.id)).await {
            Ok(_) => Ok(()),
            Err(ManagerError::Locked) => Err(ManagerError::Locked.into()),
            Err(_) => Err(changed().into()),
        }
    }

    async fn by_df(&self) -> Result<Option<Vec<Filesystem>>, CollectError> {
        Ok(capacity(&self.run(disk_script(&self.proc)).await?))
    }

    async fn run(&self, script: String) -> Result<String, CollectError> {
        let turn = self.turn().await?;
        match self.exec(&turn, script).await {
            Err(CollectError::Manager(ManagerError::Channel(ChannelError::Refused(_)))) => {
                pause(&self.entry, self.single);
                Err(CollectError::Paused)
            }
            done => done,
        }
    }

    async fn exec(&self, turn: &MutexGuard<'_, ()>, script: String) -> Result<String, CollectError> {
        let (channel, received) = self.open(turn).await?;
        Ok(self.manager.finish(channel, received, Some(sh_input(&[script.as_bytes()])), DEADLINE).await?.0)
    }

    async fn open(&self, _turn: &MutexGuard<'_, ()>) -> Result<(SessionChannel, UnboundedReceiver<Option<ChannelEvent>>), CollectError> {
        self.manager.ensure_unlocked()?;
        refuse_sh(&self.entry).map_err(ManagerError::Channel)?;
        let id = random_uuid().map_err(|error| ManagerError::Profile(error.into()))?;
        let (events, received) = unbounded_channel();
        let opened = self
            .entry
            .transport
            .open_session(ChannelOwner::Command(id), None, Some(COMMAND.to_owned()), limited(events))
            .await;
        match &opened {
            Err(ChannelError::Refused(_)) if !self.single => self.entry.collect.lock().unwrap().gpu_after = Some(Instant::now() + PAUSE),
            Ok(_) => self.entry.collect.lock().unwrap().gpu_after = None,
            _ => {}
        }
        Ok((opened.map_err(ManagerError::Channel)?, received))
    }

    async fn turn(&self) -> Result<MutexGuard<'_, ()>, CollectError> {
        let turn = self.turn.lock().await;
        self.manager.ensure_active()?;
        if self.entry.collect.lock().unwrap().until.is_some_and(|until| Instant::now() < until) {
            return Err(CollectError::Paused);
        }
        Ok(turn)
    }
}

fn refused(error: CollectError) -> CollectError {
    match error {
        CollectError::Manager(ManagerError::Channel(ChannelError::Refused(_))) => CollectError::Paused,
        error => error,
    }
}

fn capacity(output: &str) -> Option<Vec<Filesystem>> {
    let found = sections(output)?;
    let paths: Vec<String> = local(found.mounts?).into_iter().map(|mount| mount.path).collect();
    df(&paths, found.df?)
}

fn local(table: &str) -> Vec<Mount> {
    mounts(table).into_iter().take(MOUNTS).collect()
}

pub(super) async fn on_runtime<T: Send + 'static, E: From<ManagerError> + Send + 'static>(
    runtime: &runtime::Handle,
    work: impl Future<Output = Result<T, E>> + Send + 'static,
) -> Result<T, E> {
    let running = runtime.spawn(work);
    let _abort = AbortOnDrop(running.abort_handle());
    match running.await {
        Ok(done) => done,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(ManagerError::Channel(ChannelError::TransportLost).into()),
    }
}

async fn join_all<F: Future>(futures: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut pending: Vec<_> = futures.map(|future| (Box::pin(future), None::<F::Output>)).collect();
    poll_fn(|context| {
        let mut ready = true;
        for (future, output) in &mut pending {
            if output.is_none() {
                match future.as_mut().poll(context) {
                    Poll::Ready(done) => *output = Some(done),
                    Poll::Pending => ready = false,
                }
            }
        }
        if ready { Poll::Ready(()) } else { Poll::Pending }
    })
    .await;
    pending.into_iter().filter_map(|(_, output)| output).collect()
}

fn session(slot: &Slot) -> Result<Arc<Sftp>, CollectError> {
    slot.lock().unwrap().as_ref().map(|held| held.sftp.clone()).ok_or(CollectError::Paused)
}

fn put_back(slot: &Slot, sftp: &Arc<Sftp>, files: [Option<Handle>; PROC_FILES.len()]) {
    let mut held = slot.lock().unwrap();
    match held.as_mut().filter(|held| Arc::ptr_eq(&held.sftp, sftp)) {
        Some(held) => {
            for (place, file) in held.files.iter_mut().zip(files) {
                *place = place.take().or(file);
            }
        }
        None => let_go(sftp, files),
    }
}

fn present<T>(read: Result<T, SftpError>) -> Result<Option<T>, CollectError> {
    match read {
        Ok(value) => Ok(Some(value)),
        Err(SftpError::NotFound | SftpError::PermissionDenied | SftpError::Failure(_) | SftpError::Unsupported | SftpError::TooMany) => Ok(None),
        Err(error @ (SftpError::Closed | SftpError::Timeout | SftpError::Protocol(_))) => Err(CollectError::Sftp(error)),
    }
}

#[cfg(all(test, unix))]
mod tests;
