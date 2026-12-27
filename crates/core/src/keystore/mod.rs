//! One opaque keychain item per service and account.
//!
//! Use an explicit macOS store, never the process default. Create by atomic add in
//! the same User domain: keyring_core set_secret can overwrite a reappearing item.
//! Serialize find, compare and in-place update across handles. Deleting first could
//! lose the only root on a crash. Never format backend errors directly: encoding
//! and platform errors can contain item bytes.
//! shortcut: only common OSStatus and Win32 values have names. Extend the tables
//! when another status needs a label. Unknown codes retain their number.
//! shortcut: Credential Manager has no add-if-absent, so create and replace read then
//! write under an in-process lock and rely on the data-directory lock across processes.
//! As with macOS replacement, two processes with different data directories can both
//! pass the check and the later write wins. Use a system-wide lock for multiple instances.

mod file;
#[cfg(target_os = "linux")]
mod secret_service;

use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub use file::FileKeyStore;
#[cfg(target_os = "linux")]
pub use secret_service::{SystemKeyStore, secret_service_present};

pub trait KeyStore: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError>;
    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError>;
    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError>;
    fn delete(&self) -> Result<(), KeyStoreError>;
    /// Whether the root may only be stored behind a password.
    fn password_only(&self) -> bool {
        false
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum KeyStoreError {
    Unavailable(String),
    SystemUnavailable(i32),
    Rejected(String),
    Exists,
    Changed,
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyStoreError::Unavailable(m) => write!(f, "keychain unavailable: {m}"),
            KeyStoreError::SystemUnavailable(code) => write!(f, "keychain unavailable: {}", status_code(*code)),
            KeyStoreError::Rejected(m) => write!(f, "keychain access denied: {m}"),
            KeyStoreError::Exists => f.write_str("keychain item already exists"),
            KeyStoreError::Changed => f.write_str("keychain item changed since it was read"),
        }
    }
}

impl std::error::Error for KeyStoreError {}

#[derive(Default)]
pub struct MemoryKeyStore {
    state: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    contents: Option<Vec<u8>>,
    fail_load: Option<KeyStoreError>,
    fail_store: Option<KeyStoreError>,
}

impl MemoryKeyStore {
    pub fn new() -> MemoryKeyStore {
        MemoryKeyStore::default()
    }

    pub fn fail_next_load(&self, err: KeyStoreError) {
        self.state().fail_load = Some(err);
    }

    pub fn fail_next_store(&self, err: KeyStoreError) {
        self.state().fail_store = Some(err);
    }

    pub fn contents(&self) -> Option<Vec<u8>> {
        self.state().contents.clone()
    }

    fn state(&self) -> MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeyStore for MemoryKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        let mut state = self.state();
        match state.fail_load.take() {
            Some(err) => Err(err),
            None => Ok(state.contents.clone()),
        }
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        let mut state = self.state();
        if let Some(err) = state.fail_store.take() {
            return Err(err);
        }
        if state.contents.is_some() {
            return Err(KeyStoreError::Exists);
        }
        state.contents = Some(bytes.to_vec());
        Ok(())
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        let mut state = self.state();
        if let Some(err) = state.fail_store.take() {
            return Err(err);
        }
        if state.contents.as_deref() != Some(expected) {
            return Err(KeyStoreError::Changed);
        }
        state.contents = Some(bytes.to_vec());
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.state().contents = None;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub struct SystemKeyStore {
    entry: keyring_core::Entry,
    service: String,
    user: String,
}

#[cfg(target_os = "macos")]
impl SystemKeyStore {
    pub fn new(service: &str, user: &str) -> Result<SystemKeyStore, KeyStoreError> {
        use keyring_core::api::CredentialStoreApi;
        let store = apple_native_keyring_store::keychain::Store::new().map_err(map_error)?;
        let entry = store.build(service, user, None).map_err(map_error)?;
        Ok(SystemKeyStore {
            entry,
            service: service.to_owned(),
            user: user.to_owned(),
        })
    }
}

#[cfg(target_os = "macos")]
impl KeyStore for SystemKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        match self.entry.get_secret() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_error(e)),
        }
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};
        SecKeychain::default_for_domain(SecPreferencesDomain::User)
            .and_then(|keychain| keychain.add_generic_password(&self.service, &self.user, bytes))
            .map_err(|e| match e.code() {
                ERR_SEC_DUPLICATE_ITEM => KeyStoreError::Exists,
                code => map_status(code),
            })
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};
        let map = |e: security_framework::base::Error| match e.code() {
            ERR_SEC_ITEM_NOT_FOUND => KeyStoreError::Changed,
            code => map_status(code),
        };
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        let keychain = SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(map)?;
        let (current, mut item) = keychain.find_generic_password(&self.service, &self.user).map_err(map)?;
        if *current != *expected {
            return Err(KeyStoreError::Changed);
        }
        item.set_password(bytes).map_err(map)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        match self.entry.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_error(e)),
        }
    }
}

#[cfg(windows)]
pub use windows::SystemKeyStore;

