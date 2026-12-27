//! Shared collection and wire formats for the agent and its clients. Treat remote text as
//! untrusted. Missing or malformed counters are absent. Check arithmetic and keep shares
//! finite.
//!
//! Linux guest time is already counted in the first CPU columns. Diskstats uses 512-byte
//! sectors. Infer partitions only with a matching parent device so numbered disks stay
//! distinct.
//!
//! Use server uptime in hundredths for rates to exclude network delays. A decrease invalidates
//! deltas across a reboot. CPU shares can still use counter differences without uptime, but
//! per-core samples require matching core IDs in order.

pub mod agent;
pub mod desktop;
mod disks;
pub mod docker;
mod gpu;
mod info;
pub mod latency;
pub mod manage;
pub mod network;
pub mod plugins;
mod process;
pub mod route;
mod script;
pub mod security;
pub mod session;
pub mod sites;
pub mod stats;
mod summary;
pub mod systemd;
pub mod tunnel;

pub use agent::{
    AGENT_VERSION, BODY_LIMIT, Head, PROTOCOL, Past, Point, REPLY_LIMIT, REQUEST_LIMIT, Request, Status, Unknown, Upgrade, decode_history, decode_info,
    decode_listing, decode_reading, decode_signal_request, decode_signalled, decode_status, encode_history, encode_info, encode_listing, encode_reading,
    encode_signal_request, encode_signalled, encode_status, newer, version,
};
pub use disks::{Filesystem, Mount, Space, decode_filesystems, df, encode_filesystems, filesystems, mounts};
pub use gpu::{Gpu, gpu_readings, gpus};
pub use info::{Info, InfoDisk, Virtualization, info};
pub use process::{Listing, PROCESS_SCRIPT, Process, Signal, Signalled, Target, kill_script, listing, signalled, usage};
pub use script::{
    C_MESSAGES, COMMAND, FOLLOW, GPU_SCRIPT, INFO_SCRIPT, SYSTEM_SCRIPT, Sections, System, disk_script, join, quote, script, sections, sh_input, system,
};
pub use summary::{Summary, summary, virtual_interface};

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

const VIRTUAL_DISKS: [&str; 7] = ["loop", "ram", "zram", "dm-", "md", "sr", "fd"];

macro_rules! proc_files {
    ($($field:ident: $path:literal),+ $(,)?) => {
        pub const PROC_FILES: [&str; [$($path),+].len()] = [$($path),+];

        #[derive(Debug, Clone, PartialEq)]
        pub struct Raw<'a> {
            $(pub $field: Option<&'a str>,)+
        }

        impl<'a> From<[Option<&'a str>; PROC_FILES.len()]> for Raw<'a> {
            fn from([$($field),+]: [Option<&'a str>; PROC_FILES.len()]) -> Self {
                Self { $($field),+ }
            }
        }
    };
}

