//! What the host records about itself: which spans and events are kept, how a
//! request is followed to the broker, and that a broken store changes nothing.
use std::{fs, sync::OnceLock};

use griddle_api::telemetry_routes;
use tracing::dispatcher::DefaultGuard;

use super::*;

const WAIT: Duration = Duration::from_secs(20);
/// A trace a caller names, and the header that names it.
const CALLER: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
const STRANGER: &str = "5bf92f3577b34da6a3ce929d0e0e4736";

fn traceparent(trace: &str) -> String {
    format!("00-{trace}-00f067aa0ba902b7-01")
}

/// Records what this test's thread does, until dropped.
pub(super) fn recording(telemetry: &Telemetry) -> DefaultGuard {
    // With one recorder registered, a call site first reached by another test's
    // thread would be remembered as never wanted.
    static SECOND: OnceLock<tracing::Dispatch> = OnceLock::new();
    SECOND.get_or_init(|| tracing::Dispatch::new(tracing_subscriber::registry()));
    tracing::dispatcher::set_default(&telemetry.dispatch())
}

/// A fixture's host that records into its directory.
struct Recorded {
    fixture: Fixture,
    telemetry: Telemetry,
    host: Host,
    app: Router,
    _default: DefaultGuard,
}

impl Recorded {
    async fn new(level: api::TelemetryLevel, live: bool) -> Self {
        Self::of(Fixture::new().await, level, live).await
    }

    async fn of(fixture: Fixture, level: api::TelemetryLevel, live: bool) -> Self {
        let telemetry = Telemetry::open(fixture.directory.path(), level, live);
        let default = recording(&telemetry);
        let host = Host::open(
            fixture.directory.path(),
            fixture.config.clone(),
            None,
            live,
            None,
            telemetry.clone(),
        )
        .unwrap();
        host.connect(grant(Utc::now()), None).await.unwrap();
        let app = fixture.router(&host);
        Self {
            fixture,
            telemetry,
            host,
            app,
            _default: default,
        }
    }

    async fn get(&self, path: &str) -> Value {
        assert!(self.telemetry.flush(WAIT));
        read(&self.app, &self.fixture, path).await
    }

    async fn logs(&self) -> Vec<Value> {
        rows(&self.get("/v1/telemetry/logs?limit=1000").await, "logs")
    }

    async fn traces(&self) -> Vec<Value> {
        rows(&self.get("/v1/telemetry/traces?limit=1000").await, "traces")
    }

    async fn trace(&self, id: &str) -> Value {
        self.get(&format!("/v1/telemetry/trace?traceId={id}")).await
    }

