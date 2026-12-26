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
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use griddle_api::{self as api, ErrorCode, routes, telemetry_routes};
use opentelemetry::{
    propagation::{Extractor, TextMapPropagator},
    trace::TraceContextExt,
};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use rand::RngCore;
use subtle::ConstantTimeEq;
use tokio::time::Instant;
use tracing::{Instrument, Span, field::Empty};
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::{Body, Failure, Refusal, Result, now};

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

/// The span of one request. It names the route, never the path or query, and
/// joins the caller's trace only for a request the check admitted.
fn request_span(req: &Request, admitted: bool) -> (Span, &'static str, String) {
    let method = match *req.method() {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::PATCH => "PATCH",
        _ => "_OTHER",
    };
    let path = req.uri().path();
    let route = req.extensions().get::<MatchedPath>().map_or_else(
        || if is_api(path) { "unmatched" } else { "static" }.to_owned(),
        |matched| matched.as_str().to_owned(),
    );
    let parent = (admitted && is_api(path) && path != routes::SESSION)
        .then(|| TraceContextPropagator::new().extract(&Headers(req.headers())))
        .filter(|context| context.span().span_context().is_valid());
    // Reads that go well are not worth storing, unless someone asked for them.
    let routine = path.starts_with(telemetry_routes::STATUS)
        || (parent.is_none() && (method == "GET" || path == routes::ANALYZE));
    let name = format!("{method} {route}");
    let span = tracing::info_span!(
        "http.request",
        "otel.name" = name.as_str(),
        "otel.kind" = "server",
        "otel.status_code" = Empty,
        "http.request.method" = method,
        "http.route" = route.as_str(),
        "http.response.status_code" = Empty,
        "error.type" = Empty,
        "griddle.routine" = routine,
    );
    if let Some(parent) = parent {
        // Refused only if the span is not recorded.
        let _ = span.set_parent(parent);
    }
    (span, method, route)
}

struct Headers<'a>(&'a HeaderMap);

impl Extractor for Headers<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

/// Records how a request ended. Call inside its span.
fn finished(span: &Span, method: &str, route: &str, response: &Response) {
    let status = response.status();
    span.record("http.response.status_code", i64::from(status.as_u16()));
    if status.is_server_error() {
        span.record("otel.status_code", "ERROR");
    }
    if !status.is_client_error() && !status.is_server_error() {
        return;
    }
    let refusal = response.extensions().get::<Refusal>();
    let code = refusal
        .and_then(|refusal| serde_json::to_value(refusal.0).ok())
        .and_then(|code| code.as_str().map(str::to_owned))
        .unwrap_or_else(|| status.as_u16().to_string());
    span.record("error.type", code.as_str());
    let reason = refusal.map_or("", |refusal| refusal.1);
    macro_rules! failed {
        ($level:ident) => {
            tracing::$level!(name: "http.request.failed", { "http.request.method" = method, "http.route" = route, "http.response.status_code" = status.as_u16(), "error.type" = code.as_str(), "griddle.reason" = reason }, "The request failed")
        };
    }
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        failed!(error);
    } else {
        failed!(warn);
    }
}

/// Wraps every route, static files and errors included.
pub(crate) async fn guard(State(access): State<Access>, req: Request, next: Next) -> Response {
    let checked = access.check(&req);
    let (span, method, route) = request_span(&req, checked.is_ok());
    let mut response = async {
        let response = match checked {
            Ok(()) => next.run(req).await,
            Err(failure) => failure.into_response(),
        };
        finished(&Span::current(), method, &route, &response);
        response
    }
    .instrument(span.clone())
    .await;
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
