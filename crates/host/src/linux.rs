//! Linux collection and proc fixtures. Resolve sysfs, OS files and container markers relative
//! to proc's parent. Small system files are read only when they are regular files (a FIFO would
//! block), up to a fixed size. Reject oversized CPU inventories rather than misreporting missing flags.
//! Cache NVIDIA failures as well as successes across clients, but sample DRM counters live.
//!
//! Require the listing's native PID namespace. PID reuse is still possible between stat and
//! kill. Skip invalid UTF-8 mount paths since lossy conversion can redirect a query. A dead
//! mount can block statvfs indefinitely.
//!
//! The caller runs nvidia-smi with NVIDIA_ARGS and returns what it printed, or nothing when it failed.

#[cfg(target_os = "linux")]
pub(crate) mod native;

use std::ffi::{CString, OsStr};
use std::fmt::Write;
use std::fs::File;
use std::io::Read;
use std::mem::MaybeUninit;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use rokan_collect::{Filesystem, Info, PROC_FILES, Raw, Reading, Signal, Signalled, Space, System, Target, join, mounts};

pub const NVIDIA_ARGS: [&str; 2] = ["--query-gpu=name,utilization.gpu,memory.used,memory.total", "--format=csv,noheader,nounits"];
pub const TEXT_LIMIT: u64 = 128 * 1024;
const CPUINFO_LIMIT: u64 = 16 * 1024 * 1024;
const MOUNTS: usize = 64;

pub fn text(proc: &Path, name: &str) -> Option<Vec<u8>> {
    let file = File::options().read(true).custom_flags(libc::O_NONBLOCK).open(proc.join(name)).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= TEXT_LIMIT).then_some(bytes)
}

pub fn signal(proc: &Path, target: &Target, action: Signal) -> Signalled {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    signal_with(proc, target, action, hz, |pid, action| {
        let signal = match action {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        if unsafe { libc::kill(pid as libc::pid_t, signal) } == 0 {
            return Signalled::Sent;
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Signalled::Gone,
            Some(libc::EPERM | libc::EACCES) => Signalled::Denied,
            _ => Signalled::Unknown,
        }
    })
}

fn namespace(proc: &Path) -> Option<u64> {
    let status = field(proc, "self/status");
    let native = status.lines().find_map(|line| line.strip_prefix("NSpid:"))?;
    if native.trim() != std::process::id().to_string() {
        return None;
    }
    let link = std::fs::read_link(proc.join("self/ns/pid")).ok()?;
    link.to_str()?.strip_prefix("pid:[")?.strip_suffix(']')?.parse().ok().filter(|n| *n > 0)
}

fn started(pid: u32, stat: &[u8], hz: libc::c_long) -> Option<u64> {
    if !(1..=1000).contains(&hz) {
        return None;
    }
    let stat = String::from_utf8_lossy(stat);
    let (_, fields) = stat.strip_prefix(&format!("{pid} ("))?.rsplit_once(')')?;
    let fields = fields.strip_prefix(' ')?;
    let ticks = fields.split_ascii_whitespace().nth(19)?;
    let count = ticks.parse::<u64>().ok()?;
    if fields.starts_with(' ') || count.to_string() != ticks || count > i64::MAX as u64 / 1000 {
        return None;
    }
    Some(count * 1000 / hz as u64)
}

fn signal_with(proc: &Path, target: &Target, action: Signal, hz: libc::c_long, send: impl FnOnce(u32, Signal) -> Signalled) -> Signalled {
    let Some(space) = namespace(proc) else { return Signalled::Foreign };
    let boot = field(proc, "sys/kernel/random/boot_id");
    let pid = target.pid();
    let Some(stat) = text(proc, &format!("{pid}/stat")) else {
        return if proc.join(pid.to_string()).is_dir() {
            Signalled::Unknown
        } else {
            Signalled::Gone
        };
    };
    let Some(start) = started(pid, &stat, hz) else { return Signalled::Unknown };
    if !target.matches_local(&boot, space, start) {
        return Signalled::Changed;
    }
    send(pid, action)
}

pub fn reading(proc: &Path) -> Reading {
    let texts = PROC_FILES.map(|name| text(proc, name).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()));
    rokan_collect::reading(&Raw::from(texts.each_ref().map(Option::as_deref)))
}

pub struct Source {
    proc: PathBuf,
    nvidia: Box<dyn Fn() -> String + Send + Sync>,
    rows: Mutex<Option<(Instant, String)>>,
}

impl Source {
    pub fn new(proc: PathBuf, nvidia: Box<dyn Fn() -> String + Send + Sync>) -> Self {
        Self {
            proc,
            nvidia,
            rows: Mutex::default(),
        }
    }

    fn root(&self) -> &Path {
        self.proc.parent().unwrap_or(&self.proc)
    }

    pub fn reading(&self) -> Reading {
        let mut reading = reading(&self.proc);
        reading.gpu = rokan_collect::gpu_readings(&self.gpu());
        reading
    }

