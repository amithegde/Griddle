mod access;
mod accounts;
mod analysis;
mod assets;
mod batches;
mod capture;
mod credentials;
mod job_control;
mod jobs;
mod market;
mod orders;
mod positions;
mod roll;
mod secrets;
mod session;
mod sign_in;
mod storage;
mod strip;
mod table;
mod telemetry;
mod trades;
mod valuation;

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Query, Request, State},
    http::{Method, StatusCode, Uri},
    middleware,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use griddle_api::{ApiError, ErrorCode, HealthResponse, routes, telemetry_routes};
use griddle_schwab::{ClientConfig, DpapiStore, MemoryStore};
use serde::de::DeserializeOwned;
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;

pub use access::Access;
pub use assets::Assets;
pub use credentials::load_token;
use session::Session;
pub use telemetry::{Telemetry, read_offline};

type Result<T> = std::result::Result<T, Failure>;

#[derive(Debug)]
struct Failure(StatusCode, ErrorCode, &'static str);

impl Failure {
    fn invalid(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest, message)
    }

    fn missing(message: &'static str) -> Self {
        Self(StatusCode::NOT_FOUND, ErrorCode::NotFound, message)
    }

    /// Refused before anything was claimed or sent; a new preview will do.
    fn stale(message: &'static str) -> Self {
        Self(StatusCode::CONFLICT, ErrorCode::PreviewStale, message)
    }

    fn conflict(message: &'static str) -> Self {
        Self(StatusCode::CONFLICT, ErrorCode::Conflict, message)
    }

    fn method_not_allowed() -> Self {
        Self(
            StatusCode::METHOD_NOT_ALLOWED,
            ErrorCode::InvalidRequest,
            "Method not allowed",
        )
    }

    fn session_unavailable() -> Self {
        Self(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::BrokerUnavailable,
            "Could not verify the option's expiration session",
        )
    }

    fn internal() -> Self {
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::Internal,
            "Host storage or processing failed",
        )
    }
}

/// Why a request was refused: fixed values, which telemetry records.
#[derive(Debug, Clone, Copy)]
struct Refusal(ErrorCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let mut response = (
            self.0,
            Json(ApiError {
                code: self.1,
                message: self.2.into(),
            }),
        )
            .into_response();
        response.extensions_mut().insert(Refusal(self.1, self.2));
        response
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        // The code alone: the message can quote what was stored.
        tracing::error!(name: "storage.failed", { "griddle.sqlite.code" = error.sqlite_error().map_or(0, |error| error.extended_code) }, "Host storage failed");
        Self::internal()
    }
}

impl From<serde_json::Error> for Failure {
    fn from(_: serde_json::Error) -> Self {
        tracing::error!(name: "storage.decode_failed", "Stored data could not be read");
        Self::internal()
    }
}

impl From<griddle_schwab::Error> for Failure {
    fn from(error: griddle_schwab::Error) -> Self {
        use griddle_schwab::Error;
        match error {
            Error::AuthorizationRequired => Self(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::BrokerAuthRequired,
                "Schwab authorization required. Connect using the Schwab button.",
            ),
            Error::RateLimited | Error::Http { status: 429, .. } => Self(
                StatusCode::TOO_MANY_REQUESTS,
                ErrorCode::RateLimited,
                "Schwab rate limit reached",
            ),
            Error::InvalidInput(_) => Self::invalid("Invalid broker request"),
            _ => Self(
                StatusCode::BAD_GATEWAY,
                ErrorCode::BrokerUnavailable,
                "Schwab request failed",
            ),
        }
    }
}

struct Body<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = Failure;

    async fn from_request(req: Request, state: &S) -> Result<Self> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|error| {
                Failure(
                    error.status(),
                    ErrorCode::InvalidRequest,
                    "Invalid or oversized JSON body",
                )
            })
    }
}

struct Params<T>(T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for Params<T> {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, state: &S) -> Result<Self> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| Self(value))
            .map_err(|_| Failure::invalid("Invalid query parameters"))
    }
}

#[derive(Clone)]
pub struct Host(Arc<Inner>);

struct Inner {
    db: storage::Store,
    account: Option<String>,
    config: ClientConfig,
    /// Protected Schwab connection details and callback certificate for this user.
    saved: Option<DpapiStore>,
    integration_secrets: PathBuf,
    session: RwLock<Arc<Session>>,
    sign_ins: sign_in::SignIns,
    tracking: tokio::sync::Mutex<orders::Tracking>,
    /// Held while a batch sends, so that a repeated request reads its outcome.
    batches: tokio::sync::Mutex<()>,
    jobs: [Arc<jobs::Slot>; job_control::JOBS.len()],
    capture_wait: std::sync::Mutex<Option<(griddle_api::JobNeed, i64)>>,
    telemetry: Telemetry,
}

