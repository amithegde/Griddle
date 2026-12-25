use std::{net::SocketAddrV4, path::PathBuf};

use clap::Parser;
use griddle_api::DEFAULT_HOST_ADDR;
use griddle_host::{Access, Assets, Host, load_token, local_listener};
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
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let assets = match &args.web_dir {
        Some(directory) => Assets::load(directory)?,
        None => Assets::default(),
    };
    let listener = local_listener(args.host).await?;
    let directory = std::env::var_os("LOCALAPPDATA")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is not set")?
        .join("Griddle");
    std::fs::create_dir_all(&directory)?;
    let saved = DpapiStore::at(directory.join("secrets"));
    let host = Host::open(
        &directory,
        ClientConfig::default(),
        Some(saved),
        args.live_orders,
        args.account,
    )?;
    let token = load_token(&directory)?;
    let address = listener.local_addr()?;
    let access = Access::new(address, &token);
    host.start_tracking();
    println!("Griddle listening on {address}");
    println!(
        "{}",
        if args.live_orders {
            "LIVE: orders are sent to Schwab."
        } else {
            "DRY RUN: orders are not sent to Schwab."
        }
    );
    println!("Not connected to Schwab. Connect using the user icon in the web app.");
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
    axum::serve(listener, host.router(access, assets))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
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
