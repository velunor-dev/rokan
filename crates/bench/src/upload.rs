//! Format 1 is an allowlist. The local record includes volume names
//! and kernel versions. Only the upload projection rounds Unix seconds down to an hour.

use crate::{CpuScore, Disk, Network, Outcome};
use rokan_collect::{Info, Virtualization};
use serde::Serialize;

#[derive(Serialize)]
struct Upload<'a> {
    format_version: u32,
    bench_version: u32,
    client_version: &'a str,
    hour: i64,
    configuration: Configuration<'a>,
    cpu_single: Option<CpuScore>,
    cpu_multi: Option<CpuScore>,
    threads: u32,
    memory_gbps: Option<f64>,
    disk: Disk,
    network: &'a Network,
}

#[derive(Serialize)]
struct Configuration<'a> {
    cpu_model: &'a str,
    cores_physical: Option<u32>,
    cores_logical: Option<u32>,
    base_mhz: Option<u32>,
    memory_total: Option<u64>,
    disks: Vec<Drive<'a>>,
    virtualization: &'a str,
    arch: &'a str,
    os: &'a str,
}

#[derive(Serialize)]
struct Drive<'a> {
    model: Option<&'a str>,
    size: u64,
    ssd: Option<bool>,
}

fn os_major(os: &str) -> &str {
    let Some(start) = os.find(|c: char| c.is_ascii_digit()) else { return os };
    let digits = os[start..].bytes().take_while(u8::is_ascii_digit).count();
    &os[..start + digits]
}

pub fn upload_json(outcome: &Outcome, info: &Info, at: i64, client_version: &str) -> serde_json::Result<Vec<u8>> {
    let configuration = Configuration {
        cpu_model: &info.cpu_model,
        cores_physical: info.cores_physical,
        cores_logical: info.cores_logical,
        base_mhz: info.base_mhz,
        memory_total: info.memory_total,
        disks: info
            .disks
            .iter()
            .map(|d| Drive {
                model: d.model.as_deref(),
                size: d.size,
                ssd: d.ssd,
            })
            .collect(),
        virtualization: match &info.virtualization {
            Virtualization::Physical => "physical",
            Virtualization::Kvm => "kvm",
            Virtualization::Xen => "xen",
            Virtualization::VMware => "vmware",
            Virtualization::HyperV => "hyperv",
            Virtualization::Lxc => "lxc",
            Virtualization::OpenVz => "openvz",
            Virtualization::Docker => "docker",
            Virtualization::Other(_) => "other",
            Virtualization::Unknown => "unknown",
        },
        arch: &info.arch,
        os: os_major(&info.os),
    };
    serde_json::to_vec(&Upload {
        format_version: 1,
        bench_version: outcome.version,
        client_version,
        hour: at.div_euclid(3600) * 3600,
        configuration,
        cpu_single: outcome.cpu_single,
        cpu_multi: outcome.cpu_multi,
        threads: outcome.threads,
        memory_gbps: outcome.memory_gbps,
        disk: outcome.disk,
        network: &outcome.network,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CpuScore, Disk, Latency, Network};
    use rokan_collect::{InfoDisk, Virtualization};

    #[test]
    fn upload_bytes_are_versioned_and_private() {
        let mut info = rokan_collect::info("");
        info.cpu_model = "Example CPU".into();
        info.cores_physical = Some(4);
        info.cores_logical = Some(8);
        info.base_mhz = Some(3300);
        info.memory_total = Some(8589934592);
        info.disks.push(InfoDisk {
            name: "/Users/private-user/private-host/private-connection".into(),
            model: Some("SSD".into()),
            size: 4096,
            ssd: Some(true),
        });
        info.virtualization = Virtualization::Kvm;
        info.arch = "x86_64".into();
        info.os = "Ubuntu 24.04.2 LTS".into();
        info.kernel = "6.8.0-private-host".into();
        let outcome = Outcome {
            version: 1,
            cpu_single: Some(CpuScore {
                integer: 500,
                deflate: 1000,
                sha256: 2000,
                matrix: 4000,
                total: 1414,
            }),
            cpu_multi: Some(CpuScore {
                integer: 2000,
                deflate: 4000,
                sha256: 8000,
                matrix: 16000,
                total: 5657,
            }),
            threads: 8,
            memory_gbps: Some(42.5),
            disk: Disk::Measured {
                write_mbps: 40.0,
                read_mbps: 50.0,
                random_iops: 60.0,
            },
            network: Network::Measured {
                down_mbps: Some(70.0),
                up_mbps: Some(80.0),
                down_fault: None,
                up_fault: None,
                latency: vec![Latency {
                    region: "cf".into(),
                    ms: Some(1.5),
                }],
            },
        };
        let expected = concat!(
            r#"{"format_version":1,"bench_version":1,"client_version":"0.9.1","hour":7200,"configuration":{"cpu_model":"Example CPU","cores_physical":4,"cores_logical":8,"base_mhz":3300,"memory_total":8589934592,"#,
            r#""disks":[{"model":"SSD","size":4096,"ssd":true}],"virtualization":"kvm","arch":"x86_64","os":"Ubuntu 24"},"#,
            r#""cpu_single":{"integer":500,"deflate":1000,"sha256":2000,"matrix":4000,"total":1414},"cpu_multi":{"integer":2000,"deflate":4000,"sha256":8000,"matrix":16000,"total":5657},"threads":8,"memory_gbps":42.5,"#,
            r#""disk":{"measured":{"write_mbps":40.0,"read_mbps":50.0,"random_iops":60.0}},"network":{"measured":{"down_mbps":70.0,"up_mbps":80.0,"down_fault":null,"up_fault":null,"latency":[{"region":"cf","ms":1.5}]}}}"#,
        );
        let bytes = upload_json(&outcome, &info, 10799, "0.9.1").unwrap();
        assert_eq!(bytes, expected.as_bytes());
        let text = str::from_utf8(&bytes).unwrap();
        for secret in ["private-host", "private-connection", "private-user", "/Users/", "6.8.0", "24.04", "10799"] {
            assert!(!text.contains(secret));
        }
    }
}
