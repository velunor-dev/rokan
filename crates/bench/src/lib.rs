//! Scores from different workload versions must not be compared. Only bump BENCH_VERSION
//! when a workload changes. Progress is local to the current stage.
//! A missing result means cancellation when the flag is set, otherwise worker resource exhaustion.

mod cpu;
mod disk;
mod memory;
mod net;
mod upload;
mod wire;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub use cpu::CpuScore;
pub use disk::clean;
pub use net::{Endpoints, Tls};
pub use upload::upload_json;
pub use wire::{decode_outcome, decode_progress, encode_outcome, encode_progress};

pub const BENCH_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Cpu,
    Memory,
    Disk,
    Net,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub items: Vec<Item>,
    pub dir: PathBuf,
}

#[derive(Clone, Copy, Debug)]
pub struct Scale {
    pub cpu: Duration,
    pub memory: Duration,
    pub disk_bytes: u64,
    pub random: Duration,
    pub net: Duration,
    pub net_streams: usize,
}

impl Scale {
    pub const FULL: Scale = Scale {
        cpu: Duration::from_secs(3),
        memory: Duration::from_secs(2),
        disk_bytes: 256 << 20,
        random: Duration::from_secs(3),
        net: Duration::from_secs(5),
        net_streams: 4,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Cpu,
    CpuMulti,
    Memory,
    DiskWrite,
    DiskRead,
    DiskRandom,
    NetDown,
    NetUp,
    Latency,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub fraction: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub version: u32,
    pub cpu_single: Option<CpuScore>,
    pub cpu_multi: Option<CpuScore>,
    pub threads: u32,
    pub memory_gbps: Option<f64>,
    pub disk: Disk,
    pub network: Network,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    NotRun,
    Failed(NetFault),
    Measured {
        down_mbps: Option<f64>,
        up_mbps: Option<f64>,
        down_fault: Option<NetFault>,
        up_fault: Option<NetFault>,
        latency: Vec<Latency>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetFault {
    Dns,
    Connect,
    Tls,
    Http,
    Timeout,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Latency {
    pub region: String,
    pub ms: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disk {
    NotRun,
    Skipped(Skip),
    Measured { write_mbps: f64, read_mbps: f64, random_iops: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    NoSpace,
    Memory,
    Overlay,
    Network,
    Unwritable,
    FileLimit,
}

struct Runner<'a> {
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(Progress),
    last: Instant,
}

impl Runner<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn report(&mut self, stage: Stage, fraction: f32) {
        if fraction == 0.0 || fraction == 1.0 || self.last.elapsed() >= Duration::from_millis(100) {
            (self.progress)(Progress { stage, fraction });
            self.last = Instant::now();
        }
    }
}

pub fn run(spec: &Spec, scale: &Scale, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Option<Outcome> {
    run_with(spec, scale, Endpoints::fixed(), Tls::Webpki, cancel, progress)
}

pub fn run_with(spec: &Spec, scale: &Scale, endpoints: Endpoints, tls: Tls, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Option<Outcome> {
    let mut runner = Runner {
        cancel,
        progress,
        last: Instant::now(),
    };
    if runner.cancelled() {
        return None;
    }
    let mut outcome = Outcome {
        version: BENCH_VERSION,
        cpu_single: None,
        cpu_multi: None,
        threads: 0,
        memory_gbps: None,
        disk: Disk::NotRun,
        network: Network::NotRun,
    };
    if spec.items.contains(&Item::Cpu) && !runner.cancelled() {
        outcome.cpu_single = Some(cpu::measure(&mut runner, Stage::Cpu, scale.cpu, 1)?);
        if runner.cancelled() {
            return None;
        }
        outcome.threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        outcome.cpu_multi = Some(cpu::measure(&mut runner, Stage::CpuMulti, scale.cpu, outcome.threads)?);
    }
    if spec.items.contains(&Item::Memory) && !runner.cancelled() {
        outcome.memory_gbps = Some(memory::measure(&mut runner, scale.memory)?);
    }
    if spec.items.contains(&Item::Disk) && !runner.cancelled() {
        outcome.disk = disk::measure(&mut runner, &spec.dir, scale).unwrap_or_else(Disk::Skipped);
    }
    if spec.items.contains(&Item::Net) && !runner.cancelled() {
        outcome.network = net::measure(&mut runner, scale, endpoints, tls);
    }
    (!runner.cancelled()).then_some(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread, time::Instant};

    pub(super) const SMALL: Scale = Scale {
        cpu: Duration::from_millis(50),
        memory: Duration::from_millis(50),
        disk_bytes: 1 << 20,
        random: Duration::from_millis(50),
        net: Duration::from_millis(300),
        net_streams: 2,
    };

    fn spec(items: Vec<Item>) -> Spec {
        Spec { items, dir: PathBuf::new() }
    }

    pub(super) fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("rokan-bench-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        path
    }

    fn measure(spec: &Spec) -> Outcome {
        run(spec, &SMALL, &AtomicBool::new(false), &mut |_| {}).unwrap()
    }

    #[test]
    fn cpu_and_memory_give_positive_finite_scores() {
        let mut stages = Vec::new();
        let outcome = run(&spec(vec![Item::Cpu, Item::Memory]), &SMALL, &AtomicBool::new(false), &mut |p| {
            assert!((0.0..=1.0).contains(&p.fraction));
            if p.fraction == 1.0 {
                stages.push(p.stage);
            }
        })
        .unwrap();
        assert_eq!(stages, [Stage::Cpu, Stage::CpuMulti, Stage::Memory]);
        assert_eq!(outcome.version, 1);
        assert!(outcome.memory_gbps.is_some_and(|n| n.is_finite() && n > 0.0));
        for score in [outcome.cpu_single.unwrap(), outcome.cpu_multi.unwrap()] {
            assert!(
                [score.integer, score.deflate, score.sha256, score.matrix, score.total]
                    .into_iter()
                    .all(|n| n > 0)
            );
        }
    }

    #[test]
    fn multi_core_uses_every_logical_core() {
        let outcome = measure(&spec(vec![Item::Cpu]));
        assert_eq!(outcome.threads as usize, thread::available_parallelism().unwrap().get());
        assert_eq!(outcome.memory_gbps, None);
    }

    #[test]
    fn disk_measures_and_leaves_no_files() {
        let parent = temp_dir("measure");
        let dir = parent.join("bench");
        let outcome = measure(&Spec { items: vec![Item::Disk], dir });
        fs::remove_dir(parent).unwrap();
        let Disk::Measured {
            write_mbps,
            read_mbps,
            random_iops,
        } = outcome.disk
        else {
            panic!("{:?}", outcome.disk);
        };
        for score in [write_mbps, read_mbps, random_iops] {
            assert!(score.is_finite() && score > 0.0);
        }
    }

    #[test]
    fn disk_smaller_than_one_random_block_is_not_run() {
        let dir = temp_dir("small");
        let spec = Spec { items: vec![Item::Disk], dir };
        let scale = Scale { disk_bytes: 4095, ..SMALL };
        let outcome = run(&spec, &scale, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(outcome.disk, Disk::NotRun);
        fs::remove_dir(spec.dir).unwrap();
    }

    #[test]
    fn disk_unlinks_before_io_and_preserves_replacements() {
        let root = temp_dir("swap");
        let link = root.join("link");
        let real = root.join("real");
        let other = root.join("other");
        fs::create_dir(&real).unwrap();
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let spec = Spec {
            items: vec![Item::Disk],
            dir: link.join("bench"),
        };
        let mut visible = false;
        run(&spec, &SMALL, &AtomicBool::new(false), &mut |p| {
            if p.stage == Stage::DiskWrite && p.fraction == 0.0 {
                visible = fs::read_dir(&spec.dir).unwrap().next().is_some();
                fs::remove_file(&link).unwrap();
                std::os::unix::fs::symlink(&other, &link).unwrap();
                fs::create_dir(other.join("bench")).unwrap();
            }
        });
        let ok = !visible && !real.join("bench").exists() && other.join("bench").is_dir();
        fs::remove_dir_all(root).unwrap();
        assert!(ok);
    }

    #[test]
    fn disk_removes_only_new_ancestors_even_after_partial_creation() {
        let root = temp_dir("parents");
        let nested = root.join("one/two/three");
        let _ = measure(&Spec {
            items: vec![Item::Disk],
            dir: nested.clone(),
        });
        let _ = measure(&Spec {
            items: vec![Item::Disk],
            dir: root.join("partial").join("x".repeat(300)),
        });
        let count = fs::read_dir(&root).unwrap().count();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn cancel_mid_disk_removes_the_file_and_returns_none() {
        let parent = temp_dir("cancel");
        let spec = Spec {
            items: vec![Item::Disk],
            dir: parent.join("bench"),
        };
        let cancel = AtomicBool::new(false);
        let outcome = run(&spec, &SMALL, &cancel, &mut |p| {
            if p.stage == Stage::DiskRead {
                assert_eq!(fs::read_dir(&spec.dir).unwrap().count(), 0);
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(outcome, None);
        fs::remove_dir(parent).unwrap();
    }

    #[test]
    fn cancel_stops_within_a_second() {
        let cancel = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(|| run(&spec(vec![Item::Cpu, Item::Memory]), &Scale::FULL, &cancel, &mut |_| {}));
            thread::sleep(Duration::from_millis(100));
            let start = Instant::now();
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(worker.join().unwrap(), None);
            assert!(start.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn missing_parent_or_readonly_dir_skips_disk_only() {
        let parent = temp_dir("unwritable");
        let file = parent.join("file");
        fs::write(&file, "keep").unwrap();
        let outcome = measure(&Spec {
            items: vec![Item::Cpu, Item::Disk],
            dir: file.join("bench"),
        });
        assert!(outcome.cpu_single.is_some() && outcome.cpu_multi.is_some());
        assert_eq!(outcome.disk, Disk::Skipped(Skip::Unwritable));
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
        fs::remove_file(file).unwrap();
        fs::remove_dir(parent).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tmpfs_is_skipped() {
        let shm = std::path::Path::new("/dev/shm");
        if shm.is_dir() {
            let dir = shm.join(format!("rokan-bench-{}", std::process::id()));
            assert_eq!(
                measure(&Spec {
                    items: vec![Item::Disk],
                    dir: dir.clone()
                })
                .disk,
                Disk::Skipped(Skip::Memory)
            );
            assert!(!dir.exists());
        }
    }

    #[test]
    fn items_not_asked_are_not_run() {
        let outcome = measure(&spec(vec![Item::Memory]));
        assert!(outcome.memory_gbps.is_some());
        assert_eq!(outcome.cpu_single, None);
        assert_eq!(outcome.cpu_multi, None);
        assert_eq!(outcome.disk, Disk::NotRun);
    }

    #[test]
    fn wire_round_trips() {
        let spec = Spec {
            items: vec![Item::Disk, Item::Memory, Item::Cpu],
            dir: "测 试\n\t\\\r".into(),
        };
        let names: Vec<_> = spec.items.iter().map(|item| item.name()).collect();
        assert_eq!(Spec::from_names(&names, spec.dir.clone()), Some(spec));
        for stage in [Stage::Cpu, Stage::CpuMulti, Stage::Memory, Stage::DiskWrite, Stage::DiskRead, Stage::DiskRandom] {
            let p = Progress { stage, fraction: 0.125 };
            assert_eq!(decode_progress(&format!("future x\n{}", encode_progress(&p))), Some(p));
        }
        for disk in [
            Disk::NotRun,
            Disk::Skipped(Skip::NoSpace),
            Disk::Skipped(Skip::Memory),
            Disk::Skipped(Skip::Overlay),
            Disk::Skipped(Skip::Network),
            Disk::Skipped(Skip::FileLimit),
            Disk::Skipped(Skip::Unwritable),
            Disk::Measured {
                write_mbps: 2.5,
                read_mbps: 3.5,
                random_iops: 42.0,
            },
        ] {
            let outcome = Outcome {
                version: 2,
                cpu_single: Some(CpuScore {
                    integer: 5,
                    deflate: 10,
                    sha256: 20,
                    matrix: 10,
                    total: 10,
                }),
                cpu_multi: Some(CpuScore {
                    integer: 50,
                    deflate: 100,
                    sha256: 200,
                    matrix: 100,
                    total: 100,
                }),
                threads: 8,
                memory_gbps: None,
                disk,
                network: Network::NotRun,
            };
            assert_eq!(decode_outcome(&format!("future x\n{}", encode_outcome(&outcome))), Some(outcome));
        }
    }

    #[test]
    fn wire_rejects_garbage_without_panicking() {
        for names in [&[][..], &["cpu", "cpu"], &["bad"], &["disk"]] {
            assert_eq!(Spec::from_names(names, PathBuf::new()), None);
        }
        for bad in ["progress cpu", "progress cpu NaN", "progress cpu 1.1", "progress unknown 0.5"] {
            assert_eq!(decode_progress(bad), None);
        }
        assert!(decode_outcome("version 1\ncpu 12 23 4\nmemory 45\ndisk -\n").is_none());
        assert!(decode_outcome("version 1\ncpu - - 0\nmemory 45\ndisk -\n").is_none());
        let valid = "version 1\ncpu null null 0\nmemory 45\ndisk 67 89 10\n";
        assert!(decode_outcome(valid).is_some());
        for bad in [
            valid.replace("cpu null", "cpu NaN"),
            valid.replace("45", "inf"),
            valid.replace("89", "-inf"),
            valid.replace(" 10", ""),
        ] {
            assert_eq!(decode_outcome(&bad), None);
        }
    }
}
