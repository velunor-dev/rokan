//! Configuration uses the same section framing as readings. Container markers take precedence
//! over DMI because containers may see the host's firmware. Without a recognizable hypervisor,
//! only ordinary DMI and no hypervisor flag are evidence for a physical host.
//! The first reported CPU MHz is an estimate, not necessarily the nominal clock.

use std::collections::HashSet;

use crate::{Gpu, VIRTUAL_DISKS, decimal, gpu, memory_field, script};

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    pub cpu_model: String,
    pub cores_physical: Option<u32>,
    pub cores_logical: Option<u32>,
    pub base_mhz: Option<u32>,
    pub aes: bool,
    pub virt_ext: bool,
    pub memory_total: Option<u64>,
    pub swap_total: Option<u64>,
    pub disks: Vec<InfoDisk>,
    pub gpus: Vec<Gpu>,
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub virtualization: Virtualization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoDisk {
    pub name: String,
    pub model: Option<String>,
    pub size: u64,
    pub ssd: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Virtualization {
    Physical,
    Kvm,
    Xen,
    VMware,
    HyperV,
    Lxc,
    OpenVz,
    Docker,
    Other(String),
    Unknown,
}

pub fn info(output: &str) -> Info {
    let found = script::split(output).unwrap_or_default();
    let section = |name| script::first(&found, name).unwrap_or_default();
    let system = script::system_from(&found);
    let arch = section("arch").trim();
    let mut arm = arch.starts_with("arm") || arch.starts_with("aarch64");
    let mut model = "";
    let mut logical = 0u32;
    let mut physical = HashSet::new();
    let mut mhz = None;
    let (mut aes, mut virt_ext, mut hypervisor) = (false, false, false);
    for processor in section("cpuinfo").split("\n\n") {
        let (mut socket, mut core) = (None, None);
        for line in processor.lines() {
            let Some((key, value)) = line.split_once(':') else { continue };
            let value = value.trim();
            match key.trim() {
                "processor" if decimal::<u32>(value).is_some() => logical = logical.saturating_add(1),
                "model name" if model.is_empty() => model = value,
                "CPU implementer" | "CPU part" => arm = true,
                "physical id" => socket = decimal::<u32>(value),
                "core id" => core = decimal::<u32>(value),
                "cpu MHz" if mhz.is_none() => {
                    mhz = value
                        .parse::<f64>()
                        .ok()
                        .map(f64::round)
                        .filter(|n| (0.0..=u32::MAX as f64).contains(n))
                        .map(|n| n as u32);
                }
                "flags" | "Features" => {
                    for flag in value.split_whitespace() {
                        match flag {
                            "aes" => aes = true,
                            "vmx" | "svm" => virt_ext = true,
                            "hypervisor" => hypervisor = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(pair) = socket.zip(core) {
            physical.insert(pair);
        }
    }
    let cores_logical = (logical > 0).then_some(logical);
    let cores_physical = match physical.len() {
        0 if arm => cores_logical,
        0 => None,
        count => count.try_into().ok(),
    };
    let mem = section("meminfo");
    Info {
        cpu_model: model.to_owned(),
        cores_physical,
        cores_logical,
        base_mhz: mhz,
        aes,
        virt_ext,
        memory_total: memory_field(mem, "MemTotal"),
        swap_total: memory_field(mem, "SwapTotal"),
        disks: section("block").lines().filter_map(disk).collect(),
        gpus: gpu::inventory(section("gpu")),
        os: system.os,
        kernel: system.kernel,
        arch: arch.to_owned(),
        virtualization: virtualization(section("markers"), section("cgroup"), section("dmi"), hypervisor),
    }
}

fn disk(line: &str) -> Option<InfoDisk> {
    let mut fields = line.splitn(4, '\t');
    let name = fields.next()?;
    if name.is_empty() || VIRTUAL_DISKS.iter().any(|prefix| name.starts_with(prefix)) {
        return None;
    }
    let size = decimal::<u64>(fields.next()?)?.checked_mul(512)?;
    let ssd = match fields.next()? {
        "0" => Some(true),
        "1" => Some(false),
        _ => None,
    };
    let model = fields.next()?.trim();
    Some(InfoDisk {
        name: name.to_owned(),
        model: (!model.is_empty()).then(|| model.to_owned()),
        size,
        ssd,
    })
}

fn virtualization(markers: &str, cgroup: &str, dmi: &str, hypervisor: bool) -> Virtualization {
    let has = |name| markers.lines().any(|line| line == name);
    let dmi = dmi.trim().to_ascii_lowercase();
    if has(".dockerenv") || cgroup.contains("docker") {
        Virtualization::Docker
    } else if cgroup.contains("lxc") {
        Virtualization::Lxc
    } else if has("proc/vz") && !has("proc/bc") {
        Virtualization::OpenVz
    } else if dmi.contains("qemu") || dmi.contains("kvm") {
        Virtualization::Kvm
    } else if dmi.contains("xen") {
        Virtualization::Xen
    } else if dmi.contains("vmware") {
        Virtualization::VMware
    } else if dmi.contains("microsoft corporation") && dmi.contains("virtual machine") {
        Virtualization::HyperV
    } else if hypervisor || dmi.is_empty() {
        Virtualization::Unknown
    } else {
        Virtualization::Physical
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Raw, decode_info, decode_reading, encode_info, encode_reading, join, reading};

    fn parsed(sections: &[(&str, &[u8])]) -> Info {
        info(&String::from_utf8(join(sections)).unwrap())
    }

    #[test]
    fn cpu_model_cores_and_flags() {
        let machine = parsed(&[
            ("cpuinfo", include_bytes!("../tests/data/cpuinfo-x86")),
            ("meminfo", b"MemTotal: 8192 kB\nSwapTotal: 0 kB\n"),
            ("os-release", b"PRETTY_NAME=\"Ubuntu 24.04 LTS\"\n"),
            ("kernel", b"6.8.0\n"),
            ("arch", b"x86_64\n"),
            ("gpu", b"amd\t30\t1\t2\tRadeon\n"),
        ]);
        assert_eq!(machine.cpu_model, "Intel(R) Xeon(R) CPU E5-2680 v4 @ 2.40GHz");
        assert_eq!((machine.cores_physical, machine.cores_logical), (Some(2), Some(4)));
        assert_eq!(machine.base_mhz, Some(2400));
        assert!(machine.aes && machine.virt_ext);
        assert!(parsed(&[("cpuinfo", b"flags : svm")]).virt_ext);
        assert_eq!((machine.memory_total, machine.swap_total), (Some(8388608), Some(0)));
        assert_eq!(machine.os, "Ubuntu 24.04 LTS");
        assert_eq!(machine.kernel, "6.8.0");
        assert_eq!(machine.arch, "x86_64");
        assert_eq!(machine.gpus[0].busy, Some(0.3));
        assert_eq!(decode_info(&encode_info(&machine)), Some(machine));
    }

    #[test]
    fn x86_without_topology_does_not_invent_physical_cores() {
        let machine = parsed(&[("cpuinfo", b"processor : 0\nvendor_id : GenuineIntel\nflags : ht aes\n"), ("arch", b"x86_64")]);
        assert_eq!((machine.cores_physical, machine.cores_logical), (None, Some(1)));
    }

    #[test]
    fn arm_cpuinfo_without_model_name() {
        let arm = parsed(&[("cpuinfo", include_bytes!("../tests/data/cpuinfo-arm"))]);
        assert_eq!(arm.cpu_model, "");
        assert_eq!((arm.cores_physical, arm.cores_logical), (Some(2), Some(2)));
        assert_eq!(arm.base_mhz, None);
        assert!(arm.aes && !arm.virt_ext);
    }

    #[test]
    fn virtualization_from_hypervisor_and_dmi() {
        for (dmi, expected) in [
            ("QEMU\nStandard PC", Virtualization::Kvm),
            ("VMware, Inc.\nVMware Virtual Platform", Virtualization::VMware),
            ("Microsoft Corporation\nVirtual Machine", Virtualization::HyperV),
            ("Xen\nHVM domU", Virtualization::Xen),
            ("", Virtualization::Unknown),
        ] {
            let machine = parsed(&[("cpuinfo", b"flags : sse hypervisor aes"), ("dmi", dmi.as_bytes())]);
            assert_eq!(machine.virtualization, expected);
        }
    }

    #[test]
    fn containers_without_dmi() {
        for (section, value, expected) in [
            ("markers", ".dockerenv\n", Virtualization::Docker),
            ("cgroup", "0::/lxc/101\n", Virtualization::Lxc),
            ("markers", "proc/vz\n", Virtualization::OpenVz),
            ("markers", "proc/vz\nproc/bc\n", Virtualization::Unknown),
        ] {
            assert_eq!(parsed(&[(section, value.as_bytes())]).virtualization, expected);
        }
        assert_eq!(parsed(&[("markers", b".dockerenv"), ("dmi", b"QEMU")]).virtualization, Virtualization::Docker);
    }

    #[test]
    fn physical_only_without_hypervisor_flag() {
        let host = parsed(&[("cpuinfo", b"flags : aes vmx"), ("dmi", b"Dell Inc.\nPowerEdge")]);
        assert_eq!(host.virtualization, Virtualization::Physical);
        assert_eq!(info("").virtualization, Virtualization::Unknown);
        assert_eq!(info("==> dmi <==\nDell\n").virtualization, Virtualization::Unknown);
    }

    #[test]
    fn block_lines_give_whole_disks() {
        let machine = parsed(&[(
            "block",
            b"nvme0n1\t1953525168\t0\t\nsda\t2048\t1\tDisk model  \nloop0\t24\t0\t\nsdb\t18446744073709551615\t1\t",
        )]);
        assert_eq!(
            machine.disks,
            [
                InfoDisk {
                    name: "nvme0n1".into(),
                    model: None,
                    size: 1000204886016,
                    ssd: Some(true)
                },
                InfoDisk {
                    name: "sda".into(),
                    model: Some("Disk model".into()),
                    size: 1048576,
                    ssd: Some(false)
                },
            ]
        );
        assert_eq!(decode_info(&encode_info(&machine)), Some(machine));
    }

    #[test]
    fn info_round_trips_through_the_neutral_encoding() {
        let mut machine = info("");
        for kind in [
            Virtualization::Physical,
            Virtualization::Kvm,
            Virtualization::Xen,
            Virtualization::VMware,
            Virtualization::HyperV,
            Virtualization::Lxc,
            Virtualization::OpenVz,
            Virtualization::Docker,
            Virtualization::Other("带 空格".into()),
            Virtualization::Unknown,
        ] {
            machine.virtualization = kind;
            assert_eq!(decode_info(&encode_info(&machine)), Some(machine.clone()));
        }
        machine.disks.push(InfoDisk {
            name: "disk 0".into(),
            model: Some("-".into()),
            size: 42,
            ssd: None,
        });
        assert_eq!(decode_info(&encode_info(&machine)), Some(machine));
        assert_eq!(decode_info("future only\n"), None);
    }

    #[test]
    fn unknown_record_lines_are_ignored() {
        let r = reading(&Raw::from([None; 6]));
        let machine = info("");
        let insert = |text: String| text.replacen('\n', "\nfuture 1 2 3\n", 1);
        assert_eq!(decode_reading(&insert(encode_reading(&r))), Some(r));
        assert_eq!(decode_info(&insert(encode_info(&machine))), Some(machine));
    }
}
