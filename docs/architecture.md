# Griddle architecture

## Workspace

| Member | Package | Responsibility |
| --- | --- | --- |
| `crates/core` | `griddle-core` | Pure Verus-verified domain. Owns fixed-point money, OSI symbols, index roots and settlement, order construction and strategy classification, order state transitions, expiry payoff, extrema, breakevens, and aggregation of quantized values. No I/O, async, or floats. |
| `crates/pricing` | `griddle-pricing` | Unverified float kernel for Black–Scholes, implied volatility, and curve sampling. Quantizes results before core consumes them. Pin behavior with [payoff fixtures](payoff.md). |
| `crates/schwab` | `griddle-schwab` | Schwab OAuth, token handling, DPAPI app credential and certificate storage, REST, and streamer. The `schwab-tool` binary signs in and provides broker integration diagnostics. |
| `crates/api` | `griddle-api` | Shared serde HTTP requests, responses, and error contract. Generates the web app's types. |
| `crates/host` | `griddle-host` | Local HTTP backend executable. Owns business rules, orchestration, SQLite, all order submission, and serves the web app. |
| `crates/cli` | `griddle-cli` | The `griddle` CLI for coding agents. Depends only on `griddle-api` among workspace members and calls the same HTTP operations as the web app. |

The host calls core, pricing, and Schwab adapters and translates their
results to API types. Core has no dependency on pricing or adapters. The web
app and CLI share the v1 HTTP polling contract with future clients.

## Web app

`web/` is a React and TypeScript app built with Vite, Tailwind and D3, outside
the Cargo workspace. `src/ui` and `src/charts` are its shared components and
`src/components` its pages. It renders host results, calls the HTTP API, and enforces the
[review and submit interaction](ui.md#order-ticket-review-to-submit). It holds
no pricing, payoff, order, or money rules beyond formatting, chart scaling,
and rescaling the host's P/L for display (percent, contract value, share of
maximum risk). Its strategy catalog only picks listed contracts, like clicking
strikes; the host prices them. Add a host field or endpoint for anything else. `web/src/api.gen.ts` is
generated from `griddle-api` and committed. A `griddle-api` test fails when it
is stale.

## Local boundaries

- Bind `griddle-host` to `127.0.0.1:17345` by default. Require a `Host` equal
  to the loopback authority, including its port, on every request, and refuse
  any `Origin` other than the host's own. Send no CORS headers. Apply these
  checks before processing a request.
- Serve the built web app from the same origin as the API, with a content
  security policy limited to that origin, no inline script, and no framing,
  plus `nosniff`, `no-referrer`, and `no-store`. Static files are read once at
  startup. Unknown API paths never fall back to the app.
- REST responses negotiate gzip through `Accept-Encoding`. The CLI advertises
  and decodes gzip through reqwest. Small responses, static assets, and
  responses carrying credentials or sign-in links stay uncompressed.
- Require a bearer token on every API route except the session exchange. It is
  the per-install API token from `%LOCALAPPDATA%\Griddle\api-token`, used by
  the CLI, or a browser session token. The API token never reaches a browser.
- Sign a browser in with a login code: random, single use, valid for two
  minutes, and passed in the URL fragment. The page removes the fragment,
  exchanges the code for a session token, and keeps that in `localStorage`.
  Minting a code requires the API token. Sessions are bounded in number and
  end when the host stops. No cookies.