impl Host {
    /// Opens the host, restoring a remembered Schwab session when available.
    pub fn open(
        directory: &Path,
        config: ClientConfig,
        saved: Option<DpapiStore>,
        account: Option<String>,
        telemetry: Telemetry,
    ) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        if account.as_ref().is_some_and(|id| !valid_account(id)) {
            return Err("Invalid account hash".into());
        }
        let db = storage::Store::open(directory)?;
        orders::recover_sends(&db).map_err(|_| "Could not recover order intents")?;
        let cleanup_pending = db.flag(sign_in::SESSION_CLEANUP).unwrap_or(true);
        let store = if cleanup_pending {
            MemoryStore::new(None, None, saved.clone())
        } else {
            MemoryStore::restore(saved.clone())
        };
        let session = Session::new(config.clone(), store)?;
        let host = Self(Arc::new(Inner {
            db,
            account,
            config,
            saved,
            integration_secrets: directory.join("secrets").join("integrations"),
            session: RwLock::new(session),
            sign_ins: sign_in::SignIns::new(cleanup_pending),
            tracking: Default::default(),
            batches: Default::default(),
            jobs: Default::default(),
            capture_wait: Default::default(),
            telemetry,
        }));
        host.restore_capture();
        Ok(host)
    }

    fn telemetry(&self) -> &Telemetry {
        &self.0.telemetry
    }

    /// The API, plus the web app when `assets` holds one.
    pub fn router(&self, access: Access, assets: Assets) -> Router {
        let logins = Router::new()
            .route(routes::SESSION, post(access::session))
            .route(routes::LOGIN_CODE, post(access::login_code))
            .with_state(access.clone());
        Router::new()
            .route(routes::HEALTH, get(health))
            .route(routes::EXPIRATIONS, get(market::expirations))
            .route(routes::OPTION_CHAIN, get(market::chain))
            .route(routes::QUOTES, get(market::quotes))
            .route(routes::ANALYZE, post(analysis::analyze))
            .route(routes::ORDER_PREVIEW, post(orders::preview))
            .route(routes::ORDER_SUBMIT, post(orders::submit))
            .route(routes::ANALYZE_BATCH, post(batches::analyze))
            .route(routes::BATCH_PREVIEW, post(batches::preview))
            .route(routes::BATCH_SUBMIT, post(batches::submit))
            .route("/v1/orders/preview", post(orders::preview))
            .route("/v1/orders/submit", post(orders::submit))
            .route(routes::OPEN_ORDERS, get(orders::open))
            .route(routes::ORDER_HISTORY, get(orders::history))
            .route(routes::CANCEL_ORDER, post(orders::cancel))
            .route(routes::IMPORT_ORDERS, post(orders::import))
            .route(
                routes::STRATEGIES,
                get(trades::strategies).post(trades::save_strategy),
            )
            .route(
                routes::STRATEGY_ACCOUNT,
                post(trades::save_strategy_account),
            )
            .route(
                routes::TRACKED_POSITIONS,
                get(trades::positions).post(trades::create_position),
            )
            .route(routes::ANALYZE_POSITION, post(valuation::analyze))
            .route(routes::ROLL_POSITION, post(roll::roll))
            .route(routes::POSITION_PRICE_HISTORY, get(capture::history))
            .route(routes::ASSIGN_ORDER, post(trades::assign_order))
            .route(
                routes::POSITION_STRATEGY,
                post(trades::save_position_strategy),
            )
            .route(routes::POSITIONS, get(positions::positions))
            .route(
                routes::STRATEGY_GROUPS,
                get(positions::groups).post(positions::create),
            )
            .route(routes::RENAME_STRATEGY_GROUP, post(positions::rename))
            .route(routes::UNGROUP_STRATEGY, post(positions::ungroup))
            .route(
                routes::TOKEN,
                get(session::status)
                    .post(session::set)
                    .delete(session::delete),
            )
            .route(routes::TOKEN_APP, post(session::add_app))
            .route(
                routes::SECRETS,
                get(secrets::list)
                    .post(secrets::save)
                    .delete(secrets::remove),
            )
            .route(routes::TOKEN_AUTO_REFRESH, post(session::set_auto_refresh))
            .route(
                routes::SCHWAB_ACCOUNTS,
                get(accounts::list).post(accounts::select),
            )
            .route(routes::JOBS, get(job_control::list))
            .route(routes::JOB_HISTORY, get(job_control::runs))
            .route(routes::JOB_SCHEDULE, post(job_control::change_schedule))
            .route(routes::RUN_JOB, post(job_control::run))
            .route(routes::RENAME_JOB, post(job_control::rename))
            .route(telemetry_routes::STATUS, get(telemetry::status))
            .route(telemetry_routes::LOGS, get(telemetry::logs))
            .route(telemetry_routes::TRACES, get(telemetry::traces))
            .route(telemetry_routes::TRACE, get(telemetry::trace))
            .route(telemetry_routes::METRICS, get(telemetry::metric_series))
            .route(telemetry_routes::LEVEL, post(telemetry::set_level))
            .route(routes::SIGN_IN_REDIRECT, post(sign_in::redirect))
            .route(
                routes::SCHWAB_CREDENTIALS,
                delete(sign_in::forget_credentials),
            )
            .layer(CompressionLayer::new())
            // Responses carrying credentials or sign-in links stay uncompressed.
            .route(routes::TOKEN_EXPORT, post(session::export))
            .route(routes::SIGN_IN, post(sign_in::start))
            .with_state(self.clone())
            .merge(logins)
            .fallback(move |method: Method, uri: Uri| {
                let assets = assets.clone();
                async move { assets.respond(&method, &uri) }
            })
            .method_not_allowed_fallback(|| async { Failure::method_not_allowed() })
            .layer(DefaultBodyLimit::max(64 * 1024))
            .layer(middleware::from_fn_with_state(access, access::guard))
    }
}

fn valid_account(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub async fn local_listener(addr: SocketAddrV4) -> io::Result<TcpListener> {
    if *addr.ip() != Ipv4Addr::LOCALHOST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Host must bind to 127.0.0.1",
        ));
    }
    TcpListener::bind(addr).await
}

async fn health(State(host): State<Host>) -> Json<HealthResponse> {
    let session = host.session();
    Json(HealthResponse {
        auth: session.auth().await,
        stream: session.stream_status(),
    })
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