#[cfg(windows)]
mod windows {
    use super::{KeyStore, KeyStoreError, PoisonError, REPLACE};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };
    use zeroize::Zeroizing;

    pub struct SystemKeyStore {
        target: Vec<u16>,
        user: Vec<u16>,
    }

    impl SystemKeyStore {
        pub fn new(service: &str, user: &str) -> Result<Self, KeyStoreError> {
            if service.contains('\0') || user.contains('\0') {
                return Err(KeyStoreError::SystemUnavailable(ERROR_INVALID_PARAMETER as i32));
            }
            Ok(Self {
                target: format!("{service}/{user}").encode_utf16().chain([0]).collect(),
                user: user.encode_utf16().chain([0]).collect(),
            })
        }

        fn write(&self, expected: Option<&[u8]>, bytes: &[u8]) -> Result<(), KeyStoreError> {
            let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
            let current = self.load()?.map(Zeroizing::new);
            if current.as_deref().map(Vec::as_slice) != expected {
                return Err(if expected.is_some() { KeyStoreError::Changed } else { KeyStoreError::Exists });
            }
            if bytes.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
                return Err(KeyStoreError::SystemUnavailable(ERROR_INVALID_PARAMETER as i32));
            }
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: self.target.as_ptr().cast_mut(),
                UserName: self.user.as_ptr().cast_mut(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_ptr().cast_mut(),
                ..unsafe { std::mem::zeroed() }
            };
            if unsafe { CredWriteW(&credential, 0) } == 0 {
                return Err(KeyStoreError::SystemUnavailable(unsafe { GetLastError() } as i32));
            }
            Ok(())
        }
    }

    impl KeyStore for SystemKeyStore {
        fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
            let mut credential = null_mut();
            unsafe {
                if CredReadW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
                    return match GetLastError() {
                        ERROR_NOT_FOUND => Ok(None),
                        code => Err(KeyStoreError::SystemUnavailable(code as i32)),
                    };
                }
                let len = (*credential).CredentialBlobSize as usize;
                let bytes = if len == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts((*credential).CredentialBlob, len).to_vec()
                };
                CredFree(credential.cast());
                Ok(Some(bytes))
            }
        }

        fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
            self.write(None, bytes)
        }

        fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
            self.write(Some(expected), bytes)
        }

        fn delete(&self) -> Result<(), KeyStoreError> {
            let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
            if unsafe { CredDeleteW(self.target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                let code = unsafe { GetLastError() };
                if code != ERROR_NOT_FOUND {
                    return Err(KeyStoreError::SystemUnavailable(code as i32));
                }
            }
            Ok(())
        }
    }
}

static REPLACE: Mutex<()> = Mutex::new(());
#[cfg(target_os = "macos")]
const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;
#[cfg(target_os = "macos")]
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

pub fn status_code(code: i32) -> String {
    match status_name(std::env::consts::OS, code) {
        Some(name) => format!("{name} ({code})"),
        None => code.to_string(),
    }
}

fn status_name(os: &str, code: i32) -> Option<&'static str> {
    if os == "windows" {
        return Some(match code {
            5 => "ERROR_ACCESS_DENIED",
            8 => "ERROR_NOT_ENOUGH_MEMORY",
            87 => "ERROR_INVALID_PARAMETER",
            1004 => "ERROR_INVALID_FLAGS",
            1168 => "ERROR_NOT_FOUND",
            1312 => "ERROR_NO_SUCH_LOGON_SESSION",
            1783 => "RPC_X_BAD_STUB_DATA",
            2202 => "ERROR_BAD_USERNAME",
            _ => return None,
        });
    }
    Some(match code {
        -36 => "errSecIO",
        -50 => "errSecParam",
        -61 => "errSecWrPerm",
        -108 => "errSecAllocate",
        -128 => "errSecUserCanceled",
        -2070 => "errSecInternalComponent",
        -25243 => "errSecNoAccessForItem",
        -25244 => "errSecInvalidOwnerEdit",
        -25291 => "errSecNotAvailable",
        -25292 => "errSecReadOnly",
        -25293 => "errSecAuthFailed",
        -25294 => "errSecNoSuchKeychain",
        -25295 => "errSecInvalidKeychain",
        -25299 => "errSecDuplicateItem",
        -25300 => "errSecItemNotFound",
        -25304 => "errSecInvalidItemRef",
        -25307 => "errSecNoDefaultKeychain",
        -25308 => "errSecInteractionNotAllowed",
        -25315 => "errSecInteractionRequired",
        -25316 => "errSecDataNotAvailable",
        -25320 => "errSecInDarkWake",
        -26275 => "errSecDecode",
        -34018 => "errSecMissingEntitlement",
        _ => return None,
    })
}

#[cfg(target_os = "macos")]
fn map_status(code: i32) -> KeyStoreError {
    match code {
        -128 | -25293 => KeyStoreError::Rejected(status_code(code)),
        _ => KeyStoreError::SystemUnavailable(code),
    }
}