proc_files! {
    stat: "stat",
    meminfo: "meminfo",
    loadavg: "loadavg",
    uptime: "uptime",
    net_dev: "net/dev",
    diskstats: "diskstats",
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub uptime: Option<u64>,
    pub cpu: Option<Cpu>,
    pub memory: Option<Memory>,
    pub load: Option<[f32; 3]>,
    pub net: Option<Vec<Interface>>,
    pub io: Option<Vec<Disk>>,
    pub gpu: Option<Vec<Gpu>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cpu {
    pub all: CpuTimes,
    pub cores: Vec<(u32, CpuTimes)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CpuTimes {
    pub idle: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: String,
    pub received: u64,
    pub sent: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub name: String,
    pub read: u64,
    pub written: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub uptime: Option<u64>,
    pub cpu: Option<f32>,
    pub cores: Option<Vec<(u32, f32)>>,
    pub memory: Option<Memory>,
    pub load: Option<[f32; 3]>,
    pub net: Option<Vec<Interface>>,
    pub io: Option<Vec<Disk>>,
}

pub fn reading(raw: &Raw) -> Reading {
    Reading {
        uptime: raw.uptime.and_then(uptime),
        cpu: raw.stat.and_then(cpu),
        memory: raw.meminfo.and_then(memory),
        load: raw.loadavg.and_then(load),
        net: raw.net_dev.and_then(net),
        io: raw.diskstats.and_then(io),
        gpu: None,
    }
}

impl Reading {
    pub fn is_empty(&self) -> bool {
        self.uptime.is_none()
            && self.cpu.is_none()
            && self.memory.is_none()
            && self.load.is_none()
            && self.net.is_none()
            && self.io.is_none()
            && self.gpu.is_none()
    }
}

pub fn sample(previous: Option<&Reading>, next: &Reading) -> Sample {
    let rebooted = previous
        .and_then(|previous| previous.uptime)
        .zip(next.uptime)
        .is_some_and(|(before, now)| now < before);
    let cpus = previous.filter(|_| !rebooted).and_then(|previous| previous.cpu.as_ref().zip(next.cpu.as_ref()));
    let dcs = previous.and_then(|previous| next.uptime?.checked_sub(previous.uptime?)).filter(|&dcs| dcs > 0);
    Sample {
        uptime: next.uptime.map(|uptime| uptime / 100),
        cpu: cpus.and_then(|(previous, next)| busy(&previous.all, &next.all)),
        cores: cpus.and_then(|(previous, next)| cores(previous, next)),
        memory: next.memory.clone(),
        load: next.load,
        net: dcs.and_then(|dcs| rates(previous?.net.as_deref()?, next.net.as_deref()?, dcs)),
        io: dcs.and_then(|dcs| rates(previous?.io.as_deref()?, next.io.as_deref()?, dcs)),
    }
}

fn busy(previous: &CpuTimes, next: &CpuTimes) -> Option<f32> {
    let dt = next.total.checked_sub(previous.total).filter(|&dt| dt > 0)?;
    let di = next.idle.saturating_sub(previous.idle).min(dt);
    Some(((dt - di) as f64 / dt as f64) as f32)
}

fn cores(previous: &Cpu, next: &Cpu) -> Option<Vec<(u32, f32)>> {
    if previous.cores.len() != next.cores.len() {
        return None;
    }
    previous
        .cores
        .iter()
        .zip(&next.cores)
        .map(|((a, previous), (b, next))| if a == b { Some((*b, busy(previous, next)?)) } else { None })
        .collect()
}

trait Counters: Sized {
    fn counters(&self) -> (&str, u64, u64);
    fn new(name: &str, first: u64, second: u64) -> Self;
}

impl Counters for Interface {
    fn counters(&self) -> (&str, u64, u64) {
        (&self.name, self.received, self.sent)
    }

    fn new(name: &str, received: u64, sent: u64) -> Self {
        Interface {
            name: name.to_owned(),
            received,
            sent,
        }
    }
}

impl Counters for Disk {
    fn counters(&self) -> (&str, u64, u64) {
        (&self.name, self.read, self.written)
    }

    fn new(name: &str, read: u64, written: u64) -> Self {
        Disk {
            name: name.to_owned(),
            read,
            written,
        }
    }
}

fn rates<T: Counters>(previous: &[T], next: &[T], dcs: u64) -> Option<Vec<T>> {
    let rate = |delta: u64| u64::try_from((u128::from(delta) * 100 + u128::from(dcs / 2)) / u128::from(dcs)).unwrap_or(u64::MAX);
    let mut before = HashMap::new();
    for (name, first, second) in previous.iter().map(T::counters) {
        before.entry(name).or_insert((first, second));
    }
    let rates: Vec<T> = next
        .iter()
        .filter_map(|item| {
            let (name, first, second) = item.counters();
            let &(first_before, second_before) = before.get(name)?;
            Some(T::new(name, rate(first.checked_sub(first_before)?), rate(second.checked_sub(second_before)?)))
        })
        .collect();
    (!rates.is_empty()).then_some(rates)
}

fn decimal<T: FromStr>(word: &str) -> Option<T> {
    word.bytes().all(|b| b.is_ascii_digit()).then(|| word.parse().ok()).flatten()
}

fn uptime(text: &str) -> Option<u64> {
    let seconds = text.split_whitespace().next()?.parse::<f64>().ok().filter(|s| s.is_finite() && *s >= 0.0)?;
    let hundredths = (seconds * 100.0).round();
    (hundredths < u64::MAX as f64).then_some(hundredths as u64)
}

fn cpu(text: &str) -> Option<Cpu> {
    let mut all = None;
    let mut cores = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(id) = words.next().and_then(|word| word.strip_prefix("cpu")) else {
            continue;
        };
        let Some(times) = cpu_times(words) else { continue };
        if id.is_empty() {
            all.get_or_insert(times);
        } else if let Some(id) = decimal(id) {
            cores.push((id, times));
        }
    }
    Some(Cpu { all: all?, cores })
}

fn cpu_times<'a>(words: impl Iterator<Item = &'a str>) -> Option<CpuTimes> {
    let values: Vec<u64> = words.take(8).map(decimal).collect::<Option<_>>()?;
    let [_, _, _, idle, ref rest @ ..] = values[..] else { return None };
    Some(CpuTimes {
        idle: idle.checked_add(rest.first().copied().unwrap_or(0))?,
        total: values.iter().try_fold(0u64, |total, &value| total.checked_add(value))?,
    })
}

