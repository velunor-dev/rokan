//! Short deadlines and small workloads for the sshd fixture only. Production has no overrides.

use std::path::Path;
use std::time::Duration;

use rokan_agent::{LIMITS, Layout, Limits, run_with_limits};
use rokan_bench::Scale;

fn main() -> std::io::Result<()> {
    let short = Duration::from_millis(50);
    let limits = Limits {
        firewall_confirm: match std::env::var("ROKAN_E2E_FIREWALL_CONFIRM").as_deref() {
            Ok("5") => Duration::from_secs(5),
            Ok("30") => Duration::from_secs(30),
            _ => LIMITS.firewall_confirm,
        },
        bench: Scale {
            cpu: short,
            memory: short,
            disk_bytes: 1 << 20,
            random: short,
            ..Scale::FULL
        },
        bench_timeout: Duration::from_secs(3),
        ..LIMITS
    };
    let layout = Layout {
        root: std::env::args_os().next_back().unwrap().into(),
    };
    run_with_limits(&layout, Path::new("/proc"), limits)
}
