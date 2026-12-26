//! Names for the networks of a route, looked up in a file on this computer. The request for that file is all
//! that is ever sent, and only after a click, or when a dialog opens and the file is over 35 days old.
//!
//! The download belongs to the app: closing the dialog leaves it running, quitting aborts it. The file is
//! read while a dialog is open. Every address is looked up once. A server can send new ones without end, so after
//! KNOWN addresses the rest get no name.
//!
//! `59.43.0.0/16` belongs to CN2 but is not announced, so no file has a name for it.
//!
//! shortcut: the percentage is measured against the size of the file of December 2026, because the client
//! does not tell the length of a body; take it from the answer when the file has grown by half.

use super::hints::{Reach, reach};
use super::{Inner, NetworksState, Open, RouteNetworks};
use crate::i18n::{Arg, Text, tf_in};
use jiff::{Timestamp, tz::TimeZone};
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use rokan_core::collect::route::RouteReport;
use rokan_https::{Cancel, Client, HttpError};
use rokan_mmdb::{LIMIT, Network, Networks};
use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

pub(super) const PACKED: usize = 16 << 20;
pub(super) const USUAL: usize = 5_300_000;
pub(super) const OLD: Duration = Duration::from_secs(35 * 86_400);
const CN2: u32 = 4809;
const KNOWN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    Unreachable,
    Unusable,
    Unsaved,
}

#[derive(Default)]
pub(super) enum Download {
    #[default]
    Idle,
    Running {
        percent: u8,
        cancel: Arc<Cancel>,
    },
    Failed(Fault),
}

pub(super) struct Reader {
    find: Box<dyn Fn(IpAddr) -> Option<Network> + Send>,
    made: Timestamp,
}

impl Reader {
    fn new(file: Networks, saved: Timestamp) -> Self {
        Self {
            made: file.epoch.and_then(|epoch| Timestamp::from_second(epoch).ok()).unwrap_or(saved),
            find: Box::new(move |ip| file.network(ip)),
        }
    }

    fn open(path: &Path) -> Option<(Self, bool)> {
        let saved = fs::metadata(path).ok()?.modified().ok()?;
        let old = saved.elapsed().is_ok_and(|age| age > OLD);
        Some((Self::new(Networks::open(path).ok()?, saved.try_into().ok()?), old))
    }
}

#[derive(Default)]
pub(super) struct Names {
    loaded: bool,
    reader: Option<Reader>,
    known: HashMap<IpAddr, String>,
}

impl Names {
    #[cfg(test)]
    pub(super) fn waiting(&self) -> bool {
        !self.loaded
    }

    pub(super) fn learn(&mut self, report: &RouteReport) {
        let Self { reader, known, .. } = self;
        for (ip, _) in report.hops.iter().flat_map(|hop| &hop.addresses) {
            if known.len() == KNOWN {
                return;
            }
            known.entry(*ip).or_insert_with(|| name(*ip, reader.as_ref()));
        }
    }

    pub(super) fn of(&self, ip: IpAddr, lang: &str) -> String {
        match reach(ip) {
            Reach::Lan => tf_in(lang, "route-network-lan", &[]),
            Reach::Carrier => tf_in(lang, "route-network-carrier", &[]),
            _ => self.known.get(&ip).cloned().unwrap_or_default(),
        }
    }
}

fn name(ip: IpAddr, reader: Option<&Reader>) -> String {
    let (number, name) = match ip {
        IpAddr::V4(v4) if v4.octets().starts_with(&[59, 43]) => (CN2, String::new()),
        _ => match reader.and_then(|reader| (reader.find)(ip)) {
            Some(network) => (network.number, network.name),
            None => return String::new(),
        },
    };
    let common = match number {
        4134 => "163",
        CN2 => "CN2",
        23764 => "CTGNet",
        4837 => "169",
        9929 => "9929",
        9808 => "CMNET",
        58453 => "CMI",
        58807 => "CMIN2",
        _ => &name,
    };
    format!("{common} · AS{number}")
}

impl Inner {
    pub(super) async fn load(self: &Arc<Self>) {
        #[cfg(any(test, feature = "mock"))]
        if let Some(find) = self.core.backend.mock_networks() {
            let made = Timestamp::from_second(1_796_083_200).unwrap();
            return self.set_reader(Some(Reader { find: Box::new(find), made }));
        }
        let Some(dir) = self.core.backend.cloud_dir() else {
            return self.set_reader(None);
        };
        let read = self.core.runtime.spawn_blocking(move || Reader::open(&dir.join("networks/asn.mmdb")));
        let (reader, old) = read.await.ok().flatten().map_or((None, false), |(reader, old)| (Some(reader), old));
        self.set_reader(reader);
        if old {
            self.fetch();
        }
    }

    fn set_reader(&self, reader: Option<Reader>) {
        if let Some(Open { names, runs, .. }) = &mut self.state.lock().unwrap().open {
            *names = Names {
                loaded: true,
                reader,
                known: HashMap::new(),
            };
            for report in runs.iter().flatten().filter_map(|run| run.report.as_ref()) {
                names.learn(report);
            }
        }
        self.fresh.notify_one();
    }

    pub(super) fn fetch(self: &Arc<Self>) {
        let Some(dir) = self.core.backend.cloud_dir() else { return };
        let mut download = self.download.lock().unwrap();
        if matches!(*download, Download::Running { .. }) || self.core.admit_unlocked().is_err() {
            return;
        }
        let cancel = Arc::new(Cancel::default());
        *download = Download::Running {
            percent: 0,
            cancel: cancel.clone(),
        };
        drop(download);
        let (inner, working) = (self.clone(), self.core.busy.start());
        self.core.runtime.spawn_blocking(move || {
            let _working = working;
            let result = inner.packed(Timestamp::now(), &cancel).and_then(|packed| install(&dir, &packed));
            let done = match result {
                Ok(reader) => {
                    inner.set_reader(Some(reader));
                    Download::Idle
                }
                Err(fault) => Download::Failed(fault),
            };
            *inner.download.lock().unwrap() = done;
            inner.fresh.notify_one();
        });
        self.fresh.notify_one();
    }

