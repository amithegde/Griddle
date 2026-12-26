//! Signing in on Schwab's own page. One attempt is pending at a time, and the
//! TLS listener that receives its callback exists only while it is. Every token
//! change supersedes the attempt, so an exchange still in flight cannot install.
//! Nothing here logs or echoes an address, code or token.
use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{Json, extract::State, http::StatusCode};
use chrono::{Datelike, TimeDelta, Utc};
use griddle_api as api;
use griddle_schwab::{
    AppCredentials, AppSource, Authorization, Error, MemoryStore, SchwabClient, TlsIdentity,
    TokenStore,
};
use hyper::{
    Method, Request, Response, body::Incoming, header, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::{net::TcpStream, task::JoinHandle, time::timeout};
use tokio_rustls::TlsAcceptor;
use tracing::{Instrument, Span};
use url::Url;

use crate::{Body, Failure, Host, Result, local_listener, now, session, session::Session};

const ATTEMPT_TTL: Duration = Duration::from_secs(5 * 60);
/// Longer than the token exchange may take.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(20);

const EXPIRED: &str = "The sign-in expired. Start it again.";
const REFUSED: &str = "Schwab did not approve the sign-in.";
const EXCHANGE_FAILED: &str =
    "Schwab did not accept the sign-in. Check the app key, secret and callback URL.";
pub(crate) const SAVE_FAILED: &str =
    "Connected, but the Schwab connection could not be saved on this computer.";
const CLEANUP_FAILED: &str = "Could not remove the saved Schwab token. Retry removal.";
pub(crate) const SESSION_CLEANUP: &str = "schwabSessionCleanupPending";

const CONNECTED_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Griddle</title>\
<h1>Connected</h1><p>Close this window and return to Griddle.</p><script>window.close()</script>";
const PASTE_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Griddle</title>\
<h1>Not connected yet</h1><p>If Schwab just sent you here, copy this page's address and paste it \
into Griddle to finish.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Griddle</title>\
<h1>Not connected</h1><p>Close this window and check Griddle.</p>";

const PAGE_POLICY: &str = "default-src 'none'; frame-ancestors 'none'";
/// Also runs `CONNECTED_PAGE`'s script, named by its SHA-256. The page closes its
/// own window because Schwab's pages may cut the app off from the one it opened.
const CONNECTED_POLICY: &str = "default-src 'none'; frame-ancestors 'none'; \
script-src 'sha256-jqxtvDkBbRAl9Hpqv68WdNOieepg8tJSYu1xIy7zT34='";

#[derive(Default)]
pub(crate) struct SignIns {
    /// Starting one attempt at a time frees the port before it is bound again.
    starting: tokio::sync::Mutex<()>,
    state: Mutex<SignInState>,
    identity: Mutex<Option<TlsIdentity>>,
}

impl SignIns {
    pub fn new(cleanup_pending: bool) -> Self {
        Self {
            state: Mutex::new(SignInState {
                cleanup_pending,
                ..SignInState::default()
            }),
            ..Self::default()
        }
    }
}

/// Token changes and attempt results are applied while this is locked.
#[derive(Default)]
pub(crate) struct SignInState {
    /// Advances on every token change and new attempt.
    pub(crate) generation: u64,
    pending: Option<Pending>,
    /// A cancelled listener that may still hold the port.
    closing: Option<JoinHandle<()>>,
    error: Option<&'static str>,
    cleanup_pending: bool,
    /// Advances on every "forget"; nothing entered before one is saved.
    pub(crate) forgotten: u64,
}

struct Pending {
    attempt: Arc<Attempt>,
    expires_at: i64,
    listener: JoinHandle<()>,
}

impl SignInState {
    pub(crate) fn remember(&mut self, session: &Session, app: &AppCredentials) -> bool {
        self.error = session.store.remember(app).err().map(|_| SAVE_FAILED);
        self.error.is_none()
    }

    /// Cancels the pending attempt, including an exchange already in flight.
    pub fn supersede(&mut self) {
        self.generation += 1;
        self.error = None;
        if let Some(pending) = self.pending.take() {
            pending.listener.abort();
            self.closing = Some(pending.listener);
        }
    }
}

struct Attempt {
    generation: u64,
    broker: SchwabClient,
    /// Holds only this attempt's credentials, and then its grant.
    store: Arc<MemoryStore>,
    /// Taken by the one callback that completes the attempt.
    authorization: Mutex<Option<Authorization>>,
    /// Credentials the connected session keeps in memory.
    app: Option<AppCredentials>,
    /// Credentials to save once Schwab has accepted them.
    save: Option<AppCredentials>,
    /// `SignInState::forgotten` when they were entered.
    forgotten: u64,
    callback: Callback,
}

/// A validated callback URL.
#[derive(Debug, PartialEq)]
struct Callback {
    authority: String,
    port: u16,
    path: String,
}

impl Callback {
    fn parse(text: &str) -> Result<Self> {
        let invalid = || {
            Failure::invalid(
                "The callback URL must be https://127.0.0.1 or https://localhost, with no query \
                 and no trailing slash",
            )
        };
        let url = Url::parse(text).map_err(|_| invalid())?;
        let host = url
            .host_str()
            .filter(|host| ["127.0.0.1", "localhost"].contains(host))
            .ok_or_else(invalid)?;
        let port = url.port_or_known_default().ok_or_else(invalid)?;
        // Schwab compares the registered string, so only its canonical form is
        // taken, without a trailing slash: what the browser requests must be
        // what was registered.
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.as_str().strip_suffix('/').unwrap_or(url.as_str()) != text
            || port == 0
        {
            return Err(invalid());
        }
        Ok(Self {
            authority: url
                .port()
                .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")),
            port,
            path: url.path().to_owned(),
        })
    }
}

/// Both, or neither.
pub(crate) fn entered_app(
    key: &Option<api::SecretText>,
    secret: &Option<api::SecretText>,
) -> Result<Option<AppCredentials>> {
    match (key, secret) {
        (None, None) => Ok(None),
        (Some(key), Some(secret)) => AppCredentials::new(key.expose(), secret.expose())
            .map(Some)
            .map_err(|_| Failure::invalid("Invalid app key or secret")),
        _ => Err(Failure::invalid(
            "Enter both the app key and the app secret, or neither",
        )),
    }
}

fn superseded() -> Failure {
    Failure::conflict("The sign-in was cancelled by a newer change")
}

impl Host {
    pub(crate) fn sign_ins(&self) -> MutexGuard<'_, SignInState> {
        self.0
            .sign_ins
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The pending attempt, latest problem, and whether disk cleanup needs retry.
    pub(crate) fn sign_in_status(&self) -> (Option<i64>, Option<&'static str>, bool) {
        let state = self.sign_ins();
        (
            state.pending.as_ref().map(|pending| pending.expires_at),
            state
                .cleanup_pending
                .then_some(CLEANUP_FAILED)
                .or(state.error),
            state.cleanup_pending,
        )
    }

    /// Ends `attempt` with a reason, if it is still the current one.
    fn end_sign_in(&self, attempt: &Attempt, reason: &'static str) {
        let mut state = self.sign_ins();
        if state.generation == attempt.generation {
            state.supersede();
            state.error = Some(reason);
            tracing::warn!(
                name: "sign_in.failed",
                { "griddle.reason" = reason },
                "The sign-in did not connect"
            );
        }
    }

    /// The callback certificate: the saved one while it lasts, so the browser
    /// is not asked to trust a new one after every restart.
    fn tls_identity(&self) -> Result<TlsIdentity> {
        let fresh = |identity: &TlsIdentity| identity.expires_at > Utc::now() + TimeDelta::days(1);
        let mut cached = self
            .0
            .sign_ins
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(identity) = cached.as_ref().filter(|identity| fresh(identity)) {
            return Ok(identity.clone());
        }
        let identity = match self.0.saved.as_ref().map(|saved| saved.load_tls_identity()) {
            Some(Ok(Some(identity))) if fresh(&identity) => identity,
            _ => {
                let identity = new_identity().ok_or_else(Failure::internal)?;
                if let Some(saved) = &self.0.saved {
                    // Unsaved only means the browser warns again next time.
                    let _ = saved.save_tls_identity(&identity);
                }
                identity
            }
        };
        *cached = Some(identity.clone());
        Ok(identity)
    }

    /// Exchanges the code and installs the grant, unless a newer token change
    /// or attempt has happened meanwhile.
    async fn exchange(
        &self,
        attempt: Arc<Attempt>,
        authorization: Authorization,
        callback: String,
    ) -> Result<()> {
        let exchanged = attempt
            .broker
            .complete_authorization(authorization, &callback)
            .await
            .and_then(|()| attempt.store.load_grant());
        let Ok(Some(grant)) = exchanged else {
            self.end_sign_in(&attempt, EXCHANGE_FAILED);
            return Err(Failure::invalid(EXCHANGE_FAILED));
        };
        let next = Session::new(
            self.0.config.clone(),
            MemoryStore::new(Some(grant), attempt.app.clone(), self.0.saved.clone()),
        )?;
        let id = next.id.clone();
        let previous = {
            let mut state = self.sign_ins();
            if state.generation != attempt.generation {
                return Err(superseded());
            }
            let save = attempt
                .save
                .as_ref()
                .filter(|_| state.forgotten == attempt.forgotten);
            self.replace_session(&mut state, next, save)
        };
        tracing::info!(
            name: "token.connected",
            { "griddle.connection.id" = id.as_str() },
            "A Schwab token was connected"
        );
        previous.retire().await;
        Ok(())
    }

    /// Changes the session while holding the sign-in lock. The old session
    /// loses its disk writer before the next owner's grant can be saved.
    pub(crate) fn replace_session(
        &self,
        state: &mut SignInState,
        next: Arc<Session>,
        remember: Option<&AppCredentials>,
    ) -> Arc<Session> {
        let removal_failed = self.session().store.forget_session().is_err();
        state.supersede();
        let saved = remember.is_some_and(|app| state.remember(&next, app));
        self.record_session_cleanup(state, removal_failed && !saved);
        self.swap_session(next)
    }

    /// A failed disk deletion must not revive a replaced or removed grant on restart.
    pub(crate) fn record_session_cleanup(&self, state: &mut SignInState, pending: bool) {
        if pending || state.cleanup_pending != pending {
            state.cleanup_pending = pending;
            if self
                .0
                .db
                .save_settings(&[(SESSION_CLEANUP, pending.into())])
                .is_err()
            {
                state.cleanup_pending = true;
                tracing::warn!("Could not record Schwab session cleanup");
            }
        }
    }
}

fn new_identity() -> Option<TlsIdentity> {
    let date = |time: chrono::DateTime<Utc>| {
        rcgen::date_time_ymd(time.year(), time.month() as u8, time.day() as u8)
    };
    let expires_at = Utc::now() + TimeDelta::days(365);
    let mut params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned(), "localhost".to_owned()]).ok()?;
    params.not_before = date(Utc::now() - TimeDelta::days(1));
    params.not_after = date(expires_at);
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Griddle sign-in callback");
    let key = rcgen::KeyPair::generate().ok()?;
    Some(TlsIdentity {
        certificate: params.self_signed(&key).ok()?.der().to_vec(),
        key: key.serialize_der(),
        expires_at,
    })
}