fn memory_field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        let mut words = value.split_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some(kib), Some("kB"), None) if name == key => decimal::<u64>(kib)?.checked_mul(1024),
            _ => None,
        }
    })
}

fn memory(text: &str) -> Option<Memory> {
    let field = |key: &str| memory_field(text, key);
    let available = field("MemAvailable").or_else(|| field("MemFree")?.checked_add(field("Buffers")?)?.checked_add(field("Cached")?));
    let (swap_total, swap_free) = field("SwapTotal").zip(field("SwapFree")).unwrap_or((0, 0));
    Some(Memory {
        total: field("MemTotal")?,
        available: available?,
        swap_total,
        swap_free,
    })
}

fn load(text: &str) -> Option<[f32; 3]> {
    let mut values = text
        .split_whitespace()
        .map(|word| word.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    Some([values.next()??, values.next()??, values.next()??])
}

fn net(text: &str) -> Option<Vec<Interface>> {
    let interfaces: Vec<Interface> = text
        .lines()
        .skip(2)
        .filter_map(|line| {
            let (name, counters) = line.split_once(':')?;
            let mut counters = counters.split_whitespace();
            let received = decimal(counters.next()?)?;
            let sent = decimal(counters.nth(7)?)?;
            Some(Interface {
                name: name.trim().to_owned(),
                received,
                sent,
            })
        })
        .collect();
    (!interfaces.is_empty()).then_some(interfaces)
}

fn io(text: &str) -> Option<Vec<Disk>> {
    let sectors = |word| decimal::<u64>(word)?.checked_mul(512);
    let devices: Vec<Disk> = text
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            decimal::<u64>(words.next()?)?;
            decimal::<u64>(words.next()?)?;
            let name = words.next()?;
            let read = sectors(words.nth(2)?)?;
            let written = sectors(words.nth(3)?)?;
            Some(Disk {
                name: name.to_owned(),
                read,
                written,
            })
        })
        .collect();
    let names: HashSet<&str> = devices.iter().map(|device| device.name.as_str()).collect();
    let disks: Vec<Disk> = devices.iter().filter(|device| whole(&device.name, &names)).cloned().collect();
    (!disks.is_empty()).then_some(disks)
}

