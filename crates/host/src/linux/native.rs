//! This machine, for the app. Processes come from the script that also reads remote hosts.
//! ARM kernels give only the part number of the processor, lscpu knows its name.
//! nvidia-smi cannot be killed while its driver is stuck, so it also runs behind a Limited.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use rokan_collect::{Filesystem, Info, Listing, PROCESS_SCRIPT, Reading, Signal, Signalled, System, Target};

use super::{NVIDIA_ARGS, Source};
use crate::Limited;

const PROC: &str = "/proc";

static SOURCE: LazyLock<Source> = LazyLock::new(|| {
    let cards = Limited::new(|| output(Command::new("timeout").args(["-s", "KILL", "5", "nvidia-smi"]).args(NVIDIA_ARGS)));
    Source::new(PROC.into(), Box::new(move || cards.ask(Duration::from_secs(5)).unwrap_or_default()))
});

fn output(command: &mut Command) -> String {
    match command.stdin(Stdio::null()).stderr(Stdio::null()).output() {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout).into_owned(),
        _ => String::new(),
    }
}

pub fn reading() -> Reading {
    SOURCE.reading()
}

pub fn filesystems() -> Vec<Filesystem> {
    super::filesystems(Path::new(PROC))
}

pub fn listing() -> Listing {
    rokan_collect::listing(&output(Command::new("sh").args(["-c", PROCESS_SCRIPT]))).unwrap_or_else(|| Listing {
        boot: String::new(),
        uptime_ms: 0,
        space: None,
        processes: Vec::new(),
    })
}

pub fn signal(target: &Target, signal: Signal) -> Signalled {
    super::signal(Path::new(PROC), target, signal)
}

pub fn system() -> System {
    SOURCE.system()
}

pub fn info() -> Info {
    let mut info = SOURCE.info().unwrap_or_else(|_| rokan_collect::info(""));
    if info.cpu_model.is_empty() {
        info.cpu_model = models(&output(Command::new("lscpu").env("LC_ALL", "C")));
    }
    info
}

fn models(lscpu: &str) -> String {
    let names = lscpu.lines().filter_map(|line| line.trim().strip_prefix("Model name:"));
    names.map(str::trim).filter(|name| *name != "-").collect::<Vec<_>>().join(" + ")
}

#[test]
fn arm_models_come_from_lscpu() {
    let two = "Vendor ID: ARM\n  Model name:   Cortex-A55\n    Model: 0\n  Model name:   Cortex-A76\n";
    assert_eq!(models(two), "Cortex-A55 + Cortex-A76");
    assert_eq!(models("Vendor ID: Apple\nModel name: -\n"), "");
}

#[test]
fn linux_host_reads_this_machine() {
    let now = reading();
    let cores = now.cpu.unwrap().cores.len();
    assert!(cores > 0);
    assert!(now.memory.unwrap().total > 0);
    assert_eq!(info().cores_logical, Some(cores as u32));
    assert!(!filesystems().is_empty());
    assert!(!system().kernel.is_empty() && !system().os.is_empty());

    let mut child = Command::new("sleep").arg("60").spawn().unwrap();
    let list = listing();
    assert!(list.processes.iter().any(|process| process.pid == std::process::id()));
    let target = list.target(child.id()).unwrap();
    assert_eq!(signal(&target, Signal::Kill), Signalled::Sent);
    child.wait().unwrap();
    assert_eq!(signal(&target, Signal::Kill), Signalled::Gone);
}