// The ring provider is what the Schwab client already links; its missing
// post-quantum key exchange does not matter on the loopback interface.
#[expect(deprecated)]
fn acceptor(identity: &TlsIdentity) -> Result<TlsAcceptor> {
    let key = PrivateKeyDer::try_from(identity.key.clone()).map_err(|_| Failure::internal())?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| Failure::internal())?
    .with_no_client_auth()
    .with_single_cert(
        vec![CertificateDer::from(identity.certificate.clone())],
        key,
    )
    .map_err(|_| Failure::internal())?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub(crate) async fn start(
    State(host): State<Host>,
    Body(request): Body<api::SignInRequest>,
) -> Result<Json<api::SignInResponse>> {
    let callback = Callback::parse(&request.callback_url)?;
    let entered = entered_app(&request.app_key, &request.app_secret)?;
    if request.remember && host.0.saved.is_none() {
        return Err(Failure::invalid(
            "This computer cannot save a Schwab connection",
        ));
    }
    let forgotten = host.sign_ins().forgotten;
    let session = host.session();
    let (app, kept) = match entered {
        Some(app) => (app.clone(), Some(app)),
        None => {
            let source = session.store.app_source();
            let app = session.store.load_app()?.ok_or_else(|| {
                Failure::invalid(match source {
                    AppSource::Unreadable => {
                        "The saved app credentials cannot be read. Enter them again."
                    }
                    _ => "Enter the app key and app secret",
                })
            })?;
            let kept = (source == AppSource::Entered).then(|| app.clone());
            (app, kept)
        }
    };
    let save = request.remember.then(|| app.clone());

    let _starting = host.0.sign_ins.starting.lock().await;
    let (generation, closing) = {
        let mut state = host.sign_ins();
        state.supersede();
        (state.generation, state.closing.take())
    };
    if let Some(closing) = closing {
        let _ = closing.await;
    }
    let store = Arc::new(MemoryStore::new(None, Some(app), None));
    let broker = SchwabClient::with_config(store.clone(), host.0.config.clone())?;
    let authorization = broker.begin_authorization(&request.callback_url)?;
    let tls = acceptor(&host.tls_identity()?)?;
    let listener = local_listener(SocketAddrV4::new(Ipv4Addr::LOCALHOST, callback.port))
        .await
        .map_err(bind_failure)?;
    let expires_at = now() + ATTEMPT_TTL.as_millis() as i64;
    let response = api::SignInResponse {
        authorize_url: authorization.url().as_str().to_owned().into(),
        expires_at,
    };
    let attempt = Arc::new(Attempt {
        generation,
        broker,
        store,
        authorization: Mutex::new(Some(authorization)),
        app: kept,
        save,
        forgotten,
        callback,
    });
    let mut state = host.sign_ins();
    if state.generation != generation {
        return Err(superseded());
    }
    let listener = tokio::spawn(serve(host.clone(), attempt.clone(), listener, tls));
    state.pending = Some(Pending {
        attempt,
        expires_at,
        listener,
    });
    tracing::info!(name: "sign_in.started", "A sign-in was started");
    Ok(Json(response))
}

