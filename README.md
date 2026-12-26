# Griddle

Griddle is a Windows options trading app: a Rust backend with a TypeScript web
UI served on this machine. It uses Schwab for streaming quotes, option chains,
and order tracking, and includes a payoff chart with date and IV controls,
order entry, and legs. The UI and CLI manage named strategies, tracked
positions, order history, and Schwab imports. Each ticket defaults to Paper.
Choose Live on the ticket to send a reviewed order to Schwab.

| Path | Role |
| --- | --- |
| `crates/core`, `crates/pricing` | Verified domain logic and numerical pricing |
| `crates/schwab` | Schwab integration and `schwab-tool` |
| `crates/api`, `crates/host` | HTTP contract and local `griddle-host` backend |
| `crates/cli` | `griddle` CLI for coding agents using the same HTTP API |
| `web/` | React and TypeScript UI served by the host |
| `docs/` | [Architecture](docs/architecture.md), [UI](docs/ui.md), [Schwab API](docs/schwab-api.md), and [payoff](docs/payoff.md) specs |
| [AGENTS.md](AGENTS.md) | Repository working rules |

Use the pinned setup and commands in [docs/toolchain.md](docs/toolchain.md) to
build, test, and verify.

## Run

Prerequisites: Windows 11, Rust through rustup with the MSVC build tools (the
version is pinned in `rust-toolchain.toml`), and Node.js 24.15 or later with
npm.

```powershell
.\run.cmd
```

The command installs web packages when the lockfile has changed, builds the UI
and the host, starts the host on `127.0.0.1:17345`, and opens the default
browser. Press Ctrl+C to stop it. Run it again while a host is up to open
another session on that host.

| Option | Effect |
| --- | --- |
| `--no-open` | Do not open a browser |

The page signs in with a single-use link. If it says it has no session, run
`.\run.cmd` again, or `griddle open` against the running host.

## Run a local release

Run `.\publish.cmd` to build committed local `main` and start or update Griddle
Release in the background on `127.0.0.1:17346`. Run `.\publish.cmd Open` to
sign in to it. The development app still uses `.\run.cmd` on `17345`.
See [Local release](docs/local-release.md) for data paths and day-to-day use.

## Connect to Schwab

To connect for the first time, register `https://127.0.0.1:8182` as a callback
URL on your Schwab developer app, then click `Schwab` at the bottom left,
enter the app key and app secret, and click **Connect with Schwab**. Sign in on
the page that opens in a small window, which closes once you are connected.

- Schwab returns to a page Griddle serves on this computer with a certificate
  it made itself. The browser warns about it once: continue to the page. The
  certificate is kept, so the warning does not come back after a restart.
- If that page cannot load, or asks you to, copy its address into the dialog and click
  **Finish sign-in**.
- Another callback URL works if it is `https://127.0.0.1` or
  `https://localhost`, has no trailing slash, and is registered exactly as
  entered.
- **Remember this connection (encrypted)** saves the app credentials and token
  grant for your Windows user after Schwab accepts them. Griddle restores a
  usable saved connection when the host starts.

The host renews the access token when Schwab data is requested and the access
token is near expiry, including after a restart. Sign in again when the saved
Schwab authorization ends.

You can instead import a token JSON, for example from `schwab-tool`:

```powershell
# Once: store the app credentials ({"appKey":"…","appSecret":"…"} on stdin)
cargo run -p griddle-schwab --bin schwab-tool -- store-app
# Sign in and print the token JSON
cargo run -p griddle-schwab --bin schwab-tool -- auth login --redirect-uri <registered callback>
```

The printed token is a live credential for your account. Without the app key
and secret, a pasted token ends when its access token expires; add them in the
dialog and click **Renew** to carry on for the rest of the seven days.

To move the token to another host, click **Copy token** in the dialog and paste
it there under **Import token**. The app key and secret are not included. The
copy is a live credential: afterwards, clear it from your clipboard, and from the
clipboard history (Win+V) if you use it.

"Invalidate token" makes Griddle forget the token. Schwab is not told and
accepts it until it expires. All times shown are US Eastern (ET).