    /// Previews and sends the standard ticket, and returns the order's ID.
    async fn submit(&self, key: &str) -> Value {
        let preview = preview(&self.app, &self.fixture).await;
        let (status, body) = request(&self.app, submit(&self.fixture, &preview, key)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["order"]["orderId"].clone()
    }
}

pub(super) async fn read(app: &Router, fixture: &Fixture, path: &str) -> Value {
    let (status, body) = request(app, fixture.request(path, None)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

pub(super) fn rows(body: &Value, list: &str) -> Vec<Value> {
    body[list].as_array().unwrap().clone()
}

fn events(logs: &[Value]) -> Vec<&str> {
    logs.iter()
        .map(|log| log["event"].as_str().unwrap())
        .collect()
}

fn named<'a>(spans: &'a [Value], name: &str) -> &'a Value {
    spans
        .iter()
        .find(|span| span["name"] == name)
        .unwrap_or_else(|| panic!("no span {name}: {spans:#?}"))
}

#[tokio::test]
async fn only_griddles_own_code_is_recorded() {
    let recorded = Recorded::new(api::TelemetryLevel::Verbose, false).await;
    // A library's login message carries the access token.
    tracing::error!(name: "foreign", target: "tungstenite::protocol", "Sending {ACCESS}");
    tracing::error!(name: "foreign", target: "griddle_hostile", "Sending {ACCESS}");
    let span = tracing::info_span!(target: "hyper::proto", "foreign");
    drop(span.entered());
    tracing::warn!(name: "stream.fault", target: "griddle_schwab::stream", "The stream failed");

    let logs = recorded.logs().await;
    assert!(events(&logs).contains(&"stream.fault"), "{logs:#?}");
    assert!(!events(&logs).contains(&"foreign"), "{logs:#?}");
    let traces = recorded.traces().await;
    assert!(traces.iter().all(|span| span["name"] != "foreign"));
}

#[tokio::test]
async fn a_live_submit_is_one_trace_from_the_request_to_the_broker() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, true).await;
    let order = recorded.submit("one-trace").await;

    let server = format!("POST {}", api::routes::ORDER_SUBMIT);
    let traces = recorded.traces().await;
    let trace = named(&traces, &server)["traceId"].as_str().unwrap();
    let read = recorded.trace(trace).await;
    let spans = rows(&read, "spans");
    let server = named(&spans, &server);
    let send = named(&spans, "order.send");
    let broker = named(&spans, "POST /trader/v1/accounts/{account}/orders");
    assert_eq!(server["kind"], "server");
    assert_eq!(server["parentSpanId"], Value::Null);
    assert_eq!(server["attributes"]["http.response.status_code"], 200);
    assert_eq!(server["target"], "griddle_host::access");
    assert_eq!(send["parentSpanId"], server["spanId"]);
    assert_eq!(broker["parentSpanId"], send["spanId"]);
    assert_eq!(broker["kind"], "client");
    assert_eq!(broker["target"], "griddle_schwab::rest");
    assert_eq!(broker["attributes"]["http.response.status_code"], 201);

    let logs = rows(&read, "logs");
    for event in [
        "order.submitted",
        "order.send_started",
        "order.send_finished",
    ] {
        let log = logs.iter().find(|log| log["event"] == event);
        let log = log.unwrap_or_else(|| panic!("no {event}: {logs:#?}"));
        assert_eq!(log["attributes"]["griddle.order.id"], order, "{event}");
        assert!(log["spanId"].is_string(), "{log}");
    }
    // The same rows answer for the order.
    let path = format!(
        "/v1/telemetry/logs?attribute=griddle.order.id%3D{}",
        order.as_str().unwrap()
    );
    let found = rows(&recorded.get(&path).await, "logs");
    assert!(
        events(&found).contains(&"order.send_finished"),
        "{found:#?}"
    );
}

#[tokio::test]
async fn a_callers_trace_is_joined_only_with_a_valid_bearer() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    let health = |token: &str, trace: &str| {
        let mut req = make_request(api::routes::HEALTH, Some(HOST), Some(token), None);
        req.headers_mut()
            .insert("traceparent", traceparent(trace).parse().unwrap());
        req
    };
    let (status, _) = request(&recorded.app, health(&recorded.fixture.token, CALLER)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request(&recorded.app, health("incorrect", STRANGER)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let joined = rows(&recorded.trace(CALLER).await, "spans");
    let span = named(&joined, &format!("GET {}", api::routes::HEALTH));
    assert_eq!(span["parentSpanId"], "00f067aa0ba902b7");
    let refused = recorded.trace(STRANGER).await;
    assert_eq!(rows(&refused, "spans"), Vec::<Value>::new(), "{refused}");
    let logs = recorded.logs().await;
    let refusal = logs
        .iter()
        .find(|log| log["event"] == "http.request.failed")
        .unwrap();
    assert_ne!(refusal["traceId"], STRANGER);
}

#[tokio::test]
async fn a_quick_poll_is_counted_but_not_stored() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    let health = format!("GET {}", api::routes::HEALTH);
    for _ in 0..20 {
        read(&recorded.app, &recorded.fixture, api::routes::HEALTH).await;
    }
    let traces = recorded.traces().await;
    assert!(traces.iter().all(|span| span["name"] != health.as_str()));

    let metrics = recorded
        .get("/v1/telemetry/metrics?name=http.server.request.duration")
        .await;
    let counted: u64 = rows(&metrics, "series")
        .iter()
        .filter(|series| series["attributes"]["http.route"] == api::routes::HEALTH)
        .map(|series| series["count"].as_u64().unwrap())
        .sum();
    assert_eq!(counted, 20, "{metrics}");
    let status = recorded.get(telemetry_routes::STATUS).await;
    assert!(
        status["suppressed"]["routine"].as_u64().unwrap() >= 20,
        "{status}"
    );

    let verbose = Some(json!({"level":"verbose"}));
    let level = recorded.fixture.request(telemetry_routes::LEVEL, verbose);
    assert_eq!(request(&recorded.app, level).await.0, StatusCode::OK);
    read(&recorded.app, &recorded.fixture, api::routes::HEALTH).await;
    let traces = recorded.traces().await;
    assert!(traces.iter().any(|span| span["name"] == health.as_str()));
}

