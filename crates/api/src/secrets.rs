use serde::{Deserialize, Serialize};

use crate::SecretText;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SecretProvider {
    OpenAi,
    Anthropic,
    Xai,
    Jev,
    AlphaVantage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SaveSecretRequest {
    pub provider: SecretProvider,
    pub value: SecretText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct RemoveSecretQuery {
    pub provider: SecretProvider,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum SecretState {
    Missing,
    Saved,
    Unreadable,
}

/// The management API exposes presence and readability only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SecretStatus {
    pub provider: SecretProvider,
    pub state: SecretState,
}
