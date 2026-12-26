//! Everything obtained with one pasted token. Replacing or removing the token
//! replaces the whole session, so nothing read with the old one survives and a
//! refresh still in flight can only reach a store that has been revoked.
use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use axum::{Json, extract::State};
use griddle_api as api;
use griddle_schwab::{
    AccountNumber, AppCredentials, AppSource, ClientConfig, DpapiStore, Error, MemoryStore,
    Position, RefreshOutcome, SchwabClient, TokenGrant, TokenStore,
};
use uuid::Uuid;

use crate::{
    Body, Failure, Host, Result,
    jobs::{self, Log, Report, eastern},
    market, sign_in, strip,
};

const ACCESS_WARNING_MS: i64 = 5 * 60 * 1_000;
const REFRESH_WARNING_MS: i64 = 24 * 60 * 60 * 1_000;
const STREAM_SHUTDOWN: Duration = Duration::from_secs(5);
/// The stored setting for refreshing the access token before it is needed.
pub(crate) const AUTO_REFRESH: &str = "autoRefresh";

pub(crate) type PollingCache<T> = tokio::sync::Mutex<Option<(tokio::time::Instant, T)>>;

pub(crate) struct Session {
    /// Previews and the browser are bound to this value.
    pub id: String,
    pub broker: SchwabClient,
    pub store: Arc<MemoryStore>,
    renewing: tokio::sync::Mutex<()>,
    pub market: Mutex<market::StreamCache>,
    pub rest_quotes: tokio::sync::Mutex<market::RestQuotes>,
    account_cache: PollingCache<Vec<AccountNumber>>,
    pub positions_cache: PollingCache<(String, Vec<Position>)>,
    pub chains: strip::Chains,
}

impl Session {
    pub fn new(config: ClientConfig, store: MemoryStore) -> std::result::Result<Arc<Self>, Error> {
        let store = Arc::new(store);
        Ok(Arc::new(Self {
            id: Uuid::new_v4().to_string(),
            broker: SchwabClient::with_config(store.clone(), config)?,
            store,
            renewing: Default::default(),
            market: Default::default(),
            rest_quotes: Default::default(),
            account_cache: Default::default(),
            positions_cache: Default::default(),
            chains: Default::default(),
        }))
    }

    /// Lists the accounts authorized by this token without carrying them across sign-ins.
    pub(crate) async fn accounts(&self, fresh: bool) -> Result<Vec<AccountNumber>> {
        let mut cache = self.account_cache.lock().await;
        if !fresh
            && let Some((read, accounts)) = &*cache
            && read.elapsed() < Duration::from_secs(60)
        {
            return Ok(accounts.clone());
        }
        let accounts = self.broker.account_numbers().await?;
        *cache = Some((tokio::time::Instant::now(), accounts.clone()));
        Ok(accounts)
    }

    /// What the access token cannot be renewed without, if anything.
    pub fn renewal_need(&self) -> Option<api::JobNeed> {
        if !self.store.has_grant() {
            return Some(api::JobNeed::Connection);
        }
        // First, because the app key and secret alone would not renew it.
        if !self.store.sign_in_lasts() {
            return Some(api::JobNeed::SignIn);
        }
        matches!(
            self.store.app_source(),
            AppSource::None | AppSource::Unreadable
        )
        .then_some(api::JobNeed::AppCredentials)
    }

