//! Refreshing the access token ahead of its expiry: the stored setting, its
//! route, and the job that acts on it.
use chrono::TimeDelta;
use tokio::time::{sleep, timeout};

use super::{security::*, *};

const REFRESH: &str = "pasted-refresh-grant";

/// A refreshable token whose access expires in `minutes`.
fn expiring_in(minutes: i64) -> Value {
    let issued = Utc::now() - TimeDelta::minutes(30 - minutes);
    json!({
        "token": pasted(ACCESS, Some(REFRESH), issued),
        "appKey": "auto-app-key", "appSecret": "auto-app-secret"
    })
}

fn switch(fixture: &Fixture, enabled: bool) -> Request<Body> {
    fixture.request(
        api::routes::TOKEN_AUTO_REFRESH,
        Some(json!({ "enabled": enabled })),
    )
}

async fn ok(app: &Router, req: Request<Body>) -> Value {
    let (status, body) = request(app, req).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn status(app: &Router, fixture: &Fixture) -> Value {
    ok(app, fixture.request(api::routes::TOKEN, None)).await
}

#[tokio::test]
async fn the_setting_starts_off_and_outlives_the_token_and_the_host() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(false, fixture.config.clone()));
    assert_eq!(status(&app, &fixture).await["autoRefresh"], false);
    assert_eq!(ok(&app, switch(&fixture, true)).await["autoRefresh"], true);
    ok(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(status(&app, &fixture).await["autoRefresh"], true);

    drop(app);
    let app = fixture.router(&fixture.open(false, fixture.config.clone()));
    assert_eq!(status(&app, &fixture).await["autoRefresh"], true);
    assert_eq!(
        ok(&app, switch(&fixture, false)).await["autoRefresh"],
        false
    );
    drop(app);
    let app = fixture.router(&fixture.open(false, fixture.config.clone()));
    assert_eq!(status(&app, &fixture).await["autoRefresh"], false);
}

#[tokio::test]
async fn the_setting_is_behind_the_same_guard_as_every_route() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(false, fixture.config.clone()));
    let body = Some(json!({"enabled": true}));
    let path = api::routes::TOKEN_AUTO_REFRESH;
    let mut foreign = switch(&fixture, true);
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
            make_request(path, Some("localhost:17345"), Some(&fixture.token), body),
            "invalidHost",
        ),
        (foreign, "invalidHost"),
    ] {
        let (_, refused) = request(&app, req).await;
        assert_eq!(refused["code"], expected);
    }
    let (status_code, _) = request(&app, fixture.request(path, None)).await;
    assert_eq!(status_code, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(status(&app, &fixture).await["autoRefresh"], false);
}

#[tokio::test]
async fn a_version_1_database_gains_the_setting_and_keeps_its_rows() {
    let fixture = Fixture::new().await;
    let db = database(fixture.directory.path());
    db.execute_batch(include_str!("../../src/schema.sql"))
        .unwrap();
    db.execute("INSERT INTO previews VALUES ('earlier', '{}')", [])
        .unwrap();
    let version = || {
        db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(version(), 1);

    let app = fixture.router(&fixture.open(false, fixture.config.clone()));
    assert_eq!(version(), 3);
    assert_eq!(status(&app, &fixture).await["autoRefresh"], false);
    assert_eq!(ok(&app, switch(&fixture, true)).await["autoRefresh"], true);
    let kept = db.query_row("SELECT id FROM previews", [], |row| row.get::<_, String>(0));
    assert_eq!(kept.unwrap(), "earlier");

    // A database from a later version is left alone.
    drop(app);
    db.pragma_update(None, "user_version", 4).unwrap();
    let later = Host::open(
        fixture.directory.path(),
        fixture.config.clone(),
        None,
        false,
        None,
    );
    assert!(later.is_err());
}

#[tokio::test]
async fn the_job_refreshes_only_when_turned_on_and_near_expiry() {
    let fixture = Fixture::new().await;
    let host = fixture.open(false, fixture.config.clone());
    let app = fixture.router(&host);
    let refreshes = || fixture.mock.refreshes.load(Ordering::SeqCst);
    // Each start runs every job at once.
    let run_jobs = || async {
        host.start_jobs();
        sleep(Duration::from_millis(300)).await;
    };

    ok(&app, paste(&fixture, expiring_in(4))).await;
    run_jobs().await;
    assert_eq!(refreshes(), 0, "off");

    // Turning it on wakes the job, so the token it finds is in place first.
    ok(&app, paste(&fixture, expiring_in(10))).await;
    ok(&app, switch(&fixture, true)).await;
    run_jobs().await;
    assert_eq!(refreshes(), 0, "not yet due");

    let before = ok(&app, paste(&fixture, expiring_in(4))).await;
    host.start_jobs();
    let after = timeout(Duration::from_secs(5), async {
        loop {
            let after = status(&app, &fixture).await;
            if after["lastRefresh"]["outcome"] == "succeeded" {
                return after;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(refreshes(), 1);
    assert!(after["accessExpiresAt"].as_i64() > before["accessExpiresAt"].as_i64());
}

#[tokio::test]
async fn a_slow_refresh_ahead_holds_nobody_up_and_cannot_restore_a_removed_token() {
    let fixture = Fixture::new().await;
    let host = fixture.open(false, fixture.config.clone());
    let app = fixture.router(&host);
    ok(&app, switch(&fixture, true)).await;
    ok(&app, paste(&fixture, expiring_in(4))).await;
    fixture.mock.hold_next_refresh.store(true, Ordering::SeqCst);
    host.start_jobs();
    fixture.mock.refresh_held.notified().await;

    // The access token still works, so nothing waits for Schwab's answer.
    timeout(Duration::from_secs(2), async {
        assert_eq!(status(&app, &fixture).await["refreshAvailable"], true);
        let health = ok(&app, fixture.request(api::routes::HEALTH, None)).await;
        assert_eq!(health["auth"]["state"], "authorized");
        ok(&app, fixture.request(api::routes::POSITIONS, None)).await;
    })
    .await
    .expect("a refresh ahead must not stall the host");

    let removed = timeout(
        Duration::from_secs(2),
        ok(&app, delete(api::routes::TOKEN, &fixture)),
    )
    .await
    .unwrap();
    fixture.mock.release_refresh.notify_one();
    sleep(Duration::from_millis(300)).await;
    let after = status(&app, &fixture).await;
    assert_eq!(after["connectionId"], removed["connectionId"]);
    assert_eq!(after["connected"], false);
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
    let bearers = fixture.mock.bearers.lock().unwrap().clone();
    assert!(
        !bearers.iter().any(|value| value.contains("refreshed")),
        "{bearers:?}"
    );
    assert_no_secret_on_disk(fixture.directory.path());
}
