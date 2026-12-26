//! Keep decrypted configuration only while unlocked. Capture the vault and link generations
//! before collection, then check both under the vault commit guard before saving the result.
//!
//! A line tells Windows by its greeting. The core then saves an entry with nothing but the name of the system, or
//! drops the entry of a host that is Windows no more. The copy here follows when the line arrives, so that the system
//! is known after the line is gone. Such an entry does not count as fetched. The history and the certificate alerts of the
//! old system go at the same moment.

use super::*;
use rokan_core::collect::{Info, InfoDisk, Virtualization};
use rokan_core::ssh::windows_info;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostGpu {
    pub name: String,
    pub busy: Option<u16>,
    pub level: MonitorLevel,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub busy_text: String,
    pub vram_text: String,
}

impl HostGpu {
    pub(super) fn new(gpu: &Gpu, mac: bool, lang: &str) -> Self {
        let busy = gpu.busy.map(permille);
        Self {
            name: gpu_name(&gpu.name, lang),
            busy,
            level: MonitorLevel::Normal,
            vram_used: gpu.vram_used,
            vram_total: gpu.vram_total,
            busy_text: busy.map(format::percent).unwrap_or_default(),
            vram_text: match (gpu.vram_used, gpu.vram_total) {
                (Some(used), Some(total)) => format!("{} / {}", format::bytes(used), format::bytes(total)),
                (Some(used), None) if mac => Text::new("monitor-shared-memory").arg("size", Arg::Str(format::bytes(used))).render(lang),
                _ => String::new(),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum InfoGroup {
    Cpu,
    Memory,
    Disk,
    Gpu,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct InfoLine {
    pub group: InfoGroup,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub key: String,
    #[cfg_attr(feature="uniffi",uniffi(default=None))]
    pub model: Option<String>,
    pub label: String,
    pub value: String,
}

impl Core {
    pub(crate) fn remove_host_info(&self, id: Uuid) -> bool {
        let mut cache = self.host_info.lock().unwrap();
        let removed = cache.as_mut().and_then(|hosts| hosts.remove(&id)).is_some();
        if removed {
            self.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        removed
    }

    pub(crate) async fn load_host_info(&self) {
        let info = self.backend.host_info().await.ok();
        let results = self.backend.bench_results().await.unwrap_or_default();
        self.while_unlocked(|| {
            *self.host_info.lock().unwrap() = info;
            self.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.bench.loaded(results);
        });
    }
}

pub(super) fn windows(info: &Info) -> bool {
    info.os.starts_with("Windows")
}

pub(super) fn unavailable() -> AppError {
    app_error(&Text::new("monitor-info-unavailable"))
}

impl Inner {
    pub(super) fn remember_systems(&self, arrived: Vec<(Uuid, Line)>) {
        let mut systems: Vec<_> = arrived.into_iter().map(|(id, line)| (id, self.core.backend.line_windows(id, line))).collect();
        let mut cache = self.core.host_info.lock().unwrap();
        let Some(hosts) = cache.as_mut() else { return };
        systems.retain(|(id, now)| *now != hosts.get(id).is_some_and(|(info, _)| windows(info)));
        for &(id, now) in &systems {
            if now {
                hosts.insert(id, (windows_info(), super::now() as i64 / 1000));
            } else {
                hosts.remove(&id);
            }
            self.core.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        drop(cache);
        for (id, _) in systems {
            if let Some(history) = self.lock().histories.get_mut(&id) {
                history.clear();
            }
            self.core.forget_certs(id);
        }
    }

    pub(super) fn check_info(self: &Arc<Self>, id: Uuid, row: &mut Row) {
        let Some(unlocked) = self.core.unlocked() else { return };
        if row.info_checked == Some(unlocked) {
            return;
        }
        let Some(stored) = self
            .core
            .host_info
            .lock()
            .unwrap()
            .as_ref()
            .map(|hosts| hosts.get(&id).is_some_and(|(info, _)| *info != windows_info()))
        else {
            return;
        };
        row.info_checked = Some(unlocked);
        if !stored && let Some(link) = row.link.clone() {
            let (inner, generation) = (self.clone(), row.generation);
            row.info_task = Some(self.spawn(async move {
                let _ = inner.fetch_info(id, generation, unlocked, link).await;
            }));
        }
    }

    pub(super) async fn fetch_info(&self, id: Uuid, generation: u64, unlocked: u64, link: Arc<dyn MonitorLink>) -> Result<(), AppError> {
        if self.core.unlocked() != Some(unlocked) {
            return Err(crate::app::locked());
        }
        let mut info = link.info().await.map_err(|_| unavailable())?;
        if info.os.starts_with("macOS") {
            info.disks = link
                .disks()
                .await
                .map_err(|_| unavailable())?
                .ok_or_else(unavailable)?
                .into_iter()
                .map(|fs| InfoDisk {
                    name: fs.display_name.unwrap_or(fs.path),
                    size: fs.total,
                    model: None,
                    ssd: None,
                })
                .collect();
        }
        let commit = self.core.root_commit().await;
        if self.core.unlocked() != Some(unlocked) {
            return Err(crate::app::locked());
        }
        if self.lock().rows.get(&id).is_none_or(|row| row.generation != generation) {
            return Err(unavailable());
        }
        let at = self
            .core
            .backend
            .save_host_info(id, link.endpoint().cloned(), info.clone())
            .await
            .map_err(|e| crate::app::failed(&e))?
            .ok_or_else(unavailable)?;
        self.core.host_info.lock().unwrap().get_or_insert_with(Default::default).insert(id, (info, at));
        self.core.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        drop(commit);
        self.core.notify(ModelId::Monitor);
        Ok(())
    }
}

fn gpu_name(name: &str, lang: &str) -> String {
    for (prefix, label) in [
        ("Intel GPU ", "monitor-info-intel"),
        ("AMD GPU ", "monitor-info-amd"),
        ("NVIDIA GPU ", "monitor-info-nvidia"),
        ("GPU ", "monitor-info-generic"),
    ] {
        if let Some(id) = name.strip_prefix(prefix).filter(|id| id.starts_with("0x")) {
            return Text::new(label).arg("id", Arg::Str(sanitize(id, false, NAME_CHARS))).render(lang);
        }
    }
    sanitize(name, false, PATH_CHARS)
}

pub(super) fn info_lines(info: &Info, arm: Option<rokan_host::ArmCpu>, lang: &str) -> Vec<InfoLine> {
    use InfoGroup::*;
    let mut lines = Vec::new();
    let text = |key| Text::new(key).render(lang);
    let mut push = |group, label, value: String| {
        let value = sanitize(&value, false, PATH_CHARS);
        if !value.is_empty() {
            lines.push(InfoLine {
                group,
                label: text(label),
                key: label.into(),
                model: None,
                value,
            });
        }
    };
    push(Cpu, "monitor-info-model", info.cpu_model.clone());
    let instructions = if let Some(arm) = arm {
        if let Some((performance, efficiency)) = arm.cores {
            let cores = Text::new("monitor-info-arm-cores")
                .arg("count", Arg::Num(i64::from(performance) + i64::from(efficiency)))
                .arg("performance", Arg::Num(performance.into()))
                .arg("efficiency", Arg::Num(efficiency.into()))
                .render(lang);
            push(Cpu, "ui-system-cores", cores);
        } else if let Some(n) = info.cores_physical.or(info.cores_logical) {
            push(Cpu, "ui-system-cores", n.to_string());
        }
        arm.version.to_owned()
    } else {
        let cores = [(info.cores_physical, "ui-system-physical"), (info.cores_logical, "ui-system-logical")]
            .into_iter()
            .filter_map(|(n, key)| n.map(|n| Text::new(key).arg("count", Arg::Str(n.to_string())).render(lang)))
            .collect::<Vec<_>>()
            .join(" · ");
        push(Cpu, "ui-system-cores", cores);
        let amd = info.cpu_model.contains("AMD");
        let intel = info.cpu_model.contains("Intel");
        let mut parts = Vec::new();
        if info.aes {
            parts.push(if amd || intel { "AES-NI" } else { "AES" }.to_owned())
        }
        if info.virt_ext {
            parts.push(if amd {
                "AMD-V".into()
            } else if intel {
                "VT-x".into()
            } else {
                text("monitor-info-virtualization")
            })
        }
        parts.join(" · ")
    };
    if let Some(mhz) = info.base_mhz {
        push(Cpu, "monitor-info-frequency", format!("{mhz} MHz"));
    }
    push(Cpu, "ui-system-instructions", instructions);
    if let Some(total) = info.memory_total {
        push(Memory, "monitor-info-memory", format::bytes(total));
    }
    if let Some(total) = info.swap_total {
        push(Memory, "monitor-info-swap", format::bytes(total));
    }
    push(System, "monitor-info-os", info.os.clone());
    push(System, "monitor-info-kernel", info.kernel.clone());
    push(System, "monitor-info-arch", info.arch.clone());
    let kind = match &info.virtualization {
        Virtualization::Physical => text("monitor-info-bare-metal"),
        Virtualization::Kvm => "KVM".into(),
        Virtualization::Xen => "Xen".into(),
        Virtualization::VMware => "VMware".into(),
        Virtualization::HyperV => "Hyper-V".into(),
        Virtualization::Lxc => "LXC".into(),
        Virtualization::OpenVz => "OpenVZ".into(),
        Virtualization::Docker => "Docker".into(),
        Virtualization::Other(name) if name == "macOS VM" => text("monitor-info-macos-vm"),
        Virtualization::Other(name) => name.clone(),
        Virtualization::Unknown => text("monitor-info-unknown"),
    };
    push(System, "monitor-info-virtualization", kind);
    for disk in &info.disks {
        let mut value = format::bytes(disk.size);
        if disk.ssd == Some(true) {
            value.push_str(" · SSD")
        }
        lines.push(InfoLine {
            group: Disk,
            key: "monitor-info-device".into(),
            label: sanitize(&disk.name, false, PATH_CHARS),
            value,
            model: disk.model.as_ref().map(|m| sanitize(m, false, PATH_CHARS)).filter(|m| !m.is_empty()),
        });
    }
    for gpu in &info.gpus {
        lines.push(InfoLine {
            group: Gpu,
            key: "monitor-info-model".into(),
            label: gpu_name(&gpu.name, lang),
            value: gpu.vram_total.map(format::bytes).unwrap_or_default(),
            model: None,
        });
    }
    lines
}
