use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Query, State},
    http::{Request, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use griddle_api as api;
use griddle_host::{Access, Assets, Host, Telemetry, load_token, local_listener};
use griddle_pricing as pricing;
use griddle_schwab::{ClientConfig, TokenGrant};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const HOST: &str = "127.0.0.1:17345";
const SYMBOL: &str = "SPXW  300118C05000000";
const CALENDAR_BACK: &str = "SPXW  300125C05000000";
const ORDER_PATH: &str = "/trader/v1/accounts/MockAccount/orders";

const ACCESS: &str = "loopback-only-access";

/// The token JSON as a user would paste it.
fn pasted(access: &str, refresh: Option<&str>, issued: DateTime<Utc>) -> String {
    json!({
        "accessTokenIssued": issued.to_rfc3339(),
        "refreshTokenIssued": issued.to_rfc3339(),
        "tokenDictionary": {
            "accessToken": access, "refreshToken": refresh, "expiresIn": 1800
        }
    })
    .to_string()
}

fn grant(issued: DateTime<Utc>) -> TokenGrant {
    TokenGrant::parse(&pasted(ACCESS, None, issued)).unwrap()
}

mod auto_refresh;
mod batches;
mod jobs;
mod security;
#[cfg(windows)]
mod sign_in;
mod telemetry;
mod valuation;

#[derive(Default)]
enum QuoteMode {
    #[default]
    Available,
    Missing,
    Stale,
    Live,
    Unavailable,
}

#[derive(Default)]
struct Mock {
    db_path: PathBuf,
    requests: AtomicUsize,
    sends: AtomicUsize,
    reads: AtomicUsize,
    multiple_accounts: AtomicBool,
    position_reads: AtomicUsize,
    quote_reads: AtomicUsize,
    hours_reads: AtomicUsize,
    order_reads: AtomicUsize,
    chain_reads: AtomicUsize,
    cancels: AtomicUsize,
    missing_location: AtomicBool,
    show_order: AtomicBool,
    reject_future_history: AtomicBool,
    canceled: AtomicBool,
    cancel_ack_only: AtomicBool,
    early_close: AtomicBool,
    chain_spx_only: AtomicBool,
    /// Lists a whole SPXW chain, slowly, priced at [`CARRY`] and [`skew`].
    chain_priced: AtomicBool,
    hours_unavailable: AtomicBool,
    expirations_unavailable: AtomicBool,
    reject_send: AtomicBool,
    cancel_failure: AtomicUsize,
    hold_next_order_read: AtomicBool,
    order_read_held: tokio::sync::Notify,
    release_order_read: tokio::sync::Notify,
    quote_mode: Mutex<QuoteMode>,
    hold_next_quote: AtomicBool,
    quote_held: tokio::sync::Notify,
    release_quote: tokio::sync::Notify,
    capture_hours: Mutex<Option<bool>>,
    submitted: Mutex<Option<Value>>,
    extra_history_order: Mutex<Option<Value>>,
    captured_send: Mutex<Option<(String, String)>>,
    /// Gives each order an ID of its own, from 71, and takes any contract.
    many_orders: AtomicBool,
    /// With `many_orders`, refuses the send that comes after this many.
    refuse_after: Mutex<Option<usize>>,
    /// The status that an order has by the time it is read, without executions.
    status_on_read: Mutex<Option<&'static str>>,
    /// The first contract of every order sent.
    sent_symbols: Mutex<Vec<String>>,
    bearers: Mutex<Vec<String>>,
    refreshes: AtomicUsize,
    hold_next_refresh: AtomicBool,
    refresh_held: tokio::sync::Notify,
    release_refresh: tokio::sync::Notify,
    /// The form of the last token request.
    token_form: Mutex<std::collections::BTreeMap<String, String>>,
    refuse_token: AtomicBool,
    /// Fails order reads with a body no one may repeat.
    fail_order_reads: AtomicBool,
    /// Fails token requests with this status and OAuth error, likewise.
    token_failure: Mutex<Option<(u16, &'static str)>>,
}

/// What a broker might echo in an error: none of it may be kept or shown.
const BROKER_TEXT: &str = "PRIVATE-BROKER-TEXT MockAccount loopback-only-access \
    pasted-refresh-grant pasted-app-key pasted-app-secret";

fn broker_failure(status: u16, error: &str) -> Response {
    (
        StatusCode::from_u16(status).unwrap(),
        Json(json!({"error": error, "error_description": BROKER_TEXT})),
    )
        .into_response()
}

struct Fixture {
    directory: TempDir,
    config: ClientConfig,
    mock: Arc<Mock>,
    token: String,
    server: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let mock = Arc::new(Mock {
            db_path: directory.path().to_owned(),
            ..Mock::default()
        });
        let app = Router::new()
            .route("/trader/v1/accounts/accountNumbers", get(accounts))
            .route("/trader/v1/accounts/MockAccount", get(positions))
            .route(ORDER_PATH, post(send).get(history))
            .route(
                "/trader/v1/accounts/OtherAccount/orders",
                post(send).get(history),
            )
            .route(
                "/trader/v1/accounts/MockAccount/orders/71",
                get(read_order).delete(cancel),
            )
            .route(
                "/trader/v1/accounts/MockAccount/orders/{id}",
                get(read_order),
            )
            .route("/marketdata/v1/quotes", get(quotes))
            .route("/marketdata/v1/expirationchain", get(expirations))
            .route("/marketdata/v1/chains", get(chains))
            .route("/marketdata/v1/markets", get(hours))
            .route("/v1/oauth/token", post(refresh))
            .layer(middleware::from_fn_with_state(mock.clone(), count_requests))
            .with_state(mock.clone());
        let listener = local_listener("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let config = ClientConfig {
            rest_base: base.parse().unwrap(),
            oauth_base: base.parse().unwrap(),
            ..ClientConfig::default()
        };
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let token = load_token(directory.path()).unwrap();
        assert_eq!(load_token(directory.path()).unwrap(), token);
        Self {
            directory,
            config,
            mock,
            token,
            server,
        }
    }

    /// A host with no token, as it starts.
    fn open(&self, config: ClientConfig) -> Host {
        let off = Telemetry::off();
        Host::open(self.directory.path(), config, None, None, off).unwrap()
    }

    /// A host holding a fresh token that cannot be refreshed.
    async fn host(&self) -> Host {
        let host = self.open(self.config.clone());
        host.connect(grant(Utc::now()), None).await.unwrap();
        host
    }

    fn access(&self) -> Access {
        Access::new(HOST.parse().unwrap(), &self.token)
    }

    fn router(&self, host: &Host) -> Router {
        host.router(self.access(), Assets::default())
    }

    fn request(&self, path: &str, body: Option<Value>) -> Request<Body> {
        make_request(path, Some(HOST), Some(&self.token), body)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn count_requests(
    State(mock): State<Arc<Mock>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    mock.requests.fetch_add(1, Ordering::SeqCst);
    if let Some(value) = request.headers().get(header::AUTHORIZATION) {
        let value = value.to_str().unwrap().to_owned();
        mock.bearers.lock().unwrap().push(value);
    }
    next.run(request).await
}

async fn refresh(State(mock): State<Arc<Mock>>, form: String) -> Response {
    mock.refreshes.fetch_add(1, Ordering::SeqCst);
    *mock.token_form.lock().unwrap() = url::form_urlencoded::parse(form.as_bytes())
        .into_owned()
        .collect();
    if mock.hold_next_refresh.swap(false, Ordering::SeqCst) {
        mock.refresh_held.notify_one();
        mock.release_refresh.notified().await;
    }
    if let Some((status, error)) = *mock.token_failure.lock().unwrap() {
        return broker_failure(status, error);
    }
    if mock.refuse_token.load(Ordering::SeqCst) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"invalid_client"})),
        )
            .into_response();
    }
    Json(json!({
        "access_token": "refreshed-access", "refresh_token": "refreshed-refresh",
        "expires_in": 1800, "token_type": "Bearer"
    }))
    .into_response()
}

async fn accounts(State(mock): State<Arc<Mock>>) -> Json<Value> {
    mock.reads.fetch_add(1, Ordering::SeqCst);
    let mut accounts = vec![json!({"accountNumber":"12345678","hashValue":"MockAccount"})];
    if mock.multiple_accounts.load(Ordering::SeqCst) {
        accounts.push(json!({"accountNumber":"87654321","hashValue":"OtherAccount"}));
    }
    Json(json!(accounts))
}

async fn send(
    State(mock): State<Arc<Mock>>,
    uri: axum::http::Uri,
    Json(body): Json<Value>,
) -> Response {
    let committed = database(&mock.db_path)
        .query_row(
            "SELECT state,body FROM order_intents JOIN order_history USING(id) WHERE phase='sending'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the send attempt and history must be committed before broker contact");
    *mock.captured_send.lock().unwrap() = Some(committed);
    let symbol = body["orderLegCollection"][0]["instrument"]["symbol"].clone();
    let many = mock.many_orders.load(Ordering::SeqCst);
    assert!(many || symbol == SYMBOL, "{symbol}");
    let earlier = {
        let mut sent = mock.sent_symbols.lock().unwrap();
        sent.push(symbol.as_str().unwrap().to_owned());
        sent.len() - 1
    };
    let id = if many { 71 + earlier } else { 71 };
    let mut order = body;
    order["enteredTime"] = json!(Utc::now().to_rfc3339());
    order["orderId"] = json!(id);
    order["status"] = json!("WORKING");
    order["filledQuantity"] = json!(1);
    let quantity = order["orderLegCollection"][0]["quantity"].as_u64().unwrap();
    order["remainingQuantity"] = json!(quantity - 1);
    for (index, leg) in order["orderLegCollection"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        leg["legId"] = json!(index + 1);
    }
    order["orderActivityCollection"] = json!([{
        "activityId": 314, "executionType":"FILL", "executionLegs":[
            {"legId":1, "quantity":1, "price":9.95, "time":Utc::now().to_rfc3339()}
        ]
    }]);
    *mock.submitted.lock().unwrap() = Some(order);
    mock.sends.fetch_add(1, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let refused = *mock.refuse_after.lock().unwrap() == Some(earlier);
    if refused || mock.reject_send.load(Ordering::SeqCst) {
        (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({
            "errors":[{"message":format!("Buying power too low for MockAccount. Authorization: Bearer loopback-only-access. {}", "extra ".repeat(100))}],
            "access_token":"this-field-is-private"
        }))).into_response()
    } else if mock.missing_location.load(Ordering::SeqCst) {
        StatusCode::CREATED.into_response()
    } else {
        (
            StatusCode::CREATED,
            [(header::LOCATION, format!("{}/{id}", uri.path()))],
        )
            .into_response()
    }
}

async fn history(
    State(mock): State<Arc<Mock>>,
    Query(query): Query<std::collections::BTreeMap<String, String>>,
) -> Response {
    mock.reads.fetch_add(1, Ordering::SeqCst);
    if mock.fail_order_reads.load(Ordering::SeqCst) {
        return broker_failure(500, "server_error");
    }
    let end = chrono::DateTime::parse_from_rfc3339(&query["toEnteredTime"]).unwrap();
    if mock.reject_future_history.load(Ordering::SeqCst) && end > Utc::now() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if !mock.show_order.load(Ordering::SeqCst) {
        return Json(json!([])).into_response();
    }
    let range = chrono::DateTime::parse_from_rfc3339(&query["fromEnteredTime"]).unwrap()..=end;
    let submitted = mock.submitted.lock().unwrap();
    let extra = mock.extra_history_order.lock().unwrap();
    let orders: Vec<_> = submitted
        .iter()
        .chain(extra.iter())
        .filter(|order| {
            order["enteredTime"].as_str().is_none_or(|time| {
                range.contains(&chrono::DateTime::parse_from_rfc3339(time).unwrap())
            })
        })
        .collect();
    Json(json!(orders)).into_response()
}

async fn read_order(State(mock): State<Arc<Mock>>) -> Response {
    mock.order_reads.fetch_add(1, Ordering::SeqCst);
    if mock.fail_order_reads.load(Ordering::SeqCst) {
        return broker_failure(500, "server_error");
    }
    let mut order = mock.submitted.lock().unwrap().as_ref().unwrap().clone();
    if mock.canceled.load(Ordering::SeqCst) {
        order["status"] = json!("CANCELED");
    }
    if let Some(status) = *mock.status_on_read.lock().unwrap() {
        order["status"] = json!(status);
        order["filledQuantity"] = json!(0);
        order["orderActivityCollection"] = json!([]);
    }
    if mock.hold_next_order_read.swap(false, Ordering::SeqCst) {
        mock.order_read_held.notify_one();
        mock.release_order_read.notified().await;
    }
    Json(order).into_response()
}

async fn cancel(State(mock): State<Arc<Mock>>) -> StatusCode {
    mock.cancels.fetch_add(1, Ordering::SeqCst);
    if let Ok(status) = StatusCode::from_u16(mock.cancel_failure.swap(0, Ordering::SeqCst) as u16) {
        return status;
    }
    if !mock.cancel_ack_only.load(Ordering::SeqCst) {
        mock.canceled.store(true, Ordering::SeqCst);
    }
    StatusCode::NO_CONTENT
}

