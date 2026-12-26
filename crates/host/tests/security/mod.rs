//! The browser boundary and the pasted token.
use std::{fs, io, path::Path, sync::Mutex};

use super::*;

pub(super) const REFRESH: &str = "pasted-refresh-grant";
const APP_KEY: &str = "pasted-app-key";
const APP_SECRET: &str = "pasted-app-secret";
/// Everything that must never appear outside host memory.
const SECRETS: [&str; 6] = [
    ACCESS,
    REFRESH,
    APP_KEY,
    APP_SECRET,
    "refreshed-access",
    "refreshed-refresh",
];
const ORIGIN: &str = "http://127.0.0.1:17345";

pub(super) fn delete(path: &str, fixture: &Fixture) -> Request<Body> {
    let mut req = fixture.request(path, None);
    *req.method_mut() = axum::http::Method::DELETE;
    req
}

pub(super) fn paste(fixture: &Fixture, body: Value) -> Request<Body> {
    fixture.request(api::routes::TOKEN, Some(body))
}

pub(super) fn refreshable(access: &str, issued: DateTime<Utc>) -> Value {
    json!({"token": pasted(access, Some(REFRESH), issued), "appKey": APP_KEY, "appSecret": APP_SECRET})
}

async fn text(app: &Router, req: Request<Body>) -> (StatusCode, header::HeaderMap, String) {
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 4_000_000).await.unwrap();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

pub(super) async fn uncompressed(
    app: &Router,
    mut req: Request<Body>,
) -> (StatusCode, header::HeaderMap, String) {
    req.headers_mut()
        .insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
    let response = text(app, req).await;
    assert!(!response.1.contains_key(header::CONTENT_ENCODING));
    response
}

pub(super) fn assert_no_secret(text: &str, context: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "{context} holds {secret}: {text}");
    }
}

pub(super) fn assert_no_secret_on_disk(directory: &Path) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_no_secret_on_disk(&path);
            continue;
        }
        match fs::read(&path) {
            Ok(bytes) => {
                assert_no_secret(&String::from_utf8_lossy(&bytes), &path.to_string_lossy())
            }
            // The instance lock cannot be read while held, and is never written.
            Err(error) => assert_eq!(fs::metadata(&path).unwrap().len(), 0, "{error}"),
        }
    }
}

fn web_directory() -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    let web = directory.path().join("web");
    fs::create_dir_all(web.join("assets")).unwrap();
    fs::write(
        web.join("index.html"),
        "<!doctype html><title>Griddle index</title>",
    )
    .unwrap();
    fs::write(
        web.join("assets/app.js"),
        "export {}; // Griddle script fixture",
    )
    .unwrap();
    fs::write(directory.path().join("outside.txt"), "outside-the-web-root").unwrap();
    directory
}

