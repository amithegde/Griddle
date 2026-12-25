//! Who may call the host: the exact loopback authority, no foreign origin, and
//! for API routes the per-install token or a browser session.
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use griddle_api::{self as api, ErrorCode, routes};
use rand::RngCore;
use subtle::ConstantTimeEq;
use tokio::time::Instant;

use crate::{Body, Failure, Result, now};

const CODE_TTL: Duration = Duration::from_secs(120);
const MAX_CODES: usize = 16;
const MAX_SESSIONS: usize = 16;
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; \
     img-src 'self'; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; \
     form-action 'self'; frame-ancestors 'none'";

/// Login state. Sessions and unused codes live only as long as the process.
#[derive(Clone)]
pub struct Access(Arc<Inner>);

struct Inner {
    authority: String,
    origin: String,
    api_token: String,
    logins: Mutex<Logins>,
}

#[derive(Default)]
struct Logins {
    codes: VecDeque<(String, Instant)>,
    sessions: VecDeque<String>,
}

impl Access {
    pub fn new(address: SocketAddr, api_token: &str) -> Self {
        Self(Arc::new(Inner {
            authority: address.to_string(),
            origin: format!("http://{address}"),
            api_token: api_token.to_owned(),
            logins: Default::default(),
        }))
    }

    /// A single-use code that a browser exchanges for a session.
    pub fn login_code(&self) -> api::LoginCodeResponse {
        let code = random_secret();
        let mut logins = self.logins();
        logins
            .codes
            .retain(|(_, expires)| *expires > Instant::now());
        if logins.codes.len() >= MAX_CODES {
            logins.codes.pop_front();
        }
        logins
            .codes
            .push_back((code.clone(), Instant::now() + CODE_TTL));
        api::LoginCodeResponse {
            code: code.into(),
            expires_at: now() + CODE_TTL.as_millis() as i64,
        }
    }

    fn exchange(&self, code: &str) -> Option<String> {
        let mut logins = self.logins();
        let index = logins
            .codes
            .iter()
            .position(|(known, _)| same(known, code))?;
        let (_, expires) = logins.codes.remove(index)?;
        if expires <= Instant::now() {
            return None;
        }
        let session = random_secret();
        if logins.sessions.len() >= MAX_SESSIONS {
            logins.sessions.pop_front();
        }
        logins.sessions.push_back(session.clone());
        Some(session)
    }

    fn logins(&self) -> MutexGuard<'_, Logins> {
        self.0.logins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check(&self, req: &Request) -> Result<()> {
        let authority = self.0.authority.as_str();
        if single(req.headers(), header::HOST) != Ok(Some(authority.as_bytes()))
            || req
                .uri()
                .authority()
                .is_some_and(|target| target.as_str() != authority)
        {
            return Err(Failure(
                StatusCode::FORBIDDEN,
                ErrorCode::InvalidHost,
                "Unexpected Host authority",
            ));
        }
        let origin = single(req.headers(), header::ORIGIN);
        if !matches!(origin, Ok(None)) && origin != Ok(Some(self.0.origin.as_bytes())) {
            return Err(Failure(
                StatusCode::FORBIDDEN,
                ErrorCode::InvalidHost,
                "Unexpected request origin",
            ));
        }
        let path = req.uri().path();
        if !is_api(path) || path == routes::SESSION {
            return Ok(());
        }
        let unauthorized = || {
            Failure(
                StatusCode::UNAUTHORIZED,
                ErrorCode::Unauthorized,
                "Bearer token required",
            )
        };
        let bearer = single(req.headers(), header::AUTHORIZATION)
            .ok()
            .flatten()
            .and_then(|value| std::str::from_utf8(value).ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or_else(unauthorized)?;
        if same(&self.0.api_token, bearer)
            || (path != routes::LOGIN_CODE
                && self
                    .logins()
                    .sessions
                    .iter()
                    .any(|session| same(session, bearer)))
        {
            return Ok(());
        }
        Err(unauthorized())
    }
}

pub(crate) fn is_api(path: &str) -> bool {
    path == "/v1" || path.starts_with("/v1/")
}

/// The header's value; an error when it is repeated.
fn single(headers: &HeaderMap, name: HeaderName) -> std::result::Result<Option<&[u8]>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values.next().map(HeaderValue::as_bytes);
    if values.next().is_some() {
        return Err(());
    }
    Ok(first)
}

fn same(expected: &str, given: &str) -> bool {
    bool::from(expected.as_bytes().ct_eq(given.as_bytes()))
}

fn random_secret() -> String {
    let mut bytes = [0; 32];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Wraps every route, static files and errors included.
pub(crate) async fn guard(State(access): State<Access>, req: Request, next: Next) -> Response {
    let mut response = match access.check(&req) {
        Ok(()) => next.run(req).await,
        Err(failure) => failure.into_response(),
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

pub(crate) async fn session(
    State(access): State<Access>,
    Body(request): Body<api::SessionRequest>,
) -> Result<Json<api::SessionResponse>> {
    let session = access.exchange(request.code.expose()).ok_or(Failure(
        StatusCode::UNAUTHORIZED,
        ErrorCode::Unauthorized,
        "Login code is invalid, used or expired",
    ))?;
    Ok(Json(api::SessionResponse {
        session_token: session.into(),
    }))
}

pub(crate) async fn login_code(State(access): State<Access>) -> Json<api::LoginCodeResponse> {
    Json(access.login_code())
}
