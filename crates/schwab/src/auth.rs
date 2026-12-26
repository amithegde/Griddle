use std::{
    sync::{Arc, PoisonError},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::{Method, Response, StatusCode};
use serde::{Deserialize, Deserializer};
use tokio::{
    sync::Mutex,
    time::{Instant, sleep, timeout},
};
use url::Url;
use zeroize::Zeroizing;

use crate::{
    AppCredentials, Error, GrantLock, Secret, TokenDictionary, TokenGrant, TokenStore,
    rest::{Outcome, answered, traced},
};

pub(crate) const ERROR_LIMIT: usize = 16 * 1024;
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const NO_ACCESS: Error = Error::Malformed("missing access token");
/// An access token this close to expiry is refreshed before it is used.
const ON_DEMAND_MARGIN: TimeDelta = TimeDelta::seconds(61);
/// How long to leave Schwab alone after a refresh that gained nothing.
const THROTTLE: TimeDelta = TimeDelta::minutes(5);

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub connected: bool,
    pub access_issued_at: Option<DateTime<Utc>>,
    pub access_expires_at: Option<DateTime<Utc>>,
    pub refresh_issued_at: Option<DateTime<Utc>>,
    pub refresh_expires_at: Option<DateTime<Utc>>,
    /// The access token has not expired and Schwab has not rejected it.
    pub access_usable: bool,
    /// App credentials and an unexpired refresh grant are both present.
    pub refresh_available: bool,
    pub app_credentials_present: bool,
    pub authorization_required: bool,
    pub last_refresh: Option<LastRefresh>,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct LastRefresh {
    pub at: DateTime<Utc>,
    pub outcome: RefreshOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RefreshOutcome {
    Succeeded,
    /// Schwab refused the request without revoking the grant.
    Rejected,
    /// The refresh grant is no longer valid.
    AuthorizationRequired,
    /// No usable answer: transport failure, timeout or server error.
    Failed,
}

pub struct Authorization {
    url: Url,
    oauth_base: Url,
    /// The callback exactly as registered; Schwab compares the whole string.
    redirect: String,
    state: String,
    app: AppCredentials,
    expires: Instant,
}

impl Authorization {
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Whether `callback` is this attempt's redirect, without using the attempt.
    /// `AuthorizationRequired` means it is, and Schwab refused the sign-in.
    pub fn check_callback(&self, callback: &str) -> Result<(), Error> {
        self.code(callback).map(drop)
    }

    /// The authorization code, decoded once. A different `state` is refused; an
    /// absent one is accepted, as Schwab may not echo it.
    fn code(&self, callback: &str) -> Result<Secret, Error> {
        const MISMATCH: Error =
            Error::InvalidInput("OAuth callback did not match the pending authorization");
        let (address, _) = callback.split_once('?').ok_or(MISMATCH)?;
        // A browser adds the root path to a callback registered without one.
        let rooted = !self.redirect.ends_with('/')
            && Url::parse(&self.redirect).is_ok_and(|url| url.path() == "/")
            && address.strip_suffix('/') == Some(&self.redirect);
        if address != self.redirect && !rooted {
            return Err(MISMATCH);
        }
        let callback = Url::parse(callback).map_err(|_| MISMATCH)?;
        let (mut code, mut state, mut refusal) = (None, None, None);
        for (key, value) in callback.query_pairs() {
            let slot = match key.as_ref() {
                "code" => &mut code,
                "state" => &mut state,
                "error" => &mut refusal,
                _ => continue,
            };
            if slot.replace(value.into_owned()).is_some() {
                return Err(Error::InvalidInput("duplicate OAuth callback parameter"));
            }
        }
        if callback.fragment().is_some()
            || state.is_some_and(|state| state != self.state)
            || Instant::now() > self.expires
        {
            return Err(MISMATCH);
        }
        match code.filter(|code| !code.is_empty()) {
            Some(code) => Ok(code.into()),
            None if refusal.is_some() => Err(Error::AuthorizationRequired),
            None => Err(MISMATCH),
        }
    }
}

pub(crate) struct Auth {
    store: Arc<dyn TokenStore>,
    base: Url,
    http: reqwest::Client,
    state: Mutex<State>,
    /// Set while a refresh ahead of need holds `state`, so that callers with a
    /// working token need not wait for Schwab.
    early: std::sync::Mutex<Option<Early>>,
}

/// What `state` said when the refresh ahead began.
#[derive(Clone, Copy)]
struct Early {
    last_refresh: Option<LastRefresh>,
}

struct EarlyGuard<'a>(&'a std::sync::Mutex<Option<Early>>);

impl Drop for EarlyGuard<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[derive(Default)]
struct State {
    cached: Option<TokenGrant>,
    failed_access: Option<Secret>,
    pending_save: Option<PendingSave>,
    last_refresh: Option<LastRefresh>,
    /// No refresh ahead before this, after one that bought no time. Requests
    /// refresh as usual.
    ahead_not_before: Option<DateTime<Utc>>,
}

struct PendingSave {
    grant: TokenGrant,
    previous: Option<TokenGrant>,
}

/// A refusal of a token request is already an error.
impl Outcome for TokenResponse {}

#[derive(Deserialize)]
struct TokenResponse {
    /// Blank when the reply has none, so that the rest of it is still read.
    #[serde(default, deserialize_with = "blank_if_null")]
    access_token: Secret,
    refresh_token: Option<Secret>,
    id_token: Option<Secret>,
    token_type: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
}

fn blank_if_null<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Secret, D::Error> {
    Ok(Option::<Secret>::deserialize(deserializer)?.unwrap_or_default())
}

impl Auth {
    pub(crate) fn new(store: Arc<dyn TokenStore>, base: Url, http: reqwest::Client) -> Self {
        Self {
            store,
            base,
            http,
            state: Mutex::new(State::default()),
            early: Default::default(),
        }
    }

    fn early(&self) -> Option<Early> {
        *self.early.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn announce(&self, last_refresh: Option<LastRefresh>) -> EarlyGuard<'_> {
        *self.early.lock().unwrap_or_else(PoisonError::into_inner) = Some(Early { last_refresh });
        EarlyGuard(&self.early)
    }

    pub(crate) async fn status(&self) -> Result<AuthStatus, Error> {
        let state = match self.early() {
            Some(early) => Err(early),
            None => Ok(self.state.lock().await),
        };
        // A refresh ahead only begins with access that nothing has rejected.
        let (failed_access, last_refresh) = match &state {
            Ok(state) => (state.failed_access.as_ref(), state.last_refresh),
            Err(early) => (None, early.last_refresh),
        };
        let grant = self.store.load_grant()?;
        let app_credentials_present = self.store.load_app()?.is_some();
        let now = Utc::now();
        let access_expires_at = grant.as_ref().and_then(access_expiry);
        let refresh_expires_at = grant.as_ref().and_then(refresh_expiry);
        let access_usable = access_expires_at.is_some_and(|expiry| expiry > now)
            && grant
                .as_ref()
                .is_some_and(|grant| failed_access != Some(&grant.token_dictionary.access_token));
        let refresh_available =
            app_credentials_present && refresh_expires_at.is_some_and(|expiry| expiry > now);
        Ok(AuthStatus {
            connected: grant.is_some(),
            access_issued_at: grant.as_ref().and_then(|grant| grant.access_token_issued),
            access_expires_at,
            refresh_issued_at: grant.as_ref().and_then(|grant| grant.refresh_token_issued),
            refresh_expires_at,
            access_usable,
            refresh_available,
            app_credentials_present,
            authorization_required: !access_usable && !refresh_available,
            last_refresh,
        })
    }

    pub(crate) fn begin(&self, redirect: &str) -> Result<Authorization, Error> {
        let parsed =
            Url::parse(redirect).map_err(|_| Error::InvalidInput("invalid OAuth callback"))?;
        if parsed.scheme() != "https"
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(Error::InvalidInput("invalid OAuth callback"));
        }
        let app = self.store.load_app()?.ok_or(Error::AuthorizationRequired)?;
        let state = uuid::Uuid::new_v4().to_string();
        let mut url = self.endpoint("v1/oauth/authorize")?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", app.app_key.expose())
            .append_pair("redirect_uri", redirect)
            .append_pair("state", &state);
        Ok(Authorization {
            url,
            oauth_base: self.base.clone(),
            redirect: redirect.to_owned(),
            state,
            app,
            expires: Instant::now() + Duration::from_secs(600),
        })
    }

    pub(crate) async fn complete(
        &self,
        pending: Authorization,
        callback: &str,
    ) -> Result<(), Error> {
        let code = pending.code(callback)?;
        if pending.oauth_base != self.base {
            return Err(Error::InvalidInput(
                "OAuth callback did not match the pending authorization",
            ));
        }
        let mut state = self.state.lock().await;
        let _guard = self.lock_store().await?;
        let previous = self.store.load_grant()?;
        let response = self
            .token_request(
                &pending.app,
                &[
                    ("grant_type", "authorization_code"),
                    ("code", code.expose()),
                    ("redirect_uri", &pending.redirect),
                ],
            )
            .await?;
        if response.access_token.is_blank() {
            return Err(NO_ACCESS);
        }
        let grant = make_grant(response, None);
        self.persist(&mut state, grant, previous)?;
        Ok(())
    }

    pub(crate) async fn access(&self, rejected: Option<&str>) -> Result<Secret, Error> {
        self.token(rejected, None, None).await
    }

    /// Refreshes once the access token is within `margin` of expiry. Unless
    /// Schwab revokes the grant, failing to costs nothing while that token works.
    pub(crate) async fn refresh_ahead(&self, margin: Duration) -> Result<(), Error> {
        let margin = TimeDelta::from_std(margin).unwrap_or(TimeDelta::MAX);
        self.token(None, None, Some(margin)).await.map(drop)
    }

    /// Refreshes with `app` now, however fresh the access token is, to learn
    /// whether Schwab accepts these credentials.
    pub(crate) async fn renew(&self, app: &AppCredentials) -> Result<(), Error> {
        self.token(None, Some(app), None).await.map(drop)
    }

    /// An access token, refreshed when it must be, when `trial` credentials
    /// are to be proven, or when it expires within `ahead`.
    async fn token(
        &self,
        rejected: Option<&str>,
        trial: Option<&AppCredentials>,
        ahead: Option<TimeDelta>,
    ) -> Result<Secret, Error> {
        if rejected.is_none()
            && trial.is_none()
            && ahead.is_none()
            && self.early().is_some()
            && !self.store.revoked()
            && let Some(grant) = self.store.load_grant()?
            && usable(&grant, &State::default(), None, ON_DEMAND_MARGIN)
        {
            return Ok(grant.token_dictionary.access_token);
        }
        let margin = ahead.unwrap_or(ON_DEMAND_MARGIN);
        let mut state = self.state.lock().await;
        if self.store.revoked() {
            *state = State::default();
            return Err(Error::AuthorizationRequired);
        }
        if let Some(rejected) = rejected
            && state
                .cached
                .as_ref()
                .is_none_or(|grant| grant.token_dictionary.access_token.expose() == rejected)
        {
            state.failed_access = Some(rejected.into());
        }
        if trial.is_none()
            && state.pending_save.is_none()
            && let Some(grant) = &state.cached
            && usable(grant, &state, rejected, margin)
        {
            return Ok(grant.token_dictionary.access_token.clone());
        }

        let _guard = self.lock_store().await?;
        let stored = self.store.load_grant()?;
        if let Some(pending) = state.pending_save.take() {
            if same_grant(stored.as_ref(), pending.previous.as_ref()) {
                self.persist(&mut state, pending.grant, stored)?;
            } else {
                state.cached = stored;
            }
        } else {
            state.cached = stored;
        }
        let grant = state.cached.clone().ok_or(Error::AuthorizationRequired)?;
        if trial.is_none() && usable(&grant, &state, rejected, margin) {
            return Ok(grant.token_dictionary.access_token);
        }
        let app = match trial {
            Some(app) => Some(app.clone()),
            None => self.store.load_app()?,
        };
        let refresh = grant.token_dictionary.refresh_token.as_ref();
        let refresh =
            refresh.filter(|_| refresh_expiry(&grant).is_some_and(|expiry| expiry > Utc::now()));
        let (Some(app), Some(refresh)) = (app, refresh) else {
            if trial.is_none() && usable(&grant, &state, rejected, TimeDelta::zero()) {
                return Ok(grant.token_dictionary.access_token);
            }
            return Err(Error::AuthorizationRequired);
        };
        if trial.is_none()
            && grant
                .refresh_probe_after
                .is_some_and(|until| until > Utc::now())
        {
            // A refused refresh ahead is throttled while its access still works.
            if usable(&grant, &state, rejected, TimeDelta::zero()) {
                return Ok(grant.token_dictionary.access_token);
            }
            return Err(Error::RefreshRejected);
        }
        if ahead.is_some()
            && state
                .ahead_not_before
                .is_some_and(|until| until > Utc::now())
            && usable(&grant, &state, rejected, TimeDelta::zero())
        {
            return Ok(grant.token_dictionary.access_token);
        }
        // A refresh ahead of need must not cost access that still works.
        let keeps = ahead.is_some() && usable(&grant, &state, rejected, TimeDelta::zero());
        let _early = keeps.then(|| self.announce(state.last_refresh));
        // On demand, a reply without an access token is no answer. Ahead of need
        // it is a refusal, and the refresh token it may carry is kept.
        let response = self
            .refresh(&app, refresh.expose())
            .await
            .and_then(|response| {
                if ahead.is_none() && response.access_token.is_blank() {
                    return Err(NO_ACCESS);
                }
                Ok(response)
            });
        let response = match response {
            // Refused trial credentials must not cost access that still works.
            Err(error)
                if trial.is_some() && usable(&grant, &state, rejected, TimeDelta::zero()) =>
            {
                return Err(error);
            }
            response => response,
        };
        let blank = |renewed: &TokenGrant| renewed.token_dictionary.access_token.is_blank();
        let works = |renewed: &TokenGrant| {
            !blank(renewed)
                && access_expiry(renewed).is_some_and(|expiry| expiry > Utc::now())
                && rejected != Some(renewed.token_dictionary.access_token.expose())
        };
        match response.map(|response| make_grant(response, Some(&grant))) {
            Ok(renewed) if works(&renewed) => {
                record(&mut state, RefreshOutcome::Succeeded);
                // Ahead of need, a reply that buys no time replaces no access.
                let unmoved = keeps && access_expiry(&renewed) <= access_expiry(&grant);
                let saved = if unmoved {
                    with_refresh_of(&grant, &renewed)
                } else {
                    renewed
                };
                let access = saved.token_dictionary.access_token.clone();
                self.persist(&mut state, saved, Some(grant))?;
                state.ahead_not_before = unmoved.then(|| Utc::now() + THROTTLE);
                Ok(access)
            }
            Ok(mut renewed) if !keeps && !blank(&renewed) => {
                record(&mut state, RefreshOutcome::Rejected);
                renewed.refresh_probe_after = Some(Utc::now() + THROTTLE);
                self.persist(&mut state, renewed.clone(), Some(grant))?;
                state.failed_access = Some(renewed.token_dictionary.access_token);
                Err(Error::RefreshRejected)
            }
            Err(Error::AuthorizationRequired) => {
                record(&mut state, RefreshOutcome::AuthorizationRequired);
                let mut invalid = grant.clone();
                invalid.token_dictionary.access_token = Secret::default();
                invalid.token_dictionary.refresh_token = None;
                self.persist(&mut state, invalid, Some(grant))?;
                Err(Error::AuthorizationRequired)
            }
            // No usable answer. Ahead of need, one that could not be read is a
            // refusal instead.
            Err(error)
                if !matches!(error, Error::RefreshRejected)
                    && !(ahead.is_some() && matches!(error, Error::Malformed(_))) =>
            {
                record(&mut state, RefreshOutcome::Failed);
                if !keeps {
                    state.failed_access = Some(grant.token_dictionary.access_token);
                    state.cached = None;
                }
                Err(error)
            }
            // A refusal, or ahead of need an answer without a working token.
            answer => {
                record(&mut state, RefreshOutcome::Rejected);
                // Schwab may have rotated the refresh token all the same.
                let mut throttled = match answer {
                    Ok(renewed) => with_refresh_of(&grant, &renewed),
                    Err(_) => grant.clone(),
                };
                throttled.refresh_probe_after = Some(Utc::now() + THROTTLE);
                self.persist(&mut state, throttled, Some(grant.clone()))?;
                if !keeps {
                    state.failed_access = Some(grant.token_dictionary.access_token);
                }
                Err(Error::RefreshRejected)
            }
        }
    }

    fn persist(
        &self,
        state: &mut State,
        grant: TokenGrant,
        previous: Option<TokenGrant>,
    ) -> Result<(), Error> {
        if let Err(error) = self.store.save_grant(&grant) {
            state.pending_save = Some(PendingSave { grant, previous });
            state.cached = None;
            return Err(error);
        }
        state.cached = Some(grant);
        state.failed_access = None;
        Ok(())
    }

    async fn lock_store(&self) -> Result<Box<dyn GrantLock>, Error> {
        timeout(Duration::from_secs(40), async {
            loop {
                if let Some(lock) = self.store.try_lock()? {
                    return Ok(lock);
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .map_err(|_| Error::Store("timed out waiting for grant lock"))?
    }

    async fn refresh(
        &self,
        app: &AppCredentials,
        refresh_token: &str,
    ) -> Result<TokenResponse, Error> {
        for attempt in 0..2 {
            let result = self
                .token_request(
                    app,
                    &[
                        ("grant_type", "refresh_token"),
                        ("refresh_token", refresh_token),
                    ],
                )
                .await;
            match result {
                Err(Error::Http {
                    status,
                    retry_after,
                }) if status == 429 || status >= 500 => {
                    let delay = Duration::from_millis(250 << attempt);
                    sleep(
                        retry_after
                            .unwrap_or(delay)
                            .max(delay)
                            .min(Duration::from_secs(3)),
                    )
                    .await;
                }
                result => return result,
            }
        }
        self.token_request(
            app,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ],
        )
        .await
    }

    async fn token_request(
        &self,
        app: &AppCredentials,
        form: &[(&str, &str)],
    ) -> Result<TokenResponse, Error> {
        let url = self.endpoint("v1/oauth/token")?;
        // The first field names the grant type; the others are secrets.
        let grant_type = form.first().map_or("", |(_, value)| value);
        traced(&Method::POST, "/v1/oauth/token", async {
            tracing::Span::current().record("griddle.oauth.grant_type", grant_type);
            self.send_token_request(url, app, form).await
        })
        .await
    }

    async fn send_token_request(
        &self,
        url: Url,
        app: &AppCredentials,
        form: &[(&str, &str)],
    ) -> Result<TokenResponse, Error> {
        timeout(REQUEST_TIMEOUT, async {
            let mut response = self
                .http
                .post(url)
                .basic_auth(app.app_key.expose(), Some(app.app_secret.expose()))
                .form(form)
                .send()
                .await
                .map_err(transport)?;
            let status = response.status();
            answered(status);
            if status.is_success() {
                let body = Zeroizing::new(bounded_body(&mut response, 1024 * 1024).await?);
                return serde_json::from_slice(&body)
                    .map_err(|_| Error::Malformed("token response"));
            }
            let retry_after = retry_after(&response);
            if status.is_client_error()
                && !matches!(
                    status,
                    StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
                )
            {
                let body = timeout(Duration::from_secs(2), error_body(&mut response))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                let matches = |text: &str| text.to_ascii_lowercase().contains("invalid_grant");
                if matches(&String::from_utf8_lossy(&body))
                    || serde_json::from_slice::<serde_json::Value>(&body)
                        .is_ok_and(|value| matches(&value.to_string()))
                {
                    return Err(Error::AuthorizationRequired);
                }
                return Err(Error::RefreshRejected);
            }
            Err(Error::Http {
                status: status.as_u16(),
                retry_after,
            })
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    pub(crate) fn try_lock_stream(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        self.store.try_lock_stream()
    }

    fn endpoint(&self, path: &str) -> Result<Url, Error> {
        self.base
            .join(path)
            .map_err(|_| Error::InvalidInput("invalid OAuth base URL"))
    }
}

fn record(state: &mut State, outcome: RefreshOutcome) {
    let failed = match outcome {
        RefreshOutcome::Succeeded => None,
        RefreshOutcome::Rejected => Some("rejected"),
        RefreshOutcome::AuthorizationRequired => Some("authorizationRequired"),
        RefreshOutcome::Failed => Some("failed"),
    };
    match failed {
        None => tracing::info!(name: "token.refreshed", "The access token was renewed"),
        Some(kind) => {
            tracing::warn!(name: "token.refresh_failed", { "error.type" = kind }, "The access token could not be renewed")
        }
    }
    state.last_refresh = Some(LastRefresh {
        at: Utc::now(),
        outcome,
    });
}

fn usable(grant: &TokenGrant, state: &State, rejected: Option<&str>, margin: TimeDelta) -> bool {
    let access = &grant.token_dictionary.access_token;
    !access.expose().is_empty()
        && Some(access.expose()) != rejected
        && Some(access) != state.failed_access.as_ref()
        && access_expiry(grant).is_some_and(|expiry| expiry - Utc::now() >= margin)
}

fn same_grant(left: Option<&TokenGrant>, right: Option<&TokenGrant>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.access_token_issued == right.access_token_issued
                && left.refresh_probe_after == right.refresh_probe_after
                && left.token_dictionary.access_token == right.token_dictionary.access_token
                && left.token_dictionary.refresh_token == right.token_dictionary.refresh_token
        }
        (None, None) => true,
        _ => false,
    }
}

/// `grant` with the refresh token that `renewed` carries.
fn with_refresh_of(grant: &TokenGrant, renewed: &TokenGrant) -> TokenGrant {
    let mut kept = grant.clone();
    kept.token_dictionary.refresh_token = renewed.token_dictionary.refresh_token.clone();
    kept.refresh_token_issued = renewed.refresh_token_issued;
    kept
}

pub(crate) fn access_expiry(grant: &TokenGrant) -> Option<DateTime<Utc>> {
    if grant.token_dictionary.access_token.expose().is_empty() {
        return None;
    }
    let seconds = grant.token_dictionary.expires_in.unwrap_or(1_800);
    grant
        .access_token_issued?
        .checked_add_signed(TimeDelta::try_seconds(seconds)?)
}

pub(crate) fn refresh_expiry(grant: &TokenGrant) -> Option<DateTime<Utc>> {
    grant
        .token_dictionary
        .refresh_token
        .as_ref()
        .filter(|token| !token.is_blank())?;
    grant
        .refresh_token_issued?
        .checked_add_signed(TimeDelta::days(7))
}

fn make_grant(token: TokenResponse, previous: Option<&TokenGrant>) -> TokenGrant {
    let now = Utc::now();
    let refresh_token = token
        .refresh_token
        .filter(|token| !token.is_blank())
        .or_else(|| previous.and_then(|grant| grant.token_dictionary.refresh_token.clone()));
    let refresh_token_issued = match previous {
        Some(grant) if refresh_token == grant.token_dictionary.refresh_token => {
            grant.refresh_token_issued
        }
        _ => refresh_token.as_ref().map(|_| now),
    };
    let access_token_issued = match previous {
        Some(grant) if token.access_token == grant.token_dictionary.access_token => {
            grant.access_token_issued
        }
        _ => Some(now),
    };
    TokenGrant {
        access_token_issued,
        refresh_token_issued,
        refresh_probe_after: None,
        token_dictionary: TokenDictionary {
            access_token: token.access_token,
            refresh_token,
            id_token: token.id_token,
            token_type: token.token_type,
            expires_in: token.expires_in,
            scope: token.scope,
        },
    }
}

pub(crate) fn transport(error: reqwest::Error) -> Error {
    if error.is_timeout() {
        Error::Timeout
    } else {
        Error::Transport
    }
}

pub(crate) fn retry_after(response: &Response) -> Option<Duration> {
    let value = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    (DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&Utc)
        - Utc::now())
    .to_std()
    .ok()
}

pub(crate) async fn error_body(response: &mut Response) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    while body.len() < ERROR_LIMIT {
        let Some(chunk) = response.chunk().await.map_err(transport)? else {
            break;
        };
        body.extend_from_slice(&chunk[..chunk.len().min(ERROR_LIMIT - body.len())]);
    }
    Ok(body)
}

pub(crate) async fn bounded_body(response: &mut Response, limit: usize) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if chunk.len() > limit - body.len() {
            return Err(Error::Malformed("response exceeds the body limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
