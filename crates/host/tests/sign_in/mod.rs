//! Signing in on Schwab's page: the callback listener, its guards, and the
//! races between an attempt and other token changes.
use std::path::PathBuf;

use griddle_schwab::{AppCredentials, DpapiStore, MemoryStore, TlsIdentity};
use tokio::{net::TcpStream, time::timeout};

use super::{security::*, *};

const CODE: &str = "fake-authorization-code";
const APP_KEY: &str = "signin-app-key";
const APP_SECRET: &str = "signin-app-secret";

struct SignIn {
    fixture: Fixture,
    host: Host,
    app: Router,
    port: u16,
}

pub(super) fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn secrets(fixture: &Fixture) -> PathBuf {
    fixture.directory.path().join("secrets")
}

fn open(fixture: &Fixture) -> Host {
    Host::open(
        fixture.directory.path(),
        fixture.config.clone(),
        Some(DpapiStore::at(secrets(fixture))),
        None,
        griddle_host::Telemetry::off(),
    )
    .unwrap()
}

impl SignIn {
    async fn new() -> Self {
        let fixture = Fixture::new().await;
        let host = open(&fixture);
        let app = fixture.router(&host);
        Self {
            fixture,
            host,
            app,
            port: free_port(),
        }
    }

    fn callback(&self) -> String {
        format!("https://127.0.0.1:{}", self.port)
    }

    fn body(&self, credentials: bool, remember: bool) -> Value {
        json!({
            "appKey": credentials.then_some(APP_KEY),
            "appSecret": credentials.then_some(APP_SECRET),
            "remember": remember,
            "callbackUrl": self.callback(),
        })
    }

    async fn send(&self, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        request(&self.app, self.fixture.request(path, body)).await
    }

