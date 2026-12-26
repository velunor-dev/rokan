//! Each required record occurs once. Unknown records are ignored.
//! The optional net row holds a score or fault per direction, then pairs of region keys and ms.

use std::fmt::Write;

use crate::{Disk, Item, Latency, NetFault, Network, Outcome, Progress, Skip, Spec, Stage};

fn record<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rows = text.split_terminator('\n').filter(|line| line.split(' ').next() == Some(name));
    let (_, value) = rows.next()?.split_once(' ')?;
    rows.next().is_none().then_some(value)
}

impl Item {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Net => "net",
        }
    }
}

impl Spec {
    pub fn from_names(names: &[&str], dir: std::path::PathBuf) -> Option<Self> {
        let mut items = Vec::new();
        for name in names {
            let item = [Item::Cpu, Item::Memory, Item::Disk, Item::Net].into_iter().find(|item| item.name() == *name)?;
            if items.contains(&item) {
                return None;
            }
            items.push(item);
        }
        if items.is_empty() || dir.as_os_str().as_encoded_bytes().contains(&0) || (dir.as_os_str().is_empty() && items.contains(&Item::Disk)) {
            return None;
        }
        Some(Self { items, dir })
    }
}

pub fn encode_progress(progress: &Progress) -> String {
    let name = match progress.stage {
        Stage::Cpu => "cpu",
        Stage::CpuMulti => "cpu-multi",
        Stage::Memory => "memory",
        Stage::DiskWrite => "disk-write",
        Stage::DiskRead => "disk-read",
        Stage::DiskRandom => "disk-random",
        Stage::NetDown => "net-down",
        Stage::NetUp => "net-up",
        Stage::Latency => "latency",
    };
    format!("progress {name} {}\n", progress.fraction)
}

pub fn decode_progress(text: &str) -> Option<Progress> {
    let (stage, fraction) = record(text, "progress")?.split_once(' ')?;
    let stage = match stage {
        "cpu" => Stage::Cpu,
        "cpu-multi" => Stage::CpuMulti,
        "memory" => Stage::Memory,
        "disk-write" => Stage::DiskWrite,
        "disk-read" => Stage::DiskRead,
        "disk-random" => Stage::DiskRandom,
        "net-down" => Stage::NetDown,
        "net-up" => Stage::NetUp,
        "latency" => Stage::Latency,
        _ => return None,
    };
    let fraction = fraction.parse().ok()?;
    (0.0..=1.0).contains(&fraction).then_some(Progress { stage, fraction })
}

fn fault_name(fault: NetFault) -> &'static str {
    match fault {
        NetFault::Dns => "dns",
        NetFault::Connect => "connect",
        NetFault::Tls => "tls",
        NetFault::Http => "http",
        NetFault::Timeout => "timeout",
        NetFault::Unsupported => "unsupported",
    }
}

fn fault(word: &str) -> Option<NetFault> {
    Some(match word {
        "dns" => NetFault::Dns,
        "connect" => NetFault::Connect,
        "tls" => NetFault::Tls,
        "http" => NetFault::Http,
        "timeout" => NetFault::Timeout,
        "unsupported" => NetFault::Unsupported,
        _ => return None,
    })
}

