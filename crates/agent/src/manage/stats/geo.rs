//! shortcut: archives over 1.5 MiB require byte ranges, extend the HTTPS client
//! if the provider stops supporting ranges. Reject inconsistent parts before
//! decompression. Keep serving
//! the last good reader while the next database downloads and validates.
use super::{State, date, local, lock};
use crate::exec::{self, Program};
use rokan_collect::{manage::ManageError, stats::GeoState};
use rokan_https::{Client, Method, Request, Response};
use rokan_mmdb::{Countries, LIMIT};
use std::{
    fs,
    io::{self, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};

const BASE: &str = "https://download.db-ip.com/free";
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

pub(super) struct Database(Mutex<(Option<Arc<Countries>>, GeoState)>);
impl Default for Database {
    fn default() -> Self {
        Self(Mutex::new((None, GeoState::Pending)))
    }
}
impl Database {
    fn replace(&self, reader: Countries, month: String) {
        *lock(&self.0) = (Some(Arc::new(reader)), GeoState::Ready { month });
    }
    pub fn country(&self, ip: IpAddr) -> Option<[u8; 2]> {
        let reader = lock(&self.0).0.clone()?;
        reader.country(ip)
    }
    pub fn failed(&self) {
        lock(&self.0).1 = GeoState::Failed;
    }
    pub fn status(&self) -> GeoState {
        lock(&self.0).1.clone()
    }
}

fn months(now: i64) -> [String; 2] {
    let tm = local(now);
    let year = tm.tm_year + 1900;
    [
        format!("{year:04}-{:02}", tm.tm_mon + 1),
        if tm.tm_mon == 0 {
            format!("{:04}-12", year - 1)
        } else {
            format!("{year:04}-{:02}", tm.tm_mon)
        },
    ]
}
fn download(url: &str, get: &mut impl FnMut(&str, &str) -> io::Result<Response>) -> io::Result<Option<Vec<u8>>> {
    const CHUNK: usize = 1024 * 1024;
    let mut data = vec![];
    let mut version = None;
    loop {
        let start = data.len();
        let end = start + CHUNK - 1;
        let r = get(url, &format!("bytes={start}-{end}"))?;
        match r.status {
            404 if start == 0 => return Ok(None),
            200 if start == 0 && r.body.len() <= LIMIT => return Ok(Some(r.body)),
            206 => {}
            _ => return Err(INVALID.into()),
        }
        let range = r.header("content-range").and_then(|v| v.strip_prefix("bytes ")).ok_or(INVALID)?;
        let (span, len) = range.split_once('/').ok_or(INVALID)?;
        let len: usize = len.parse().map_err(|_| INVALID)?;
        let tag = r.header("etag");
        if len > CHUNK {
            let opaque = tag.and_then(|v| v.strip_prefix('"')?.strip_suffix('"')).ok_or(INVALID)?;
            if opaque.bytes().any(|b| b <= 0x20 || b == b'"' || b == 0x7f) {
                return Err(INVALID.into());
            }
        }
        let part = (len, tag.map(str::to_owned));
        if len > LIMIT || len <= start || version.as_ref().is_some_and(|v| v != &part) {
            return Err(INVALID.into());
        }
        version = Some(part);
        let last = end.min(len - 1);
        if span != format!("{start}-{last}") || r.body.len() != last - start + 1 {
            return Err(INVALID.into());
        }
        data.extend(r.body);
        if data.len() == len {
            return Ok(Some(data));
        }
    }
}

pub(super) struct Updater {
    path: PathBuf,
    modified: Option<i64>,
    attempt: Option<String>,
}
impl Updater {
    fn new(data: &Path) -> Self {
        Self {
            path: data.join("geo/dbip-country-lite.mmdb"),
            modified: None,
            attempt: None,
        }
    }
    fn load(&mut self, db: &Database) -> io::Result<()> {
        let reader = Countries::open(&self.path)?;
        let modified = self
            .path
            .metadata()?
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs() as i64;
        self.modified = Some(modified);
        let month = months(reader.epoch.unwrap_or(modified))[0].clone();
        db.replace(reader, month);
        Ok(())
    }
    fn due(&mut self, enabled: bool, now: i64) -> bool {
        if !enabled || self.modified.is_some_and(|t| now - t <= 35 * 86400) {
            return false;
        }
        let day = date(now, 0);
        if self.attempt.as_ref() == Some(&day) {
            return false;
        }
        self.attempt = Some(day);
        true
    }
    fn update(
        &mut self,
        db: &Database,
        now: i64,
        limits: &exec::Limits<'_>,
        base: &str,
        mut get: impl FnMut(&str, &str) -> io::Result<Response>,
    ) -> io::Result<()> {
        for month in months(now) {
            let url = format!("{}/dbip-country-lite-{month}.mmdb.gz", base.trim_end_matches('/'));
            if let Some(bytes) = download(&url, &mut get)? {
                let reader = self.install(&bytes, limits)?;
                db.replace(reader, month);
                self.modified = Some(now);
                return Ok(());
            }
        }
        Err(io::ErrorKind::NotFound.into())
    }
    fn install(&self, bytes: &[u8], limits: &exec::Limits<'_>) -> io::Result<Countries> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        let gz = self.path.with_extension("mmdb.gz");
        let tmp = self.path.with_extension("tmp");
        let result = (|| {
            fs::write(&gz, bytes)?;
            let mut out = fs::File::create(&tmp)?;
            let mut left = LIMIT;
            let deadline = Instant::now() + limits.timeout;
            exec::stream(Program::Gzip, &["-dc".as_ref(), gz.as_os_str()], limits.clone(), &mut |chunk| {
                if Instant::now() >= deadline {
                    return Err(ManageError::Timeout);
                }
                left = left.checked_sub(chunk.len()).ok_or(ManageError::Invalid)?;
                out.write_all(chunk).map_err(super::super::file_error)
            })
            .and_then(exec::checked)
            .map_err(|e| io::Error::other(e.word()))?;
            out.sync_all()?;
            let reader = Countries::open(&tmp)?;
            fs::rename(&tmp, &self.path)?;
            Ok(reader)
        })();
        let _ = fs::remove_file(gz);
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    fn fetch(&mut self, db: &Database, now: i64, limits: &exec::Limits<'_>) -> io::Result<()> {
        let timeout = Duration::from_secs(60);
        let base = BASE.to_string();
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[cfg(feature = "net-test")]
        let base = std::env::var("ROKAN_GEO_URL").unwrap_or(base);
        #[cfg(all(feature = "net-test", not(test)))]
        let roots = if base != BASE && std::env::var_os("ROKAN_ACME_ROOTS").is_some() {
            crate::manage::acme::test_roots().map_err(|_| INVALID)?
        } else {
            roots
        };
        let client = Client::new(roots, timeout);
        #[cfg(feature = "net-test")]
        let (client, base) = if let Some(local) = base.strip_prefix("http://127.0.0.1:") {
            let (port, path) = local.split_once('/').unwrap_or((local, ""));
            (Client::plain_local(port.parse().map_err(|_| INVALID)?), format!("http://127.0.0.1/{path}"))
        } else {
            (client, base)
        };
        let deadline = Instant::now() + timeout;
        self.update(db, now, limits, &base, |url, range| {
            client
                .request_until(
                    Request {
                        method: Method::Get,
                        url,
                        headers: &[("Range", range)],
                        body: &[],
                    },
                    deadline,
                )
                .map_err(|_| io::Error::other("country download failed"))
        })
    }
}
pub(super) fn start(state: Arc<State>, data: &Path, limits: exec::Limits<'static>, secs: u64) -> io::Result<()> {
    let mut updater = Updater::new(data);
    thread::Builder::new().spawn(move || {
        if let Err(e) = updater.load(&state.geo)
            && e.kind() != io::ErrorKind::NotFound
        {
            state.geo.failed();
        }
        while !limits.stopping.load(Ordering::Acquire) {
            let now = crate::now() as i64;
            let enabled = lock(&state.sites).values().any(Option::is_some);
            if updater.due(enabled, now)
                && let Err(e) = updater.fetch(&state.geo, now, &limits)
            {
                state.geo.failed();
                crate::log(format_args!("rokan-agent: country database: {e}"));
            }
            thread::sleep(Duration::from_secs(secs));
        }
    })?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../../mmdb/tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod tests {
    use super::support::{fixture, reader};
    use super::*;
    use rokan_collect::stats::{CountryRow, GeoState, StatsRange};
    use std::fs;

    const NOW: i64 = 1735732800;

    fn counts(entries: &[(&str, &str, &str, i64)]) -> Vec<CountryRow> {
        let dir = tempfile::tempdir().unwrap();
        let state = State::default();
        state.set_site("web", Some(vec![]));
        state.geo.replace(reader(), "2025-01".into());
        for (ip, ua, ct, ago) in entries {
            let p = serde_json::json!({"t":format!("{}.000",NOW-ago*86400),"site":"web","ip":ip,"m":"GET","u":"/","ct":ct,"s":"200","b":"4","in":"2","r":"","ua":ua,"rt":"0.050"});
            state.receive(dir.path(), p.to_string().as_bytes(), NOW);
        }
        state.flush(dir.path(), NOW).unwrap();
        let stats = state.query(dir.path(), None, StatsRange::Last7, NOW).unwrap();
        assert_eq!(stats.geo, GeoState::Ready { month: "2025-01".into() });
        stats.countries
    }
    #[test]
    fn country_counted_for_visitors_and_pv() {
        let rows = counts(&[
            ("8.8.8.8", "A", "text/html", 0),
            ("8.8.8.8", "B", "image/png", 0),
            ("2001:4860::1", "C", "text/html", 0),
        ]);
        assert_eq!(
            rows[0],
            CountryRow {
                code: Some("US".into()),
                visitors: 2,
                pv: 1
            }
        );
        assert_eq!(rows[1].code.as_deref(), Some("DE"));
    }
    #[test]
    fn private_and_unknown_ips_are_unknown() {
        assert_eq!(
            counts(&[("10.0.0.1", "A", "", 0), ("150.0.0.1", "B", "", 0), ("::1", "C", "", 0)]),
            [CountryRow {
                code: None,
                visitors: 3,
                pv: 3
            }]
        );
    }
    #[test]
    fn spiders_not_counted_by_country() {
        assert!(counts(&[("8.8.8.8", "Googlebot", "", 0)]).is_empty());
    }
    #[test]
    fn country_visitors_dedup_across_days() {
        assert_eq!(
            counts(&[("8.8.8.8", "A", "", 0), ("8.8.8.8", "A", "", 1)]),
            [CountryRow {
                code: Some("US".into()),
                visitors: 1,
                pv: 2
            }]
        );
    }
    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 1];
        let len = bytes.len() as u16;
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(bytes);
        let mut crc = !0u32;
        for b in bytes {
            crc ^= u32::from(*b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { crc >> 1 ^ 0xedb88320 } else { crc >> 1 };
            }
        }
        out.extend((!crc).to_le_bytes());
        out.extend(u32::from(len).to_le_bytes());
        out
    }
    fn response(status: u16, body: Vec<u8>) -> rokan_https::Response {
        rokan_https::Response { status, body, headers: vec![] }
    }
    #[test]
    fn download_tries_previous_month_on_404() {
        let dir = tempfile::tempdir().unwrap();
        let mut urls = vec![];
        let mut updater = Updater::new(dir.path());
        let db = Database::default();
        updater
            .update(&db, NOW, &crate::exec::Limits::default(), "https://download.db-ip.com/free", |url, _| {
                urls.push(url.to_string());
                Ok(if urls.len() == 1 {
                    response(404, vec![])
                } else {
                    response(200, gzip(&fixture("Country")))
                })
            })
            .unwrap();
        assert_eq!(
            urls,
            [
                "https://download.db-ip.com/free/dbip-country-lite-2025-01.mmdb.gz",
                "https://download.db-ip.com/free/dbip-country-lite-2024-12.mmdb.gz"
            ]
        );
        assert_eq!(db.status(), GeoState::Ready { month: "2024-12".into() });
        assert_eq!(fs::read(dir.path().join("geo/dbip-country-lite.mmdb")).unwrap(), fixture("Country"));
    }
    #[test]
    fn bad_download_keeps_old_database() {
        let dir = tempfile::tempdir().unwrap();
        let mut updater = Updater::new(dir.path());
        let db = Database::default();
        fs::create_dir(dir.path().join("geo")).unwrap();
        let path = dir.path().join("geo/dbip-country-lite.mmdb");
        fs::write(&path, fixture("Country")).unwrap();
        for body in [vec![1, 2, 3], gzip(&fixture("City"))] {
            assert!(
                updater
                    .update(&db, NOW, &crate::exec::Limits::default(), "https://example.org", |_, _| Ok(response(
                        200,
                        body.clone()
                    )))
                    .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), fixture("Country"));
        }
    }
    #[test]
    fn stale_after_35_days_and_retry_next_day() {
        let dir = tempfile::tempdir().unwrap();
        let mut updater = Updater::new(dir.path());
        assert!(!updater.due(false, NOW));
        assert!(updater.due(true, NOW));
        assert!(!updater.due(true, NOW + 60));
        assert!(updater.due(true, NOW + 86400));
        updater.modified = Some(NOW);
        assert!(!updater.due(true, NOW + 35 * 86400));
        assert!(updater.due(true, NOW + 35 * 86400 + 1));
    }
    #[test]
    fn ranges_require_a_consistent_database() {
        for (tag, changed) in [(Some(r#""old""#), false), (Some(r#""old""#), true), (None, false), (Some(r#"W/"old""#), false)] {
            let mut calls = 0;
            let result = download("url", &mut |_, range| {
                calls += 1;
                let (span, body) = match range {
                    "bytes=0-1048575" => ("0-1048575", vec![7; 1048576]),
                    "bytes=1048576-2097151" => ("1048576-1048577", vec![8, 9]),
                    _ => panic!("unexpected range {range}"),
                };
                let mut r = response(206, body);
                r.headers.push(("content-range".into(), format!("bytes {span}/1048578")));
                if let Some(tag) = tag {
                    r.headers.push(("etag".into(), if changed && calls == 2 { r#""new""# } else { tag }.into()));
                }
                Ok(r)
            });
            if changed || tag != Some(r#""old""#) {
                assert!(result.is_err());
            } else {
                assert_eq!(&result.unwrap().unwrap()[1048575..], &[7, 8, 9]);
            }
        }
    }
    #[test]
    fn oversized_installed_database_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut updater = Updater::new(dir.path());
        fs::create_dir_all(updater.path.parent().unwrap()).unwrap();
        let mut bytes = fixture("DBIP-Country-Lite");
        let meta = bytes.split_off(bytes.iter().position(|&b| b == 0xab).unwrap());
        let mut file = fs::File::create(&updater.path).unwrap();
        file.write_all(&bytes).unwrap();
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(LIMIT as u64)).unwrap();
        file.write_all(&meta).unwrap();
        let db = Database::default();
        assert!(updater.load(&db).is_err());
        assert_eq!(db.country("8.8.8.8".parse().unwrap()), None);
    }
    #[test]
    fn download_capped_at_64_mib() {
        let mut calls = 0;
        let result = download("url", &mut |_, _| {
            calls += 1;
            let mut r = response(206, vec![1; 1048576]);
            r.headers.push(("content-range".into(), "bytes 0-1048575/67108865".into()));
            Ok(r)
        });
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
