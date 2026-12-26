use super::*;
use std::net::IpAddr;
use std::os::unix::{
    fs::{FileTypeExt, PermissionsExt, chown},
    net::UnixDatagram,
};

pub(super) fn bind(dir: &Path, group: Option<libc::gid_t>) -> io::Result<UnixDatagram> {
    super::super::files::dir_mode(dir, 0o755, None)?;
    let path = dir.join("stats.sock");
    if path.symlink_metadata().is_ok_and(|m| m.file_type().is_socket()) {
        fs::remove_file(&path)?;
    }
    let socket = UnixDatagram::bind(&path)?;
    permissions(&path, group)?;
    Ok(socket)
}

pub(super) fn permissions(path: &Path, group: Option<libc::gid_t>) -> io::Result<()> {
    if !path.symlink_metadata()?.file_type().is_socket() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if group.is_some() {
        chown(path, None, group)?;
    }
    fs::set_permissions(path, fs::Permissions::from_mode(if group.is_some() { 0o660 } else { 0o600 }))
}

pub(super) struct Entry {
    pub site: String,
    pub at_ms: i64,
    pub ip: IpAddr,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub ua: String,
    pub sent: u64,
    pub received: u64,
    pub ms: u32,
    pub ct: String,
    pub referer: String,
}
fn millis(s: &str) -> Option<i64> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if frac.len() > 3 || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = whole.parse::<u64>().ok()?.checked_mul(1000)?.checked_add(format!("{frac:0<3}").parse().ok()?)?;
    n.try_into().ok()
}
pub(super) fn parse(packet: &[u8]) -> Option<Entry> {
    let start = packet.iter().position(|&c| c == b'{')?;
    let mut data: HashMap<String, String> = serde_json::from_slice(&packet[start..]).ok()?;
    let mut path = data.remove("u")?;
    if let Some(i) = path.find('?') {
        path.truncate(i);
    }
    let status = data.get("s")?.parse().ok()?;
    if status > 599 {
        return None;
    }
    Some(Entry {
        site: data.remove("site")?,
        at_ms: millis(data.get("t")?)?,
        ip: data.get("ip")?.parse().ok()?,
        method: data.remove("m")?,
        path,
        status,
        ua: data.remove("ua")?,
        sent: data.get("b")?.parse().ok()?,
        received: data.get("in")?.parse().ok()?,
        ms: millis(data.get("rt")?)?.try_into().ok()?,
        ct: data.remove("ct")?,
        referer: data.remove("r")?,
    })
}
