//! Check every CA-provided URL before using it, including Location and links
//! returned after finalization. Never propagate raw response bodies or JWSs.
//! A single monotonic budget covers network calls, retries and polling.
use super::jws::AccountKey;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rokan_collect::sites::{
    IssueFault::{self, *},
    Validation,
};
use rokan_https::{HttpError, Method, Request, Response};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

type Result<T, E = IssueFault> = std::result::Result<T, E>;
pub struct Client {
    http: rokan_https::Client,
    origin: String,
    new_nonce: String,
    new_account: String,
    new_order: String,
    nonce: Option<String>,
    deadline: Instant,
}
pub struct Order {
    pub url: String,
    pub finalize: String,
    auth: Vec<String>,
}
pub struct Challenge {
    pub domain: String,
    pub token: String,
    url: String,
    authorization: String,
}
fn field<'a>(obj: &'a Value, key: &str) -> Result<&'a str> {
    obj[key].as_str().filter(|v| !v.is_empty()).ok_or(CaResponse)
}
fn parse(r: &Response) -> Result<Value> {
    serde_json::from_slice(&r.body).map_err(|_| CaResponse)
}
fn origin(url: &str) -> Result<&str> {
    let (host, _) = url.strip_prefix("https://").and_then(|s| s.split_once('/')).ok_or(CaResponse)?;
    if host.is_empty() || host.contains(['@', '?', '#', '\\']) || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(CaResponse);
    }
    Ok(host)
}
fn endpoint(base: &str, url: &str) -> Result<String> {
    if origin(url)? != base {
        return Err(CaResponse);
    }
    Ok(url.into())
}
fn delay(seconds: u64) -> Duration {
    Duration::from_secs(seconds.clamp(1, 60))
}
fn retry(r: &Response) -> Option<u64> {
    let value = r.header("retry-after")?;
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(value.parse().unwrap_or(u64::MAX));
    }
    let date = std::ffi::CString::new(value).ok()?;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let end = libc::strptime(date.as_ptr(), c"%a, %d %b %Y %H:%M:%S GMT".as_ptr(), &mut tm);
        if end.is_null() || *end != 0 {
            return None;
        }
        Some((libc::timegm(&mut tm).max(0) as u64).saturating_sub(crate::now()))
    }
}
fn fault(obj: &Value) -> IssueFault {
    let problem = obj.get("error").unwrap_or(obj);
    if let Some(detail) = problem["detail"].as_str()
        && !["PRIVATE KEY", "protected", "signature", "payload", "eyJ"].iter().any(|s| detail.contains(s))
    {
        return Authorization {
            detail: detail.chars().take(512).collect(),
        };
    }
    CaResponse
}
fn rate_limit(r: &Response) -> IssueFault {
    RateLimited {
        next: crate::now().saturating_add(retry(r).unwrap_or(86400)),
    }
}
fn check_limit(r: Response) -> Result<Response> {
    if r.status == 429 { Err(rate_limit(&r)) } else { Ok(r) }
}
fn network(error: HttpError) -> IssueFault {
    match error {
        HttpError::TooLarge | HttpError::Format => CaResponse,
        _ => CaUnreachable,
    }
}
impl Client {
    pub fn new(directory: &str, http: rokan_https::Client) -> Result<Self> {
        let origin = origin(directory)?.to_owned();
        let deadline = Instant::now() + Duration::from_secs(600);
        let r = http
            .request_until(
                Request {
                    method: Method::Get,
                    url: directory,
                    headers: &[],
                    body: &[],
                },
                deadline,
            )
            .map_err(network)
            .and_then(check_limit)?;
        if r.status != 200 {
            return Err(CaResponse);
        }
        let d = parse(&r)?;
        Ok(Self {
            http,
            new_nonce: endpoint(&origin, field(&d, "newNonce")?)?,
            new_account: endpoint(&origin, field(&d, "newAccount")?)?,
            new_order: endpoint(&origin, field(&d, "newOrder")?)?,
            origin,
            nonce: r.header("replay-nonce").map(String::from),
            deadline,
        })
    }
    pub(super) fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    fn request(&self, method: Method, url: &str, body: &[u8]) -> Result<Response> {
        if Instant::now() >= self.deadline {
            return Err(OrderTimeout);
        }
        let req = Request {
            method,
            url,
            headers: &[("Content-Type", "application/jose+json")],
            body,
        };
        self.http.request_until(req, self.deadline).map_err(network).and_then(check_limit)
    }
    fn post(&mut self, key: &AccountKey, kid: Option<&str>, url: &str, payload: Option<Value>) -> Result<Response> {
        endpoint(&self.origin, url)?;
        if let Some(kid) = kid {
            endpoint(&self.origin, kid)?;
        }
        let payload = payload.map(|v| v.to_string());
        for attempt in 0..2 {
            let nonce = match self.nonce.take() {
                Some(n) => n,
                None => {
                    let r = self.request(Method::Head, &self.new_nonce, &[])?;
                    if !matches!(r.status, 200 | 204) {
                        return Err(CaResponse);
                    }
                    r.header("replay-nonce").ok_or(CaResponse)?.to_owned()
                }
            };
            let body = key.sign(url, &nonce, kid, payload.as_deref().map(str::as_bytes));
            let r = self.request(Method::Post, url, &body)?;
            self.nonce = r.header("replay-nonce").map(String::from);
            if (200..300).contains(&r.status) {
                return Ok(r);
            }
            if (300..400).contains(&r.status) {
                return Err(CaResponse);
            }
            let obj = parse(&r).unwrap_or_default();
            match obj["type"].as_str() {
                Some("urn:ietf:params:acme:error:badNonce") if attempt == 0 => continue,
                Some("urn:ietf:params:acme:error:rateLimited") => (),
                _ => return Err(fault(&obj)),
            }
            return Err(rate_limit(&r));
        }
        Err(CaResponse)
    }
    pub fn account(&mut self, key: &AccountKey, email: Option<&str>) -> Result<String> {
        let mut payload = json!({"termsOfServiceAgreed":true});
        if let Some(e) = email {
            payload["contact"] = json!([format!("mailto:{e}")])
        }
        let r = self.post(key, None, &self.new_account.clone(), Some(payload))?;
        endpoint(&self.origin, r.header("location").ok_or(CaResponse)?)
    }
    pub fn order(&mut self, key: &AccountKey, kid: &str, domains: &[String]) -> Result<Order> {
        let identifiers: Vec<_> = domains.iter().map(|d| json!({"type":"dns","value":d})).collect();
        let r = self.post(key, Some(kid), &self.new_order.clone(), Some(json!({"identifiers":identifiers})))?;
        let obj = parse(&r)?;
        match field(&obj, "status")? {
            "pending" | "ready" => (),
            _ => return Err(fault(&obj)),
        }
        let auth = obj["authorizations"]
            .as_array()
            .filter(|v| v.len() == domains.len())
            .ok_or(CaResponse)?
            .iter()
            .map(|v| endpoint(&self.origin, v.as_str().ok_or(CaResponse)?))
            .collect::<Result<_>>()?;
        Ok(Order {
            url: endpoint(&self.origin, r.header("location").ok_or(CaResponse)?)?,
            finalize: endpoint(&self.origin, field(&obj, "finalize")?)?,
            auth,
        })
    }
    pub fn authorizations(&mut self, key: &AccountKey, kid: &str, order: &Order, domains: &[String], validation: Validation) -> Result<Vec<Challenge>> {
        let mut remaining = domains.to_vec();
        let mut out = vec![];
        for url in &order.auth {
            let obj = parse(&self.post(key, Some(kid), url, None)?)?;
            let identifier = &obj["identifier"];
            if field(identifier, "type")? != "dns" {
                return Err(CaResponse);
            }
            let domain = field(identifier, "value")?;
            let name = if obj["wildcard"] == true { format!("*.{domain}") } else { domain.into() };
            let i = remaining.iter().position(|v| v == &name).ok_or(CaResponse)?;
            remaining.swap_remove(i);
            match field(&obj, "status")? {
                "valid" => continue,
                "pending" => (),
                _ => return Err(fault(&obj)),
            }
            let kind = match validation {
                Validation::Http => "http-01",
                Validation::Dns => "dns-01",
            };
            let ch = obj["challenges"]
                .as_array()
                .and_then(|v| v.iter().find(|c| c["type"] == kind))
                .ok_or(CaResponse)?;
            let token = field(ch, "token")?;
            if token.len() > 255 || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
                return Err(CaResponse);
            }
            out.push(Challenge {
                domain: domain.into(),
                token: token.into(),
                url: endpoint(&self.origin, field(ch, "url")?)?,
                authorization: url.clone(),
            });
        }
        Ok(out)
    }
    pub fn respond(&mut self, key: &AccountKey, kid: &str, items: &[Challenge]) -> Result<()> {
        for ch in items {
            let r = self.post(key, Some(kid), &ch.url, Some(json!({})))?;
            let obj = parse(&r)?;
            match field(&obj, "status")? {
                "valid" | "pending" | "processing" => (),
                _ => return Err(fault(&obj)),
            }
            if r.header("retry-after").is_some() {
                self.wait(&r)?;
            }
        }
        for ch in items {
            self.poll_order(key, kid, &ch.authorization, "valid")?;
        }
        Ok(())
    }
    fn wait(&self, r: &Response) -> Result<()> {
        let sleep = delay(retry(r).unwrap_or(2));
        if Instant::now() + sleep >= self.deadline {
            return Err(OrderTimeout);
        }
        std::thread::sleep(sleep);
        Ok(())
    }
    pub fn poll_order(&mut self, key: &AccountKey, kid: &str, url: &str, desired: &str) -> Result<Value> {
        loop {
            let r = self.post(key, Some(kid), url, None)?;
            let obj = parse(&r)?;
            match field(&obj, "status")? {
                s if s == desired => return Ok(obj),
                "pending" | "processing" => self.wait(&r)?,
                "invalid" => {
                    let problem = obj["challenges"]
                        .as_array()
                        .and_then(|v| v.iter().find(|x| x["error"].is_object()))
                        .unwrap_or(&obj);
                    return Err(fault(problem));
                }
                _ => return Err(CaResponse),
            }
        }
    }
    pub fn finalize(&mut self, key: &AccountKey, kid: &str, order: &Order, csr: &[u8]) -> Result<String> {
        self.poll_order(key, kid, &order.url, "ready")?;
        let r = self.post(key, Some(kid), &order.finalize, Some(json!({"csr":URL_SAFE_NO_PAD.encode(csr)})))?;
        let mut obj = parse(&r)?;
        match field(&obj, "status")? {
            "valid" => (),
            "processing" => {
                self.wait(&r)?;
                obj = self.poll_order(key, kid, &order.url, "valid")?;
            }
            _ => return Err(fault(&obj)),
        }
        endpoint(&self.origin, field(&obj, "certificate")?)
    }
    pub fn certificate(&mut self, key: &AccountKey, kid: &str, url: &str) -> Result<String> {
        String::from_utf8(self.post(key, Some(kid), url, None)?.body).map_err(|_| CaResponse)
    }
}
#[cfg(test)]
mod tests {
    use super::super::server::serve;
    use super::*;
    fn fake(replies: Vec<(u16, &'static str, &'static str)>) -> Result<Client, IssueFault> {
        let mut replies = replies.into_iter();
        let (url, roots) = serve(replies.len(), move |base, _, _| {
            let (code, h, b) = replies.next().unwrap();
            let body = b.replace('@', base);
            format!(
                "HTTP/1.1 {code} Reply\r\nReplay-Nonce: next\r\n{}Content-Length: {}\r\n\r\n{body}",
                h.replace('@', base),
                body.len()
            )
        });
        Client::new(&format!("{url}/directory"), rokan_https::Client::new(roots, Duration::from_secs(3)))
    }
    const DIR: (u16, &str, &str) = (200, "", r#"{"newAccount":"@/account","newOrder":"@/order","newNonce":"@/nonce"}"#);
    const BAD: (u16, &str, &str) = (400, "", r#"{"type":"urn:ietf:params:acme:error:badNonce"}"#);
    #[test]
    fn rejects_redirect_missing_and_foreign_endpoints() {
        for reply in [
            (301, "Location: https://other/\r\n", ""),
            (200, "", "{}"),
            (200, "", r#"{"newAccount":"@.evil/account","newOrder":"@/order","newNonce":"@/nonce"}"#),
        ] {
            assert!(matches!(fake(vec![reply]), Err(CaResponse)));
        }
    }
    #[test]
    fn directory_and_nonce_rate_limits() {
        let limited = (429, "Retry-After: 172800\r\n", "");
        let now = crate::now();
        let dir = fake(vec![limited]);
        let mut c = fake(vec![DIR, limited]).unwrap();
        c.nonce = None;
        let nonce = c.account(&AccountKey::generate().0, None);
        assert!(matches!(dir,Err(RateLimited{next}) if next>=now+172800));
        assert!(matches!(nonce,Err(RateLimited{next}) if next>=now+172800));
    }
    #[test]
    fn nonce_retry_once_and_rate_limit() {
        let key = AccountKey::generate().0;
        let mut c = fake(vec![DIR, BAD, (201, "Location: @/kid\r\n", "{}")]).unwrap();
        assert!(c.account(&key, None).unwrap().ends_with("/kid"));
        let mut c = fake(vec![DIR, BAD, BAD, (201, "Location: @/kid\r\n", "{}")]).unwrap();
        assert_eq!(c.account(&key, None), Err(CaResponse));
        let mut c = fake(vec![DIR, (429, "Retry-After: 999999\r\n", "{}")]).unwrap();
        let now = crate::now();
        assert!(matches!(c.account(&key,None),Err(RateLimited{next}) if next>=now+999999));
    }
    #[test]
    fn poll_waits_and_preserves_invalid_detail() {
        let key = AccountKey::generate().0;
        let mut c = fake(vec![
            DIR,
            (200, "Retry-After: 1\r\n", r#"{"status":"processing"}"#),
            (200, "", r#"{"status":"invalid","error":{"detail":"bad DNS"}}"#),
        ])
        .unwrap();
        let url = c.new_order.clone();
        let start = Instant::now();
        assert_eq!(c.poll_order(&key, &url, &url, "valid"), Err(Authorization { detail: "bad DNS".into() }));
        assert!(start.elapsed() >= Duration::from_secs(1));
        assert_eq!(delay(u64::MAX), Duration::from_secs(60));
        assert!(c.deadline <= start + Duration::from_secs(600));
        c.deadline = Instant::now();
        assert_eq!(c.poll_order(&key, &url, &url, "valid"), Err(OrderTimeout));
    }
}
