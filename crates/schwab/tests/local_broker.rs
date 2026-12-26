use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use chrono::{NaiveDate, TimeDelta, Utc};
use futures_util::{SinkExt, StreamExt};
use griddle_schwab::*;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

const ACCESS: &str = "fake-access";
const REFRESH: &str = "fake-refresh";
const ACCOUNT: &str = "A1B2";

type Handler = dyn Fn(Request) -> MockReply + Send + Sync;

struct Request {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap()
    }

    fn query(&self) -> Vec<(String, String)> {
        let query = self.target.split_once('?').map_or("", |(_, query)| query);
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect()
    }
}

struct MockReply {
    status: u16,
    body: Value,
    location: Option<String>,
    retry_after: Option<u64>,
}

impl MockReply {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            body,
            location: None,
            retry_after: None,
        }
    }

    fn location(location: &str) -> Self {
        Self {
            status: 201,
            body: Value::Null,
            location: Some(location.to_owned()),
            retry_after: None,
        }
    }
}

async fn serve(listener: TcpListener, handler: Arc<Handler>) {
    while let Ok((socket, _)) = listener.accept().await {
        let handler = handler.clone();
        tokio::spawn(async move {
            let mut io = BufReader::new(socket);
            let mut first = String::new();
            io.read_line(&mut first).await.unwrap();
            let mut start = first.split_ascii_whitespace();
            let mut request = Request {
                method: start.next().unwrap().to_owned(),
                target: start.next().unwrap().to_owned(),
                headers: BTreeMap::new(),
                body: Vec::new(),
            };
            loop {
                let mut line = String::new();
                io.read_line(&mut line).await.unwrap();
                if line == "\r\n" {
                    break;
                }
                let (key, value) = line.split_once(':').unwrap();
                request
                    .headers
                    .insert(key.to_ascii_lowercase(), value.trim().to_owned());
            }
            let length = request
                .headers
                .get("content-length")
                .map_or(0, |value| value.parse().unwrap());
            request.body.resize(length, 0);
            io.read_exact(&mut request.body).await.unwrap();
            let reply = handler(request);
            let body = if reply.status == 204 {
                Vec::new()
            } else {
                serde_json::to_vec(&reply.body).unwrap()
            };
            let mut headers = format!(
                "HTTP/1.1 {} Test\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                reply.status,
                body.len()
            );
            if let Some(location) = reply.location {
                headers.push_str(&format!("Location: {location}\r\n"));
            }
            if let Some(seconds) = reply.retry_after {
                headers.push_str(&format!("Retry-After: {seconds}\r\n"));
            }
            headers.push_str("\r\n");
            let _ = io.get_mut().write_all(headers.as_bytes()).await;
            let _ = io.get_mut().write_all(&body).await;
        });
    }
}

struct TestStore {
    grant: Mutex<Option<TokenGrant>>,
    app: Option<AppCredentials>,
    locked: Arc<AtomicBool>,
}

struct TestLock(Arc<AtomicBool>);
impl GrantLock for TestLock {}
impl Drop for TestLock {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl TokenStore for TestStore {
    fn try_lock(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
        let acquired = self
            .locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok();
        Ok(acquired.then(|| Box::new(TestLock(self.locked.clone())) as Box<dyn GrantLock>))
    }

    fn load_grant(&self) -> Result<Option<TokenGrant>, Error> {
        Ok(self.grant.lock().unwrap().clone())
    }

    fn save_grant(&self, grant: &TokenGrant) -> Result<(), Error> {
        assert!(self.locked.load(Ordering::Acquire));
        *self.grant.lock().unwrap() = Some(grant.clone());
        Ok(())
    }

    fn load_app(&self) -> Result<Option<AppCredentials>, Error> {
        Ok(self.app.clone())
    }
}

fn store(with_app: bool, access_age: i64) -> Arc<TestStore> {
    let now = Utc::now();
    Arc::new(TestStore {
        grant: Mutex::new(Some(TokenGrant {
            access_token_issued: Some(now - TimeDelta::seconds(access_age)),
            refresh_token_issued: Some(now - TimeDelta::days(2)),
            refresh_probe_after: None,
            token_dictionary: TokenDictionary {
                access_token: ACCESS.into(),
                refresh_token: Some(REFRESH.into()),
                token_type: Some("Bearer".to_owned()),
                id_token: None,
                scope: None,
                expires_in: None,
            },
        })),
        app: with_app
            .then(|| AppCredentials::new("fake-key".to_owned(), "fake-secret".to_owned()).unwrap()),
        locked: Arc::new(AtomicBool::new(false)),
    })
}

async fn mock(
    store: Arc<TestStore>,
    handler: impl Fn(Request) -> MockReply + Send + Sync + 'static,
) -> (SchwabClient, ClientConfig) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(serve(listener, Arc::new(handler)));
    let config = ClientConfig {
        rest_base: base.clone(),
        oauth_base: base,
        ..ClientConfig::default()
    };
    (
        SchwabClient::with_config(store, config.clone()).unwrap(),
        config,
    )
}

fn order() -> OrderRequest {
    OrderRequest {
        duration: OrderDuration::Day,
        order_type: OrderType::Limit,
        complex_order_strategy_type: ComplexStrategy::None,
        stop_price: None,
        price: Some(1.25),
        order_leg_collection: vec![OrderLeg {
            quantity: 2,
            instruction: Instruction::BuyToOpen,
            instrument: OrderInstrument {
                symbol: "SPXW  261231P06900000".to_owned(),
                asset_type: AssetType::Option,
            },
        }],
    }
}

#[tokio::test]
async fn refreshes_once_across_store_clients_and_replays_a_definitive_401() {
    let store = store(true, 0);
    let issued = store.load_grant().unwrap().unwrap().refresh_token_issued;
    let refreshes = Arc::new(AtomicUsize::new(0));
    let observed = refreshes.clone();
    let (first, config) = mock(store.clone(), move |request| {
        if request.path() == "/v1/oauth/token" {
            assert_eq!(request.method, "POST");
            assert!(request.headers["authorization"].starts_with("Basic "));
            assert_eq!(
                request.body,
                b"grant_type=refresh_token&refresh_token=fake-refresh"
            );
            observed.fetch_add(1, Ordering::Relaxed);
            return MockReply::json(
                200,
                json!({"access_token":"fresh-access","expires_in":1800,"id_token":null}),
            );
        }
        assert_eq!(request.path(), "/trader/v1/accounts/accountNumbers");
        match request.headers["authorization"].as_str() {
            "Bearer fake-access" => {
                MockReply::json(401, json!({"errors":[{"message":"unauthorized"}]}))
            }
            "Bearer fresh-access" => {
                MockReply::json(200, json!([{"accountNumber":"1234","hashValue": ACCOUNT}]))
            }
            _ => panic!("unexpected authorization"),
        }
    })
    .await;
    let second = SchwabClient::with_config(store.clone(), config).unwrap();
    let (a, b) = tokio::join!(first.account_numbers(), second.account_numbers());
    assert_eq!(a.unwrap()[0].hash_value, ACCOUNT);
    assert_eq!(b.unwrap()[0].hash_value, ACCOUNT);
    assert_eq!(refreshes.load(Ordering::Relaxed), 1);
    let updated = store.load_grant().unwrap().unwrap();
    assert_eq!(updated.refresh_token_issued, issued);
    assert_eq!(
        updated
            .token_dictionary
            .refresh_token
            .as_ref()
            .map(Secret::expose),
        Some(REFRESH)
    );
}

