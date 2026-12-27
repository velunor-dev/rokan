//! Local filesystem usage from statvfs or df -P -k. Sizes saturate in bytes. Split only on
//! ASCII space and tab. Match the longest mount suffix because device and mount names can
//! contain spaces. Resolve overmounts before filtering types. A zero filesystem ID cannot
//! identify duplicates, and every btrfs subvolume has an ID of its own, so those go by device.
//!
//! Agent replies use total, used, available and path separated by single spaces, one record per
//! LF. A volume label may follow the path as name=<escaped label>. Escape whitespace delimiters and backslashes as three octal digits. Decode once and
//! reject malformed escapes from the wire even though /proc/mounts tolerates them.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::decimal;

const BLANK: [char; 2] = [' ', '\t'];

const SKIPPED: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "mqueue",
    "debugfs",
    "tracefs",
    "securityfs",
    "pstore",
    "bpf",
    "configfs",
    "fusectl",
    "hugetlbfs",
    "autofs",
    "binfmt_misc",
    "rpc_pipefs",
    "nsfs",
    "efivarfs",
    "selinuxfs",
    "tmpfs",
    "ramfs",
    "squashfs",
    "iso9660",
    "erofs",
    "cramfs",
    "romfs",
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "9p",
    "ceph",
    "glusterfs",
    "lustre",
    "afs",
    "ncpfs",
    "davfs",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Space {
    pub fragment: u64,
    pub blocks: u64,
    pub free: u64,
    pub available: u64,
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filesystem {
    pub display_name: Option<String>,
    pub path: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mount {
    pub path: String,
    pub btrfs_device: Option<String>,
}

pub fn mounts(text: &str) -> Vec<Mount> {
    let mut table: Vec<(String, &str, &str)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for line in text.lines() {
        let mut words = line.split(BLANK).filter(|word| !word.is_empty());
        let (Some(device), Some(path), Some(kind)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        let Some(path) = unescape(path, false) else { continue };
        match seen.get(&path) {
            Some(&index) => (table[index].1, table[index].2) = (device, kind),
            None => {
                seen.insert(path.clone(), table.len());
                table.push((path, device, kind));
            }
        }
    }
    table
        .into_iter()
        .filter(|(path, _, kind)| !(SKIPPED.contains(kind) || kind.starts_with("fuse.") || *kind == "overlay" && path != "/"))
        .map(|(path, device, kind)| Mount {
            path,
            btrfs_device: (kind == "btrfs").then(|| device.to_owned()),
        })
        .collect()
}

pub(super) fn unescape(word: &str, strict: bool) -> Option<String> {
    let mut bytes = Vec::with_capacity(word.len());
    let mut rest = word.as_bytes();
    loop {
        rest = match *rest {
            [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ref tail @ ..] => {
                bytes.push(((a - b'0') << 6) | ((b - b'0') << 3) | (c - b'0'));
                tail
            }
            [b'\\' | b'\r', ..] if strict => return None,
            [byte, ref tail @ ..] => {
                bytes.push(byte);
                tail
            }
            [] => break,
        };
    }
    String::from_utf8(bytes).ok().filter(|path| !path.is_empty())
}

pub fn filesystems(spaces: Vec<(Mount, Space)>) -> Vec<Filesystem> {
    let rows = spaces.into_iter().filter_map(|(mount, space)| {
        let id = if mount.btrfs_device.is_some() { 0 } else { space.id };
        let key = (mount.btrfs_device, id);
        let filesystem = Filesystem {
            display_name: None,
            path: mount.path,
            total: space.fragment.saturating_mul(space.blocks),
            used: space.fragment.saturating_mul(space.blocks.saturating_sub(space.free)),
            available: space.fragment.saturating_mul(space.available),
        };
        (filesystem.total > 0).then_some(((key != (None, 0)).then_some(key), filesystem))
    });
    shortest(rows.collect())
}

pub(super) fn escape(word: &str) -> String {
    use std::fmt::Write as _;

    let mut text = String::with_capacity(word.len());
    for c in word.chars() {
        match c {
            ' ' | '\t' | '\n' | '\r' | '\\' => {
                let _ = write!(text, "\\{:03o}", u32::from(c));
            }
            _ => text.push(c),
        }
    }
    text
}

pub fn encode_filesystems(filesystems: &[Filesystem]) -> String {
    filesystems
        .iter()
        .map(|f| {
            let name = f.display_name.as_deref().map(|s| format!(" name={}", escape(s))).unwrap_or_default();
            format!("{} {} {} {}{name}\n", f.total, f.used, f.available, escape(&f.path))
        })
        .collect()
}

pub fn decode_filesystems(text: &str) -> Vec<Filesystem> {
    text.split('\n')
        .filter_map(|line| {
            let words: Vec<&str> = line.splitn(5, ' ').collect();
            let [total, used, available, path, ref extra @ ..] = words[..] else {
                return None;
            };
            let display_name = match extra {
                [] => None,
                [name] if !name.contains(' ') => Some(unescape(name.strip_prefix("name=")?, true)?),
                _ => return None,
            };
            Some(Filesystem {
                display_name,
                path: unescape(path, true)?,
                total: decimal(total)?,
                used: decimal(used)?,
                available: decimal(available)?,
            })
        })
        .collect()
}

pub fn df(mounts: &[String], text: &str) -> Option<Vec<Filesystem>> {
    let mut ran = false;
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in text.lines() {
        ran |= line.starts_with("Filesystem") && line.ends_with("Mounted on");
        let matched = mounts
            .iter()
            .filter_map(|path| Some((path, line.strip_suffix(path.as_str()).filter(|head| head.ends_with(BLANK))?)))
            .max_by_key(|(path, _)| path.len());
        let Some((path, head)) = matched else { continue };
        ran = true;
        if let Some((device, filesystem)) = df_row(path, head)
            && seen.insert(path)
        {
            rows.push((Some(device), filesystem));
        }
    }
    ran.then(|| shortest(rows))
}

fn df_row<'a>(path: &str, head: &'a str) -> Option<(&'a str, Filesystem)> {
    let mut head = head.trim_end_matches(BLANK);
    let mut words = [""; 4];
    for word in &mut words {
        let (rest, last) = head.rsplit_once(BLANK)?;
        (*word, head) = (last, rest.trim_end_matches(BLANK));
    }
    let [_, available, used, blocks] = words;
    let kib = |word| decimal::<u64>(word).map(|n| n.saturating_mul(1024));
    let filesystem = Filesystem {
        display_name: None,
        path: path.to_owned(),
        total: kib(blocks)?,
        used: kib(used)?,
        available: kib(available)?,
    };
    let device = head.trim_matches(BLANK);
    (filesystem.total > 0 && !device.is_empty()).then_some((device, filesystem))
}

fn shortest<K: Eq + Hash>(rows: Vec<(Option<K>, Filesystem)>) -> Vec<Filesystem> {
    let mut best: HashMap<&K, usize> = HashMap::new();
    for (index, (key, filesystem)) in rows.iter().enumerate() {
        let Some(key) = key else { continue };
        let kept = best.entry(key).or_insert(index);
        if filesystem.path.len() < rows[*kept].1.path.len() {
            *kept = index;
        }
    }
    let kept: HashSet<usize> = best.into_values().collect();
    rows.into_iter()
        .enumerate()
        .filter(|(index, (key, _))| key.is_none() || kept.contains(index))
        .map(|(_, (_, filesystem))| filesystem)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filesystem(path: &str, total: u64, used: u64, available: u64) -> Filesystem {
        Filesystem {
            display_name: None,
            path: path.to_owned(),
            total,
            used,
            available,
        }
    }

    fn paths(table: &str) -> Vec<String> {
        mounts(table).into_iter().map(|mount| mount.path).collect()
    }

    #[test]
    fn mount_paths() {
        for (case, table, expected) in [
            (
                "local disks",
                "proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0
tmpfs /run tmpfs rw,nosuid,nodev,size=1631812k,mode=755 0 0
/dev/sda1 / ext4 rw,relatime 0 0
overlay /var/lib/docker/overlay2/3f2a/merged overlay rw,relatime,lowerdir=/a,upperdir=/b,workdir=/c 0 0
/dev/loop0 /snap/core22/1380 squashfs ro,nodev,relatime 0 0
server:/export /mnt/nfs nfs4 rw,relatime,vers=4.2 0 0
me@host:/ /mnt/ssh fuse.sshfs rw,nosuid,nodev 0 0
/dev/sdb1 /media/usb fuseblk rw,nosuid,nodev,allow_other 0 0
/dev/sdc1 /mnt/my\\040disk ext4 rw,relatime 0 0
/dev/sdc2 /mnt/back\\134slash xfs rw,relatime 0 0
/dev/sdd1 /mnt/bad\\377name ext4 rw 0 0
short line
",
                &["/", "/media/usb", "/mnt/my disk", "/mnt/back\\slash"][..],
            ),
            (
                "covered mount",
                "/dev/sda2 /data ext4 rw 0 0
rootfs / rootfs rw 0 0
/dev/sda1 /mnt ext4 rw 0 0
overlay / overlay rw 0 0
tmpfs /mnt tmpfs rw 0 0
/dev/sdb1 /data xfs rw 0 0
",
                &["/data", "/"][..],
            ),
            (
                "malformed escapes",
                "/dev/sda1 /mnt/a\\9b ext4 rw 0 0\n/dev/sda2 /mnt/c\\400 ext4 rw 0 0\n/dev/sda3 /mnt/d\\ ext4 rw 0 0\n/dev/sda4 /mnt/e\\04 ext4 rw 0 0\n",
                &["/mnt/a\\9b", "/mnt/c\\400", "/mnt/d\\", "/mnt/e\\04"][..],
            ),
        ] {
            assert_eq!(paths(table), expected, "{case}");
        }
    }

    #[test]
    fn one_filesystem_per_device() {
        let root = Space {
            fragment: 4096,
            blocks: 5226496,
            free: 1935683,
            available: 1663107,
            id: 42,
        };
        let small = Space {
            fragment: 1024,
            blocks: 100,
            free: 40,
            available: 30,
            id: 0,
        };
        let tied = Space {
            fragment: 512,
            blocks: 10,
            free: 20,
            available: 5,
            id: 9,
        };
        let spaces = vec![
            ("/etc/hosts".to_owned(), root.clone()),
            ("/".to_owned(), root.clone()),
            (
                "/boot".to_owned(),
                Space {
                    blocks: 0,
                    id: 7,
                    ..root.clone()
                },
            ),
            ("/etc/resolv.conf".to_owned(), root),
            ("/x".to_owned(), small.clone()),
            ("/y".to_owned(), small),
            ("/b".to_owned(), tied.clone()),
            ("/c".to_owned(), tied),
        ];
        assert_eq!(
            filesystems(spaces.into_iter().map(|(path, space)| (Mount { path, btrfs_device: None }, space)).collect()),
            [
                filesystem("/", 21407727616, 13479170048, 6812086272),
                filesystem("/x", 102400, 61440, 30720),
                filesystem("/y", 102400, 61440, 30720),
                filesystem("/b", 5120, 0, 2560),
            ]
        );
    }

    #[test]
    fn btrfs_subvolumes_are_one_filesystem() {
        let table = "/dev/sda3 /home btrfs rw,subvol=/home 0 0
/dev/sda3 / btrfs rw,subvol=/root 0 0
/dev/sdb1 /srv btrfs rw 0 0
/dev/sda2 /boot ext4 rw 0 0
";
        let space = |id| Space {
            fragment: 1024,
            blocks: 100,
            free: 40,
            available: 30,
            id,
        };
        let shown = |refused: &str| {
            let spaces = mounts(table).into_iter().zip(1..).map(|(mount, id)| (mount, space(id)));
            let found = filesystems(spaces.filter(|(mount, _)| mount.path != refused).collect());
            found.into_iter().map(|filesystem| filesystem.path).collect::<Vec<_>>()
        };
        assert_eq!(shown(""), ["/", "/srv", "/boot"]);
        assert_eq!(shown("/"), ["/home", "/srv", "/boot"]);
    }

    #[test]
    fn df_lines_match_the_mount_table() {
        let table: Vec<String> = ["/", "/boot", "/srv", "/mnt/data archive", "/data", "/run/x"].map(str::to_owned).into();
        let header = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n";
        let text = format!(
            "{header}/dev/sda1         20511312   9876543   9569801      51% /
my disk             102400     51200     51200      50% /boot
other disk          204800      4096    200704       2% /srv
/dev/sdb1        976762584 488381292 488381292      50% /mnt/data archive
/dev/sdc1          1000000    100000    900000      10% /other
/dev/sda1         20511312   9876543   9569801      51% /data
none                     -         -         -       -  /run/x
{header}/dev/sda1         20511312   9876543   9569801      51% /
my disk             102400     51200     51200      50% /boot
"
        );
        assert_eq!(
            df(&table, &text),
            Some(vec![
                filesystem("/", 21003583488, 10113580032, 9799476224),
                filesystem("/boot", 104857600, 52428800, 52428800),
                filesystem("/srv", 209715200, 4194304, 205520896),
                filesystem("/mnt/data archive", 1000204886016, 500102443008, 500102443008),
            ])
        );
        assert_eq!(df(&table, ""), None);
        assert_eq!(df(&table, "df: invalid option -- 'l'\n"), None);
        assert_eq!(df(&table, header), Some(vec![]));
        assert_eq!(df(&table, "none - - - - /run/x\n"), Some(vec![]));
        assert_eq!(df(&table, "df: something Mounted on\n"), None);
        assert_eq!(df(&["/mnt".to_owned()], "  10 4 6 40% /mnt\n"), Some(vec![]));
        assert_eq!(df(&["x".to_owned()], "dev 10 4 6 40% /a\u{a0}x\n"), None);

        let same_mount = format!("{header}/dev/sdd1 100 40 60 40% /srv\n/dev/sde1 200 80 120 40% /srv\n");
        assert_eq!(df(&table, &same_mount), Some(vec![filesystem("/srv", 102400, 40960, 61440)]));
    }

    #[test]
    fn fields_are_split_on_ascii_space_and_tab_only() {
        let table = paths("/dev/sde1 /mnt/my\u{a0}disk ext4 rw 0 0\n/dev/sdf1\t/mnt/tabbed\txfs rw 0 0\n");
        assert_eq!(table, ["/mnt/my\u{a0}disk", "/mnt/tabbed"]);
        assert_eq!(
            df(
                &table,
                "/dev/sde1 1000 400 600 40% /mnt/my\u{a0}disk\n/dev/sdf1\t2000\t800\t1200\t40%\t/mnt/tabbed\n"
            ),
            Some(vec![
                filesystem("/mnt/my\u{a0}disk", 1024000, 409600, 614400),
                filesystem("/mnt/tabbed", 2048000, 819200, 1228800)
            ])
        );
    }

    #[test]
    fn filesystems_round_trip_odd_paths() {
        let list = vec![
            filesystem("/", 10, 4, 6),
            filesystem("/mnt/my disk", u64::MAX, 0, u64::MAX),
            filesystem("/a\tb\nc\rd\\e", 1, 1, 0),
            filesystem("/nb\u{a0}sp/\u{6570}\u{636e}", 0, 0, 0),
        ];
        let text = encode_filesystems(&list);
        assert_eq!(
            text,
            format!(
                "10 4 6 /\n{max} 0 {max} /mnt/my\\040disk\n1 1 0 /a\\011b\\012c\\015d\\134e\n0 0 0 /nb\u{a0}sp/\u{6570}\u{636e}\n",
                max = u64::MAX
            )
        );
        assert_eq!(decode_filesystems(&text), list);
        assert_eq!(encode_filesystems(&[]), "");
        assert_eq!(decode_filesystems(""), []);
    }

    #[test]
    fn filesystem_display_name_round_trips_separately() {
        let mut volume = filesystem("/Volumes/My Disk", 10, 4, 6);
        volume.display_name = Some("My Disk".into());
        let text = encode_filesystems(std::slice::from_ref(&volume));
        assert_eq!(decode_filesystems(&text), [volume]);
    }

    #[test]
    fn filesystems_skip_bad_lines() {
        let bad = "10 4 6 /\n\
            1 2 /short\n\
            1 2 3\n\
            1 2 3 /a b\n\
            18446744073709551616 0 0 /overflow\n\
            1 0 1 /a\\9b\n\
            1 0 1 /a\\400\n\
            1 0 1 /a\\04\n\
            1 0 1 /a\\\n\
            1 0 1 /a\\377\n\
            1 0 1 \n\
            1 0 1 /a\rb\n\
            1 0 1 /a\r\n";
        let good = "20 5 15 /data\n\
            -1 0 1 /neg\n\
            30 10 20 /last";
        let text = format!("{bad}1 0 1 /a{}\n{good}", " x".repeat(100_000));
        assert_eq!(
            decode_filesystems(&text),
            [filesystem("/", 10, 4, 6), filesystem("/data", 20, 5, 15), filesystem("/last", 30, 10, 20)]
        );
    }
}
