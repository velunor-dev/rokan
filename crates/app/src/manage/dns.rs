//! Validate the entire owner set before using a credential. Keep only the paths returned
//! for this order, including partial success. Never propagate provider response text.
use super::*;
use rokan_core::collect::sites::domain_key;
use rokan_https::{Client, Method, Request};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

pub(super) struct Dns {
    http: Client,
    api: String,
    doh: String,
    mock: Option<DnsCheck>,
}

pub(super) fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.parse::<std::net::IpAddr>().is_err()
        && host.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
fn hostname(name: &str) -> Option<&str> {
    let host = name.strip_prefix("_acme-challenge.")?;
    valid_host(host).then_some(host)
}
pub(super) fn matches_domains(domains: &[String], records: &[DnsRecord]) -> bool {
    let mut names: Vec<_> = domains
        .iter()
        .map(|d| format!("_acme-challenge.{}", domain_key(d.strip_prefix("*.").unwrap_or(d))))
        .collect();
    !records.is_empty()
        && records.len() <= domains.len()
        && records.iter().enumerate().all(|(i, r)| !records[..i].iter().any(|v| v.value == r.value))
        && records.iter().all(|r| {
            let Some(i) = names.iter().position(|n| *n == r.name) else { return false };
            names.swap_remove(i);
            hostname(&r.name).is_some()
                && !r.value.is_empty()
                && r.value.len() <= 255
                && r.value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        })
}
fn id(value: &Value) -> Result<&str, ()> {
    value["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
        .ok_or(())
}
impl Dns {
    pub(super) fn new(core: &Core) -> Self {
        #[cfg(any(test, feature = "mock"))]
        let mock = core.backend.mock_dns();
        #[cfg(not(any(test, feature = "mock")))]
        let mock = {
            let _ = core;
            None
        };
        Self {
            http: Client::new(
                rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
                Duration::from_secs(15),
            ),
            api: "https://api.cloudflare.com/client/v4".into(),
            doh: "https://cloudflare-dns.com/dns-query".into(),
            mock,
        }
    }
    fn send(&self, req: Request<'_>) -> Result<Value, ()> {
        let response = self.http.request(req).map_err(|_| ())?;
        if !(200..300).contains(&response.status) {
            return Err(());
        }
        serde_json::from_slice(&response.body).map_err(|_| ())
    }
    fn cloud(&self, token: &str, method: Method, path: &str, body: &[u8]) -> Result<Value, ()> {
        let auth = Zeroizing::new(format!("Bearer {token}"));
        let mut reply = self.send(Request {
            method,
            url: &format!("{}{path}", self.api),
            headers: &[("Authorization", &auth), ("Content-Type", "application/json")],
            body,
        })?;
        if reply["success"] != true {
            return Err(());
        }
        Ok(reply["result"].take())
    }
    fn zone(&self, token: &str, mut host: &str) -> Result<String, ()> {
        while let Some((_, parent)) = host.split_once('.') {
            let reply = self.cloud(token, Method::Get, &format!("/zones?name={host}"), &[])?;
            if let Some(zone) = reply.as_array().ok_or(())?.iter().find(|z| z["name"] == host) {
                return Ok(format!("/zones/{}/dns_records", id(zone)?));
            }
            host = parent;
        }
        Err(())
    }
    pub(super) fn create(&self, records: &[DnsRecord], token: &str, ids: &mut Vec<String>) -> Result<(), ()> {
        if self.mock.is_some() {
            ids.push(String::new());
            return Ok(());
        }
        let mut zones = BTreeMap::new();
        for r in records {
            let host = hostname(&r.name).ok_or(())?;
            if !zones.contains_key(host) {
                zones.insert(host, self.zone(token, host)?);
            }
            let path = &zones[host];
            let body = json!({"type":"TXT","name":r.name,"content":r.value,"ttl":60}).to_string();
            let reply = self.cloud(token, Method::Post, path, body.as_bytes())?;
            ids.push(format!("{path}/{}", id(&reply)?));
        }
        Ok(())
    }
    pub(super) fn remove(&self, token: &str, ids: &[String]) -> Result<(), ()> {
        if self.mock.is_some() {
            return Ok(());
        }
        let mut result = Ok(());
        for path in ids {
            if self.cloud(token, Method::Delete, path, &[]).is_err() {
                result = Err(())
            }
        }
        result
    }
    fn check(&self, records: &[DnsRecord]) -> Result<DnsCheck, ()> {
        if records.is_empty() || records.len() > 100 {
            return Err(());
        }
        for name in records.iter().map(|r| &r.name).collect::<BTreeSet<_>>() {
            hostname(name).ok_or(())?;

            let reply = self.send(Request {
                method: Method::Get,
                url: &format!("{}?name={name}&type=TXT", self.doh),
                headers: &[("accept", "application/dns-json")],
                body: &[],
            })?;
            let answers = reply["Answer"].as_array();
            if reply["Status"] != 0
                || !records.iter().filter(|r| r.name == *name).all(|r| {
                    answers.is_some_and(|items| {
                        items.iter().any(|a| {
                            a["type"] == 16
                                && a["name"].as_str().is_some_and(|s| domain_key(s) == *name)
                                && a["data"].as_str().is_some_and(|s| s.trim_matches('"') == r.value)
                        })
                    })
                })
            {
                return Ok(DnsCheck::Pending);
            }
        }
        Ok(DnsCheck::Ready)
    }
    pub(super) async fn poll(self, records: Vec<DnsRecord>) -> DnsCheck {
        let limit = Duration::from_secs(300);
        if let Some(response) = self.mock {
            if response == DnsCheck::Pending {
                tokio::time::sleep(limit).await;
            }
            return response;
        }
        let end = tokio::time::Instant::now() + limit;
        let dns = Arc::new(self);
        let records = Arc::new(records);
        let check = async {
            loop {
                let (dns, records) = (dns.clone(), records.clone());
                if matches!(tokio::task::spawn_blocking(move || dns.check(&records)).await, Ok(Ok(DnsCheck::Ready))) {
                    return DnsCheck::Ready;
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        };
        tokio::time::timeout_at(end, check).await.unwrap_or(DnsCheck::Pending)
    }
}
#[cfg(test)]
#[path = "../../../https/src/server.rs"]
mod server;
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    fn records() -> Vec<DnsRecord> {
        ["first", "second"]
            .map(|value| DnsRecord {
                name: "_acme-challenge.example.org".into(),
                value: value.into(),
            })
            .to_vec()
    }

    #[test]
    fn dns_records_must_match_requested_domains_with_distinct_values() {
        let domains = ["Example.ORG.".into(), "*.example.org".into()];
        let mut txt = records();
        assert!(matches_domains(&domains, &txt));
        assert!(!matches_domains(&domains, &[txt[0].clone(), txt[0].clone()]));
        assert!(!matches_domains(&["example.org".into(), "other.org".into()], &txt));

        let names = ["example.org".into(), "other.org".into(), "*.other.org".into()];

        assert!(matches_domains(&names, &txt[..1]));
        assert!(!matches_domains(&names, &txt));

        txt[1].name = "_acme-challenge.other.org".into();
        assert!(!matches_domains(&domains, &txt));
        txt[1].value = txt[0].value.clone();
        assert!(!matches_domains(&names, &txt), "duplicate challenge value");
        assert!(!matches_domains(&names, &[]));
    }
    #[test]
    fn second_create_failure_preserves_first_id_for_cleanup() {
        let mut step = 0;
        let (base, roots) = server::serve(4, move |_, path, _| {
            step += 1;
            let reply = match step {
                1 => json!({"success":true,"result":[{"id":"zone","name":"example.org"}]}),
                2 => json!({"success":true,"result":{"id":"first"}}),
                3 => json!({"success":false}),
                _ => {
                    assert_eq!(path, "/client/v4/zones/zone/dns_records/first");
                    json!({"success":true,"result":{}})
                }
            }
            .to_string();
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len())
        });
        let dns = Dns {
            http: Client::new(roots, Duration::from_secs(3)),
            api: format!("{base}/client/v4"),
            doh: format!("{base}/dns-query"),
            mock: None,
        };
        let mut ids = vec![];
        assert!(dns.create(&records(), "test", &mut ids).is_err());
        assert_eq!(ids.len(), 1);
        dns.remove("test", &ids).unwrap();
    }

    #[tokio::test]
    async fn cloudflare_and_doh_require_both_values_and_delete_only_created_ids() {
        let paths = Arc::new(Mutex::new(vec![]));
        let seen = paths.clone();
        let (base, roots) = server::serve(7, move |_, path, body| {
            let mut calls = seen.lock().unwrap();
            calls.push(path.to_owned());
            let reply=match calls.len(){
                1=>json!({"success":true,"result":[{"id":"zone","name":"example.org"}]}),
                i@2..=3=>{let v:Value=serde_json::from_slice(body).unwrap();assert_eq!(v["ttl"],60);assert_eq!(v["content"],records()[i-2].value);json!({"success":true,"result":{"id":format!("id{i}")}})}
                4=>json!({"Status":0,"Answer":[{"type":16,"name":"_acme-challenge.example.org.","data":"\"first\""}]}),
                5=>json!({"Status":0,"Answer":[{"type":16,"name":"_acme-challenge.example.org.","data":"\"first\""},{"type":16,"name":"_acme-challenge.example.org.","data":"\"second\""}]}),
                _=>json!({"success":true,"result":{}})
            }.to_string();
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}", reply.len())
        });
        let dns = Dns {
            http: Client::new(roots, Duration::from_secs(3)),
            api: format!("{base}/client/v4"),
            doh: format!("{base}/dns-query"),
            mock: None,
        };
        let mut ids = vec![];
        dns.create(&records(), "test", &mut ids).unwrap();
        assert_eq!(dns.check(&records()).unwrap(), DnsCheck::Pending);
        assert_eq!(dns.check(&records()).unwrap(), DnsCheck::Ready);
        dns.remove("test", &ids).unwrap();
        let paths = paths.lock().unwrap();
        assert_eq!(paths[0], "/client/v4/zones?name=example.org");
        assert_eq!(paths[3], "/dns-query?name=_acme-challenge.example.org&type=TXT");
        for id in ["id2", "id3"] {
            assert!(paths.contains(&format!("/client/v4/zones/zone/dns_records/{id}")))
        }
    }
}