fn bind_failure(error: io::Error) -> Failure {
    // Windows reports a port held exclusively by another program as denied.
    if matches!(
        error.kind(),
        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
    ) {
        Failure::conflict(
            "The callback port is in use by another program. Close it, or change the port in the \
             callback URL and register the new URL on your Schwab app.",
        )
    } else {
        Failure::internal()
    }
}

/// The fallback when the browser cannot reach the listener: the user pastes the
/// address Schwab redirected to.
pub(crate) async fn redirect(
    State(host): State<Host>,
    Body(request): Body<api::SignInRedirectRequest>,
) -> Result<Json<api::TokenStatus>> {
    let attempt = host
        .sign_ins()
        .pending
        .as_ref()
        .map(|pending| pending.attempt.clone())
        .ok_or_else(|| Failure::conflict("No sign-in is pending. Start it again."))?;
    let callback = request.redirect_url.expose().trim().to_owned();
    complete(&host, attempt, callback).await?;
    session::status(State(host)).await
}

/// Hands the one matching callback to the exchange. Any other leaves the
/// attempt pending.
async fn complete(host: &Host, attempt: Arc<Attempt>, callback: String) -> Result<()> {
    let authorization = {
        let mut slot = attempt
            .authorization
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let checked = slot
            .as_ref()
            .map(|pending| pending.check_callback(&callback));
        match checked {
            None => return Err(Failure::conflict("This sign-in is already completing")),
            Some(Ok(())) => slot.take(),
            Some(Err(Error::AuthorizationRequired)) => None,
            Some(Err(_)) => {
                return Err(Failure::invalid(
                    "That address does not match the pending sign-in",
                ));
            }
        }
    };
    let Some(authorization) = authorization else {
        host.end_sign_in(&attempt, REFUSED);
        return Err(Failure::invalid(REFUSED));
    };
    // A dropped connection must not abandon a code already being exchanged.
    let host = host.clone();
    let exchange = async move { host.exchange(attempt, authorization, callback).await };
    tokio::spawn(exchange.instrument(Span::current()))
        .await
        .map_err(|_| Failure::internal())?
}