pub fn encode_outcome(outcome: &Outcome) -> String {
    let value = |score: Option<f64>| score.map_or_else(|| "-".to_owned(), |n| n.to_string());
    let mut text = format!(
        "version {}\ncpu {} {} {}\nmemory {}\n",
        outcome.version,
        serde_json::to_string(&outcome.cpu_single).unwrap(),
        serde_json::to_string(&outcome.cpu_multi).unwrap(),
        outcome.threads,
        value(outcome.memory_gbps)
    );
    match outcome.disk {
        Disk::NotRun => text.push_str("disk -\n"),
        Disk::Skipped(reason) => {
            let name = match reason {
                Skip::NoSpace => "no-space",
                Skip::Memory => "memory",
                Skip::Overlay => "overlay",
                Skip::Network => "network",
                Skip::FileLimit => "file-limit",
                Skip::Unwritable => "unwritable",
            };
            let _ = writeln!(text, "disk skipped {name}");
        }
        Disk::Measured {
            write_mbps,
            read_mbps,
            random_iops,
        } => {
            let _ = writeln!(text, "disk {write_mbps} {read_mbps} {random_iops}");
        }
    }
    match &outcome.network {
        Network::NotRun => {}
        Network::Failed(reason) => {
            let _ = writeln!(text, "net failed {}", fault_name(*reason));
        }
        Network::Measured {
            down_mbps,
            up_mbps,
            down_fault,
            up_fault,
            latency,
        } => {
            let speed = |mbps, reason: Option<NetFault>| reason.map_or_else(|| value(mbps), |f| fault_name(f).to_owned());
            let _ = write!(text, "net {} {}", speed(*down_mbps, *down_fault), speed(*up_mbps, *up_fault));
            for sample in latency {
                let _ = write!(text, " {} {}", sample.region, value(sample.ms));
            }
            text.push('\n');
        }
    }
    text
}

fn score(word: &str) -> Option<f64> {
    word.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0)
}

fn optional(word: &str) -> Option<Option<f64>> {
    if word == "-" { Some(None) } else { score(word).map(Some) }
}

fn network(text: &str) -> Option<Network> {
    if !text.lines().any(|line| line.split(' ').next() == Some("net")) {
        return Some(Network::NotRun);
    }
    let row = record(text, "net")?;
    if let Some(reason) = row.strip_prefix("failed ") {
        return Some(Network::Failed(fault(reason)?));
    }
    let mut fields = row.split(' ');
    let mut speed = || {
        let word = fields.next()?;
        Some(match fault(word) {
            Some(reason) => (None, Some(reason)),
            None => (optional(word)?, None),
        })
    };
    let (down_mbps, down_fault) = speed()?;
    let (up_mbps, up_fault) = speed()?;
    let mut latency = Vec::new();
    while let Some(region) = fields.next() {
        if region.is_empty() || !region.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') || latency.iter().any(|s: &Latency| s.region == region) {
            return None;
        }
        let ms = optional(fields.next()?)?;
        if crate::net::REGIONS.iter().any(|(key, _)| *key == region) {
            latency.push(Latency { region: region.into(), ms });
        }
    }
    Some(Network::Measured {
        down_mbps,
        up_mbps,
        down_fault,
        up_fault,
        latency,
    })
}

pub fn decode_outcome(text: &str) -> Option<Outcome> {
    let mut outcome = decode_hardware(text)?;
    outcome.network = network(text)?;
    Some(outcome)
}

pub(super) fn decode_hardware(text: &str) -> Option<Outcome> {
    let cpu: Vec<_> = record(text, "cpu")?.splitn(3, ' ').collect();
    let [single, multi, threads] = cpu[..] else { return None };
    let fields: Vec<_> = record(text, "disk")?.splitn(3, ' ').collect();
    let disk = match fields[..] {
        ["-"] => Disk::NotRun,
        ["skipped", reason] => Disk::Skipped(match reason {
            "no-space" => Skip::NoSpace,
            "memory" => Skip::Memory,
            "overlay" => Skip::Overlay,
            "network" => Skip::Network,
            "file-limit" => Skip::FileLimit,
            "unwritable" => Skip::Unwritable,
            _ => return None,
        }),
        [write, read, random] => Disk::Measured {
            write_mbps: score(write)?,
            read_mbps: score(read)?,
            random_iops: score(random)?,
        },
        _ => return None,
    };
    Some(Outcome {
        version: record(text, "version")?.parse().ok()?,
        cpu_single: serde_json::from_str(single).ok()?,
        cpu_multi: serde_json::from_str(multi).ok()?,
        threads: threads.parse().ok()?,
        memory_gbps: optional(record(text, "memory")?)?,
        disk,
        network: Network::NotRun,
    })
}