#[tokio::test]
async fn a_raised_level_applies_at_once_and_ends_by_itself() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    let change = |body: Value| {
        recorded
            .fixture
            .request(telemetry_routes::LEVEL, Some(body))
    };
    for minutes in [0, 241] {
        let body = json!({"level":"verbose","minutes":minutes});
        let (status, refused) = request(&recorded.app, change(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(refused["message"], "minutes must be 1 to 240");
    }
    let detail = |event: &str| match event {
        "before" => tracing::debug!(name: "before", target: "griddle_host::test", "detail"),
        "during" => tracing::debug!(name: "during", target: "griddle_host::test", "detail"),
        _ => tracing::debug!(name: "after", target: "griddle_host::test", "detail"),
    };
    detail("before");
    tokio::time::pause();
    let (status, raised) = request(
        &recorded.app,
        change(json!({"level":"verbose","minutes":1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raised}");
    assert!(raised["levelExpiresAt"].is_i64(), "{raised}");
    detail("during");
    tokio::time::advance(Duration::from_secs(59)).await;
    let now = recorded.get(telemetry_routes::STATUS).await;
    assert_eq!(now["level"], "verbose");
    tokio::time::advance(Duration::from_secs(2)).await;
    detail("after");
    let now = recorded.get(telemetry_routes::STATUS).await;
    assert_eq!(now["level"], "status");
    assert_eq!(now["levelExpiresAt"], Value::Null);

    let logs = recorded.logs().await;
    let detail: Vec<_> = events(&logs)
        .into_iter()
        .filter(|event| ["before", "during", "after"].contains(event))
        .collect();
    assert_eq!(detail, ["during"]);
}

#[tokio::test]
async fn telemetry_routes_are_guarded_and_check_what_they_are_asked() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    let trace = format!("{}?traceId={CALLER}", telemetry_routes::TRACE);
    for (path, body) in [
        (telemetry_routes::STATUS, None),
        (telemetry_routes::LOGS, None),
        (telemetry_routes::TRACES, None),
        (trace.as_str(), None),
        (telemetry_routes::METRICS, None),
        (telemetry_routes::LEVEL, Some(json!({"level":"verbose"}))),
    ] {
        let bare = make_request(path, Some(HOST), None, body.clone());
        let (status, refused) = request(&recorded.app, bare).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {refused}");
        let mut foreign = recorded.fixture.request(path, body);
        foreign
            .headers_mut()
            .insert(header::ORIGIN, "http://example.invalid".parse().unwrap());
        let (status, refused) = request(&recorded.app, foreign).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {refused}");
    }
    for query in [
        "logs?limit=0",
        "logs?limit=1001",
        "logs?level=loud",
        "logs?attribute=symbol%3DSPX",
        "logs?attribute=%27)%20OR%201%3D1%20--%3Dx",
        "logs?attribute=griddle.order.id",
        "logs?traceId=1",
        "traces?limit=0",
        "trace?traceId=%27",
        "trace",
    ] {
        let path = format!("/v1/telemetry/{query}");
        let (status, refused) = request(&recorded.app, recorded.fixture.request(&path, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {refused}");
    }
    let level = recorded.get(telemetry_routes::STATUS).await;
    assert_eq!(level["level"], "status");
}

#[tokio::test]
async fn a_store_that_cannot_be_used_changes_nothing_else() {
    enum Broken {
        Locked,
        Directory,
        Garbage,
    }
    for broken in [Broken::Locked, Broken::Directory, Broken::Garbage] {
        let fixture = Fixture::new().await;
        let path = fixture.directory.path().join("telemetry.sqlite3");
        let garbage = "not a database ".repeat(1_000);
        let mut lock = None;
        match broken {
            // Taken below, once the host records into it.
            Broken::Locked => {}
            Broken::Directory => fs::create_dir(&path).unwrap(),
            Broken::Garbage => fs::write(&path, &garbage).unwrap(),
        }
        let recorded = Recorded::of(fixture, api::TelemetryLevel::Status, true).await;
        let (app, fixture) = (&recorded.app, &recorded.fixture);
        if matches!(broken, Broken::Locked) {
            assert!(recorded.telemetry.flush(WAIT));
            let holder = database_at(&path);
            holder.execute_batch("BEGIN IMMEDIATE").unwrap();
            lock = Some(holder);
        }
        read(app, fixture, api::routes::HEALTH).await;
        let order = recorded.submit("unaffected").await;
        let cancel = Some(json!({"orderId":order}));
        let (status, canceled) =
            request(app, fixture.request(api::routes::CANCEL_ORDER, cancel)).await;
        assert_eq!(status, StatusCode::OK, "{canceled}");
        assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.mock.cancels.load(Ordering::SeqCst), 1);

        match broken {
            Broken::Locked => {
                assert!(recorded.telemetry.flush(WAIT));
                drop(lock.take());
                let status = recorded.get(telemetry_routes::STATUS).await;
                assert!(
                    status["dropped"]["locked"].as_u64().unwrap() > 0,
                    "{status}"
                );
            }
            Broken::Directory => {
                recorded.telemetry.flush(WAIT);
                let status = read(app, fixture, telemetry_routes::STATUS).await;
                assert_eq!(status["available"], false, "{status}");
                let logs = fixture.request(telemetry_routes::LOGS, None);
                let (status, body) = request(app, logs).await;
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
            }
            Broken::Garbage => {
                let logs = recorded.logs().await;
                assert!(events(&logs).contains(&"order.submitted"), "{logs:#?}");
                let aside = fixture.directory.path().join("telemetry-corrupt.sqlite3");
                assert_eq!(fs::read_to_string(aside).unwrap(), garbage);
            }
        }
        recorded.telemetry.shutdown();
    }
}

fn database_at(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}

#[tokio::test]
async fn the_offline_read_answers_as_the_route_did() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    let quotes = recorded.fixture.request("/v1/quotes?symbols=SPX", None);
    *recorded.fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Unavailable;
    assert!(!request(&recorded.app, quotes).await.0.is_success());
    let logs = recorded.get("/v1/telemetry/logs?level=warning").await;
    let trace = rows(&logs, "logs")[0]["traceId"]
        .as_str()
        .unwrap()
        .to_owned();
    let spans = recorded.trace(&trace).await;
    let Recorded {
        fixture,
        telemetry,
        host,
        app,
        ..
    } = recorded;
    drop((app, host));
    telemetry.shutdown();

    // As after a host that left nothing but its telemetry.
    let directory = tempfile::tempdir().unwrap();
    for entry in fs::read_dir(fixture.directory.path()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_string_lossy().starts_with("telemetry") {
            fs::copy(entry.path(), directory.path().join(entry.file_name())).unwrap();
        }
    }
    let offline = |query: &str| -> Value {
        let text = griddle_host::read_offline(directory.path(), query).unwrap();
        serde_json::from_str(&text).unwrap()
    };
    assert_eq!(offline("logs?level=warning"), logs);
    assert_eq!(offline(&format!("trace?traceId={trace}")), spans);
    let status = offline("status");
    assert_eq!(status["available"], true);
    assert_eq!(status["level"], Value::Null);
    for refused in ["/v1/telemetry/logs", "level", "logs?limit=0"] {
        assert!(griddle_host::read_offline(directory.path(), refused).is_err());
    }
    let empty = tempfile::tempdir().unwrap();
    assert!(griddle_host::read_offline(empty.path(), "logs").is_err());
    assert_eq!(fs::read_dir(empty.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn the_cleanup_job_deletes_only_what_is_too_old() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    assert!(recorded.telemetry.flush(WAIT));
    let path = recorded.fixture.directory.path().join("telemetry.sqlite3");
    let db = database_at(&path);
    let current: i64 = db
        .query_row("SELECT max(id) FROM runs", [], |row| row.get(0))
        .unwrap();
    let ago = |days: i64| (Utc::now() - chrono::Duration::days(days)).timestamp_nanos_opt();
    // Ten days always hold more than four working days; 45 more than a month.
    for (days, rows) in [(10, 3_000), (0, 5)] {
        db.execute_batch("BEGIN").unwrap();
        for _ in 0..rows {
            db.execute(
                "INSERT INTO logs(run_id, time_unix_nano, severity_number, severity_text,
                 event_name, target, body, attributes)
                 VALUES(?1, ?2, 9, 'INFO', 'test.old', 'griddle_host', ?3, '{}')",
                rusqlite::params![current, ago(days), "filler ".repeat(30)],
            )
            .unwrap();
            db.execute(
                "INSERT INTO spans(run_id, trace_id, span_id, local_root, name, kind, target,
                 start_unix_nano, end_unix_nano, status, attributes)
                 VALUES(?1, 'old', 'old', 1, 'test.old', 'internal', 'griddle_host', ?2, ?2,
                 'unset', '{}')",
                rusqlite::params![current, ago(days)],
            )
            .unwrap();
        }
        db.execute_batch("COMMIT").unwrap();
    }
    let earlier = current + 100;
    db.execute(
        "INSERT INTO runs(id, started_unix_nano, resource) VALUES(?1, ?2, '{}')",
        rusqlite::params![earlier, ago(90)],
    )
    .unwrap();
    for (series, run, ages) in [
        (901, earlier, &[45][..]),
        (902, current, &[45]),
        (903, current, &[20]),
    ] {
        db.execute(
            "INSERT INTO metric_series(id, run_id, name, unit, kind, attributes)
             VALUES(?1, ?2, 'test.series', '1', 'sum', ?3)",
            rusqlite::params![series, run, format!("{{\"n\":{series}}}")],
        )
        .unwrap();
        for days in ages {
            db.execute(
                "INSERT INTO metric_points VALUES(?1, ?2, ?2, 1, 1.0, NULL, NULL, NULL)",
                rusqlite::params![series, ago(*days)],
            )
            .unwrap();
        }
    }
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |row| row.get(0)).unwrap() };
    let pages = count("PRAGMA page_count");

    let (app, fixture) = (&recorded.app, &recorded.fixture);
    let run = super::jobs::run(app, fixture, "telemetryCleanup").await;
    assert_eq!(run["outcome"], "succeeded", "{run}");
    assert_eq!(
        run["summary"],
        "Deleted 3000 logs, 3000 spans, 2 metric points"
    );
    assert_eq!(
        count("SELECT count(*) FROM logs WHERE event_name = 'test.old'"),
        5
    );
    assert_eq!(
        count("SELECT count(*) FROM spans WHERE name = 'test.old'"),
        5
    );
    assert_eq!(count("PRAGMA freelist_count"), 0);
    assert!(count("PRAGMA page_count") < pages / 2);
    let series = "SELECT group_concat(id) FROM (SELECT id FROM metric_series
        WHERE name = 'test.series' ORDER BY id)";
    let series: String = db.query_row(series, [], |row| row.get(0)).unwrap();
    // This run's series outlives its points, so that later ones have a home.
    assert_eq!(series, "902,903");
    assert_eq!(
        count(&format!("SELECT count(*) FROM runs WHERE id = {earlier}")),
        0
    );

    let again = super::jobs::run(app, fixture, "telemetryCleanup").await;
    assert_eq!(again["outcome"], "skipped", "{again}");
    assert_eq!(again["summary"], "Nothing to delete");
    let metrics = recorded
        .get("/v1/telemetry/metrics?name=griddle.job.duration")
        .await;
    assert!(!rows(&metrics, "series").is_empty(), "{metrics}");
}

