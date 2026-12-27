//! The connections to the registries and the European Central Bank. `domain-expiry` decides whom to ask; its requests
//! over HTTPS go through `rokan-https`, and those to port 43 it makes itself.
//!
//! What a lookup learns about the registries is behind a lock, so that it is learnt once. That is kept in
//! `domains.json`, which has the servers of suffixes and no names of domains. A lookup can take several round trips of
//! TIMEOUT each. Calls block.
//!
//! An aborted lookup sends no further request over HTTPS and ends the one that is on its way. `domain-expiry` cannot be
//! stopped between two of its own steps, and its first is to renew the table of the registries, once a day. So PROBE is
//! looked up before, a name whose own request is refused here: that renews the table and nothing else, and afterwards
//! the lookup can still end without the name being sent.
//! shortcut: port 43 is beyond this. A lookup there that has begun goes on after an abort, for a suffix without a rule
//! also from `whois.iana.org` to the registry; needs a way to stop in `domain-expiry`.
//!
//! A status of 404 is the whole answer: the registry of .com sends no length with it and cuts the connection, which
//! `rokan-https` refuses for a body.
//!
//! Neither the names nor the texts of errors are logged.

use super::real::write_atomically;
use super::{BResult, BackendError};
use crate::costs::lookup::{Fault, Found};
use domain_expiry::{Cache, Http, HttpError, HttpReply, Name};
use rokan_https::{Cancel, Client, HttpError as Failure, Method, Request};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FILE: &str = "domains.json";
const RATES: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
const TIMEOUT: Duration = Duration::from_secs(10);
const LIMIT: usize = 1024 * 1024;
const PROBE: &str = "example.net";

pub(super) struct Registries {
    file: PathBuf,
    cache: Mutex<Option<Cache>>,
}

#[derive(Clone)]
struct Https {
    client: Arc<Client>,
    cancel: Arc<Cancel>,
    probing: bool,
}

impl Https {
    fn new(client: Client, cancel: Arc<Cancel>) -> Https {
        Https {
            client: Arc::new(client.cancellable(cancel.clone())),
            cancel,
            probing: false,
        }
    }

    fn public(cancel: Arc<Cancel>) -> Https {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Https::new(Client::new(roots, TIMEOUT), cancel)
    }
}

impl Http for Https {
    fn get(&self, url: &str, accept: &str, timeout: Duration) -> Result<HttpReply, HttpError> {
        if self.cancel.is_aborted() || self.probing && url.ends_with(PROBE) {
            return Err(HttpError::Unreachable);
        }
        let request = Request {
            method: Method::Get,
            url,
            headers: &[("Accept", accept)],
            body: &[],
        };
        let reply = self
            .client
            .request_until_by_status(request, Instant::now() + timeout, 0, |status| (status != 404).then_some(LIMIT))
            .map_err(|error| match error {
                Failure::Connect | Failure::Tls => HttpError::Unreachable,
                Failure::Timeout => HttpError::Timeout,
                Failure::TooLarge | Failure::Format => HttpError::Invalid,
            })?;
        let header = |name| reply.header(name).map(str::to_owned);
        Ok(HttpReply {
            status: reply.status,
            location: header("location"),
            retry_after: header("retry-after"),
            body: reply.body,
        })
    }
}

impl Registries {
    pub(super) fn new(data_dir: &Path) -> Registries {
        Registries {
            file: data_dir.join(FILE),
            cache: Mutex::default(),
        }
    }

    pub(super) fn look_up(&self, name: &str, cancel: Arc<Cancel>) -> Result<Found, Fault> {
        self.look_up_with(name, Https::public(cancel), TIMEOUT)
    }

    fn look_up_with(&self, name: &str, https: Https, timeout: Duration) -> Result<Found, Fault> {
        let parsed = |name| Name::parse(name).map_err(|_| Fault::Unreadable);
        let (name, probe) = (parsed(name)?, parsed(PROBE)?);
        let mut cache = self.cache.lock().unwrap();
        let cache = cache.get_or_insert_with(|| {
            let stored = fs::read(&self.file).ok().and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok());
            stored.unwrap_or_default()
        });
        let before = cache.clone();
        let connect = |https, cache: &Cache| domain_expiry::Client::new(https, cache.clone()).timeout(timeout);
        let mut client = connect(
            Https {
                probing: true,
                ..https.clone()
            },
            cache,
        );
        let _ = client.lookup(&probe);
        if https.cancel.is_aborted() {
            return Err(Fault::Offline);
        }
        client = connect(https, client.cache());
        let answer = client.lookup(&name);
        *cache = client.cache().clone();
        if *cache != before
            && let Ok(bytes) = serde_json::to_vec(cache)
        {
            let _ = write_atomically(&self.file, &bytes);
        }
        Ok(answer?.into())
    }
}

pub(super) fn exchange_rates() -> BResult<Vec<u8>> {
    fetch_rates(&Https::public(Arc::default()), RATES)
}

fn fetch_rates(http: &Https, url: &str) -> BResult<Vec<u8>> {
    let reply = http.get(url, "application/xml", TIMEOUT).ok().filter(|reply| reply.status == 200);
    reply.map(|reply| reply.body).ok_or(BackendError::Unavailable)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