fn whole(name: &str, names: &HashSet<&str>) -> bool {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let partition = base.len() < name.len()
        && (names.contains(base)
            || base
                .strip_suffix('p')
                .is_some_and(|disk| disk.ends_with(|c: char| c.is_ascii_digit()) && names.contains(disk)));
    !partition && !VIRTUAL_DISKS.iter().any(|prefix| name.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Raw<'static> = Raw {
        stat: None,
        meminfo: None,
        loadavg: None,
        uptime: None,
        net_dev: None,
        diskstats: None,
    };
    const NET_HEADER: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n";

    fn times(idle: u64, total: u64) -> CpuTimes {
        CpuTimes { idle, total }
    }

    fn interface(name: &str, received: u64, sent: u64) -> Interface {
        Interface {
            name: name.to_owned(),
            received,
            sent,
        }
    }

    fn disk(name: &str, read: u64, written: u64) -> Disk {
        Disk {
            name: name.to_owned(),
            read,
            written,
        }
    }

    fn stat(stat: &str) -> Reading {
        reading(&Raw { stat: Some(stat), ..NONE })
    }

    fn traffic(uptime: &str, interfaces: &[(&str, u64, u64)], disks: &[(&str, u64, u64)]) -> Reading {
        let net_dev = NET_HEADER.to_owned()
            + &interfaces
                .iter()
                .map(|(n, r, s)| format!("  {n}: {r} 0 0 0 0 0 0 0 {s} 0 0 0 0 0 0 0\n"))
                .collect::<String>();
        let diskstats: String = disks
            .iter()
            .map(|(n, r, w)| format!("   8       0 {n} 0 0 {r} 0 0 0 {w} 0 0 0 0 0 0 0 0 0 0\n"))
            .collect();
        reading(&Raw {
            uptime: Some(uptime),
            net_dev: Some(&net_dev),
            diskstats: Some(&diskstats),
            ..NONE
        })
    }

    #[test]
    fn the_container_fixture_parses() {
        let raw = Raw {
            stat: Some(include_str!("../tests/data/container/stat")),
            meminfo: Some(include_str!("../tests/data/container/meminfo")),
            loadavg: Some(include_str!("../tests/data/container/loadavg")),
            uptime: Some(include_str!("../tests/data/container/uptime")),
            net_dev: Some(include_str!("../tests/data/container/net_dev")),
            diskstats: Some(include_str!("../tests/data/container/diskstats")),
        };
        let expected = Reading {
            gpu: None,
            uptime: Some(1234567),
            cpu: Some(Cpu {
                all: times(9878647, 10005563),
                cores: vec![
                    (0, times(2469630, 2501820)),
                    (1, times(2469570, 2501197)),
                    (2, times(2469727, 2501264)),
                    (3, times(2469720, 2501282)),
                ],
            }),
            memory: Some(Memory {
                total: 8325541888,
                available: 7078236160,
                swap_total: 1073737728,
                swap_free: 1071116288,
            }),
            load: Some([0.15, 0.10, 0.05]),
            net: Some(vec![interface("lo", 12345, 12345), interface("eth0", 98765432, 12345678)]),
            io: Some(vec![disk("vda", 2031213568, 4159209472)]),
        };
        assert_eq!(reading(&raw), expected);
        assert!(!expected.is_empty());
    }

    #[test]
    fn the_bare_metal_fixture_parses() {
        let raw = Raw {
            stat: Some(include_str!("../tests/data/bare-metal/stat")),
            meminfo: Some(include_str!("../tests/data/bare-metal/meminfo")),
            loadavg: Some(include_str!("../tests/data/bare-metal/loadavg")),
            uptime: Some(include_str!("../tests/data/bare-metal/uptime")),
            net_dev: Some(include_str!("../tests/data/bare-metal/net_dev")),
            diskstats: Some(include_str!("../tests/data/bare-metal/diskstats")),
        };
        let cores = [
            (6134902, 6337775),
            (6134740, 6330051),
            (6135299, 6330505),
            (6134873, 6330293),
            (6135356, 6330334),
            (6135082, 6330201),
            (6134972, 6330150),
            (6135235, 6330275),
            (6135156, 6330309),
            (6135041, 6330148),
            (6135148, 6330346),
            (6135113, 6330188),
            (6135006, 6330257),
            (6135264, 6330326),
            (6135156, 6330259),
            (6134895, 6330260),
        ];
        let expected = Reading {
            gpu: None,
            uptime: Some(873451237),
            cpu: Some(Cpu {
                all: times(98169134, 101298581),
                cores: (0..).zip(cores.map(|(idle, total)| times(idle, total))).collect(),
            }),
            memory: Some(Memory {
                total: 134969643008,
                available: 101135802368,
                swap_total: 8589930496,
                swap_free: 8318418944,
            }),
            load: Some([3.42, 2.97, 2.61]),
            net: Some(vec![
                interface("lo", 987654321, 987654321),
                interface("eno1", 81234567890123, 9876543210987),
                interface("eno2", 4294967296000, 123456789012),
                interface("enp65s0f0", 5678901234, 6789012345),
                interface("docker0", 345678901, 456789012),
                interface("veth7c1d2e3", 12345678, 23456789),
            ]),
            io: Some(vec![
                disk("sda", 96079012352, 152967901184),
                disk("nvme0n1", 5056790123520, 4487901239808),
                disk("nvme1n1", 632098759680, 1200987597312),
            ]),
        };
        assert_eq!(reading(&raw), expected);
    }

    #[test]
    fn cpu_is_the_share_of_time_not_idle() {
        let before = stat("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 50 0 50 350 50 0 0 0 0 0\n");
        let after = stat("cpu  115 0 115 780 110 0 0 0 500 500\ncpu0 65 0 65 430 60 0 0 0 9 9\n");
        let sample_ = sample(Some(&before), &after);
        assert_eq!(sample_.cpu, Some(0.25));
        assert_eq!(sample_.cores, Some(vec![(0, 0.25)]));

        let first = sample(None, &after);
        assert_eq!((first.cpu, first.cores), (None, None));

        let idle_went_back = stat("cpu 200 0 100 650 100 0 0 0\n");
        assert_eq!(sample(Some(&before), &idle_went_back).cpu, Some(1.0));
    }

    #[test]
    fn cores_need_the_same_ids() {
        let before = stat("cpu 100 0 100 700 100\ncpu0 50 0 50 350 50\ncpu1 50 0 50 350 50\n");
        let after = stat("cpu 115 0 115 780 110\ncpu0 65 0 65 430 60\ncpu2 65 0 65 430 60\n");
        let sample_ = sample(Some(&before), &after);
        assert_eq!(sample_.cpu, Some(0.25));
        assert_eq!(sample_.cores, None);

        let later = stat("cpu 125 0 125 860 110\ncpu0 75 0 75 510 60\ncpu2 75 0 75 510 60\n");
        assert_eq!(sample(Some(&after), &later).cores, Some(vec![(0, 0.2), (2, 0.2)]), "cpu1 is offline");
    }

    #[test]
    fn memory_and_swap_fields() {
        let base = Memory {
            total: 1024000,
            available: 512000,
            swap_total: 0,
            swap_free: 0,
        };
        for (case, text, expected) in [
            (
                "fallback",
                "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 20 kB\nCached: 300 kB\n",
                Some(Memory { available: 430080, ..base }),
            ),
            ("no cache", "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 20 kB\n", None),
            ("no total", "MemAvailable: 500 kB\n", None),
            (
                "swap",
                "MemTotal: 1000 kB\nMemAvailable: 500 kB\nSwapTotal: 2048 kB\nSwapFree: 1024 kB\n",
                Some(Memory {
                    swap_total: 2097152,
                    swap_free: 1048576,
                    ..base
                }),
            ),
            ("no swap free", "MemTotal: 1000 kB\nMemAvailable: 500 kB\nSwapTotal: 2048 kB\n", Some(base)),
        ] {
            assert_eq!(reading(&Raw { meminfo: Some(text), ..NONE }).memory, expected, "{case}");
        }
    }

    #[test]
    fn net_rates_use_the_servers_clock() {
        let start = traffic("100.00 1.00", &[("eth0", 1000, 500), ("eth1", 0, 0)], &[]);
        let later = traffic("102.50 1.00", &[("eth0", 3500, 500), ("eth1", 0, 0)], &[]);
        assert_eq!(
            sample(Some(&start), &later).net,
            Some(vec![interface("eth0", 1000, 0), interface("eth1", 0, 0)])
        );

        let later = traffic("103.00 1.00", &[("eth0", 3000, 1500), ("eth1", 2000, 1000)], &[]);
        assert_eq!(
            sample(Some(&start), &later).net,
            Some(vec![interface("eth0", 667, 333), interface("eth1", 667, 333)])
        );
        assert_eq!(sample(None, &later).net, None);
    }

    #[test]
    fn a_reset_interface_is_left_out() {
        let start = traffic("100.00 1.00", &[("eth0", 1000, 0), ("eth1", 5000, 100)], &[]);
        let later = traffic("101.00 1.00", &[("eth0", 2000, 0), ("eth1", 10, 200), ("eth2", 7777, 7777)], &[]);
        assert_eq!(sample(Some(&start), &later).net, Some(vec![interface("eth0", 1000, 0)]));

        let loopback = traffic("101.00 1.00", &[("lo", 2000, 2000)], &[]);
        assert_eq!(loopback.net, Some(vec![interface("lo", 2000, 2000)]));
        assert_eq!(sample(Some(&start), &loopback).net, None);
    }

    #[test]
    fn disk_rates_are_per_whole_disk() {
        let names = [
            "sda",
            "sda1",
            "sda2",
            "nvme0n1",
            "nvme0n1p1",
            "mmcblk0",
            "mmcblk0p1",
            "dm-0",
            "md0",
            "loop0",
            "ram0",
            "zram0",
            "sr0",
            "vda",
            "vda1",
        ];
        let all = |uptime, sda: (u64, u64), vda: (u64, u64)| {
            let disks: Vec<_> = names
                .iter()
                .map(|&name| match name {
                    "sda" => (name, sda.0, sda.1),
                    "vda" => (name, vda.0, vda.1),
                    _ => (name, 10, 10),
                })
                .collect();
            traffic(uptime, &[], &disks)
        };
        let start = all("100.00 1.00", (1000, 1000), (4000, 4000));
        assert_eq!(
            start.io,
            Some(vec![
                disk("sda", 512000, 512000),
                disk("nvme0n1", 5120, 5120),
                disk("mmcblk0", 5120, 5120),
                disk("vda", 2048000, 2048000)
            ])
        );

        let later = all("101.00 1.00", (3000, 1500), (4000, 4000));
        assert_eq!(
            sample(Some(&start), &later).io,
            Some(vec![
                disk("sda", 1024000, 256000),
                disk("nvme0n1", 0, 0),
                disk("mmcblk0", 0, 0),
                disk("vda", 0, 0)
            ])
        );

        let reset = all("101.00 1.00", (3000, 1500), (3999, 5000));
        assert_eq!(
            sample(Some(&start), &reset).io,
            Some(vec![disk("sda", 1024000, 256000), disk("nvme0n1", 0, 0), disk("mmcblk0", 0, 0)])
        );
        assert_eq!(sample(None, &later).io, None);
    }

    #[test]
    fn counters_that_went_back_give_nothing() {
        let net_dev = format!("{NET_HEADER}  eth0: 100 0 0 0 0 0 0 0 100 0 0 0 0 0 0 0\n");
        let full = |uptime, stat| Raw {
            stat: Some(stat),
            meminfo: Some("MemTotal: 1000 kB\nMemAvailable: 500 kB\n"),
            loadavg: Some("0.50 0.25 0.10 1/2 3\n"),
            uptime: Some(uptime),
            net_dev: Some(&net_dev),
            diskstats: Some("   8 0 sda 0 0 100 0 0 0 100 0 0 0 0\n"),
        };
        let memory = Some(Memory {
            total: 1024000,
            available: 512000,
            swap_total: 0,
            swap_free: 0,
        });
        let load = Some([0.5, 0.25, 0.1]);
        let nothing = |uptime, cpu, cores| Sample {
            uptime,
            cpu,
            cores,
            memory: memory.clone(),
            load,
            net: None,
            io: None,
        };
        let start = reading(&full("200.00 1.00", "cpu 1 1 1 1\ncpu0 1 1 1 1\n"));

        let uptime_went_back = reading(&full("100.00 1.00", "cpu 2 2 2 2\ncpu0 2 2 2 2\n"));
        assert_eq!(sample(Some(&start), &uptime_went_back), nothing(Some(100), None, None));

        let no_uptime = reading(&Raw {
            uptime: None,
            ..full("100.00 1.00", "cpu 2 2 2 2\ncpu0 2 2 2 2\n")
        });
        assert_eq!(sample(Some(&start), &no_uptime), nothing(None, Some(0.75), Some(vec![(0, 0.75)])));
        let after_no_uptime = reading(&full("100.00 1.00", "cpu 3 3 3 3\ncpu0 3 3 3 3\n"));
        assert_eq!(
            sample(Some(&no_uptime), &after_no_uptime),
            nothing(Some(100), Some(0.75), Some(vec![(0, 0.75)]))
        );

        assert_eq!(sample(Some(&start), &start), nothing(Some(200), None, None));

        let total_unchanged = reading(&full("201.00 1.00", "cpu 0 2 1 1\ncpu0 0 2 1 1\n"));
        let sample_ = sample(Some(&start), &total_unchanged);
        assert_eq!((sample_.cpu, sample_.cores, sample_.memory, sample_.load), (None, None, memory.clone(), load));
        assert_eq!(sample_.net, Some(vec![interface("eth0", 0, 0)]));

        let total_went_back = reading(&full("202.00 1.00", "cpu 0 0 1 1\ncpu0 0 0 1 1\n"));
        let sample_ = sample(Some(&start), &total_went_back);
        assert_eq!((sample_.cpu, sample_.cores, sample_.memory, sample_.load), (None, None, memory, load));
    }

    #[test]
    fn garbage_never_panics() {
        let long = format!("intr {}", "0 ".repeat(1 << 19));
        let overflow = format!("cpu{}", " 18446744073709551615".repeat(8));
        let digits = "cpu 123456789012345678901234 1 2 3\ncpu0 1 2 3 123456789012345678901\n";
        let foreign = "cpu٣ 1 2 3 4\n日本語 テキスト ✓\n==> ünïcode <==\n";
        let no_colon = "Inter-|\n face |\n  eth0 1 2 3 4 5 6 7 8 9 10\n";
        let short_disk = "   8 0 sda 1 2 3\n   8 16 sdb 0 0 36028797018963968 0 0 0 1 0 0 0 0\n   8 32 sdc 0 0 1 0 0 0 36028797018963968 0\n";
        let no_unit = "MemTotal: 1000\nMemAvailable: 10 MB\n";
        let too_big = "MemTotal: 18446744073709551615 kB\nMemAvailable: 1 kB\n";
        let inputs = [
            "",
            " \t\n  \n",
            "cpu  10 20 3",
            "cpu a b c d",
            "cpux 1 2 3 4",
            digits,
            &overflow,
            &long,
            foreign,
            no_colon,
            short_disk,
            no_unit,
            too_big,
            "inf inf inf 1/2 3",
            "-1.5 -2 -3 1/2 3",
            "NaN 1 1",
            "1e300 1",
        ];
        for input in inputs {
            let raw = Raw {
                stat: Some(input),
                meminfo: Some(input),
                loadavg: Some(input),
                uptime: Some(input),
                net_dev: Some(input),
                diskstats: Some(input),
            };
            let reading_ = reading(&raw);
            sample(Some(&reading_), &reading_);
            sample(None, &reading_);
            df(&mounts(input).into_iter().map(|mount| mount.path).collect::<Vec<_>>(), input);
            df(&["/".to_owned()], input);
            assert_eq!(df(&[], input), None);
            assert_eq!(sections(input), None);
        }

        fn only<'a>(field: &str, text: &'a str) -> Raw<'a> {
            let mut raw = NONE;
            *match field {
                "stat" => &mut raw.stat,
                "meminfo" => &mut raw.meminfo,
                "loadavg" => &mut raw.loadavg,
                "uptime" => &mut raw.uptime,
                "net_dev" => &mut raw.net_dev,
                _ => &mut raw.diskstats,
            } = Some(text);
            raw
        }
        let biggest = "cpu 18446744073709551615 0 0 1 1 0 0 0\n";
        let targeted: [(&str, &[&str]); 6] = [
            (
                "stat",
                &[
                    "",
                    " \t\n  \n",
                    "cpu  10 20 3",
                    "cpu a b c d",
                    "cpux 1 2 3 4",
                    digits,
                    &overflow,
                    biggest,
                    &long,
                    foreign,
                ],
            ),
            ("meminfo", &[&long, foreign, no_unit, too_big]),
            ("loadavg", &[&long, "inf inf inf 1/2 3", "-1.5 -2 -3 1/2 3", "NaN 1 1"]),
            ("uptime", &[&long, "-1.5 -2", "NaN 1", "1e300 1"]),
            ("net_dev", &[&long, foreign, no_colon]),
            ("diskstats", &[&long, foreign, short_disk]),
        ];
        for (field, texts) in targeted {
            for text in texts {
                assert!(reading(&only(field, text)).is_empty(), "{field}");
            }
        }

        let space = |fragment, blocks, free, available, id| Space {
            fragment,
            blocks,
            free,
            available,
            id,
        };
        let mount = |path: &str| Mount {
            path: path.to_owned(),
            btrfs_device: None,
        };
        assert_eq!(
            filesystems(vec![
                (mount("/"), space(u64::MAX, u64::MAX, u64::MAX, u64::MAX, 1)),
                (mount("/a"), space(2, u64::MAX, 0, 1, 2))
            ]),
            vec![
                Filesystem {
                    display_name: None,
                    path: "/".to_owned(),
                    total: u64::MAX,
                    used: 0,
                    available: u64::MAX
                },
                Filesystem {
                    display_name: None,
                    path: "/a".to_owned(),
                    total: u64::MAX,
                    used: u64::MAX,
                    available: 2
                },
            ]
        );
    }
}