#[tokio::test]
async fn uses_a_near_expiry_access_token_without_app_credentials() {
    let (client, _) = mock(store(false, 1780), |request| {
        assert_eq!(request.headers["authorization"], "Bearer fake-access");
        MockReply::json(200, json!([]))
    })
    .await;
    assert!(client.account_numbers().await.unwrap().is_empty());
    assert!(!client.auth_status().await.unwrap().authorization_required);
    let (client, _) = mock(store(false, 1801), |_| {
        panic!("expired access must stay local")
    })
    .await;
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::AuthorizationRequired)
    ));
    assert!(client.auth_status().await.unwrap().authorization_required);
}

#[tokio::test]
async fn distinguishes_invalid_grant_and_throttles_other_token_rejections() {
    let invalid_store = store(true, 1801);
    let (client, _) = mock(invalid_store.clone(), |request| {
        assert_eq!(request.path(), "/v1/oauth/token");
        MockReply::json(
            400,
            json!({"errors":[{"error_description":"nested INVALID_GRANT"}]}),
        )
    })
    .await;
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::AuthorizationRequired)
    ));
    assert!(
        invalid_store
            .load_grant()
            .unwrap()
            .unwrap()
            .token_dictionary
            .refresh_token
            .is_none()
    );
    let preserved_store = store(true, 1801);
    let probes = Arc::new(AtomicUsize::new(0));
    let observed = probes.clone();
    let (client, _) = mock(preserved_store.clone(), move |request| {
        assert_eq!(request.path(), "/v1/oauth/token");
        observed.fetch_add(1, Ordering::Relaxed);
        MockReply::json(400, json!({"error":"invalid_client"}))
    })
    .await;
    for _ in 0..2 {
        assert!(matches!(
            client.account_numbers().await,
            Err(Error::RefreshRejected)
        ));
    }
    assert_eq!(probes.load(Ordering::Relaxed), 1);
    assert_eq!(
        preserved_store
            .load_grant()
            .unwrap()
            .unwrap()
            .token_dictionary
            .refresh_token
            .as_ref()
            .map(Secret::expose),
        Some(REFRESH)
    );
}

#[tokio::test]
async fn keeps_issuance_when_refresh_returns_the_same_expired_token() {
    let store = store(true, 1_801);
    let old = store.load_grant().unwrap().unwrap();
    let (client, _) = mock(store.clone(), |request| {
        assert_eq!(request.path(), "/v1/oauth/token");
        MockReply::json(200, json!({"access_token":ACCESS,"refresh_token":REFRESH}))
    })
    .await;
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::RefreshRejected)
    ));
    let persisted = store.load_grant().unwrap().unwrap();
    assert_eq!(persisted.access_token_issued, old.access_token_issued);
    assert_eq!(persisted.refresh_token_issued, old.refresh_token_issued);
}

const MARGIN: Duration = Duration::from_secs(300);
type Reply = fn() -> MockReply;

/// A token endpoint answering `reply`, and an API accepting only `bearer`.
async fn refreshing(
    store: Arc<TestStore>,
    bearer: &'static str,
    reply: impl Fn() -> MockReply + Send + Sync + 'static,
) -> (SchwabClient, Arc<AtomicUsize>) {
    let probes = Arc::new(AtomicUsize::new(0));
    let observed = probes.clone();
    let (client, _) = mock(store, move |request| {
        if request.path() == "/v1/oauth/token" {
            observed.fetch_add(1, Ordering::Relaxed);
            return reply();
        }
        assert_eq!(request.headers["authorization"], format!("Bearer {bearer}"));
        MockReply::json(200, json!([]))
    })
    .await;
    (client, probes)
}

fn renewed() -> MockReply {
    MockReply::json(
        200,
        json!({"access_token":"fresh-access","expires_in":1800}),
    )
}

