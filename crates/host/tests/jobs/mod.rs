//! The jobs routes: schedules and their bounds, manual runs, and history.
use chrono::TimeDelta;
use tokio::time::{sleep, timeout};

use super::{security::*, *};

const TRACKING: &str = "orderTracking";
const TOKEN: &str = "tokenRefresh";
const CLEANUP: &str = "telemetryCleanup";
const CAPTURE: &str = "positionPriceCapture";

fn job<'a>(jobs: &'a Value, id: &str) -> &'a Value {
    jobs["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["id"] == id)
        .unwrap()
}

async fn jobs_of(app: &Router, fixture: &Fixture) -> Value {
    ok(app, fixture.request(api::routes::JOBS, None)).await
}

async fn history(app: &Router, fixture: &Fixture, id: &str) -> Vec<Value> {
    let path = format!("{}?job={id}", api::routes::JOB_HISTORY);
    ok(app, fixture.request(&path, None)).await["runs"]
        .as_array()
        .unwrap()
        .clone()
}

fn change(fixture: &Fixture, body: Value) -> Request<Body> {
    fixture.request(api::routes::JOB_SCHEDULE, Some(body))
}

fn run_now(fixture: &Fixture, id: &str) -> Request<Body> {
    fixture.request(api::routes::RUN_JOB, Some(json!({ "job": id })))
}

