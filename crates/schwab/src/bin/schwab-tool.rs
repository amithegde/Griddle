use std::{
    io::{self, BufRead, Read, Write},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use chrono_tz::America::New_York;
use clap::{Parser, Subcommand, ValueEnum};
use griddle_schwab::{
    AppCredentials, ChainQuery, DpapiStore, Error, MemoryStore, OptionSide, OrderQuery, QuoteQuery,
    SchwabClient, StreamEvent, StreamQuote, StreamService, Subscription, TokenGrant, TokenStore,
};
use serde_json::Value;

#[derive(Parser)]
#[command(
    about = "Schwab sign-in and read-only broker diagnostics",
    after_help = "Diagnostics read the token JSON from stdin. No command writes a token to disk."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Authorize the stored app to use a Schwab account.
    Auth {
        #[command(subcommand)]
        command: Auth,
    },
    /// Show the expiry of the token on stdin and whether authorization is needed.
    AuthStatus,
    /// Store app credentials from JSON on stdin with appKey and appSecret fields.
    StoreApp,
    /// Show account hashes and the corresponding accounts.
    Accounts {
        #[arg(long)]
        positions: bool,
    },
    Expirations {
        symbol: String,
    },
    Chain {
        symbol: String,
        date: NaiveDate,
        #[arg(long)]
        to_date: Option<NaiveDate>,
        #[arg(long, value_enum)]
        side: Option<Side>,
        #[arg(long)]
        root: Option<String>,
        #[arg(long)]
        strike_count: Option<u32>,
    },
    Quotes {
        #[arg(required = true)]
        symbols: Vec<String>,
        #[arg(long, value_delimiter = ',')]
        fields: Vec<String>,
        #[arg(long)]
        indicative: bool,
    },
    Stream {
        #[arg(long)]
        equity: Vec<String>,
        #[arg(long)]
        option: Vec<String>,
        #[arg(long)]
        account_activity: bool,
        #[arg(long, default_value_t = 30)]
        seconds: u64,
    },
    Orders {
        #[command(subcommand)]
        command: Orders,
    },
}

#[derive(Subcommand)]
enum Auth {
    /// Open the printed authorization URL, paste the full redirect URL on stdin,
    /// and receive the token JSON on stdout.
    Login {
        /// Exact HTTPS callback registered for the app.
        #[arg(long)]
        redirect_uri: String,
    },
}