async fn quotes(State(mock): State<Arc<Mock>>) -> Response {
    mock.quote_reads.fetch_add(1, Ordering::SeqCst);
    if mock.hold_next_quote.swap(false, Ordering::SeqCst) {
        mock.quote_held.notify_one();
        mock.release_quote.notified().await;
    }
    let mut data = json!({
        "$SPX":{"symbol":"$SPX","realtime":true,"quote":{"lastPrice":5000.0,"quoteTime":1}},
        SYMBOL:{"symbol":SYMBOL,"realtime":false,"quote":{"bidPrice":9.0,"askPrice":11.0,"volatility":20.0,"delta":-999.0,"gamma":-999.0,"vega":1.5,"totalVolume":12,"openInterest":-1}},
        "SPXW  300125C05000000":{"symbol":"SPXW  300125C05000000","realtime":false,"quote":{"bidPrice":11.0,"askPrice":13.0,"volatility":22.0}}
    });
    match *mock.quote_mode.lock().unwrap() {
        QuoteMode::Missing => {
            data.as_object_mut().unwrap().remove(SYMBOL);
        }
        QuoteMode::Stale => {
            data[SYMBOL]["realtime"] = json!(true);
            data[SYMBOL]["quote"]["quoteTime"] = json!(1);
            data[SYMBOL]["quote"]["bidPrice"] = json!(19.0);
            data[SYMBOL]["quote"]["askPrice"] = json!(21.0);
        }
        QuoteMode::Live => {
            let at = Utc::now().timestamp_millis();
            for symbol in [SYMBOL, CALENDAR_BACK] {
                data[symbol]["realtime"] = json!(true);
                data[symbol]["quote"]["quoteTime"] = json!(at);
            }
        }
        QuoteMode::Unavailable => return StatusCode::NOT_FOUND.into_response(),
        QuoteMode::Available => {}
    }
    Json(data).into_response()
}

async fn expirations(State(mock): State<Arc<Mock>>) -> Response {
    if mock.expirations_unavailable.load(Ordering::SeqCst) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Schwab may still list an expiry that passed at midnight in New York.
    let yesterday = Utc::now()
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive()
        .pred_opt()
        .unwrap()
        .to_string();
    let mut list = json!([
        {"expirationDate":yesterday,"daysToExpiration":0,"expirationType":"W","standard":true,"optionRoots":"SPXW","settlementType":"P"},
        {"expirationDate":"2030-01-17","daysToExpiration":29,"expirationType":"W","standard":true},
        {"expirationDate":"2030-01-18","daysToExpiration":30,"expirationType":"S","standard":true,"optionRoots":"SPX","settlementType":"A"},
        {"expirationDate":"2030-01-18","daysToExpiration":30,"expirationType":"S","standard":true,"optionRoots":["SPX","SPXW"],"settlementType":"P"}
    ]);
    if mock.chain_priced.load(Ordering::SeqCst) {
        list.as_array_mut().unwrap().push(json!(
            {"expirationDate":"2030-01-25","daysToExpiration":37,"expirationType":"W","standard":true,"optionRoots":"SPXW","settlementType":"P"}
        ));
    }
    Json(json!({"expirationList":list})).into_response()
}

const CARRY: pricing::Rates = pricing::Rates {
    risk_free: 0.045,
    dividend: 0.0,
};
/// 2030-01-18 and 2030-01-25 at 16:00 ET.
const NEAR_CLOSE: i64 = 1_895_000_400_000;
const FAR_CLOSE: i64 = NEAR_CLOSE + 7 * 86_400_000;

fn skew(strike: f64) -> f64 {
    0.2 - (strike - 5000.0) * 0.000_02
}

fn priced_chain(date: &str) -> Value {
    let close = if date == "2030-01-18" {
        NEAR_CLOSE
    } else {
        FAR_CLOSE
    };
    let code = date[2..].replace('-', "");
    let key = format!("{date}:30");
    let years = pricing::years_to_expiry(Utc::now().timestamp_millis(), close);
    let side = |letter: char, right: &str, side: pricing::Side| {
        (2000..=10_000)
            .step_by(50)
            .map(|strike| {
                let price = pricing::black_scholes(
                    pricing::Valuation {
                        side,
                        spot: 5000.0,
                        strike: f64::from(strike),
                        years,
                        rates: CARRY,
                    },
                    skew(f64::from(strike)),
                )
                .unwrap() as f64
                    / pricing::POINT_SCALE as f64;
                let row = json!({
                    "symbol":format!("SPXW  {code}{letter}{:08}", strike * 1000), "optionRoot":"SPXW",
                    "putCall":right,"strikePrice":strike,"expirationDate":date,
                    "settlementType":"P","multiplier":100,"bid":price - 0.05,"ask":price + 0.05
                });
                (strike.to_string(), json!([row]))
            })
            .collect::<serde_json::Map<_, _>>()
    };
    json!({
        "symbol":"$SPX","status":"SUCCESS","underlyingPrice":5000.0,
        "callExpDateMap":{&key:side('C', "CALL", pricing::Side::Call)},
        "putExpDateMap":{&key:side('P', "PUT", pricing::Side::Put)}
    })
}

async fn chains(
    State(mock): State<Arc<Mock>>,
    Query(query): Query<std::collections::BTreeMap<String, String>>,
) -> Json<Value> {
    mock.chain_reads.fetch_add(1, Ordering::SeqCst);
    if mock.chain_priced.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        return Json(priced_chain(&query["fromDate"]));
    }
    let row = |root: &str, right: &str, side: char, settlement: &str| {
        json!({
            "symbol":format!("{root:6}300118{side}05000000"), "optionRoot":root,
            "putCall":right,"strikePrice":5000.0,"expirationDate":"2030-01-18",
            "settlementType":settlement,"multiplier":100,"mark":10.0,"volatility":18.5
        })
    };
    let rows = |right, side| {
        let mut rows = vec![row("SPX", right, side, "A")];
        if !mock.chain_spx_only.load(Ordering::SeqCst) {
            rows.push(row("SPXW", right, side, "P"));
        }
        rows
    };
    Json(json!({
        "symbol":"$SPX","status":"SUCCESS","underlyingPrice":5000.0,
        "callExpDateMap":{"2030-01-18:30":{"5000":rows("CALL", 'C')}},
        "putExpDateMap":{"2030-01-18:30":{"5000":rows("PUT", 'P')}}
    }))
}

async fn hours(
    State(mock): State<Arc<Mock>>,
    Query(query): Query<std::collections::BTreeMap<String, String>>,
) -> Response {
    mock.hours_reads.fetch_add(1, Ordering::SeqCst);
    if mock.hours_unavailable.load(Ordering::SeqCst) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let date = &query["date"];
    if let Some(open) = *mock.capture_hours.lock().unwrap()
        && *date
            == Utc::now()
                .with_timezone(&chrono_tz::America::New_York)
                .date_naive()
                .to_string()
    {
        let day = date.parse::<chrono::NaiveDate>().unwrap();
        let eastern = chrono_tz::America::New_York;
        let time = |h, m, s, ms| {
            use chrono::TimeZone;
            eastern
                .from_local_datetime(&day.and_hms_milli_opt(h, m, s, ms).unwrap())
                .single()
                .unwrap()
                .to_rfc3339()
        };
        let book = if open {
            json!({"isOpen":true,"sessionHours":{"regularMarket":[{
                "start":time(0,0,0,0),"end":time(23,59,59,999)
            }]}})
        } else {
            json!({"isOpen":false})
        };
        return Json(json!({"option":{"IND":book,"EQO":book},"equity":{"EQ":book}}))
            .into_response();
    }
    if date == "2030-01-21" {
        return Json(json!({"option":{"IND":{"isOpen":false}},"equity":{"EQ":{"isOpen":false}}}))
            .into_response();
    }
    let close = if mock.early_close.load(Ordering::SeqCst) {
        "13:15"
    } else {
        "16:15"
    };
    let session = json!({"isOpen":true,"sessionHours":{"regularMarket":[{
        "start":format!("{date}T09:30:00-05:00"), "end":format!("{date}T{close}:00-05:00")
    }]}});
    Json(json!({"option":{"IND":session,"EQO":session},"equity":{"EQ":session}})).into_response()
}

async fn positions(State(mock): State<Arc<Mock>>) -> Json<Value> {
    mock.position_reads.fetch_add(1, Ordering::SeqCst);
    Json(
        json!({"securitiesAccount":{"accountNumber":"mock","positions":[{
            "instrument":{"symbol":SYMBOL,"assetType":"OPTION","underlyingSymbol":"$SPX"},
            "longQuantity":3.0,"shortQuantity":0,"averagePrice":10.0,"marketValue":3000.0
        }]}}),
    )
}

fn make_request(
    path: &str,
    host: Option<&str>,
    token: Option<&str>,
    body: Option<Value>,
) -> Request<Body> {
    let mut req = Request::builder()
        .uri(path)
        .method(if body.is_some() { "POST" } else { "GET" });
    if let Some(host) = host {
        req = req.header(header::HOST, host);
    }
    if let Some(token) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(body) = body {
        req = req.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    req.body(body).unwrap()
}

async fn request(app: &Router, req: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4_000_000).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

async fn ok(app: &Router, req: Request<Body>) -> Value {
    let (status, body) = request(app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn rest_responses_negotiate_gzip_and_preserve_the_json_contract() {
    use std::io::Read;

    use flate2::read::GzDecoder;

    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    for (path, body, expected) in [
        (api::routes::HEALTH, None, StatusCode::OK),
        (
            api::routes::ANALYZE,
            Some(json!({})),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, plain) = request(&app, fixture.request(path, body.clone())).await;
        assert_eq!(status, expected);
        for (accept, compressed) in [("gzip", true), ("gzip;q=0, identity", false)] {
            let mut req = fixture.request(path, body.clone());
            req.headers_mut()
                .insert(header::ACCEPT_ENCODING, accept.parse().unwrap());
            let response = app.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), expected);
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_TYPE], "application/json");
            assert_eq!(headers[header::CACHE_CONTROL], "no-store");
            assert_eq!(headers[header::VARY], "accept-encoding");
            assert_eq!(
                headers
                    .get(header::CONTENT_ENCODING)
                    .map(|value| value.to_str().unwrap()),
                compressed.then_some("gzip"),
            );
            let bytes = to_bytes(response.into_body(), 4_000_000).await.unwrap();
            let decoded = if compressed {
                let mut decoded = Vec::new();
                GzDecoder::new(bytes.as_ref())
                    .read_to_end(&mut decoded)
                    .unwrap();
                decoded
            } else {
                bytes.to_vec()
            };
            assert_eq!(serde_json::from_slice::<Value>(&decoded).unwrap(), plain);
        }
    }
}

fn ticket() -> Value {
    json!({"symbol":"SPX","legs":[{"symbol":SYMBOL,"quantity":1,"instruction":"buyToOpen"}],
        "quantity":3,"limit":{"effect":"debit","price":100_000},"timeInForce":"day"})
}

async fn preview(app: &Router, fixture: &Fixture) -> String {
    preview_mode(app, fixture, "live").await
}