    async fn status(&self) -> Value {
        let (status, body) = self.send(api::routes::TOKEN, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    /// Starts an attempt and returns its `state`.
    async fn start(&self) -> String {
        let (status, body) = self
            .send(api::routes::SIGN_IN, Some(self.body(true, false)))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        parameters(&body)["state"].clone()
    }

    fn identity(&self) -> TlsIdentity {
        DpapiStore::at(secrets(&self.fixture))
            .load_tls_identity()
            .unwrap()
            .unwrap()
    }

    /// A browser that trusts the listener's certificate, and nothing else.
    fn browser(&self) -> reqwest::Client {
        reqwest::Client::builder()
            .tls_built_in_root_certs(false)
            .add_root_certificate(
                reqwest::Certificate::from_der(&self.identity().certificate).unwrap(),
            )
            .no_proxy()
            .build()
            .unwrap()
    }

    /// The token requests the fake Schwab has seen.
    fn exchanges(&self) -> usize {
        self.fixture.mock.refreshes.load(Ordering::SeqCst)
    }

    async fn listening(&self) -> bool {
        // An aborted listener closes shortly after the change that aborted it.
        for _ in 0..20 {
            let connect = TcpStream::connect(("127.0.0.1", self.port));
            match timeout(Duration::from_millis(300), connect).await {
                Ok(Ok(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
                _ => return false,
            }
        }
        true
    }
}

pub(super) fn parameters(started: &Value) -> std::collections::BTreeMap<String, String> {
    url::Url::parse(started["authorizeUrl"].as_str().unwrap())
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

async fn visit(browser: reqwest::Client, address: String) -> (StatusCode, String) {
    let response = browser.get(address).send().await.unwrap();
    // Only the connected page may run a script, the one that closes its window.
    let policy = if response.status() == StatusCode::OK {
        "default-src 'none'; frame-ancestors 'none'; \
         script-src 'sha256-jqxtvDkBbRAl9Hpqv68WdNOieepg8tJSYu1xIy7zT34='"
    } else {
        "default-src 'none'; frame-ancestors 'none'"
    };
    for (name, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", policy),
    ] {
        assert_eq!(response.headers()[name], value, "{name}");
    }
    (response.status(), response.text().await.unwrap())
}

#[tokio::test]
async fn signing_in_connects_saves_on_request_and_reuses_the_certificate() {
    let log = Log::default();
    let writer = log.clone();
    let _capture = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let sign_in = SignIn::new().await;
    let before = sign_in.status().await;
    assert_eq!(before["savedCredentials"], false);

    let req = sign_in
        .fixture
        .request(api::routes::SIGN_IN, Some(sign_in.body(true, true)));
    let (status, _, started) = uncompressed(&sign_in.app, req).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let started: Value = serde_json::from_str(&started).unwrap();
    let sent = parameters(&started);
    assert_eq!(sent["client_id"], APP_KEY);
    assert_eq!(sent["redirect_uri"], sign_in.callback());
    assert!(!started.to_string().contains(APP_SECRET));
    let pending = sign_in.status().await;
    assert_eq!(pending["signInExpiresAt"], started["expiresAt"]);
    // Nothing is saved before Schwab has accepted the credentials.
    assert_eq!(pending["savedCredentials"], false);

    let address = format!(
        "{}/?code={CODE}&session=1&state={}",
        sign_in.callback(),
        sent["state"]
    );
    let (status, page) = visit(sign_in.browser(), address).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("Connected"), "{page}");
    assert!(page.contains("<script>window.close()</script>"), "{page}");
    assert!(!page.contains(CODE), "{page}");

    let form = sign_in.fixture.mock.token_form.lock().unwrap().clone();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], CODE);
    assert_eq!(form["redirect_uri"], sign_in.callback());

    let after = sign_in.status().await;
    assert_eq!(after["connected"], true);
    assert_ne!(after["connectionId"], before["connectionId"]);
    assert_eq!(after["refreshAvailable"], true);
    assert_eq!(after["appCredentials"], "entered");
    assert_eq!(after["savedCredentials"], true);
    assert_eq!(after["savedSession"], true);
    assert_eq!(after["signInExpiresAt"], Value::Null);
    assert_eq!(after["signInError"], Value::Null);
    assert!(!sign_in.listening().await);

    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for secret in [CODE, APP_SECRET, "refreshed-access", &sent["state"]] {
        assert!(!logged.contains(secret), "the log holds {secret}");
        assert!(!after.to_string().contains(secret), "{after}");
    }
    assert_no_secret_on_disk(sign_in.fixture.directory.path());

    // The current grant is already available after a restart.
    let certificate = sign_in.identity().certificate.clone();
    let browser = sign_in.browser();
    let SignIn {
        fixture,
        host,
        app,
        port,
    } = sign_in;
    drop((host, app));
    let host = open(&fixture);
    let app = fixture.router(&host);
    let sign_in = SignIn {
        fixture,
        host,
        app,
        port,
    };
    let restored = sign_in.status().await;
    assert_eq!(restored["connected"], true);
    assert_eq!(restored["savedSession"], true);
    assert_eq!(restored["appCredentials"], "saved");
    assert_ne!(restored["connectionId"], after["connectionId"]);
    let (status, started) = sign_in
        .send(api::routes::SIGN_IN, Some(sign_in.body(false, false)))
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let sent = parameters(&started);
    assert_eq!(sent["client_id"], APP_KEY);
    assert_eq!(sign_in.identity().certificate, certificate);
    let address = format!(
        "{}/?code={CODE}&state={}",
        sign_in.callback(),
        sent["state"]
    );
    assert_eq!(visit(browser, address).await.0, StatusCode::OK);
    assert_eq!(sign_in.status().await["appCredentials"], "saved");
    assert_eq!(sign_in.status().await["savedSession"], false);
    assert!(
        !secrets(&sign_in.fixture)
            .join("schwab-session.dpapi")
            .exists()
    );

    let (status, forgotten) = request(
        &sign_in.app,
        delete(api::routes::SCHWAB_CREDENTIALS, &sign_in.fixture),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{forgotten}");
    assert_eq!(forgotten["savedCredentials"], false);
    assert_eq!(forgotten["refreshAvailable"], false);
    assert!(!secrets(&sign_in.fixture).join("schwab-app.dpapi").exists());
    let (status, body) = sign_in
        .send(api::routes::SIGN_IN, Some(sign_in.body(false, false)))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

fn seed_remembered_expired_access(fixture: &Fixture) {
    let issued = Utc::now() - chrono::Duration::hours(1);
    let grant = TokenGrant::parse(&pasted(ACCESS, Some(REFRESH), issued)).unwrap();
    let store = MemoryStore::new(Some(grant), None, Some(DpapiStore::at(secrets(fixture))));
    store
        .remember(&AppCredentials::new(APP_KEY, APP_SECRET).unwrap())
        .unwrap();
}

fn hold_saved_auth_lock(fixture: &Fixture) -> std::fs::File {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(secrets(fixture).join("schwab-auth.lock"))
        .unwrap();
    file.try_lock().unwrap();
    file
}

#[tokio::test]
async fn disconnect_disables_restore_when_the_saved_token_cannot_be_removed_yet() {
    let fixture = Fixture::new().await;
    seed_remembered_expired_access(&fixture);
    let host = open(&fixture);
    let app = fixture.router(&host);
    let lock = hold_saved_auth_lock(&fixture);
    let stopped = ok(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(stopped["connected"], false);
    assert_eq!(stopped["savedSessionCleanupPending"], true);
    assert!(secrets(&fixture).join("schwab-session.dpapi").exists());

    drop((lock, app, host));
    let app = fixture.router(&open(&fixture));
    let restarted = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(restarted["connected"], false);
    assert_eq!(restarted["savedSessionCleanupPending"], true);
    let cleared = ok(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(cleared["savedSessionCleanupPending"], false);
    assert!(!secrets(&fixture).join("schwab-session.dpapi").exists());
}

#[tokio::test]
async fn a_completed_sign_in_connects_even_when_the_previous_saved_session_is_locked() {
    let fixture = Fixture::new().await;
    seed_remembered_expired_access(&fixture);
    let host = open(&fixture);
    let app = fixture.router(&host);
    let sign_in = SignIn {
        fixture,
        host,
        app,
        port: free_port(),
    };
    let before = sign_in.status().await;
    let state = sign_in.start().await;
    let lock = hold_saved_auth_lock(&sign_in.fixture);
    let address = format!("{}/?code={CODE}&state={state}", sign_in.callback());
    assert_eq!(visit(sign_in.browser(), address).await.0, StatusCode::OK);
    let after = sign_in.status().await;
    assert_ne!(after["connectionId"], before["connectionId"]);
    assert_eq!(after["connected"], true);
    assert_eq!(after["savedSessionCleanupPending"], true);
    assert_eq!(after["signInExpiresAt"], Value::Null);
    assert!(after["signInError"].is_string());
    drop(lock);
}

#[tokio::test]
async fn a_restored_connection_refreshes_on_demand_and_remembers_the_rotated_grant() {
    let fixture = Fixture::new().await;
    seed_remembered_expired_access(&fixture);
    let quotes = format!("{}?symbols=SPX", api::routes::QUOTES);
    let host = open(&fixture);
    let app = fixture.router(&host);
    let before = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(before["savedSession"], true);
    assert!(before["accessExpiresAt"].as_i64().unwrap() < Utc::now().timestamp_millis());
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 0);
    let data = ok(&app, fixture.request(&quotes, None)).await;
    assert_eq!(data["quotes"].as_array().unwrap().len(), 1);
    assert_eq!(
        fixture.mock.token_form.lock().unwrap()["refresh_token"],
        REFRESH
    );
    let refreshed = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(refreshed["savedSession"], true);
    assert_eq!(refreshed["lastRefresh"]["outcome"], "succeeded");
    assert!(refreshed["accessExpiresAt"].as_i64().unwrap() > Utc::now().timestamp_millis());
    assert_no_secret_on_disk(fixture.directory.path());

    drop((app, host));
    let host = open(&fixture);
    let app = fixture.router(&host);
    let restored = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(restored["savedSession"], true);
    assert_eq!(restored["accessExpiresAt"], refreshed["accessExpiresAt"]);
    ok(&app, fixture.request(&quotes, None)).await;
    assert_eq!(fixture.mock.refreshes.load(Ordering::SeqCst), 1);

    let forgotten = ok(&app, delete(api::routes::TOKEN, &fixture)).await;
    assert_eq!(forgotten["connected"], false);
    assert_eq!(forgotten["savedSession"], false);
    assert_eq!(forgotten["savedCredentials"], true);
    assert!(!secrets(&fixture).join("schwab-session.dpapi").exists());

    drop((app, host));
    let app = fixture.router(&open(&fixture));
    let disconnected = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(disconnected["connected"], false);
    assert_eq!(disconnected["savedCredentials"], true);
}

#[tokio::test]
async fn schwab_revoking_a_remembered_grant_clears_the_restart_token() {
    let fixture = Fixture::new().await;
    seed_remembered_expired_access(&fixture);
    *fixture.mock.token_failure.lock().unwrap() = Some((400, "invalid_grant"));
    let host = open(&fixture);
    let app = fixture.router(&host);
    let quotes = format!("{}?symbols=SPX", api::routes::QUOTES);
    let (status, error) = request(&app, fixture.request(&quotes, None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["code"], "brokerAuthRequired");
    let rejected = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(rejected["lastRefresh"]["outcome"], "authorizationRequired");
    assert_eq!(rejected["savedSession"], false);
    assert!(!secrets(&fixture).join("schwab-session.dpapi").exists());

    drop((app, host));
    let app = fixture.router(&open(&fixture));
    let status = ok(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(status["connected"], false);
    assert_eq!(status["savedCredentials"], true);
}

#[tokio::test]
async fn the_listener_takes_only_the_exact_callback() {
    let sign_in = SignIn::new().await;
    let state = sign_in.start().await;
    let browser = sign_in.browser();
    let base = sign_in.callback();
    let good = format!("{base}/?code={CODE}&state={state}");

    for request in [
        browser.get(&good).header("host", "attacker.invalid"),
        browser
            .get(&good)
            .header("host", format!("localhost:{}", sign_in.port)),
    ] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    for (request, expected) in [
        (
            browser.get(format!("{base}/favicon.ico")),
            StatusCode::NOT_FOUND,
        ),
        (
            browser.get(format!("{base}/other?code={CODE}&state={state}")),
            StatusCode::NOT_FOUND,
        ),
        (browser.post(&good), StatusCode::NOT_FOUND),
        (
            browser.get(format!("{base}/?code={CODE}&state=someone-else")),
            StatusCode::BAD_REQUEST,
        ),
        (
            browser.get(format!("{base}/?session=1&state={state}")),
            StatusCode::BAD_REQUEST,
        ),
        (browser.get(&base), StatusCode::BAD_REQUEST),
    ] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), expected, "{}", response.url().path());
    }
    // Plain HTTP gets no answer at all.
    let plain = good.replacen("https", "http", 1);
    assert!(browser.get(plain).send().await.is_err());
    assert_eq!(sign_in.exchanges(), 0);
    assert!(sign_in.status().await["signInExpiresAt"].is_number());

    assert_eq!(visit(browser, good).await.0, StatusCode::OK);
    assert_eq!(sign_in.exchanges(), 1);
}

#[tokio::test]
async fn a_refusal_from_schwab_ends_the_attempt() {
    let sign_in = SignIn::new().await;
    let state = sign_in.start().await;
    let address = format!("{}/?error=access_denied&state={state}", sign_in.callback());
    assert_eq!(
        visit(sign_in.browser(), address).await.0,
        StatusCode::BAD_REQUEST
    );
    let status = sign_in.status().await;
    assert_eq!(status["signInExpiresAt"], Value::Null);
    assert_eq!(status["signInError"], "Schwab did not approve the sign-in.");
    assert_eq!(status["connected"], false);
    assert_eq!(sign_in.exchanges(), 0);
    assert!(!sign_in.listening().await);
}

#[tokio::test]
async fn a_refused_exchange_reports_why_and_saves_nothing() {
    let sign_in = SignIn::new().await;
    let (_, started) = sign_in
        .send(api::routes::SIGN_IN, Some(sign_in.body(true, true)))
        .await;
    sign_in
        .fixture
        .mock
        .refuse_token
        .store(true, Ordering::SeqCst);
    let address = format!(
        "{}/?code={CODE}&state={}",
        sign_in.callback(),
        parameters(&started)["state"]
    );
    assert_eq!(
        visit(sign_in.browser(), address).await.0,
        StatusCode::BAD_REQUEST
    );
    let status = sign_in.status().await;
    assert!(
        status["signInError"]
            .as_str()
            .unwrap()
            .starts_with("Schwab did not accept")
    );
    assert_eq!(status["connected"], false);
    assert_eq!(status["savedCredentials"], false);
    assert!(!sign_in.listening().await);
}

#[tokio::test]
async fn a_change_while_the_code_is_exchanged_prevents_the_install() {
    for change in ["paste", "invalidate", "newer attempt"] {
        let sign_in = SignIn::new().await;
        let state = sign_in.start().await;
        let mock = sign_in.fixture.mock.clone();
        mock.hold_next_refresh.store(true, Ordering::SeqCst);
        let address = format!("{}/?code={CODE}&state={state}", sign_in.callback());
        let exchange = tokio::spawn(visit(sign_in.browser(), address));
        mock.refresh_held.notified().await;

        let changed = match change {
            "paste" => {
                request(
                    &sign_in.app,
                    paste(
                        &sign_in.fixture,
                        json!({"token": pasted("second-access", None, Utc::now())}),
                    ),
                )
                .await
                .1
            }
            "invalidate" => {
                request(&sign_in.app, delete(api::routes::TOKEN, &sign_in.fixture))
                    .await
                    .1
            }
            _ => {
                sign_in.start().await;
                sign_in.status().await
            }
        };
        mock.release_refresh.notify_one();
        assert_eq!(
            exchange.await.unwrap().0,
            StatusCode::BAD_REQUEST,
            "{change}"
        );

        let status = sign_in.status().await;
        assert_eq!(status["connectionId"], changed["connectionId"], "{change}");
        assert_eq!(status["connected"], change == "paste", "{change}");
        assert_eq!(status["refreshAvailable"], false, "{change}");
        assert_eq!(status["signInError"], Value::Null, "{change}");
        // The newer attempt is untouched by the old one's end.
        assert_eq!(
            status["signInExpiresAt"].is_number(),
            change == "newer attempt",
            "{change}"
        );
    }
}

#[tokio::test]
async fn every_token_change_cancels_a_pending_attempt() {
    let sign_in = SignIn::new().await;
    let redirect = |state: &str| {
        Some(json!({"redirectUrl": format!("{}/?code={CODE}&state={state}", sign_in.callback())}))
    };
    for change in ["paste", "invalidate"] {
        let state = sign_in.start().await;
        let body = match change {
            "paste" => paste(
                &sign_in.fixture,
                json!({"token": pasted(ACCESS, None, Utc::now())}),
            ),
            _ => delete(api::routes::TOKEN, &sign_in.fixture),
        };
        let (status, body) = request(&sign_in.app, body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["signInExpiresAt"], Value::Null, "{change}");
        assert!(!sign_in.listening().await, "{change}");
        let (status, body) = sign_in
            .send(api::routes::SIGN_IN_REDIRECT, redirect(&state))
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{change} {body}");
    }
    // A newer attempt takes the port over and the older `state` is refused.
    let older = sign_in.start().await;
    let newer = sign_in.start().await;
    let (status, body) = sign_in
        .send(api::routes::SIGN_IN_REDIRECT, redirect(&older))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(sign_in.exchanges(), 0);
    let address = format!("{}/?code={CODE}&state={newer}", sign_in.callback());
    assert_eq!(visit(sign_in.browser(), address).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_pasted_redirect_completes_the_sign_in() {
    let sign_in = SignIn::new().await;
    let state = sign_in.start().await;
    let submit = |address: String| {
        sign_in.send(
            api::routes::SIGN_IN_REDIRECT,
            Some(json!({"redirectUrl": address})),
        )
    };
    let other = format!("https://127.0.0.1:1/?code={CODE}&state={state}");
    let (status, body) = submit(other).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(!body.to_string().contains(CODE), "{body}");
    assert_eq!(sign_in.exchanges(), 0);

    // Pasted with surrounding space, the code decoded once.
    let (status, body) = submit(format!(
        "  {}/?code=encoded%252Fvalue%40&state={state}\n",
        sign_in.callback()
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connected"], true);
    assert_eq!(
        sign_in.fixture.mock.token_form.lock().unwrap()["code"],
        "encoded%2Fvalue@"
    );
    assert!(!sign_in.listening().await);
}

#[tokio::test]
async fn a_busy_callback_port_is_reported() {
    let sign_in = SignIn::new().await;
    let _other = std::net::TcpListener::bind(("127.0.0.1", sign_in.port)).unwrap();
    let (status, body) = sign_in
        .send(api::routes::SIGN_IN, Some(sign_in.body(true, false)))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["message"].as_str().unwrap().contains("port is in use"));
    assert_eq!(sign_in.status().await["signInExpiresAt"], Value::Null);
}

#[tokio::test]
async fn an_attempt_expires_and_closes_its_listener() {
    let sign_in = SignIn::new().await;
    let state = sign_in.start().await;
    tokio::task::yield_now().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(5 * 60 + 1)).await;
    tokio::time::resume();
    assert!(!sign_in.listening().await);
    let status = sign_in.status().await;
    assert_eq!(status["signInExpiresAt"], Value::Null);
    assert_eq!(
        status["signInError"],
        "The sign-in expired. Start it again."
    );
    let address = format!("{}/?code={CODE}&state={state}", sign_in.callback());
    let (status, body) = sign_in
        .send(
            api::routes::SIGN_IN_REDIRECT,
            Some(json!({"redirectUrl": address})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(sign_in.exchanges(), 0);
}

#[tokio::test]
async fn adding_the_app_credentials_renews_an_expired_access_token() {
    let fixture = Fixture::new().await;
    let host = open(&fixture);
    let app = fixture.router(&host);
    let add = |remember: bool| {
        fixture.request(
            api::routes::TOKEN_APP,
            Some(json!({"appKey": APP_KEY, "appSecret": APP_SECRET, "remember": remember})),
        )
    };
    let (status, body) = request(&app, add(false)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    let issued = Utc::now() - chrono::Duration::days(4);
    let token = json!({"token": pasted(ACCESS, Some("pasted-refresh-grant"), issued)});
    let (_, pasted) = request(&app, paste(&fixture, token)).await;
    assert_eq!(pasted["refreshAvailable"], false);

    fixture.mock.refuse_token.store(true, Ordering::SeqCst);
    let (status, body) = request(&app, add(true)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["message"], "Schwab refused the app key and secret");
    assert!(!secrets(&fixture).join("schwab-app.dpapi").exists());

    // Corrected credentials are tried at once.
    fixture.mock.refuse_token.store(false, Ordering::SeqCst);
    let (status, body) = request(&app, add(true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connectionId"], pasted["connectionId"]);
    assert_eq!(body["refreshAvailable"], true);
    assert_eq!(body["savedCredentials"], true);
    assert!(body["accessExpiresAt"].as_i64().unwrap() > Utc::now().timestamp_millis());
    assert_eq!(
        fixture.mock.token_form.lock().unwrap()["grant_type"],
        "refresh_token"
    );
}

#[tokio::test]
async fn a_callback_without_state_waits_for_the_user_to_paste_it() {
    let sign_in = SignIn::new().await;
    sign_in.start().await;
    let browser = sign_in.browser();
    for query in ["error=access_denied", "code=junk"] {
        let address = format!("{}/?{query}", sign_in.callback());
        let (status, page) = visit(browser.clone(), address).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}");
        assert!(page.contains("paste it into Griddle"), "{page}");
    }
    assert_eq!(sign_in.exchanges(), 0);
    let pending = sign_in.status().await;
    assert!(pending["signInExpiresAt"].is_number(), "{pending}");
    assert_eq!(pending["signInError"], Value::Null);
    assert!(sign_in.listening().await);

    // The user vouches for an address by pasting it.
    let redirect = json!({"redirectUrl": format!("{}/?code={CODE}", sign_in.callback())});
    let (status, body) = sign_in
        .send(api::routes::SIGN_IN_REDIRECT, Some(redirect))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["connected"], true);
}

#[tokio::test]
async fn forgetting_during_a_sign_in_keeps_the_credentials_forgotten() {
    let sign_in = SignIn::new().await;
    let (_, started) = sign_in
        .send(api::routes::SIGN_IN, Some(sign_in.body(true, true)))
        .await;
    let forget = delete(api::routes::SCHWAB_CREDENTIALS, &sign_in.fixture);
    assert_eq!(request(&sign_in.app, forget).await.0, StatusCode::OK);
    let address = format!(
        "{}/?code={CODE}&state={}",
        sign_in.callback(),
        parameters(&started)["state"]
    );
    assert_eq!(visit(sign_in.browser(), address).await.0, StatusCode::OK);
    let status = sign_in.status().await;
    assert_eq!(status["connected"], true);
    assert_eq!(status["savedCredentials"], false);
    assert!(!secrets(&sign_in.fixture).join("schwab-app.dpapi").exists());
}

#[tokio::test]
async fn forgetting_during_a_renewal_keeps_the_credentials_forgotten() {
    let fixture = Fixture::new().await;
    seed_remembered_expired_access(&fixture);
    let host = open(&fixture);
    let app = fixture.router(&host);

    fixture.mock.hold_next_refresh.store(true, Ordering::SeqCst);
    let add = fixture.request(
        api::routes::TOKEN_APP,
        Some(json!({"appKey": APP_KEY, "appSecret": APP_SECRET, "remember": true})),
    );
    let renewing = app.clone();
    let renewal = tokio::spawn(async move { request(&renewing, add).await });
    fixture.mock.refresh_held.notified().await;
    let forget = delete(api::routes::SCHWAB_CREDENTIALS, &fixture);
    // The answer carries token status, which waits for the renewal.
    let forgetting = app.clone();
    let forgotten = tokio::spawn(async move { request(&forgetting, forget).await });
    timeout(Duration::from_secs(3), async {
        while secrets(&fixture).join("schwab-app.dpapi").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    fixture.mock.release_refresh.notify_one();

    assert_eq!(renewal.await.unwrap().0, StatusCode::OK);
    assert_eq!(forgotten.await.unwrap().0, StatusCode::OK);
    assert!(!secrets(&fixture).join("schwab-app.dpapi").exists());
    assert!(!secrets(&fixture).join("schwab-session.dpapi").exists());
}

#[tokio::test]
async fn remembering_an_import_requires_schwab_to_accept_its_refresh() {
    let fixture = Fixture::new().await;
    let host = open(&fixture);
    let app = fixture.router(&host);
    let import = || {
        paste(
            &fixture,
            json!({
                "token": pasted(ACCESS, Some(REFRESH), Utc::now()),
                "appKey": APP_KEY, "appSecret": APP_SECRET, "remember": true,
            }),
        )
    };
    fixture.mock.refuse_token.store(true, Ordering::SeqCst);
    assert_eq!(request(&app, import()).await.0, StatusCode::BAD_REQUEST);
    assert!(!secrets(&fixture).join("schwab-app.dpapi").exists());
    assert!(!secrets(&fixture).join("schwab-session.dpapi").exists());
    fixture.mock.refuse_token.store(false, Ordering::SeqCst);
    let remembered = ok(&app, import()).await;
    assert_eq!(remembered["savedSession"], true);
    assert_eq!(remembered["lastRefresh"]["outcome"], "succeeded");
}

#[tokio::test]
async fn app_credentials_are_proven_before_they_are_kept() {
    let fixture = Fixture::new().await;
    let host = open(&fixture);
    let app = fixture.router(&host);
    let token = json!({"token": pasted(ACCESS, Some("pasted-refresh-grant"), Utc::now())});
    assert_eq!(
        request(&app, paste(&fixture, token)).await.0,
        StatusCode::OK
    );
    let add = || {
        fixture.request(
            api::routes::TOKEN_APP,
            Some(json!({"appKey": APP_KEY, "appSecret": APP_SECRET, "remember": true})),
        )
    };

    // The access token is still good, and Schwab is asked all the same.
    fixture.mock.refuse_token.store(true, Ordering::SeqCst);
    let (status, body) = request(&app, add()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(!secrets(&fixture).join("schwab-app.dpapi").exists());
    let (_, after) = request(&app, fixture.request(api::routes::TOKEN, None)).await;
    assert_eq!(after["appCredentials"], "none");
    assert_eq!(after["refreshAvailable"], false);
    // The refusal costs nothing that worked before.
    assert!(after["validUntil"].is_number(), "{after}");
    assert_eq!(after["lastRefresh"], Value::Null);

    fixture.mock.refuse_token.store(false, Ordering::SeqCst);
    let (status, body) = request(&app, add()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["savedCredentials"], true);
    assert_eq!(body["refreshAvailable"], true);
}
