//! Async Schwab transport. The caller owns order intent persistence and reconciliation.
//! Diagnostics should use application log targets. Wire traces from transport
//! dependencies can contain authorization material.

mod auth;
mod rest;
mod store;
mod stream;
mod types;

pub use auth::{AuthStatus, Authorization, LastRefresh, RefreshOutcome};
pub use rest::{ClientConfig, SchwabClient};
pub use store::{
    AppCredentials, AppSource, DpapiSecretFile, DpapiStore, GrantLock, MemoryStore, Secret,
    TlsIdentity, TokenDictionary, TokenGrant, TokenStore,
};
pub use stream::{
    Feed, MarketActivity, StreamEvent, StreamHandle, StreamQuote, StreamService, Subscription,
    normalized_stream_key,
};
pub use types::*;