#[derive(Subcommand)]
enum Orders {
    List {
        account_hash: String,
        #[arg(long)]
        from: Option<DateTime<Utc>>,
        #[arg(long)]
        to: Option<DateTime<Utc>>,
        #[arg(long)]
        max_results: Option<u32>,
        #[arg(long)]
        status: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Side {
    Call,
    Put,
}

impl From<Side> for OptionSide {
    fn from(side: Side) -> Self {
        match side {
            Side::Call => Self::Call,
            Side::Put => Self::Put,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    use tracing_subscriber::{filter::filter_fn, prelude::*};
    let diagnostics = tracing_subscriber::fmt::layer()
        .without_time()
        .with_target(false)
        .with_writer(io::stderr)
        .with_filter(filter_fn(|metadata| metadata.target() == "schwab_tool"));
    let _ = tracing_subscriber::registry().with(diagnostics).try_init();
    match run(Cli::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<(), Error> {
    let saved = DpapiStore::for_current_user()?;
    if matches!(command, Command::StoreApp) {
        return store_app(&saved);
    }
    if let Command::Auth {
        command: Auth::Login { redirect_uri },
    } = &command
    {
        let store = Arc::new(MemoryStore::new(None, None, Some(saved)));
        let client = SchwabClient::new(store.clone())?;
        login(&client, redirect_uri, io::stdin().lock(), io::stderr()).await?;
        return print_token(store.as_ref(), io::stdout().lock(), io::stderr());
    }
    eprintln!("Paste the token JSON:");
    let grant = TokenGrant::read(io::stdin().lock())?;
    let client = SchwabClient::new(Arc::new(MemoryStore::new(Some(grant), None, Some(saved))))?;
    match command {
        Command::StoreApp | Command::Auth { .. } => unreachable!("handled before reading a token"),
        Command::AuthStatus => print_json(&client.auth_status().await?),
        Command::Accounts { positions } => {
            let numbers = client.account_numbers().await?;
            let accounts = client.accounts(positions).await?;
            print_json(&serde_json::json!({ "accountNumbers": numbers, "accounts": accounts }))
        }
        Command::Expirations { symbol } => print_json(&client.expirations(&symbol).await?),
        Command::Chain {
            symbol,
            date,
            to_date,
            side,
            root,
            strike_count,
        } => print_json(
            &client
                .option_chain(ChainQuery {
                    symbol: &symbol,
                    from_date: date,
                    to_date: to_date.unwrap_or(date),
                    side: side.map(Into::into),
                    strike_count,
                    root: root.as_deref(),
                })
                .await?,
        ),
        Command::Quotes {
            symbols,
            fields,
            indicative,
        } => {
            let symbols: Vec<_> = symbols.iter().map(String::as_str).collect();
            let fields: Vec<_> = fields.iter().map(String::as_str).collect();
            print_json(
                &client
                    .quotes(QuoteQuery {
                        symbols: &symbols,
                        fields: &fields,
                        indicative,
                    })
                    .await?,
            )
        }
        Command::Stream {
            equity,
            option,
            account_activity,
            seconds,
        } => {
            let mut subscriptions = equity
                .iter()
                .map(|symbol| Subscription::equity(symbol))
                .collect::<Result<Vec<_>, _>>()?;
            for symbol in &option {
                subscriptions.push(Subscription::option(symbol)?);
            }
            if account_activity {
                subscriptions.push(Subscription::account_activity());
            }
            stream(&client, subscriptions, seconds).await
        }
        Command::Orders {
            command:
                Orders::List {
                    account_hash,
                    from,
                    to,
                    max_results,
                    status,
                },
        } => {
            let to = to.unwrap_or_else(Utc::now);
            let from = from
                .or_else(|| to.checked_sub_signed(TimeDelta::days(1)))
                .ok_or(Error::InvalidInput("invalid order list start time"))?;
            print_json(
                &client
                    .list_orders(
                        &account_hash,
                        OrderQuery {
                            from_entered_time: from,
                            to_entered_time: to,
                            max_results,
                            status: status.as_deref(),
                        },
                    )
                    .await?,
            )
        }
    }
}

fn print_token(
    store: &impl TokenStore,
    mut output: impl Write,
    mut warning: impl Write,
) -> Result<(), Error> {
    let grant = store.load_grant()?.ok_or(Error::AuthorizationRequired)?;
    let failed = |_| Error::InvalidInput("could not write the token");
    writeln!(
        warning,
        "The line below is a live credential for your Schwab account. Paste it into Griddle and \
         do not save or share it."
    )
    .map_err(failed)?;
    serde_json::to_writer(&mut output, &grant)
        .map_err(|_| Error::InvalidInput("could not write the token"))?;
    writeln!(output).map_err(failed)
}

async fn login(
    client: &SchwabClient,
    redirect_uri: &str,
    input: impl BufRead,
    mut output: impl Write,
) -> Result<(), Error> {
    const LIMIT: u64 = 16 * 1024;
    let pending = client.begin_authorization(redirect_uri)?;
    writeln!(output, "{}", pending.url())
        .and_then(|()| output.flush())
        .map_err(|_| Error::InvalidInput("could not write the authorization URL"))?;
    let mut redirect = String::new();
    let read = input
        .take(LIMIT + 1)
        .read_line(&mut redirect)
        .map_err(|_| Error::InvalidInput("could not read the OAuth redirect URL"))?;
    if read == 0 || read as u64 > LIMIT {
        return Err(Error::InvalidInput(
            "supply the OAuth redirect URL on stdin",
        ));
    }
    client
        .complete_authorization(pending, redirect.trim())
        .await
}

fn store_app(store: &DpapiStore) -> Result<(), Error> {
    const LIMIT: usize = 16 * 1024;
    let mut input = Vec::new();
    io::stdin()
        .lock()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut input)
        .map_err(|_| Error::InvalidInput("could not read app credentials from stdin"))?;
    if input.len() > LIMIT {
        return Err(Error::InvalidInput("app credential input is too large"));
    }
    let input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&input);
    let app: AppCredentials = serde_json::from_slice(input)
        .map_err(|_| Error::InvalidInput("stdin must contain appKey and appSecret as JSON"))?;
    store.save_app(&AppCredentials::new(app.app_key, app.app_secret)?)
}

async fn stream(
    client: &SchwabClient,
    subscriptions: Vec<Subscription>,
    seconds: u64,
) -> Result<(), Error> {
    if subscriptions.is_empty() || !(1..=86_400).contains(&seconds) {
        return Err(Error::InvalidInput(
            "stream needs subscriptions and a duration of 1 to 86400 seconds",
        ));
    }
    let stream = client.start_stream()?;
    let mut events = stream.events();
    stream.subscribe(subscriptions)?;
    let timer = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(timer);
    let interrupt = tokio::signal::ctrl_c();
    tokio::pin!(interrupt);
    let mut result = Err(Error::StreamClosed);
    loop {
        tokio::select! {
            _ = &mut timer => break,
            _ = &mut interrupt => break,
            event = events.recv() => match event {
                Ok(StreamEvent::Connected) => {
                    result = Ok(());
                    eprintln!("Stream connected");
                }
                Ok(StreamEvent::Disconnected) => eprintln!("Stream disconnected"),
                Ok(StreamEvent::QuoteUpdated { service, symbol }) => {
                    if let Some(quote) = stream.snapshot(service, &symbol)
                        && let Err(error) = print_quote(&quote)
                    {
                        result = Err(error);
                        break;
                    }
                }
                Ok(StreamEvent::Heartbeat { timestamp_ms }) => {
                    let time = DateTime::from_timestamp_millis(timestamp_ms);
                    eprintln!("Stream heartbeat {}", time.map(eastern).unwrap_or_default());
                }
                Ok(StreamEvent::AccountActivity { sequence }) => eprintln!("Account activity signal {sequence:?}"),
                Ok(StreamEvent::CommandRejected { service, code }) => eprintln!("Stream command rejected for {service:?} with code {code}"),
                Ok(StreamEvent::FeedStale { feed }) => eprintln!("Stale stream feed {feed:?}"),
                Ok(StreamEvent::Error { kind }) => eprintln!("{kind}"),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => eprintln!("Skipped {count} stream events"),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    }
    stream.shutdown().await;
    result
}

/// Diagnostics are read by people, so their times are shown in ET. The token
/// JSON that `auth login` prints is data and keeps its own format.
fn eastern(time: DateTime<Utc>) -> String {
    time.with_timezone(&New_York)
        .format("%Y-%m-%d %H:%M:%S ET")
        .to_string()
}

/// The fields of broker diagnostics that hold an instant.
const TIME_FIELDS: [&str; 10] = [
    "accessIssuedAt",
    "accessExpiresAt",
    "refreshIssuedAt",
    "refreshExpiresAt",
    "at",
    "enteredTime",
    "closeTime",
    "time",
    "quoteTime",
    "tradeTime",
];

/// Rewrites RFC 3339 text and epoch milliseconds under the named fields.
fn show_times(value: &mut Value, fields: &[&str]) {
    match value {
        Value::Object(map) => {
            for (name, value) in map {
                let instant = fields.contains(&name.as_str()).then(|| match value {
                    Value::Number(number) => {
                        number.as_i64().and_then(DateTime::from_timestamp_millis)
                    }
                    Value::String(text) => DateTime::parse_from_rfc3339(text)
                        .ok()
                        .map(|time| time.to_utc()),
                    _ => None,
                });
                match instant.flatten() {
                    Some(time) => *value = eastern(time).into(),
                    None => show_times(value, fields),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                show_times(item, fields);
            }
        }
        _ => {}
    }
}

fn displayed(data: &impl serde::Serialize, fields: &[&str]) -> Result<Value, Error> {
    let mut value = serde_json::to_value(data)
        .map_err(|_| Error::InvalidInput("could not write diagnostic output"))?;
    show_times(&mut value, fields);
    Ok(value)
}

fn print_json(data: &impl serde::Serialize) -> Result<(), Error> {
    print_value(&displayed(data, &TIME_FIELDS)?)
}

/// Stream fields are numbered; these two hold the quote and trade times.
fn print_quote(quote: &StreamQuote) -> Result<(), Error> {
    let fields: &[&str] = match quote.service {
        StreamService::Equities => &["34", "35"],
        StreamService::Options => &["38", "39"],
        StreamService::AccountActivity => &[],
    };
    print_value(&displayed(quote, fields)?)
}

fn print_value(value: &Value) -> Result<(), Error> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value)
        .map_err(|_| Error::InvalidInput("could not write diagnostic output"))?;
    writeln!(stdout).map_err(|_| Error::InvalidInput("could not write diagnostic output"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use griddle_schwab::{ClientConfig, GrantLock};
    use std::{
        cell::RefCell,
        io::{BufReader, Cursor},
        net::TcpListener,
        rc::Rc,
        sync::Mutex,
    };

    #[test]
    fn diagnostic_times_are_shown_in_eastern_time() {
        // 2026-12-25T02:00Z is the evening of the 24th in New York; daylight
        // time starts on 2027-03-14 at 07:00Z.
        let shown = displayed(
            &serde_json::json!({
                "accessExpiresAt": "2026-12-25T02:00:00Z",
                "lastRefresh": {"at": "2027-03-14T06:59:59Z"},
                "orders": [{"enteredTime": "2027-03-14T07:00:00+00:00", "orderId": 7}],
                "quote": {"quoteTime": 1_798_164_000_000_i64, "volatility": 12},
                "closeTime": null
            }),
            &TIME_FIELDS,
        )
        .unwrap();
        assert_eq!(
            shown,
            serde_json::json!({
                "accessExpiresAt": "2026-12-24 21:00:00 ET",
                "lastRefresh": {"at": "2027-03-14 01:59:59 ET"},
                "orders": [{"enteredTime": "2027-03-14 03:00:00 ET", "orderId": 7}],
                "quote": {"quoteTime": "2026-12-24 21:00:00 ET", "volatility": 12},
                "closeTime": null
            })
        );
    }

    #[derive(Default)]
    struct Store {
        has_app: bool,
        grant: Mutex<Option<TokenGrant>>,
    }

    impl TokenStore for Store {
        fn try_lock(&self) -> Result<Option<Box<dyn GrantLock>>, Error> {
            Ok(Some(Box::new(())))
        }
        fn load_app(&self) -> Result<Option<AppCredentials>, Error> {
            self.has_app
                .then(|| AppCredentials::new("fake-app", "fake-secret"))
                .transpose()
        }
        fn load_grant(&self) -> Result<Option<TokenGrant>, Error> {
            Ok(self.grant.lock().unwrap().clone())
        }
        fn save_grant(&self, grant: &TokenGrant) -> Result<(), Error> {
            *self.grant.lock().unwrap() = Some(grant.clone());
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct PrintedUrl(Rc<RefCell<Vec<u8>>>);

    impl Write for PrintedUrl {
        fn write(&mut self, text: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().write(text)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct RedirectInput {
        output: PrintedUrl,
        body: Cursor<Vec<u8>>,
    }

    impl Read for RedirectInput {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            if self.body.get_ref().is_empty() {
                let printed = self.output.0.borrow();
                let url = url::Url::parse(std::str::from_utf8(&printed).unwrap().trim()).unwrap();
                assert_eq!(url.path(), "/v1/oauth/authorize");
                let query: std::collections::BTreeMap<_, _> = url.query_pairs().collect();
                assert_eq!(query["client_id"], "fake-app");
                assert_eq!(query["redirect_uri"], "https://localhost/callback");
                self.body = Cursor::new(
                    format!(
                        "{}?code=test%2Bcode&state={}\n",
                        query["redirect_uri"], query["state"]
                    )
                    .into_bytes(),
                );
            }
            self.body.read(bytes)
        }
    }

    #[test]
    fn a_login_prints_the_token_json_with_a_warning() {
        let grant = TokenGrant::parse(
            r#"{"accessTokenIssued":"2030-01-01T00:00:00Z","refreshTokenIssued":null,
                "tokenDictionary":{"accessToken":"fake-access"}}"#,
        )
        .unwrap();
        let store = MemoryStore::new(Some(grant), None, None);
        let (mut output, mut warning) = (Vec::new(), Vec::new());
        print_token(&store, &mut output, &mut warning).unwrap();
        let pasted = TokenGrant::read(Cursor::new(output)).unwrap();
        assert_eq!(pasted.token_dictionary.access_token.expose(), "fake-access");
        let warning = String::from_utf8(warning).unwrap();
        assert!(warning.contains("live credential") && !warning.contains("fake-access"));
    }

    #[tokio::test]
    async fn auth_login_prints_the_authorize_url_and_exchanges_the_redirect_from_stdin() {
        let Cli {
            command:
                Command::Auth {
                    command: Auth::Login { redirect_uri },
                },
        } = Cli::try_parse_from([
            "schwab-tool",
            "auth",
            "login",
            "--redirect-uri",
            "https://localhost/callback",
        ])
        .unwrap()
        else {
            panic!("auth login must parse")
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap())
            .parse::<url::Url>()
            .unwrap();
        let config = ClientConfig {
            rest_base: base.clone(),
            oauth_base: base,
            ..ClientConfig::default()
        };
        let unauthorized =
            SchwabClient::with_config(Arc::new(Store::default()), config.clone()).unwrap();
        let mut out = Vec::new();
        assert!(matches!(
            login(&unauthorized, &redirect_uri, Cursor::new(b""), &mut out).await,
            Err(Error::AuthorizationRequired)
        ));
        assert!(out.is_empty());

        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            loop {
                socket.readable().await.unwrap();
                let mut bytes = [0; 1024];
                match socket.try_read(&mut bytes) {
                    Ok(0) => panic!("token request disconnected"),
                    Ok(read) => request.extend_from_slice(&bytes[..read]),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                    Err(error) => panic!("reading token request failed: {error}"),
                }
                let request = std::str::from_utf8(&request).unwrap();
                if request
                    .contains("code=test%2Bcode&redirect_uri=https%3A%2F%2Flocalhost%2Fcallback")
                {
                    assert!(request.starts_with("POST /v1/oauth/token HTTP/1.1"));
                    assert!(request.contains("grant_type=authorization_code"));
                    break;
                }
            }
            let body = r#"{"access_token":"test-grant","expires_in":1800}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let mut tail = response.as_bytes();
            while !tail.is_empty() {
                socket.writable().await.unwrap();
                match socket.try_write(tail) {
                    Ok(written) => tail = &tail[written..],
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                    Err(error) => panic!("writing token reply failed: {error}"),
                }
            }
        });
        let store = Arc::new(Store {
            has_app: true,
            ..Store::default()
        });
        let client = SchwabClient::with_config(store.clone(), config).unwrap();
        let output = PrintedUrl::default();
        let input = BufReader::new(RedirectInput {
            output: output.clone(),
            body: Cursor::default(),
        });
        login(&client, &redirect_uri, input, output).await.unwrap();
        server.await.unwrap();
        assert_eq!(
            store
                .load_grant()
                .unwrap()
                .unwrap()
                .token_dictionary
                .access_token
                .expose(),
            "test-grant"
        );
    }
}