#[cfg(windows)]
#[tokio::test]
async fn integration_keys_can_be_replaced_and_removed_independently_across_restarts() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let route = api::routes::SECRETS;
    let directory = fixture
        .directory
        .path()
        .join("secrets")
        .join("integrations");
    let keys = [
        ("openAi", "openai.dpapi"),
        ("anthropic", "anthropic.dpapi"),
        ("xai", "xai.dpapi"),
        ("jev", "jev.dpapi"),
        ("alphaVantage", "alpha-vantage.dpapi"),
    ];
    let statuses = |state: &str| {
        Value::Array(
            keys.iter()
                .map(|(provider, _)| json!({ "provider": provider, "state": state }))
                .collect(),
        )
    };
    assert_eq!(
        request(&app, fixture.request(route, None)).await,
        (StatusCode::OK, statuses("missing"))
    );
    for (provider, filename) in keys {
        let value = format!("synthetic-key-for-{provider}");
        let req = fixture.request(route, Some(json!({ "provider": provider, "value": value })));
        let (status, headers, reply) = text(&app, req).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            serde_json::from_str::<Value>(&reply).unwrap(),
            json!({ "provider": provider, "state": "saved" })
        );
        let path = directory.join(filename);
        let ciphertext = fs::read(&path).unwrap();
        assert!(
            !ciphertext
                .windows(value.len())
                .any(|bytes| bytes == value.as_bytes())
        );
        let stored = griddle_schwab::DpapiSecretFile::at(path)
            .load()
            .unwrap()
            .unwrap();
        assert!(stored.expose() == value);
    }

    let replacement = "synthetic-replacement-key";
    let req = fixture.request(
        route,
        Some(json!({ "provider": "openAi", "value": replacement })),
    );
    assert_eq!(
        request(&app, req).await,
        (
            StatusCode::OK,
            json!({ "provider": "openAi", "state": "saved" })
        )
    );
    drop(app);
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    assert_eq!(
        request(&app, fixture.request(route, None)).await,
        (StatusCode::OK, statuses("saved"))
    );
    let stored = griddle_schwab::DpapiSecretFile::at(directory.join("openai.dpapi"))
        .load()
        .unwrap()
        .unwrap();
    assert!(stored.expose() == replacement);
    let stored = griddle_schwab::DpapiSecretFile::at(directory.join("anthropic.dpapi"))
        .load()
        .unwrap()
        .unwrap();
    assert!(stored.expose() == "synthetic-key-for-anthropic");

    let req = || delete(&format!("{route}?provider=openAi"), &fixture);
    for _ in 0..2 {
        assert_eq!(
            request(&app, req()).await,
            (
                StatusCode::OK,
                json!({ "provider": "openAi", "state": "missing" })
            )
        );
    }
    let mut expected = statuses("saved");
    expected[0]["state"] = json!("missing");
    assert_eq!(
        request(&app, fixture.request(route, None)).await,
        (StatusCode::OK, expected)
    );
    assert!(!directory.join("openai.dpapi").exists());
    assert_eq!(fixture.mock.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn integration_key_requests_reject_unauthorized_and_invalid_writes() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let route = api::routes::SECRETS;
    let mut unauthorized_delete = delete(&format!("{route}?provider=openAi"), &fixture);
    unauthorized_delete
        .headers_mut()
        .remove(header::AUTHORIZATION);
    for req in [
        make_request(route, Some(HOST), None, None),
        make_request(
            route,
            Some(HOST),
            None,
            Some(json!({ "provider": "openAi", "value": "synthetic-key" })),
        ),
        unauthorized_delete,
    ] {
        assert_eq!(request(&app, req).await.0, StatusCode::UNAUTHORIZED);
    }
    for (provider, value, expected) in [
        ("openAi", " ".to_owned(), StatusCode::BAD_REQUEST),
        (
            "openAi",
            "synthetic-key ".to_owned(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "openAi",
            "synthetic\nkey".to_owned(),
            StatusCode::BAD_REQUEST,
        ),
        ("openAi", "a".repeat(4097), StatusCode::BAD_REQUEST),
        (
            "../schwab-app",
            "synthetic-key".to_owned(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let req = fixture.request(route, Some(json!({ "provider": provider, "value": value })));
        let (status, _, reply) = text(&app, req).await;
        assert_eq!(status, expected);
        assert!(!reply.contains("synthetic") && !reply.contains("schwab-app"));
    }
    assert_eq!(
        request(&app, delete(&format!("{route}?provider=schwab"), &fixture))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert!(
        !fixture
            .directory
            .path()
            .join("secrets")
            .join("integrations")
            .exists()
    );
}

#[cfg(windows)]
#[tokio::test]
async fn unreadable_integration_key_can_be_removed_without_affecting_schwab() {
    let fixture = Fixture::new().await;
    let directory = fixture.directory.path().join("secrets");
    let path = directory.join("integrations").join("openai.dpapi");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"unreadable").unwrap();
    fs::write(directory.join("schwab-app.dpapi"), b"schwab-file").unwrap();
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let route = api::routes::SECRETS;
    let (status, body) = request(&app, fixture.request(route, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body[0],
        json!({ "provider": "openAi", "state": "unreadable" })
    );
    let req = delete(&format!("{route}?provider=openAi"), &fixture);
    assert_eq!(
        request(&app, req).await,
        (
            StatusCode::OK,
            json!({ "provider": "openAi", "state": "missing" })
        )
    );
    assert!(!path.exists());
    assert_eq!(
        fs::read(directory.join("schwab-app.dpapi")).unwrap(),
        b"schwab-file"
    );
}

fn login(code: &api::SecretText) -> Request<Body> {
    make_request(
        api::routes::SESSION,
        Some(HOST),
        None,
        Some(json!({"code": code.expose()})),
    )
}

async fn session_token(app: &Router, access: &Access) -> String {
    let (status, body) = request(app, login(&access.login_code().code)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["sessionToken"].as_str().unwrap().to_owned()
}

async fn status_with(app: &Router, path: &str, token: &str) -> StatusCode {
    request(app, make_request(path, Some(HOST), Some(token), None))
        .await
        .0
}

#[tokio::test]
async fn login_codes_are_single_use_and_expire() {
    let fixture = Fixture::new().await;
    let access = fixture.access();
    let app = fixture
        .open(fixture.config.clone())
        .router(access.clone(), Assets::default());
    let code = access.login_code().code;
    assert_eq!(code.expose().len(), 64);
    assert_eq!(request(&app, login(&code)).await.0, StatusCode::OK);
    let (status, body) = request(&app, login(&code)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let unknown = api::SecretText::from("0".repeat(64));
    assert_eq!(
        request(&app, login(&unknown)).await.0,
        StatusCode::UNAUTHORIZED
    );

    let early = access.login_code().code;
    let late = access.login_code().code;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(119)).await;
    assert_eq!(request(&app, login(&early)).await.0, StatusCode::OK);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        request(&app, login(&late)).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn sessions_reach_the_api_but_cannot_mint_login_codes() {
    let fixture = Fixture::new().await;
    let host = fixture.open(fixture.config.clone());
    let access = fixture.access();
    let app = host.router(access.clone(), Assets::default());
    let session = session_token(&app, &access).await;
    assert_ne!(session, fixture.token);
    assert_eq!(
        status_with(&app, api::routes::HEALTH, &session).await,
        StatusCode::OK
    );
    assert_eq!(
        status_with(&app, api::routes::TOKEN, &session).await,
        StatusCode::OK
    );

    let mint = |token: &str| {
        make_request(
            api::routes::LOGIN_CODE,
            Some(HOST),
            Some(token),
            Some(json!({})),
        )
    };
    assert_eq!(
        request(&app, mint(&session)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, minted) = uncompressed(&app, mint(&fixture.token)).await;
    assert_eq!(status, StatusCode::OK, "{minted}");
    let minted: Value = serde_json::from_str(&minted).unwrap();
    let code = api::SecretText::from(minted["code"].as_str().unwrap().to_owned());
    assert_eq!(uncompressed(&app, login(&code)).await.0, StatusCode::OK);

    // Sessions belong to one host run.
    let restarted = fixture.router(&host);
    assert_eq!(
        status_with(&restarted, api::routes::HEALTH, &session).await,
        StatusCode::UNAUTHORIZED
    );

    // Only the newest sessions are kept.
    for _ in 0..16 {
        session_token(&app, &access).await;
    }
    assert_eq!(
        status_with(&app, api::routes::HEALTH, &session).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn foreign_hosts_and_origins_are_refused_everywhere() {
    let fixture = Fixture::new().await;
    let web = web_directory();
    let app = fixture.open(fixture.config.clone()).router(
        fixture.access(),
        Assets::load(&web.path().join("web")).unwrap(),
    );
    let paths = [
        api::routes::HEALTH,
        api::routes::SESSION,
        "/",
        "/assets/app.js",
    ];
    let with_origin = |path: &str, origins: &[&str]| {
        let mut req = fixture.request(path, None);
        for origin in origins {
            req.headers_mut()
                .append(header::ORIGIN, origin.parse().unwrap());
        }
        req
    };
    for path in paths {
        for origins in [
            &["http://example.invalid"][..],
            &["null"],
            &["http://localhost:17345"],
            &["https://127.0.0.1:17345"],
            &[ORIGIN, ORIGIN],
        ] {
            let (status, body) = request(&app, with_origin(path, origins)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path} {origins:?} {body}");
        }
        let (status, _, _) = text(
            &app,
            make_request(path, Some("localhost:17345"), None, None),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let (status, _, _) = text(&app, with_origin("/", &[ORIGIN])).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn the_web_app_is_served_with_strict_headers_and_no_escape() {
    let fixture = Fixture::new().await;
    let web = web_directory();
    let app = fixture.open(fixture.config.clone()).router(
        fixture.access(),
        Assets::load(&web.path().join("web")).unwrap(),
    );
    let get = |path: &str| make_request(path, Some(HOST), None, None);

    for (path, content_type, expected) in [
        ("/", "text/html; charset=utf-8", "Griddle index"),
        ("/some/view", "text/html; charset=utf-8", "Griddle index"),
        ("/assets/app.js", "text/javascript; charset=utf-8", "export"),
    ] {
        let (status, headers, body) = uncompressed(&app, get(path)).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(headers[header::CONTENT_TYPE], content_type);
        assert!(body.contains(expected), "{path}: {body}");
        let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        for directive in [
            "default-src 'self'",
            "script-src 'self'",
            "frame-ancestors 'none'",
        ] {
            assert!(policy.contains(directive), "{policy}");
        }
        assert!(!policy.contains("unsafe"), "{policy}");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    for path in [
        "/missing.js",
        "/../outside.txt",
        "/%2e%2e/outside.txt",
        "/assets/..%2f..%2foutside.txt",
        "/assets/..%5c..%5coutside.txt",
        "//outside.txt",
    ] {
        let (status, _, body) = text(&app, get(path)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert!(!body.contains("outside-the-web-root"), "{path}");
    }

    // Unknown API routes never fall back to the app.
    for path in ["/v1", "/v1/unknown"] {
        assert_eq!(text(&app, get(path)).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = request(&app, fixture.request(path, None)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["code"], "notFound");
    }
    let (status, _, _) = text(&app, fixture.request("/", Some(json!({})))).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn the_api_token_never_reaches_the_browser() {
    let fixture = Fixture::new().await;
    let web = web_directory();
    let access = fixture.access();
    let app = fixture.open(fixture.config.clone()).router(
        access.clone(),
        Assets::load(&web.path().join("web")).unwrap(),
    );
    let session = session_token(&app, &access).await;
    let mut seen = session.clone();
    for path in [
        "/",
        "/api-token",
        "/assets/app.js",
        "/v1/health",
        "/v1/token",
        "/v1/unknown",
    ] {
        let (_, headers, body) =
            text(&app, make_request(path, Some(HOST), Some(&session), None)).await;
        seen.push_str(&body);
        seen.push_str(&format!("{headers:?}"));
    }
    assert!(!seen.contains(&fixture.token));
}

#[tokio::test]
async fn a_pasted_token_can_be_set_inspected_and_removed() {
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let quotes = format!("{}?symbols=SPX", api::routes::QUOTES);

    let (_, empty) = request(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(empty["connected"], false);
    assert_eq!(empty["validUntil"], Value::Null);
    let (status, refused) = request(&app, fixture.request(&quotes, None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refused["code"], "brokerAuthRequired");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("Schwab button")
    );
    let (_, health) = request(&app, fixture.request(api::routes::HEALTH, None)).await;
    assert_eq!(health["auth"]["state"], "authorizationRequired");
    assert_eq!(health["stream"]["state"], "idle");
    assert_eq!(fixture.mock.requests.load(Ordering::SeqCst), 0);

    let issued = Utc::now();
    let only_key = json!({"token": pasted(ACCESS, None, issued), "appKey": APP_KEY});
    let blank_token = json!({"token": pasted("", None, issued)});
    for body in [only_key, blank_token, json!({"token": "not json"})] {
        let (status, refused) = request(&app, paste(&fixture, body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_no_secret(&refused.to_string(), "a refusal");
    }

    let (status, plain) = request(
        &app,
        paste(&fixture, json!({"token": pasted(ACCESS, None, issued)})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plain}");
    assert_eq!(plain["connected"], true);
    assert_eq!(plain["refreshAvailable"], false);
    assert_eq!(plain["appCredentials"], "none");
    let expiry = issued.timestamp_millis() + 1_800_000;
    assert_eq!(plain["validUntil"], expiry);
    assert_eq!(plain["accessExpiresAt"], expiry);
    assert_eq!(plain["warnAt"], expiry - 300_000);
    assert_ne!(plain["connectionId"], empty["connectionId"]);
    assert_eq!(
        request(&app, fixture.request(&quotes, None)).await.0,
        StatusCode::OK
    );

    let (_, refreshing) = request(&app, paste(&fixture, refreshable(ACCESS, issued))).await;
    assert_eq!(refreshing["refreshAvailable"], true);
    assert_eq!(refreshing["appCredentials"], "entered");
    let grant_end = issued.timestamp_millis() + 7 * 86_400_000;
    assert_eq!(refreshing["validUntil"], grant_end);
    assert_eq!(refreshing["refreshExpiresAt"], grant_end);
    assert_eq!(refreshing["warnAt"], grant_end - 86_400_000);
    assert_no_secret(&refreshing.to_string(), "token status");

    let (status, removed) = request(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["connected"], false);
    assert_eq!(removed["appCredentials"], "none");
    assert_ne!(removed["connectionId"], refreshing["connectionId"]);
    let sent = fixture.mock.requests.load(Ordering::SeqCst);
    assert_eq!(
        request(&app, fixture.request(&quotes, None)).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fixture.mock.requests.load(Ordering::SeqCst), sent);
}

#[tokio::test]
async fn replacing_the_token_discards_cached_account_data() {
    let fixture = Fixture::new().await;
    let host = fixture.host().await;
    let app = fixture.router(&host);
    let positions = || fixture.request(api::routes::POSITIONS, None);
    for _ in 0..2 {
        assert_eq!(request(&app, positions()).await.0, StatusCode::OK);
    }
    let reads = |mock: &Mock| {
        (
            mock.reads.load(Ordering::SeqCst),
            mock.position_reads.load(Ordering::SeqCst),
            mock.quote_reads.load(Ordering::SeqCst),
        )
    };
    let cached = reads(&fixture.mock);
    host.connect(grant(Utc::now()), None).await.unwrap();
    assert_eq!(request(&app, positions()).await.0, StatusCode::OK);
    assert_eq!(
        reads(&fixture.mock),
        (cached.0 + 1, cached.1 + 1, cached.2 + 1)
    );
}

#[tokio::test]
async fn previews_made_before_a_token_change_cannot_be_submitted() {
    for mode in ["paper", "live"] {
        let fixture = Fixture::new().await;
        let host = fixture.host().await;
        let app = fixture.router(&host);
        let before = super::preview_mode(&app, &fixture, mode).await;
        host.connect(grant(Utc::now()), None).await.unwrap();
        // A code of its own: `conflict` leaves the browser unsure that nothing was sent.
        let (status, body) = request(&app, submit(&fixture, &before, "replaced")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "previewStale");
        let before = super::preview_mode(&app, &fixture, mode).await;
        host.disconnect().await.unwrap();
        let (status, body) = request(&app, submit(&fixture, &before, "removed")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "previewStale");
        assert_eq!(fixture.mock.sends.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn an_in_flight_refresh_cannot_restore_a_removed_token() {
    for replace in [false, true] {
        let fixture = Fixture::new().await;
        let app = fixture.router(&fixture.open(fixture.config.clone()));
        let expired = Utc::now() - chrono::Duration::hours(1);
        let (status, _) = request(&app, paste(&fixture, refreshable(ACCESS, expired))).await;
        assert_eq!(status, StatusCode::OK);
        fixture.mock.hold_next_refresh.store(true, Ordering::SeqCst);
        let chain = format!("{}?symbol=SPX", api::routes::EXPIRATIONS);
        let waiting = tokio::spawn({
            let (app, req) = (app.clone(), fixture.request(&chain, None));
            async move { request(&app, req).await }
        });
        fixture.mock.refresh_held.notified().await;

        let change = if replace {
            paste(
                &fixture,
                json!({"token": pasted("second-access", None, Utc::now())}),
            )
        } else {
            delete(api::routes::TOKEN, &fixture)
        };
        let (status, changed) = request(&app, change).await;
        assert_eq!(status, StatusCode::OK, "{changed}");
        fixture.mock.release_refresh.notify_one();

        let (status, body) = waiting.await.unwrap();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["code"], "brokerAuthRequired");
        let (_, after) = request(&app, fixture.request(api::routes::TOKEN, None)).await;
        assert_eq!(after["connectionId"], changed["connectionId"]);
        assert_eq!(after["connected"], replace);
        assert_eq!(after["refreshAvailable"], false);
        assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);
        let bearers = fixture.mock.bearers.lock().unwrap().clone();
        assert!(
            !bearers.iter().any(|value| value.contains("refreshed")),
            "{bearers:?}"
        );
        assert_no_secret_on_disk(fixture.directory.path());
    }
}

#[derive(Clone, Default)]
pub(super) struct Log(pub(super) Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn token_text_stays_out_of_responses_logs_errors_and_files() {
    let log = Log::default();
    let writer = log.clone();
    let _capture = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let fixture = Fixture::new().await;
    let host = fixture.open(fixture.config.clone());
    let app = fixture.router(&host);
    let issued = Utc::now();
    let token = pasted(ACCESS, Some(REFRESH), issued);
    let mut seen = String::new();

    // Shapes that make a parser repeat its input.
    for body in [
        json!(token),
        json!([token, APP_SECRET]),
        json!({"token": {"accessToken": ACCESS}}),
        json!({"token": token, "appKey": APP_KEY, "appSecret": [APP_SECRET]}),
        json!({"token": format!("{{\"accessTokenIssued\":\"x\",\"tokenDictionary\":\"{ACCESS}\"}}")}),
        json!({"token": token, "appKey": format!("{APP_KEY}:"), "appSecret": APP_SECRET}),
    ] {
        let (status, _, body) = text(&app, paste(&fixture, body)).await;
        assert!(status.is_client_error(), "{status} {body}");
        seen.push_str(&body);
    }
    for body in [
        refreshable(ACCESS, issued - chrono::Duration::hours(1)),
        refreshable(ACCESS, issued),
    ] {
        seen.push_str(&text(&app, paste(&fixture, body)).await.2);
        for path in [
            "/v1/token",
            "/v1/health",
            "/v1/expirations?symbol=SPX",
            "/v1/quotes?symbols=SPX",
            "/v1/positions",
        ] {
            seen.push_str(&text(&app, fixture.request(path, None)).await.2);
        }
    }
    assert!(fixture.mock.refreshes.load(Ordering::SeqCst) > 0);
    assert_no_secret(&seen, "a response");
    assert_no_secret_on_disk(fixture.directory.path());

    tracing::trace!("capture-marker");
    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(logged.contains("capture-marker"), "{logged}");
    assert_no_secret(&logged, "the log");
}

#[tokio::test]
async fn an_exported_token_connects_another_host() {
    let log = Log::default();
    let writer = log.clone();
    let _capture = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let fixture = Fixture::new().await;
    let app = fixture.router(&fixture.open(fixture.config.clone()));
    let export = |app: &Router| {
        let (app, req) = (
            app.clone(),
            fixture.request(api::routes::TOKEN_EXPORT, Some(json!({}))),
        );
        async move { uncompressed(&app, req).await }
    };
    let (status, _, refused) = export(&app).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");

    let issued = Utc::now();
    let (_, before) = request(&app, paste(&fixture, refreshable(ACCESS, issued))).await;
    let anonymous = make_request(api::routes::TOKEN_EXPORT, Some(HOST), None, Some(json!({})));
    let (status, _, refused) = text(&app, anonymous).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_no_secret(&refused, "a refusal");

    let (status, headers, body) = export(&app).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    for secret in [APP_KEY, APP_SECRET] {
        assert!(!body.contains(secret), "the export holds {secret}");
    }
    let body: Value = serde_json::from_str(&body).unwrap();

    let other = Fixture::new().await;
    let second = other.router(&other.open(other.config.clone()));
    let (status, after) = request(&second, paste(&other, body)).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    for field in [
        "accessIssuedAt",
        "accessExpiresAt",
        "refreshIssuedAt",
        "refreshExpiresAt",
    ] {
        assert_eq!(after[field], before[field], "{field}");
    }
    let quotes = format!("{}?symbols=SPX", api::routes::QUOTES);
    assert_eq!(
        request(&second, other.request(&quotes, None)).await.0,
        StatusCode::OK
    );

    request(&app, delete(api::routes::TOKEN, &fixture)).await;
    let (status, _, refused) = export(&app).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_no_secret(&refused, "a refusal");
    assert_no_secret_on_disk(fixture.directory.path());
    tracing::trace!("capture-marker");
    let logged = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(logged.contains("capture-marker"), "{logged}");
    assert_no_secret(&logged, "the log");
}

#[tokio::test]
async fn saved_credentials_that_cannot_be_read_do_not_break_the_token_routes() {
    let fixture = Fixture::new().await;
    let secrets = fixture.directory.path().join("secrets");
    fs::create_dir_all(&secrets).unwrap();
    fs::write(secrets.join("schwab-app.dpapi"), b"not encrypted").unwrap();
    let host = Host::open(
        fixture.directory.path(),
        fixture.config.clone(),
        Some(griddle_schwab::DpapiStore::at(secrets)),
        None,
        Telemetry::off(),
    )
    .unwrap();
    let app = fixture.router(&host);
    for req in [
        fixture.request(api::routes::TOKEN, None),
        paste(&fixture, json!({"token": pasted(ACCESS, None, Utc::now())})),
        fixture.request(api::routes::TOKEN, None),
        delete(api::routes::TOKEN, &fixture),
    ] {
        let (status, body) = request(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["appCredentials"], "unreadable");
        assert_eq!(body["refreshAvailable"], false);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn nothing_secret_is_ever_recorded() {
    use super::sign_in::{free_port, parameters};

    const CODE: &str = "secret-authorization-code";
    const INTEGRATION_KEY: &str = "synthetic-integration-api-key";
    const KEYS: [&str; 3] = [
        "secrecy-key-sent",
        "secrecy-key-refused",
        "secrecy-key-lost",
    ];
    let fixture = Fixture::new().await;
    let directory = fixture.directory.path();
    let telemetry = Telemetry::open(directory, api::TelemetryLevel::Verbose);
    let _default = super::telemetry::recording(&telemetry);
    let host = Host::open(
        directory,
        fixture.config.clone(),
        Some(griddle_schwab::DpapiStore::at(directory.join("secrets"))),
        None,
        telemetry.clone(),
    )
    .unwrap();
    let access = fixture.access();
    let app = host.router(access.clone(), Assets::default());
    let session = session_token(&app, &access).await;
    let send = async |req: Request<Body>| text(&app, req).await.0;
    let get = |path: &str| fixture.request(path, None);
    let post = |path: &str, body: Value| fixture.request(path, Some(body));

    let save_key = post(
        api::routes::SECRETS,
        json!({ "provider": "openAi", "value": INTEGRATION_KEY }),
    );
    assert_eq!(send(save_key).await, StatusCode::OK);

    // Refused pastes, then a token that must be refreshed before it is used.
    let issued = Utc::now();
    let token = pasted(ACCESS, Some(REFRESH), issued);
    for body in [
        json!(token),
        json!({"token": token, "appKey": APP_KEY, "appSecret": [APP_SECRET]}),
    ] {
        assert!(send(paste(&fixture, body)).await.is_client_error());
    }
    let expired = refreshable(ACCESS, issued - chrono::Duration::hours(1));
    assert_eq!(send(paste(&fixture, expired)).await, StatusCode::OK);
    for path in [
        "/v1/token",
        "/v1/health",
        "/v1/expirations?symbol=SPX",
        "/v1/quotes?symbols=SPX",
        "/v1/positions",
    ] {
        assert_eq!(send(get(path)).await, StatusCode::OK, "{path}");
    }
    let export = post(api::routes::TOKEN_EXPORT, json!({}));
    assert_eq!(send(export).await, StatusCode::OK);

    // An order that is taken, one refused, one whose outcome is lost.
    let mut orders = Vec::new();
    for (key, flag) in [
        (KEYS[0], None),
        (KEYS[1], Some(&fixture.mock.reject_send)),
        (KEYS[2], Some(&fixture.mock.missing_location)),
    ] {
        let preview = preview(&app, &fixture).await;
        flag.inspect(|flag| flag.store(true, Ordering::SeqCst));
        let (status, body) = request(&app, submit(&fixture, &preview, key)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        orders.push(body["order"]["orderId"].clone());
        flag.inspect(|flag| flag.store(false, Ordering::SeqCst));
    }
    let cancel = post(api::routes::CANCEL_ORDER, json!({"orderId": orders[0]}));
    assert_eq!(send(cancel).await, StatusCode::OK);

    // Failures whose bodies repeat what no one may.
    fixture.mock.fail_order_reads.store(true, Ordering::SeqCst);
    super::jobs::run(&app, &fixture, "orderTracking").await;
    *fixture.mock.token_failure.lock().unwrap() = Some((500, "server_error"));
    super::jobs::run(&app, &fixture, "tokenRefresh").await;
    assert_eq!(
        send(delete(api::routes::TOKEN, &fixture)).await,
        StatusCode::OK
    );

    // A sign-in that the exchange refuses, and one that works.
    let callback = format!("https://127.0.0.1:{}", free_port());
    let mut states = Vec::new();
    for refused in [true, false] {
        *fixture.mock.token_failure.lock().unwrap() = refused.then_some((400, "invalid_grant"));
        let start = json!({
            "appKey": APP_KEY, "appSecret": APP_SECRET, "remember": true,
            "callbackUrl": callback,
        });
        let (status, started) = request(&app, post(api::routes::SIGN_IN, start)).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let state = parameters(&started)["state"].clone();
        let redirect = format!("{callback}/?code={CODE}&state={state}");
        let finish = post(
            api::routes::SIGN_IN_REDIRECT,
            json!({ "redirectUrl": redirect }),
        );
        assert_eq!(send(finish).await == StatusCode::OK, !refused);
        states.push(state);
    }

    // Secrets where no one should put them.
    let mut stray = make_request(
        &format!("/v1/{ACCESS}?grant={REFRESH}"),
        Some(HOST),
        Some(APP_SECRET),
        None,
    );
    stray
        .headers_mut()
        .insert("traceparent", APP_KEY.parse().unwrap());
    assert_eq!(send(stray).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        send(get(&format!("/{REFRESH}"))).await,
        StatusCode::NOT_FOUND
    );
    // A call site that breaks the rule of naming only listed attributes.
    let careless = tracing::info_span!(
        target: "griddle_host::careless",
        "careless",
        "access_token" = ACCESS,
        "account" = "MockAccount",
    );
    careless.in_scope(|| {
        tracing::warn!(name: "careless", target: "griddle_host::careless", { "refresh_token" = REFRESH, "exception.message" = BROKER_TEXT, "griddle.order.id" = APP_SECRET }, "A careless call site")
    });
    drop(careless);

    assert!(telemetry.flush(Duration::from_secs(20)));
    let broker = fixture.config.rest_base.authority().to_owned();
    let mut forbidden = SECRETS.to_vec();
    forbidden.extend([
        "MockAccount",
        "PRIVATE-BROKER-TEXT",
        CODE,
        INTEGRATION_KEY,
        &broker,
        &fixture.token,
        &session,
    ]);
    forbidden.extend(KEYS);
    forbidden.extend(states.iter().map(String::as_str));
    let assert_clean = |text: &str, context: &str| {
        for secret in &forbidden {
            assert!(!text.contains(secret), "{context} holds {secret}: {text}");
        }
    };
    let assert_files_clean = || {
        let mut checked = 0;
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("telemetry") {
                let bytes = fs::read(&path).unwrap();
                assert_clean(&String::from_utf8_lossy(&bytes), &name);
                checked += 1;
            }
        }
        assert!(checked > 0);
    };

    // Everything that can be read back.
    let read = async |path: String| {
        let (status, _, body) = text(&app, get(&path)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_clean(&body, &path);
        serde_json::from_str::<Value>(&body).unwrap()
    };
    read("/v1/telemetry/metrics?points=true".into()).await;
    let logs = read("/v1/telemetry/logs?limit=1000".into()).await;
    let traces = read("/v1/telemetry/traces?limit=1000".into()).await;
    let status = read(api::telemetry_routes::STATUS.into()).await;
    let logs = super::telemetry::rows(&logs, "logs");
    let traces = super::telemetry::rows(&traces, "traces");
    assert!(logs.len() < 1000 && traces.len() < 1000);
    for root in &traces {
        let id = root["traceId"].as_str().unwrap();
        read(format!("/v1/telemetry/trace?traceId={id}")).await;
    }
    assert_files_clean();
    telemetry.shutdown();
    assert_files_clean();

    // The record is not empty: what happened is in it.
    for event in [
        "token.connected",
        "token.refreshed",
        "token.refresh_failed",
        "token.removed",
        "sign_in.started",
        "sign_in.failed",
        "order.previewed",
        "order.submitted",
        "order.send_started",
        "order.send_finished",
        "order.cancel_finished",
        "broker.request.failed",
        "http.request.failed",
        "job.step",
        "job.failed",
        "careless",
    ] {
        assert!(logs.iter().any(|log| log["event"] == event), "no {event}");
    }
    assert!(traces.iter().any(|span| span["name"] == "careless"));
    assert!(
        status["dropped"]["attribute"].as_u64().unwrap() >= 5,
        "{status}"
    );
}
