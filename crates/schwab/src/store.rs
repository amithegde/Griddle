use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    Error,
    auth::{access_expiry, refresh_expiry},
};

/// Owned secret text. This copy is zeroed when dropped and `Debug` never prints
/// it. Copies made by HTTP, TLS and JSON libraries are outside this guarantee.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_blank(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCredentials {
    #[serde(alias = "clientId")]
    pub app_key: Secret,
    #[serde(alias = "clientSecret")]
    pub app_secret: Secret,
}

impl AppCredentials {
    pub fn new(app_key: impl Into<Secret>, app_secret: impl Into<Secret>) -> Result<Self, Error> {
        let app = Self {
            app_key: app_key.into(),
            app_secret: app_secret.into(),
        };
        app.validate()?;
        Ok(app)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.app_key.is_blank()
            || self.app_secret.is_blank()
            || self.app_key.expose().contains(':')
        {
            return Err(Error::InvalidInput("invalid app credentials"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenDictionary {
    #[serde(default)]
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    pub id_token: Option<Secret>,
    pub token_type: Option<String>,
    pub expires_in: Option<i64>,
    pub scope: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenGrant {
    #[serde(default, deserialize_with = "issuance")]
    pub access_token_issued: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "issuance")]
    pub refresh_token_issued: Option<DateTime<Utc>>,
    #[serde(
        default,
        deserialize_with = "issuance",
        skip_serializing_if = "Option::is_none"
    )]
    pub refresh_probe_after: Option<DateTime<Utc>>,
    pub token_dictionary: TokenDictionary,
}

impl TokenGrant {
    const UNRECOGNIZED: Error = Error::InvalidInput("the token JSON was not recognized");

    /// Parses token JSON supplied by the user. Errors never repeat the input.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let text = text.trim_start_matches('\u{feff}').trim();
        serde_json::from_str::<Self>(text)
            .map_err(|_| Self::UNRECOGNIZED)?
            .validated()
    }

    /// The text `parse` accepts, or None once neither token can be used.
    pub fn export(&self) -> Option<Secret> {
        let now = Utc::now();
        let lasts = |expiry: Option<DateTime<Utc>>| expiry.is_some_and(|expiry| expiry > now);
        if !lasts(access_expiry(self)) && !lasts(refresh_expiry(self)) {
            return None;
        }
        let grant = self.clone().validated().ok()?;
        serde_json::to_string(&grant).ok().map(Secret)
    }

    /// Reads one JSON object, so an interactive paste needs no end-of-file.
    pub fn read(mut input: impl BufRead) -> Result<Self, Error> {
        const LIMIT: u64 = 64 * 1024;
        if input
            .fill_buf()
            .map_err(|_| Self::UNRECOGNIZED)?
            .starts_with(b"\xef\xbb\xbf")
        {
            input.consume(3);
        }
        serde_json::Deserializer::from_reader(input.take(LIMIT))
            .into_iter::<Self>()
            .next()
            .and_then(Result::ok)
            .ok_or(Self::UNRECOGNIZED)?
            .validated()
    }

    fn validated(mut self) -> Result<Self, Error> {
        // A probe throttle belongs to the process that observed the rejection.
        self.refresh_probe_after = None;
        let tokens = &mut self.token_dictionary;
        if tokens.refresh_token.as_ref().is_some_and(Secret::is_blank) {
            tokens.refresh_token = None;
        }
        let printable = |token: &Secret| token.expose().bytes().all(|b| b.is_ascii_graphic());
        if (tokens.access_token.is_blank() && tokens.refresh_token.is_none())
            || !printable(&tokens.access_token)
            || !tokens.refresh_token.as_ref().is_none_or(printable)
        {
            return Err(Self::UNRECOGNIZED);
        }
        Ok(self)
    }
}

fn issuance<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?
        .as_str()
        .and_then(|time| time.parse().ok()))
}

/// Holding the returned guard serializes refresh and grant replacement across
/// every client using the same store.
pub trait GrantLock: Send {}

pub trait TokenStore: Send + Sync {
    fn try_lock(&self) -> Result<Option<Box<dyn GrantLock>>, Error>;
    fn load_grant(&self) -> Result<Option<TokenGrant>, Error>;
    fn save_grant(&self, grant: &TokenGrant) -> Result<(), Error>;
    fn load_app(&self) -> Result<Option<AppCredentials>, Error>;