async fn idle(app: &Router, fixture: &Fixture, id: &str) {
    timeout(Duration::from_secs(30), async {
        while job(&jobs_of(app, fixture).await, id)["running"] == true {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}

/// Runs a job by hand and returns the entry it left.
pub(super) async fn run(app: &Router, fixture: &Fixture, id: &str) -> Value {
    ok(app, run_now(fixture, id)).await;
    idle(app, fixture, id).await;
    history(app, fixture, id).await.remove(0)
}

/// A refreshable token whose access expires in `minutes`.
fn expiring_in(minutes: i64) -> Value {
    refreshable(ACCESS, Utc::now() - TimeDelta::minutes(30 - minutes))
}

async fn connect(app: &Router, fixture: &Fixture, body: Value) -> Value {
    ok(app, paste(fixture, body)).await
}

fn errors(run: &Value) -> Vec<&str> {
    run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|step| step["error"] == true)
        .map(|step| step["message"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn job_routes_are_behind_the_same_guard_as_every_route() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let history = format!("{}?job=orderTracking", api::routes::JOB_HISTORY);
    for (path, body) in [
        (api::routes::JOBS, None),
        (history.as_str(), None),
        (
            api::routes::JOB_SCHEDULE,
            Some(json!({"job": TRACKING, "enabled": false})),
        ),
        (api::routes::RUN_JOB, Some(json!({"job": TRACKING}))),
    ] {
        let mut foreign = fixture.request(path, body.clone());
        foreign
            .headers_mut()
            .insert(header::ORIGIN, "http://example.invalid".parse().unwrap());
        for (req, expected) in [
            (
                make_request(path, Some(HOST), None, body.clone()),
                "unauthorized",
            ),
            (
                make_request(path, Some(HOST), Some("incorrect"), body.clone()),
                "unauthorized",
            ),
            (
                make_request(
                    path,
                    Some("localhost:17345"),
                    Some(&fixture.token),
                    body.clone(),
                ),
                "invalidHost",
            ),
            (foreign, "invalidHost"),
        ] {
            assert_eq!(request(&app, req).await.1["code"], expected, "{path}");
        }
        // Each route takes one method.
        let other = body.is_none().then(|| json!({}));
        let (status, _) = request(&app, fixture.request(path, other)).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{path}");
    }
    assert_eq!(
        job(&jobs_of(&app, &fixture).await, TRACKING)["enabled"],
        true
    );
    assert!(history_is_empty(&app, &fixture).await);
}

async fn history_is_empty(app: &Router, fixture: &Fixture) -> bool {
    history(app, fixture, TRACKING).await.is_empty()
        && history(app, fixture, TOKEN).await.is_empty()
}

#[tokio::test]
async fn schedules_start_at_their_defaults_and_stay_within_bounds() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let listed = jobs_of(&app, &fixture).await;
    let tracking = job(&listed, TRACKING);
    assert_eq!(tracking["enabled"], true);
    assert_eq!(
        tracking["intervalSeconds"],
        json!({"value": 15, "min": 15, "max": 900})
    );
    assert_eq!(tracking["waitingFor"], Value::Null);
    assert_eq!(tracking["lastRun"], Value::Null);
    let token = job(&listed, TOKEN);
    assert_eq!(token["enabled"], false);
    assert_eq!(
        token["intervalSeconds"],
        json!({"value": 1500, "min": 300, "max": 1500})
    );
    assert_eq!(token["waitingFor"], "connection");
    let cleanup = job(&listed, CLEANUP);
    assert_eq!(cleanup["enabled"], true);
    assert_eq!(
        cleanup["intervalSeconds"],
        json!({"value": 21600, "min": 3600, "max": 86400})
    );
    assert_eq!(cleanup["waitingFor"], Value::Null);
    assert_eq!(
        job(&listed, CAPTURE)["intervalSeconds"],
        json!({"value":180,"min":180,"max":180})
    );
    assert_eq!(job(&listed, CAPTURE)["waitingFor"], "connection");

    for (refused, message) in [
        (
            json!({"job": TRACKING, "intervalSeconds": 14}),
            "Order tracking runs every 15 to 900 seconds",
        ),
        (
            // The pause that came with it is not saved either.
            json!({"job": TRACKING, "enabled": false, "intervalSeconds": 901}),
            "Order tracking runs every 15 to 900 seconds",
        ),
        (
            json!({"job": TOKEN, "intervalSeconds": 1560}),
            "Token refresh runs every 5 to 25 whole minutes",
        ),
        (
            json!({"job": TOKEN, "intervalSeconds": 240}),
            "Token refresh runs every 5 to 25 whole minutes",
        ),
        (
            json!({"job": TOKEN, "enabled": true, "intervalSeconds": 330}),
            "Token refresh runs every 5 to 25 whole minutes",
        ),
        (
            json!({"job": CLEANUP, "intervalSeconds": 1800}),
            "Telemetry cleanup runs every 1 to 24 whole hours",
        ),
        (
            json!({"job": CLEANUP, "intervalSeconds": 90000}),
            "Telemetry cleanup runs every 1 to 24 whole hours",
        ),
        (
            json!({"job": CLEANUP, "intervalSeconds": 5400}),
            "Telemetry cleanup runs every 1 to 24 whole hours",
        ),
    ] {
        let (status, body) = request(&app, change(&fixture, refused.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(body["message"], message, "{refused}");
    }
    assert_eq!(jobs_of(&app, &fixture).await, listed);

    for (id, interval) in [
        (TRACKING, 900),
        (TRACKING, 15),
        (TOKEN, 300),
        (TOKEN, 1500),
        (CLEANUP, 3600),
        (CLEANUP, 86400),
    ] {
        let changed = ok(
            &app,
            change(&fixture, json!({"job": id, "intervalSeconds": interval})),
        )
        .await;
        assert_eq!(job(&changed, id)["intervalSeconds"]["value"], interval);
    }
}

#[tokio::test]
async fn schedules_survive_a_restart_and_agree_with_the_token_dialog() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let token = |app: &Router| {
        let (app, req) = (app.clone(), fixture.request(api::routes::TOKEN, None));
        async move { ok(&app, req).await }
    };
    assert_eq!(token(&app).await["autoRefreshSeconds"], 1500);
    ok(
        &app,
        change(
            &fixture,
            json!({"job": TRACKING, "enabled": false, "intervalSeconds": 60}),
        ),
    )
    .await;
    ok(
        &app,
        change(
            &fixture,
            json!({"job": TOKEN, "enabled": true, "intervalSeconds": 600}),
        ),
    )
    .await;
    let status = token(&app).await;
    assert_eq!(status["autoRefresh"], true);
    assert_eq!(status["autoRefreshSeconds"], 600);

    drop(app);
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let listed = jobs_of(&app, &fixture).await;
    assert_eq!(job(&listed, TRACKING)["enabled"], false);
    assert_eq!(job(&listed, TRACKING)["intervalSeconds"]["value"], 60);
    assert_eq!(job(&listed, TOKEN)["enabled"], true);
    assert_eq!(job(&listed, TOKEN)["intervalSeconds"]["value"], 600);

    // The dialog's checkbox is the job's pause.
    ok(
        &app,
        fixture.request(
            api::routes::TOKEN_AUTO_REFRESH,
            Some(json!({"enabled": false})),
        ),
    )
    .await;
    assert_eq!(job(&jobs_of(&app, &fixture).await, TOKEN)["enabled"], false);
    let resumed = ok(
        &app,
        change(&fixture, json!({"job": TOKEN, "enabled": true})),
    )
    .await;
    assert_eq!(job(&resumed, TOKEN)["intervalSeconds"]["value"], 600);
    assert_eq!(token(&app).await["autoRefresh"], true);
}

#[tokio::test]
async fn databases_from_versions_1_and_2_gain_the_history() {
    for version in [1, 2] {
        let fixture = Fixture::new().await;
        let db = database(fixture.directory.path());
        db.execute_batch(include_str!("../../src/schema.sql"))
            .unwrap();
        if version == 2 {
            db.execute_batch(
                "CREATE TABLE settings (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL);
                 INSERT INTO settings VALUES ('autoRefresh', 1);
                 INSERT INTO settings VALUES ('tokenRefresh.intervalSeconds', 30);
                 INSERT INTO settings VALUES ('tokenRefresh.leadMinutes', 5);
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        db.execute("INSERT INTO previews VALUES ('earlier', '{}')", [])
            .unwrap();

        let app = fixture.router(&fixture.open(fixture.config.clone()));
        let now = db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0));
        assert_eq!(now.unwrap(), 10);
        let listed = jobs_of(&app, &fixture).await;
        assert_eq!(job(&listed, TOKEN)["enabled"], version == 2);
        // Earlier timings meant something else and do not become this one.
        assert_eq!(job(&listed, TOKEN)["intervalSeconds"]["value"], 1500);
        assert_eq!(job(&listed, TRACKING)["enabled"], true);
        let entry = run(&app, &fixture, TRACKING).await;
        assert_eq!(entry["outcome"], "skipped");
        assert!(entry["runId"].as_str().unwrap().starts_with("run_"));
        assert!(
            job(&listed, TRACKING)["jobId"]
                .as_str()
                .unwrap()
                .starts_with("job_")
        );
        let kept = db.query_row("SELECT id FROM previews", [], |row| row.get::<_, String>(0));
        assert_eq!(kept.unwrap(), "earlier");

        drop(app);
        let app = fixture.router(&fixture.open(fixture.config.clone()));
        assert_eq!(history(&app, &fixture, TRACKING).await, [entry]);
    }
}

async fn paper_position(app: &Router, fixture: &Fixture, key: &str) -> String {
    let preview = preview_mode(app, fixture, "paper").await;
    ok(app, submit(fixture, &preview, key)).await["positionId"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn prices(app: &Router, fixture: &Fixture, id: &str, page: &str) -> Value {
    ok(
        app,
        fixture.request(
            &format!(
                "{}?positionId={id}{page}",
                api::routes::POSITION_PRICE_HISTORY
            ),
            None,
        ),
    )
    .await
}

#[tokio::test]
async fn capture_batches_shared_legs_and_pages_whole_observations_with_quote_quality() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(true);
    let app = fixture.router(&fixture.host().await);
    let first = paper_position(&app, &fixture, "opening-one").await;
    let second = paper_position(&app, &fixture, "opening-two").await;
    assert_eq!(
        prices(&app, &fixture, &first, "").await["samples"],
        json!([])
    );
    let reads = fixture.mock.quote_reads.load(Ordering::SeqCst);

    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Stale;
    let stale = run(&app, &fixture, CAPTURE).await;
    assert_eq!(stale["outcome"], "succeeded", "{stale}");
    assert!(stale["steps"].as_array().unwrap().len() >= 3);
    assert_eq!(stale["steps"][1]["message"], "Read 1 of 1 option quotes");
    assert_eq!(fixture.mock.quote_reads.load(Ordering::SeqCst), reads + 1);
    let other = prices(&app, &fixture, &second, "").await;
    assert_eq!(other["samples"][0]["runId"], stale["runId"]);

    *fixture.mock.quote_mode.lock().unwrap() = QuoteMode::Missing;
    let missing = run(&app, &fixture, CAPTURE).await;
    let page = prices(&app, &fixture, &first, "&limit=1").await;
    let legs = &page["samples"][0]["legs"];
    assert_eq!(page["samples"][0]["runId"], missing["runId"]);
    assert_eq!(legs[0]["feed"], "unknown");
    assert_eq!(legs[0]["bid"], Value::Null);
    let earlier = prices(
        &app,
        &fixture,
        &first,
        &format!("&before={}", page["nextBefore"]),
    )
    .await;
    assert_eq!(earlier["nextBefore"], Value::Null);
    assert_eq!(earlier["samples"][0]["runId"], stale["runId"]);
    assert_eq!(
        earlier["samples"][0]["legs"],
        json!([{
            "symbol":SYMBOL,"quantity":3,"bid":190_000,"ask":210_000,
            "last":null,"mark":200_000,"quoteAt":1,"feed":"stale"
        }])
    );
    let path = format!("{}?positionId={first}", api::routes::POSITION_PRICE_HISTORY);
    assert_eq!(
        request(&app, make_request(&path, Some(HOST), None, None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn capture_requests_no_quotes_for_empty_positions_or_a_closed_market() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(false);
    let app = fixture.router(&fixture.host().await);
    let empty = run(&app, &fixture, CAPTURE).await;
    assert_eq!(empty["summary"], "No confirmed option holdings to capture");
    assert_eq!(fixture.mock.hours_reads.load(Ordering::SeqCst), 0);
    let position = paper_position(&app, &fixture, "opening-for-closed-market").await;
    let reads = fixture.mock.quote_reads.load(Ordering::SeqCst);
    let closed = run(&app, &fixture, CAPTURE).await;
    assert_eq!(closed["summary"], "Regular option sessions are closed");
    assert_eq!(
        job(&jobs_of(&app, &fixture).await, CAPTURE)["waitingFor"],
        "marketClosed"
    );
    assert_eq!(fixture.mock.quote_reads.load(Ordering::SeqCst), reads);
    assert_eq!(
        prices(&app, &fixture, &position, "").await["samples"],
        json!([])
    );
}

#[tokio::test]
async fn capture_discards_quotes_after_reconnect_and_refuses_an_overlapping_run() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(true);
    let host = fixture.host().await;
    let app = fixture.router(&host);
    let position = paper_position(&app, &fixture, "opening-for-reconnect").await;
    fixture.mock.hold_next_quote.store(true, Ordering::SeqCst);
    ok(&app, run_now(&fixture, CAPTURE)).await;
    timeout(Duration::from_secs(5), fixture.mock.quote_held.notified())
        .await
        .unwrap();
    assert_eq!(
        request(&app, run_now(&fixture, CAPTURE)).await.0,
        StatusCode::CONFLICT
    );
    host.connect(grant(Utc::now()), None).await.unwrap();
    fixture.mock.release_quote.notify_one();
    idle(&app, &fixture, CAPTURE).await;
    assert_eq!(
        history(&app, &fixture, CAPTURE).await[0]["outcome"],
        "skipped"
    );
    assert_eq!(
        prices(&app, &fixture, &position, "").await["samples"],
        json!([])
    );
    assert_eq!(run(&app, &fixture, CAPTURE).await["outcome"], "succeeded");
}

#[tokio::test]
async fn capture_rechecks_leg_quantities_after_a_partial_close_during_the_quote_read() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(true);
    let app = fixture.router(&fixture.host().await);
    let position = paper_position(&app, &fixture, "opening-before-partial-close").await;
    let mut closing = ticket();
    closing["legs"][0]["instruction"] = json!("sellToClose");
    closing["limit"]["effect"] = json!("credit");
    closing["quantity"] = json!(1);
    let preview = ok(
        &app,
        fixture.request(
            api::routes::ORDER_PREVIEW,
            Some(json!({
                "ticket":closing,"trade":{"mode":"paper","role":"closing","positionId":position}
            })),
        ),
    )
    .await;

    fixture.mock.hold_next_quote.store(true, Ordering::SeqCst);
    ok(&app, run_now(&fixture, CAPTURE)).await;
    timeout(Duration::from_secs(5), fixture.mock.quote_held.notified())
        .await
        .unwrap();
    ok(
        &app,
        submit(
            &fixture,
            preview["previewId"].as_str().unwrap(),
            "partial-close",
        ),
    )
    .await;
    fixture.mock.release_quote.notify_one();
    idle(&app, &fixture, CAPTURE).await;
    assert_eq!(
        prices(&app, &fixture, &position, "").await["samples"],
        json!([])
    );
    assert_eq!(run(&app, &fixture, CAPTURE).await["outcome"], "succeeded");
    assert_eq!(
        prices(&app, &fixture, &position, "").await["samples"][0]["legs"][0]["quantity"],
        2
    );
}

#[tokio::test]
async fn capture_restores_scheduled_cadence_and_manual_runs_leave_it_in_place() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(true);
    let app = fixture.router(&fixture.host().await);
    paper_position(&app, &fixture, "opening-for-restored-cadence").await;
    drop(app);
    let db = database(fixture.directory.path());
    let at = Utc::now().timestamp_millis() - 30_000;
    db.execute("UPDATE position_capture_queue SET scheduled_at=?1", [at])
        .unwrap();
    let app = fixture.router(&fixture.host().await);
    let listed = jobs_of(&app, &fixture).await;
    let next = job(&listed, CAPTURE)["nextRunAt"].as_i64().unwrap();
    assert!((at + 179_000..=at + 181_000).contains(&next), "{next}");
    assert_eq!(run(&app, &fixture, CAPTURE).await["outcome"], "succeeded");
    let saved: i64 = db
        .query_row(
            "SELECT scheduled_at FROM position_capture_queue",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, at);
}

#[tokio::test]
async fn scheduled_capture_preserves_prices_when_history_cannot_be_written() {
    let fixture = Fixture::new().await;
    *fixture.mock.capture_hours.lock().unwrap() = Some(true);
    let host = fixture.host().await;
    let app = fixture.router(&host);
    let position = paper_position(&app, &fixture, "opening-for-scheduled-capture").await;
    let db = database(fixture.directory.path());
    db.execute_batch(
        "CREATE TRIGGER capture_history_refusal BEFORE INSERT ON job_runs
        WHEN NEW.job='positionPriceCapture' BEGIN SELECT RAISE(ABORT, 'history unavailable'); END;",
    )
    .unwrap();
    fixture.mock.hold_next_quote.store(true, Ordering::SeqCst);
    host.start_jobs();
    timeout(Duration::from_secs(5), fixture.mock.quote_held.notified())
        .await
        .unwrap();
    assert_eq!(
        job(&jobs_of(&app, &fixture).await, CAPTURE)["running"],
        true
    );
    fixture.mock.release_quote.notify_one();
    idle(&app, &fixture, CAPTURE).await;
    assert_eq!(
        prices(&app, &fixture, &position, "").await["samples"][0]["legs"][0]["feed"],
        "delayed"
    );
    assert!(history(&app, &fixture, CAPTURE).await.is_empty());
    let queue: (i64, Option<String>) = db
        .query_row(
            "SELECT scheduled_at,run_id FROM position_capture_queue",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(queue.0 > 0);
    assert_eq!(queue.1, None);
}

#[tokio::test]
async fn version_six_gains_capture_and_interrupted_claims_are_reported_after_restart() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let prior = run(&app, &fixture, TRACKING).await;
    drop(app);
    let db = database(fixture.directory.path());
    db.execute_batch(
        "DROP TABLE position_price_samples; DROP TABLE position_capture_queue;
        DELETE FROM job_identities WHERE kind='positionPriceCapture';
        DROP TABLE order_batches; DROP TABLE strategy_accounts; DROP TABLE schwab_default; PRAGMA user_version=6;",
    )
    .unwrap();

    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let identity = job(&jobs_of(&app, &fixture).await, CAPTURE)["jobId"].clone();
    assert!(identity.as_str().unwrap().starts_with("job_"));
    assert_eq!(history(&app, &fixture, TRACKING).await, [prior]);
    drop(app);
    let run_id = "run_a18fee95-1472-448a-968e-3a81a584b636";
    db.execute("UPDATE position_capture_queue SET run_id=?1, trigger='scheduled', started_at=123, scheduled_at=123", [run_id]).unwrap();
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let interrupted = history(&app, &fixture, CAPTURE).await;
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0]["runId"], run_id);
    assert_eq!(interrupted[0]["outcome"], "failed");
    assert_eq!(interrupted[0]["steps"][0]["error"], true);
    drop(app);
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    assert_eq!(history(&app, &fixture, CAPTURE).await, interrupted);
}

#[tokio::test]
async fn manual_runs_say_what_they_did_and_never_collapse() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let tracking = run(&app, &fixture, TRACKING).await;
    assert_eq!(tracking["trigger"], "manual");
    assert_eq!(tracking["outcome"], "skipped");
    assert_eq!(tracking["summary"], "No unknown sends or open orders");
    run(&app, &fixture, TRACKING).await;
    let entries = history(&app, &fixture, TRACKING).await;
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0]["id"], entries[1]["id"]);
    assert_eq!(
        job(&jobs_of(&app, &fixture).await, TRACKING)["lastRun"],
        entries[0]
    );

    let token = run(&app, &fixture, TOKEN).await;
    assert_eq!(token["summary"], "Not connected to Schwab");
    connect(
        &app,
        &fixture,
        json!({"token": pasted(ACCESS, None, Utc::now())}),
    )
    .await;
    let token = run(&app, &fixture, TOKEN).await;
    assert_eq!(token["outcome"], "skipped");
    assert_eq!(token["summary"], "No app key and secret to renew with");
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn run_now_renews_early_and_keeps_every_rule_of_a_refresh_ahead() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let refreshes = || fixture.mock.refreshes.load(Ordering::SeqCst);
    // Far from due, and with automatic refresh off: asked for by hand all the same.
    let before = connect(&app, &fixture, expiring_in(20)).await;
    let entry = run(&app, &fixture, TOKEN).await;
    assert_eq!(entry["outcome"], "succeeded", "{entry}");
    assert!(entry["summary"].as_str().unwrap().starts_with("Renewed"));
    assert_eq!(refreshes(), 1);
    let status = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert!(status["accessExpiresAt"].as_i64() > before["accessExpiresAt"].as_i64());

    // A refusal costs no working access, and is throttled.
    fixture.mock.refuse_token.store(true, Ordering::SeqCst);
    let before = connect(&app, &fixture, expiring_in(20)).await;
    let refused = run(&app, &fixture, TOKEN).await;
    assert_eq!(refused["outcome"], "failed");
    assert_eq!(refused["summary"], "Schwab refused the refresh");
    assert_eq!(refreshes(), 2);
    let waiting = run(&app, &fixture, TOKEN).await;
    assert_eq!(waiting["outcome"], "skipped");
    assert_eq!(
        waiting["summary"],
        "Waiting after a refresh that was refused or brought no later expiry"
    );
    assert_eq!(refreshes(), 2, "the throttle holds");
    let status = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(status["accessExpiresAt"], before["accessExpiresAt"]);
    assert!(!status["validUntil"].is_null());
    ok(&app, fixture.request(api::routes::POSITIONS, None)).await;
    let bearers = fixture.mock.bearers.lock().unwrap().clone();
    assert_eq!(bearers.last().unwrap(), &format!("Bearer {ACCESS}"));
}