    /// Without what the host knows beyond this session.
    async fn token_status(&self) -> Result<api::TokenStatus> {
        let auth = self.broker.auth_status().await?;
        let access_expires_at = auth.access_expires_at.map(|date| date.timestamp_millis());
        let refresh_expires_at = auth.refresh_expires_at.map(|date| date.timestamp_millis());
        let last_refresh = auth.last_refresh.map(|last| api::RefreshAttempt {
            at: last.at.timestamp_millis(),
            outcome: match last.outcome {
                RefreshOutcome::Succeeded => api::RefreshOutcome::Succeeded,
                RefreshOutcome::Rejected => api::RefreshOutcome::Rejected,
                RefreshOutcome::AuthorizationRequired => api::RefreshOutcome::AuthorizationRequired,
                RefreshOutcome::Failed => api::RefreshOutcome::Failed,
            },
        });
        let refused = !auth.access_usable
            && last_refresh.is_some_and(|last| {
                matches!(
                    last.outcome,
                    api::RefreshOutcome::Rejected | api::RefreshOutcome::AuthorizationRequired
                )
            });
        let (valid_until, warning) = if !auth.connected || refused {
            (None, 0)
        } else if auth.refresh_available {
            (refresh_expires_at, REFRESH_WARNING_MS)
        } else {
            (
                access_expires_at.filter(|_| auth.access_usable),
                ACCESS_WARNING_MS,
            )
        };
        Ok(api::TokenStatus {
            connection_id: self.id.clone(),
            connected: auth.connected,
            access_issued_at: auth.access_issued_at.map(|date| date.timestamp_millis()),
            access_expires_at,
            refresh_issued_at: auth.refresh_issued_at.map(|date| date.timestamp_millis()),
            refresh_expires_at,
            valid_until,
            warn_at: valid_until.map(|end| end - warning),
            refresh_available: auth.refresh_available,
            app_credentials: match self.store.app_source() {
                AppSource::None => api::AppCredentialsSource::None,
                AppSource::Entered => api::AppCredentialsSource::Entered,
                AppSource::Saved => api::AppCredentialsSource::Saved,
                AppSource::Unreadable => api::AppCredentialsSource::Unreadable,
            },
            saved_credentials: false,
            saved_session: self.store.remembered().0,
            saved_session_cleanup_pending: false,
            last_refresh,
            sign_in_expires_at: None,
            sign_in_error: None,
            auto_refresh: false,
            auto_refresh_seconds: 0,
        })
    }

    /// Releases no more tokens and stops the streamer.
    pub async fn retire(&self) {
        self.store.revoke();
        let stream = self
            .market
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retire();
        if let Some(stream) = stream {
            let _ = tokio::time::timeout(STREAM_SHUTDOWN, stream.shutdown()).await;
        }
    }
}