    pub fn info(&self) -> Result<Info, &'static str> {
        let mut cpu = Vec::new();
        if let Ok(file) = File::open(self.proc.join("cpuinfo")) {
            file.take(CPUINFO_LIMIT + 1).read_to_end(&mut cpu).map_err(|_| "unavailable")?;
            if cpu.len() as u64 > CPUINFO_LIMIT {
                return Err("unavailable");
            }
        }
        let root = self.root();
        let mut block = String::new();
        for disk in entries(&root.join("sys/block")) {
            let Some(name) = disk.file_name().and_then(OsStr::to_str) else { continue };
            let size = field(&disk, "size");
            if !size.is_empty() {
                let _ = writeln!(block, "{name}\t{size}\t{}\t{}", field(&disk, "queue/rotational"), field(&disk, "device/model"));
            }
        }
        let dmi = root.join("sys/class/dmi/id");
        let dmi = format!("{}\n{}\n", field(&dmi, "sys_vendor"), field(&dmi, "product_name"));
        let markers = [".dockerenv", "proc/vz", "proc/bc"]
            .into_iter()
            .filter(|path| root.join(path).exists())
            .collect::<Vec<_>>()
            .join("\n");
        let [kernel, os] = self.release();
        let output = join(&[
            ("cpuinfo", &cpu),
            ("meminfo", &text(&self.proc, "meminfo").unwrap_or_default()),
            ("block", block.as_bytes()),
            ("dmi", dmi.as_bytes()),
            ("cgroup", &text(&self.proc, "1/cgroup").unwrap_or_default()),
            ("markers", markers.as_bytes()),
            ("arch", std::env::consts::ARCH.as_bytes()),
            ("kernel", &kernel),
            ("os-release", &os),
            ("gpu", self.gpu().as_bytes()),
        ]);
        Ok(rokan_collect::info(&String::from_utf8_lossy(&output)))
    }

    pub fn system(&self) -> System {
        let [kernel, os] = self.release();
        rokan_collect::system(&String::from_utf8_lossy(&join(&[("kernel", &kernel), ("os-release", &os)])))
    }

    fn release(&self) -> [Vec<u8>; 2] {
        let root = self.root();
        let os = text(root, "etc/os-release").or_else(|| text(root, "usr/lib/os-release"));
        [text(&self.proc, "sys/kernel/osrelease"), os].map(Option::unwrap_or_default)
    }

    fn gpu(&self) -> String {
        let mut rows = String::new();
        for card in entries(&self.root().join("sys/class/drm")) {
            let Some(name) = card.file_name().and_then(OsStr::to_str) else { continue };
            if name.strip_prefix("card").and_then(|id| id.parse::<u32>().ok()).is_none() {
                continue;
            }
            let device = card.join("device");
            let vendor = field(&device, "vendor");
            if vendor.is_empty() {
                continue;
            }
            let _ = writeln!(rows, "card\t{vendor}\t{}", field(&device, "device"));
            if vendor == "0x1002" {
                let busy = field(&device, "gpu_busy_percent");
                let used = field(&device, "mem_info_vram_used");
                let total = field(&device, "mem_info_vram_total");
                if !busy.is_empty() || !used.is_empty() || !total.is_empty() {
                    let _ = writeln!(rows, "amd\t{busy}\t{used}\t{total}\t{}", field(&device, "product_name"));
                }
            }
        }
        let mut cache = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, output)) = cache.as_ref()
            && at.elapsed() < Duration::from_secs(5)
        {
            rows.push_str(output);
        } else {
            let output: String = (self.nvidia)().lines().map(|row| format!("nvidia\t{row}\n")).collect();
            rows.push_str(&output);
            *cache = Some((Instant::now(), output));
        }
        rows
    }
}

fn field(root: &Path, name: &str) -> String {
    text(root, name)
        .map(|bytes| String::from_utf8_lossy(&bytes).trim_end_matches('\n').to_owned())
        .unwrap_or_default()
}

fn entries(root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort_unstable();
    paths
}

pub fn filesystems(proc: &Path) -> Vec<Filesystem> {
    filesystems_with(&text(proc, "mounts").unwrap_or_default(), statvfs)
}

