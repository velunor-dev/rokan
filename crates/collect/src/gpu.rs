//! NVIDIA names can contain commas, so only split off the three trailing numeric columns.
//! AMD memory is already in bytes. NVIDIA reports MiB.
//! AMD metrics immediately follow their DRM card. The fixed NVIDIA query has no PCI IDs,
//! so each valid NVIDIA row replaces one fallback in DRM order.

use crate::decimal;

#[derive(Debug, Clone, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub busy: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
}

pub fn gpus(text: &str) -> Vec<Gpu> {
    parse(text, false)
}

pub fn gpu_readings(text: &str) -> Option<Vec<Gpu>> {
    let mut cards = gpus(text);
    cards.retain(|card| card.busy.is_some());
    (!cards.is_empty()).then_some(cards)
}

pub(super) fn inventory(text: &str) -> Vec<Gpu> {
    parse(text, true)
}

fn parse(text: &str, inventory: bool) -> Vec<Gpu> {
    let mut cards = Vec::new();
    let mut nvidia = std::collections::VecDeque::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(card) = gpu(line) {
            if inventory && line.starts_with("nvidia\t") {
                nvidia.pop_front();
            }
            cards.push(card);
            continue;
        }
        let Some((vendor, device)) = line.strip_prefix("card\t").and_then(|row| row.split_once('\t')) else {
            continue;
        };
        let pci = |s: &str| u16::from_str_radix(s.strip_prefix("0x")?, 16).ok();
        let (Some(vendor), Some(device)) = (pci(vendor), pci(device)) else {
            continue;
        };
        let name = || match vendor {
            0x1002 => format!("AMD GPU 0x{device:04x}"),
            0x8086 => format!("Intel GPU 0x{device:04x}"),
            0x10de => format!("NVIDIA GPU 0x{device:04x}"),
            _ => format!("GPU 0x{vendor:04x}:0x{device:04x}"),
        };
        if vendor == 0x1002
            && let Some(metrics) = lines.next_if(|row| row.starts_with("amd\t"))
            && let Some(mut card) = gpu(metrics)
        {
            if card.name.is_empty() {
                card.name = name();
            }
            cards.push(card);
        } else if inventory {
            let card = Gpu {
                name: name(),
                busy: None,
                vram_used: None,
                vram_total: None,
            };
            if vendor == 0x10de {
                nvidia.push_back(card);
            } else {
                cards.push(card);
            }
        }
    }
    cards.extend(nvidia);
    cards
}