/// Accepts callbacks until the attempt is cancelled or expires.
async fn serve(
    host: Host,
    attempt: Arc<Attempt>,
    listener: tokio::net::TcpListener,
    tls: TlsAcceptor,
) {
    let accept = async {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(connection(
                        host.clone(),
                        attempt.clone(),
                        tls.clone(),
                        stream,
                    ));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };
    let _: std::result::Result<(), _> = timeout(ATTEMPT_TTL, accept).await;
    drop(listener);
    let waiting = attempt
        .authorization
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .is_some();
    // An exchange already under way finishes on its own.
    if waiting {
        host.end_sign_in(&attempt, EXPIRED);
    }
}

async fn connection(host: Host, attempt: Arc<Attempt>, tls: TlsAcceptor, stream: TcpStream) {
    let served = async {
        let stream = tls.accept(stream).await.ok()?;
        let service = service_fn(move |request| answer(host.clone(), attempt.clone(), request));
        http1::Builder::new()
            .keep_alive(false)
            .serve_connection(TokioIo::new(stream), service)
            .await
            .ok()
    };
    let _ = timeout(CONNECTION_TIMEOUT, served).await;
}

async fn answer(
    host: Host,
    attempt: Arc<Attempt>,
    request: Request<Incoming>,
) -> std::result::Result<Response<String>, Infallible> {
    let authority = attempt.callback.authority.as_str();
    let mut hosts = request.headers().get_all(header::HOST).iter();
    let exact_host = hosts.next().is_some_and(|value| value == authority)
        && hosts.next().is_none()
        && request
            .uri()
            .authority()
            .is_none_or(|target| target.as_str() == authority);
    let (status, page) = if !exact_host {
        (StatusCode::FORBIDDEN, FAILED_PAGE)
    } else if request.method() != Method::GET || request.uri().path() != attempt.callback.path {
        (StatusCode::NOT_FOUND, FAILED_PAGE)
    } else {
        let target = request
            .uri()
            .path_and_query()
            .map_or("", |target| target.as_str());
        let callback = format!("https://{authority}{target}");
        // Any page can send the browser here. Without the attempt's state, only
        // the user may vouch for the address, by pasting it.
        if !carries_state(&callback) {
            (StatusCode::BAD_REQUEST, PASTE_PAGE)
        } else if complete(&host, attempt.clone(), callback)
            .instrument(tracing::info_span!("sign_in.callback"))
            .await
            .is_ok()
        {
            (StatusCode::OK, CONNECTED_PAGE)
        } else {
            (StatusCode::BAD_REQUEST, FAILED_PAGE)
        }
    };
    let policy = if status == StatusCode::OK {
        CONNECTED_POLICY
    } else {
        PAGE_POLICY
    };
    let mut response = Response::new(page.to_owned());
    *response.status_mut() = status;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CONTENT_SECURITY_POLICY, policy),
    ] {
        headers.insert(name, header::HeaderValue::from_static(value));
    }
    Ok(response)
}