    /// A revoked store no longer releases tokens, including cached ones.
    fn revoked(&self) -> bool {
        false
    }

    /// Stores shared by multiple processes can enforce one streamer owner.
    fn try_lock_stream(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        Ok(Some(Box::new(())))
    }
}

impl GrantLock for () {}

/// Where the app key and secret used for refresh come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AppSource {
    None,
    Entered,
    Saved,
    /// Saved credentials exist but cannot be decrypted or parsed.
    Unreadable,
}

/// The token grant, held only in process memory. App credentials entered by the
/// user take precedence over the saved ones.
#[derive(Default)]
pub struct MemoryStore {
    grant: Mutex<Option<TokenGrant>>,
    app: Mutex<Option<AppCredentials>>,
    saved: Option<DpapiStore>,
    locked: Arc<AtomicBool>,
    revoked: AtomicBool,
}

struct MemoryLock(Arc<AtomicBool>);

impl GrantLock for MemoryLock {}

impl Drop for MemoryLock {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl MemoryStore {
    pub fn new(
        grant: Option<TokenGrant>,
        app: Option<AppCredentials>,
        saved: Option<DpapiStore>,
    ) -> Self {
        Self {
            grant: Mutex::new(grant),
            app: Mutex::new(app),
            saved,
            ..Self::default()
        }
    }

    /// Drops the grant and refuses every later load or save, so work that was
    /// already running against this store cannot bring a token back.
    pub fn revoke(&self) {
        let mut grant = self.slot();
        self.revoked.store(true, Ordering::SeqCst);
        *grant = None;
    }

    /// Uses `app` from now on. A refusal of the earlier credentials no longer
    /// delays a refresh.
    pub fn set_app(&self, app: AppCredentials) {
        *self.entered() = Some(app);
        if let Some(grant) = self.slot().as_mut() {
            grant.refresh_probe_after = None;
        }
    }

    pub fn has_grant(&self) -> bool {
        self.slot().is_some()
    }

    /// Whether the sign-in behind the token has not ended, so that app
    /// credentials could renew its access.
    pub fn sign_in_lasts(&self) -> bool {
        self.slot()
            .as_ref()
            .and_then(refresh_expiry)
            .is_some_and(|expiry| expiry > Utc::now())
    }

    pub fn app_source(&self) -> AppSource {
        if self.entered().is_some() {
            return AppSource::Entered;
        }
        match self.saved.as_ref().map(DpapiStore::load_app) {
            Some(Ok(Some(_))) => AppSource::Saved,
            Some(Err(_)) => AppSource::Unreadable,
            _ => AppSource::None,
        }
    }

    fn entered(&self) -> MutexGuard<'_, Option<AppCredentials>> {
        self.app.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slot(&self) -> MutexGuard<'_, Option<TokenGrant>> {
        self.grant.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryStore {
    fn try_lock(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        let acquired = self
            .locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok();
        Ok(acquired.then(|| Box::new(MemoryLock(self.locked.clone())) as Box<dyn GrantLock>))
    }

    fn load_grant(&self) -> Result<Option<TokenGrant>, Error> {
        Ok(self.slot().clone())
    }

    fn save_grant(&self, grant: &TokenGrant) -> Result<(), Error> {
        let mut slot = self.slot();
        if self.revoked() {
            return Err(Error::AuthorizationRequired);
        }
        *slot = Some(grant.clone());
        Ok(())
    }

    fn load_app(&self) -> Result<Option<AppCredentials>, Error> {
        match (self.entered().clone(), &self.saved) {
            (Some(app), _) => Ok(Some(app)),
            // An unreadable file must not take the token down with it;
            // `app_source` reports it.
            (None, Some(saved)) => Ok(saved.load_app().unwrap_or(None)),
            (None, None) => Ok(None),
        }
    }

    fn revoked(&self) -> bool {
        self.revoked.load(Ordering::SeqCst)
    }

    fn try_lock_stream(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        match &self.saved {
            Some(saved) => saved.try_lock_stream(),
            None => Ok(Some(Box::new(()))),
        }
    }
}

/// The certificate the sign-in callback listener presents, in DER.
#[derive(Clone, Serialize, Deserialize)]
pub struct TlsIdentity {
    pub certificate: Vec<u8>,
    pub key: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

impl fmt::Debug for TlsIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsIdentity([redacted])")
    }
}

impl Drop for TlsIdentity {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

/// DPAPI storage for the app key and secret and the callback certificate. Token
/// grants are never written.
#[derive(Clone)]
pub struct DpapiStore {
    directory: PathBuf,
}

impl DpapiStore {
    pub fn for_current_user() -> Result<Self, Error> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or(Error::Store("LOCALAPPDATA missing"))?;
        Ok(Self::at(
            PathBuf::from(local).join("Griddle").join("secrets"),
        ))
    }