#[tokio::test]
async fn a_callers_trace_keeps_its_logs_though_the_same_was_just_stored() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    // A failed expiry read is not cached, so every request reaches the broker.
    let mock = &recorded.fixture.mock;
    mock.expirations_unavailable.store(true, Ordering::SeqCst);
    let expiries = |trace: Option<&str>| {
        let mut req = recorded.fixture.request("/v1/expirations?symbol=SPX", None);
        if let Some(trace) = trace {
            req.headers_mut()
                .insert("traceparent", traceparent(trace).parse().unwrap());
        }
        req
    };
    // The page polls, then a command fails the same way, twice.
    for trace in [None, Some(CALLER), Some(STRANGER), None, None] {
        let (status, body) = request(&recorded.app, expiries(trace)).await;
        assert!(!status.is_success(), "{trace:?}: {body}");
    }
    for trace in [CALLER, STRANGER] {
        let logs = rows(&recorded.trace(trace).await, "logs");
        for event in ["broker.request.failed", "http.request.failed"] {
            assert!(events(&logs).contains(&event), "{trace} {event}: {logs:#?}");
        }
    }
    // The page's own repeats are still left out.
    let logs = recorded.logs().await;
    for event in ["broker.request.failed", "http.request.failed"] {
        let stored = events(&logs).into_iter().filter(|e| *e == event).count();
        assert_eq!(stored, 3, "{event}: {logs:#?}");
    }
}

