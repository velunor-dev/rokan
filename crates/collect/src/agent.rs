//! Agent wire formats. Treat input as untrusted and check ASCII decimal lengths before reading
//! bodies. Preserve request framing, agent.status and agent.upgrade across automatic upgrades.
//! Keep the fixture that pins these formats unchanged.
//!
//! Requests use `module.operation <length>\n` (at most REQUEST_LIMIT bytes, newline included)
//! followed by exactly that many bytes of JSON, or no body for parameterless requests.
//! Encoded management bodies may contain credentials. Debug shows only framing metadata.
//! Consume unknown bodies to preserve alignment. Replies use ok plus byte length or error plus
//! a lowercase word, terminated by LF. An empty success ends a follow.
//!
//! History starts with now and epoch. Keep only strictly increasing points through now,
//! skipping invalid rows. Times are Unix seconds, shares permille, load hundredths and rates
//! bytes per second.
//!
//! Neutral readings and configurations use space-separated records with octal-escaped strings.
//! Missing fields use `-`, present but empty reading lists use `[]`. A literal disk model `-`
//! is written as `\055`. Unknown record types are skipped, malformed known records fail decoding.
//! GPU rows carry a fraction and byte counts on every platform.
//!
//! `process.list` returns boot, uptime in ms, namespace and row count, then one row per unique pid.
//! Listings are limited to 16,384 rows and 1.5 MiB. Encoding returns empty on overflow, never a
//! partial listing. The signal body limit includes the full Linux boot UUID and 64-bit counters.
//!
//! WINDOWS_PROGRAM_SDDL and WINDOWS_DATA_SDDL protect the agent's folders on Windows. The script that uploads the
//! agent and the agent's own `install` both apply them.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::str::FromStr;

use crate::desktop::DesktopRequest;
use crate::disks::{escape, unescape};
use crate::manage::ManageRequest;
pub use crate::process::{decode_signal_request, encode_signal_request};
use crate::{Counters, Cpu, CpuTimes, Disk, Gpu, Info, InfoDisk, Interface, Memory, Reading, Summary, Virtualization, decimal};
use crate::{Listing, Process, Signalled};

const PROCESS_LIMIT: usize = 16_384;
pub const SIGNAL_LIMIT: usize = 160;
pub const AGENT_VERSION: &str = "0.1.1";
pub const PROTOCOL: u32 = 1;
pub const REQUEST_LIMIT: usize = 64;
pub const BODY_LIMIT: usize = 1_048_576;
pub const REPLY_LIMIT: usize = 1_572_864;
pub const WINDOWS_PROGRAM_SDDL: &str = "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
pub const WINDOWS_DATA_SDDL: &str = "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Upgrade {
    pub sha256: String,
    pub path: String,
}

impl Upgrade {
    pub fn decode(body: &[u8]) -> Option<Self> {
        serde_json::from_slice(body).ok()
    }
}

pub fn version(text: &str) -> Option<[u64; 3]> {
    let mut fields = text.split('.');
    let parts = [decimal(fields.next()?)?, decimal(fields.next()?)?, decimal(fields.next()?)?];
    fields.next().is_none().then_some(parts)
}