fn filesystems_with(table: &[u8], mut space: impl FnMut(&str) -> Option<Space>) -> Vec<Filesystem> {
    let text: String = table
        .split(|&byte| byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .flat_map(|line| [line, "\n"])
        .collect();
    let spaces = mounts(&text).into_iter().take(MOUNTS).filter_map(|mount| Some((space(&mount.path)?, mount)));
    rokan_collect::filesystems(spaces.map(|(space, mount)| (mount, space)).collect())
}

fn statvfs(path: &str) -> Option<Space> {
    let path = CString::new(path).ok()?;
    let stat = unsafe {
        let mut stat = MaybeUninit::<libc::statvfs>::uninit();
        (libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) == 0).then(|| stat.assume_init())
    }?;
    Some(Space {
        fragment: stat.f_frsize as u64,
        blocks: stat.f_blocks as u64,
        free: stat.f_bfree as u64,
        available: stat.f_bavail as u64,
        id: stat.f_fsid as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_signal_checks_identity() {
        use rokan_collect::decode_signal_request;
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path();
        for path in ["self/ns", "sys/kernel/random", "42"] {
            std::fs::create_dir_all(proc.join(path)).unwrap();
        }
        let boot = "01234567-89ab-cdef-0123-456789abcdef";
        let status = proc.join("self/status");
        std::fs::write(&status, format!("NSpid:\t{}\n", std::process::id())).unwrap();
        std::os::unix::fs::symlink("pid:[77]", proc.join("self/ns/pid")).unwrap();
        std::fs::write(proc.join("sys/kernel/random/boot_id"), format!("{boot}\n")).unwrap();
        let stat = proc.join("42/stat");
        let record = |ticks: &str| format!("42 (a ) b) S {}{ticks} 1 2\n", "0 ".repeat(18));
        std::fs::write(&stat, record("123")).unwrap();
        let check = |start: u64, space: u64, expected| {
            let (target, action) =
                decode_signal_request(&format!(r#"{{"action":"term","pid":42,"started_ms":{start},"boot":"{boot}","space":{space}}}"#)).unwrap();
            let mut fired = false;
            let answer = signal_with(proc, &target, action, 100, |pid, signal| {
                fired = true;
                assert_eq!((pid, signal), (42, Signal::Term));
                Signalled::Sent
            });
            assert_eq!(answer, expected);
            assert_eq!(fired, expected == Signalled::Sent);
        };
        check(1230, 77, Signalled::Sent);
        check(1220, 77, Signalled::Changed);
        check(1230, 78, Signalled::Changed);
        std::fs::write(proc.join("sys/kernel/random/boot_id"), "other").unwrap();
        check(1230, 77, Signalled::Changed);
        std::fs::write(proc.join("sys/kernel/random/boot_id"), boot).unwrap();
        for bad in [
            record("0123"),
            record("9223372036854776"),
            record("123").replacen("42 (", "43 (", 1),
            "42 (short) S".into(),
        ] {
            std::fs::write(&stat, bad).unwrap();
            check(1230, 77, Signalled::Unknown);
        }
        assert_eq!(started(42, record("123").as_bytes(), 1001), None);
        std::fs::remove_dir_all(proc.join("42")).unwrap();
        check(1230, 77, Signalled::Gone);
        std::fs::write(status, "NSpid: 42 1\n").unwrap();
        check(1230, 77, Signalled::Foreign);
    }

    #[test]
    fn reads_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path().join("proc");
        std::fs::create_dir(&proc).unwrap();
        std::fs::write(proc.join("stat"), "cpu 4 0 2 10 0 0 0 0 0 0\ncpu0 4 0 2 10 0 0 0 0 0 0\n").unwrap();
        std::fs::write(proc.join("meminfo"), "MemTotal: 2048 kB\nMemAvailable: 1024 kB\n").unwrap();
        let source = Source::new(proc.clone(), Box::new(String::new));
        let Reading {
            cpu,
            memory,
            uptime,
            load,
            net,
            io,
            gpu,
        } = source.reading();
        assert_eq!(cpu.unwrap().cores.len(), 1);
        assert_eq!(memory.unwrap().total, 2048 * 1024);
        assert_eq!((uptime, load, net, io, gpu), (None, None, None, None, None));
        let info = source.info().unwrap();
        assert_eq!(info.memory_total, Some(2048 * 1024));
        assert_eq!((info.cores_logical, info.disks.len(), info.gpus.len()), (None, 0, 0));
        assert_eq!(source.system(), System::default());
        assert!(super::filesystems(&proc).is_empty());
    }

    #[test]
    fn only_the_first_mounts_are_asked_in_order() {
        let mut table = b"/dev/x /bad\xff ext4 rw 0 0\ntmpfs /run tmpfs rw 0 0\n".to_vec();
        for i in 0..70 {
            table.extend_from_slice(format!("/dev/sd{i} /m{i} ext4 rw 0 0\n").as_bytes());
        }
        let mut asked = Vec::new();
        let found = filesystems_with(&table, |path| {
            asked.push(path.to_owned());
            let i: u64 = path.strip_prefix("/m")?.parse().ok()?;
            (i != 3).then_some(Space {
                fragment: 4096,
                blocks: 100,
                free: 50,
                available: 40,
                id: if i == 12 { 8 } else { i + 1 },
            })
        });
        assert_eq!(asked, (0..64).map(|i| format!("/m{i}")).collect::<Vec<_>>());
        let paths: Vec<String> = found.iter().map(|filesystem| filesystem.path.clone()).collect();
        assert_eq!(paths, (0..64).filter(|&i| i != 3 && i != 12).map(|i| format!("/m{i}")).collect::<Vec<_>>());
        assert_eq!(
            found[0],
            Filesystem {
                display_name: None,
                path: "/m0".to_owned(),
                total: 409_600,
                used: 204_800,
                available: 163_840
            }
        );
    }
}
