use axum::{Json, extract::State};
use griddle_api::{
    RemoveSecretQuery, SaveSecretRequest, SecretProvider, SecretState, SecretStatus,
};
use griddle_schwab::{DpapiSecretFile, Secret};

use crate::{Body, Failure, Host, Params, Result};

const PROVIDERS: [SecretProvider; 5] = [
    SecretProvider::OpenAi,
    SecretProvider::Anthropic,
    SecretProvider::Xai,
    SecretProvider::Jev,
    SecretProvider::AlphaVantage,
];
const MAX_KEY_BYTES: usize = 4_096;

/// Each provider has a fixed file, so a save or removal never rewrites another key.
fn file(host: &Host, provider: SecretProvider) -> DpapiSecretFile {
    let name = match provider {
        SecretProvider::OpenAi => "openai.dpapi",
        SecretProvider::Anthropic => "anthropic.dpapi",
        SecretProvider::Xai => "xai.dpapi",
        SecretProvider::Jev => "jev.dpapi",
        SecretProvider::AlphaVantage => "alpha-vantage.dpapi",
    };
    DpapiSecretFile::at(host.0.integration_secrets.join(name))
}

/// Reports whether each key is usable from local storage. Provider validity is unchecked.
pub(crate) async fn list(State(host): State<Host>) -> Json<[SecretStatus; PROVIDERS.len()]> {
    Json(PROVIDERS.map(|provider| SecretStatus {
        provider,
        state: match file(&host, provider).load() {
            Ok(Some(key)) if !key.is_blank() => SecretState::Saved,
            Ok(None) => SecretState::Missing,
            Ok(Some(_)) | Err(_) => SecretState::Unreadable,
        },
    }))
}

/// Saves the exact supplied key. Validation and storage failures do not replace it.
pub(crate) async fn save(
    State(host): State<Host>,
    Body(request): Body<SaveSecretRequest>,
) -> Result<Json<SecretStatus>> {
    let value = request.value.expose();
    if value.trim().is_empty() || value.len() > MAX_KEY_BYTES || value.chars().any(char::is_control)
    {
        return Err(Failure::invalid(
            "Enter a single-line API key up to 4096 bytes",
        ));
    }
    if value.trim() != value {
        return Err(Failure::invalid(
            "Remove leading or trailing whitespace from the API key",
        ));
    }
    let provider = request.provider;
    file(&host, provider)
        .save(&Secret::from(value))
        .map_err(|_| Failure::internal())?;
    Ok(Json(SecretStatus {
        provider,
        state: SecretState::Saved,
    }))
}

/// Forgets only the selected key, even if it cannot be read or is already absent.
pub(crate) async fn remove(
    State(host): State<Host>,
    Params(RemoveSecretQuery { provider }): Params<RemoveSecretQuery>,
) -> Result<Json<SecretStatus>> {
    file(&host, provider)
        .remove()
        .map_err(|_| Failure::internal())?;
    Ok(Json(SecretStatus {
        provider,
        state: SecretState::Missing,
    }))
}
