//! Measures the delay to the targets of this host around the clock, the same on every system. One thread sends and
//! counts (rokan_probe::Pinger). It is also the only one that writes to the rings of a target.
//! Requests read them and exchange the list of targets. Nothing has to be done when the agent
//! stops: a minute that has not ended is not written, and the thread ends with the process.
//! Only the folder's permissions and the replacement of the settings differ (latency/).
//!
//! `data/latency/settings` holds the revision, the next ID and the targets. `<id>.fine` keeps
//! a record per minute for 7 days and `<id>.coarse` one per half hour for 90 days, in the
//! format of ring.rs. A record starts at `at`. Besides the common fields it has at 8 received,
//! 10 lost, 12 the shortest, 16 the average, 24 the longest delay and 28 the jitter. Jitter
//! stays within a minute: the delays on both sides of a minute's end are not compared.
//!
//! A set first creates the rings of new and changed targets as `<id>.<layer>.<revision>`, then
//! writes the settings, then renames the rings. The settings with that revision or a later one
//! are what makes such a file valid, so a start finishes an interrupted set, the newest ring
//! last, or drops what it left. It touches no file whose name is not of this module.
//!
//! A revision is the time of its set in seconds, or one more than the last where that is not
//! later. One counted from 0 would come again after a new installation, and a list that a client
//! still holds from the old one would overwrite other targets.
//!
//! Settings that cannot be read stop the module and leave everything as it is. Damaged ones,
//! which includes targets a request could not have set, move to `settings.unreadable`. New ones
//! without targets take their place before the rings are removed, and with them the next ID.
//!
//! An address is kept in one form: the canonical text of an IP address, a name in lower case.
//!
//! A half hour is folded from its minutes when it ends, over what is there already. After a
//! start the ended ones that have minutes but no record are folded, because the agent may have
//! been away at their end. A clock set back drops everything after it and the half hour it is
//! in, which is folded again at its end. A minute that was written stays.
//! A rewind that failed is tried again at every end of a minute, and nothing is written before.
//! Of failures that last, the log has the first one.
//!
//! What is not measured is neither received nor lost: a name without an address, a probe
//! without a token, a fault of this host. A lookup runs in a thread of its own because it can
//! block for long. Probes are matched by a key that is new whenever the address or the method
//! of a target changes.
//!
//! The longest history, a full fine ring, fits into one reply, so `more` is never set.
//!
//! `latency_cost` is run by hand as root in a Linux container. ROKAN_LATENCY_SECONDS has the
//! seconds of each of its halves.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::latency::{LATENCY_TARGETS, LatencyHistory, LatencyLayer, LatencyPoint, LatencyRow, LatencyState, LatencyTarget};
use rokan_collect::manage::{ManageError, ManageReply, ManageRequest};
use rokan_collect::route::{RouteFault, RouteMethod};
use rokan_probe::{Endpoint, Outcome, Pinger};
use serde::{Deserialize, Serialize};

use crate::ring::{Record, field};
use crate::wire::{file_error, lock};
use crate::{Ring, log, now};

#[cfg_attr(unix, path = "latency/unix.rs")]
#[cfg_attr(windows, path = "latency/windows.rs")]
mod disk;

const MINUTE: u64 = 60;
const HALF: u64 = 1800;
const HOUR: u64 = 3600;
const TURN: Duration = Duration::from_secs(1);
const REFRESH: Duration = Duration::from_secs(600);
const RETRY: Duration = Duration::from_secs(60);
const SETTINGS: &str = "settings";
const UNREADABLE: &str = "settings.unreadable";
const LAYERS: [&str; 2] = ["fine", "coarse"];

struct Layer<const FINE: bool>(LatencyPoint);

impl<const FINE: bool> Record for Layer<FINE> {
    const MAGIC: &'static [u8; 8] = if FINE { b"RKNLATF1" } else { b"RKNLATC1" };
    const STEP: u64 = if FINE { MINUTE } else { HALF };
    const CAPACITY: u64 = if FINE { 7 * 24 * 60 } else { 90 * 48 };
    const LENGTH: usize = 32;

    fn at(&self) -> u64 {
        self.0.at
    }