#[tokio::test]
async fn an_order_whose_outcome_is_unknown_is_listed_with_the_errors() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, true).await;
    let (app, fixture) = (&recorded.app, &recorded.fixture);
    let order = recorded.submit("cancel-unknown").await;
    fixture.mock.cancel_failure.store(500, Ordering::SeqCst);
    let cancel = Some(json!({"orderId":order}));
    let (status, canceled) = request(app, fixture.request(api::routes::CANCEL_ORDER, cancel)).await;
    assert_eq!(status, StatusCode::OK, "{canceled}");
    assert_eq!(canceled["cancellationState"], "unknown");
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let preview = preview(app, fixture).await;
    let (_, sent) = request(app, submit(fixture, &preview, "send-unknown")).await;
    assert_eq!(sent["order"]["submissionState"], "unknown");

    let failed = recorded
        .get("/v1/telemetry/traces?errorsOnly=true&limit=1000")
        .await;
    for (route, span) in [
        (api::routes::CANCEL_ORDER, "order.cancel"),
        (api::routes::ORDER_SUBMIT, "order.send"),
    ] {
        let name = format!("POST {route}");
        let roots = rows(&failed, "traces");
        let trace = named(&roots, &name)["traceId"].as_str().unwrap();
        let spans = rows(&recorded.trace(trace).await, "spans");
        assert_eq!(named(&spans, span)["status"], "error", "{span}");
    }
}