#[tokio::test]
async fn refreshes_ahead_only_within_the_margin_and_with_credentials() {
    // Ten minutes left, then four without app credentials.
    for (with_app, access_age) in [(true, 1_200), (false, 1_560)] {
        let (client, probes) = refreshing(store(with_app, access_age), ACCESS, renewed).await;
        client.refresh_ahead(MARGIN).await.unwrap();
        client.account_numbers().await.unwrap();
        assert_eq!(probes.load(Ordering::Relaxed), 0);
    }
    let (client, probes) = refreshing(store(true, 1_560), "fresh-access", renewed).await;
    for _ in 0..2 {
        client.refresh_ahead(MARGIN).await.unwrap();
    }
    client.account_numbers().await.unwrap();
    assert_eq!(probes.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_failed_refresh_ahead_keeps_access_that_works() {
    let failures: [(fn() -> MockReply, RefreshOutcome); 6] = [
        (|| MockReply::json(503, json!({})), RefreshOutcome::Failed),
        (|| MockReply::json(200, json!({})), RefreshOutcome::Rejected),
        (
            || MockReply::json(200, json!({"access_token":" "})),
            RefreshOutcome::Rejected,
        ),
        (
            || MockReply::json(200, json!("not a token")),
            RefreshOutcome::Rejected,
        ),
        (
            || MockReply::json(400, json!({"error":"invalid_client"})),
            RefreshOutcome::Rejected,
        ),
        (
            || MockReply::json(200, json!({"access_token":"dead-access","expires_in":0})),
            RefreshOutcome::Rejected,
        ),
    ];
    for (reply, outcome) in failures {
        // Four minutes left, then fifty seconds: too few to use without a try.
        for access_age in [1_560, 1_750] {
            if access_age == 1_750 && outcome == RefreshOutcome::Failed {
                continue;
            }
            let store = store(true, access_age);
            let (client, probes) = refreshing(store.clone(), ACCESS, reply).await;
            assert!(client.refresh_ahead(MARGIN).await.is_err());
            let status = client.auth_status().await.unwrap();
            assert!(status.access_usable, "{outcome:?}");
            assert_eq!(status.last_refresh.unwrap().outcome, outcome);
            let asked = probes.load(Ordering::Relaxed);
            client.account_numbers().await.unwrap();
            assert_eq!(probes.load(Ordering::Relaxed), asked, "{outcome:?}");
            let kept = store.load_grant().unwrap().unwrap().token_dictionary;
            assert_eq!(kept.access_token.expose(), ACCESS);
            assert_eq!(kept.refresh_token.unwrap().expose(), REFRESH);
            // A refusal waits five minutes; no answer is tried again.
            let _ = client.refresh_ahead(MARGIN).await;
            assert_eq!(
                probes.load(Ordering::Relaxed) > asked,
                outcome == RefreshOutcome::Failed
            );
        }
    }
}

#[tokio::test]
async fn an_unusable_refresh_ahead_keeps_a_rotated_refresh_token() {
    let replies: [fn() -> MockReply; 4] = [
        || MockReply::json(200, json!({"refresh_token":"rotated-refresh"})),
        || {
            MockReply::json(
                200,
                json!({"access_token":null,"refresh_token":"rotated-refresh"}),
            )
        },
        || {
            MockReply::json(
                200,
                json!({"access_token":" ","refresh_token":"rotated-refresh"}),
            )
        },
        || {
            MockReply::json(
                200,
                json!({"access_token":"dead-access","expires_in":0,"refresh_token":"rotated-refresh"}),
            )
        },
    ];
    for reply in replies {
        let store = store(true, 1_560);
        let old = store.load_grant().unwrap().unwrap();
        let (client, probes) = refreshing(store.clone(), ACCESS, reply).await;
        assert!(client.refresh_ahead(MARGIN).await.is_err());
        client.refresh_ahead(MARGIN).await.unwrap();
        client.account_numbers().await.unwrap();
        assert_eq!(probes.load(Ordering::Relaxed), 1);
        let kept = store.load_grant().unwrap().unwrap();
        assert!(kept.refresh_token_issued > old.refresh_token_issued);
        let kept = kept.token_dictionary;
        assert_eq!(kept.access_token.expose(), ACCESS);
        assert_eq!(kept.refresh_token.unwrap().expose(), "rotated-refresh");
    }
}

#[tokio::test]
async fn a_refresh_ahead_that_buys_no_time_waits_without_holding_a_request() {
    // The same token again, and another one that expires sooner, each with
    // the token a request ends up sending once it has refreshed for itself.
    let replies: [(Reply, &str); 2] = [
        (
            || {
                MockReply::json(
                    200,
                    json!({"access_token":ACCESS,"expires_in":1800,"refresh_token":"rotated-refresh"}),
                )
            },
            ACCESS,
        ),
        (
            || {
                MockReply::json(
                    200,
                    json!({"access_token":"short-access","expires_in":30,"refresh_token":"rotated-refresh"}),
                )
            },
            "short-access",
        ),
    ];
    for (reply, taken) in replies {
        // Four minutes left, then fifty seconds: within a request's own margin.
        for (access_age, bearer, requests) in [(1_560, ACCESS, 1), (1_750, taken, 2)] {
            let store = store(true, access_age);
            let old = store.load_grant().unwrap().unwrap();
            let (client, probes) = refreshing(store.clone(), bearer, reply).await;
            for _ in 0..2 {
                client.refresh_ahead(MARGIN).await.unwrap();
            }
            assert_eq!(probes.load(Ordering::Relaxed), 1);
            let kept = store.load_grant().unwrap().unwrap();
            assert_eq!(kept.access_token_issued, old.access_token_issued);
            assert!(kept.refresh_token_issued > old.refresh_token_issued);
            assert_eq!(kept.refresh_probe_after, None);
            let kept = kept.token_dictionary;
            assert_eq!(kept.access_token.expose(), ACCESS);
            assert_eq!(kept.refresh_token.unwrap().expose(), "rotated-refresh");
            client.account_numbers().await.unwrap();
            assert_eq!(probes.load(Ordering::Relaxed), requests);
        }
    }
}

#[tokio::test]
async fn a_request_still_fails_on_a_reply_without_an_access_token() {
    let store = store(true, 1_800);
    let (client, _) = refreshing(store.clone(), ACCESS, || {
        MockReply::json(200, json!({"refresh_token":"rotated-refresh"}))
    })
    .await;
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::Malformed(_))
    ));
    let status = client.auth_status().await.unwrap();
    assert_eq!(status.last_refresh.unwrap().outcome, RefreshOutcome::Failed);
    let grant = store.load_grant().unwrap().unwrap().token_dictionary;
    assert_eq!(grant.refresh_token.unwrap().expose(), REFRESH);
}

#[tokio::test]
async fn invalid_grant_ahead_of_need_ends_the_sign_in() {
    let store = store(true, 1_560);
    let (client, _) = refreshing(store.clone(), ACCESS, || {
        MockReply::json(400, json!({"error":"invalid_grant"}))
    })
    .await;
    assert!(matches!(
        client.refresh_ahead(MARGIN).await,
        Err(Error::AuthorizationRequired)
    ));
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::AuthorizationRequired)
    ));
    let grant = store.load_grant().unwrap().unwrap().token_dictionary;
    assert!(grant.access_token.is_blank() && grant.refresh_token.is_none());
}

