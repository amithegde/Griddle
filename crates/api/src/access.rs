//! Browser login, Schwab sign-in and pasted-token messages.
use std::fmt;

use crate::UnixMillis;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// The callback to register on the Schwab app unless the user chooses another.
pub const DEFAULT_CALLBACK_URL: &str = "https://127.0.0.1:8182";

/// A secret in transit. Debug output is redacted and the buffer is cleared on drop;
/// copies made by the transport or the serializer are not.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SecretText(String);

impl SecretText {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for SecretText {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[redacted]")
    }
}

impl Drop for SecretText {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SessionRequest {
    /// Single-use login code from the URL fragment.
    pub code: SecretText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SessionResponse {
    pub session_token: SecretText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LoginCodeResponse {
    pub code: SecretText,
    pub expires_at: UnixMillis,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SetTokenRequest {
    /// The token JSON text as pasted.
    pub token: SecretText,
    /// Enables refresh. Give both or neither.
    pub app_key: Option<SecretText>,
    pub app_secret: Option<SecretText>,
    /// Save the connection and app credentials on this computer after Schwab accepts them.
    #[serde(default)]
    pub remember: bool,
}

/// The connected token, for the user to move to another host. The only response
/// that carries one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ExportTokenResponse {
    /// The token JSON text that `SetTokenRequest` takes.
    pub token: SecretText,
}

/// Starts a sign-in on Schwab's page. Any earlier attempt is cancelled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SignInRequest {
    /// Give both, or neither to use the ones the host holds or has saved.
    pub app_key: Option<SecretText>,
    pub app_secret: Option<SecretText>,
    /// Save the connection and app credentials once Schwab has accepted them.
    #[serde(default)]
    pub remember: bool,
    /// Exactly as registered on the Schwab app: loopback https, no trailing slash.
    pub callback_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SignInResponse {
    /// Schwab's authorization page. It carries the app key.
    pub authorize_url: SecretText,
    pub expires_at: UnixMillis,
}

/// Completes a pending sign-in with the address Schwab redirected to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SignInRedirectRequest {
    pub redirect_url: SecretText,
}

/// Adds the app key and secret to the connected token and renews it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AddAppRequest {
    pub app_key: SecretText,
    pub app_secret: SecretText,
    #[serde(default)]
    pub remember: bool,
}

/// Whether the host refreshes the access token ahead of its expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AutoRefreshRequest {
    pub enabled: bool,
}

/// The connected Schwab token. Carries no token material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct TokenStatus {
    /// Changes whenever a token is set or removed.
    pub connection_id: String,
    /// A Schwab token is held in host memory.
    pub connected: bool,
    pub access_issued_at: Option<UnixMillis>,
    pub access_expires_at: Option<UnixMillis>,
    pub refresh_issued_at: Option<UnixMillis>,
    pub refresh_expires_at: Option<UnixMillis>,
    /// When broker access ends; None when there is no usable token.
    pub valid_until: Option<UnixMillis>,
    /// When to start warning about `valid_until`.
    pub warn_at: Option<UnixMillis>,
    /// The access token can be refreshed automatically.
    pub refresh_available: bool,
    pub app_credentials: AppCredentialsSource,
    /// App credentials are saved on this computer.
    pub saved_credentials: bool,
    /// The current grant was saved in the user's encrypted store.
    #[serde(default)]
    pub saved_session: bool,
    /// A saved token could not be deleted. Retry before restarting.
    #[serde(default)]
    pub saved_session_cleanup_pending: bool,
    pub last_refresh: Option<RefreshAttempt>,
    /// A pending sign-in expires at this time.
    pub sign_in_expires_at: Option<UnixMillis>,
    /// Why the last sign-in did not connect.
    pub sign_in_error: Option<String>,
    /// The host refreshes the access token before it expires, when it can.
    /// The user's setting, whatever token is connected.
    pub auto_refresh: bool,
    /// How often that refresh runs.
    pub auto_refresh_seconds: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum AppCredentialsSource {
    None,
    Entered,
    Saved,
    /// Credentials are saved but cannot be read; they are not used.
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RefreshAttempt {
    pub at: UnixMillis,
    pub outcome: RefreshOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum RefreshOutcome {
    Succeeded,
    Rejected,
    AuthorizationRequired,
    Failed,
}
/// A linked Schwab account. The ID is the broker's routing hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SchwabAccount {
    pub id: String,
    pub last_four: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SchwabAccounts {
    pub accounts: Vec<SchwabAccount>,
    /// Effective account, including automatic selection for a sole account.
    pub default_id: Option<String>,
    pub locked: bool,
    /// The first linked account is in use because there is no saved or pinned choice.
    #[serde(default)]
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SelectSchwabAccount {
    pub account_id: String,
}