impl Host {
    /// The current session. A request reads it once and stays with it.
    pub(crate) fn session(&self) -> Arc<Session> {
        self.0
            .session
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Holds a token in memory and discards everything read with the previous one.
    pub async fn connect(
        &self,
        grant: TokenGrant,
        app: Option<AppCredentials>,
    ) -> std::result::Result<(), Error> {
        self.install(Some(grant), app, false).await
    }

    /// Forgets the token.
    pub async fn disconnect(&self) -> std::result::Result<(), Error> {
        self.install(None, None, false).await
    }

    async fn install(
        &self,
        grant: Option<TokenGrant>,
        app: Option<AppCredentials>,
        remember: bool,
    ) -> std::result::Result<(), Error> {
        let (generation, forgotten) = {
            let sign_ins = self.sign_ins();
            (sign_ins.generation, sign_ins.forgotten)
        };
        let connected = grant.is_some();
        let next = Session::new(
            self.0.config.clone(),
            MemoryStore::new(grant, app, self.0.saved.clone()),
        )?;
        let saved_app = if remember {
            if self.0.saved.is_none() {
                return Err(Error::InvalidInput(
                    "This computer cannot save a Schwab connection",
                ));
            }
            let app = next.store.load_app()?.ok_or(Error::InvalidInput(
                "Enter the Schwab app key and secret to remember this connection",
            ))?;
            // Pasted grants and credentials are saved only after Schwab accepts them together.
            next.broker.renew(&app).await?;
            Some(app)
        } else {
            None
        };
        let id = next.id.clone();
        let previous = {
            let mut sign_ins = self.sign_ins();
            if remember && sign_ins.generation != generation {
                return Err(Error::InvalidInput(
                    "The Schwab connection changed during import",
                ));
            }
            let save = saved_app
                .as_ref()
                .filter(|_| sign_ins.forgotten == forgotten);
            self.replace_session(&mut sign_ins, next, save)
        };
        if connected {
            tracing::info!(
                name: "token.connected",
                { "griddle.connection.id" = id.as_str() },
                "A Schwab token was connected"
            );
        } else {
            tracing::info!(
                name: "token.removed",
                { "griddle.connection.id" = id.as_str() },
                "The Schwab token was removed"
            );
        }
        previous.retire().await;
        Ok(())
    }

    /// Returns the previous session, for the caller to retire.
    pub(crate) fn swap_session(&self, next: Arc<Session>) -> Arc<Session> {
        let previous = std::mem::replace(
            &mut *self
                .0
                .session
                .write()
                .unwrap_or_else(PoisonError::into_inner),
            next,
        );
        self.refresh_soon();
        self.capture_connection_changed();
        previous
    }

    /// One run of the token refresh job. A scheduled run leaves a token
    /// that outlasts the next one; a manual run does not, and is otherwise bound
    /// by the same rules.
    pub(crate) async fn refresh_token(&self, trigger: api::JobTrigger, log: &Log) -> Report {
        const UNREADABLE: &str = "The token status could not be read";
        let scheduled = trigger == api::JobTrigger::Scheduled;
        if scheduled && !self.0.db.flag(AUTO_REFRESH).unwrap_or(false) {
            return Report::skipped("Automatic refresh is off");
        }
        let session = self.session();
        let Ok(before) = session.broker.auth_status().await else {
            log.error(UNREADABLE);
            return Report::failed(UNREADABLE);
        };
        if !before.connected {
            return Report::skipped("Not connected to Schwab");
        }
        if !before.app_credentials_present {
            return Report::skipped("No app key and secret to renew with");
        }
        let margin = if scheduled {
            let Ok(margin) = self.refresh_margin() else {
                const SETTINGS: &str = "The schedule could not be read";
                log.error(SETTINGS);
                return Report::failed(SETTINGS);
            };
            margin
        } else {
            Duration::MAX
        };
        let asked_at = chrono::Utc::now();
        // Asks Schwab only when due, and not while a refusal is throttled.
        let result = session.broker.refresh_ahead(margin).await;
        if self.session().id != session.id {
            return Report::skipped("The Schwab token was replaced or removed during the run");
        }
        let Ok(after) = session.broker.auth_status().await else {
            log.error(UNREADABLE);
            return Report::failed(UNREADABLE);
        };
        let expiry = after.access_expires_at;
        if let Some(expiry) = expiry {
            log.note(format!("The access token expires {}", eastern(expiry)));
        }
        let asked = after.last_refresh.filter(|last| {
            before
                .last_refresh
                .is_none_or(|before| before.at != last.at)
        });
        let failed = |summary: &str, step: String| {
            log.error(step);
            Report::failed(summary)
        };
        match (asked.map(|last| last.outcome), result) {
            (Some(RefreshOutcome::Succeeded), _) if expiry > before.access_expires_at => {
                log.note("Schwab renewed the access token");
                Report::succeeded(format!(
                    "Renewed; expires {}",
                    expiry.map_or_else(String::new, eastern)
                ))
            }
            (Some(RefreshOutcome::Succeeded), _) => failed(
                "No later expiry from Schwab",
                "Schwab answered without a later expiry; the token was kept".into(),
            ),
            (Some(RefreshOutcome::Rejected), _) => failed(
                "Schwab refused the refresh",
                "Schwab refused the refresh and is not asked again for a few minutes".into(),
            ),
            (Some(RefreshOutcome::AuthorizationRequired), _) => failed(
                "Sign-in needed",
                "Schwab ended the sign-in; connect with Schwab again".into(),
            ),
            (Some(RefreshOutcome::Failed), result) => failed(
                "No usable answer from Schwab",
                format!(
                    "No usable answer from Schwab: {}",
                    result.err().map_or_else(
                        || "the reply was incomplete".into(),
                        |error| jobs::reason(&error)
                    )
                ),
            ),
            (None, Err(Error::AuthorizationRequired)) => failed(
                "Sign-in needed",
                "The access token cannot be renewed; connect with Schwab again".into(),
            ),
            (None, Err(error)) => failed(
                "The token was not renewed",
                format!("Not renewed: {}", jobs::reason(&error)),
            ),
            (None, Ok(())) if !after.refresh_available => {
                Report::skipped("The connected token cannot be refreshed")
            }
            (None, Ok(())) => match expiry {
                Some(expiry)
                    if after.access_usable
                        && (expiry - asked_at)
                            .to_std()
                            .is_ok_and(|left| left >= margin) =>
                {
                    Report::skipped(format!("Not needed yet; expires {}", eastern(expiry)))
                }
                _ => Report::skipped(
                    "Waiting after a refresh that was refused or brought no later expiry",
                )
                .unfinished(),
            },
        }
    }
}

pub(crate) async fn status(State(host): State<Host>) -> Result<Json<api::TokenStatus>> {
    let session = host.session();
    let mut status = session.token_status().await?;
    status.saved_credentials = host.0.saved.as_ref().is_some_and(DpapiStore::has_app);
    let (expires_at, error, cleanup_pending) = host.sign_in_status();
    status.saved_session_cleanup_pending = cleanup_pending;
    status.saved_session &= !cleanup_pending;
    status.sign_in_expires_at = expires_at;
    status.sign_in_error = error
        .or_else(|| session.store.remembered().1.then_some(sign_in::SAVE_FAILED))
        .map(str::to_owned);
    status.auto_refresh = host.0.db.flag(AUTO_REFRESH)?;
    status.auto_refresh_seconds = host.refresh_seconds()?;
    Ok(Json(status))
}

pub(crate) async fn set_auto_refresh(
    State(host): State<Host>,
    Body(request): Body<api::AutoRefreshRequest>,
) -> Result<Json<api::TokenStatus>> {
    host.0
        .db
        .save_settings(&[(AUTO_REFRESH, request.enabled.into())])?;
    host.refresh_soon();
    status(State(host)).await
}

/// `Body` answers a malformed request without repeating any of it.
pub(crate) async fn set(
    State(host): State<Host>,
    Body(request): Body<api::SetTokenRequest>,
) -> Result<Json<api::TokenStatus>> {
    let grant = TokenGrant::parse(request.token.expose())
        .map_err(|_| Failure::invalid("The token JSON was not recognized"))?;
    let app = sign_in::entered_app(&request.app_key, &request.app_secret)?;
    host.install(Some(grant), app, request.remember)
        .await
        .map_err(renewal_failure)?;
    status(State(host)).await
}

/// The one response that carries the token, and only when the user asks for it.
/// App credentials are never part of it.
pub(crate) async fn export(State(host): State<Host>) -> Result<Json<api::ExportTokenResponse>> {
    let token = host
        .session()
        .store
        .load_grant()?
        .and_then(|grant| grant.export())
        .ok_or(Failure::missing(
            "There is no usable Schwab token to export. Connect with Schwab again.",
        ))?;
    Ok(Json(api::ExportTokenResponse {
        token: token.expose().to_owned().into(),
    }))
}

/// Keeps the connected token, adds the app credentials and renews it.
pub(crate) async fn add_app(
    State(host): State<Host>,
    Body(request): Body<api::AddAppRequest>,
) -> Result<Json<api::TokenStatus>> {
    let app = AppCredentials::new(request.app_key.expose(), request.app_secret.expose())
        .map_err(|_| Failure::invalid("Invalid app key or secret"))?;
    let session = host.session();
    if !session.store.has_grant() {
        return Err(Failure::conflict("Paste a token first"));
    }
    let forgotten = host.sign_ins().forgotten;
    let _renewing = session.renewing.lock().await;
    session.broker.renew(&app).await.map_err(renewal_failure)?;
    {
        let mut sign_ins = host.sign_ins();
        if host.session().id != session.id {
            return Err(Failure::conflict(
                "The Schwab connection changed during renewal",
            ));
        }
        if sign_ins.forgotten == forgotten {
            if request.remember {
                if sign_ins.remember(&session, &app) {
                    host.record_session_cleanup(&mut sign_ins, false);
                }
            } else {
                let cleanup_pending = session.store.forget_session().is_err();
                host.record_session_cleanup(&mut sign_ins, cleanup_pending);
            }
        }
        session.store.set_app(app);
    }
    host.refresh_soon();
    status(State(host)).await
}

fn renewal_failure(error: Error) -> Failure {
    match error {
        Error::AuthorizationRequired => {
            Failure::invalid("The Schwab sign-in has ended. Connect with Schwab again.")
        }
        Error::RefreshRejected => Failure::invalid("Schwab refused the app key and secret"),
        Error::InvalidInput(message) => Failure::invalid(message),
        other => other.into(),
    }
}

pub(crate) async fn delete(State(host): State<Host>) -> Result<Json<api::TokenStatus>> {
    host.disconnect().await?;
    status(State(host)).await
}
