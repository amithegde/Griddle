//! Griddle v1 HTTP polling contract. Every route requires the configured
//! loopback Host authority. Every route except `SESSION` also requires an
//! Authorization bearer: the per-install API token or a browser session token.
//! `LOGIN_CODE` accepts only the API token.
mod access;
mod batches;
mod jobs;
mod market;
mod orders;
mod payoff;
mod secrets;
mod telemetry;
mod trades;
#[cfg(test)]
mod typescript;

pub use access::*;
pub use batches::*;
pub use jobs::*;
pub use market::*;
pub use orders::*;
pub use payoff::*;
pub use secrets::*;
use serde::{Deserialize, Serialize};
pub use telemetry::*;
pub use trades::*;

pub const DEFAULT_HOST_ADDR: &str = "127.0.0.1:17345";
/// Relative to LOCALAPPDATA.
pub const API_TOKEN_FILE: &str = r"Griddle\api-token";
pub const PRICE_SCALE: i64 = 10_000;
/// Integer units of 1/10,000 of a point.
pub type Price = i64;
pub type MoneyCents = i64;
pub type UnixMillis = i64;

pub mod routes {
    pub const HEALTH: &str = "/v1/health"; // GET
    pub const EXPIRATIONS: &str = "/v1/expirations"; // GET
    pub const OPTION_CHAIN: &str = "/v1/chain"; // GET
    pub const QUOTES: &str = "/v1/quotes"; // GET
    pub const ANALYZE: &str = "/v1/analyze"; // POST
    // New clients use these routes so legacy hosts cannot silently ignore the trade intent.
    pub const ORDER_PREVIEW: &str = "/v1/trades/preview"; // POST
    pub const ORDER_SUBMIT: &str = "/v1/trades/submit"; // POST
    pub const ANALYZE_BATCH: &str = "/v1/trades/batch/analyze"; // POST
    pub const BATCH_PREVIEW: &str = "/v1/trades/batch/preview"; // POST
    pub const BATCH_SUBMIT: &str = "/v1/trades/batch/submit"; // POST
    pub const OPEN_ORDERS: &str = "/v1/orders/open"; // GET
    pub const ORDER_HISTORY: &str = "/v1/orders/history"; // GET
    pub const CANCEL_ORDER: &str = "/v1/orders/cancel"; // POST
    pub const IMPORT_ORDERS: &str = "/v1/orders/import"; // POST
    pub const STRATEGIES: &str = "/v1/strategies"; // GET, POST
    pub const STRATEGY_ACCOUNT: &str = "/v1/strategies/account"; // POST
    pub const TRACKED_POSITIONS: &str = "/v1/tracked-positions"; // GET, POST
    pub const ANALYZE_POSITION: &str = "/v1/tracked-positions/analyze"; // POST
    pub const ROLL_POSITION: &str = "/v1/tracked-positions/roll"; // POST
    pub const POSITION_PRICE_HISTORY: &str = "/v1/tracked-positions/prices"; // GET
    pub const ASSIGN_ORDER: &str = "/v1/tracked-positions/assign"; // POST
    pub const POSITION_STRATEGY: &str = "/v1/tracked-positions/strategy"; // POST
    pub const POSITIONS: &str = "/v1/positions"; // GET
    pub const STRATEGY_GROUPS: &str = "/v1/strategy-groups"; // GET, POST
    pub const RENAME_STRATEGY_GROUP: &str = "/v1/strategy-groups/rename"; // POST
    pub const UNGROUP_STRATEGY: &str = "/v1/strategy-groups/ungroup"; // POST
    pub const TOKEN: &str = "/v1/token"; // GET, POST, DELETE
    pub const TOKEN_APP: &str = "/v1/token/app"; // POST
    pub const TOKEN_EXPORT: &str = "/v1/token/export"; // POST
    pub const TOKEN_AUTO_REFRESH: &str = "/v1/token/auto-refresh"; // POST
    pub const SIGN_IN: &str = "/v1/schwab/sign-in"; // POST
    pub const SIGN_IN_REDIRECT: &str = "/v1/schwab/sign-in/redirect"; // POST
    pub const SCHWAB_CREDENTIALS: &str = "/v1/schwab/credentials"; // DELETE
    pub const SCHWAB_ACCOUNTS: &str = "/v1/schwab/accounts"; // GET, POST
    pub const SECRETS: &str = "/v1/secrets"; // GET, POST, DELETE
    pub const JOBS: &str = "/v1/jobs"; // GET
    pub const JOB_HISTORY: &str = "/v1/jobs/history"; // GET
    pub const JOB_SCHEDULE: &str = "/v1/jobs/schedule"; // POST
    pub const RUN_JOB: &str = "/v1/jobs/run"; // POST
    pub const RENAME_JOB: &str = "/v1/jobs/rename"; // POST
    pub const SESSION: &str = "/v1/session"; // POST
    pub const LOGIN_CODE: &str = "/v1/login-code"; // POST
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub auth: AuthStatus,
    pub stream: StreamStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub state: AuthState,
    pub access_token_expires_at: Option<UnixMillis>,
    pub refresh_token_expires_at: Option<UnixMillis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum AuthState {
    Authorized,
    AuthorizationRequired,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct StreamStatus {
    pub state: StreamState,
    pub last_quote_at: Option<UnixMillis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum StreamState {
    Idle,
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    InvalidHost,
    Unauthorized,
    InvalidRequest,
    NotFound,
    Conflict,
    PreviewExpired,
    /// The preview no longer applies and nothing was sent.
    PreviewStale,
    BrokerAuthRequired,
    BrokerUnavailable,
    RateLimited,
    Internal,
}