    pub(super) fn abort_download(&self) {
        if let Download::Running { cancel, .. } = &*self.download.lock().unwrap() {
            cancel.abort();
        }
    }

    pub(super) fn packed(&self, now: Timestamp, cancel: &Cancel) -> Result<Vec<u8>, Fault> {
        let (client, base) = self.source();
        for month in months(now) {
            let url = format!("{base}/free/dbip-asn-lite-{month}.mmdb.gz");
            let mut bytes = Vec::new();
            let answer = client.get_into(&url, PACKED, cancel, |part| {
                bytes.extend_from_slice(part);
                self.progress((bytes.len() * 100 / USUAL).min(99) as u8);
                Ok(())
            });
            match answer.map(|answer| answer.status) {
                Ok(200) => return Ok(bytes),
                Ok(404) => {}
                Ok(_) | Err(HttpError::TooLarge | HttpError::Format) => return Err(Fault::Unusable),
                Err(_) => return Err(Fault::Unreachable),
            }
        }
        Err(Fault::Unusable)
    }

    fn progress(&self, now: u8) {
        if let Download::Running { percent, .. } = &mut *self.download.lock().unwrap()
            && *percent != now
        {
            *percent = now;
            self.fresh.notify_one();
        }
    }

    fn source(&self) -> (Client, &'static str) {
        #[cfg(test)]
        {
            let port = self.port.load(std::sync::atomic::Ordering::Relaxed);
            assert_ne!(port, 0, "test requires a local server");
            (Client::plain_local(port), "http://127.0.0.1")
        }
        #[cfg(not(test))]
        {
            let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            (Client::new(roots, Duration::from_secs(600)), "https://download.db-ip.com")
        }
    }

    pub(super) fn networks(&self, open: &Open, lang: &str) -> RouteNetworks {
        let show = |state, text: Text| RouteNetworks {
            state,
            text: text.render(lang),
        };
        match (&*self.download.lock().unwrap(), &open.names) {
            (Download::Running { percent, .. }, _) => {
                let text = Text::new("route-networks-downloading").arg("percent", Arg::Num((*percent).into()));
                show(NetworksState::Downloading { percent: *percent }, text)
            }
            (_, Names { reader: Some(reader), .. }) => {
                let made = reader.made.to_zoned_datetime(TimeZone::UTC);
                let text = Text::new("route-networks-ready")
                    .arg("year", Arg::Str(made.year().to_string()))
                    .arg("month", Arg::Num(made.month().into()));
                show(NetworksState::Ready, text)
            }
            (_, Names { loaded: false, .. }) => RouteNetworks {
                state: NetworksState::Ready,
                text: String::new(),
            },
            (Download::Failed(fault), _) => {
                let id = match fault {
                    Fault::Unreachable => "route-networks-unreachable",
                    Fault::Unusable => "route-networks-unusable",
                    Fault::Unsaved => "route-networks-unsaved",
                };
                show(NetworksState::Failed, Text::new(id))
            }
            (Download::Idle, _) => show(NetworksState::Missing, Text::new("route-networks-missing")),
        }
    }
}

fn months(now: Timestamp) -> [String; 2] {
    let first = now.to_zoned_datetime(TimeZone::UTC).date().first_of_month();
    [first, first.saturating_sub(jiff::Span::new().months(1))].map(|day| day.strftime("%Y-%m").to_string())
}

fn install(dir: &Path, packed: &[u8]) -> Result<Reader, Fault> {
    let bytes = unpack(packed).ok_or(Fault::Unusable)?;
    let dir = dir.join("networks");
    let part = dir.join("asn.part");
    let saved = fs::create_dir_all(&dir).and_then(|()| fs::write(&part, bytes)).map_err(|_| Fault::Unsaved);
    let checked = saved.and_then(|()| Networks::open(&part).map_err(|_| Fault::Unusable));
    let done = checked.and_then(|file| match fs::rename(&part, dir.join("asn.mmdb")) {
        Ok(()) => Ok(Reader::new(file, Timestamp::now())),
        Err(_) => Err(Fault::Unsaved),
    });
    if done.is_err() {
        let _ = fs::remove_file(part);
    }
    done
}

pub(super) fn unpack(file: &[u8]) -> Option<Vec<u8>> {
    let (head, mut rest) = file.split_first_chunk::<10>()?;
    let [31, 139, 8, flags @ ..=31, ..] = *head else { return None };
    if flags & 4 != 0 {
        let (size, tail) = rest.split_first_chunk()?;
        rest = tail.get(u16::from_le_bytes(*size).into()..)?;
    }
    for text in [8, 16] {
        if flags & text != 0 {
            rest = &rest[rest.iter().position(|b| *b == 0)? + 1..];
        }
    }
    if flags & 2 != 0 {
        rest = rest.get(2..)?;
    }
    let (packed, end) = rest.split_last_chunk::<8>()?;
    let bytes = decompress_to_vec_with_limit(packed, LIMIT).ok()?;
    let sums = [crc32(&bytes).to_le_bytes(), (bytes.len() as u32).to_le_bytes()];
    (sums.as_flattened() == end).then_some(bytes)
}

pub(super) fn crc32(bytes: &[u8]) -> u32 {
    let bit = |crc: u32, _| (crc >> 1) ^ (0xedb8_8320 * (crc & 1));
    !bytes.iter().fold(!0, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), bit))
}