#[tokio::test]
async fn an_interrupted_cancellation_is_logged_when_the_host_starts() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, true).await;
    let order = recorded.submit("interrupted-cancel").await;
    let Recorded {
        fixture,
        telemetry,
        host,
        app,
        _default,
    } = recorded;
    drop((app, host));
    database(fixture.directory.path())
        .execute("UPDATE order_intents SET cancel_state='sending'", [])
        .unwrap();
    let host = Host::open(
        fixture.directory.path(),
        fixture.config.clone(),
        None,
        false,
        None,
        telemetry.clone(),
    )
    .unwrap();
    assert!(telemetry.flush(WAIT));
    let app = fixture.router(&host);
    let logs = rows(
        &read(&app, &fixture, "/v1/telemetry/logs?level=warning").await,
        "logs",
    );
    let log = logs
        .iter()
        .find(|log| log["event"] == "order.cancel_recovered_unknown");
    let log = log.unwrap_or_else(|| panic!("no log: {logs:#?}"));
    assert_eq!(log["attributes"]["griddle.order.id"], order);
}

#[tokio::test]
async fn metric_points_are_returned_up_to_a_limit() {
    let recorded = Recorded::new(api::TelemetryLevel::Status, false).await;
    assert!(recorded.telemetry.flush(WAIT));
    let db = database_at(&recorded.fixture.directory.path().join("telemetry.sqlite3"));
    let now = Utc::now().timestamp_nanos_opt().unwrap();
    // 150 older points of one series, then 100 of another.
    for (series, count, age) in [(901, 150, 600), (902, 100, 100)] {
        db.execute(
            "INSERT INTO metric_series(id, run_id, name, unit, kind, attributes)
             VALUES(?1, 1, 'test.series', '1', 'sum', ?2)",
            rusqlite::params![series, format!("{{\"n\":{series}}}")],
        )
        .unwrap();
        for index in 0..count {
            let at = now - (age - index / 2) * 1_000_000_000;
            db.execute(
                "INSERT INTO metric_points VALUES(?1, ?2, ?2, 1, 1.0, NULL, NULL, NULL)",
                rusqlite::params![series, at],
            )
            .unwrap();
        }
    }
    let base = "/v1/telemetry/metrics?name=test.series";
    for (query, returned, truncated) in [
        ("&points=true", [0, 100], true),
        ("&points=true&limit=101", [1, 100], true),
        ("&points=true&limit=1000", [150, 100], false),
    ] {
        let read = recorded.get(&format!("{base}{query}")).await;
        let series = rows(&read, "series");
        let points: Vec<_> = series
            .iter()
            .map(|series| series["points"].as_array().unwrap().len())
            .collect();
        assert_eq!(points, returned, "{query}");
        assert_eq!(read["truncated"], truncated, "{query}");
        // Totals cover the whole window.
        assert_eq!(series[0]["count"], 150);
        assert_eq!(series[1]["count"], 100);
    }
    let read = recorded.get(base).await;
    assert_eq!(read["truncated"], false);
    for limit in [0, 1001] {
        let path = format!("{base}&points=true&limit={limit}");
        let (status, body) = request(&recorded.app, recorded.fixture.request(&path, None)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
}