#[tokio::test]
async fn chain_retry_after_and_mutation_budget_are_independent() {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let store = store(false, 0);
    let (_, mut config) = mock(store.clone(), move |request| {
        observed.fetch_add(1, Ordering::Relaxed);
        match request.method.as_str() {
            "GET" => MockReply {
                status: 429,
                body: json!({"error":{"message":"rate exceeded"}}),
                location: None,
                retry_after: Some(30),
            },
            "POST" => MockReply::location("/trader/v1/accounts/A1B2/orders/71"),
            _ => panic!("unexpected method"),
        }
    })
    .await;
    config.mutations_per_account_per_minute = 1;
    let client = SchwabClient::with_config(store, config).unwrap();
    let date = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let query = ChainQuery {
        symbol: "$SPX",
        from_date: date,
        to_date: date,
        side: None,
        strike_count: None,
        root: None,
    };
    assert!(matches!(client.option_chain(query.clone()).await,
        Err(Error::Http { status: 429, retry_after: Some(delay) }) if delay == Duration::from_secs(30)));
    assert!(matches!(
        client.option_chain(query).await,
        Err(Error::RateLimited)
    ));
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await.unwrap(),
        PlaceOutcome::Accepted { id: 71 }
    ));
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await,
        Err(Error::RateLimited)
    ));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn a_callback_registered_without_a_path_is_sent_to_schwab_unchanged() {
    let store = store(true, 1801);
    let (client, _) = mock(store.clone(), |request| {
        let form: BTreeMap<_, _> = url::form_urlencoded::parse(&request.body)
            .into_owned()
            .collect();
        assert_eq!(form["redirect_uri"], "https://127.0.0.1:8182");
        MockReply::json(200, json!({"access_token":"new-access"}))
    })
    .await;
    let redirect = "https://127.0.0.1:8182";
    let pending = client.begin_authorization(redirect).unwrap();
    let parameters: BTreeMap<_, _> = pending.url().query_pairs().into_owned().collect();
    assert_eq!(parameters["redirect_uri"], redirect);

    for refused in [
        format!("{redirect}/other?code=value"),
        format!("{redirect}//?code=value"),
        format!("{redirect}0?code=value"),
        "https://127.0.0.2:8182/?code=value".to_owned(),
        format!("{redirect}/?code=value&state=someone-else"),
        format!("{redirect}/?code=value&code=other"),
        format!("{redirect}/?code="),
        format!("{redirect}/?session=1"),
        format!("{redirect}/?code=value#fragment"),
        redirect.to_owned(),
    ] {
        assert!(
            matches!(
                pending.check_callback(&refused),
                Err(Error::InvalidInput(_))
            ),
            "{refused}"
        );
    }
    assert!(matches!(
        pending.check_callback(&format!("{redirect}/?error=access_denied")),
        Err(Error::AuthorizationRequired)
    ));
    // Checking does not use up the attempt, and Schwab may not echo `state`.
    let callback = format!("{redirect}/?code=value&session=1");
    pending.check_callback(&callback).unwrap();
    client
        .complete_authorization(pending, &callback)
        .await
        .unwrap();
}

#[tokio::test]
async fn authorization_requires_the_exact_callback_and_decodes_code_once() {
    let store = store(true, 1801);
    let (client, _) = mock(store.clone(), |request| {
        assert_eq!(request.path(), "/v1/oauth/token");
        let form: BTreeMap<_, _> = url::form_urlencoded::parse(&request.body)
            .into_owned()
            .collect();
        assert_eq!(form["code"], "encoded%2Fvalue");
        assert_eq!(form["redirect_uri"], "https://127.0.0.1/callback");
        MockReply::json(
            200,
            json!({"access_token":"new-access","refresh_token":"new-refresh"}),
        )
    })
    .await;
    let redirect = "https://127.0.0.1/callback";
    let pending = client.begin_authorization(redirect).unwrap();
    let state = pending
        .url()
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    assert!(
        client
            .complete_authorization(
                pending,
                &format!("{redirect}/?code=encoded%252Fvalue&state={state}")
            )
            .await
            .is_err()
    );
    let pending = client.begin_authorization(redirect).unwrap();
    let state = pending
        .url()
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    client
        .complete_authorization(
            pending,
            &format!("{redirect}?code=encoded%252Fvalue&state={state}"),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .load_grant()
            .unwrap()
            .unwrap()
            .token_dictionary
            .access_token
            .expose(),
        "new-access"
    );
}

#[tokio::test]
async fn places_orders_once_and_classifies_broker_locations_and_statuses() {
    let sends = Arc::new(AtomicUsize::new(0));
    let observed = sends.clone();
    let (client, _) = mock(store(false, 0), move |request| {
        assert_eq!(request.method, "POST");
        assert_eq!(request.path(), "/trader/v1/accounts/A1B2/orders");
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let attempt = observed.fetch_add(1, Ordering::Relaxed);
        let duration = if attempt == 2 {
            "GOOD_TILL_CANCEL"
        } else {
            "DAY"
        };
        assert_eq!(body["duration"], duration);
        assert_eq!(body["session"], "NORMAL");
        assert_eq!(body["orderType"], "LIMIT");
        assert_eq!(body["price"], 1.25);
        assert_eq!(
            body["orderLegCollection"][0]["instrument"]["symbol"],
            "SPXW  261231P06900000"
        );
        match attempt {
            0 => MockReply::json(503, json!({"message":"ambiguous"})),
            1 => MockReply::location("/trader/v1/accounts/DIFFERENT/orders/42"),
            2 => MockReply::location("/trader/v1/accounts/A1B2/orders/42"),
            _ => MockReply::json(422, json!({"error_description":"rejected"})),
        }
    })
    .await;
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await.unwrap(),
        PlaceOutcome::Unknown
    ));
    assert_eq!(sends.load(Ordering::Relaxed), 1);
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await.unwrap(),
        PlaceOutcome::Unknown
    ));
    let gtc = OrderRequest {
        duration: OrderDuration::GoodTillCancel,
        ..order()
    };
    assert!(matches!(
        client.place_order(ACCOUNT, &gtc).await.unwrap(),
        PlaceOutcome::Accepted { id: 42 }
    ));
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await.unwrap(),
        PlaceOutcome::Rejected { status: 422, message } if message.as_deref() == Some("rejected")
    ));
    assert!(matches!(
        client.place_order("A/1", &order()).await,
        Err(Error::InvalidInput(_))
    ));
    assert_eq!(sends.load(Ordering::Relaxed), 4);
}