async fn preview_mode(app: &Router, fixture: &Fixture, mode: &str) -> String {
    let mut trade = json!({"mode": mode});
    if mode == "paper" {
        let (status, strategy) = request(
            app,
            fixture.request(
                api::routes::STRATEGIES,
                Some(json!({"name":format!("Paper {}", uuid::Uuid::new_v4())})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{strategy}");
        trade["strategyId"] = strategy["strategyId"].clone();
    }
    let (status, body) = request(
        app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket(),"trade":trade})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["maxLoss"]["cents"], 300_000);
    assert_eq!(body["netDebitCents"], 300_000);
    body["previewId"].as_str().unwrap().to_owned()
}

fn submit(fixture: &Fixture, preview: &str, key: &str) -> Request<Body> {
    fixture.request(
        api::routes::ORDER_SUBMIT,
        Some(json!({"previewId":preview,"idempotencyKey":key})),
    )
}

#[tokio::test]
async fn changing_the_default_account_invalidates_unbound_live_reviews_but_keeps_position_routing()
{
    let fixture = Fixture::new().await;
    fixture.mock.multiple_accounts.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let path = api::routes::SCHWAB_ACCOUNTS;
    let (status, list) = request(&app, fixture.request(path, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        list,
        json!({"accounts":[{"id":"MockAccount","lastFour":"5678"},{"id":"OtherAccount","lastFour":"4321"}],"defaultId":"MockAccount","locked":false,"automatic":true})
    );
    let choose = |id| fixture.request(path, Some(json!({"accountId":id})));
    assert_eq!(
        request(&app, choose("Unlinked")).await.0,
        StatusCode::BAD_REQUEST
    );
    let review = || {
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket(),"trade":{"mode":"live"}})),
        )
    };
    let (_, first_review) = request(&app, review()).await;
    assert_eq!(first_review["accountLastFour"], "5678");
    let original_review = preview(&app, &fixture).await;
    let (status, position) = request(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name":"Original account position","symbol":"SPX","mode":"live"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{position}");
    let (_, holdings) = request(&app, fixture.request(api::routes::POSITIONS, None)).await;
    let (status, group) = request(&app, fixture.request(api::routes::STRATEGY_GROUPS,
        Some(json!({"name":"Original account group","positionIds":[holdings["positions"][0]["positionId"]]})))).await;
    assert_eq!(status, StatusCode::OK, "{group}");
    assert_eq!(
        request(&app, choose("OtherAccount")).await.0,
        StatusCode::OK
    );
    let (_, groups) = request(&app, fixture.request(api::routes::STRATEGY_GROUPS, None)).await;
    assert_eq!(groups["groups"][0]["legs"], group["group"]["legs"]);
    assert_eq!(groups["groups"][0]["legs"].as_array().unwrap().len(), 1);
    let (_, new_review) = request(&app, review()).await;
    assert_eq!(new_review["accountLastFour"], "4321");
    let (_, error) = request(&app, submit(&fixture, &original_review, "stale-default")).await;
    assert_eq!(
        error["message"],
        "The default Schwab account changed. Try again."
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    let (status, pinned) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket":ticket(),"trade":{"mode":"live","positionId":position["positionId"]}
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pinned}");
    assert_eq!(pinned["accountLastFour"], "5678");
    let (status, sent) = request(
        &app,
        submit(
            &fixture,
            pinned["previewId"].as_str().unwrap(),
            "original-account",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
    drop(app);
    let app = fixture.router(&fixture.host().await);
    let (_, after_restart) = request(&app, fixture.request(path, None)).await;
    assert_eq!(after_restart["defaultId"], "OtherAccount");
}

#[tokio::test]
async fn strategy_mapping_routes_new_trades_and_does_not_reassign_existing_positions() {
    let fixture = Fixture::new().await;
    fixture.mock.multiple_accounts.store(true, Ordering::SeqCst);
    let host = fixture.host().await;
    let app = fixture.router(&host);
    let (status, strategy) = request(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"name":"Mapped strategy"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = &strategy["strategyId"];
    let choose = |account| {
        fixture.request(
            api::routes::STRATEGY_ACCOUNT,
            Some(json!({"strategyId":id,"account":account})),
        )
    };
    let review = |position: Option<&Value>| {
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket":ticket(),"trade":{"mode":"live","strategyId":id,"positionId":position}
            })),
        )
    };
    assert_eq!(
        request(&app, choose(json!({"kind":"linked","accountId":"Unknown"})))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, mapped) = request(
        &app,
        choose(json!({"kind":"linked","accountId":"OtherAccount"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{mapped}");
    assert_eq!(mapped["accountId"], "OtherAccount");
    let (_, renamed) = request(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"strategyId":id,"name":"Renamed strategy"})),
        ),
    )
    .await;
    assert_eq!(renamed["accountId"], "OtherAccount");
    let (status, draft) = request(&app, review(None)).await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["accountLastFour"], "4321");
    let (status, default) = request(
        &app,
        fixture.request(
            api::routes::SCHWAB_ACCOUNTS,
            Some(json!({"accountId":"MockAccount"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(default["automatic"], false);
    let (status, sent) = request(
        &app,
        submit(
            &fixture,
            draft["previewId"].as_str().unwrap(),
            "strategy-override",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let db = database(fixture.directory.path());
    let routed: String = db
        .query_row(
            "SELECT account FROM broker_links WHERE order_id=?1",
            [sent["order"]["orderId"].as_str().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(routed, "OtherAccount");
    let (status, position) = request(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name":"Pinned position","symbol":"SPX","mode":"live","strategyId":id})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{position}");
    let (_, before_change) = request(&app, review(None)).await;
    let (status, cleared) = request(&app, choose(json!({"kind":"default"}))).await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert!(cleared["accountId"].is_null());
    let (_, stale) = request(
        &app,
        submit(
            &fixture,
            before_change["previewId"].as_str().unwrap(),
            "stale-strategy",
        ),
    )
    .await;
    assert_eq!(stale["code"], "previewStale");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
    let (_, standalone) = request(&app, review(None)).await;
    assert_eq!(standalone["accountLastFour"], "5678");
    let (_, pinned) = request(&app, review(Some(&position["positionId"]))).await;
    assert_eq!(pinned["accountLastFour"], "4321");

    assert_eq!(
        request(
            &app,
            choose(json!({"kind":"linked","accountId":"OtherAccount"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    fixture
        .mock
        .multiple_accounts
        .store(false, Ordering::SeqCst);
    host.connect(grant(Utc::now()), None).await.unwrap();
    let (status, error) = request(&app, review(None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("strategy's Schwab account is unavailable")
    );
    let (status, error) = request(&app, fixture.request(api::routes::TRACKED_POSITIONS,
        Some(json!({"name":"Unavailable account position","symbol":"SPX","mode":"live","strategyId":id})))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{error}");
}

#[tokio::test]
async fn a_market_calendar_requires_live_quotes_and_sends_a_day_order_without_a_price() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let mut market = ticket();
    market["execution"] = json!("market");
    market["limit"] = Value::Null;
    market["legs"] = json!([
        {"symbol":SYMBOL,"quantity":1,"instruction":"sellToOpen"},
        {"symbol":CALENDAR_BACK,"quantity":1,"instruction":"buyToOpen"}
    ]);
    let review = |order: &Value| {
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":order,"trade":{"mode":"live"}})),
        )
    };
    for (field, value) in [
        ("timeInForce", json!("gtc")),
        ("limit", ticket()["limit"].clone()),
        ("execution", Value::Null),
    ] {
        let mut refused = market.clone();
        refused[field] = value;
        assert_eq!(
            request(&app, review(&refused)).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (status, refused) = request(&app, review(&market)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refused["message"],
        "Reviewing a market order requires live or stale bid and ask quotes for every leg"
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);

    // A new session has its own quote cache and can see the live book.
    drop(app);
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Live;
    let app = fixture.router(&fixture.host().await);
    let analysis = ok(
        &app,
        fixture.request(
            api::routes::ANALYZE,
            Some(json!({
                "symbol":"SPX","legs":market["legs"],"quantity":3
            })),
        ),
    )
    .await;
    assert_eq!(analysis["naturalDebitCents"], 120_000);
    let preview = ok(&app, review(&market)).await;
    assert_eq!(
        preview["marketEstimate"],
        json!({"effect":"debit","price":40_000})
    );
    assert_eq!(preview["netDebitCents"], analysis["naturalDebitCents"]);
    assert_eq!(preview["ticket"]["limit"], Value::Null);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    let id = preview["previewId"].as_str().unwrap();
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let placed = ok(&app, submit(&fixture, id, "day-market")).await;
    assert_eq!(placed["order"]["submissionState"], "unknown");
    assert_eq!(placed["order"]["brokerOrderType"], "MARKET");
    assert_eq!(placed["order"]["brokerDuration"], "DAY");
    {
        let wire = fixture.mock.submitted.lock().unwrap();
        let wire = wire.as_ref().unwrap();
        assert_eq!(wire["orderType"], "MARKET");
        assert_eq!(wire["complexOrderStrategyType"], "CALENDAR");
        assert_eq!(wire["orderLegCollection"].as_array().unwrap().len(), 2);
        assert!(wire.get("price").is_none());
    }
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let orders = ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(orders["orders"][0]["submissionState"], "accepted");
    assert_eq!(orders["orders"][0]["brokerOrderId"], "71");
    let replay = ok(&app, submit(&fixture, id, "day-market")).await;
    assert_eq!(replay["order"]["brokerOrderId"], "71");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_paper_market_fill_uses_the_executable_price_frozen_by_review() {
    let fixture = Fixture::new().await;
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Live;
    let app = fixture.router(&fixture.host().await);
    let strategy = ok(
        &app,
        fixture.request(api::routes::STRATEGIES, Some(json!({"name":"Day markets"}))),
    )
    .await;
    let mut market = ticket();
    market["execution"] = json!("market");
    market["limit"] = Value::Null;
    let preview = ok(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket": market, "trade": {"mode":"paper","strategyId":strategy["strategyId"]}
            })),
        ),
    )
    .await;
    let id = preview["previewId"].as_str().unwrap();
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Stale;
    let placed = ok(&app, submit(&fixture, id, "paper-day-market")).await;
    assert_eq!(placed["order"]["averageFillPrice"], 110_000);
    assert_eq!(placed["order"]["filledQuantity"], 3);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_955_dollar_limit_keeps_its_9_55_point_price_in_a_gtc_order() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let mut limit = ticket();
    limit["limit"]["price"] = json!(95_500);
    limit["quantity"] = json!(1);
    limit["timeInForce"] = json!("gtc");
    let preview = ok(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket":limit,"trade":{"mode":"live"}
            })),
        ),
    )
    .await;
    assert_eq!(preview["netDebitCents"], 95_500);
    let id = preview["previewId"].as_str().unwrap();
    let placed = ok(&app, submit(&fixture, id, "gtc-955-limit")).await;
    assert_eq!(placed["order"]["brokerPrice"], 95_500);
    let wire = fixture.mock.submitted.lock().unwrap();
    let wire = wire.as_ref().unwrap();
    assert_eq!(wire["duration"], "GOOD_TILL_CANCEL");
    assert_eq!(wire["price"], 9.55);
}

#[tokio::test]
async fn imported_market_orders_keep_no_limit_even_when_read_from_old_storage() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let entered = Utc::now() - chrono::Duration::minutes(1);
    *fixture.mock.extra_history_order.lock().unwrap() = Some(json!({
        "orderId":191,"status":"FILLED","enteredTime":entered,
        "orderType":"MARKET","duration":"DAY","quantity":1,"filledQuantity":1,
        "orderLegCollection":[{"quantity":1,"instruction":"BUY_TO_OPEN",
            "instrument":{"assetType":"OPTION","symbol":SYMBOL}}]
    }));
    let from = entered
        .with_timezone(&chrono_tz::America::New_York)
        .format("%Y-%m-%d")
        .to_string();
    let imported = ok(
        &app,
        fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from":from}))),
    )
    .await;
    let imported = &imported["orders"][0];
    assert_eq!(imported["ticket"]["execution"], "market");
    assert_eq!(imported["ticket"]["limit"], Value::Null);

    let db = database(fixture.directory.path());
    let id = imported["orderId"].as_str().unwrap();
    let body: String = db
        .query_row("SELECT body FROM order_history WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    let mut legacy: Value = serde_json::from_str(&body).unwrap();
    legacy["ticket"]
        .as_object_mut()
        .unwrap()
        .remove("execution");
    legacy["ticket"]["limit"] = json!({"effect":"debit","price":0});
    db.execute(
        "UPDATE order_history SET body=?1 WHERE id=?2",
        [legacy.to_string().as_str(), id],
    )
    .unwrap();
    let history = ok(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    let order = &history["orders"][0];
    assert_eq!(order["orderId"], id);
    assert_eq!(order["ticket"]["execution"], "market");
    assert_eq!(order["ticket"]["limit"], Value::Null);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auth_host_and_body_limits_apply_at_ingress() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    for (authority, bearer, expected) in [
        (None, Some(fixture.token.as_str()), "invalidHost"),
        (
            Some("localhost:17345"),
            Some(fixture.token.as_str()),
            "invalidHost",
        ),
        (
            Some("127.0.0.1:8182"),
            Some(fixture.token.as_str()),
            "invalidHost",
        ),
        (Some(HOST), None, "unauthorized"),
        (Some(HOST), Some("incorrect"), "unauthorized"),
    ] {
        let (_, body) = request(
            &app,
            make_request(api::routes::HEALTH, authority, bearer, None),
        )
        .await;
        assert_eq!(body["code"], expected);
    }
    for name in [header::HOST, header::AUTHORIZATION] {
        let mut req = fixture.request(api::routes::HEALTH, None);
        let value = req.headers()[&name].clone();
        req.headers_mut().append(name, value);
        let (status, _) = request(&app, req).await;
        assert!(matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED
        ));
    }
    let response = app
        .clone()
        .oneshot(fixture.request(api::routes::HEALTH, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    let (status, _) = request(
        &app,
        fixture.request(
            api::routes::ORDER_SUBMIT,
            Some(json!({"idempotencyKey":"a".repeat(70_000)})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(
        local_listener("127.0.0.2:0".parse().unwrap())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn concurrent_submits_claim_once_and_bind_the_key() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let first = preview(&app, &fixture).await;
    let second = preview(&app, &fixture).await;
    let (left, right) = tokio::join!(
        request(&app, submit(&fixture, &first, "same-key")),
        request(&app, submit(&fixture, &first, "same-key")),
    );
    assert_eq!(left.0, StatusCode::OK);
    assert_eq!(right.0, StatusCode::OK);
    assert_eq!(left.1["order"]["orderId"], right.1["order"]["orderId"]);
    for (preview, key) in [(&first, "different-key"), (&second, "same-key")] {
        let (status, _) = request(&app, submit(&fixture, preview, key)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
    let sent = fixture.mock.submitted.lock().unwrap().clone().unwrap();
    assert_eq!(sent["duration"], "DAY");
    assert_eq!(sent["orderLegCollection"][0]["quantity"], 3);
    assert_eq!(sent["price"], 10.0);
}

#[tokio::test]
async fn paper_replay_survives_restart_without_broker_requests() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let (status, refusal) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket(),"trade":{"mode":"paper"}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
    assert_eq!(
        refusal["message"],
        "Select a strategy or position for the paper order"
    );
    let frozen = preview_mode(&app, &fixture, "paper").await;
    let other = preview_mode(&app, &fixture, "paper").await;
    let (_, first) = request(&app, submit(&fixture, &frozen, "dry-key")).await;
    assert_eq!(first["order"]["submissionState"], "paper");
    assert_eq!(first["order"]["tradeMode"], "paper");
    assert_eq!(first["order"]["filledQuantity"], 3);
    assert_eq!(first["order"]["brokerOrderId"], Value::Null);
    assert!(first["positionId"].as_str().unwrap().starts_with("pos_"));
    assert_eq!(first["order"]["positionId"], first["positionId"]);
    assert_eq!(first["order"]["orderRole"], "opening");
    drop(app);
    let app = fixture.router(&fixture.host().await);
    let (_, replayed) = request(&app, submit(&fixture, &frozen, "dry-key")).await;
    assert_eq!(first, replayed);
    // A preview from the earlier run is bound to a token that is gone.
    let (status, _) = request(&app, submit(&fixture, &other, "another-dry-key")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, canceled) = request(
        &app,
        fixture.request(
            api::routes::CANCEL_ORDER,
            Some(json!({"orderId":first["order"]["orderId"]})),
        ),
    )
    .await;
    assert_eq!(canceled["cancellationState"], "rejected");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.mock.reads.load(Ordering::SeqCst), 0);
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn paper_position_keeps_strategy_identity_and_closes_across_multiple_orders() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let (_, strategy) = request(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"name": "Index hedges"})),
        ),
    )
    .await;
    let strategy_id = strategy["strategyId"].as_str().unwrap();
    assert!(strategy_id.starts_with("strat_"));
    let (status, empty) = request(&app, fixture.request(api::routes::TRACKED_POSITIONS,
        Some(json!({"name":"Index position","symbol":"SPX","mode":"paper","strategyId":strategy_id})))).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    let position_id = empty["positionId"].as_str().unwrap();
    assert!(position_id.starts_with("pos_"));
    assert_eq!(empty["orders"], json!([]));
    let (_, opening) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket(), "trade":{"mode":"paper","positionId":position_id}})),
        ),
    )
    .await;
    assert_eq!(opening["trade"]["role"], "opening");
    assert_eq!(opening["trade"]["strategyId"], strategy_id);
    let (_, recorded) = request(
        &app,
        submit(&fixture, opening["previewId"].as_str().unwrap(), "open"),
    )
    .await;
    assert_eq!(recorded["positionId"], position_id);
    let change_strategy = |strategy: Option<&str>| {
        fixture.request(
            api::routes::POSITION_STRATEGY,
            Some(json!({"positionId": position_id, "strategyId": strategy})),
        )
    };
    ok(&app, change_strategy(None)).await;
    let review = |strategy: Option<&str>| {
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket": ticket(),
                "trade": {"mode": "paper", "positionId": position_id, "strategyId": strategy}
            })),
        )
    };
    assert_eq!(
        request(&app, review(Some(strategy_id))).await.0,
        StatusCode::CONFLICT
    );
    let preview_without_strategy = ok(&app, review(None)).await;
    ok(&app, change_strategy(Some(strategy_id))).await;
    let (status, _) = request(
        &app,
        submit(
            &fixture,
            preview_without_strategy["previewId"].as_str().unwrap(),
            "stale-strategy",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, renamed) = request(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"strategyId":strategy_id,"name":"Index protection"})),
        ),
    )
    .await;
    assert_eq!(renamed["strategyId"], strategy_id);
    assert_eq!(renamed["name"], "Index protection");
    let opening_before_close = ok(&app, review(None)).await;

    let mut closing = ticket();
    closing["legs"][0]["instruction"] = json!("sellToClose");
    closing["limit"]["effect"] = json!("credit");
    for (key, quantity, remaining) in [("close-one", 1, 2), ("close-two", 2, 0)] {
        closing["quantity"] = json!(quantity);
        let (status, preview) = request(&app, fixture.request(api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":closing, "trade":{"mode":"paper","role":"closing","positionId":position_id}})))).await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let (status, closed) = request(
            &app,
            submit(&fixture, preview["previewId"].as_str().unwrap(), key),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{closed}");
        assert_eq!(closed["positionId"], position_id);
        let (_, positions) =
            request(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await;
        let position = &positions[0];
        assert_eq!(position["strategyId"], strategy_id);
        if remaining == 0 {
            assert_eq!(position["state"], "closed");
            assert_eq!(position["contracts"], json!([]));
            assert_eq!(position["orders"].as_array().unwrap().len(), 3);
        } else {
            assert_eq!(position["state"], "open");
            assert_eq!(position["contracts"][0]["quantity"], remaining);
        }
    }
    let (status, _) = request(&app, fixture.request(api::routes::ORDER_PREVIEW,
        Some(json!({"ticket":closing, "trade":{"mode":"paper","role":"closing","positionId":position_id}})))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, error) = request(&app, review(None)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (status, error) = request(
        &app,
        submit(
            &fixture,
            opening_before_close["previewId"].as_str().unwrap(),
            "after-close",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    let (status, error) = request(&app, change_strategy(None)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_live_order_keeps_its_optional_strategy_and_role_until_it_is_assigned() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let (_, strategy) = request(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"name": "Later assignment"})),
        ),
    )
    .await;
    let strategy_id = &strategy["strategyId"];
    let (status, reviewed) = request(&app, fixture.request(api::routes::ORDER_PREVIEW,
        Some(json!({"ticket":ticket(),"trade":{"mode":"live","role":"adjustment","strategyId":strategy_id}})))).await;
    assert_eq!(status, StatusCode::OK, "{reviewed}");
    assert_eq!(reviewed["trade"]["positionId"], Value::Null);
    let (status, result) = request(
        &app,
        submit(
            &fixture,
            reviewed["previewId"].as_str().unwrap(),
            "standalone",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["positionId"], Value::Null);
    assert_eq!(&result["order"]["strategyId"], strategy_id);
    assert_eq!(result["order"]["orderRole"], "adjustment");
    let (_, before_assignment) =
        request(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await;
    assert_eq!(before_assignment, json!([]));

    let (_, empty) = request(&app, fixture.request(api::routes::TRACKED_POSITIONS,
        Some(json!({"name":"Tracked later","symbol":"SPX","mode":"live","strategyId":strategy_id})))).await;
    let (status, assigned) = request(
        &app,
        fixture.request(
            api::routes::ASSIGN_ORDER,
            Some(json!({"positionId":empty["positionId"],"orderId":result["order"]["orderId"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{assigned}");
    assert_eq!(assigned["orders"][0]["role"], "adjustment");
    assert_eq!(
        assigned["orders"][0]["order"]["positionId"],
        empty["positionId"]
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn imported_child_spread_is_deduplicated_and_can_be_assigned_to_a_live_position() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let entered = Utc::now() - chrono::Duration::minutes(1);
    *fixture.mock.extra_history_order.lock().unwrap() = Some(json!({
        "orderId":91,"status":"FILLED","enteredTime":entered,
        "childOrderStrategies":[{
            "orderId":92,"status":"FILLED","enteredTime":entered,
            "orderType":"NET_DEBIT","price":1.05,"duration":"DAY",
            "complexOrderStrategyType":"VERTICAL","quantity":2,"filledQuantity":2,"remainingQuantity":0,
            "orderLegCollection":[
                {"quantity":2,"instruction":"BUY_TO_OPEN","instrument":{"assetType":"OPTION","symbol":SYMBOL}},
                {"quantity":2,"instruction":"SELL_TO_OPEN","instrument":{"assetType":"OPTION","symbol":"SPXW  300118C05100000"}}
            ]
        }]
    }));
    let from = entered
        .with_timezone(&chrono_tz::America::New_York)
        .format("%Y-%m-%d")
        .to_string();
    let import = || fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from":from})));
    let (status, first) = request(&app, import()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["orders"].as_array().unwrap().len(), 1);
    let order = &first["orders"][0];
    assert_eq!(order["brokerOrderId"], "92");
    assert_eq!(order["filledQuantity"], 2);
    assert_eq!(order["schwabStrategyType"], "VERTICAL");
    assert_eq!(order["brokerPrice"], 10_500);
    assert_eq!(order["imported"], true);
    let (status, position) = request(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name":"Imported vertical","symbol":"SPX","mode":"live"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{position}");
    let (status, mapped) = request(&app, fixture.request(api::routes::ASSIGN_ORDER,
        Some(json!({"positionId":position["positionId"],"orderId":order["orderId"],"role":"opening"})))).await;
    assert_eq!(status, StatusCode::OK, "{mapped}");
    assert_eq!(mapped["state"], "open");
    assert_eq!(mapped["contracts"].as_array().unwrap().len(), 2);
    let (status, repeated) = request(&app, import()).await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    let mut assigned_order = first;
    assigned_order["orders"][0]["positionId"] = position["positionId"].clone();
    assigned_order["orders"][0]["orderRole"] = json!("opening");
    assert_eq!(assigned_order, repeated);
    let (_, history) = request(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    assert_eq!(history["orders"].as_array().unwrap().len(), 1);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_stop_for_a_held_live_option_sends_the_trigger_and_no_limit() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    fixture.mock.many_orders.store(true, Ordering::SeqCst);
    let entered = Utc::now() - chrono::Duration::minutes(1);
    *fixture.mock.extra_history_order.lock().unwrap() = Some(json!({
        "orderId": 92, "status":"FILLED", "enteredTime":entered,
        "orderType":"LIMIT", "duration":"DAY", "price":10.0,
        "quantity":1,"filledQuantity":1,"remainingQuantity":0,
        "orderLegCollection":[{
            "quantity":1,"instruction":"BUY_TO_OPEN","instrument":{"assetType":"OPTION","symbol":SYMBOL}
        }]
    }));
    let date = entered
        .with_timezone(&chrono_tz::America::New_York)
        .format("%Y-%m-%d")
        .to_string();
    let imported = ok(
        &app,
        fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from":date}))),
    )
    .await;
    let position = ok(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name":"Option with a stop","symbol":"SPX","mode":"live"})),
        ),
    )
    .await;
    let position_id = &position["positionId"];
    let assigned = ok(
        &app,
        fixture.request(
            api::routes::ASSIGN_ORDER,
            Some(json!({"positionId":position_id,"orderId":imported["orders"][0]["orderId"]})),
        ),
    )
    .await;
    assert_eq!(assigned["state"], "open");

    let mut stop = ticket();
    stop["quantity"] = json!(1);
    stop["execution"] = json!("stop");
    stop["limit"] = Value::Null;
    stop["stopPrice"] = json!(75_000);
    stop["legs"][0]["instruction"] = json!("sellToClose");
    let review = |ticket: &Value, mode: &str| {
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":ticket,"trade":{"mode":mode,"positionId":position_id}})),
        )
    };
    assert_eq!(
        request(&app, review(&stop, "paper")).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut missing_trigger = stop.clone();
    missing_trigger["stopPrice"] = Value::Null;
    assert_eq!(
        request(&app, review(&missing_trigger, "live")).await.0,
        StatusCode::BAD_REQUEST
    );
    let reviewed = ok(&app, review(&stop, "live")).await;
    assert_eq!(reviewed["ticket"]["stopPrice"], 75_000);
    assert_eq!(reviewed["trade"]["role"], "closing");
    assert!(reviewed["netDebitCents"].is_null());
    assert!(
        reviewed["warnings"]
            .to_string()
            .contains("Live bid and ask quotes are unavailable")
    );
    let mut crossed = stop.clone();
    crossed["stopPrice"] = json!(110_000);
    let crossed = ok(&app, review(&crossed, "live")).await;
    assert!(
        crossed["warnings"]
            .to_string()
            .contains("could trigger as soon as Schwab accepts it")
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    ok(
        &app,
        submit(
            &fixture,
            reviewed["previewId"].as_str().unwrap(),
            "single-stop",
        ),
    )
    .await;
    let wire = fixture.mock.submitted.lock().unwrap();
    let wire = wire.as_ref().unwrap();
    assert_eq!(wire["orderType"], "STOP");
    assert_eq!(wire["stopPrice"], 7.5);
    assert!(wire.get("price").is_none());
    assert_eq!(
        wire["orderLegCollection"][0]["instruction"],
        "SELL_TO_CLOSE"
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn incomplete_terminal_executions_block_close_and_cannot_mark_a_position_closed() {
    for (opening_fills, closing_units, closing_fills) in [(2, 2, 1), (1, 1, 1)] {
        let fixture = Fixture::new().await;
        let app = fixture.router(&fixture.host().await);
        fixture.mock.show_order.store(true, Ordering::SeqCst);
        let entered = Utc::now() - chrono::Duration::minutes(1);
        let broker_order = |id: i64, instruction: &str, filled: u32, observed: u32| {
            json!({
                "orderId": id, "status": "FILLED", "enteredTime": entered, "orderType": "LIMIT",
                "price": 10, "duration": "DAY", "quantity": filled, "filledQuantity": filled,
                "remainingQuantity": 0,
                "orderLegCollection": [{
                    "legId": 1, "quantity": filled, "instruction": instruction,
                    "instrument": {"assetType": "OPTION", "symbol": SYMBOL}
                }],
                "orderActivityCollection": [{
                    "activityId": id, "executionType": "FILL",
                    "executionLegs": [{"legId": 1, "quantity": observed, "price": 10}]
                }]
            })
        };
        *fixture.mock.extra_history_order.lock().unwrap() = Some(json!({
            "orderId": 90, "status": "FILLED", "childOrderStrategies": [
                broker_order(91, "BUY_TO_OPEN", 2, opening_fills),
                broker_order(92, "SELL_TO_CLOSE", closing_units, closing_fills)
            ]
        }));
        let from = entered
            .with_timezone(&chrono_tz::America::New_York)
            .format("%Y-%m-%d")
            .to_string();
        let (status, imported) = request(
            &app,
            fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from": from}))),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{imported}");
        let (_, position) = request(
            &app,
            fixture.request(
                api::routes::TRACKED_POSITIONS,
                Some(json!({"name": "Incomplete executions", "symbol": "SPX", "mode": "live"})),
            ),
        )
        .await;
        let mut tracked = position.clone();
        for (broker_id, role) in [("91", "opening"), ("92", "closing")] {
            let order = imported["orders"]
                .as_array()
                .unwrap()
                .iter()
                .find(|order| order["brokerOrderId"] == broker_id)
                .unwrap();
            let (status, result) = request(&app, fixture.request(api::routes::ASSIGN_ORDER,
                Some(json!({"positionId": position["positionId"], "orderId": order["orderId"], "role": role})))).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            tracked = result;
        }
        assert_eq!(tracked["state"], "unknown");
        assert_eq!(tracked["contracts"], Value::Null);

        let mut closing = ticket();
        closing["legs"][0]["instruction"] = json!("sellToClose");
        closing["limit"]["effect"] = json!("credit");
        closing["quantity"] = json!(1);
        let (status, response) = request(&app, fixture.request(api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":closing, "trade":{"mode":"live","role":"closing","positionId":position["positionId"]}})))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{response}");
        assert_eq!(response["message"], "Position fills are incomplete");
        assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn a_pending_close_blocks_a_second_submit_and_moving_its_opening_order() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let entered = Utc::now() - chrono::Duration::minutes(1);
    *fixture.mock.extra_history_order.lock().unwrap() = Some(json!({
        "orderId": 90, "status": "FILLED", "enteredTime": entered,
        "orderType": "LIMIT", "price": 10, "duration": "DAY", "quantity": 2,
        "filledQuantity": 2, "remainingQuantity": 0, "orderLegCollection": [{
            "quantity": 2, "instruction": "BUY_TO_OPEN",
            "instrument": {"assetType": "OPTION", "symbol": SYMBOL}
        }]
    }));
    let from = entered
        .with_timezone(&chrono_tz::America::New_York)
        .date_naive();
    let imported = ok(
        &app,
        fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from": from}))),
    )
    .await;
    let opening = &imported["orders"][0]["orderId"];
    let create = |name, symbol, mode| {
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({"name": name, "symbol": symbol, "mode": mode})),
        )
    };
    let source = ok(&app, create("First position", "SPX", "live")).await;
    let target = ok(&app, create("Second position", "SPX", "live")).await;
    let assign = |position: &Value, order: &Value| {
        fixture.request(
            api::routes::ASSIGN_ORDER,
            Some(json!({"positionId": position["positionId"], "orderId": order})),
        )
    };
    for (name, symbol, mode) in [
        ("Other underlying", "QQQ", "live"),
        ("Paper", "SPX", "paper"),
    ] {
        let mismatched = ok(&app, create(name, symbol, mode)).await;
        assert_eq!(
            request(&app, assign(&mismatched, opening)).await.0,
            StatusCode::CONFLICT
        );
    }
    let mismatched = ok(&app, create("Other account", "SPX", "live")).await;
    database(fixture.directory.path())
        .execute(
            "UPDATE tracked_positions SET account='OtherMockAccount' WHERE id=?1",
            [mismatched["positionId"].as_str().unwrap()],
        )
        .unwrap();
    assert_eq!(
        request(&app, assign(&mismatched, opening)).await.0,
        StatusCode::CONFLICT
    );
    ok(&app, assign(&target, opening)).await;
    let position = ok(&app, assign(&source, opening)).await;
    assert_eq!(position["contracts"][0]["quantity"], 2);

    let review = |quantity, position_id: Value| {
        let mut closing = ticket();
        closing["legs"][0]["instruction"] = json!("sellToClose");
        closing["limit"]["effect"] = json!("credit");
        closing["quantity"] = json!(quantity);
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket": closing,
                "trade": {"mode": "live", "positionId": position_id}
            })),
        )
    };
    let unassigned = ok(&app, review(2, Value::Null)).await;
    assert!(
        unassigned["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("pending orders"))
    );
    let (status, _) = request(&app, review(3, source["positionId"].clone())).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let first = ok(&app, review(2, source["positionId"].clone())).await;
    let second = ok(&app, review(2, source["positionId"].clone())).await;
    let sent = ok(
        &app,
        submit(
            &fixture,
            first["previewId"].as_str().unwrap(),
            "first-close",
        ),
    )
    .await;
    let (status, rejected) = request(
        &app,
        submit(
            &fixture,
            second["previewId"].as_str().unwrap(),
            "second-close",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    let closing = &sent["order"]["orderId"];
    for order in [opening, closing] {
        assert_eq!(
            request(&app, assign(&target, order)).await.0,
            StatusCode::CONFLICT
        );
    }
    {
        let mut submitted = fixture.mock.submitted.lock().unwrap();
        let order = submitted.as_mut().unwrap();
        order["status"] = json!("FILLED");
        order["filledQuantity"] = json!(2);
        order["remainingQuantity"] = json!(0);
        order["orderActivityCollection"][0]["executionLegs"][0]["quantity"] = json!(2);
    }
    let positions = ok(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await;
    assert!(positions.as_array().unwrap().iter().any(|position| {
        position["positionId"] == source["positionId"] && position["state"] == "closed"
    }));
    for order in [opening, closing] {
        assert_eq!(
            request(&app, assign(&target, order)).await.0,
            StatusCode::CONFLICT
        );
    }
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_terminal_order_with_late_executions_is_read_again_until_its_fills_match() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let position = ok(
        &app,
        fixture.request(
            api::routes::TRACKED_POSITIONS,
            Some(json!({
                "name": "Late executions", "symbol": "SPX", "mode": "live"
            })),
        ),
    )
    .await;
    let review = ok(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket": ticket(), "trade": {"mode": "live", "positionId": position["positionId"]}
            })),
        ),
    )
    .await;
    ok(
        &app,
        submit(
            &fixture,
            review["previewId"].as_str().unwrap(),
            "opening-late",
        ),
    )
    .await;
    {
        let mut submitted = fixture.mock.submitted.lock().unwrap();
        let order = submitted.as_mut().unwrap();
        order["status"] = json!("FILLED");
        order["filledQuantity"] = json!(3);
        order["remainingQuantity"] = json!(0);
    }
    let tracked = || fixture.request(api::routes::TRACKED_POSITIONS, None);
    let incomplete = ok(&app, tracked()).await;
    assert_eq!(incomplete[0]["state"], "unknown");
    {
        let mut submitted = fixture.mock.submitted.lock().unwrap();
        submitted.as_mut().unwrap()["orderActivityCollection"][0]["executionLegs"][0]["quantity"] =
            json!(3);
    }
    drop(app);
    let app = fixture.router(&fixture.host().await);
    let complete = ok(&app, tracked()).await;
    assert_eq!(complete[0]["state"], "open");
    assert_eq!(complete[0]["contracts"][0]["quantity"], 3);
    drop(app);
    let app = fixture.router(&fixture.host().await);
    assert_eq!(ok(&app, tracked()).await, complete);
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn unknown_gtc_outcome_is_reconciled_and_never_resent() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let mut gtc = ticket();
    gtc["timeInForce"] = json!("gtc");
    let (status, preview) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":gtc,"trade":{"mode":"live"}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["ticket"]["timeInForce"], "gtc");
    let id = preview["previewId"].as_str().unwrap();
    let (_, unknown) = request(&app, submit(&fixture, id, "unknown-key")).await;
    assert_eq!(unknown["order"]["submissionState"], "unknown");
    assert_eq!(unknown["order"]["ticket"]["timeInForce"], "gtc");
    let (_, replayed) = request(&app, submit(&fixture, id, "unknown-key")).await;
    assert_eq!(unknown, replayed);
    let (_, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(open["orders"][0]["submissionState"], "unknown");
    let set_duration = |duration| {
        fixture.mock.submitted.lock().unwrap().as_mut().unwrap()["duration"] = duration;
    };
    assert_eq!(
        fixture.mock.submitted.lock().unwrap().as_ref().unwrap()["duration"],
        "GOOD_TILL_CANCEL"
    );
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let from = (Utc::now() - chrono::Duration::days(1))
        .with_timezone(&chrono_tz::America::New_York)
        .format("%Y-%m-%d")
        .to_string();
    let (status, imported) = request(
        &app,
        fixture.request(api::routes::IMPORT_ORDERS, Some(json!({"from": from}))),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{imported}");
    assert_eq!(imported["orders"], json!([]));
    assert_eq!(imported["skipped"], 1);
    drop(app);
    for duration in [Value::Null, json!("DAY")] {
        set_duration(duration);
        let app = fixture.router(&fixture.host().await);
        let (_, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
        assert_eq!(open["orders"][0]["submissionState"], "unknown");
    }
    set_duration(json!("GOOD_TILL_CANCEL"));
    let app = fixture.router(&fixture.host().await);
    let (_, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    let order = &open["orders"][0];
    assert_eq!(order["brokerOrderId"], "71");
    assert_eq!(order["submissionState"], "accepted");
    assert_eq!(order["fills"][0]["price"], 99_500);
    assert_eq!(order["averageFillPrice"], 99_500);
    let (_, canceled) = request(
        &app,
        fixture.request(
            api::routes::CANCEL_ORDER,
            Some(json!({"orderId":order["orderId"]})),
        ),
    )
    .await;
    assert_eq!(canceled["cancellationState"], "confirmed");
    assert_eq!(canceled["order"]["fills"], order["fills"]);
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 1);
}

fn database(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path.join("griddle.sqlite3")).unwrap()
}

fn set_unknown_times(fixture: &Fixture, id: &Value, attempted_at: i64, first_absence: Option<i64>) {
    let state = json!({"Unknown":{"attempted_at":attempted_at,"first_absence":first_absence}});
    database(fixture.directory.path())
        .execute(
            "UPDATE order_intents SET state=?1 WHERE id=?2 AND phase='unknown'",
            (state.to_string(), id.as_str().unwrap()),
        )
        .unwrap();
}

#[tokio::test]
async fn clock_skew_in_the_lookback_cannot_reject_a_working_order() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let preview = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &preview, "clock-skew")).await;
    let now = Utc::now().timestamp_millis();
    let attempted_at = now - 700_000;
    set_unknown_times(
        &fixture,
        &result["order"]["orderId"],
        attempted_at,
        Some(now - 350_000),
    );
    fixture.mock.submitted.lock().unwrap().as_mut().unwrap()["enteredTime"] = json!(
        chrono::DateTime::from_timestamp_millis(attempted_at - 24 * 60 * 60 * 1_000)
            .unwrap()
            .to_rfc3339()
    );
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let (status, result) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        result["orders"][0]["submissionState"], "unknown",
        "{result}"
    );
}

#[tokio::test]
async fn older_unlinked_twins_do_not_block_a_unique_adoption() {
    for use_future_time in [false, true] {
        let fixture = Fixture::new().await;
        fixture.mock.missing_location.store(true, Ordering::SeqCst);
        let app = fixture.router(&fixture.host().await);
        let id = preview(&app, &fixture).await;
        let (_, submitted) = request(&app, submit(&fixture, &id, "new-order")).await;
        let now = Utc::now();
        let attempted_at = now.timestamp_millis() - 60_000;
        set_unknown_times(&fixture, &submitted["order"]["orderId"], attempted_at, None);

        let mut new = fixture.mock.submitted.lock().unwrap().take().unwrap();
        let mut older = new.clone();
        older["orderId"] = json!(70);
        older["enteredTime"] = json!((now - chrono::Duration::hours(4)).to_rfc3339());
        *fixture.mock.extra_history_order.lock().unwrap() = Some(older);
        let entered_at = if use_future_time {
            now + chrono::Duration::minutes(30)
        } else {
            chrono::DateTime::from_timestamp_millis(attempted_at - 120_000).unwrap()
        };
        new["enteredTime"] = json!(entered_at.to_rfc3339());
        *fixture.mock.submitted.lock().unwrap() = Some(new);
        fixture.mock.show_order.store(true, Ordering::SeqCst);

        let (status, result) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(
            result["orders"][0]["submissionState"], "accepted",
            "{result}"
        );
        assert_eq!(result["orders"][0]["brokerOrderId"], "71");
    }
}

#[tokio::test]
async fn history_fallback_can_adopt_but_cannot_prove_absence() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    fixture
        .mock
        .reject_future_history
        .store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let id = preview(&app, &fixture).await;
    let (_, submitted) = request(&app, submit(&fixture, &id, "history-fallback")).await;
    let now = Utc::now().timestamp_millis();
    set_unknown_times(
        &fixture,
        &submitted["order"]["orderId"],
        now - 700_000,
        Some(now - 350_000),
    );

    let (status, result) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["orders"][0]["submissionState"], "unknown",
        "{result}"
    );
    drop(app);

    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let (status, result) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["orders"][0]["submissionState"], "accepted",
        "{result}"
    );
    assert_eq!(result["orders"][0]["brokerOrderId"], "71");
}

/// Rewrites a stored JSON body the way an earlier version of the host saved it.
fn strip_stored(fixture: &Fixture, table: &str, object: Option<&str>, fields: &[&str]) {
    let db = database(fixture.directory.path());
    let body: String = db
        .query_row(&format!("SELECT body FROM {table}"), [], |row| row.get(0))
        .unwrap();
    let mut body: Value = serde_json::from_str(&body).unwrap();
    let target = match object {
        Some(name) => &mut body[name],
        None => &mut body,
    };
    for field in fields {
        assert!(
            target.as_object_mut().unwrap().remove(*field).is_some(),
            "{table} has no {field}"
        );
    }
    db.execute(&format!("UPDATE {table} SET body=?1"), [body.to_string()])
        .unwrap();
}

#[tokio::test]
async fn an_unknown_order_saved_by_an_earlier_version_is_still_listed_and_tracked() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let preview = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &preview, "old-shape")).await;
    assert_eq!(result["order"]["submissionState"], "unknown");
    drop(app);
    strip_stored(&fixture, "previews", Some("response"), &["reviewExpiresAt"]);
    strip_stored(&fixture, "previews", None, &["session"]);
    strip_stored(&fixture, "order_history", None, &["cancelable"]);

    let app = fixture.router(&fixture.host().await);
    for path in [api::routes::OPEN_ORDERS, api::routes::ORDER_HISTORY] {
        let (status, body) = request(&app, fixture.request(path, None)).await;
        assert_eq!(status, StatusCode::OK, "{path} {body}");
        assert_eq!(body["orders"][0]["submissionState"], "unknown");
    }
    drop(app);
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let (status, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(status, StatusCode::OK, "{open}");
    assert_eq!(open["orders"][0]["brokerOrderId"], "71");
    assert_eq!(open["orders"][0]["submissionState"], "accepted");
}

#[tokio::test]
async fn history_stays_available_after_the_clock_moves_back() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let preview = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &preview, "clock-back")).await;
    set_unknown_times(
        &fixture,
        &result["order"]["orderId"],
        Utc::now().timestamp_millis() + 60_000,
        None,
    );
    let (status, result) = request(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["orders"][0]["submissionState"], "unknown");
}

