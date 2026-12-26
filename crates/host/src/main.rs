use std::{
    io::Write,
    net::SocketAddrV4,
    path::{Path, PathBuf},
};

use clap::{Parser, ValueEnum};
use griddle_api::{DEFAULT_HOST_ADDR, TelemetryLevel};
use griddle_host::{Access, Assets, Host, Telemetry, load_token, local_listener, read_offline};
use griddle_schwab::{ClientConfig, DpapiStore};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = DEFAULT_HOST_ADDR)]
    host: SocketAddrV4,
    #[arg(long)]
    live_orders: bool,
    /// Account hash to use when the broker returns multiple accounts.
    #[arg(long)]
    account: Option<String>,
    /// Directory of the built web app to serve.
    #[arg(long)]
    web_dir: Option<PathBuf>,
    /// Open the web app in the default browser once listening.
    #[arg(long, requires = "web_dir")]
    open: bool,
    /// The least severe telemetry to store.
    #[arg(long, value_enum, default_value_t = Level::Status)]
    telemetry_level: Level,
    /// Print recorded telemetry and exit, without starting the host: status,
    /// logs, traces, trace or metrics, with the query of the matching route
    /// below /v1/telemetry, such as "logs?level=warning".
    #[arg(long, value_name = "QUERY")]
    telemetry: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Level {
    Verbose,
    Status,
    Warning,
    Error,
}

impl From<Level> for TelemetryLevel {
    fn from(level: Level) -> Self {
        match level {
            Level::Verbose => Self::Verbose,
            Level::Status => Self::Status,
            Level::Warning => Self::Warning,
            Level::Error => Self::Error,
        }
    }
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

#[tokio::main]
async fn main() -> Outcome {
    let args = Args::parse();
    let directory = std::env::var_os("LOCALAPPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is not set")?
        .join("Griddle");
    if let Some(query) = &args.telemetry {
        let read = read_offline(&directory, query)?;
        writeln!(std::io::stdout().lock(), "{read}")?;
        return Ok(());
    }
    // A directory that cannot be made fails below, where it is reported.
    let _ = std::fs::create_dir_all(&directory);
    let telemetry = Telemetry::open(&directory, args.telemetry_level.into(), args.live_orders);
    telemetry.install();
    let outcome = serve(args, &directory, telemetry.clone()).await;
    telemetry.shutdown();
    outcome
}

/// Records which part of starting failed, and passes the error on.
fn failed<E>(stage: &'static str) -> impl FnOnce(E) -> E {
    move |error| {
        tracing::error!(name: "host.start_failed", { "griddle.startup.stage" = stage }, "The host could not start");
        error
    }
}

async fn serve(args: Args, directory: &Path, telemetry: Telemetry) -> Outcome {
    let assets = match &args.web_dir {
        Some(directory) => Assets::load(directory).map_err(failed("assets"))?,
        None => Assets::default(),
    };
    let listener = local_listener(args.host).await.map_err(failed("listen"))?;
    std::fs::create_dir_all(directory).map_err(failed("store"))?;
    let saved = DpapiStore::at(directory.join("secrets"));
    let host = Host::open(
        directory,
        ClientConfig::default(),
        Some(saved),
        args.live_orders,
        args.account,
        telemetry,
    )
    .map_err(failed("store"))?;
    let token = load_token(directory).map_err(failed("credentials"))?;
    let address = listener.local_addr().map_err(failed("listen"))?;
    let access = Access::new(address, &token);
    host.start_jobs();
    tracing::info!(name: "host.started", { "griddle.live_orders" = args.live_orders }, "The host started");
    println!("Griddle listening on {address}");
    println!(
        "{}",
        if args.live_orders {
            "LIVE: orders are sent to Schwab."
        } else {
            "DRY RUN: orders are not sent to Schwab."
        }
    );
    println!("Not connected to Schwab. Connect using the Schwab button in the web app.");
    if args.open {
        let url = format!(
            "http://{address}/#code={}",
            access.login_code().code.expose()
        );
        if open_browser(&url).is_err() {
            println!("Could not open a browser. Run `griddle open`.");
        }
    } else if args.web_dir.is_some() {
        println!("Run `griddle open` to open the web app.");
    }
    let served = axum::serve(listener, host.router(access, assets))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    tracing::info!(name: "host.stopping", "The host is stopping");
    Ok(served?)
}

// The CLI has its own copy: the crates the two binaries share are the wire
// contract and the Schwab client, and neither should start processes.
#[cfg(windows)]
fn open_browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .map(drop)
}

#[cfg(not(windows))]
fn open_browser(_: &str) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}