#[tokio::test]
async fn replays_only_a_definitive_401_on_order_submission() {
    let sends = Arc::new(AtomicUsize::new(0));
    let observed = sends.clone();
    let body = Arc::new(Mutex::new(Vec::new()));
    let first_body = body.clone();
    let (client, _) = mock(store(true, 0), move |request| {
        if request.path() == "/v1/oauth/token" {
            return MockReply::json(200, json!({"access_token":"renewed"}));
        }
        assert_eq!(request.method, "POST");
        if observed.fetch_add(1, Ordering::Relaxed) == 0 {
            *first_body.lock().unwrap() = request.body;
            assert_eq!(request.headers["authorization"], "Bearer fake-access");
            return MockReply::json(401, json!(null));
        }
        assert_eq!(request.body, *first_body.lock().unwrap());
        assert_eq!(request.headers["authorization"], "Bearer renewed");
        MockReply::location("/trader/v1/accounts/A1B2/orders/43")
    })
    .await;
    assert!(matches!(
        client.place_order(ACCOUNT, &order()).await.unwrap(),
        PlaceOutcome::Accepted { id: 43 }
    ));
    assert_eq!(sends.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn reads_positions_order_history_and_fill_racing_cancel() {
    let cancels = Arc::new(AtomicUsize::new(0));
    let seen = cancels.clone();
    let (client, _) = mock(store(false, 0), move |request| {
        let filled = json!({
            "orderId":42,"status":"FILLED","enteredTime":"2026-12-24T14:59:00+0000",
            "statusDescription":"","price":1.25,"filledQuantity":2,"remainingQuantity":0,
            "orderActivityCollection":[{"executionType":"FILL","executionLegs":[{"legId":1,"quantity":2,"price":1.2}]}],
        });
        match (request.method.as_str(), request.path()) {
            ("GET", "/trader/v1/accounts/A1B2") => {
                assert_eq!(request.query(), vec![("fields".into(), "positions".into())]);
                MockReply::json(200, json!({"securitiesAccount":{"accountNumber":"1234","positions":[{"instrument":{"symbol":"XYZ"},"longQuantity":2}]} }))
            }
            ("GET", "/trader/v1/accounts/A1B2/orders") => {
                assert!(request.query().iter().any(|(k, v)| k == "fromEnteredTime" && v.ends_with(".000Z")));
                MockReply::json(200, json!([filled]))
            }
            ("DELETE", "/trader/v1/accounts/A1B2/orders/42") => {
                seen.fetch_add(1, Ordering::Relaxed);
                MockReply::json(204, Value::Null)
            }
            ("GET", "/trader/v1/accounts/A1B2/orders/42") => MockReply::json(200, filled),
            _ => panic!("unexpected request"),
        }
    }).await;
    assert_eq!(
        client.positions(ACCOUNT).await.unwrap()[0].long_quantity,
        Some(2.0)
    );
    let at = "2026-12-24T15:00:00Z".parse().unwrap();
    let history = client
        .list_orders(
            ACCOUNT,
            OrderQuery {
                from_entered_time: at,
                to_entered_time: at,
                max_results: Some(1000),
                status: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(history[0].state(), OrderState::Terminal);
    let CancelOutcome::Acknowledged { order: Some(order) } =
        client.cancel_order(ACCOUNT, 42).await.unwrap()
    else {
        panic!("cancel must report the observed fill")
    };
    assert_eq!(order.status, "FILLED");
    assert_eq!(
        order.order_activity_collection.unwrap()[0]
            .execution_legs
            .as_ref()
            .unwrap()[0]
            .price,
        Some(1.2)
    );
    assert_eq!(cancels.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn preserves_chain_roots_and_quote_realtime_state() {
    let seen = Arc::new(AtomicUsize::new(0));
    let expiration_calls = seen.clone();
    let (client, _) = mock(store(false, 0), move |request| match request.path() {
        "/marketdata/v1/expirationchain" => {
            expiration_calls.fetch_add(1, Ordering::Relaxed);
            MockReply::json(200, json!({"expirationList":[
                {"expirationDate":"2026-12-31","standard":true},
                {"expirationDate":"2026-12-30"},
                {"expirationDate":"2026-12-31"},
                {"expirationDate":"invalid"}
            ]}))
        }
        "/marketdata/v1/chains" => {
            let params: BTreeMap<_, _> = request.query().into_iter().collect();
            assert_eq!(params["symbol"], "$SPX");
            assert_eq!(params["includeUnderlyingQuote"], "true");
            assert_eq!(params["fromDate"], params["toDate"]);
            let contract = |symbol| json!({
                "symbol":symbol,"putCall":"PUT","strikePrice":6900,
                "expirationDate":"2026-12-31T23:30:00-05:00","volatility":18.5,"delta":-999,"gamma":0.03
            });
            MockReply::json(200, json!({"symbol":"$SPX","status":"SUCCESS","underlyingPrice":-1,"underlying":{"bid":6900,"ask":6902},
                "putExpDateMap":{"2026-12-31:7":{"6900.0":[contract("SPX   261231P06900000"),contract("SPXW  261231P06900000")]}}
            }))
        }
        "/marketdata/v1/quotes" => {
            assert!(request.query().contains(&("symbols".to_owned(), "$SPX,SPXW  261231P06900000".to_owned())));
            MockReply::json(200, json!({
                "$spx":{"realtime":false,"quote":{"tradeTime":123}},
                "SPXW  261231P06900000":{"realtime":null,"reference":{"multiplier":100,"exerciseType":"E"}},
            }))
        }
        _ => panic!("unexpected endpoint"),
    }).await;
    let dates = client.expirations("$SPX").await.unwrap();
    assert_eq!(dates.len(), 2);
    assert!(dates[0].expiration_date < dates[1].expiration_date);
    assert_eq!(client.expirations("$spx").await.unwrap().len(), 2);
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    let query = ChainQuery {
        symbol: "$SPX",
        from_date: dates[1].expiration_date,
        to_date: dates[1].expiration_date,
        side: Some(OptionSide::Put),
        strike_count: None,
        root: None,
    };
    let chain = client.option_chain(query.clone()).await.unwrap();
    assert_eq!(chain.underlying_price, Some(6901.0));
    assert_eq!(
        chain
            .contracts
            .iter()
            .map(|option| option.root.as_str())
            .collect::<Vec<_>>(),
        ["SPX", "SPXW"]
    );
    assert_eq!(chain.contracts[1].volatility, Some(0.185));
    assert_eq!(chain.contracts[1].delta, None);
    let weekly = client
        .option_chain(ChainQuery {
            root: Some("SPXW"),
            ..query
        })
        .await
        .unwrap();
    assert_eq!(weekly.contracts.len(), 1);
    assert_eq!(weekly.contracts[0].root, "SPXW");
    let quotes = client
        .quotes(QuoteQuery {
            symbols: &["$SPX", "SPXW  261231P06900000"],
            ..QuoteQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(quotes["$SPX"].realtime, Some(false));
    assert_eq!(quotes["$SPX"].timestamp_ms(), Some(123));
    assert_eq!(quotes["SPXW  261231P06900000"].realtime, None);
    assert_eq!(quotes["SPXW  261231P06900000"].strike(), Some(6900.0));
}

#[tokio::test]
async fn rejects_chain_contracts_that_disagree_with_their_keys() {
    let (client, _) = mock(store(false, 0), |_| MockReply::json(200, json!({
        "symbol":"$SPX","callExpDateMap":{"2026-12-31:7":{"6900":[
            {"symbol":"SPXW  261231C06900000","putCall":"CALL","strikePrice":6901,"expirationDate":"2026-12-31"}
        ]}}
    }))).await;
    let date = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    assert!(matches!(
        client
            .option_chain(ChainQuery {
                symbol: "$SPX",
                from_date: date,
                to_date: date,
                side: Some(OptionSide::Call),
                strike_count: None,
                root: None,
            })
            .await,
        Err(Error::Malformed(_))
    ));
}

async fn ws_read(socket: &mut WebSocketStream<TcpStream>) -> Value {
    // Keepalives arrive whenever the client's clock says so.
    let message = loop {
        match socket.next().await.unwrap().unwrap() {
            Message::Ping(_) | Message::Pong(_) => continue,
            message => break message,
        }
    };
    let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    frame["requests"][0].clone()
}

async fn ws_send(socket: &mut WebSocketStream<TcpStream>, value: Value) {
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

async fn ws_ack(socket: &mut WebSocketStream<TcpStream>, request: &Value) {
    ws_send(socket, json!({"response":[{"service":request["service"],"command":request["command"],"requestid":request["requestid"],"content":{"code":"0"}}]})).await;
}

async fn ws_logout(socket: &mut WebSocketStream<TcpStream>) {
    let logout = ws_read(socket).await;
    assert_eq!(logout["command"], "LOGOUT");
    assert_eq!(logout["parameters"], json!({}));
    ws_ack(socket, &logout).await;
    let frame = socket.next().await.unwrap().unwrap();
    assert!(matches!(frame, Message::Close(_)));
    let _ = socket.flush().await;
}

#[tokio::test]
async fn stream_merges_fields_tracks_activity_and_logs_out() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}", listener.local_addr().unwrap());
    let (client, _) = mock(store(false, 0), move |request| {
        assert_eq!(request.path(), "/trader/v1/userPreference");
        MockReply::json(200, json!({"streamerInfo":[{
            "streamerSocketUrl":ws_url,"schwabClientCustomerId":"customer","schwabClientCorrelId":"correlation",
            "schwabClientChannel":"channel","schwabClientFunctionId":"function"
        }]}))
    }).await;
    let (added_tx, added_rx) = tokio::sync::oneshot::channel();
    let (removed_tx, removed_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(socket).await.unwrap();
        let login = ws_read(&mut socket).await;
        assert_eq!(login["command"], "LOGIN");
        assert_eq!(login["parameters"]["Authorization"], ACCESS);
        ws_send(&mut socket, json!({"response":[{"service":"ADMIN","command":"LOGIN","requestid":"999","content":{"code":0}}]})).await;
        ws_ack(&mut socket, &login).await;
        let equity = ws_read(&mut socket).await;
        assert_eq!(equity["command"], "SUBS");
        assert_eq!(equity["service"], "LEVELONE_EQUITIES");
        assert_eq!(equity["parameters"]["keys"], "ABC");
        ws_ack(&mut socket, &equity).await;
        let options = ws_read(&mut socket).await;
        assert_eq!(options["command"], "SUBS");
        assert_eq!(options["service"], "LEVELONE_OPTIONS");
        assert_eq!(options["parameters"]["keys"], "SPXW  261231P06900000");
        ws_ack(&mut socket, &options).await;
        let activity = ws_read(&mut socket).await;
        assert_eq!(activity["service"], "ACCT_ACTIVITY");
        assert_eq!(activity["parameters"]["fields"], "0,1,2,3");
        ws_ack(&mut socket, &activity).await;
        ws_send(&mut socket, json!({
            "notify":[{"heartbeat":"123"}],
            "data":[
                {"service":"LEVELONE_EQUITIES","content":[{"key":"abc","delayed":false,"1":10.0,"2":11.0,"34":Utc::now().timestamp_millis().to_string()}]},
                {"service":"LEVELONE_EQUITIES","content":[{"key":"ABC","1":null,"2":10.5}]},
                {"service":"LEVELONE_OPTIONS","content":[{"key":"SPXW 261231P06900000","2":1.0,"3":1.5}]},
                {"service":"ACCT_ACTIVITY","content":[{"seq":1},{"seq":"1"},{"seq":2}]}
            ]
        })).await;
        let added = ws_read(&mut socket).await;
        assert_eq!(added["command"], "ADD");
        assert_eq!(added["parameters"]["keys"], "DEF");
        ws_ack(&mut socket, &added).await;
        added_tx.send(()).unwrap();
        let removed = ws_read(&mut socket).await;
        assert_eq!(removed["command"], "UNSUBS");
        assert_eq!(removed["parameters"], json!({"keys":"ABC"}));
        ws_ack(&mut socket, &removed).await;
        removed_tx.send(()).unwrap();
        ws_logout(&mut socket).await;
    });
    let stream = client.start_stream().unwrap();
    assert!(matches!(client.start_stream(), Err(Error::StreamCapacity)));
    let mut events = stream.events();
    let abc = Subscription::equity("abc").unwrap();
    stream
        .subscribe([
            abc.clone(),
            Subscription::option("SPXW  261231P06900000").unwrap(),
            Subscription::account_activity(),
        ])
        .unwrap();
    timeout(Duration::from_secs(5), async {
        let mut sequences = Vec::new();
        let mut equity_events = 0;
        let mut heartbeat = false;
        while sequences.len() < 2 || equity_events < 2 || !heartbeat {
            match events.recv().await.unwrap() {
                StreamEvent::AccountActivity { sequence } => sequences.push(sequence),
                StreamEvent::QuoteUpdated {
                    service: StreamService::Equities,
                    ..
                } => equity_events += 1,
                StreamEvent::Heartbeat { timestamp_ms: 123 } => heartbeat = true,
                _ => {}
            }
        }
        assert_eq!(sequences, [Some(1), Some(2)]);
        let quote = stream.quote(StreamService::Equities, "aBc").unwrap();
        assert_eq!((quote.bid(), quote.ask()), (Some(10.0), Some(10.5)));
        assert!(
            stream
                .snapshot(StreamService::Options, "spxw  261231p06900000")
                .is_some()
        );
        assert!(
            stream
                .quote(StreamService::Options, "spxw  261231p06900000")
                .is_none()
        );
        stream
            .subscribe([Subscription::equity("def").unwrap()])
            .unwrap();
        added_rx.await.unwrap();
        stream.unsubscribe([&abc]).unwrap();
        assert!(stream.quote(StreamService::Equities, "ABC").is_none());
        removed_rx.await.unwrap();
        stream.shutdown().await;
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stream_recovers_from_code_20_with_fresh_preferences_and_subscriptions() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}", listener.local_addr().unwrap());
    let fetched = Arc::new(AtomicUsize::new(0));
    let requests = fetched.clone();
    let (client, _) = mock(store(false, 0), move |_| {
        let generation = requests.fetch_add(1, Ordering::Relaxed) + 1;
        MockReply::json(200, json!({"streamerInfo":[{
            "streamerSocketUrl":ws_url,"schwabClientCustomerId":"customer","schwabClientCorrelId":generation.to_string(),
            "schwabClientChannel":"channel","schwabClientFunctionId":"function"
        }]}))
    }).await;
    let (trigger_tx, trigger_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut first = accept_async(socket).await.unwrap();
        let login = ws_read(&mut first).await;
        assert_eq!(login["SchwabClientCorrelId"], "1");
        ws_ack(&mut first, &login).await;
        let sub = ws_read(&mut first).await;
        assert_eq!(sub["command"], "SUBS");
        ws_ack(&mut first, &sub).await;
        ws_send(
            &mut first,
            json!({"data":[{"service":"LEVELONE_EQUITIES","content":[
                {"key":"ABC","delayed":false,"1":10.0,"2":11.0}
            ]}]}),
        )
        .await;
        trigger_rx.await.unwrap();
        ws_send(&mut first, json!({"notify":[{"content":{"code":"20"}}]})).await;
        ws_logout(&mut first).await;
        let (socket, _) = listener.accept().await.unwrap();
        let mut second = accept_async(socket).await.unwrap();
        let login = ws_read(&mut second).await;
        assert_eq!(login["SchwabClientCorrelId"], "2");
        ws_ack(&mut second, &login).await;
        let sub = ws_read(&mut second).await;
        assert_eq!(sub["command"], "SUBS");
        assert_eq!(sub["parameters"]["keys"], "ABC");
        ws_ack(&mut second, &sub).await;
        ws_send(
            &mut second,
            json!({"data":[{"service":"LEVELONE_EQUITIES","content":[
                {"key":"ABC","delayed":false,"2":12.0}
            ]}]}),
        )
        .await;
        ws_logout(&mut second).await;
    });
    let stream = client.start_stream().unwrap();
    let mut events = stream.events();
    stream
        .subscribe([Subscription::equity("ABC").unwrap()])
        .unwrap();
    timeout(Duration::from_secs(8), async {
        while !matches!(
            events.recv().await.unwrap(),
            StreamEvent::QuoteUpdated { .. }
        ) {}
        assert!(stream.quote(StreamService::Equities, "ABC").is_some());
        trigger_tx.send(()).unwrap();
        while !matches!(events.recv().await.unwrap(), StreamEvent::Disconnected) {}
        assert!(stream.snapshot(StreamService::Equities, "ABC").is_none());
        while !matches!(
            events.recv().await.unwrap(),
            StreamEvent::QuoteUpdated { .. }
        ) {}
        let snapshot = stream.snapshot(StreamService::Equities, "ABC").unwrap();
        assert_eq!(snapshot.bid(), None);
        assert_eq!(snapshot.ask(), Some(12.0));
        assert!(stream.quote(StreamService::Equities, "ABC").is_none());
        stream.shutdown().await;
        server.await.unwrap();
    })
    .await
    .unwrap();
    assert_eq!(fetched.load(Ordering::Relaxed), 2);
}

#[cfg(windows)]
#[test]
fn dpapi_store_round_trips_app_credentials_and_serializes_the_streamer() {
    let directory =
        std::env::temp_dir().join(format!("griddle-schwab-test-{}", uuid::Uuid::new_v4()));
    let first = DpapiStore::at(directory.clone());
    let second = DpapiStore::at(directory.clone());
    assert!(first.load_app().unwrap().is_none());
    let stream_lease = first.try_lock_stream().unwrap().unwrap();
    assert!(second.try_lock_stream().unwrap().is_none());
    let app = AppCredentials::new("test-app", "test-key").unwrap();
    first.save_app(&app).unwrap();
    assert_eq!(second.load_app().unwrap().unwrap().app_key, app.app_key);
    assert!(second.has_app());

    assert!(second.load_tls_identity().unwrap().is_none());
    let identity = TlsIdentity {
        certificate: b"certificate-bytes".to_vec(),
        key: b"private-key-bytes".to_vec(),
        expires_at: Utc::now(),
    };
    first.save_tls_identity(&identity).unwrap();
    let loaded = second.load_tls_identity().unwrap().unwrap();
    assert_eq!(loaded.key, identity.key);
    assert_eq!(loaded.certificate, identity.certificate);
    let stored = std::fs::read(directory.join("callback-tls.dpapi")).unwrap();
    // The JSON payload holds the key as numbers, so look for both forms.
    for plain in [&b"private-key-bytes"[..], b"112,114,105,118,97,116,101"] {
        assert!(!stored.windows(plain.len()).any(|window| window == plain));
    }
    assert!(
        !std::fs::read(directory.join("schwab-app.dpapi"))
            .unwrap()
            .windows(b"test-app".len())
            .any(|window| window == b"test-app")
    );

    // A grant without a remembered connection stays in memory.
    let grant = store(false, 0).load_grant().unwrap().unwrap();
    let memory = MemoryStore::new(None, None, Some(second.clone()));
    assert_eq!(memory.app_source(), AppSource::Saved);
    memory.save_grant(&grant).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "callback-tls.dpapi",
            "schwab-app.dpapi",
            "schwab-auth.lock",
            "schwab-stream.lock"
        ]
    );

    first.forget_app().unwrap();
    assert!(!second.has_app());
    assert!(second.load_app().unwrap().is_none());
    // Forgetting again is not an error.
    first.forget_app().unwrap();

    drop(stream_lease);
    assert!(second.try_lock_stream().unwrap().is_some());
    for name in [
        "callback-tls.dpapi",
        "schwab-auth.lock",
        "schwab-stream.lock",
    ] {
        std::fs::remove_file(directory.join(name)).unwrap();
    }
    std::fs::remove_dir(directory).unwrap();
}

#[test]
fn pasted_token_errors_never_repeat_the_input() {
    for text in [
        "leaked-secret",
        r#"{"tokenDictionary":{"accessToken":1234,"refreshToken":"leaked-secret"}}"#,
        r#"{"tokenDictionary":{"accessToken":"leaked secret"}}"#,
        r#"{"tokenDictionary":{"accessToken":"","refreshToken":" "}}"#,
    ] {
        let error = TokenGrant::parse(text).unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid Schwab input: the token JSON was not recognized"
        );
        assert!(!format!("{error:?}").contains("leaked"));
    }
    let grant = TokenGrant::parse(
        "\u{feff}  {\"refreshProbeAfter\":\"2999-01-01T00:00:00Z\",\
         \"tokenDictionary\":{\"accessToken\":\"leaked-access\",\
         \"refreshToken\":\"leaked-refresh\",\"idToken\":\"leaked-id\"}}  ",
    )
    .unwrap();
    assert!(grant.refresh_probe_after.is_none());
    let printed = format!(
        "{grant:?}{:?}",
        AppCredentials::new("leaked-key", "leaked-secret").unwrap()
    );
    assert!(!printed.contains("leaked") && printed.contains("[redacted]"));
}

#[test]
fn an_exported_grant_is_pasted_back_unless_its_sign_in_ended() {
    let mut grant = store(false, 0).load_grant().unwrap().unwrap();
    grant.refresh_probe_after = Some(Utc::now());
    let exported = grant.export().unwrap();
    let back = TokenGrant::parse(exported.expose()).unwrap();
    grant.refresh_probe_after = None;
    assert_eq!(
        serde_json::to_value(&back).unwrap(),
        serde_json::to_value(&grant).unwrap()
    );
    // An hour-old access token is over; the sign-in is not until its seventh day.
    let ago = |time| Some(Utc::now() - time);
    grant.access_token_issued = ago(TimeDelta::hours(1));
    assert!(grant.export().is_some());
    grant.refresh_token_issued = ago(TimeDelta::days(7));
    assert!(grant.export().is_none());
    grant.access_token_issued = ago(TimeDelta::minutes(29));
    assert!(grant.export().is_some());
    grant.token_dictionary.access_token = Default::default();
    grant.token_dictionary.refresh_token = None;
    assert!(grant.export().is_none());
}

#[tokio::test]
async fn a_revoked_store_releases_no_cached_token() {
    let memory = Arc::new(MemoryStore::new(
        Some(store(false, 0).load_grant().unwrap().unwrap()),
        None,
        None,
    ));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let seen = reads.clone();
    tokio::spawn(serve(
        listener,
        Arc::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            MockReply::json(200, json!([]))
        }),
    ));
    let client = SchwabClient::with_config(
        memory.clone(),
        ClientConfig {
            rest_base: base.clone(),
            oauth_base: base,
            ..ClientConfig::default()
        },
    )
    .unwrap();
    client.account_numbers().await.unwrap();
    memory.revoke();
    assert!(matches!(
        client.account_numbers().await,
        Err(Error::AuthorizationRequired)
    ));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert!(matches!(
        memory.save_grant(&store(false, 0).load_grant().unwrap().unwrap()),
        Err(Error::AuthorizationRequired)
    ));
    assert!(!memory.has_grant());
}

#[tokio::test]
async fn change_frames_are_usable_again_after_a_silent_feed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}", listener.local_addr().unwrap());
    let (client, _) = mock(store(false, 0), move |_| {
        MockReply::json(200, json!({"streamerInfo":[{
            "streamerSocketUrl":ws_url,"schwabClientCustomerId":"customer","schwabClientCorrelId":"1",
            "schwabClientChannel":"channel","schwabClientFunctionId":"function"
        }]}))
    })
    .await;
    let (again_tx, again_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = accept_async(socket).await.unwrap();
        let login = ws_read(&mut socket).await;
        ws_ack(&mut socket, &login).await;
        let sub = ws_read(&mut socket).await;
        ws_ack(&mut socket, &sub).await;
        ws_send(
            &mut socket,
            json!({"data":[{"service":"LEVELONE_EQUITIES","content":[
                {"key":"ABC","delayed":false,"1":10.0,"2":11.0,"34":Utc::now().timestamp_millis()}
            ]}]}),
        )
        .await;
        again_rx.await.unwrap();
        // Only what moved, and no `delayed`.
        ws_send(
            &mut socket,
            json!({"data":[{"service":"LEVELONE_EQUITIES","content":[
                {"key":"ABC","1":10.5,"34":Utc::now().timestamp_millis()}
            ]}]}),
        )
        .await;
        ws_logout(&mut socket).await;
    });
    let stream = client.start_stream().unwrap();
    let mut events = stream.events();
    stream.set_market_activity(MarketActivity {
        equities_open: true,
        ..Default::default()
    });
    stream
        .subscribe([Subscription::equity("ABC").unwrap()])
        .unwrap();
    let quoted = async |events: &mut tokio::sync::broadcast::Receiver<StreamEvent>| {
        timeout(Duration::from_secs(5), async {
            while !matches!(
                events.recv().await.unwrap(),
                StreamEvent::QuoteUpdated { .. }
            ) {}
        })
        .await
        .unwrap();
    };
    quoted(&mut events).await;
    assert!(stream.quote(StreamService::Equities, "ABC").is_some());

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
    timeout(Duration::from_secs(5), async {
        while !matches!(
            events.recv().await.unwrap(),
            StreamEvent::FeedStale { feed: Feed::Equity }
        ) {}
    })
    .await
    .unwrap();
    assert!(stream.quote(StreamService::Equities, "ABC").is_none());
    let kept = stream.snapshot(StreamService::Equities, "ABC").unwrap();
    assert_eq!((kept.bid(), kept.delayed), (Some(10.0), Some(false)));

    again_tx.send(()).unwrap();
    quoted(&mut events).await;
    let quote = stream.quote(StreamService::Equities, "ABC").unwrap();
    assert_eq!((quote.bid(), quote.ask()), (Some(10.5), Some(11.0)));
    stream.shutdown().await;
    server.await.unwrap();
}