    pub fn at(directory: PathBuf) -> Self {
        Self { directory }
    }

    pub fn save_app(&self, app: &AppCredentials) -> Result<(), Error> {
        app.validate()?;
        self.save("schwab-app.dpapi", app)
    }

    pub fn load_app(&self) -> Result<Option<AppCredentials>, Error> {
        let app: Option<AppCredentials> = self.load("schwab-app.dpapi")?;
        if let Some(app) = &app {
            app.validate()
                .map_err(|_| Error::Store("invalid encrypted app credentials"))?;
        }
        Ok(app)
    }

    /// Whether app credentials are saved, readable or not.
    pub fn has_app(&self) -> bool {
        self.directory.join("schwab-app.dpapi").exists()
    }

    pub fn forget_app(&self) -> Result<(), Error> {
        match fs::remove_file(self.directory.join("schwab-app.dpapi")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::Store("could not remove encrypted file"))
            }
            _ => Ok(()),
        }
    }

    pub fn save_tls_identity(&self, identity: &TlsIdentity) -> Result<(), Error> {
        self.save("callback-tls.dpapi", identity)
    }

    pub fn load_tls_identity(&self) -> Result<Option<TlsIdentity>, Error> {
        self.load("callback-tls.dpapi")
    }

    /// One streamer owner across processes.
    pub fn try_lock_stream(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        self.try_named_lock("schwab-stream.lock")
    }

    fn load<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Error> {
        let encrypted = match fs::read(self.directory.join(name)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Store("could not read encrypted file")),
        };
        let plaintext = Zeroizing::new(protect(&encrypted, false)?);
        let plaintext = plaintext
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&plaintext);
        serde_json::from_slice(plaintext)
            .map(Some)
            .map_err(|_| Error::Store("invalid encrypted JSON payload"))
    }

    fn save(&self, name: &str, data: &impl Serialize) -> Result<(), Error> {
        let plaintext = Zeroizing::new(
            serde_json::to_vec(data).map_err(|_| Error::Store("could not encode JSON"))?,
        );
        let encrypted = protect(&plaintext, true)?;
        fs::create_dir_all(&self.directory)
            .map_err(|_| Error::Store("could not create store directory"))?;
        let temporary = self
            .directory
            .join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)
                .map_err(|_| Error::Store("could not create encrypted temporary file"))?;
            file.write_all(&encrypted)
                .and_then(|()| file.sync_all())
                .map_err(|_| Error::Store("could not write encrypted temporary file"))?;
            drop(file);
            replace(&temporary, &self.directory.join(name))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
    fn try_named_lock(&self, name: &str) -> Result<Option<Box<dyn GrantLock>>, Error> {
        fs::create_dir_all(&self.directory)
            .map_err(|_| Error::Store("could not create store directory"))?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.directory.join(name))
            .map_err(|_| Error::Store("could not open store lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Box::new(lock))),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(_)) => Err(Error::Store("could not acquire store lock")),
        }
    }
}

impl GrantLock for File {}

#[cfg(windows)]
fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, Error> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes
            .len()
            .try_into()
            .map_err(|_| Error::Store("DPAPI input too large"))?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI reads input and allocates the output with LocalAlloc on success.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pbData.is_null() {
        return Err(Error::Store("DPAPI operation failed"));
    }
    // The allocation belongs to this call and remains valid until LocalFree.
    unsafe {
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        std::ptr::write_bytes(output.pbData, 0, output.cbData as usize);
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(windows)]
fn replace(from: &Path, to: &Path) -> Result<(), Error> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let from = wide(from);
    let to = wide(to);
    // Both UTF-16 paths are NUL-terminated and live for the entire call.
    let ok = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(Error::Store("could not replace encrypted file"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Result<Vec<u8>, Error> {
    Err(Error::Store("DPAPI requires Windows"))
}

#[cfg(not(windows))]
fn replace(_: &Path, _: &Path) -> Result<(), Error> {
    Err(Error::Store("DPAPI requires Windows"))
}
