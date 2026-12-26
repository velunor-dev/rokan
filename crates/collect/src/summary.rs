//! Shared history values for the monitor and agent. Store shares in permille, one-minute load
//! in hundredths and traffic in bytes per second. Exclude virtual interfaces to avoid counting
//! the same traffic twice and loopback because it stays local. Distinguish missing counters
//! from an empty set of contributing devices.

use crate::Sample;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub cpu: Option<u16>,
    pub memory: Option<u16>,
    pub swap: Option<u16>,
    pub load: Option<u32>,
    pub rx: Option<u64>,
    pub tx: Option<u64>,
    pub read: Option<u64>,
    pub written: Option<u64>,
}

pub fn summary(sample: &Sample) -> Summary {
    let memory = sample.memory.as_ref();
    let rx = sample.net.as_ref().map(|list| {
        list.iter()
            .filter(|i| !virtual_interface(&i.name))
            .fold((0, 0), |(rx, tx): (u64, u64), i| (rx.saturating_add(i.received), tx.saturating_add(i.sent)))
    });
    Summary {
        cpu: sample.cpu.map(|share| (share * 1000.0).round().clamp(0.0, 1000.0) as u16),
        memory: memory.and_then(|m| permille(m.total, m.available)),
        swap: memory.and_then(|m| permille(m.swap_total, m.swap_free)),
        load: sample.load.map(|[load, ..]| (load * 100.0).round() as u32),
        rx: rx.map(|(rx, _)| rx),
        tx: rx.map(|(_, tx)| tx),
        read: sum(&sample.io, |d| d.read),
        written: sum(&sample.io, |d| d.written),
    }
}

pub fn virtual_interface(name: &str) -> bool {
    matches!(name, "lo" | "lo0")
        || ["docker", "br-", "veth", "virbr", "cni", "flannel", "tun", "utun", "tap"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

fn sum<T>(list: &Option<Vec<T>>, pick: impl Fn(&T) -> u64) -> Option<u64> {
    list.as_ref().map(|list| list.iter().map(pick).fold(0, u64::saturating_add))
}

fn permille(total: u64, available: u64) -> Option<u16> {
    let used = u128::from(total.saturating_sub(available));
    let total = u128::from(total);
    (total > 0).then(|| ((used * 1000 + total / 2) / total) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Disk, Interface, Memory};

    fn memory(total: u64, available: u64, swap_total: u64, swap_free: u64) -> Option<Memory> {
        Some(Memory {
            total,
            available,
            swap_total,
            swap_free,
        })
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

    #[test]
    fn summary_follows_the_monitor_rules() {
        let empty = Sample {
            uptime: Some(5),
            cpu: None,
            cores: Some(vec![(0, 0.5)]),
            memory: None,
            load: None,
            net: None,
            io: None,
        };
        assert_eq!(summary(&empty), Summary::default());

        let half = u64::MAX / 2 + 1;
        let full = Sample {
            cpu: Some(0.7495),
            memory: memory(3000, 1000, 2000, 1999),
            load: Some([1.25, 9.0, 9.0]),
            net: Some(vec![interface("a", half, half), interface("b", half, half)]),
            io: Some(vec![disk("sda", half, half), disk("vda", half, half)]),
            ..empty.clone()
        };
        assert_eq!(
            summary(&full),
            Summary {
                cpu: Some(750),
                memory: Some(667),
                swap: Some(1),
                load: Some(125),
                rx: Some(u64::MAX),
                tx: Some(u64::MAX),
                read: Some(u64::MAX),
                written: Some(u64::MAX),
            }
        );

        let odd = Sample {
            cpu: Some(1.5),
            memory: memory(1000, 2000, 0, 0),
            net: Some(vec![]),
            io: Some(vec![disk("sda", 4096, 8192), disk("vda", 1024, 0)]),
            ..empty.clone()
        };
        let odd = summary(&odd);
        assert_eq!((odd.cpu, odd.memory, odd.swap), (Some(1000), Some(0), None));
        assert_eq!((odd.read, odd.written, odd.rx, odd.tx), (Some(5120), Some(8192), Some(0), Some(0)));

        let bridged = Sample {
            net: Some(vec![
                interface("eth0", 100, 10),
                interface("docker0", 50, 5),
                interface("veth1a", 50, 5),
                interface("tun0", 7, 7),
                interface("lo", 9, 9),
            ]),
            ..empty.clone()
        };
        let bridged = summary(&bridged);
        assert_eq!((bridged.rx, bridged.tx), (Some(100), Some(10)));
        assert!(virtual_interface("br-8d3338cfef43") && !virtual_interface("ens5"));

        let huge = Sample {
            cpu: Some(-0.25),
            memory: memory(u64::MAX, 0, u64::MAX, u64::MAX),
            ..empty.clone()
        };
        let huge = summary(&huge);
        assert_eq!((huge.cpu, huge.memory, huge.swap), (Some(0), Some(1000), Some(0)));

        let no_total = Sample {
            memory: memory(0, 0, 0, 0),
            ..empty
        };
        assert_eq!(summary(&no_total), Summary::default());
    }
}