#[tokio::test]
async fn incomplete_market_or_product_hours_are_asked_again_soon() {
    let asked = Arc::new(AtomicUsize::new(0));
    let requests = asked.clone();
    let (client, _) = mock(store(false, 0), move |request| {
        assert_eq!(request.path(), "/marketdata/v1/markets");
        let closed = json!({"isOpen": false});
        match requests.fetch_add(1, Ordering::Relaxed) {
            0 => MockReply::json(200, json!({"equity":{"EQ":closed}})),
            1 => MockReply::json(200, json!({"equity":{"EQ":closed},"option":{"EQO":closed}})),
            _ => MockReply::json(
                200,
                json!({"equity":{"EQ":closed},"option":{"EQO":closed,"IND":closed}}),
            ),
        }
    })
    .await;
    let date = NaiveDate::from_ymd_opt(2030, 1, 18).unwrap();
    let ask = async || {
        let markets = client.market_hours(&["option", "equity"], date).await;
        (markets.unwrap().len(), asked.load(Ordering::Relaxed))
    };
    let pass = async |seconds| {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::time::resume();
    };
    assert_eq!(ask().await, (1, 1));
    assert_eq!(ask().await, (1, 1));
    pass(16).await;
    assert_eq!(ask().await, (2, 2));
    pass(16).await;
    assert_eq!(ask().await, (2, 3));
    // The complete answer is kept.
    pass(3_000).await;
    assert_eq!(ask().await, (2, 3));
}