- Follow the Schwab [storage and export rules](#schwab-token).
- Show every time a person reads in America/New_York and label it ET: the web
  app, CLI tables, and `schwab-tool` diagnostics. Count days and pick market
  dates on the ET calendar. Storage, the HTTP contract, and CLI JSON use UTC
  epoch milliseconds.
- Keep SQLite under `%LOCALAPPDATA%\Griddle\`. Persist previews, order intents,
  broker links, fills, order history, strategy groups, the user's settings, and
  [job history](#background-jobs) locally. `user_version` numbers the schema; the host migrates an earlier one
  at startup and refuses a later one.
- Keep stored Schwab credentials and session grants under
  `%LOCALAPPDATA%\Griddle\secrets\` encrypted with `CryptProtectData` in
  current-user scope with no optional entropy. Keep
  plaintext secrets and authorization headers out of repository files and
  logs.
- Store API keys for OpenAI, Anthropic, xAI, Jev, and Alpha Vantage in
  individual files under `%LOCALAPPDATA%\Griddle\secrets\integrations\` using
  the same current-user DPAPI protection. `GET /v1/secrets` lists each
  provider and its local storage status. `POST /v1/secrets` saves or
  replaces a key supplied as `{ provider, value }`, and
  `DELETE /v1/secrets?provider=…` removes it. The management API returns
  status only and makes no provider requests.
- Record verified and unverified dependencies in the
  [trusted base](trusted-base.md).

## Telemetry

The host records its own [logs, traces and metrics](telemetry.md) in a second
SQLite database under `%LOCALAPPDATA%\Griddle\`. Code records through
`tracing`, naming only listed attributes, so that no secret, account identifier
or broker text is stored. One writer thread owns the database: a caller never
waits for it, and its failure changes nothing else.

## Schwab token

- On startup, the host restores a remembered grant with usable access or
  refresh and its matching saved app credentials. The first Schwab request
  refreshes access if needed. A missing, expired, or unreadable saved grant
  leaves the host disconnected. Sign in on Schwab's page or import a token.
  Read or remove it through `/v1/token`. Status reports whether the current
  connection is saved.
- `POST /v1/token/export` returns the token JSON, without app credentials, so
  that the user can move it to another host. It is the only response that
  carries the token. The web app calls it on a click and passes the text to the
  clipboard without showing or keeping it.
- Keep the grant in host memory by default. Remembering it is opt-in and
  requires a successful Schwab authorization or refresh with the app
  credentials. The encrypted app and grant files use a matching session ID
  so a partial write cannot pair them with an earlier connection. Refreshes
  update the saved grant, including rotated refresh tokens. A failed write
  leaves the renewed grant usable in memory and reports the storage failure.
- Keep the token and app secret out of logs, telemetry, error text, browser
  storage, and responses other than the token export. Wrap secrets in types
  that redact `Debug` and zero their memory on drop. Copies made by libraries
  and the operating system are not controlled.
- Setting or removing a token starts a new broker connection: stop the
  streamer, drop account, position, and quote caches, and refuse previews made
  earlier. A refresh still in flight cannot restore the earlier token.
- Adding the app key and secret to a connected token keeps the connection and
  renews the access token at once. They are kept or saved only if Schwab
  accepts them.
- Removing the token clears it from memory and deletes the saved grant. If
  disk cleanup fails, record the pending removal in SQLite, skip restoration
  on startup, and let the user retry.
  Forgetting saved app credentials deletes both encrypted files. In-flight
  refreshes cannot write either back. Griddle calls no Schwab revocation
  endpoint.
- A request refreshes an access token about to expire. With the stored setting
  `autoRefresh`, set through `POST /v1/token/auto-refresh` or the job's
  schedule and off by default, a [job](#background-jobs) also refreshes it
  every 25 minutes, ahead of the 30 it lasts. Either needs the app key and
  secret and a sign-in that has not ended.
- While the access token works, a refresh ahead that fails or is refused
  records its outcome and keeps it, and requests and status do not wait for
  Schwab's answer. `invalid_grant` ends the sign-in either way.
- A refresh ahead that brings no later expiry keeps the access token it had and
  is not tried again for five minutes; requests refresh as usual.

### Sign-in

- `POST /v1/schwab/sign-in` starts one pending attempt and returns Schwab's
  authorization URL, which carries the app key. The web app opens it in a small
  window with no opener.
- While the attempt is pending, a TLS listener on `127.0.0.1` at the callback
  port accepts only `GET` for the callback path with the exact `Host`, and
  only with the attempt's `state`. Without one, its page asks the user to paste
  the address, and the attempt stays pending. It
  closes when the attempt succeeds, fails, is cancelled, or after five
  minutes. Another program holding the port is reported. Its success page runs
  one script, pinned by hash, that closes the window.
- The callback URL is a canonical `https://127.0.0.1` or `https://localhost`
  URL without query or trailing slash. Schwab receives it exactly as entered.
- The listener presents a self-signed certificate, saved encrypted and reused
  until it is about to expire.
- `POST /v1/schwab/sign-in/redirect` completes the attempt from a pasted
  redirect address, with or without `state`.
- Forgetting saved credentials also stops a pending attempt or renewal from
  saving what it was given.
- A new token, a removed token, or a newer attempt cancels the pending one. An
  exchange already in flight installs nothing.

## Background jobs

The host runs scheduled work, each job on its own task and first at startup. A
job's runs never overlap, a late run delays the next, a panicking run does not
end the schedule, and jobs stop when the host does.

| Job | Every (allowed) | Work |
| --- | --- | --- |
| Order tracking | 15 s (15 to 900) | Reconcile unknown sends and read open orders. |
| Token refresh | 25 min (5 to 25, whole) | [Refresh ahead](#schwab-token), unless the token outlasts the next run by a minute. |
| Telemetry cleanup | 6 h (1 to 24, whole) | Delete [telemetry](telemetry.md#retention) older than it is kept. |
| Position price capture | 3 min | Record [option leg prices](position-price-history.md) for confirmed holdings during their regular sessions. |

- `/v1/jobs` lists the jobs, reads a job's history, changes its schedule and
  runs it now. Changes apply at once and are stored.
- Pausing stops a job's schedule, never a run in progress. Order endpoints read
  orders on demand whether or not tracking is paused. Token refresh is enabled
  exactly when `autoRefresh` is on.
- Token refresh also runs, and starts its interval again, when a token is
  imported or signed in, the app key and secret are added, or its schedule
  changes. So an imported token close to its expiry is renewed at once.
- Without a token, the app key and secret, or a sign-in that lasts, token
  refresh has no scheduled runs, and `waitingFor` names what is
  missing. The host looks again within a minute.
- After a scheduled renewal that fails the job runs again in a minute. Schwab is
  not asked again while a refusal is throttled.
- A manual token refresh renews however long the token still lasts, under the
  same rules as a scheduled one.
- Each run records its trigger, start, duration, outcome (succeeded, failed, or
  skipped for nothing to do), summary and steps. A panicked run is recorded as
  failed. A scheduled run that finds orders just read on demand leaves no
  entry.
- An order read made for a request is recorded under order tracking, as on
  demand, only when it fails, its 2 s limit cuts it off, or it is the first to
  succeed after a failure. It is written after the answer is ready, and the
  request does not wait for the write.
- Consecutive runs with the same trigger, outcome and steps share one entry,
  unless run by hand. Each job keeps 200 entries, and a failure to write one
  does not affect the job or request.
- Summaries and steps are built from fixed text, counts, times and error kinds:
  never token, credential, account, address or broker text.

## Order submission

1. **Preview.** Validate and normalize the account and order. Persist an
   immutable, expiring preview and return its ID. Preview has no side effect
   at the broker that can place an order.
   Reduce leg counts by their GCD and multiply package quantity by it. Return
   the reduced ticket and price its cost and fills per reduced unit. Warn when
   the limit direction opposes the market midpoint or its signed distance
   exceeds both one point and half the midpoint magnitude.
   A Day Market order carries no limit. Its estimate uses the natural price.
   A preview based on stale option quotes is read-only and returns a warning in
   `submitBlockedReason`. A live estimate is frozen in the preview for a simulated fill.
   A stop uses `execution: "stop"` and `stopPrice`. It requires one closing
   option leg in an existing Live position. The host sends the broker a STOP
   with `stopPrice` and no limit. The order preview shows the trigger and leaves
   the fill price unknown. Reconciliation matches the trigger as part of the ticket.
2. **Submit.** Accept the preview ID and an idempotency key. Bind replay to
   the original preview and order intent, return its persisted result or
   current state, and reject a conflicting key reuse. An atomic SQLite write
   claims each preview once and records the intent and mode before any send.
3. **Execute.** The preview binds Paper or Live and the position, strategy,
   and order role. Paper records a simulated fill at the reviewed limit in
   the same transaction as the position assignment. For Live, persist the
   send attempt before calling Schwab and record the broker
   ID or the classified outcome. Confirmation of acceptance is separate
   from fill status.
4. **Reconcile.** Treat a persisted send without a durable outcome as unknown
   after restart. Reconcile [unknown outcomes](schwab-api.md#submission-outcomes)
   before any resend. Read-only tracking refreshes status and fills without
   placing orders.

### Batches

A batch sends one to eight orders as one trade in one position, each with its
own legs, quantity, limit and time in force. Schwab takes four legs an order and
cannot fill two orders together.

- `POST /v1/trades/batch/preview` previews each order as above and adds the
  trade's cost, risk and warnings. The host infers each role. Two orders may
  trade one contract only when both open the same side, so that neither depends
  on the other's fill. Closing and adjusting need a position.
- `POST /v1/trades/batch/submit` claims the batch once under its idempotency
  key and creates the position when the preview names none. Every preview has to
  be current then, and nothing is booked unless every order can be. Paper books
  them all in that transaction. Live claims and sends them in turn, checking
  each again. It stops at the first that Schwab does not accept or whose outcome
  is unknown. Schwab can accept an order and refuse it right after, so each is
  read once before the next is sent; a refusal that comes later than that read,
  or a read that fails or takes over three seconds, does not stop the rest. The answer gives each order as
  sent, with its state, or unsent, with the reason.
- A repeat with the same key waits for a running batch, then reads the outcome
  and sends nothing. Clients allow three minutes for an answer. After a
  restart, an unfinished batch does not continue: orders not yet claimed stay
  unsent.
- `POST /v1/trades/batch/analyze` values drafts together without a position.
- A position's `closingOrders` are the orders that close it: one while four legs
  are enough, else one for each order that opened them. A close reserves its
  contract, so each contract is in one of them.

## Trade tracking

- Named strategies and tracked positions use stable `strat_` and `pos_` UUIDs.
  A position can start empty. A live ticket can carry an optional strategy and
  role and remain unassigned until the user selects a position. A standalone
  paper opening requires a strategy and creates its position atomically. A
  position owns multiple orders, each with an opening, adjustment, or closing
  role. Mode, underlying, and account must match. The host derives remaining
  contracts from executions and checks closing quantities when claiming the
  preview. When execution detail is present, its quantities must account for
  each recorded package fill. Tracking retries terminal orders with incomplete
  fills for 15 minutes after the first incomplete observation. Unfilled
  terminal positions and expired option positions have their own states.
  Expired contracts stay visible in history
  and are excluded from closing tickets. Legacy dry-run rows have no simulated fill.
- The host values a position from its fills. The list and `GET` responses carry a
  summary (entry, exit, value, profit or loss, delta, theta, risk at entry) and,
  for each order, its cash, leg prices and the closing legs of what is still
  held of it. A close counts against the oldest order first, so the closing legs
  of all orders add up to the position. An amount that rests on an unknown fill
  or a missing mark is null.
- `POST /v1/tracked-positions/analyze` prices a position's
  [views](payoff.md#position-views), with or without new orders.
- `POST /v1/tracked-positions/roll` returns the legs that close what a position,
  or one of its orders, holds and open the same strikes at a later expiration of
  the same option series. The nearest is used unless the request names a date.
  An order holds four legs, so at most two can be rolled at once.
- Assigned closing and adjustment tickets with closing legs require tracked fills
  and reserve those contracts while the order is pending. Related filled
  orders stay together once a closing order reserves or uses their fills.
  A standalone live
  order follows its Schwab leg instructions. Its preview explains how to enable
  position checks for closing legs. On assignment, the position's strategy
  becomes the order's tracked strategy. Schwab history imports reach back up to
  60 days.
- Clients that select a trade mode preview and submit through
  `/v1/trades/preview` and `/v1/trades/submit`. Hosts from before per-ticket modes
  cannot accept those requests.
- `POST /v1/orders/import` reads the selected Schwab account for an inclusive ET
  date range within the last 60 days. Executable child option orders are
  imported individually. Repeat imports reuse the account and broker order ID
  mapping, while possible matches for unresolved sends remain available to
  reconciliation. Imported orders reuse the ordinary status and fill tracker.
- `/v1/strategies`, `/v1/tracked-positions`, and the position's assignment and
  strategy routes serve both web and CLI. `POST /v1/strategies/account` maps a
  strategy to a linked Schwab account or returns it to the default. A new Live
  order or position uses its strategy's mapping when present. The default
  resolves from the host's account option, the saved choice, or Schwab's first
  linked account, in that order. Existing positions keep their account. Live
  order claims verify that the applicable settings still match the preview.
  Jobs have stable `job_` UUIDs and
  retained occurrences have `run_` UUIDs even when their history is grouped.

## Version 1

Serve streamer-first quotes with a five-second REST fallback cache. Coalesce
market hours, account selection, position reads, and order refreshes across
polling requests. Load option chains on demand. Analysis reports natural,
midpoint, and passive prices per reduced unit when every leg has a usable
bid and ask. Provide a payoff chart with projected date and IV controls, order
preview and submission, order tracking, and leg views. Prices from old quotes are
marked `stale`. They can guide a limit or provide a market estimate for review.
Submitting a market order requires a preview made with live quotes. The CLI also
lists positions, order history, and strategy groups.