/// The token refresh entries once they stand for `count` runs, newest first,
/// with the job idle again. Runs that did the same share an entry.
async fn renewals(app: &Router, fixture: &Fixture, count: u64) -> Vec<Value> {
    let ran = |entries: Vec<Value>| -> u64 {
        entries
            .iter()
            .map(|entry| entry["runs"].as_u64().unwrap())
            .sum()
    };
    timeout(Duration::from_secs(10), async {
        while ran(history(app, fixture, TOKEN).await) < count {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    idle(app, fixture, TOKEN).await;
    history(app, fixture, TOKEN).await
}

/// Seconds until the token refresh runs next.
async fn next_renewal(app: &Router, fixture: &Fixture) -> i64 {
    let at = job(&jobs_of(app, fixture).await, TOKEN)["nextRunAt"]
        .as_i64()
        .unwrap();
    (at - Utc::now().timestamp_millis()) / 1_000
}

fn enable(fixture: &Fixture) -> Request<Body> {
    change(fixture, json!({"job": TOKEN, "enabled": true}))
}

#[tokio::test]
async fn an_imported_token_is_renewed_at_once_unless_it_outlasts_the_next_run() {
    let fixture = Fixture::new().await;
    let host = fixture.open(fixture.config.clone());
    let app = fixture.router(&host);
    let refreshes = || fixture.mock.refreshes.load(Ordering::SeqCst);
    ok(&app, enable(&fixture)).await;
    host.start_jobs();
    sleep(Duration::from_millis(100)).await;
    assert!(history(&app, &fixture, TOKEN).await.is_empty());

    // Two minutes past the next run: left until then.
    connect(&app, &fixture, expiring_in(27)).await;
    let entry = renewals(&app, &fixture, 1).await.remove(0);
    assert_eq!(entry["outcome"], "skipped");
    let summary = entry["summary"].as_str().unwrap();
    assert!(summary.starts_with("Not needed yet; expires "), "{summary}");
    assert_eq!(refreshes(), 0);
    assert!((1_480..=1_500).contains(&next_renewal(&app, &fixture).await));

    // Each import is looked at on its own, however long ago the last run was.
    for (minutes, expected) in [(20, 1), (-5, 2)] {
        connect(&app, &fixture, expiring_in(minutes)).await;
        let entry = renewals(&app, &fixture, expected + 1).await.remove(0);
        assert_eq!(entry["trigger"], "scheduled");
        assert_eq!(entry["outcome"], "succeeded", "{entry}");
        assert_eq!(refreshes() as u64, expected);
        assert!((1_480..=1_500).contains(&next_renewal(&app, &fixture).await));
    }

    // Off, an import is left alone; on again, it is renewed without a wait.
    ok(
        &app,
        change(&fixture, json!({"job": TOKEN, "enabled": false})),
    )
    .await;
    connect(&app, &fixture, expiring_in(20)).await;
    sleep(Duration::from_millis(300)).await;
    assert_eq!(refreshes(), 2);
    ok(&app, enable(&fixture)).await;
    renewals(&app, &fixture, 4).await;
    assert_eq!(refreshes(), 3);

    // With the shortest interval it lasts until the next run.
    connect(&app, &fixture, expiring_in(20)).await;
    renewals(&app, &fixture, 5).await;
    assert_eq!(refreshes(), 4);
    ok(
        &app,
        change(&fixture, json!({"job": TOKEN, "intervalSeconds": 300})),
    )
    .await;
    let entry = renewals(&app, &fixture, 6).await.remove(0);
    assert_eq!(entry["outcome"], "skipped");
    assert!((280..=300).contains(&next_renewal(&app, &fixture).await));
}

#[tokio::test]
async fn nothing_is_scheduled_without_what_a_renewal_needs() {
    let fixture = Fixture::new().await;
    let host = fixture.open(fixture.config.clone());
    let app = fixture.router(&host);
    ok(&app, enable(&fixture)).await;
    host.start_jobs();
    let waiting = || async {
        sleep(Duration::from_millis(200)).await;
        let listed = jobs_of(&app, &fixture).await;
        let token = job(&listed, TOKEN).clone();
        assert_eq!(token["enabled"], true);
        assert_eq!(token["nextRunAt"], Value::Null);
        token["waitingFor"].clone()
    };
    assert_eq!(waiting().await, "connection");
    let issued = Utc::now() - TimeDelta::minutes(10);
    connect(
        &app,
        &fixture,
        json!({"token": pasted(ACCESS, Some("a-refresh-grant"), issued)}),
    )
    .await;
    assert_eq!(waiting().await, "appCredentials");
    // The app key and secret would not help a token without a sign-in.
    let mut unrenewable = expiring_in(20);
    unrenewable["token"] = pasted(ACCESS, None, issued).into();
    connect(&app, &fixture, unrenewable.clone()).await;
    assert_eq!(waiting().await, "signIn");
    connect(&app, &fixture, json!({"token": unrenewable["token"]})).await;
    assert_eq!(waiting().await, "signIn");
    assert!(history(&app, &fixture, TOKEN).await.is_empty());
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 0);

    // Adding them renews the token, and the schedule starts from there.
    connect(
        &app,
        &fixture,
        json!({"token": pasted(ACCESS, Some("a-refresh-grant"), issued)}),
    )
    .await;
    let add = json!({"appKey": "added-app-key", "appSecret": "added-app-secret"});
    ok(&app, fixture.request(api::routes::TOKEN_APP, Some(add))).await;
    let entry = renewals(&app, &fixture, 1).await.remove(0);
    assert_eq!(entry["outcome"], "skipped", "{entry}");
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
    let listed = jobs_of(&app, &fixture).await;
    assert_eq!(job(&listed, TOKEN)["waitingFor"], Value::Null);
    assert!((1_480..=1_500).contains(&next_renewal(&app, &fixture).await));

    // Without a token it waits again.
    ok(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(waiting().await, "connection");
}

#[tokio::test]
async fn a_failed_renewal_is_tried_again_within_a_minute() {
    let fixture = Fixture::new().await;
    let host = fixture.open(fixture.config.clone());
    let app = fixture.router(&host);
    ok(&app, enable(&fixture)).await;
    fixture.mock.refuse_token.store(true, Ordering::SeqCst);
    connect(&app, &fixture, expiring_in(4)).await;
    host.start_jobs();
    let entry = renewals(&app, &fixture, 1).await.remove(0);
    assert_eq!(entry["outcome"], "failed");
    assert!((40..=60).contains(&next_renewal(&app, &fixture).await));

    // Once renewed, it is not due so soon.
    fixture.mock.refuse_token.store(false, Ordering::SeqCst);
    connect(&app, &fixture, expiring_in(4)).await;
    let entry = renewals(&app, &fixture, 2).await.remove(0);
    assert_eq!(entry["outcome"], "succeeded");
    assert!((1_480..=1_500).contains(&next_renewal(&app, &fixture).await));
}

#[tokio::test]
async fn a_running_job_is_not_started_again() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    connect(&app, &fixture, expiring_in(20)).await;
    fixture.mock.hold_next_refresh.store(true, Ordering::SeqCst);
    let started = ok(&app, run_now(&fixture, TOKEN)).await;
    assert_eq!(job(&started, TOKEN)["running"], true);
    fixture.mock.refresh_held.notified().await;
    let (status, body) = request(&app, run_now(&fixture, TOKEN)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["message"], "The job is already running");
    // Pausing leaves the run to finish; another job is free to run.
    ok(
        &app,
        change(&fixture, json!({"job": TOKEN, "enabled": false})),
    )
    .await;
    run(&app, &fixture, TRACKING).await;
    fixture.mock.release_refresh.notify_one();
    idle(&app, &fixture, TOKEN).await;
    assert_eq!(
        history(&app, &fixture, TOKEN).await[0]["outcome"],
        "succeeded"
    );
}

#[tokio::test]
async fn pausing_order_tracking_leaves_on_demand_reads() {
    let fixture = Fixture::new().await;
    let host = fixture.host().await;
    let app = fixture.router(&host);
    let id = preview(&app, &fixture).await;
    ok(&app, submit(&fixture, &id, "paused-key")).await;
    ok(
        &app,
        change(&fixture, json!({"job": TRACKING, "enabled": false})),
    )
    .await;
    host.start_jobs();
    sleep(Duration::from_millis(300)).await;
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 0);
    assert!(history(&app, &fixture, TRACKING).await.is_empty());
    ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 1);

    // Resumed, its run finds the orders just read and leaves no entry.
    ok(
        &app,
        change(&fixture, json!({"job": TRACKING, "enabled": true})),
    )
    .await;
    timeout(Duration::from_secs(10), async {
        while job(&jobs_of(&app, &fixture).await, TRACKING)["nextRunAt"].is_null() {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    idle(&app, &fixture, TRACKING).await;
    assert!(history(&app, &fixture, TRACKING).await.is_empty());
    // Asked by hand, it says why it did nothing.
    let entry = run(&app, &fixture, TRACKING).await;
    assert_eq!(entry["outcome"], "skipped");
    assert_eq!(entry["summary"], "Orders were read less than 15 s ago");
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 1);
}

/// Order tracking's history once it holds `count` entries. On-demand reads are
/// recorded apart from the request, so their entries are waited for.
async fn recorded(app: &Router, fixture: &Fixture, count: usize) -> Vec<Value> {
    timeout(Duration::from_secs(10), async {
        loop {
            let entries = history(app, fixture, TRACKING).await;
            if entries.len() >= count {
                return entries;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

/// A live app with one linked open order. Each new one reads orders at once.
async fn with_open_order(fixture: &Fixture) -> Router {
    let app = fixture.router(&fixture.host().await);
    let id = preview(&app, fixture).await;
    ok(&app, submit(fixture, &id, "on-demand")).await;
    app
}

/// Restarts the live host, which then holds no token. A history write still
/// under way keeps the database a moment longer.
async fn restart(fixture: &Fixture, old: Router) -> Host {
    drop(old);
    let open = || {
        let config = fixture.config.clone();
        let off = Telemetry::off();
        Host::open(fixture.directory.path(), config, None, None, off)
    };
    timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(host) = open() {
                return host;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

async fn signed_out(fixture: &Fixture, old: Router) -> Router {
    fixture.router(&restart(fixture, old).await)
}

#[tokio::test]
async fn on_demand_reads_are_recorded_when_they_fail_and_when_they_recover() {
    let fixture = Fixture::new().await;
    let app = with_open_order(&fixture).await;
    ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(fixture.mock.order_reads.load(Ordering::SeqCst), 1);
    sleep(Duration::from_millis(100)).await;
    assert!(history(&app, &fixture, TRACKING).await.is_empty());

    // A restarted host reads at once.
    fixture.mock.fail_order_reads.store(true, Ordering::SeqCst);
    let host = restart(&fixture, app).await;
    host.connect(grant(Utc::now()), None).await.unwrap();
    let app = fixture.router(&host);
    let body = ok(&app, fixture.request(api::routes::ORDER_HISTORY, None)).await;
    assert_eq!(body["orders"].as_array().unwrap().len(), 1, "{body}");
    let entry = recorded(&app, &fixture, 1).await.remove(0);
    assert_eq!(entry["trigger"], "onDemand", "{entry}");
    assert_eq!(entry["outcome"], "failed");
    assert_eq!(entry["summary"], "Failed order reads: 1");
    assert_eq!(
        errors(&entry),
        ["Failed reads: 1, Schwab answered HTTP 500"]
    );
    // Throttled, the next request reads nothing and adds nothing.
    ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    sleep(Duration::from_millis(100)).await;
    assert_eq!(history(&app, &fixture, TRACKING).await, [entry]);

    // The first good read after a failure is recorded, and the next is not.
    fixture.mock.fail_order_reads.store(false, Ordering::SeqCst);
    drop(host);
    let mut app = app;
    for _ in 0..2 {
        let host = restart(&fixture, app).await;
        host.connect(grant(Utc::now()), None).await.unwrap();
        app = fixture.router(&host);
        ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
        let entries = recorded(&app, &fixture, 2).await;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["trigger"], "onDemand");
        assert_eq!(entries[0]["outcome"], "succeeded");
        assert_eq!(entries[0]["runs"], 1);
    }
}

#[tokio::test]
async fn a_cut_off_read_keeps_why_an_earlier_one_failed() {
    let fixture = Fixture::new().await;
    let app = with_open_order(&fixture).await;
    fixture.mock.missing_location.store(true, Ordering::SeqCst);
    let second = preview(&app, &fixture).await;
    ok(&app, submit(&fixture, &second, "unknown")).await;

    // Each failing read retries for over 1 s, so the second passes the limit.
    fixture.mock.fail_order_reads.store(true, Ordering::SeqCst);
    let host = restart(&fixture, app).await;
    host.connect(grant(Utc::now()), None).await.unwrap();
    let app = fixture.router(&host);
    ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    assert_eq!(
        errors(&recorded(&app, &fixture, 1).await[0]),
        [
            "Failed reads: 1, Schwab answered HTTP 500",
            "The order read took over 2 s and was cut off"
        ]
    );
}

#[tokio::test]
async fn on_demand_reads_that_need_a_sign_in_share_an_entry() {
    let fixture = Fixture::new().await;
    let mut app = with_open_order(&fixture).await;
    for expected in 1..=2 {
        app = signed_out(&fixture, app).await;
        ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
        timeout(Duration::from_secs(10), async {
            while recorded(&app, &fixture, 1).await[0]["runs"] != expected {
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    let entries = history(&app, &fixture, TRACKING).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["trigger"], "onDemand");
    assert_eq!(entries[0]["summary"], "Sign-in needed");
}

#[tokio::test]
async fn an_on_demand_read_cut_off_by_its_time_limit_is_recorded() {
    let fixture = Fixture::new().await;
    let app = with_open_order(&fixture).await;
    fixture
        .mock
        .hold_next_order_read
        .store(true, Ordering::SeqCst);
    let body = ok(&app, fixture.request(api::routes::OPEN_ORDERS, None)).await;
    fixture.mock.release_order_read.notify_one();
    assert_eq!(body["orders"].as_array().unwrap().len(), 1, "{body}");
    let entry = recorded(&app, &fixture, 1).await.remove(0);
    assert_eq!(entry["trigger"], "onDemand", "{entry}");
    assert_eq!(
        entry["summary"],
        "The order read took over 2 s and was cut off"
    );
    assert!(entry["durationMs"].as_u64().unwrap() >= 2_000, "{entry}");
}

#[tokio::test]
async fn a_slow_or_refused_history_write_leaves_the_request_alone() {
    let fixture = Fixture::new().await;
    let app = with_open_order(&fixture).await;
    let get = || fixture.request(api::routes::OPEN_ORDERS, None);

    // Another writer holds the database: the request answers all the same.
    let app = signed_out(&fixture, app).await;
    let other = database(fixture.directory.path());
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let asked = std::time::Instant::now();
    let body = ok(&app, get()).await;
    // The write would wait 2 s for the database before giving up.
    assert!(asked.elapsed() < Duration::from_secs(1));
    assert_eq!(body["orders"].as_array().unwrap().len(), 1, "{body}");
    other.execute_batch("COMMIT").unwrap();
    assert_eq!(recorded(&app, &fixture, 1).await[0]["runs"], 1);

    other
        .execute_batch(
            "CREATE TRIGGER no_history BEFORE UPDATE ON job_runs
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    let app = signed_out(&fixture, app).await;
    let body = ok(&app, get()).await;
    assert_eq!(body["orders"].as_array().unwrap().len(), 1, "{body}");
    sleep(Duration::from_millis(100)).await;
    assert_eq!(history(&app, &fixture, TRACKING).await[0]["runs"], 1);
}

#[tokio::test]
async fn history_that_cannot_be_written_does_not_fail_the_job() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    database(fixture.directory.path())
        .execute_batch(
            "CREATE TRIGGER no_history BEFORE INSERT ON job_runs
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        )
        .unwrap();
    connect(&app, &fixture, expiring_in(20)).await;
    for expected in 1..=2 {
        ok(&app, run_now(&fixture, TOKEN)).await;
        idle(&app, &fixture, TOKEN).await;
        assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), expected);
    }
    assert!(history(&app, &fixture, TOKEN).await.is_empty());
}

#[tokio::test]
async fn no_secret_account_address_or_broker_text_enters_the_history() {
    let fixture = Fixture::new().await;
    let mut seen = Vec::new();

    // A live host with one linked open order and one send of unknown outcome.
    {
        let app = fixture.router(&fixture.open(fixture.config.clone()));
        connect(&app, &fixture, expiring_in(20)).await;
        let first = preview(&app, &fixture).await;
        ok(&app, submit(&fixture, &first, "linked")).await;
        fixture.mock.missing_location.store(true, Ordering::SeqCst);
        let second = preview(&app, &fixture).await;
        ok(&app, submit(&fixture, &second, "unknown")).await;

        fixture.mock.fail_order_reads.store(true, Ordering::SeqCst);
        let failed = run(&app, &fixture, TRACKING).await;
        assert_eq!(failed["outcome"], "failed", "{failed}");
        assert_eq!(
            errors(&failed),
            ["Failed reads: 2, Schwab answered HTTP 500"]
        );
    }
    // Each new host reads orders at once. This one has no token.
    {
        let app = fixture.router(&fixture.open(fixture.config.clone()));
        let signed_out = run(&app, &fixture, TRACKING).await;
        assert_eq!(signed_out["summary"], "Sign-in needed", "{signed_out}");
        assert!(
            errors(&signed_out)
                .iter()
                .any(|step| step.contains("sign-in needed"))
        );
    }
    {
        let app = fixture.router(&fixture.open(fixture.config.clone()));
        connect(&app, &fixture, expiring_in(20)).await;
        fixture.mock.fail_order_reads.store(false, Ordering::SeqCst);
        fixture.mock.show_order.store(true, Ordering::SeqCst);
        let read = run(&app, &fixture, TRACKING).await;
        assert_eq!(read["outcome"], "succeeded", "{read}");
        assert_eq!(
            read["summary"],
            "Reconciled 0 of 1 unknown sends, checked 1 linked orders"
        );

        assert_eq!(run(&app, &fixture, TOKEN).await["outcome"], "succeeded");
        for (status, error, summary) in [
            (401, "invalid_client", "Schwab refused the refresh"),
            (500, "server_error", "No usable answer from Schwab"),
            (400, "invalid_grant", "Sign-in needed"),
        ] {
            *fixture.mock.token_failure.lock().unwrap() = Some((status, error));
            connect(&app, &fixture, expiring_in(20)).await;
            let entry = run(&app, &fixture, TOKEN).await;
            assert_eq!(entry["outcome"], "failed", "{entry}");
            assert_eq!(entry["summary"], summary, "{entry}");
        }
        seen.push(jobs_of(&app, &fixture).await.to_string());
        for id in [TRACKING, TOKEN] {
            let entries = history(&app, &fixture, id).await;
            assert!(entries.len() >= 3);
            seen.push(Value::from(entries).to_string());
        }
    }

    let db = database(fixture.directory.path());
    let mut stored = db.prepare("SELECT job || body FROM job_runs").unwrap();
    seen.extend(
        stored
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap),
    );
    let address = fixture.config.rest_base.authority();
    for text in &seen {
        assert_no_secret(text, "job history");
        for private in ["MockAccount", "mock", "PRIVATE-BROKER-TEXT", "://", address] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }
    assert_no_secret_on_disk(fixture.directory.path());
}