pub fn newer(candidate: &str, current: &str) -> bool {
    matches!((version(candidate), version(current)), (Some(a), Some(b)) if a > b)
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request").field("name", &self.name()).field("bytes", &self.body_len()).finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Status,
    Reading,
    Info,
    Disks,
    Processes,
    Signal(Vec<u8>),
    History(u64),
    Stop,
    Upgrade(Vec<u8>),
    Manage(&'static str, Vec<u8>),
    Bench(Vec<u8>),
    BenchStatus(u64),
    BenchCancel(u64),
    Desktop(&'static str, Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    after: u64,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    id: u64,
}

pub(crate) fn object<'a, T: serde::Deserialize<'a>>(body: &'a [u8]) -> Option<T> {
    if body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    serde_json::from_slice(body).ok()
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchSpec<'a> {
    #[serde(borrow)]
    pub items: Vec<&'a str>,
    pub dir: std::path::PathBuf,
}

impl<'a> BenchSpec<'a> {
    pub fn encode(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }

    pub fn decode(body: &'a [u8]) -> Option<Self> {
        object(body)
    }
}

impl Request {
    pub fn parse(line: &[u8], read: impl FnOnce(&mut [u8]) -> Option<()>) -> Option<Result<Request, Unknown>> {
        if line.len() > REQUEST_LIMIT {
            return None;
        }
        let (name, length) = std::str::from_utf8(line.strip_suffix(b"\n")?).ok()?.split_once(' ')?;
        let (module, operation) = name.split_once('.')?;
        for part in [module, operation] {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
                return None;
            }
        }
        let length = decimal::<usize>(length)?;
        let limit = match name {
            "agent.status" | "agent.stop" | "monitor.reading" | "monitor.info" | "monitor.disks" | "process.list" => 0,
            "process.signal" => SIGNAL_LIMIT,
            _ => BODY_LIMIT,
        };
        if length > limit {
            return None;
        }
        let mut body = vec![0; length];
        if length != 0 {
            read(&mut body)?;
        }
        Some(Ok(match (module, operation) {
            ("agent", "status") => Self::Status,
            ("agent", "stop") => Self::Stop,
            ("agent", "upgrade") => Self::Upgrade(body),
            ("monitor", "reading") => Self::Reading,
            ("monitor", "info") => Self::Info,
            ("monitor", "disks") => Self::Disks,
            ("monitor", "history") => Self::History(object::<History>(&body)?.after),
            ("process", "list") => Self::Processes,
            ("process", "signal") => Self::Signal(body),
            ("manage", _) => return Some(ManageRequest::parse(name, body)),
            ("desktop", _) => return Some(DesktopRequest::parse(name, body)),
            ("bench", "start") => Self::Bench(body),
            ("bench", "status") => Self::BenchStatus(object::<Run>(&body)?.id),
            ("bench", "cancel") => Self::BenchCancel(object::<Run>(&body)?.id),
            _ => return Some(Err(Unknown)),
        }))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Status => "agent.status",
            Self::Stop => "agent.stop",
            Self::Upgrade(_) => "agent.upgrade",
            Self::Reading => "monitor.reading",
            Self::Info => "monitor.info",
            Self::Disks => "monitor.disks",
            Self::History(_) => "monitor.history",
            Self::Processes => "process.list",
            Self::Signal(_) => "process.signal",
            Self::Manage(name, _) | Self::Desktop(name, _) => name,
            Self::Bench(_) => "bench.start",
            Self::BenchStatus(_) => "bench.status",
            Self::BenchCancel(_) => "bench.cancel",
        }
    }

    pub fn body(&self) -> Vec<u8> {
        match self {
            Self::Upgrade(body) | Self::Manage(_, body) | Self::Desktop(_, body) | Self::Signal(body) | Self::Bench(body) => body.clone(),
            Self::History(after) => format!(r#"{{"after":{after}}}"#).into_bytes(),
            Self::BenchStatus(id) | Self::BenchCancel(id) => format!(r#"{{"id":{id}}}"#).into_bytes(),
            Self::Status | Self::Stop | Self::Reading | Self::Info | Self::Disks | Self::Processes => Vec::new(),
        }
    }

    pub fn body_len(&self) -> usize {
        match self {
            Self::Upgrade(body) | Self::Manage(_, body) | Self::Desktop(_, body) | Self::Signal(body) | Self::Bench(body) => body.len(),
            _ => self.body().len(),
        }
    }

    pub fn line(&self) -> String {
        format!("{} {}\n", self.name(), self.body_len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Head {
    Ok(usize),
    Error(String),
}

impl Head {
    pub fn parse(line: &[u8]) -> Option<Head> {
        match std::str::from_utf8(line).ok()?.split_once(' ')? {
            ("ok", length) => decimal(length).filter(|&length| length <= REPLY_LIMIT).map(Head::Ok),
            ("error", word) => ((1..=16).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_lowercase())).then(|| Head::Error(word.to_owned())),
            _ => None,
        }
    }

    pub fn chunk_len(self) -> Result<Option<usize>, String> {
        match self {
            Head::Ok(0) => Ok(None),
            Head::Ok(length) => Ok(Some(length)),
            Head::Error(word) => Err(word),
        }
    }

    pub fn line(&self) -> String {
        match self {
            Head::Ok(length) => format!("ok {length}\n"),
            Head::Error(word) => format!("error {word}\n"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub protocol: u32,
    pub version: String,
    pub now: u64,
    pub epoch: u64,
    pub step: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Point {
    pub at: u64,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Past {
    pub now: u64,
    pub epoch: u64,
    pub points: Vec<Point>,
}

pub fn encode_status(status: &Status) -> String {
    let Status {
        protocol,
        version,
        now,
        epoch,
        step,
    } = status;
    format!("protocol {protocol}\nversion {version}\nnow {now}\nepoch {epoch}\nstep {step}\n")
}

pub fn decode_status(text: &str) -> Option<Status> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let protocol = decimal(field(lines.next(), "protocol")?)?;
    let version = field(lines.next(), "version")?;
    let now = decimal(field(lines.next(), "now")?)?;
    let epoch = decimal(field(lines.next(), "epoch")?)?;
    let step = decimal(field(lines.next(), "step")?)?;
    let version_ok = (1..=32).contains(&version.len()) && version.bytes().all(|b| b.is_ascii_graphic());
    (version_ok && lines.next().is_none()).then(|| Status {
        protocol,
        version: version.to_owned(),
        now,
        epoch,
        step,
    })
}

pub fn encode_history(now: u64, epoch: u64, points: &[Point]) -> String {
    let mut text = format!("now {now}\nepoch {epoch}\n");
    for Point { at, summary: s } in points {
        let _ = writeln!(
            text,
            "{at} {} {} {} {} {} {} {} {}",
            value(s.cpu),
            value(s.memory),
            value(s.swap),
            value(s.load),
            value(s.rx),
            value(s.tx),
            value(s.read),
            value(s.written)
        );
    }
    text
}

pub fn decode_history(text: &str) -> Option<Past> {
    let mut lines = text.split('\n');
    let now = decimal(field(lines.next(), "now")?)?;
    let epoch = decimal(field(lines.next(), "epoch")?)?;
    let mut points: Vec<Point> = Vec::new();
    for point in lines.filter_map(point) {
        if point.at <= now && points.last().is_none_or(|last| last.at < point.at) {
            points.push(point);
        }
    }
    Some(Past { now, epoch, points })
}

fn field<'a>(line: Option<&'a str>, name: &str) -> Option<&'a str> {
    let (key, value) = line?.split_once(' ')?;
    (key == name).then_some(value)
}

fn value<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

fn point(line: &str) -> Option<Point> {
    let words: Vec<&str> = line.splitn(10, ' ').collect();
    let [at, cpu, memory, swap, load, rx, tx, read, written] = words[..] else {
        return None;
    };
    let share = |word| optional::<u16>(word).filter(|share| share.is_none_or(|share| share <= 1000));
    Some(Point {
        at: decimal(at)?,
        summary: Summary {
            cpu: share(cpu)?,
            memory: share(memory)?,
            swap: share(swap)?,
            load: optional(load)?,
            rx: optional(rx)?,
            tx: optional(tx)?,
            read: optional(read)?,
            written: optional(written)?,
        },
    })
}

fn optional<T: FromStr>(word: &str) -> Option<Option<T>> {
    if word == "-" { Some(None) } else { decimal(word).map(Some) }
}

fn string(word: &str) -> Option<String> {
    if word.is_empty() {
        Some(String::new())
    } else if word.contains('\t') {
        None
    } else {
        unescape(word, true)
    }
}

fn gpu_row(gpu: &Gpu) -> String {
    format!("{} {} {} {}", value(gpu.busy), value(gpu.vram_used), value(gpu.vram_total), escape(&gpu.name))
}

fn gpu(fields: &[&str]) -> Option<Gpu> {
    let &[busy, used, total, name] = fields else { return None };
    let busy = if busy == "-" {
        None
    } else {
        Some(busy.parse::<f32>().ok().filter(|n| (0.0..=1.0).contains(n))?)
    };
    Some(Gpu {
        name: string(name)?,
        busy,
        vram_used: optional(used)?,
        vram_total: optional(total)?,
    })
}

fn counter_row(item: &impl Counters) -> String {
    let (name, first, second) = item.counters();
    format!("{first} {second} {}", escape(name))
}

fn rows<T>(text: &mut String, key: &str, items: &Option<Vec<T>>, row: fn(&T) -> String) {
    match items.as_deref() {
        None => {
            let _ = writeln!(text, "{key} -");
        }
        Some([]) => {
            let _ = writeln!(text, "{key} []");
        }
        Some(items) => {
            for item in items {
                let _ = writeln!(text, "{key} {}", row(item));
            }
        }
    }
}

pub fn encode_reading(reading: &Reading) -> String {
    let mut text = format!("uptime {}\n", value(reading.uptime));
    if let Some(cpu) = &reading.cpu {
        let _ = writeln!(text, "cpu {} {}", cpu.all.idle, cpu.all.total);
        for (id, times) in &cpu.cores {
            let _ = writeln!(text, "core {id} {} {}", times.idle, times.total);
        }
    } else {
        text.push_str("cpu -\n");
    }
    if let Some(m) = &reading.memory {
        let _ = writeln!(text, "mem {} {} {} {}", m.total, m.available, m.swap_total, m.swap_free);
    } else {
        text.push_str("mem -\n");
    }
    if let Some([a, b, c]) = reading.load {
        let _ = writeln!(text, "load {a} {b} {c}");
    } else {
        text.push_str("load -\n");
    }
    rows(&mut text, "net", &reading.net, counter_row);
    rows(&mut text, "io", &reading.io, counter_row);
    rows(&mut text, "gpu", &reading.gpu, gpu_row);
    text
}

fn records<'a>(text: &'a str, keys: &'static [&str]) -> impl Iterator<Item = Vec<&'a str>> {
    text.split_terminator('\n')
        .filter(move |line| keys.contains(&line.split(' ').next().unwrap_or_default()))
        .map(|line| line.splitn(9, ' ').collect())
}

pub fn decode_reading(text: &str) -> Option<Reading> {
    let (mut uptime, mut cpu, mut memory, mut load) = (None, None, None, None);
    let (mut net, mut io, mut cards) = (None, None, None);
    let times = |idle, total| {
        Some(CpuTimes {
            idle: decimal(idle)?,
            total: decimal(total)?,
        })
    };
    for row in records(text, &["uptime", "cpu", "core", "mem", "load", "net", "io", "gpu"]) {
        match row[..] {
            ["uptime", n] => uptime = Some(optional(n)?),
            ["cpu", "-"] => cpu = Some(None),
            ["cpu", idle, total] => {
                cpu = Some(Some(Cpu {
                    all: times(idle, total)?,
                    cores: Vec::new(),
                }))
            }
            ["core", id, idle, total] => cpu.as_mut()?.as_mut()?.cores.push((decimal(id)?, times(idle, total)?)),
            ["mem", "-"] => memory = Some(None),
            ["mem", total, available, swap_total, swap_free] => {
                memory = Some(Some(Memory {
                    total: decimal(total)?,
                    available: decimal(available)?,
                    swap_total: decimal(swap_total)?,
                    swap_free: decimal(swap_free)?,
                }))
            }
            ["load", "-"] => load = Some(None),
            ["load", a, b, c] => {
                let number = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0);
                load = Some(Some([number(a)?, number(b)?, number(c)?]));
            }
            ["net", "-"] => net = Some(None),
            ["net", "[]"] => net = Some(Some(Vec::new())),
            ["net", rx, tx, name] => net.get_or_insert_with(|| Some(Vec::new())).as_mut()?.push(Interface {
                name: string(name)?,
                received: decimal(rx)?,
                sent: decimal(tx)?,
            }),
            ["io", "-"] => io = Some(None),
            ["io", "[]"] => io = Some(Some(Vec::new())),
            ["io", read, written, name] => io.get_or_insert_with(|| Some(Vec::new())).as_mut()?.push(Disk {
                name: string(name)?,
                read: decimal(read)?,
                written: decimal(written)?,
            }),
            ["gpu", "-"] => cards = Some(None),
            ["gpu", "[]"] => cards = Some(Some(Vec::new())),
            ["gpu", ref fields @ ..] => cards.get_or_insert_with(|| Some(Vec::new())).as_mut()?.push(gpu(fields)?),
            _ => return None,
        }
    }
    Some(Reading {
        uptime: uptime?,
        cpu: cpu?,
        memory: memory?,
        load: load?,
        net: net?,
        io: io?,
        gpu: cards?,
    })
}

fn optional_string(text: Option<&str>) -> String {
    match text {
        None => "-".into(),
        Some("-") => "\\055".into(),
        Some(text) => escape(text),
    }
}

pub fn encode_listing(listing: &Listing) -> String {
    let count = listing.processes.len();
    if count > PROCESS_LIMIT || listing.boot.len() > REPLY_LIMIT {
        return String::new();
    }
    let mut text = format!(
        "boot {}\nuptime {}\nspace {}\nprocesses {count}\n",
        escape(&listing.boot),
        listing.uptime_ms,
        value(listing.space)
    );
    for p in &listing.processes {
        if text.len() + p.name.len() + p.command.len() + p.user.as_ref().map_or(0, String::len) > REPLY_LIMIT {
            return String::new();
        }
        let _ = writeln!(
            text,
            "process {} {} {} {} {} {} {} {} {} {} {}",
            p.pid,
            p.parent,
            p.uid,
            p.state,
            p.threads,
            p.resident,
            p.cpu_ms,
            p.started_ms,
            optional_string(p.user.as_deref()),
            escape(&p.name),
            escape(&p.command)
        );
    }
    if text.len() > REPLY_LIMIT { String::new() } else { text }
}

pub fn decode_listing(text: &str) -> Option<Listing> {
    if text.len() > REPLY_LIMIT {
        return None;
    }
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let boot = field(lines.next(), "boot")?;
    if boot.is_empty() || boot.contains(' ') {
        return None;
    }
    let boot = string(boot)?;
    let uptime_ms = decimal(field(lines.next(), "uptime")?)?;
    let space = optional(field(lines.next(), "space")?)?;
    let count = decimal::<usize>(field(lines.next(), "processes")?).filter(|&count| count <= PROCESS_LIMIT)?;
    let mut pids = HashSet::new();
    let mut processes = Vec::new();
    for _ in 0..count {
        let fields: Vec<_> = lines.next()?.splitn(13, ' ').collect();
        let ["process", pid, parent, uid, state, threads, resident, cpu, start, user, name, command] = fields[..] else {
            return None;
        };
        let pid = decimal(pid)?;
        if !pids.insert(pid) || state.len() != 1 || !state.as_bytes()[0].is_ascii_graphic() {
            return None;
        }
        processes.push(Process {
            pid,
            parent: decimal(parent)?,
            uid: decimal(uid)?,
            state: state.chars().next()?,
            threads: decimal(threads)?,
            resident: decimal(resident)?,
            cpu_ms: decimal(cpu)?,
            started_ms: decimal(start)?,
            user: if user == "-" { None } else { Some(string(user)?) },
            name: string(name)?,
            command: string(command)?,
        });
    }
    lines.next().is_none().then_some(Listing {
        boot,
        uptime_ms,
        space,
        processes,
    })
}

pub fn encode_signalled(answer: Signalled) -> String {
    match answer {
        Signalled::Sent => "sent\n",
        Signalled::Gone => "gone\n",
        Signalled::Denied => "denied\n",
        Signalled::Changed => "changed\n",
        Signalled::Foreign => "foreign\n",
        Signalled::Unknown => "unknown\n",
    }
    .to_owned()
}

pub fn decode_signalled(text: &str) -> Option<Signalled> {
    match text {
        "sent\n" => Some(Signalled::Sent),
        "gone\n" => Some(Signalled::Gone),
        "denied\n" => Some(Signalled::Denied),
        "changed\n" => Some(Signalled::Changed),
        "foreign\n" => Some(Signalled::Foreign),
        "unknown\n" => Some(Signalled::Unknown),
        _ => None,
    }
}

pub fn encode_info(info: &Info) -> String {
    let mut text = format!(
        "cpu {} {} {} {} {} {}\nmem {} {}\n",
        value(info.cores_physical),
        value(info.cores_logical),
        value(info.base_mhz),
        info.aes,
        info.virt_ext,
        escape(&info.cpu_model),
        value(info.memory_total),
        value(info.swap_total)
    );
    for disk in &info.disks {
        let model = optional_string(disk.model.as_deref());
        let _ = writeln!(text, "disk {} {} {} {model}", disk.size, value(disk.ssd), escape(&disk.name));
    }
    for card in &info.gpus {
        let _ = writeln!(text, "gpu {}", gpu_row(card));
    }
    let _ = writeln!(text, "os {}\nkernel {}\narch {}", escape(&info.os), escape(&info.kernel), escape(&info.arch));
    let kind = match &info.virtualization {
        Virtualization::Physical => "physical",
        Virtualization::Kvm => "kvm",
        Virtualization::Xen => "xen",
        Virtualization::VMware => "vmware",
        Virtualization::HyperV => "hyperv",
        Virtualization::Lxc => "lxc",
        Virtualization::OpenVz => "openvz",
        Virtualization::Docker => "docker",
        Virtualization::Unknown => "unknown",
        Virtualization::Other(name) => &format!("other {}", escape(name)),
    };
    let _ = writeln!(text, "virt {kind}");
    text
}

pub fn decode_info(text: &str) -> Option<Info> {
    let (mut cpu, mut mem, mut os, mut kernel, mut arch, mut virtualization) = (None, None, None, None, None, None);
    let (mut disks, mut gpus) = (Vec::new(), Vec::new());
    for row in records(text, &["cpu", "mem", "disk", "gpu", "os", "kernel", "arch", "virt"]) {
        match row[..] {
            ["cpu", physical, logical, mhz, aes, ext, model] => {
                cpu = Some((
                    optional(physical)?,
                    optional(logical)?,
                    optional(mhz)?,
                    aes.parse().ok()?,
                    ext.parse().ok()?,
                    string(model)?,
                ));
            }
            ["mem", total, swap] => mem = Some((optional(total)?, optional(swap)?)),
            ["disk", size, ssd, name, model] => disks.push(InfoDisk {
                name: string(name)?,
                model: if model == "-" { None } else { Some(string(model)?) },
                size: decimal(size)?,
                ssd: if ssd == "-" { None } else { Some(ssd.parse().ok()?) },
            }),
            ["gpu", ref fields @ ..] => gpus.push(gpu(fields)?),
            ["os", name] => os = Some(string(name)?),
            ["kernel", name] => kernel = Some(string(name)?),
            ["arch", name] => arch = Some(string(name)?),
            ["virt", ref fields @ ..] => {
                virtualization = Some(match *fields {
                    ["physical"] => Virtualization::Physical,
                    ["kvm"] => Virtualization::Kvm,
                    ["xen"] => Virtualization::Xen,
                    ["vmware"] => Virtualization::VMware,
                    ["hyperv"] => Virtualization::HyperV,
                    ["lxc"] => Virtualization::Lxc,
                    ["openvz"] => Virtualization::OpenVz,
                    ["docker"] => Virtualization::Docker,
                    ["unknown"] => Virtualization::Unknown,
                    ["other", name] => Virtualization::Other(string(name)?),
                    _ => return None,
                })
            }
            _ => return None,
        }
    }
    let (cores_physical, cores_logical, base_mhz, aes, virt_ext, cpu_model) = cpu?;
    let (memory_total, swap_total) = mem?;
    Some(Info {
        cpu_model,
        cores_physical,
        cores_logical,
        base_mhz,
        aes,
        virt_ext,
        memory_total,
        swap_total,
        disks,
        gpus,
        os: os?,
        kernel: kernel?,
        arch: arch?,
        virtualization: virtualization?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_compares_numerically() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("2.0.0", "1.99.99"));
        assert!(newer("0.1.10", "0.1.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.9.9", "0.10.0"));
        for bad in ["abc", "2", "2.1", "2.1.", "2.0.0.0", "2.1.+1", "2.1.0-beta", "18446744073709551616.0.0"] {
            assert!(!newer(bad, "0.1.0"));
            assert!(!newer("9.0.0", bad));
        }
    }

    fn processes() -> crate::Listing {
        crate::Listing {
            boot: "100".into(),
            uptime_ms: 999,
            space: Some(0),
            processes: vec![crate::Process {
                pid: 42,
                parent: 1,
                uid: 501,
                user: Some("-".into()),
                state: 'S',
                threads: 2,
                resident: 8192,
                cpu_ms: 300,
                started_ms: 100,
                name: "新 工具".into(),
                command: "运行 a b\\c\n\t".into(),
            }],
        }
    }

    #[test]
    fn listing_round_trips() {
        let mut listing = processes();
        let text = encode_listing(&listing);
        assert_eq!(decode_listing(&text), Some(listing.clone()));
        let row = text.lines().last().unwrap();
        for invalid in [
            format!("boot 100\n{text}"),
            text.replace("space 0\n", ""),
            text.replace(" 8192 ", " "),
            text.replace(" S ", " SS "),
            text.replace(" 100 ", " -1 "),
            text.replace("\\040", "\\400"),
            text.trim_end().into(),
            format!("{}{row}\n", text.replace("processes 1", "processes 2")),
            text.replace("processes 1", "processes 0"),
            text.replace("processes 1", "processes 16385"),
            text.replace("新", &"x".repeat(REPLY_LIMIT)),
        ] {
            assert!(decode_listing(&invalid).is_none());
        }
        listing.space = None;
        listing.processes[0].command.clear();
        listing.processes[0].user = None;
        assert_eq!(decode_listing(&encode_listing(&listing)), Some(listing.clone()));
        listing.processes[0].command = "x".repeat(REPLY_LIMIT);
        assert!(encode_listing(&listing).is_empty());
        listing.processes[0].command.clear();
        listing.processes.resize(16385, listing.processes[0].clone());
        assert!(encode_listing(&listing).is_empty());
    }

    #[test]
    fn signal_request_round_trips() {
        use crate::Signal::*;
        let target = processes().target(42).unwrap();
        for signal in [Term, Kill] {
            let text = encode_signal_request(&target, signal);
            let json: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(json["action"], if signal == Term { "term" } else { "kill" });
            assert_eq!(decode_signal_request(&text), Some((target.clone(), signal)));
        }
        let target = crate::Target::new(4_194_304, u64::MAX, "01234567-89ab-cdef-0123-456789abcdef", u64::MAX).unwrap();
        assert_eq!(decode_signal_request(&encode_signal_request(&target, Kill)), Some((target, Kill)));
        for text in [
            "term 42 100 100 0\n",
            r#"{"action":"term","pid":1,"started_ms":100,"boot":"100","space":0}"#,
            r#"{"action":"term","pid":42,"started_ms":100,"boot":"bad","space":0}"#,
            r#"{"action":"int","pid":42,"started_ms":100,"boot":"100","space":0}"#,
            r#"{"action":"term","pid":42,"started_ms":100,"boot":"100"}"#,
            r#"{"action":"term","pid":42,"started_ms":100,"boot":"100","space":0,"extra":0}"#,
        ] {
            assert_eq!(decode_signal_request(text), None);
        }
    }

    #[test]
    fn signalled_round_trips() {
        use crate::Signalled::*;
        for answer in [Sent, Gone, Denied, Changed, Foreign, Unknown] {
            assert_eq!(decode_signalled(&encode_signalled(answer)), Some(answer));
        }
        for text in ["sent", "gone\r\n", "sent\ngone\n", "bad\n"] {
            assert_eq!(decode_signalled(text), None);
        }
    }

    fn point(at: u64, cpu: Option<u16>, load: Option<u32>) -> Point {
        Point {
            at,
            summary: Summary {
                cpu,
                load,
                ..Summary::default()
            },
        }
    }

    fn past(now: u64, epoch: u64, points: Vec<Point>) -> Option<Past> {
        Some(Past { now, epoch, points })
    }

    const UPGRADE: &str = r#"{"sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","path":"/home/u/.rokan-agent.new.0123456789abcdef"}"#;

    #[test]
    fn every_request_round_trips() {
        use crate::manage::{ManageRequest, Scope};
        use std::io::Read;
        let target = processes().target(42).unwrap();
        let signal = r#"{"action":"term","pid":42,"started_ms":100,"boot":"100","space":0}"#;
        let bench = r#"{"items":["cpu","disk"],"dir":"/tmp/测 试"}"#;
        let spec = BenchSpec {
            items: vec!["cpu", "disk"],
            dir: "/tmp/测 试".into(),
        };
        assert_eq!(BenchSpec::decode(bench.as_bytes()).unwrap().dir, spec.dir);
        for (request, name, body) in [
            (Request::Status, "agent.status", ""),
            (Request::Stop, "agent.stop", ""),
            (Request::Upgrade(UPGRADE.as_bytes().to_vec()), "agent.upgrade", UPGRADE),
            (Request::Reading, "monitor.reading", ""),
            (Request::Info, "monitor.info", ""),
            (Request::Disks, "monitor.disks", ""),
            (Request::History(u64::MAX), "monitor.history", r#"{"after":18446744073709551615}"#),
            (Request::Processes, "process.list", ""),
            (
                Request::Signal(encode_signal_request(&target, crate::Signal::Term).into_bytes()),
                "process.signal",
                signal,
            ),
            (
                ManageRequest::ServiceList { scope: Scope::User }.encode().unwrap(),
                "manage.service_list",
                r#"{"scope":"user"}"#,
            ),
            (ManageRequest::Heartbeat.encode().unwrap(), "manage.heartbeat", ""),
            (Request::Bench(spec.encode().unwrap()), "bench.start", bench),
            (Request::BenchStatus(71), "bench.status", r#"{"id":71}"#),
            (Request::BenchCancel(71), "bench.cancel", r#"{"id":71}"#),
        ] {
            assert_eq!(request.name(), name);
            assert_eq!(request.body(), body.as_bytes());
            let line = request.line();
            assert_eq!(line, format!("{name} {}\n", body.len()));
            let mut input = request.body();
            input.extend_from_slice(b"agent.status 0\n");
            let mut input = input.as_slice();
            assert_eq!(Request::parse(line.as_bytes(), |buf| input.read_exact(buf).ok()), Some(Ok(request)));
            assert_eq!(input, b"agent.status 0\n");
        }
    }

    #[test]
    fn upgrade_entry_is_frozen() {
        assert_eq!(Request::Status.line().as_bytes(), b"agent.status 0\n");
        let sha256 = "0123456789abcdef".repeat(4);
        let path = "/home/u/.rokan-agent.new.0123456789abcdef";
        let upgrade = Request::Upgrade(serde_json::to_vec(&Upgrade { sha256, path: path.into() }).unwrap());
        assert_eq!(upgrade.line().as_bytes(), b"agent.upgrade 128\n");
        assert_eq!(upgrade.body(), UPGRADE.as_bytes());
        let status = Status {
            protocol: PROTOCOL,
            version: AGENT_VERSION.into(),
            now: 42,
            epoch: 7,
            step: 10,
        };
        assert_eq!(
            encode_status(&status),
            format!("protocol 1\nversion {AGENT_VERSION}\nnow 42\nepoch 7\nstep 10\n")
        );
    }

    #[test]
    fn invalid_frames_are_rejected_before_reading() {
        for line in [
            "history 0\n",
            "bench-cancel 1\n",
            "signal 4\n",
            "bench 4\n",
            "op 2\n",
            "status\n",
            "agent.status 0",
            "agent.status 0\r\n",
            "agent.status  0\n",
            "agent.status -0\n",
            "agent.status +0\n",
            "agent.status 18446744073709551616\n",
            "manage.log_search 1048577\n",
            "bench.start 1048577\n",
            "agent.upgrade 1048577\n",
            "future.op 1048577\n",
            "agent.stop 1\n",
            "bad-name.op 2\n",
            &format!("process.signal {}\n", SIGNAL_LIMIT + 1),
        ] {
            assert_eq!(Request::parse(line.as_bytes(), |_| panic!("unexpected read")), None, "{line:?}");
        }
        assert_eq!(Request::parse(b"bench.start 9\n", |_| None), None);
        assert!(matches!(Request::parse(b"bench.start 1048576\n", |_| Some(())), Some(Ok(Request::Bench(b))) if b.len() == BODY_LIMIT));
    }

    #[test]
    fn numeric_arguments_are_strict_json_objects() {
        for (name, body) in [
            ("monitor.history", "{}"),
            ("monitor.history", "[-1]"),
            ("monitor.history", r#"{"after":-1}"#),
            ("monitor.history", r#"{"after":18446744073709551616}"#),
            ("bench.status", r#"{"id":1,"id":2}"#),
            ("bench.cancel", r#"{"id":1,"extra":0}"#),
            ("bench.status", "[1]"),
        ] {
            let line = format!("{name} {}\n", body.len());
            let request = Request::parse(line.as_bytes(), |buf| {
                buf.copy_from_slice(body.as_bytes());
                Some(())
            });
            assert_eq!(request, None);
        }
    }

    #[test]
    fn chunked_reply_ends_with_zero_length() {
        let mut input = &b"ok 3\nabcok 1\ndok 0\nerror busy\n"[..];
        let mut next = || {
            let (line, rest) = input.split_at(input.iter().position(|&b| b == b'\n').unwrap());
            input = &rest[1..];
            Head::parse(line)
                .unwrap()
                .chunk_len()
                .map(|length| length.map(|n| input.split_off(..n).unwrap()))
        };
        assert_eq!(next(), Ok(Some(&b"abc"[..])));
        assert_eq!(next(), Ok(Some(&b"d"[..])));
        assert_eq!(next(), Ok(None));
        assert_eq!(next(), Err("busy".to_owned()));
    }

    fn assert_management_round_trip(name: &str, json: &str) {
        use std::io::Read;

        let operation = ManageRequest::decode(name, json.as_bytes()).unwrap();
        let request = operation.encode().unwrap();
        assert_eq!(request.name(), name);
        let body = request.body();
        assert_eq!(body.is_empty(), json.is_empty());
        assert_eq!(ManageRequest::decode(name, &body), Ok(operation));
        let mut input = body.as_slice();
        let parsed = Request::parse(request.line().as_bytes(), |buf| input.read_exact(buf).ok());
        assert_eq!(parsed, Some(Ok(request)));
    }

    #[test]
    fn every_management_operation_round_trips_without_a_body_tag() {
        for (name, json) in [
            ("manage.service_list", r#"{"scope":"user"}"#),
            ("manage.service_detail", r#"{"scope":"user","unit":"web.service"}"#),
            ("manage.service_action", r#"{"scope":"system","unit":"web.service","action":"start"}"#),
            ("manage.cron_list", ""),
            ("manage.cron_preview", r#"{"expression":"@daily"}"#),
            ("manage.cron_read", r#"{"source":"user"}"#),
            ("manage.cron_save", r#"{"source":"user","content":"MAILTO=admin\n","digest":"a"}"#),
            ("manage.cron_backups", r#"{"source":"root"}"#),
            ("manage.cron_rollback", r#"{"source":"user","backup":"1"}"#),
            ("manage.timer_action", r#"{"scope":"user","unit":"web.timer","action":"run"}"#),
            ("manage.journal_query", r#"{"filter":{"scope":"system"},"cursor":"c"}"#),
            ("manage.journal_follow", r#"{"filter":{"scope":"user"}}"#),
            ("manage.log_list", ""),
            ("manage.log_read", r#"{"path":"messages","length":42}"#),
            ("manage.log_follow", r#"{"path":"messages"}"#),
            ("manage.log_search", r#"{"path":"messages","keyword":"test"}"#),
            ("manage.heartbeat", ""),
        ] {
            assert_management_round_trip(name, json);
        }
    }

    #[test]
    fn firewall_cert_and_sites_requests_round_trip() {
        for (name, json) in [
            (
                "manage.firewall_state",
                r#"{"link":{"port":22,"client":"198.51.100.24","user":"alice","method":"publickey"}}"#,
            ),
            (
                "manage.guarded_apply",
                r#"{"change":{"firewall":{"change":{"enable":{"allow_ssh":true}}}},"link":null,"force":false}"#,
            ),
            (
                "manage.guarded_apply",
                r#"{"change":{"ssh":{"change":{"settings":{"ports":[22],"password":true,"pubkey":true,"root":"prohibit_password"},"open":[],"close":[]}}},"link":null,"force":false}"#,
            ),
            ("manage.guarded_confirm", r#"{"id":"1"}"#),
            ("manage.guarded_revert", r#"{"id":"2"}"#),
            ("manage.cert_list", ""),
            ("manage.cert_renew", r#"{"name":"example.org","mode":"test"}"#),
            ("manage.cert_renew_view", ""),
            (
                "manage.cert_issue",
                r#"{"domains":["example.org"],"validation":"http","email":null,"staging":false,"renew":null,"site":{"name":"web","revision":1,"port":8443,"redirect":true,"hsts":true,"http2":true}}"#,
            ),
            ("manage.cert_issue_view", r#"{"id":null}"#),
            ("manage.cert_issue_continue", r#"{"id":"a","abort":true}"#),
            ("manage.cert_issue_deploy", r#"{"cert":"a"}"#),
            ("manage.site_list", ""),
            ("manage.site_get", r#"{"name":"web"}"#),
            (
                "manage.site_save",
                concat!(
                    r#"{"site":{"name":"web","kind":"proxy","domains":["example.org"],"http":80,"#,
                    r#""proxies":[{"path":"/","target":"http://localhost","websocket":true}],"index":[],"rules":[],"users":[],"custom":""},"revision":1}"#
                ),
            ),
            ("manage.site_state", r#"{"name":"web","revision":1,"change":"enable"}"#),
            ("manage.site_restore", ""),
            ("manage.nginx_include", ""),
            ("manage.site_file_read", r#"{"path":"x"}"#),
            (
                "manage.site_file_write",
                r#"{"path":"x","digest":"a","change":{"save":{"content":"server {}"}}}"#,
            ),
            ("manage.cert_upload", r#"{"id":null,"chain":"chain","key":"test","confirm":false}"#),
            ("manage.cert_delete", r#"{"id":"a"}"#),
            ("manage.security_state", ""),
            ("manage.security_logins", ""),
            ("manage.security_bans", r#"{"rule":null}"#),
            (
                "manage.security_ban",
                r#"{"address":"2001:db8::1","hours":1,"link":{"client":"::1","user":"root","method":"publickey","port":22}}"#,
            ),
            ("manage.security_unban", r#"{"address":"::1"}"#),
            (
                "manage.security_jail",
                r#"{"jail":"sshd","enabled":true,"settings":{"maxretry":5,"bantime":3600,"findtime":600},"link":{"client":"::1","user":"root","method":"password","port":22}}"#,
            ),
            ("manage.security_allow", r#"{"addresses":["::1/128"]}"#),
            ("manage.package", r#"{"action":"install","package":"nginx"}"#),
            ("manage.package", r#"{"action":"install","package":{"fail2ban":{"epel":true}}}"#),
            ("manage.package_view", ""),
            ("manage.selinux_allow", ""),
        ] {
            assert_management_round_trip(name, json);
        }
    }

    #[test]
    fn forwards_carry_a_source_only_when_limited() {
        use crate::manage::Forward;

        for (json, source) in [
            (r#"{"protocol":"tcp","port":2201,"to_address":"10.0.3.8","to_port":22}"#, None),
            (
                r#"{"protocol":"tcp","port":2201,"source":"10.0.0.0/8","to_address":"10.0.3.8","to_port":22}"#,
                Some("10.0.0.0/8"),
            ),
        ] {
            let forward = serde_json::from_str::<Forward>(json).unwrap();
            assert_eq!(forward.source.as_deref(), source);
            assert_eq!(serde_json::to_string(&forward).unwrap(), json);
        }
    }

    #[test]
    fn rule_rejects_unknown_fields() {
        use crate::manage::ManageError;
        use serde_json::json;

        let body = json!({
            "change": {"firewall":{"change":{"add": {"rule": {"action": "allow","direction":"in", "ports": [{"from": 22, "to": 22}]}, "first": false}}}},
            "link": {"port": 22, "client": "198.51.100.24","user":"root","method":"password"},
            "force": false
        });
        let decode = |body: &serde_json::Value| ManageRequest::decode("manage.guarded_apply", &serde_json::to_vec(body).unwrap());
        assert!(decode(&body).is_ok());
        for path in [
            "",
            "/link",
            "/change/firewall/change/add",
            "/change/firewall/change/add/rule",
            "/change/firewall/change/add/rule/ports/0",
        ] {
            let mut invalid = body.clone();
            invalid.pointer_mut(path).unwrap()["extra"] = json!(true);
            assert_eq!(decode(&invalid), Err(ManageError::Invalid), "{path}");
        }
    }

    #[test]
    fn new_error_words() {
        use crate::manage::ManageReply;

        for (word, json) in [
            ("busy", r#"{"error":"busy"}"#),
            ("ssh_setting_lockout", r#"{"error":"ssh_setting_lockout","reason":"password"}"#),
            ("ssh_lockout", r#"{"error":"ssh_lockout"}"#),
            ("revert_failed", r#"{"error":"revert_failed","message":"failed"}"#),
        ] {
            let reply = ManageReply::<()>::decode(json.as_bytes()).unwrap();
            let ManageReply::Error(error) = &reply else { panic!("expected {word}") };
            assert_eq!(error.word(), word);
            assert_eq!(reply.encode().unwrap(), json.as_bytes());
        }
    }

    #[test]
    fn manage_request_round_trips_json() {
        use crate::manage::{ManageError, ManageRequest, Scope, ServiceAction};

        let request = ManageRequest::ServiceAction {
            scope: Scope::User,
            unit: "demo.service".into(),
            action: ServiceAction::Restart,
        };
        let encoded = request.encode().unwrap();
        let json = br#"{"scope":"user","unit":"demo.service","action":"restart"}"#;
        assert_eq!(encoded.name(), "manage.service_action");
        assert_eq!(encoded.body(), json);
        assert_eq!(ManageRequest::decode(encoded.name(), json), Ok(request));
        assert_eq!(
            ManageRequest::decode("manage.cron_preview", br#"{"expression":"@daily"}"#),
            Ok(ManageRequest::CronPreview { expression: "@daily".into() })
        );
        assert_eq!(ManageRequest::decode("manage.heartbeat", b""), Ok(ManageRequest::Heartbeat));
        for invalid in [
            r#"{"scope":"user","unit":"demo.service","action":"shell"}"#,
            r#"{"op":"service_action","scope":"user","unit":"demo.service","action":"restart"}"#,
            r#"{"scope":"user","scope":"system","unit":"demo.service","action":"restart"}"#,
        ] {
            assert_eq!(ManageRequest::decode(encoded.name(), invalid.as_bytes()), Err(ManageError::Invalid));
        }
        let mut padded = json.to_vec();
        padded.resize(1_048_577, b' ');
        assert_eq!(ManageRequest::decode(encoded.name(), &padded), Err(ManageError::Invalid));
        let large = ManageRequest::LogSearch {
            path: "syslog".into(),
            keyword: "x".repeat(1_048_576),
        };
        assert_eq!(large.encode(), Err(ManageError::Invalid));
    }

    #[test]
    fn management_reply_preserves_truncation_and_limits_each_chunk() {
        use crate::manage::ManageReply;

        let reply = ManageReply::Data {
            data: vec!["line"],
            truncated: true,
        };
        let body = reply.encode().unwrap();
        assert_eq!(body, br#"{"data":["line"],"truncated":true}"#);
        assert_eq!(ManageReply::decode(&body).unwrap(), reply);
        assert!(
            ManageReply::Data {
                data: "x".repeat(REPLY_LIMIT),
                truncated: false
            }
            .encode()
            .is_err()
        );
    }

    #[test]
    fn management_errors_keep_the_word_and_message() {
        use crate::manage::{ManageError, ManageReply};

        for (error, word) in [
            (ManageError::Invalid, "invalid"),
            (ManageError::NotFound, "not_found"),
            (ManageError::Conflict, "conflict"),
            (ManageError::Timeout, "timeout"),
            (ManageError::UNAVAILABLE, "unavailable"),
            (ManageError::Failed { message: "failed".into() }, "failed"),
        ] {
            assert_eq!(error.word(), word);
            let reply = ManageReply::<()>::Error(error);
            let body = reply.encode().unwrap();
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"], word);
            assert_eq!(ManageReply::decode(&body).unwrap(), reply);
        }
    }

    #[test]
    fn reply_heads_parse() {
        for (line, head) in [
            ("ok 0", Head::Ok(0)),
            ("ok 1572864", Head::Ok(REPLY_LIMIT)),
            ("error busy", Head::Error("busy".to_owned())),
            ("error abcdefghijklmnop", Head::Error("abcdefghijklmnop".to_owned())),
        ] {
            assert_eq!(Head::parse(line.as_bytes()), Some(head.clone()));
            assert_eq!(head.line(), format!("{line}\n"));
        }
        for line in [
            &b"ok 1572865"[..],
            b"ok -1",
            b"ok +1",
            b"ok",
            b"ok ",
            b"ok 1 ",
            b"error",
            b"error ",
            b"error Busy",
            b"error invalid_word",
            b"error two words",
            b"error abcdefghijklmnopq",
            b"error busy\r",
            b"error b\xffusy",
            b"OK 1",
        ] {
            assert_eq!(Head::parse(line), None, "{line:?}");
        }
    }

    #[test]
    fn status_round_trips_and_needs_its_five_lines() {
        let status = Status {
            protocol: PROTOCOL,
            version: "0.1.0".to_owned(),
            now: 1765000000,
            epoch: 1764000000,
            step: 10,
        };
        let text = "protocol 1\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10\n";
        assert_eq!(encode_status(&status), text);
        assert_eq!(decode_status(text), Some(status.clone()));

        let longest = Status {
            version: "~".repeat(32),
            ..status.clone()
        };
        assert_eq!(decode_status(&encode_status(&longest)), Some(longest));

        for bad in [
            "protocol 1\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\n",
            "protocol 1\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10",
            "protocol 1\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10\n\n",
            "protocol 1\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10\nextra 1\n",
            "version 0.1.0\nprotocol 1\nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\nversion 0.1.0\nnow  1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\nversion 0.1.0 \nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\nversion 0.1 beta\nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\nversion \nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\nversion \u{e9}\nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 1\r\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10\n",
            "protocol 4294967296\nversion 0.1.0\nnow 1765000000\nepoch 1764000000\nstep 10\n",
        ] {
            assert_eq!(decode_status(bad), None, "{bad:?}");
        }
        let too_long = encode_status(&Status {
            version: "~".repeat(33),
            ..status
        });
        assert_eq!(decode_status(&too_long), None);
    }

    #[test]
    fn history_round_trips() {
        let full = Point {
            at: u64::MAX,
            summary: Summary {
                cpu: Some(1000),
                memory: Some(1000),
                swap: Some(1000),
                load: Some(u32::MAX),
                rx: Some(u64::MAX),
                tx: Some(u64::MAX),
                read: Some(u64::MAX),
                written: Some(u64::MAX),
            },
        };
        let points = vec![
            point(10, None, None),
            Point {
                at: 20,
                summary: Summary {
                    cpu: Some(250),
                    memory: Some(750),
                    swap: Some(0),
                    load: Some(125),
                    rx: Some(0),
                    tx: Some(1),
                    read: Some(4096),
                    written: None,
                },
            },
            full,
        ];
        let text = encode_history(u64::MAX, 7, &points);
        assert_eq!(
            text,
            format!(
                "now {max}\nepoch 7\n10 - - - - - - - -\n20 250 750 0 125 0 1 4096 -\n{max} 1000 1000 1000 4294967295 {max} {max} {max} {max}\n",
                max = u64::MAX
            )
        );
        assert_eq!(decode_history(&text), past(u64::MAX, 7, points));
        assert_eq!(encode_history(5, 0, &[]), "now 5\nepoch 0\n");
        assert_eq!(decode_history("now 5\nepoch 0\n"), past(5, 0, vec![]));
    }

    #[test]
    fn history_needs_now_and_epoch() {
        for bad in [
            "",
            "now 5\n",
            "epoch 1\nnow 5\n",
            "now 5\n10 - - - - - - - -\n",
            "now x\nepoch 1\n",
            "now 5\r\nepoch 1\n",
            "now 5\nepoch 1 \n",
            "now 18446744073709551616\nepoch 1\n",
            "\nnow 5\nepoch 1\n",
        ] {
            assert_eq!(decode_history(bad), None, "{bad:?}");
        }
        assert_eq!(decode_history("now 5\nepoch 1"), past(5, 1, vec![]));
    }

    #[test]
    fn history_skips_lines_that_do_not_parse() {
        let bad = "now 100\nepoch 3\n\
            10 1 - - - - - - -\n\
            20 1 2 3 4 5 6 7\n\
            20 1 2 3 4 5 6 7 8 9\n\
            20  1 2 3 4 5 6 7 8\n\
            +20 1 2 3 4 5 6 7 8\n\
            20 1 2 3 -4 5 6 7 8\n\
            20 1.5 2 3 4 5 6 7 8\n\
            20 1 2 3 4 5 6 7 8\r\n\
            18446744073709551616 1 2 3 4 5 6 7 8\n\
            20 1 2 3 4 18446744073709551616 6 7 8\n\
            20 1001 - - - - - - -\n\
            20 - - 1001 - - - - -\n\
            20 - - - 4294967296 - - - -\n\
            \n";
        let good = "20 - - - - - - - -\n\
            30 2 2 3 4 5 6 7 8\n\
            40 - -\n\
            50 - - - 7 - - - -\n";
        let text = format!("{bad}20{}\n{good}", " -".repeat(100_000));
        let middle = point(20, None, None);
        let late = Point {
            at: 30,
            summary: Summary {
                cpu: Some(2),
                memory: Some(2),
                swap: Some(3),
                load: Some(4),
                rx: Some(5),
                tx: Some(6),
                read: Some(7),
                written: Some(8),
            },
        };
        assert_eq!(
            decode_history(&text),
            past(100, 3, vec![point(10, Some(1), None), middle, late, point(50, None, Some(7))])
        );
    }

    #[test]
    fn history_keeps_only_increasing_times_up_to_now() {
        let text = "now 100\nepoch 0\n\
            10 1 - - - - - - -\n\
            10 2 - - - - - - -\n\
            5 3 - - - - - - -\n\
            200 4 - - - - - - -\n\
            20 5 - - - - - - -\n\
            101 6 - - - - - - -\n\
            100 7 - - - - - - -\n\
            100 8 - - - - - - -\n";
        assert_eq!(
            decode_history(text),
            past(100, 0, vec![point(10, Some(1), None), point(20, Some(5), None), point(100, Some(7), None)])
        );
    }
}

#[test]
fn stats_requests_encode() {
    use crate::manage::ManageRequest;
    let check = |name: &str, body: &str| {
        let request = ManageRequest::decode(name, body.as_bytes()).unwrap().encode().unwrap();
        assert_eq!(request.name(), name);
        assert_eq!(request.body(), body.as_bytes());
    };
    for range in ["today", "yesterday", "last7", "last30"] {
        check("manage.site_stats", &format!(r#"{{"query":{{"site":"web","range":"{range}"}}}}"#));
    }
    check("manage.site_stats_errors", r#"{"site":null,"limit":500}"#);
    check("manage.site_stats_settings", "");
    check("manage.site_stats_settings_save", r#"{"settings":{"retention_days":30}}"#);
}