    fn encode(&self, record: &mut [u8]) {
        let p = &self.0;
        record[8..10].copy_from_slice(&p.received.to_le_bytes());
        record[10..12].copy_from_slice(&p.lost.to_le_bytes());
        for (at, value) in [(12, p.min), (16, p.average), (24, p.max), (28, p.jitter)] {
            record[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn decode(record: &[u8]) -> Option<Self> {
        let wide = |at| u32::from_le_bytes(field(record, at));
        Some(Self(LatencyPoint {
            at: u64::from_le_bytes(field(record, 0)),
            received: u16::from_le_bytes(field(record, 8)),
            lost: u16::from_le_bytes(field(record, 10)),
            min: wide(12),
            average: wide(16),
            max: wide(24),
            jitter: wide(28),
        }))
    }
}

fn read<const FINE: bool>(ring: &Ring<Layer<FINE>>, after: u64, now: u64) -> io::Result<(u64, Vec<LatencyPoint>)> {
    let (_, snapshot) = ring.read(after, || now)?;
    Ok((snapshot.epoch, snapshot.points.into_iter().map(|layer| layer.0).collect()))
}

fn mean(sum: u64, count: u64) -> u32 {
    (sum + count / 2).checked_div(count).unwrap_or(0) as u32
}

fn half(at: u64) -> u64 {
    at - at % HALF
}

fn fold(at: u64, minutes: &[LatencyPoint]) -> LatencyPoint {
    let sum = |value: fn(&LatencyPoint) -> u64| minutes.iter().map(value).sum::<u64>();
    let received = sum(|p| p.received.into());
    let answered = || minutes.iter().filter(|p| p.received > 0);
    LatencyPoint {
        at,
        received: received as u16,
        lost: sum(|p| p.lost.into()) as u16,
        min: answered().map(|p| p.min).min().unwrap_or(0),
        average: mean(sum(|p| u64::from(p.average) * u64::from(p.received)), received),
        max: answered().map(|p| p.max).max().unwrap_or(0),
        jitter: mean(
            sum(|p| u64::from(p.jitter) * u64::from(p.received.saturating_sub(1))),
            sum(|p| p.received.saturating_sub(1).into()),
        ),
    }
}

struct Rings {
    fine: Ring<Layer<true>>,
    coarse: Ring<Layer<false>>,
    cut: AtomicU64,
}

impl Rings {
    fn open([fine, coarse]: [PathBuf; 2], now: u64) -> io::Result<Self> {
        Ok(Self {
            fine: Ring::open(&fine, now)?,
            coarse: Ring::open(&coarse, now)?,
            cut: AtomicU64::new(u64::MAX),
        })
    }

    fn recover(&self, now: u64) -> io::Result<()> {
        let current = half(now);
        if self.coarse.holds(current)? {
            self.coarse.rewind(current.saturating_sub(1))?;
        }
        for minutes in read(&self.fine, 0, now)?.1.chunk_by(|a, b| half(a.at) == half(b.at)) {
            let at = half(minutes[0].at);
            if at < current && !self.coarse.holds(at)? {
                self.coarse.write(&Layer(fold(at, minutes)))?;
            }
        }
        Ok(())
    }

    fn end_minute(&self, at: u64, point: Option<LatencyPoint>, now: u64) -> io::Result<()> {
        let cut = self.cut.load(Ordering::Relaxed);
        if cut != u64::MAX {
            self.fine.rewind(cut)?;
            self.coarse.rewind(half(cut).saturating_sub(1))?;
            self.cut.store(u64::MAX, Ordering::Relaxed);
        }
        if let Some(point) = point
            && !self.fine.holds(at)?
        {
            self.fine.write(&Layer(point))?;
        }
        let ended = half(at);
        if ended < half(now) {
            let minutes = read(&self.fine, ended.saturating_sub(1), ended + HALF - 1)?.1;
            if !minutes.is_empty() {
                self.coarse.write(&Layer(fold(ended, &minutes)))?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Tally {
    received: u16,
    lost: u16,
    min: u32,
    max: u32,
    total: u64,
    variation: u64,
    previous: Option<u32>,
}

impl Tally {
    fn add(&mut self, delay: u32) {
        self.min = if self.received == 0 { delay } else { self.min.min(delay) };
        self.max = self.max.max(delay);
        self.received += 1;
        self.total += u64::from(delay);
        if let Some(previous) = self.previous.replace(delay) {
            self.variation += u64::from(previous.abs_diff(delay));
        }
    }

    fn point(&self, at: u64) -> Option<LatencyPoint> {
        (self.received > 0 || self.lost > 0).then(|| LatencyPoint {
            at,
            received: self.received,
            lost: self.lost,
            min: self.min,
            average: mean(self.total, self.received.into()),
            max: self.max,
            jitter: mean(self.variation, self.received.saturating_sub(1).into()),
        })
    }
}

struct Target {
    settings: LatencyTarget,
    key: u64,
    rings: Arc<Rings>,
    address: Option<IpAddr>,
    lookup: Option<Instant>,
    fault: Option<RouteFault>,
    last: Option<u32>,
    tally: Tally,
}

impl Target {
    fn new(settings: LatencyTarget, key: u64, rings: Rings) -> Self {
        let known = settings.address.parse::<IpAddr>().is_ok().then(|| rokan_probe::address(&settings.address));
        Self {
            settings,
            key,
            rings: Arc::new(rings),
            address: known.and_then(Result::ok),
            lookup: known.is_none().then(Instant::now),
            fault: known.and_then(Result::err),
            last: None,
            tally: Tally::default(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Settings {
    revision: u64,
    next: u32,
    targets: Vec<LatencyTarget>,
}

impl Settings {
    fn parse(content: &[u8]) -> Option<Self> {
        let mut settings: Self = serde_json::from_slice(content).ok()?;
        normalize(&mut settings.targets);
        (valid(&settings.targets) && settings.targets.iter().all(|target| target.id != 0)).then_some(settings)
    }
}

fn ring_file(name: &str) -> Option<(u32, &'static str, Option<u64>)> {
    let mut parts = name.splitn(3, '.');
    let id = parts.next()?.parse().ok()?;
    let layer = parts.next()?;
    let layer = LAYERS.into_iter().find(|known| *known == layer)?;
    let revision = parts.next().map(str::parse).transpose().ok()?;
    Some((id, layer, revision))
}

struct State {
    revision: u64,
    next: u32,
    minute: u64,
    keys: u64,
    targets: Vec<Target>,
}

impl State {
    fn add(&mut self, settings: LatencyTarget, rings: Rings) {
        self.keys += 1;
        self.targets.push(Target::new(settings, self.keys, rings));
    }

    fn view(&self, now: u64) -> LatencyState {
        LatencyState {
            revision: self.revision,
            now,
            rows: self
                .targets
                .iter()
                .map(|target| LatencyRow {
                    target: target.settings.clone(),
                    address: target.address,
                    fault: target.fault,
                    last: target.last,
                    recent: Vec::new(),
                })
                .collect(),
        }
    }
}

enum Event {
    Changed,
    Resolved(u64, Result<IpAddr, RouteFault>),
}

pub(crate) struct Latency {
    directory: PathBuf,
    state: Mutex<State>,
    write: Mutex<()>,
    events: Sender<Event>,
    failing: AtomicBool,
}

pub(crate) fn start(data: &Path) -> io::Result<Arc<Latency>> {
    let (events, changes) = mpsc::channel();
    let latency = Arc::new(Latency::load(data.join("latency"), events, now())?);
    let thread = latency.clone();
    thread::Builder::new().spawn(move || thread.measure(&changes))?;
    Ok(latency)
}

pub(crate) fn dispatch(latency: Option<&Arc<Latency>>, request: ManageRequest) -> Result<Vec<u8>, ManageError> {
    use ManageRequest::*;
    let latency = latency.ok_or(ManageError::UNAVAILABLE)?;
    match request {
        LatencyList { after } => ManageReply::Data {
            data: latency.list(after, now()).map_err(file_error)?,
            truncated: false,
        }
        .encode(),
        LatencyHistory { id, layer, after } => ManageReply::Data {
            data: latency.history(id, layer, after, now())?,
            truncated: false,
        }
        .encode(),
        LatencySet { revision, targets } => ManageReply::Data {
            data: latency.set(revision, targets, now())?,
            truncated: false,
        }
        .encode(),
        _ => Err(ManageError::Invalid),
    }
}

fn normalize(targets: &mut [LatencyTarget]) {
    for target in targets {
        target.address = match target.address.parse::<IpAddr>() {
            Ok(ip) => ip.to_canonical().to_string(),
            Err(_) => target.address.to_ascii_lowercase(),
        };
    }
}

fn valid(targets: &[LatencyTarget]) -> bool {
    targets.len() <= LATENCY_TARGETS
        && targets.iter().enumerate().all(|(i, target)| {
            let LatencyTarget {
                id,
                address,
                host,
                label,
                method,
                alert_loss,
                alert_delay: _,
            } = target;
            (1..=253).contains(&address.len())
                && !address.chars().any(|c| c.is_whitespace() || c.is_control())
                && *method != RouteMethod::Tcp { port: 0 }
                && host
                    .as_ref()
                    .is_none_or(|host| (1..=64).contains(&host.len()) && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
                && label
                    .as_ref()
                    .is_none_or(|label| host.is_none() && label.chars().count() <= 64 && !label.chars().any(char::is_control))
                && alert_loss.is_none_or(|percent| (1..=100).contains(&percent))
                && !targets[..i]
                    .iter()
                    .any(|other| (*id != 0 && other.id == *id) || (other.method == *method && other.address == *address))
        })
}

impl Latency {
    fn load(directory: PathBuf, events: Sender<Event>, now: u64) -> io::Result<Self> {
        disk::folder(&directory)?;
        let path = directory.join(SETTINGS);
        let stored = match fs::read(&path) {
            Ok(content) => Some(Settings::parse(&content)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let damaged = matches!(stored, Some(None));
        let mut settings = stored.flatten().unwrap_or(Settings {
            revision: 0,
            next: 1,
            targets: Vec::new(),
        });
        let mut rings = Vec::new();
        let mut unfinished = Vec::new();
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((id, layer, revision)) = ring_file(&name) {
                rings.push((revision, id, layer, entry.path()));
            } else if name.starts_with(".rokan-") {
                unfinished.push(entry.path());
            }
        }
        rings.sort();
        let next = rings.iter().map(|ring| ring.1.saturating_add(1)).fold(settings.next, u32::max);
        if damaged {
            log(format_args!("rokan-agent: latency settings: damaged, kept as {UNREADABLE}"));
            fs::rename(&path, directory.join(UNREADABLE))?;
        }
        if damaged || next > settings.next {
            settings.next = next;
            disk::write(&path, &serde_json::to_vec(&settings)?)?;
        }
        for path in unfinished {
            fs::remove_file(path)?;
        }
        for (revision, id, layer, path) in rings {
            if !settings.targets.iter().any(|target| target.id == id) || revision.is_some_and(|revision| revision > settings.revision) {
                fs::remove_file(path)?;
            } else if revision.is_some() {
                fs::rename(path, directory.join(format!("{id}.{layer}")))?;
            }
        }
        let mut state = State {
            revision: settings.revision,
            next: settings.next,
            minute: now - now % MINUTE,
            keys: 0,
            targets: Vec::new(),
        };
        for target in settings.targets {
            let rings = Rings::open(LAYERS.map(|layer| directory.join(format!("{}.{layer}", target.id))), now)?;
            rings.recover(now)?;
            state.add(target, rings);
        }
        Ok(Self {
            directory,
            state: Mutex::new(state),
            write: Mutex::default(),
            events,
            failing: AtomicBool::new(false),
        })
    }

    fn list(&self, after: u64, now: u64) -> io::Result<LatencyState> {
        let (mut view, rings) = {
            let state = lock(&self.state);
            (state.view(now), state.targets.iter().map(|target| target.rings.clone()).collect::<Vec<_>>())
        };
        for (row, rings) in view.rows.iter_mut().zip(rings) {
            row.recent = read(&rings.fine, after.max(now.saturating_sub(HOUR)), now)?.1;
        }
        Ok(view)
    }

    fn history(&self, id: u32, layer: LatencyLayer, after: u64, now: u64) -> Result<LatencyHistory, ManageError> {
        let rings = lock(&self.state)
            .targets
            .iter()
            .find(|target| target.settings.id == id)
            .map(|target| target.rings.clone())
            .ok_or(ManageError::NotFound)?;
        let (epoch, points) = match layer {
            LatencyLayer::Fine => read(&rings.fine, after, now),
            LatencyLayer::Coarse => read(&rings.coarse, after, now),
        }
        .map_err(file_error)?;
        Ok(LatencyHistory {
            now,
            epoch,
            points,
            more: false,
        })
    }

    fn set(&self, revision: u64, mut targets: Vec<LatencyTarget>, now: u64) -> Result<LatencyState, ManageError> {
        normalize(&mut targets);
        if !valid(&targets) {
            return Err(ManageError::Invalid);
        }
        let _write = lock(&self.write);
        let mut fresh = Vec::new();
        let next = {
            let state = lock(&self.state);
            if state.revision != revision {
                return Err(ManageError::Conflict);
            }
            let mut next = state.next;
            for target in &mut targets {
                let old = state.targets.iter().find(|old| old.settings.id == target.id).map(|old| &old.settings);
                if target.id == 0 {
                    target.id = next;
                    next += 1;
                } else if old.is_none() {
                    return Err(ManageError::Invalid);
                }
                if old.is_none_or(|old| old.address != target.address || old.method != target.method) {
                    fresh.push(target.id);
                }
            }
            next
        };
        let settings = Settings {
            revision: now.max(revision + 1),
            next,
            targets,
        };
        let file = |id, layer| self.directory.join(format!("{id}.{layer}"));
        let pending = |id, layer| self.directory.join(format!("{id}.{layer}.{}", settings.revision));
        let made = fresh
            .iter()
            .map(|&id| Ok((id, Rings::open(LAYERS.map(|layer| pending(id, layer)), now)?)))
            .collect::<io::Result<HashMap<_, _>>>()
            .and_then(|rings| {
                disk::write(&self.directory.join(SETTINGS), &serde_json::to_vec(&settings)?)?;
                Ok(rings)
            });
        let ids = |ids: &[u32]| ids.iter().flat_map(|&id| LAYERS.map(|layer| (id, layer))).collect::<Vec<_>>();
        let mut rings = made.map_err(|error| {
            for (id, layer) in ids(&fresh) {
                let _ = fs::remove_file(pending(id, layer));
            }
            file_error(error)
        })?;
        for (id, layer) in ids(&fresh) {
            if let Err(error) = fs::rename(pending(id, layer), file(id, layer)) {
                log(format_args!("rokan-agent: latency files: {error}"));
            }
        }
        let (view, removed) = {
            let mut state = lock(&self.state);
            let mut old = std::mem::take(&mut state.targets);
            state.revision = settings.revision;
            state.next = settings.next;
            let removed: Vec<_> = old
                .iter()
                .map(|old| old.settings.id)
                .filter(|id| !settings.targets.iter().any(|target| target.id == *id))
                .collect();
            for target in settings.targets {
                if let Some(rings) = rings.remove(&target.id) {
                    state.add(target, rings);
                } else if let Some(i) = old.iter().position(|old| old.settings.id == target.id) {
                    let kept = old.swap_remove(i);
                    state.targets.push(Target { settings: target, ..kept });
                }
            }
            (state.view(now), removed)
        };
        for (id, layer) in ids(&removed) {
            if let Err(error) = fs::remove_file(file(id, layer)) {
                log(format_args!("rokan-agent: latency files: {error}"));
            }
        }
        let _ = self.events.send(Event::Changed);
        Ok(view)
    }

    fn measure(&self, changes: &Receiver<Event>) {
        let mut pinger = Pinger::new();
        let mut changed = true;
        let mut active = false;
        loop {
            for (key, name) in self.lookups(Instant::now()) {
                let events = self.events.clone();
                let lookup = thread::Builder::new().spawn(move || events.send(Event::Resolved(key, rokan_probe::address(&name))));
                if let Err(error) = lookup {
                    log(format_args!("rokan-agent: latency lookup: {error}"));
                    self.resolved(key, Err(RouteFault::Resolve), Instant::now());
                }
            }
            if std::mem::take(&mut changed) {
                let endpoints = self.endpoints();
                active = !endpoints.is_empty();
                pinger.set(endpoints);
            }
            let (outcomes, event) = if active {
                (pinger.poll(TURN), changes.try_recv().ok())
            } else if lock(&self.state).targets.is_empty() {
                (Vec::new(), changes.recv().ok())
            } else {
                (Vec::new(), changes.recv_timeout(TURN).ok())
            };
            self.count(outcomes, now());
            for event in event.into_iter().chain(changes.try_iter()) {
                changed = true;
                if let Event::Resolved(key, found) = event {
                    self.resolved(key, found, Instant::now());
                }
            }
        }
    }

    fn lookups(&self, now: Instant) -> Vec<(u64, String)> {
        lock(&self.state)
            .targets
            .iter_mut()
            .filter_map(|target| {
                target.lookup.take_if(|due| *due <= now)?;
                Some((target.key, target.settings.address.clone()))
            })
            .collect()
    }

    fn resolved(&self, key: u64, found: Result<IpAddr, RouteFault>, now: Instant) {
        let mut state = lock(&self.state);
        let Some(target) = state.targets.iter_mut().find(|target| target.key == key) else {
            return;
        };
        target.lookup = Some(now + if found.is_ok() { REFRESH } else { RETRY });
        if found.ok() != target.address || found.is_err() {
            target.address = found.ok();
            target.fault = found.err();
            target.last = None;
        }
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        let state = lock(&self.state);
        let endpoint = |target: &Target| {
            Some(Endpoint {
                key: target.key,
                address: target.address?,
                method: target.settings.method,
            })
        };
        state.targets.iter().filter_map(endpoint).collect()
    }

    fn count(&self, outcomes: Vec<(u64, Outcome)>, now: u64) {
        let minute = now - now % MINUTE;
        let mut state = lock(&self.state);
        let ended = std::mem::replace(&mut state.minute, minute);
        let mut written = Vec::new();
        if minute != ended {
            for target in &mut state.targets {
                let mut point = std::mem::take(&mut target.tally).point(ended);
                if minute < ended {
                    target.rings.cut.fetch_min(now, Ordering::Relaxed);
                    point = None;
                }
                written.push((target.rings.clone(), point));
            }
        }
        for (key, outcome) in outcomes {
            let Some(target) = state.targets.iter_mut().find(|target| target.key == key) else {
                continue;
            };
            target.last = None;
            target.fault = None;
            match outcome {
                Outcome::Received(delay) => {
                    let delay = delay.as_micros() as u32;
                    target.tally.add(delay);
                    target.last = Some(delay);
                }
                Outcome::Lost => target.tally.lost += 1,
                Outcome::Fault(fault) => target.fault = Some(fault),
            }
        }
        drop(state);
        let wrote = written.iter().any(|(_, point)| point.is_some());
        let results: Vec<_> = written.into_iter().map(|(rings, point)| rings.end_minute(ended, point, now)).collect();
        if let Some(error) = results.into_iter().find_map(Result::err) {
            if !self.failing.swap(true, Ordering::Relaxed) {
                log(format_args!("rokan-agent: latency history: {error}"));
            }
        } else if wrote {
            self.failing.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use rokan_collect::REPLY_LIMIT;
    use tempfile::TempDir;

    use super::*;

    const T: u64 = 1_765_000_800;

    struct Fixture {
        dir: TempDir,
        latency: Latency,
        _changes: Receiver<Event>,
    }

    impl Fixture {
        fn new() -> Self {
            Self::open(tempfile::tempdir().unwrap(), T)
        }

        fn open(dir: TempDir, now: u64) -> Self {
            let (events, changes) = mpsc::channel();
            Self {
                latency: Latency::load(dir.path().join("latency"), events, now).unwrap(),
                dir,
                _changes: changes,
            }
        }

        fn restart(self, now: u64) -> Self {
            drop(self.latency);
            Self::open(self.dir, now)
        }

        fn set(&self, targets: &[LatencyTarget]) -> Result<Vec<LatencyTarget>, ManageError> {
            let revision = lock(&self.latency.state).revision;
            let state = self.latency.set(revision, targets.to_vec(), T)?;
            Ok(state.rows.into_iter().map(|row| row.target).collect())
        }

        fn key(&self, id: u32) -> u64 {
            let state = lock(&self.latency.state);
            state.targets.iter().find(|target| target.settings.id == id).unwrap().key
        }

        fn probes(&self, id: u32, now: u64, delays: &[u64]) {
            let key = self.key(id);
            let outcome = |&ms: &u64| {
                let outcome = if ms == LOST {
                    Outcome::Lost
                } else {
                    Outcome::Received(Duration::from_millis(ms))
                };
                (key, outcome)
            };
            self.latency.count(delays.iter().map(outcome).collect(), now);
        }

        fn minutes(&self, id: u32, from: u64, count: u64, delays: &[u64]) {
            for at in (0..count).map(|i| from + i * MINUTE) {
                self.probes(id, at + 30, delays);
                self.latency.count(Vec::new(), at + MINUTE);
            }
        }

        fn points(&self, id: u32, layer: LatencyLayer, now: u64) -> Vec<LatencyPoint> {
            self.latency.history(id, layer, 0, now).unwrap().points
        }

        fn epochs(&self, id: u32) -> [u64; 2] {
            [Fine, Coarse].map(|layer| self.latency.history(id, layer, 0, T).unwrap().epoch)
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.dir.path().join("latency"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        fn row(&self) -> LatencyRow {
            self.latency.list(0, T).unwrap().rows.remove(0)
        }
    }

    use LatencyLayer::{Coarse, Fine};
    const LOST: u64 = u64::MAX;

    fn target(id: u32, address: &str) -> LatencyTarget {
        LatencyTarget {
            id,
            address: address.into(),
            host: None,
            label: None,
            method: RouteMethod::Icmp,
            alert_loss: None,
            alert_delay: None,
        }
    }

    fn point(at: u64, counts: [u16; 2], [min, average, max, jitter]: [u32; 4]) -> LatencyPoint {
        LatencyPoint {
            at,
            received: counts[0],
            lost: counts[1],
            min,
            average,
            max,
            jitter,
        }
    }

    fn ats(points: &[LatencyPoint]) -> Vec<u64> {
        points.iter().map(|point| (point.at - T) / MINUTE).collect()
    }

    #[test]
    fn a_minute_counts_what_finished_in_it() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        f.probes(1, T + 5, &[10, 14]);
        f.probes(1, T + 59, &[LOST, 11, 12]);
        assert_eq!(f.row().last, Some(12_000));
        assert_eq!(f.points(1, Fine, T + 59), []);
        f.probes(1, T + 60, &[LOST, LOST]);
        assert_eq!(f.row().last, None);
        f.latency.count(vec![(1, Outcome::Fault(RouteFault::Network))], T + 120);
        assert_eq!(f.row().fault, Some(RouteFault::Network));
        f.probes(1, T + 180, &[7]);
        assert_eq!((f.row().fault, f.row().last), (None, Some(7000)));
        f.latency.count(Vec::new(), T + 240);
        let expected = [
            point(T, [4, 1], [10_000, 11_750, 14_000, 2667]),
            point(T + 60, [0, 2], [0; 4]),
            point(T + 180, [1, 0], [7000, 7000, 7000, 0]),
        ];
        assert_eq!(f.points(1, Fine, T + 240), expected);
        assert_eq!(f.latency.list(T, T + 240).unwrap().rows[0].recent, expected[1..]);
        assert_eq!(f.latency.list(0, T + HOUR + 60).unwrap().rows[0].recent, expected[2..]);
    }

    #[test]
    fn half_an_hour_weighs_its_minutes() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        f.minutes(1, T, 1, &[10, 20]);
        f.minutes(1, T + 60, 1, &[30, LOST]);
        f.minutes(1, T + 120, 1, &[10, 10, 40]);
        f.minutes(1, T + 180, 26, &[20, 22]);
        f.probes(1, T + HALF - 1, &[20, 22]);
        assert_eq!(f.points(1, Coarse, T + HALF - 1), []);
        f.latency.count(Vec::new(), T + HALF);
        assert_eq!(f.points(1, Coarse, T + HALF), [point(T, [60, 1], [10_000, 20_900, 40_000, 3133])]);
    }

    #[test]
    fn a_restart_keeps_the_minutes_and_completes_the_half_hour() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        f.minutes(1, T, 10, &[10, 10]);
        f.probes(1, T + 630, &[90]);
        let f = f.restart(T + 640);
        f.probes(1, T + 650, &[10]);
        f.latency.count(Vec::new(), T + 660);
        f.minutes(1, T + 660, 4, &[10, 10]);
        assert_eq!(f.points(1, Fine, T + 900).len(), 15);
        assert_eq!(f.points(1, Fine, T + 900)[10], point(T + 600, [1, 0], [10_000, 10_000, 10_000, 0]));

        let f = f.restart(T + 3 * HALF + 30);
        let folded = [point(T, [29, 0], [10_000, 10_000, 10_000, 0])];
        assert_eq!(f.points(1, Coarse, T + 3 * HALF + 30), folded);
        let epochs = f.epochs(1);
        let f = f.restart(T + 3 * HALF + 40);
        assert_eq!((f.points(1, Coarse, T + 3 * HALF + 40).as_slice(), f.epochs(1)), (&folded[..], epochs));
    }

    #[test]
    fn a_clock_set_back_leaves_no_future_in_either_layer() {
        for restart in [false, true] {
            let mut f = Fixture::new();
            f.set(&[target(0, "192.0.2.1")]).unwrap();
            f.minutes(1, T, 95, &[10, 10]);
            assert_eq!(ats(&f.points(1, Coarse, T + 95 * 60)), [0, 30, 60]);
            f.probes(1, T + 95 * 60 + 5, &[80]);
            let epochs = f.epochs(1);
            let back = T + 35 * 60 + 20;
            if restart {
                f = f.restart(back);
            }
            f.probes(1, back, &[50]);
            assert!(f.epochs(1).iter().zip(epochs).all(|(new, old)| *new > old));
            for now in [back, T + 95 * 60] {
                assert_eq!(ats(&f.points(1, Fine, now)), (0..=35).collect::<Vec<_>>(), "{restart}");
                assert_eq!(ats(&f.points(1, Coarse, now)), [0], "{restart}");
            }
            f.latency.count(Vec::new(), T + 36 * 60);
            f.minutes(1, T + 36 * 60, 24, &[20, 20]);
            let points = f.points(1, Fine, T + HOUR);
            assert_eq!(points[35], point(T + 35 * 60, [2, 0], [10_000, 10_000, 10_000, 0]));
            let expected = point(T + HALF, [60, 0], [10_000, 18_000, 20_000, 0]);
            assert_eq!(f.points(1, Coarse, T + HOUR)[1..], [expected]);
        }
    }

    #[test]
    fn a_clock_set_forward_leaves_a_gap() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        f.minutes(1, T, 5, &[10]);
        f.probes(1, T + 310, &[10]);
        let day = T + 86_400;
        f.probes(1, day + 70, &[20]);
        f.latency.count(Vec::new(), day + 120);
        assert_eq!(ats(&f.points(1, Fine, day + 120)), [0, 1, 2, 3, 4, 5, 1441]);
        assert_eq!(f.points(1, Coarse, day + 120), [point(T, [6, 0], [10_000, 10_000, 10_000, 0])]);

        f.probes(1, T + 400, &[10]);
        f.latency.count(Vec::new(), T + 420);
        f.latency.count(Vec::new(), T + HALF);
        assert_eq!(ats(&f.points(1, Fine, day + 120)), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(f.points(1, Coarse, day + 120), [point(T, [7, 0], [10_000, 10_000, 10_000, 0])]);
    }

    #[test]
    fn a_name_without_an_address_is_not_measured() {
        let f = Fixture::new();
        f.set(&[target(0, "a.test"), target(0, "192.0.2.9"), target(0, "224.0.0.1")]).unwrap();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let ip = IpAddr::from([192, 0, 2, 1]);
        let keys = || f.latency.endpoints().iter().map(|end| end.key).collect::<Vec<_>>();
        assert_eq!(f.latency.list(0, T).unwrap().rows[2].fault, Some(RouteFault::Address));
        assert_eq!(f.latency.lookups(at(1)), [(1, "a.test".to_owned())]);
        assert_eq!(f.latency.lookups(at(700)), []);
        assert_eq!(keys(), [2]);

        f.latency.resolved(1, Ok(ip), at(1));
        assert_eq!(f.latency.endpoints()[0].address, ip);
        f.minutes(1, T, 2, &[10]);
        assert_eq!((f.row().address, f.row().fault, f.row().last), (Some(ip), None, Some(10_000)));
        assert_eq!(f.latency.lookups(at(600)), []);
        assert_eq!(f.latency.lookups(at(601)).len(), 1);
        assert_eq!(keys(), [1, 2]);

        f.latency.resolved(1, Err(RouteFault::Resolve), at(605));
        assert_eq!((f.row().address, f.row().fault, f.row().last), (None, Some(RouteFault::Resolve), None));
        assert_eq!(keys(), [2]);
        f.latency.count(Vec::new(), T + 300);
        assert_eq!(ats(&f.points(1, Fine, T + 300)), [0, 1]);
        assert_eq!(f.latency.lookups(at(664)), []);
        assert_eq!(f.latency.lookups(at(665)).len(), 1);
        f.latency.resolved(1, Ok(ip), at(666));
        assert_eq!((f.row().fault, keys()), (None, vec![1, 2]));
    }

    #[test]
    fn a_set_changes_only_what_it_names() {
        let f = Fixture::new();
        let mut targets = f.set(&[target(0, "192.0.2.1"), target(0, "192.0.2.2"), target(0, "192.0.2.3")]).unwrap();
        assert_eq!(targets.iter().map(|target| target.id).collect::<Vec<_>>(), [1, 2, 3]);
        for id in 1..=3 {
            f.minutes(id, T + u64::from(id) * 60, 1, &[10]);
        }
        for id in 1..=3 {
            f.probes(id, T + 250, &[10]);
        }
        let old = f.key(2);
        targets[0].alert_loss = Some(10);
        targets[1].address = "192.0.2.22".into();
        targets.remove(2);
        targets.push(target(0, "192.0.2.4"));
        let set = f.set(&targets).unwrap();
        assert_eq!(set.iter().map(|target| target.id).collect::<Vec<_>>(), [1, 2, 4]);
        assert_eq!(set[0].alert_loss, Some(10));
        assert_eq!(f.files(), ["1.coarse", "1.fine", "2.coarse", "2.fine", "4.coarse", "4.fine", "settings"]);

        f.latency.count(vec![(old, Outcome::Received(Duration::from_millis(90)))], T + 255);
        f.probes(1, T + 260, &[30]);
        f.latency.count(Vec::new(), T + 300);
        let check = |f: &Fixture| {
            assert_eq!(f.points(1, Fine, T + 300)[1..], [point(T + 240, [2, 0], [10_000, 20_000, 30_000, 20_000])]);
            assert_eq!(f.points(2, Fine, T + 300), []);
            assert_eq!(f.latency.history(3, Fine, 0, T).unwrap_err(), ManageError::NotFound);
        };
        check(&f);
        let f = f.restart(T + 310);
        check(&f);
        let state = f.latency.list(0, T + 310).unwrap();
        assert_eq!(state.rows.into_iter().map(|row| row.target).collect::<Vec<_>>(), set);
        assert_eq!((state.revision, f.set(&[target(0, "192.0.2.3")]).unwrap()[0].id), (T + 1, 5));
        #[cfg(unix)]
        for name in f.files() {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(f.dir.path().join("latency").join(name)).unwrap().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn the_second_of_two_editors_is_refused() {
        let f = Fixture::new();
        f.latency.set(0, vec![target(0, "192.0.2.1")], T).unwrap();
        let files = f.files();
        assert_eq!(f.latency.set(0, vec![target(0, "192.0.2.2")], T), Err(ManageError::Conflict));
        assert_eq!((f.row().target, f.files()), (target(1, "192.0.2.1"), files));

        let held = f.latency.list(0, T).unwrap().revision;
        let again = Fixture::new();
        again.latency.set(0, vec![target(0, "192.0.2.2")], T + 60).unwrap();
        assert_eq!(again.latency.set(held, vec![target(1, "192.0.2.1")], T + 60), Err(ManageError::Conflict));
        assert_eq!(again.row().target, target(1, "192.0.2.2"), "installed again");
    }

    #[test]
    fn a_full_disk_changes_nothing() {
        let ring = format!("2.coarse.{}/x", T + 1);
        for name in ["settings.fail-write", ring.as_str()] {
            let f = Fixture::new();
            f.set(&[target(0, "192.0.2.1")]).unwrap();
            f.minutes(1, T, 1, &[10]);
            let block = f.dir.path().join("latency").join(name);
            fs::create_dir_all(block.parent().unwrap()).unwrap();
            fs::write(&block, "").unwrap();
            let before = (f.latency.list(0, T + 60).unwrap(), fs::read(f.dir.path().join("latency/settings")).unwrap());
            assert_eq!(before.0.rows[0].recent.len(), 1);
            let targets = [target(1, "192.0.2.11"), target(0, "192.0.2.2")];
            assert!(matches!(f.set(&targets), Err(ManageError::Failed { .. })), "{name}");
            let after = (f.latency.list(0, T + 60).unwrap(), fs::read(f.dir.path().join("latency/settings")).unwrap());
            assert_eq!(before, after);
            assert!(
                !f.files()
                    .iter()
                    .any(|file| file.ends_with(&format!(".{}", T + 1)) && !name.starts_with(file.as_str()))
            );
        }
    }

    #[test]
    fn a_start_finishes_or_drops_an_interrupted_set() {
        for written in [true, false] {
            let f = Fixture::new();
            f.set(&[target(0, "192.0.2.1")]).unwrap();
            f.minutes(1, T, 1, &[10]);
            let directory = f.dir.path().join("latency");
            for layer in LAYERS {
                let pending = directory.join(format!("1.{layer}.{}", T + 1));
                fs::rename(directory.join(format!("1.{layer}")), &pending).unwrap();
            }
            Rings::open(LAYERS.map(|layer| directory.join(format!("1.{layer}"))), T).unwrap();
            fs::write(directory.join(format!("8.fine.{}", T + 1)), "").unwrap();
            fs::write(directory.join(".rokan-1-1"), "").unwrap();
            if written {
                let settings = fs::read_to_string(directory.join(SETTINGS)).unwrap();
                fs::write(
                    directory.join(SETTINGS),
                    settings.replace(&format!(r#""revision":{T}"#), &format!(r#""revision":{}"#, T + 1)),
                )
                .unwrap();
            }
            let f = f.restart(T + 90);
            assert_eq!(f.files(), ["1.coarse", "1.fine", "settings"]);
            assert_eq!(f.points(1, Fine, T + 90).len(), usize::from(written));
            assert_eq!(f.set(&[target(0, "192.0.2.2")]).unwrap()[0].id, 9);
        }
    }

    #[test]
    fn the_newest_committed_ring_wins() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        let directory = f.dir.path().join("latency");
        for (revision, count) in [(9, 1), (10, 2), (11, 3)] {
            let rings = Rings::open(LAYERS.map(|layer| directory.join(format!("1.{layer}.{revision}"))), T).unwrap();
            for i in 0..count {
                rings.fine.write(&Layer(point(T + i * MINUTE, [1, 0], [1, 1, 1, 0]))).unwrap();
            }
        }
        for (revision, points) in [(10, 2), (12, 3)] {
            let settings = fs::read_to_string(directory.join(SETTINGS)).unwrap();
            let settings = settings.replace(&format!(r#""revision":{T},"#), &format!(r#""revision":{revision},"#));
            let other = tempfile::tempdir().unwrap();
            let copy = other.path().join("latency");
            disk::folder(&copy).unwrap();
            for name in f.files() {
                fs::copy(directory.join(&name), copy.join(&name)).unwrap();
            }
            fs::write(copy.join(SETTINGS), settings).unwrap();
            let f = Fixture::open(other, T + 300);
            assert_eq!(f.files(), ["1.coarse", "1.fine", "settings"]);
            assert_eq!(f.points(1, Fine, T + 300).len(), points, "{revision}");
        }
    }

    #[test]
    fn damaged_settings_are_kept_aside() {
        for (from, to) in [("}", ""), (r#""id":2"#, r#""id":1"#), (r#""id":2"#, r#""id":0"#)] {
            let f = Fixture::new();
            f.set(&[target(0, "192.0.2.1"), target(0, "192.0.2.2")]).unwrap();
            let path = f.dir.path().join("latency/settings");
            let damaged = fs::read_to_string(&path).unwrap().replace(from, to);
            fs::write(&path, &damaged).unwrap();
            let f = f.restart(T).restart(T);
            assert_eq!(f.files(), ["settings", "settings.unreadable"]);
            assert_eq!(fs::read_to_string(f.dir.path().join("latency/settings.unreadable")).unwrap(), damaged);
            assert_eq!(f.latency.list(0, T).unwrap().rows, []);
            assert_eq!(f.set(&[target(0, "192.0.2.1")]).unwrap()[0].id, 3);
            assert_eq!(f.restart(T).files(), ["3.coarse", "3.fine", "settings", "settings.unreadable"]);
        }
    }

    #[test]
    fn a_failed_read_of_the_settings_touches_nothing() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        let directory = f.dir.path().join("latency");
        fs::rename(directory.join(SETTINGS), directory.join("settings.bak")).unwrap();
        fs::create_dir(directory.join(SETTINGS)).unwrap();
        fs::write(directory.join("9.fine.1"), "").unwrap();
        let files = f.files();
        assert!(Latency::load(directory, mpsc::channel().0, T).is_err());
        assert_eq!(f.files(), files);
    }

    #[test]
    fn a_start_leaves_the_files_of_others() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        let foreign = ["1.fine.1.old", "1.fine.bak", "9.medium", "notes", "settings.bak"];
        for name in foreign.iter().chain(&["9.fine", "9.coarse.7"]) {
            fs::write(f.dir.path().join("latency").join(name), "").unwrap();
        }
        let mut expected = [&foreign[..], &["1.coarse", "1.fine", "settings"]].concat();
        expected.sort();
        assert_eq!(f.restart(T).files(), expected);
    }

    #[test]
    fn an_address_has_one_form() {
        let f = Fixture::new();
        let written = [target(0, "0:0::1"), target(0, "::ffff:192.0.2.1"), target(0, "WWW.Example.org")];
        let mut set = f.set(&written).unwrap();
        assert_eq!(
            set.iter().map(|target| target.address.as_str()).collect::<Vec<_>>(),
            ["::1", "192.0.2.1", "www.example.org"]
        );
        let keys = [1, 2, 3].map(|id| f.key(id));
        for (target, written) in set.iter_mut().zip(written) {
            target.address = written.address;
        }
        f.set(&set).unwrap();
        assert_eq!([1, 2, 3].map(|id| f.key(id)), keys);
    }

    #[test]
    fn a_lasting_write_failure_is_logged_once() {
        if std::env::var_os("ROKAN_TEST_LATENCY_LOG").is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "latency::tests::a_lasting_write_failure_is_logged_once", "--nocapture"])
                .env("ROKAN_TEST_LATENCY_LOG", "1")
                .output()
                .unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{stderr}");
            assert_eq!(stderr.matches("rokan-agent: latency history: ").count(), 2, "{stderr}");
            return;
        }
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1"), target(0, "192.0.2.2"), target(0, "192.0.2.3")]).unwrap();
        let broken = ["1.fine", "3.fine"].map(|name| f.dir.path().join("latency").join(name));
        let minutes = |from| {
            for minute in from..from + 3 {
                for id in 1..=3 {
                    f.probes(id, T + minute * MINUTE + 30, &[10]);
                }
                f.latency.count(Vec::new(), T + (minute + 1) * MINUTE);
            }
        };
        for from in [0, 6] {
            let content = broken.each_ref().map(|path| fs::read(path).unwrap());
            for path in &broken {
                fs::write(path, "").unwrap();
            }
            minutes(from);
            for (path, content) in broken.iter().zip(content) {
                fs::write(path, content).unwrap();
            }
            minutes(from + 3);
        }
    }

    #[test]
    fn invalid_targets_are_refused() {
        let f = Fixture::new();
        f.set(&[target(0, "192.0.2.1")]).unwrap();
        let with = |change: fn(&mut LatencyTarget)| {
            let mut target = target(0, "a.test");
            change(&mut target);
            target
        };
        let accepted = [
            with(|t| t.address = "a".repeat(253)),
            with(|t| (t.address, t.host) = ("b.test".into(), Some("a-Z09".repeat(12)))),
            with(|t| (t.address, t.label) = ("c.test".into(), Some("名".repeat(64)))),
            with(|t| (t.alert_loss, t.method) = (Some(100), RouteMethod::Tcp { port: 1 })),
        ];
        let mut many: Vec<_> = (1..=33).map(|n| target(0, &format!("192.0.2.{n}"))).collect();
        for refused in [
            vec![with(|t| t.address.clear())],
            vec![with(|t| t.address = "a".repeat(254))],
            vec![with(|t| t.address = "a b".into())],
            vec![with(|t| t.address = "a\u{7f}".into())],
            vec![with(|t| t.method = RouteMethod::Tcp { port: 0 })],
            vec![with(|t| t.host = Some("a_b".into()))],
            vec![with(|t| t.host = Some("a".repeat(65)))],
            vec![with(|t| t.host = Some(String::new()))],
            vec![with(|t| t.label = Some("a".repeat(65)))],
            vec![with(|t| t.label = Some("a\nb".into()))],
            vec![with(|t| (t.host, t.label) = (Some("a".into()), Some("b".into())))],
            vec![with(|t| t.alert_loss = Some(0))],
            vec![with(|t| t.alert_loss = Some(101))],
            vec![target(0, "a.test"), target(0, "A.test")],
            vec![target(0, "::1"), target(0, "0:0:0:0:0:0:0:1")],
            vec![target(0, "192.0.2.1"), target(0, "::ffff:192.0.2.1")],
            vec![target(1, "192.0.2.1"), target(1, "192.0.2.2")],
            vec![target(2, "192.0.2.1")],
            many.clone(),
        ] {
            assert_eq!(f.set(&refused), Err(ManageError::Invalid), "{refused:?}");
        }
        many.pop();
        for targets in [accepted.to_vec(), many] {
            assert_eq!(f.set(&targets).unwrap().len(), targets.len());
        }
    }

    #[test]
    fn a_full_layer_fits_into_a_reply() {
        let dir = tempfile::tempdir().unwrap();
        let rings = Rings::open(LAYERS.map(|layer| dir.path().join(layer)), T).unwrap();
        let count = Layer::<true>::CAPACITY;
        for i in 0..count {
            rings.fine.write(&Layer(point(T - i * MINUTE, [u16::MAX; 2], [u32::MAX; 4]))).unwrap();
        }
        let (epoch, points) = read(&rings.fine, 0, T).unwrap();
        assert_eq!(points.len() as u64, count);
        let data = LatencyHistory {
            now: T,
            epoch,
            points,
            more: false,
        };
        let reply = ManageReply::Data { data, truncated: false }.encode().unwrap();
        assert!(reply.len() < REPLY_LIMIT / 2, "{}", reply.len());
        assert!(Layer::<false>::CAPACITY < count);
    }

    #[test]
    #[cfg(unix)]
    fn latency_answers_through_the_socket() {
        use crate::serve::tests::{ask, client, setup};
        use rokan_collect::Head;

        let (dir, _ring, mut server) = setup(crate::LIMITS, Vec::new);
        let request = |name: &str, body: &str| format!("{name} {}\n{body}", body.len()).into_bytes();
        let list = request("manage.latency_list", r#"{"after":0}"#);
        assert_eq!(ask(&mut client(&server), &list).1, br#"{"error":"unavailable"}"#);

        while Arc::get_mut(&mut server).is_none() {
            thread::yield_now();
        }
        Arc::get_mut(&mut server).unwrap().manager.latency = Some(start(dir.path()).unwrap());
        let mut stream = client(&server);
        let set = request(
            "manage.latency_set",
            r#"{"revision":0,"targets":[{"id":0,"address":"127.0.0.1","method":"icmp"}]}"#,
        );
        let mut state = |request: &[u8]| {
            let (head, body) = ask(&mut stream, request);
            assert_eq!(head, Head::Ok(body.len()));
            ManageReply::<LatencyState>::decode(&body).unwrap()
        };
        let ManageReply::Data { data, .. } = state(&set) else { panic!() };
        assert_eq!(data.rows[0].target.id, 1);
        let clear = request("manage.latency_set", &format!(r#"{{"revision":{},"targets":[]}}"#, data.revision));
        assert_eq!(state(&set), ManageReply::Error(ManageError::Conflict));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let ManageReply::Data { data, .. } = state(&list) else { panic!() };
            let row = &data.rows[0];
            if row.last.is_some() || row.fault == Some(RouteFault::Denied) {
                break;
            }
            assert!(Instant::now() < deadline, "{row:?}");
            thread::sleep(Duration::from_millis(50));
        }
        let history = request("manage.latency_history", r#"{"id":1,"layer":"fine","after":0}"#);
        let body = ask(&mut stream, &history).1;
        let Ok(ManageReply::Data { data, .. }) = ManageReply::<LatencyHistory>::decode(&body) else {
            panic!()
        };
        assert!(data.points.iter().all(|point| point.at <= data.now && point.received > 0));
        assert!(matches!(ManageReply::<LatencyState>::decode(&ask(&mut stream, &clear).1), Ok(ManageReply::Data { data, .. }) if data.rows.is_empty()));
    }

    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn latency_cost() {
        let seconds = std::env::var("ROKAN_LATENCY_SECONDS").map_or(600, |text| text.parse().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let latency = start(dir.path()).unwrap();
        let measure = || {
            let cpu = || {
                let mut usage = unsafe { std::mem::zeroed::<libc::rusage>() };
                unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
                let time = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
                time(usage.ru_utime) + time(usage.ru_stime)
            };
            let before = cpu();
            thread::sleep(Duration::from_secs(seconds));
            let status = fs::read_to_string("/proc/self/status").unwrap();
            let resident = status.lines().find(|line| line.starts_with("VmRSS")).unwrap().to_owned();
            let used = cpu() - before;
            println!("cpu {used:.3} s in {seconds} s, {:.3} %; {resident}", used / seconds as f64 * 100.0);
        };
        measure();
        latency.set(0, (1..=32).map(|n| target(0, &format!("127.0.0.{n}"))).collect(), now()).unwrap();
        measure();
        let state = latency.list(0, now()).unwrap();
        let sum = |value: fn(&LatencyPoint) -> u16| -> u32 { state.rows.iter().flat_map(|row| &row.recent).map(|p| u32::from(value(p))).sum() };
        println!("received {}, lost {}", sum(|p| p.received), sum(|p| p.lost));
        assert!(state.rows.iter().all(|row| row.last.is_some()));
    }
}