/// Whether the address names a `state`; the attempt then checks its value.
fn carries_state(callback: &str) -> bool {
    Url::parse(callback).is_ok_and(|url| url.query_pairs().any(|(key, _)| key == "state"))
}

/// Forgets the saved app key and secret. Ones typed for the connected token
/// stay in memory with it.
pub(crate) async fn forget_credentials(State(host): State<Host>) -> Result<Json<api::TokenStatus>> {
    {
        // Locked, so that no exchange or renewal saves them again afterwards.
        let mut sign_ins = host.sign_ins();
        sign_ins.forgotten += 1;
        let forgotten = host.session().store.forget_saved_app();
        host.record_session_cleanup(&mut sign_ins, forgotten.is_err());
        forgotten?;
    }
    session::status(State(host)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_canonical_loopback_https_callback_is_accepted() {
        for (text, authority, port, path) in [
            (api::DEFAULT_CALLBACK_URL, "127.0.0.1:8182", 8182, "/"),
            ("https://localhost:8182/cb", "localhost:8182", 8182, "/cb"),
            ("https://127.0.0.1", "127.0.0.1", 443, "/"),
        ] {
            let callback = Callback::parse(text).ok().unwrap();
            assert_eq!(
                callback,
                Callback {
                    authority: authority.to_owned(),
                    port,
                    path: path.to_owned()
                }
            );
        }
        for text in [
            "http://127.0.0.1:8182",
            "https://127.0.0.1:8182/",
            "https://127.0.0.1:8182/cb/",
            "https://example.com:8182",
            "https://0.0.0.0:8182",
            "https://[::1]:8182",
            "https://127.0.0.2:8182",
            "https://127.1:8182",
            "https://user@127.0.0.1:8182",
            "https://127.0.0.1:8182?x=1",
            "https://127.0.0.1:8182#x",
            "https://LOCALHOST:8182",
            "https://127.0.0.1:443",
            "https://127.0.0.1:0",
            " https://127.0.0.1:8182",
            "127.0.0.1:8182",
        ] {
            assert!(Callback::parse(text).is_err(), "{text}");
        }
    }
}