#[cfg(target_os = "macos")]
fn map_error(err: keyring_core::Error) -> KeyStoreError {
    use keyring_core::Error;
    let unavailable = |m: &str| KeyStoreError::Unavailable(m.to_owned());
    match err {
        Error::NoStorageAccess(e) | Error::PlatformFailure(e) => match e.downcast_ref::<security_framework::base::Error>() {
            Some(e) => map_status(e.code()),
            None => unavailable("platform failure"),
        },
        Error::TooLong(..) => unavailable("attribute exceeds platform length limit"),
        Error::Invalid(..) => unavailable("invalid entry parameter"),
        Error::NoEntry => unavailable("no matching entry"),
        Error::BadEncoding(_) => unavailable("item has bad encoding"),
        Error::BadDataFormat(..) => unavailable("item data is malformed"),
        Error::BadStoreFormat(_) => unavailable("store data is malformed"),
        Error::Ambiguous(_) => unavailable("entry matches multiple items"),
        Error::NoDefaultStore => unavailable("no credential store"),
        Error::NotSupportedByStore(_) => unavailable("operation not supported by store"),
        _ => unavailable("unknown keychain error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::kdf::RootKey;
    use crate::vault::password::TEST_PARAMS;
    use crate::vault::slots::SlotList;

    pub(super) fn sealed(password: &[u8]) -> Vec<u8> {
        let list = SlotList::new_password(uuid::Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), password, TEST_PARAMS).unwrap();
        list.encode().unwrap().to_vec()
    }

    pub(super) fn follows_the_contract(store: &dyn KeyStore) {
        let (first, second) = (sealed(b"first"), sealed(b"second"));
        assert_eq!(store.load(), Ok(None));
        assert_eq!(store.replace(&first, &second), Err(KeyStoreError::Changed));
        assert_eq!(store.load(), Ok(None));
        store.create(&first).unwrap();
        assert_eq!(store.create(&second), Err(KeyStoreError::Exists));
        assert_eq!(store.load().unwrap().as_ref(), Some(&first));
        assert_eq!(store.replace(&second, &first), Err(KeyStoreError::Changed));
        assert_eq!(store.load().unwrap().as_ref(), Some(&first));
        store.replace(&first, &second).unwrap();
        assert_eq!(store.load().unwrap().as_ref(), Some(&second));
        store.delete().unwrap();
        store.delete().unwrap();
        assert_eq!(store.load(), Ok(None));
        store.create(&first).unwrap();
        store.delete().unwrap();
    }

    #[test]
    fn memory_store_follows_the_keystore_contract() {
        follows_the_contract(&MemoryKeyStore::new());
    }

    #[test]
    fn status_names_per_platform() {
        for (os, code, expected) in [
            ("macos", -25300, Some("errSecItemNotFound")),
            ("windows", 5, Some("ERROR_ACCESS_DENIED")),
            ("windows", 8, Some("ERROR_NOT_ENOUGH_MEMORY")),
            ("windows", 87, Some("ERROR_INVALID_PARAMETER")),
            ("windows", 1004, Some("ERROR_INVALID_FLAGS")),
            ("windows", 1168, Some("ERROR_NOT_FOUND")),
            ("windows", 1312, Some("ERROR_NO_SUCH_LOGON_SESSION")),
            ("windows", 1783, Some("RPC_X_BAD_STUB_DATA")),
            ("windows", 2202, Some("ERROR_BAD_USERNAME")),
            ("windows", -25300, None),
            ("windows", 99999, None),
            ("macos", 1168, None),
        ] {
            assert_eq!(status_name(os, code), expected, "{os} {code}");
        }
        assert_eq!(status_code(99999), "99999");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keyring_system_errors_distinguish_denial_from_unavailability() {
        use apple_native_keyring_store::keychain::decode_error;
        use security_framework::base::Error;
        let mapped = |code| map_error(decode_error(Error::from_code(code)));
        for (code, expected) in [(-128, "errSecUserCanceled (-128)"), (-25293, "errSecAuthFailed (-25293)")] {
            assert_eq!(mapped(code), KeyStoreError::Rejected(expected.into()));
        }
        for (code, expected) in [
            (-25291, "errSecNotAvailable (-25291)"),
            (-25308, "errSecInteractionNotAllowed (-25308)"),
            (-34018, "errSecMissingEntitlement (-34018)"),
            (-99999, "-99999"),
        ] {
            assert_eq!(mapped(code), KeyStoreError::SystemUnavailable(code));
            assert_eq!(mapped(code).to_string(), format!("keychain unavailable: {expected}"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keyring_errors_map_to_fixed_strings() {
        use keyring_core::Error;
        let secret = b"secret-item-bytes".to_vec();
        let platform = || -> keyring_core::error::PlatformError { "secret-item-bytes".into() };
        for err in [
            Error::BadEncoding(secret.clone()),
            Error::BadDataFormat(secret, platform()),
            Error::PlatformFailure(platform()),
            Error::NoStorageAccess(platform()),
            Error::TooLong("secret-item-bytes".into(), 1),
            Error::Invalid("secret-item-bytes".into(), "secret-item-bytes".into()),
        ] {
            let mapped = map_error(err);
            assert!(matches!(mapped, KeyStoreError::Unavailable(_)));
            assert!(!mapped.to_string().contains("secret"), "{mapped}");
        }
    }
}
