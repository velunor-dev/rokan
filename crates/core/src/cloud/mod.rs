mod api;
mod fingerprint;
pub mod pair;
#[cfg(test)]
mod tests;

pub use api::*;
use std::{borrow::Cow, fs, io, path::Path, sync::OnceLock};
use uuid::Uuid;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const CLOUD_URL: &str = "https://rokan.dev";

pub fn base_url() -> Cow<'static, str> {
    #[cfg(any(test, debug_assertions))]
    if let Ok(url) = std::env::var("ROKAN_CLOUD_URL") {
        return Cow::Owned(url);
    }
    Cow::Borrowed(CLOUD_URL)
}

pub fn login_secrets() -> Result<(String, Zeroizing<String>), getrandom::Error> {
    let mut random = Zeroizing::new([0; 48]);
    getrandom::fill(&mut *random)?;
    Ok((URL_SAFE_NO_PAD.encode(&random[..16]), Zeroizing::new(URL_SAFE_NO_PAD.encode(&random[16..]))))
}

pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn device_name() -> String {
    #[cfg(unix)]
    {
        let mut bytes = [0u8; 256];
        if unsafe { libc::gethostname(bytes.as_mut_ptr().cast(), bytes.len()) } == 0
            && let Ok(name) = std::ffi::CStr::from_bytes_until_nul(&bytes)
            && let Ok(name) = name.to_str()
            && !name.is_empty()
        {
            return name[..name.floor_char_boundary(64)].to_owned();
        }
    }
    #[cfg(windows)]
    if let Ok(name) = std::env::var("COMPUTERNAME")
        && !name.is_empty()
    {
        return name[..name.floor_char_boundary(64)].to_owned();
    }
    std::env::consts::OS.to_owned()
}

#[derive(Clone)]
pub struct ClientId {
    pub platform: String,
    pub version: String,
}

static CLIENT: OnceLock<ClientId> = OnceLock::new();

pub fn set_client(platform: &str, version: &str) {
    CLIENT.get_or_init(|| ClientId {
        platform: platform.into(),
        version: version.into(),
    });
}

pub fn client() -> Option<ClientId> {
    CLIENT.get().cloned()
}

/// Called under the data directory lock. Invalid contents identify no device.
pub fn device_id(dir: &Path) -> io::Result<Uuid> {
    let path = dir.join("device-id");
    match fs::read(&path) {
        Ok(bytes) => {
            if let Ok(id) = Uuid::try_parse_ascii(bytes.trim_ascii()) {
                return Ok(id);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let id = crate::vault::open::random_uuid().map_err(|_| io::Error::other("device ID generation failed"))?;
    let tmp = dir.join(format!(".device-id.{id}"));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| {
        use io::Write;
        write!(file, "{id}")?;
        file.sync_all()?;
        crate::local_fs::rename_durable(&tmp, &path)?;
        Ok(id)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