fn gpu(line: &str) -> Option<Gpu> {
    let (vendor, row) = line.split_once('\t')?;
    let (name, busy, used, total, unit, missing) = match vendor {
        "amd" => {
            let mut fields = row.splitn(4, '\t');
            let (busy, used, total) = (fields.next()?, fields.next()?, fields.next()?);
            (fields.next()?.trim().to_owned(), busy, used, total, 1, "")
        }
        "nvidia" => {
            let mut fields = row.rsplitn(4, ',').map(str::trim);
            let (total, used, busy) = (fields.next()?, fields.next()?, fields.next()?);
            let name = fields.next()?;
            let name = match name.strip_prefix('"') {
                Some(quoted) => quoted.strip_suffix('"')?.replace("\"\"", "\""),
                None => name.to_owned(),
            };
            if name.is_empty() {
                return None;
            }
            (name, busy, used, total, 1048576, "[N/A]")
        }
        _ => return None,
    };
    let bytes = |word: &str| {
        if word == missing {
            Some(None)
        } else {
            decimal::<u64>(word)?.checked_mul(unit).map(Some)
        }
    };
    let busy = if busy == missing {
        None
    } else {
        Some(busy.parse::<f32>().ok().filter(|n| (0.0..=100.0).contains(n))? / 100.0)
    };
    Some(Gpu {
        name,
        busy,
        vram_used: bytes(used)?,
        vram_total: bytes(total)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Raw, decode_reading, encode_reading, reading};

    #[test]
    fn drm_cards_without_utilization_only_appear_in_info() {
        let rows = "card\t0x8086\t0x46a6\ncard\t0x1002\t0x744c\ncard\t0x1002\t0x73ff\namd\t37\t1\t2\tRadeon\n\
                    card\t0x10de\t0x27b8\ncard\t0x10de\t0x2230\nnvidia\tTesla T4, 20, 1, 2\n";
        let info = crate::info(&format!("\n==> gpu <==\n{rows}\n==> end <==\n"));
        let names = info.gpus.iter().map(|card| card.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names.len(), 5);
        for name in ["Intel GPU 0x46a6", "AMD GPU 0x744c", "Radeon", "Tesla T4", "NVIDIA GPU 0x2230"] {
            assert!(names.contains(&name), "{names:?}");
        }
        assert_eq!(info.gpus.iter().filter(|card| card.busy.is_none()).count(), 3);
        assert_eq!(gpus(rows).len(), 2);
    }

    #[test]
    fn unknown_pci_vendors_stay_in_the_inventory() {
        let rows = "card\t0x1234\t0x5678\ncard\tbad\t0x9999\ncard\t0x10de\tbad\n";
        let cards = inventory(rows);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].name, "GPU 0x1234:0x5678");
        assert_eq!(gpu_readings(rows), None);
    }

    #[test]
    fn amd_and_nvidia_lines_become_one_gpu_each() {
        let mut text = String::from("amd\t25\t1024\t4096\tRadeon RX 6600\n");
        for row in include_str!("../tests/data/nvidia-smi.csv").lines() {
            text.push_str(&format!("nvidia\t{row}\n"));
        }
        let cards = gpus(&text);
        assert_eq!(cards.len(), 3);
        assert_eq!(
            cards[0],
            Gpu {
                name: "Radeon RX 6600".into(),
                busy: Some(0.25),
                vram_used: Some(1024),
                vram_total: Some(4096)
            }
        );
        assert_eq!(
            cards[1],
            Gpu {
                name: "NVIDIA A100, PCIe".into(),
                busy: Some(0.37),
                vram_used: Some(512 * 1048576),
                vram_total: Some(40960 * 1048576)
            }
        );
        assert_eq!(cards[2].name, "NVIDIA GeForce RTX 4090");
        assert_eq!(cards[2].busy, Some(1.0));
    }

    #[test]
    fn missing_gpu_values_stay_none() {
        let cards = gpus("amd\t\t0\t\t\nnvidia\tTesla T4, [N/A], [N/A], 15360\n");
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards[0],
            Gpu {
                name: String::new(),
                busy: None,
                vram_used: Some(0),
                vram_total: None
            }
        );
        assert_eq!(
            cards[1],
            Gpu {
                name: "Tesla T4".into(),
                busy: None,
                vram_used: None,
                vram_total: Some(15360 * 1048576)
            }
        );
    }

    #[test]
    fn unparsable_gpu_lines_are_skipped() {
        let bad = "garbage\n\nnvidia\tNVIDIA-SMI has failed...\namd\t101\t1\t2\tAMD\namd\tNaN\t1\t2\tAMD\n\
                   nvidia\tTesla, 1, 18446744073709551615, 0\nnvidia\tTesla, bad, 1, 2\n";
        assert!(gpus(bad).is_empty());
    }

    #[test]
    fn reading_round_trips_through_the_neutral_encoding() {
        let mut r = reading(&Raw {
            stat: Some("cpu 10 0 0 20\ncpu0 4 0 0 10\ncpu3 6 0 0 10"),
            meminfo: Some(include_str!("../tests/data/container/meminfo")),
            loadavg: Some("0.04 1.2 2.75"),
            uptime: Some("123.45"),
            net_dev: Some(include_str!("../tests/data/container/net_dev")),
            diskstats: Some(include_str!("../tests/data/container/diskstats")),
        });
        assert_eq!(r.gpu, None);
        r.net.as_mut().unwrap()[0].name = "eth 0\tline\nend\r\\".into();
        r.gpu = Some(gpus("amd\t10\t1\t2\t\nnvidia\tTesla T4, [N/A], 0, 10"));
        let text = encode_reading(&r);
        assert!(text.contains("core 3 10 16\n"));
        assert!(text.contains("eth\\0400\\011line\\012end\\015\\134\n"));
        assert!(text.contains("gpu - 0 10485760 Tesla\\040T4\n"));
        assert_eq!(decode_reading(&text), Some(r));

        let mut empty = reading(&Raw::from([None; 6]));
        assert_eq!(decode_reading(&encode_reading(&empty)), Some(empty.clone()));
        empty.gpu = Some(Vec::new());
        assert_eq!(decode_reading(&encode_reading(&empty)), Some(empty.clone()));
        empty.gpu = Some(gpus("amd\t42\t\t\t"));
        assert!(!empty.is_empty());
    }

    #[test]
    fn invalid_wire_values_are_rejected() {
        let text = encode_reading(&reading(&Raw::from([None; 6])));
        for bad in ["gpu NaN - - name", "gpu 2 1 2 name", "net 0 0 bad\\400", "load 1 inf 2", "cpu 0 -1"] {
            let (key, _) = bad.split_once(' ').unwrap();
            assert_eq!(decode_reading(&text.replace(&format!("{key} -"), bad)), None, "{bad}");
        }
        assert_eq!(decode_reading("future only\n"), None);
    }
}

#[cfg(all(test, unix))]
mod script_tests {
    use crate::{GPU_SCRIPT, gpus};
    use std::process::Command;

    #[test]
    fn ssh_gpu_probe_discards_failed_output_and_unreadable_cards() {
        let probe = r#"
set -f
cat() {
    case "$1" in
        */device/device) printf '0x744c\n' ;;
        */vendor) printf '0x1002\n' ;;
        *) return 1 ;;
    esac
}
timeout() {
    printf 'Tesla T4, 20, 1, 2\n'
    return "$result"
}
"#;
        for (result, count) in [(0, 1), (1, 0), (124, 0), (127, 0)] {
            let output = Command::new("/bin/sh")
                .env_clear()
                .env("PATH", "/nonexistent")
                .env("result", result.to_string())
                .arg("-c")
                .arg(format!("{probe}{GPU_SCRIPT}"))
                .output()
                .unwrap();
            assert!(output.status.success());
            let text = std::str::from_utf8(&output.stdout).unwrap();
            assert!(text.starts_with("card\t0x1002\t0x744c\n"));
            assert_eq!(gpus(text).len(), count);
        }
    }
}
