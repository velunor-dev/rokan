//! Rokan core: connection management, port forward storage (`forwards`), the encrypted command
//! history (`commands`), the encrypted recently used remote paths (`recent`), the encrypted costs of
//! hosts and domains (`costs`), sessions, credential vault and other core logic.

pub mod access;
pub mod audit;
pub mod cloud;
pub mod commands;
pub mod connections;
pub mod costs;
pub mod datadir;
pub mod diag;
pub mod engine;
pub mod forwards;
pub mod groups;
pub mod import;
pub mod keys;
pub mod keystore;
pub mod local_fs;
pub mod platform_secrets;
pub mod recent;
pub mod shell;
pub mod ssh;
pub mod store;
#[cfg(test)]
mod testing;
pub mod trust_store;
pub mod vault;
pub mod zone;

pub mod collect {
    pub use rokan_collect::{AGENT_VERSION, PROTOCOL, desktop, latency, manage, network, newer, plugins, route, sites, stats, systemd::valid_unit, tunnel};
    pub use rokan_collect::{
        COMMAND, Cpu, CpuTimes, Disk, Filesystem, Gpu, Info, InfoDisk, Interface, Listing, Memory, PROCESS_SCRIPT, Past, Point, Process, Reading, Sample,
        Signal, Signalled, Summary, System, Target, Virtualization, kill_script, listing, quote, sample, summary, usage, virtual_interface,
    };

    pub mod docker {
        pub use rokan_collect::docker::{
            Action, ComposeAction, Container, Details, Image, Level, Mount, Network, Port, Prefix, ProbeResult, Project, PullLine, RunError, RunSpec, Volume,
            bytes, create_network, create_volume, exec_command, is_container_shell, log_level, project_members, pull_line, run_args,
        };
    }
}
