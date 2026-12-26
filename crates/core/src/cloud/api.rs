//! Only the raw backup body and the public component list get a larger limit. The list is requested without the
//! account and the device. Keep redirects, server
//! messages, credentials and pairing material out of errors.

use super::pair;
use CloudError::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rokan_https::{Client, HttpError, Limits, Method, Request};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    time::{Duration, Instant},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX: usize = 64 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum CloudError {
    Unauthorized,
    TooLarge,
    RateLimited { retry_after: u64 },
    NotFound,
    UpgradeRequired,
    PlanRequired,
    QuotaExceeded { retry_after: Option<u64> },
    TransferBusy { retry_after: u64 },
    Unavailable { retry_after: u64 },
    InvalidCode,
    CorruptBackup,
    InvalidDevice,
    InvalidBackup,
    InvalidCiphertext,
    BadRequest,
    Server(u16),
    Network(HttpError),
    Format,
}

#[derive(Debug, Deserialize)]
pub struct Account {
    pub id: String,
    pub email: String,
    #[serde(default)]
    pub spaces: Vec<Space>,
}

#[derive(Debug, Deserialize)]
pub struct Space {
    #[serde(default)]
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
}

pub fn personal_space(account: &Account) -> Option<&str> {
    let mut spaces = account.spaces.iter().filter(|s| s.kind == "personal");
    let id = &spaces.next()?.id;
    (spaces.next().is_none() && valid_id(id)).then_some(id)
}

enum Transfer<'a> {
    Normal,
    Upload(&'a str),
    Download,
}