#[tokio::test]
async fn later_identical_order_owned_by_another_intent_cannot_block_absence() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let first = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &first, "unlinked")).await;
    let local = &result["order"]["orderId"];
    let now = Utc::now().timestamp_millis();
    set_unknown_times(&fixture, local, now - 700_000, Some(now - 350_000));
    fixture.mock.missing_location.store(false, Ordering::SeqCst);
    let second = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &second, "linked")).await;
    assert_eq!(result["order"]["brokerOrderId"], "71");
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let (status, result) = request(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let absent = result["orders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|order| order["orderId"] == *local)
        .unwrap();
    assert_eq!(absent["submissionState"], "rejected");
    assert!(absent["brokerOrderId"].is_null());
}

#[tokio::test]
async fn cancel_retries_after_throttling_an_ambiguous_response_and_restart() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let preview = preview(&app, &fixture).await;
    let (_, submitted) = request(&app, submit(&fixture, &preview, "cancel")).await;
    let id = &submitted["order"]["orderId"];
    let cancel = || fixture.request(api::routes::CANCEL_ORDER, Some(json!({"orderId":id})));
    for (code, state) in [(429, "rejected"), (408, "unknown"), (503, "unknown")] {
        fixture.mock.cancel_failure.store(code, Ordering::SeqCst);
        let (_, result) = request(&app, cancel()).await;
        assert_eq!(result["cancellationState"], state);
    }
    drop(app);
    database(fixture.directory.path())
        .execute(
            "UPDATE order_intents SET cancel_state='sending' WHERE id=?1",
            [id.as_str().unwrap()],
        )
        .unwrap();
    let app = fixture.router(&fixture.host().await);
    let (_, result) = request(&app, cancel()).await;
    assert_eq!(result["cancellationState"], "confirmed");
    let (_, result) = request(&app, cancel()).await;
    assert_eq!(result["cancellationState"], "confirmed");
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn a_rejected_repeat_cancel_preserves_broker_pending_cancel() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let preview = preview(&app, &fixture).await;
    let (_, submitted) = request(&app, submit(&fixture, &preview, "cancel-pending")).await;
    let id = &submitted["order"]["orderId"];
    let cancel = || fixture.request(api::routes::CANCEL_ORDER, Some(json!({"orderId":id})));

    fixture.mock.cancel_ack_only.store(true, Ordering::SeqCst);
    let (_, first) = request(&app, cancel()).await;
    assert_eq!(first["cancellationState"], "pending");
    assert_eq!(first["order"]["status"], "working");

    fixture.mock.submitted.lock().unwrap().as_mut().unwrap()["status"] = json!("PENDING_CANCEL");
    fixture.mock.cancel_failure.store(400, Ordering::SeqCst);
    let (_, repeated) = request(&app, cancel()).await;
    assert_eq!(repeated["order"]["status"], "pendingCancel", "{repeated}");
    assert_eq!(repeated["cancellationState"], "pending");
    assert!(repeated["order"]["statusMessage"].is_null());
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 2);

    let (_, tracked) = request(&app, cancel()).await;
    assert_eq!(tracked["cancellationState"], "pending");
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn retry_can_send_while_the_rejected_cancel_is_being_checked() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let id = preview(&app, &fixture).await;
    let (_, submitted) = request(&app, submit(&fixture, &id, "cancel-retry")).await;
    let id = &submitted["order"]["orderId"];
    let cancel = || fixture.request(api::routes::CANCEL_ORDER, Some(json!({"orderId": id})));

    fixture.mock.cancel_failure.store(400, Ordering::SeqCst);
    fixture
        .mock
        .hold_next_order_read
        .store(true, Ordering::SeqCst);
    let first = tokio::spawn({
        let app = app.clone();
        let req = cancel();
        async move { request(&app, req).await }
    });
    tokio::time::timeout(
        Duration::from_secs(3),
        fixture.mock.order_read_held.notified(),
    )
    .await
    .unwrap();
    let stored: String = database(fixture.directory.path())
        .query_row(
            "SELECT cancel_state FROM order_intents WHERE id=?1",
            [id.as_str().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    fixture.mock.cancel_ack_only.store(true, Ordering::SeqCst);
    fixture.mock.submitted.lock().unwrap().as_mut().unwrap()["status"] = json!("PENDING_CANCEL");
    let (_, retry) = request(&app, cancel()).await;
    fixture.mock.release_order_read.notify_one();
    let (_, first) = first.await.unwrap();

    assert_eq!(stored, "rejected");
    assert_eq!(retry["order"]["status"], "pendingCancel", "{retry}");
    assert_eq!(first["order"]["status"], "pendingCancel", "{first}");
    assert_eq!(first["cancellationState"], "pending", "{first}");
    let (_, tracked) = request(&app, cancel()).await;
    assert_eq!(tracked["cancellationState"], "pending", "{tracked}");
    assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn broker_rejection_details_are_bounded_redacted_and_persisted() {
    let fixture = Fixture::new().await;
    fixture.mock.reject_send.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let preview_id = preview(&app, &fixture).await;
    let (_, result) = request(&app, submit(&fixture, &preview_id, "rejected")).await;
    let message = result["order"]["statusMessage"].as_str().unwrap();
    assert!(message.starts_with("Buying power too low"));
    assert!(message.chars().count() <= 240);
    for private in [
        "MockAccount",
        "loopback-only-access",
        "this-field-is-private",
    ] {
        assert!(!message.contains(private));
    }
    let (_, replay) = request(&app, submit(&fixture, &preview_id, "rejected")).await;
    assert_eq!(replay, result);

    fixture.mock.reject_send.store(false, Ordering::SeqCst);
    let preview_id = preview(&app, &fixture).await;
    request(&app, submit(&fixture, &preview_id, "status-description")).await;
    let mut wire = fixture.mock.submitted.lock().unwrap().take().unwrap();
    wire["status"] = json!("REJECTED");
    wire["statusDescription"] =
        json!("Trading disabled for accountNumber=00987654321.\nContact support.");
    *fixture.mock.submitted.lock().unwrap() = Some(wire);
    let (_, tracked) = request(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    let message = tracked["orders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|order| order["brokerOrderId"] == "71")
        .unwrap()["statusMessage"]
        .as_str()
        .unwrap();
    assert!(message.contains("Trading disabled"));
    assert!(!message.contains("00987654321"));
    assert!(!message.contains('\n'));
}

#[tokio::test]
async fn pre_send_failures_persist_the_reason_for_rejection() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let auth = preview(&app, &fixture).await;
    let invalid = preview(&app, &fixture).await;
    let allowed = preview(&app, &fixture).await;
    let throttled = preview(&app, &fixture).await;
    drop(app);

    database(fixture.directory.path())
        .execute(
            "UPDATE previews SET body=json_set(body, '$.account', 'invalid/account') WHERE id=?1",
            [&invalid],
        )
        .unwrap();
    let host = async |issued, config| {
        let host = fixture.open(config);
        host.connect(grant(issued), None).await.unwrap();
        let app = fixture.router(&host);
        // Carry the earlier previews into this session to reach the send itself.
        let (_, status) = request(&app, fixture.request(api::routes::TOKEN, None)).await;
        database(fixture.directory.path())
            .execute(
                "UPDATE previews SET body=json_set(body, '$.session', ?1)",
                [status["connectionId"].as_str().unwrap()],
            )
            .unwrap();
        app
    };
    let assert_rejected = async |app: &Router, id: &str, key: &str, reason: &str| {
        let (_, rejected) = request(app, submit(&fixture, id, key)).await;
        assert_eq!(
            rejected["order"]["submissionState"], "rejected",
            "{rejected}"
        );
        assert_eq!(rejected["order"]["statusMessage"], reason, "{rejected}");
        let (_, replay) = request(app, submit(&fixture, id, key)).await;
        assert_eq!(replay, rejected);
    };
    let expired = host(
        Utc::now() - chrono::Duration::hours(1),
        fixture.config.clone(),
    )
    .await;
    assert_rejected(&expired, &auth, "expired", "Schwab authorization required").await;
    drop(expired);

    let limited = host(
        Utc::now(),
        ClientConfig {
            mutations_per_account_per_minute: 1,
            ..fixture.config.clone()
        },
    )
    .await;
    let (_, accepted) = request(&limited, submit(&fixture, &allowed, "allowed")).await;
    assert_eq!(accepted["order"]["submissionState"], "accepted");
    assert_rejected(
        &limited,
        &invalid,
        "invalid",
        "invalid Schwab input: invalid account hash",
    )
    .await;
    assert_rejected(
        &limited,
        &throttled,
        "limit",
        "Schwab rate budget exhausted",
    )
    .await;
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn preview_warns_when_a_quote_cannot_supply_the_market_check() {
    let fixture = Fixture::new().await;
    let unknown = "Could not check against market with the available quotes";
    let old = "The limit was checked against old quotes, so the market may have moved";
    for (mode, expected) in [
        (QuoteMode::Missing, unknown),
        (QuoteMode::Stale, old),
        (QuoteMode::Unavailable, unknown),
    ] {
        *fixture.mock.quote_mode.lock().unwrap() = mode;
        let app = fixture.router(&fixture.host().await);
        let (status, preview) = request(
            &app,
            fixture.request(
                api::routes::ORDER_PREVIEW,
                Some(json!({"ticket":ticket(),"trade":{"mode":"live"}})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["warnings"][0], expected, "{preview}");
    }
}

#[tokio::test]
async fn old_quotes_give_a_market_estimate_without_allowing_a_paper_fill() {
    let fixture = Fixture::new().await;
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Stale;
    let app = fixture.router(&fixture.host().await);
    let strategy = ok(
        &app,
        fixture.request(
            api::routes::STRATEGIES,
            Some(json!({"strategyId":null,"name":"Old quotes"})),
        ),
    )
    .await;
    let trade = json!({"mode":"paper","strategyId":strategy["strategyId"]});
    let limit = ticket();
    let analysis = ok(
        &app,
        fixture.request(
            api::routes::ANALYZE,
            Some(json!({
                "symbol":limit["symbol"],"legs":limit["legs"],"quantity":1,"limit":null,
                "valuationAt":null,"ivMultiplier":null,"range":null
            })),
        ),
    )
    .await;
    assert_eq!(analysis["market"]["stale"], true, "{analysis}");
    assert_eq!(analysis["market"]["mid"]["price"], 200_000);
    assert!(analysis["naturalDebitCents"].is_null(), "{analysis}");
    let mut market = limit;
    market["execution"] = json!("market");
    market["limit"] = Value::Null;
    market["timeInForce"] = json!("day");
    let reviewed = ok(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":market,"trade":trade})),
        ),
    )
    .await;
    assert_eq!(
        reviewed["marketEstimate"],
        json!({"effect":"debit","price":210_000})
    );
    assert_eq!(reviewed["netDebitCents"], 630_000);
    let warning = reviewed["submitBlockedReason"].as_str().unwrap();
    assert!(warning.contains("stale option quotes"), "{reviewed}");
    let id = reviewed["previewId"].as_str().unwrap();
    let (status, refused) = request(&app, submit(&fixture, id, "stale-market")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["message"], warning);
    assert_eq!(
        ok(&app, fixture.request(api::routes::TRACKED_POSITIONS, None)).await,
        json!([])
    );
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn positions_are_marked_by_schwab_when_the_quote_is_stale() {
    let fixture = Fixture::new().await;
    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Stale;
    let app = fixture.router(&fixture.host().await);
    let (status, body) = request(&app, fixture.request(api::routes::POSITIONS, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The stale quote's midpoint is 20.00; Schwab values the holding at 10.00.
    assert_eq!(body["positions"][0]["mark"], 100_000);
}

#[tokio::test]
async fn passed_expiries_are_not_listed_even_from_a_cached_answer() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    for _ in 0..2 {
        let (status, body) =
            request(&app, fixture.request("/v1/expirations?symbol=SPX", None)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let dates: Vec<_> = body["expirations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|expiry| expiry["key"]["date"].as_str().unwrap())
            .collect();
        assert!(!dates.is_empty());
        assert!(dates.iter().all(|date| *date >= "2030-01-01"), "{dates:?}");
    }
}

#[tokio::test]
async fn only_fill_activities_create_or_update_fills() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let preview_id = preview(&app, &fixture).await;
    request(&app, submit(&fixture, &preview_id, "fills-only")).await;
    let mut wire = fixture.mock.submitted.lock().unwrap().take().unwrap();
    wire["orderActivityCollection"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"activityId":314,"executionType":"CANCELED","executionLegs":[
                {"legId":1,"quantity":3,"price":99.0}
            ]}),
            json!({"activityId":315,"executionType":"PARTIALFILL","executionLegs":[
                {"legId":1,"quantity":3,"price":88.0}
            ]}),
            json!({"activityId":316,"executionLegs":[{"legId":1,"quantity":3,"price":77.0}]}),
        ]);
    *fixture.mock.submitted.lock().unwrap() = Some(wire);

    let (_, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    let order = &open["orders"][0];
    assert_eq!(order["fills"].as_array().unwrap().len(), 1);
    assert_eq!(order["fills"][0]["fillId"], "314:0");
    assert_eq!(order["fills"][0]["price"], 99_500);
    assert_eq!(order["averageFillPrice"], 99_500);
}

#[tokio::test]
async fn reduced_single_and_package_units_agree_across_preview_analysis_and_fills() {
    for (instruction, effect, leg_quantity) in
        [("buyToOpen", "debit", 5), ("sellToOpen", "credit", 3)]
    {
        let fixture = Fixture::new().await;
        let app = fixture.router(&fixture.host().await);
        let mut order = ticket();
        order["legs"][0]["instruction"] = json!(instruction);
        order["legs"][0]["quantity"] = json!(leg_quantity);
        order["quantity"] = json!(1);
        order["limit"]["effect"] = json!(effect);
        let (status, preview) = request(
            &app,
            fixture.request(
                api::routes::ORDER_PREVIEW,
                Some(json!({"ticket":order,"trade":{"mode":"live"}})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["ticket"]["quantity"], leg_quantity);
        assert_eq!(preview["ticket"]["legs"][0]["quantity"], 1);
        let cost = 100_000 * leg_quantity * if effect == "debit" { 1 } else { -1 };
        assert_eq!(preview["netDebitCents"], cost);
        let (_, result) = request(
            &app,
            submit(
                &fixture,
                preview["previewId"].as_str().unwrap(),
                "reduced-single",
            ),
        )
        .await;
        assert_eq!(result["order"]["ticket"], preview["ticket"]);
        let wire = fixture
            .mock
            .submitted
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .clone();
        assert_eq!(wire["price"], 10.0);
        assert_eq!(wire["orderLegCollection"][0]["quantity"], leg_quantity);
    }

    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let mut order = ticket();
    order["quantity"] = json!(2);
    order["legs"][0]["quantity"] = json!(2);
    order["legs"].as_array_mut().unwrap().push(json!({
        "symbol":"SPXW  300125C05000000","quantity":2,"instruction":"sellToOpen"
    }));
    let (status, preview) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":order,"trade":{"mode":"live"}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["ticket"]["quantity"], 4);
    assert!(
        preview["ticket"]["legs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|leg| leg["quantity"] == 1)
    );
    assert_eq!(preview["netDebitCents"], 400_000);
    assert_eq!(preview["warnings"].as_array().unwrap().len(), 2);
    order.as_object_mut().unwrap().remove("timeInForce");
    let (_, analysis) = request(
        &app,
        fixture.request(api::routes::ANALYZE, Some(order.clone())),
    )
    .await;
    assert_eq!(analysis["netDebitCents"], 400_000);
    assert_eq!(
        analysis["market"],
        json!({
            "natural":{"effect":"even","price":0}, "mid":{"effect":"credit","price":20_000},
            "passive":{"effect":"credit","price":40_000},
            "bid":{"effect":"even","price":0}, "ask":{"effect":"credit","price":40_000},
            "stale":false
        })
    );
    // A 10.00 debit limit against a 2.00 credit midpoint.
    assert_eq!(analysis["limitVsMid"], 120_000);
    order.as_object_mut().unwrap().remove("limit");
    let (status, marked) = request(
        &app,
        fixture.request(api::routes::ANALYZE, Some(order.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{marked}");
    assert_eq!(marked["netDebitCents"], -80_000);
    order["legs"][1]["symbol"] = json!("SPXW  300125C05005000");
    let (status, unavailable) =
        request(&app, fixture.request(api::routes::ANALYZE, Some(order))).await;
    assert_eq!(status, StatusCode::OK, "{unavailable}");
    assert!(unavailable["market"].is_null());
    assert!(unavailable["netDebitCents"].is_null());
    assert!(unavailable["maxProfit"].is_null());
    assert!(unavailable["maxLoss"].is_null());

    request(
        &app,
        submit(
            &fixture,
            preview["previewId"].as_str().unwrap(),
            "reduced-package",
        ),
    )
    .await;
    let mut wire = fixture.mock.submitted.lock().unwrap().take().unwrap();
    assert_eq!(wire["orderType"], "NET_DEBIT");
    assert_eq!(wire["price"], 10.0);
    assert!(
        wire["orderLegCollection"]
            .as_array()
            .unwrap()
            .iter()
            .all(|leg| leg["quantity"] == 4)
    );
    wire["quantity"] = json!(8);
    wire["filledQuantity"] = json!(2);
    wire["remainingQuantity"] = json!(6);
    wire["orderActivityCollection"][0]["executionLegs"]
        .as_array_mut()
        .unwrap()
        .push(json!({"legId":2,"quantity":1,"price":12.0}));
    *fixture.mock.submitted.lock().unwrap() = Some(wire);
    let (_, open) = request(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    let order = &open["orders"][0];
    assert_eq!(order["filledQuantity"], 1);
    assert_eq!(order["remainingQuantity"], 3);
    assert_eq!(order["fills"][1]["quantity"], 1);
    assert_eq!(order["averageFillPrice"], 20_500);
}

#[tokio::test]
async fn pm_indexes_use_thirteen_hundred_et_on_early_close_and_holiday_is_closed() {
    let fixture = Fixture::new().await;
    fixture.mock.early_close.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let settlement = chrono::DateTime::parse_from_rfc3339("2030-01-18T13:00:00-05:00")
        .unwrap()
        .timestamp_millis();
    for (underlying, root) in [
        ("SPX", "SPXW"),
        ("XSP", "XSP"),
        ("NDX", "NDXP"),
        ("RUT", "RUTW"),
        ("OEX", "OEX"),
        ("NANOS", "NANOS"),
    ] {
        let mut order = ticket();
        order.as_object_mut().unwrap().remove("timeInForce");
        order["symbol"] = json!(underlying);
        order["legs"][0]["symbol"] = json!(format!("{root:6}300118C05000000"));
        let (status, analysis) =
            request(&app, fixture.request(api::routes::ANALYZE, Some(order))).await;
        assert_eq!(status, StatusCode::OK, "{root}: {analysis}");
        assert_eq!(analysis["frontExpiryAt"], settlement, "{root}");
    }
    let chain_path = "/v1/chain?symbol=SPX&date=2030-01-18&root=SPXW&settlement=pm";
    let (_, chain) = request(&app, fixture.request(chain_path, None)).await;
    assert_eq!(chain["expiration"]["settlementAt"], settlement);
    fixture.mock.chain_spx_only.store(true, Ordering::SeqCst);
    let (status, empty_chain) = request(&app, fixture.request(chain_path, None)).await;
    assert_eq!(status, StatusCode::OK, "{empty_chain}");
    assert_eq!(empty_chain["contracts"], json!([]));
    assert_eq!(empty_chain["expiration"]["settlementAt"], settlement);

    let mut holiday = ticket();
    holiday["legs"][0]["symbol"] = json!("SPXW  300121C05000000");
    let (status, result) = request(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({"ticket":holiday,"trade":{"mode":"live"}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
    assert!(
        result["message"]
            .as_str()
            .unwrap()
            .contains("closed trading day")
    );

    let fixture = Fixture::new().await;
    fixture.mock.hours_unavailable.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let (status, chain) = request(&app, fixture.request(chain_path, None)).await;
    assert_eq!(status, StatusCode::OK, "{chain}");
    assert!(chain["expiration"]["settlementAt"].is_null());
}

#[tokio::test]
async fn chain_exposes_decimal_iv_without_a_second_percent_conversion() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let chain_path = "/v1/chain?symbol=SPX&date=2030-01-18&root=SPXW&settlement=pm";
    let (status, chain) = request(&app, fixture.request(chain_path, None)).await;
    assert_eq!(status, StatusCode::OK, "{chain}");
    let contracts = chain["contracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 2);
    for contract in contracts {
        assert_eq!(contract["quote"]["impliedVolatility"], json!(0.185));
    }
}

#[tokio::test]
async fn three_second_polling_coalesces_broker_requests() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let preview_id = preview(&app, &fixture).await;
    request(&app, submit(&fixture, &preview_id, "polling")).await;
    let start_requests = fixture.mock.requests.load(Ordering::SeqCst);
    let mut orders = ticket();
    orders.as_object_mut().unwrap().remove("timeInForce");
    let mut interval = tokio::time::interval(Duration::from_secs(3));
    for _ in 0..4 {
        interval.tick().await;
        let (quotes, positions, analysis, open, history) = tokio::join!(
            request(
                &app,
                fixture.request("/v1/quotes?symbols=SPX,SPXW300118C05000000", None)
            ),
            request(&app, fixture.request(api::routes::POSITIONS, None)),
            request(
                &app,
                fixture.request(api::routes::ANALYZE, Some(orders.clone()))
            ),
            request(&app, fixture.request(api::routes::OPEN_ORDERS, None)),
            request(&app, fixture.request(api::routes::ORDER_HISTORY, None)),
        );
        for (status, body) in [quotes, positions, analysis, open, history] {
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }
    assert_eq!(fixture.mock.reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.mock.position_reads.load(Ordering::SeqCst), 1);
    // Once for the ticket's date and once for today, which the streamer follows.
    assert_eq!(fixture.mock.hours_reads.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.mock.quote_reads.load(Ordering::SeqCst), 2);
    let polling_requests = fixture.mock.requests.load(Ordering::SeqCst) - start_requests;
    assert!(
        polling_requests <= 12,
        "{polling_requests} broker calls in four polls"
    );
}

#[tokio::test]
async fn startup_recovers_interrupted_send_without_resending() {
    let fixture = Fixture::new().await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let id = preview(&app, &fixture).await;
    let (_, unknown) = request(&app, submit(&fixture, &id, "restart-key")).await;
    let order = &unknown["order"];
    let local = order["orderId"].as_str().unwrap();
    drop(app);
    let db = database(fixture.directory.path());
    // Recover the exact durable snapshot that the broker saw during the send.
    let (state, summary) = fixture.mock.captured_send.lock().unwrap().clone().unwrap();
    db.execute(
        "UPDATE order_intents SET phase='sending',state=?1 WHERE id=?2",
        (state, local),
    )
    .unwrap();
    db.execute(
        "UPDATE order_history SET body=?1 WHERE id=?2",
        (summary, local),
    )
    .unwrap();
    fixture.mock.show_order.store(true, Ordering::SeqCst);
    let restarted = fixture.host().await;
    let phase = || {
        db.query_row(
            "SELECT phase FROM order_intents WHERE id=?1",
            [local],
            |row| row.get::<_, String>(0),
        )
        .unwrap()
    };
    assert_eq!(phase(), "unknown");
    restarted.start_jobs();
    tokio::time::timeout(Duration::from_secs(5), async {
        while phase() != "accepted" {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let app = fixture.router(&restarted);
    let (_, replay) = request(&app, submit(&fixture, &id, "restart-key")).await;
    assert_eq!(replay["order"]["orderId"], local);
    assert_eq!(replay["order"]["brokerOrderId"], "71");
    assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn market_payoff_positions_and_groups_use_the_v1_contract() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.host().await);
    let (_, quotes) = request(
        &app,
        fixture.request("/v1/quotes?symbols=SPX,SPXW300118C05000000", None),
    )
    .await;
    assert_eq!(quotes["quotes"][0]["feed"], "stale");
    assert_eq!(quotes["quotes"][1]["feed"], "delayed");
    assert!(quotes["quotes"][1]["delta"].is_null());
    assert!(quotes["quotes"][1]["gamma"].is_null());
    assert_eq!(quotes["quotes"][1]["vega"], 1.5);
    assert_eq!(quotes["quotes"][1]["volume"], 12);
    assert!(quotes["quotes"][1]["openInterest"].is_null());
    let (_, expirations) = request(&app, fixture.request("/v1/expirations?symbol=SPX", None)).await;
    let keys: Vec<_> = expirations["expirations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["key"].clone())
        .collect();
    assert_eq!(
        keys,
        [
            json!({"date":"2030-01-17","root":"SPXW","settlement":"pm"}),
            json!({"date":"2030-01-18","root":"SPX","settlement":"am"}),
            json!({"date":"2030-01-18","root":"SPXW","settlement":"pm"}),
        ]
    );
    assert_eq!(fixture.mock.chain_reads.load(Ordering::SeqCst), 0);
    let (status, chain) = request(
        &app,
        fixture.request(
            "/v1/chain?symbol=SPX&date=2030-01-18&root=SPXW&settlement=pm",
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{chain}");
    assert_eq!(chain["contracts"].as_array().unwrap().len(), 2);
    assert_eq!(
        chain["contracts"][0]["contract"]["expiration"]["key"]["root"],
        "SPXW"
    );
    let mut analysis = ticket();
    analysis.as_object_mut().unwrap().remove("timeInForce");
    let (_, exact) = request(
        &app,
        fixture.request(api::routes::ANALYZE, Some(analysis.clone())),
    )
    .await;
    assert_eq!(exact["maxLoss"]["cents"], 300_000);
    assert_eq!(exact["maxProfit"], json!({"kind":"unbounded"}));
    assert_eq!(exact["breakevens"][0]["spot"], 50_100_000);
    assert_eq!(exact["estimated"], false);
    // What its mark of 10 gives, not the quoted 20%.
    assert_eq!(exact["averageIvBps"], 29);
    assert_eq!(exact["rangePercent"], 1.0);
    assert!(exact["table"].is_null());
    let chance = exact["chanceOfProfit"].as_f64().unwrap();
    assert!(chance > 0.0 && chance < 1.0, "{chance}");
    assert!(exact["greeks"]["delta"].as_f64().unwrap() > 0.0);
    assert!(exact["greeks"]["gamma"].as_f64().unwrap() > 0.0);
    assert!(exact["greeks"]["theta"].as_f64().unwrap() < 0.0);
    // Each curve has its own breakeven, which nears the expiry's as time passes.
    let mut early = analysis.clone();
    early["datePercent"] = json!(0.0);
    let (_, early) = request(&app, fixture.request(api::routes::ANALYZE, Some(early))).await;
    let curves = early["curves"].as_array().unwrap();
    let kinds: Vec<_> = curves.iter().map(|curve| &curve["kind"]).collect();
    assert_eq!(kinds, ["current", "projected", "later", "frontExpiry"]);
    assert_eq!(curves[1]["valuationAt"], early["asOf"]);
    let at = |index: usize| curves[index]["valuationAt"].as_i64().unwrap();
    assert!(at(1) < at(2) && at(2) < at(3));
    let zero = |index: usize| {
        let zeros = curves[index]["breakevens"].as_array().unwrap();
        assert_eq!(zeros.len(), 1, "{zeros:?}");
        zeros[0]["spot"].as_i64().unwrap()
    };
    assert_eq!(zero(0), zero(1));
    assert!(zero(1) < zero(2) && zero(2) < zero(3));
    assert_eq!(zero(3), 50_100_000);
    let mut request_with = analysis.clone();
    request_with["table"] = json!({"rows":5,"columns":8});
    let (status, body) = request(
        &app,
        fixture.request(api::routes::ANALYZE, Some(request_with.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let table = &body["table"];
    let dates = table["dates"].as_array().unwrap();
    assert_eq!(dates.len(), 8);
    assert_eq!(dates[0], body["asOf"]);
    assert_eq!(dates[7], body["frontExpiryAt"]);
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["spot"], 50_500_000);
    assert_eq!(rows[2]["spot"], 50_000_000);
    assert_eq!(rows[4]["spot"], 49_500_000);
    let expiry = body["curves"][3]["points"].as_array().unwrap();
    for row in [&rows[0], &rows[2], &rows[4]] {
        let point = expiry
            .iter()
            .find(|point| point["spot"] == row["spot"])
            .unwrap();
        assert_eq!(row["profitLossCents"][7], point["profitLossCents"]);
    }
    request_with["range"] = json!({"low":49_000_000,"high":51_000_000});
    let (_, bounded) = request(
        &app,
        fixture.request(api::routes::ANALYZE, Some(request_with)),
    )
    .await;
    assert!(bounded["rangePercent"].is_null());
    assert!(bounded["table"].is_null());
    for (field, value) in [
        ("table", json!({"rows":3,"columns":8})),
        ("table", json!({"rows":6,"columns":8})),
        ("table", json!({"rows":43,"columns":8})),
        ("table", json!({"rows":5,"columns":1})),
        ("table", json!({"rows":5,"columns":17})),
        ("ivMultiplier", json!(3.1)),
        ("ivMultiplier", json!(0.05)),
    ] {
        let mut invalid = analysis.clone();
        invalid[field] = value;
        let (status, body) =
            request(&app, fixture.request(api::routes::ANALYZE, Some(invalid))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["code"], "invalidRequest", "{body}");
    }
    analysis["legs"].as_array_mut().unwrap().push(json!({
        "symbol":"SPXW  300125C05000000","quantity":1,"instruction":"sellToOpen"
    }));
    let (status, mixed) =
        request(&app, fixture.request(api::routes::ANALYZE, Some(analysis))).await;
    assert_eq!(status, StatusCode::OK, "{mixed}");
    assert_eq!(mixed["estimated"], true);
    assert_eq!(mixed["averageIvBps"], 31);
    assert!(mixed["maxProfit"].is_object());
    let (_, positions) = request(&app, fixture.request(api::routes::POSITIONS, None)).await;
    assert_eq!(positions["positions"][0]["profitLossCents"], 0);
    let id = positions["positions"][0]["positionId"].as_str().unwrap();
    let payload = json!({"name":"Long SPX","positionIds":[id]});
    let (_, created) = request(
        &app,
        fixture.request(api::routes::STRATEGY_GROUPS, Some(payload.clone())),
    )
    .await;
    assert_eq!(created["group"]["netCostCents"], 300_000);
    assert_eq!(created["group"]["valueCents"], 300_000);
    assert_eq!(created["group"]["profitLossCents"], 0);
    let group_id = &created["group"]["groupId"];
    let (status, _) = request(
        &app,
        fixture.request(api::routes::STRATEGY_GROUPS, Some(payload)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (_, renamed) = request(
        &app,
        fixture.request(
            api::routes::RENAME_STRATEGY_GROUP,
            Some(json!({"groupId":group_id,"name":"SPX call"})),
        ),
    )
    .await;
    assert_eq!(renamed["group"]["name"], "SPX call");
    let (status, body) = request(
        &app,
        fixture.request(
            api::routes::UNGROUP_STRATEGY,
            Some(json!({"groupId":group_id})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_null());
}

/// One calendar's legs are too few to show the carry or the smile.
#[tokio::test]
async fn a_calendar_takes_its_carry_and_smile_from_the_front_chain() {
    let fixture = Fixture::new().await;
    fixture.mock.chain_priced.store(true, Ordering::SeqCst);
    let app = fixture.router(&fixture.host().await);
    let mut calendar = ticket();
    calendar.as_object_mut().unwrap().remove("timeInForce");
    calendar["legs"] = json!([
        {"symbol":SYMBOL,"quantity":1,"instruction":"sellToOpen"},
        {"symbol":"SPXW  300125C05000000","quantity":1,"instruction":"buyToOpen"}
    ]);
    calendar["limit"] = json!({"effect":"debit","price":20_000});
    calendar["rangePercent"] = json!(20.0);
    let send = || fixture.request(api::routes::ANALYZE, Some(calendar.clone()));
    // The page reads another chain at the same time, and neither is refused.
    let page = fixture.request(
        "/v1/chain?symbol=SPX&date=2030-01-25&root=SPXW&settlement=pm",
        None,
    );
    let ((status, body), (page_status, page_body)) =
        tokio::join!(request(&app, send()), request(&app, page));
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(page_status, StatusCode::OK, "{page_body}");
    assert_eq!(body["frontExpiryAt"], NEAR_CLOSE);

    let as_of = body["asOf"].as_i64().unwrap();
    let years = pricing::years_to_expiry(as_of, NEAR_CLOSE);
    // Far above the strike, only a week's interest on it is left of the value.
    let curves = body["curves"].as_array().unwrap();
    let expiry = curves
        .iter()
        .find(|curve| curve["kind"] == "frontExpiry")
        .unwrap();
    let highest = expiry["points"].as_array().unwrap().last().unwrap();
    assert_eq!(highest["spot"], 60_000_000);
    let week = pricing::years_to_expiry(NEAR_CLOSE, FAR_CLOSE);
    let interest = 5000.0 * (1.0 - (-CARRY.risk_free * week).exp());
    let expected = 300.0 * (interest - 2.0) * 100.0;
    let actual = highest["profitLossCents"].as_f64().unwrap();
    assert!((actual - expected).abs() < 500.0, "{actual} {expected}");

    let unit = |settles: i64, iv: f64| {
        pricing::greeks(
            pricing::Valuation {
                side: pricing::Side::Call,
                spot: 5000.0,
                strike: 5000.0,
                years: pricing::years_to_expiry(as_of, settles),
                rates: CARRY,
            },
            iv,
        )
        .unwrap()
    };
    let (near, far) = (unit(NEAR_CLOSE, 0.20), unit(FAR_CLOSE, 0.22));
    for (name, expected) in [
        ("delta", far.delta - near.delta),
        ("gamma", far.gamma - near.gamma),
        ("theta", far.theta - near.theta),
        ("vega", far.vega - near.vega),
        ("rho", far.rho - near.rho),
    ] {
        let expected = 300.0 * expected;
        let actual = body["greeks"][name].as_f64().unwrap();
        assert!(
            (actual - expected).abs() <= 1e-3 * expected.abs().max(1.0),
            "{name}: {actual} {expected}"
        );
    }

    let bands: Vec<_> = match body["breakevens"].as_array().unwrap().as_slice() {
        [only] => vec![(only["spot"].as_f64().unwrap() / 10_000.0, None)],
        other => panic!("{other:?}"),
    };
    let chance = |smile: &[(f64, f64)]| {
        pricing::profit_probability(&bands, 5000.0, years, CARRY, smile).unwrap()
    };
    let smile: Vec<_> = (2000..=10_000)
        .step_by(50)
        .map(|strike| (f64::from(strike), skew(f64::from(strike))))
        .collect();
    let (expected, from_legs) = (chance(&smile), chance(&[(5000.0, 0.2)]));
    let actual = body["chanceOfProfit"].as_f64().unwrap();
    assert!((actual - expected).abs() < 0.002, "{actual} {expected}");
    assert!((actual - from_legs).abs() > 0.02, "{actual} {from_legs}");

    // Kept for the next analysis, and not needed by a same-expiry preview.
    let (status, _) = request(&app, send()).await;
    assert_eq!(status, StatusCode::OK);
    preview(&app, &fixture).await;
    assert_eq!(fixture.mock.chain_reads.load(Ordering::SeqCst), 2);

    // It is used while another chain is still being read.
    let page = fixture.request(
        "/v1/chain?symbol=SPX&date=2030-01-25&root=SPXW&settlement=pm",
        None,
    );
    let mut reading = std::pin::pin!(request(&app, page));
    tokio::select! {
        _ = &mut reading => panic!("the read was not slow enough"),
        () = async {
            while fixture.mock.chain_reads.load(Ordering::SeqCst) < 3 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let (status, body) = request(&app, send()).await;
            assert_eq!(status, StatusCode::OK);
            assert!((body["chanceOfProfit"].as_f64().unwrap() - expected).abs() < 0.002);
        } => {}
    }
    assert_eq!(reading.await.0, StatusCode::OK);
}