impl Transfer<'_> {
    fn limits(&self) -> (Limits, Duration) {
        let mut limits = Limits::DEFAULT;
        match self {
            Self::Normal => return (limits, Duration::from_secs(30)),
            Self::Download => limits.response = MAX,
            Self::Upload(_) => limits.request = MAX,
        }
        (limits, Duration::from_secs(600))
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteBackup {
    pub kind: String,
    pub id: String,
    pub vault_id: Uuid,
    #[serde(deserialize_with = "root_id")]
    pub root_key_id: [u8; 16],
    pub created: u64,
    pub uploaded: u64,
    pub device: String,
    pub size: u64,
}

fn root_id<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> {
    let s = String::deserialize(d)?;
    let mut bytes = [0; 16];
    hex::decode_to_slice(s, &mut bytes).map_err(serde::de::Error::custom)?;
    Ok(bytes)
}

#[derive(Deserialize)]
pub struct PairingId {
    pub id: String,
}

pub struct Api {
    client: Client,
    version: Option<String>,
    device_id: String,
    base: String,
}

fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T, CloudError> {
    serde_json::from_slice(body).map_err(|_| Format)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn backups(space: &str) -> Result<String, CloudError> {
    if !valid_id(space) {
        return Err(Format);
    }
    Ok(format!("/spaces/{space}/backups"))
}

fn backup_path(space: &str, id: &str) -> Result<String, CloudError> {
    if !valid_id(id) {
        return Err(Format);
    }
    Ok(format!("{}/{id}", backups(space)?))
}

fn problem(reply: &rokan_https::Response) -> CloudError {
    #[derive(Default, Deserialize)]
    struct Problem {
        code: Option<String>,
        retry_after_seconds: Option<u64>,
    }
    let body: Problem = json(&reply.body).unwrap_or_default();
    let retry = reply.header("retry-after").and_then(|s| s.parse().ok()).or(body.retry_after_seconds);
    let retry_after = retry.unwrap_or_default();
    match (reply.status, body.code.as_deref()) {
        (400, Some("invalid_code")) => InvalidCode,
        (400, Some("invalid_device")) => InvalidDevice,
        (400, Some("invalid_header" | "invalid_backup")) => InvalidBackup,
        (400, Some("invalid_ciphertext")) => InvalidCiphertext,
        (404, _) => NotFound,
        (426, Some("upgrade_required")) => UpgradeRequired,
        (402, Some("plan_required")) => PlanRequired,
        (403, Some("quota_exceeded")) => QuotaExceeded { retry_after: retry },
        (415, Some("unsupported_media_type")) | (422, Some("bad_request")) => BadRequest,
        (429, _) => RateLimited { retry_after },
        (502, Some("corrupt_backup")) => CorruptBackup,
        (503, Some("transfer_busy")) => TransferBusy { retry_after },
        (503, _) if retry_after > 0 => Unavailable { retry_after },
        (status, _) => Server(status),
    }
}

/// How long the server may send nothing while the list below is fetched. A slow connection may take longer for all of it.
pub const COMPONENTS_IDLE: Duration = Duration::from_secs(30);

/// The plain text published with a release. `NotFound` before the release is.
pub fn components(client: &Client, base: &str, platform: &str, version: &str) -> Result<String, CloudError> {
    let req = Request {
        method: Method::Get,
        url: &format!("{base}/api/releases/{platform}/{version}/notices"),
        headers: &[],
        body: &[],
    };
    let limits = Limits {
        response: 4 << 20,
        ..Limits::DEFAULT
    };
    let reply = client
        .request_until_with(req, Instant::now() + Duration::from_secs(300), limits)
        .map_err(Network)?;
    match reply.status {
        200 => String::from_utf8(reply.body).map_err(|_| Format),
        _ => Err(problem(&reply)),
    }
}

impl Api {
    pub fn new(client: Client, base: &str, version: Option<super::ClientId>, device_id: Uuid) -> Self {
        Self {
            client,
            version: version.map(|v| format!("{}/{}", v.platform, v.version)),
            device_id: device_id.to_string(),
            base: format!("{}/api", base.trim_end_matches('/')),
        }
    }

    fn send(&self, expected: u16, method: Method, path: &str, token: Option<&str>, body: &[u8], transfer: Transfer<'_>) -> Result<Vec<u8>, CloudError> {
        let (limits, timeout) = transfer.limits();
        let mut headers = vec![("Rokan-Device-Id", self.device_id.as_str())];
        if let Some(version) = &self.version {
            headers.push(("Rokan-Client", version));
        }
        let auth = Zeroizing::new(token.map(|t| format!("Bearer {t}")).unwrap_or_default());
        if token.is_some() {
            headers.push(("Authorization", auth.as_str()));
        }
        let mut name = String::new();
        let digest;
        if let Transfer::Upload(device) = transfer {
            if device.len() > 64 {
                return Err(Format);
            }
            for b in device.bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                    name.push(char::from(b));
                } else {
                    write!(name, "%{b:02X}").unwrap();
                }
            }
            digest = hex::encode(Sha256::digest(body));
            headers.extend([
                ("Content-Type", "application/octet-stream"),
                ("Rokan-Device-Name", &name),
                ("X-Rokan-Sha256", &digest),
            ]);
        } else if matches!(method, Method::Post | Method::Delete) {
            headers.push(("Content-Type", "application/json"));
        }
        let req = Request {
            method,
            url: &format!("{}{path}", self.base),
            headers: &headers,
            body,
        };
        let reply = self
            .client
            .request_until_by_status(req, Instant::now() + timeout, limits.request, |status| match status {
                401 => None,
                413 if matches!(transfer, Transfer::Upload(_)) => None,
                n if n == expected => Some(limits.response),
                200..=299 => None,
                _ => Some(Limits::DEFAULT.response),
            })
            .map_err(Network)?;
        match reply.status {
            n if n == expected => Ok(reply.body),
            200..=299 => Err(Format),
            401 => Err(Unauthorized),
            413 if matches!(transfer, Transfer::Upload(_)) => Err(TooLarge),
            _ => Err(problem(&reply)),
        }
    }

    pub fn desktop_token(&self, code: &str, verifier: &str, device: &str) -> Result<String, CloudError> {
        #[derive(Deserialize)]
        struct Session {
            token: String,
        }
        let body = Zeroizing::new(json!({ "code":code,"verifier":verifier,"device":device }).to_string());
        let reply = Zeroizing::new(self.send(200, Method::Post, "/auth/desktop/token", None, body.as_bytes(), Transfer::Normal)?);
        let session: Session = json(&reply)?;
        if session.token.is_empty() || !session.token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Format);
        }
        Ok(session.token)
    }

    pub fn me(&self, token: &str) -> Result<Account, CloudError> {
        let account: Account = json(&self.send(200, Method::Get, "/me", Some(token), &[], Transfer::Normal)?)?;
        if account.id.trim().is_empty() {
            return Err(Format);
        }
        Ok(account)
    }

    pub fn logout(&self, token: &str) -> Result<(), CloudError> {
        self.send(204, Method::Post, "/auth/logout", Some(token), &[], Transfer::Normal).map(drop)
    }

    pub fn list_backups(&self, token: &str, space: &str) -> Result<Vec<RemoteBackup>, CloudError> {
        json(&self.send(200, Method::Get, &backups(space)?, Some(token), &[], Transfer::Normal)?)
    }

    pub fn upload(&self, token: &str, space: &str, device: &str, file: &[u8]) -> Result<RemoteBackup, CloudError> {
        #[derive(Deserialize)]
        struct Uploaded {
            backup: RemoteBackup,
        }
        if file.len() > MAX {
            return Err(TooLarge);
        }
        let header = crate::vault::backup::read_header(file).map_err(|_| Format)?;
        let record = json::<Uploaded>(&self.send(201, Method::Post, &backups(space)?, Some(token), file, Transfer::Upload(device))?)?.backup;
        if !valid_id(&record.id) {
            return Err(Format);
        }
        if record.kind != "snapshot"
            || record.vault_id != header.vault_id
            || record.root_key_id != header.root_key_id
            || record.created != header.created
            || record.size != file.len() as u64
        {
            return Err(Format);
        }
        Ok(record)
    }

    pub fn download(&self, token: &str, space: &str, id: &str) -> Result<Vec<u8>, CloudError> {
        self.send(200, Method::Get, &backup_path(space, id)?, Some(token), &[], Transfer::Download)
    }

    pub fn delete_backup(&self, token: &str, space: &str, id: &str) -> Result<(), CloudError> {
        self.send(204, Method::Delete, &backup_path(space, id)?, Some(token), &[], Transfer::Normal)
            .map(drop)
    }

    pub fn create_pairing(&self, token: &str, ciphertext: &[u8]) -> Result<PairingId, CloudError> {
        if ciphertext.len() > 1024 {
            return Err(TooLarge);
        }
        let body = json!({"ciphertext":STANDARD.encode(ciphertext)}).to_string();
        let pairing: PairingId = json(&self.send(200, Method::Post, "/pairings", Some(token), body.as_bytes(), Transfer::Normal)?)?;
        if !pair::valid_id(pairing.id.as_bytes()) {
            return Err(Format);
        }
        Ok(pairing)
    }

    pub fn claim_pairing(&self, token: &str, id: &str) -> Result<Vec<u8>, CloudError> {
        if !pair::valid_id(id.as_bytes()) {
            return Err(Format);
        }
        #[derive(Deserialize)]
        struct Claim {
            ciphertext: String,
        }
        let reply: Claim = json(&self.send(200, Method::Post, &format!("/pairings/{id}/claim"), Some(token), &[], Transfer::Normal)?)?;
        let blob = STANDARD.decode(reply.ciphertext).map_err(|_| Format)?;
        if blob.len() > 1024 {
            return Err(TooLarge);
        }
        Ok(blob)
    }
}

#[test]
fn transfer_limits() {
    let (download, timeout) = Transfer::Download.limits();
    assert_eq!(download.response, 64 << 20);
    assert_eq!(timeout, Duration::from_secs(600));
    let (normal, timeout) = Transfer::Normal.limits();
    assert_eq!(normal.response, Limits::DEFAULT.response);
    assert_eq!(timeout, Duration::from_secs(30));
}
