---
name: griddle-cli
description: Drive the local Griddle host from a coding agent using the griddle CLI.
---

# Griddle CLI

Run `griddle --help` or `cargo run -p griddle-cli -- --help`. Commands use
the bearer file at `%LOCALAPPDATA%\Griddle\api-token` and
`127.0.0.1:17345` by default. Pass `--host IP:PORT` for a different numeric
loopback address. Keep the token out of commands and logs.

Start a host with `.\run.cmd --no-open`. The user connects Schwab in the web app
for market and account commands. Never handle the token or app credentials.

- `griddle health` shows host authentication and stream status.
- `griddle open` opens the web app of the running host with a single-use login
  link. `--print-url` prints the link instead; treat it as a credential.
- `griddle expirations SYMBOL` lists expiration keys. Copy the date, root,
  and settlement into `griddle chain SYMBOL --date DATE --root ROOT
  --settlement am|pm --near 5`. Omit `--near` for the full chain. The filter
  keeps both rights at the nearest distinct strikes, using mark then last.
- `griddle quotes SYMBOL [SYMBOL ...]` polls underlying and option quotes.
- `griddle analyze --ticket FILE` (`-` for stdin, or the leg flags below) runs
  payoff analysis. Options: `--valuation-at`, `--iv-multiplier`, and paired
  `--spot-low`/`--spot-high`.
- `griddle orders open` and `griddle orders history --limit 20` track orders.
  History also accepts `--from-entered-at` and `--to-entered-at` in Unix ms.
  Cancel by local ID with `griddle order cancel --order-id ID`.
- `griddle positions` and `griddle strategy-groups` list positions and groups.
  Manage them with `strategy-groups create --name NAME --position-id ID` (one
  flag each), `rename --group-id ID --name NAME`, or `ungroup --group-id ID`.
- `griddle strategies` lists strategy names and IDs. Use `create --name NAME`
  or `rename --strategy-id ID --name NAME`.
- `griddle tracked-positions` lists the local position ledger. Use `create`,
  `assign --position-id ID --order-id ID [--role opening|adjustment|closing]`,
  or `set-strategy --position-id ID --strategy-id ID`. Use
  `prices --position-id ID [--limit N] [--before MS]` for recorded leg prices.
- `griddle tracked-positions show --position-id ID` gives one position's
  profit, orders, and each order's `closingLegs`. `analyze --position-id ID
  [--view current|entry|closing|order|combined]` values its payoffs; add
  `--leg` flags to test a new order against it. `preview-close --position-id ID
  [--order-id ID]` previews the order that closes the position, or what is held
  of one order, with `--limit-effect` and `--limit-price`, or `--market`. More
  than four contracts take several orders: `--market` previews them as a batch
  for `batch submit`. `preview-roll` takes the same flags plus `[--date YYYY-MM-DD]` and moves up to
  two held legs to that expiration, or to the next one listed.
  Submit a single order with `order submit`.
- `griddle batch` sends up to eight orders as one trade in one position, for
  more than four legs. `--tickets FILE` (`-` for stdin) is a JSON array of
  `OrderTicket`s in sending order. `batch analyze --tickets FILE
  [--position-id ID]` values them together, `batch preview` takes the `--mode`,
  `--strategy-id` and `--position-id` of `order preview`, and `batch submit
  --batch-id ID --idempotency-key KEY` sends. Live stops at the first order not
  accepted and exits nonzero, with the host's answer as `result` in the error.
  It lists each order as `sent` or `unsent`. Preview only the refused and unsent
  ones again, with its `positionId`.
- `griddle orders import --from YYYY-MM-DD [--to YYYY-MM-DD]` imports Schwab
  option orders. The end defaults to today, and dates are inclusive in ET.
- `griddle jobs` lists IDs for `jobs history`, `run`, `schedule`, and `rename` with `--job ID`.

1. Preview with `griddle order preview --ticket FILE` or `--ticket -`.
   Supply an API `OrderTicket` with `symbol`, `legs`, `quantity`,
   `limit` (`effect`, `price`), and `timeInForce`. For flag input pass
   `--symbol SYMBOL --leg 'buyToOpen,1,OSI' --limit-effect debit --limit-price 10000`.
   Repeat `--leg 'INSTRUCTION,QUANTITY,OSI'` for each leg. Instructions are
   `buyToOpen`, `sellToOpen`, `buyToClose`, and `sellToClose`. Quote padded
   OSI symbols to preserve spaces, or pass compact symbols. Flag input
   defaults to `--quantity 1 --time-in-force day`. Use `--time-in-force gtc`
   for a limit or `--market` for a Day order without a limit. Price inputs and outputs
   use 1/10,000 of a point. Specify the limit per GCD-reduced unit. Fields
   ending in `Cents` use cents.
2. Preview defaults to paper. Set `--mode live` for a real order, and inspect
   the returned mode, expiry, cost, and spread type. Link an existing position
   with `--position-id ID` or supply `--strategy-id ID` for a standalone paper opening.
   Live can be assigned later. `--role ROLE` is optional. Submit Live only when authorized.
3. Submit with `griddle order submit --preview-id ID --idempotency-key KEY`.
   Save the key before submitting. If omitted, the CLI generates one and
   echoes it as `idempotencyKey` in the result or error. On an unknown outcome,
   check open orders and history before retrying with the same preview ID
   and key.

Success prints one JSON line with times in UTC Unix ms; `--format table` prints
list commands as TSV in ET, blank where a value is missing. Use JSON for full
metadata, including unavailable quote symbols. An error is one JSON line on
stderr with `code`, `message`, and usually `traceId`.

Exit codes are 0 for success, 2 for invalid input, 3 for configuration, 4 for
transport, 5 for host API errors, 6 for an unexpected response or unavailable
chain filter, 7 for an unknown order outcome, 8 for stdout errors, and 9 for an
order submission or cancellation rejection, or a batch with an unsent order.

## Debug the host

1. Run `griddle telemetry trace ID` with a failed command's `traceId`.
   `--trace-id HEX32` groups several commands under one.
2. Use `griddle telemetry logs --level warning --since 4h` or the
   [telemetry queries](../../../docs/telemetry.md) when there is no trace ID.
3. For more, run `griddle telemetry level verbose` and repeat the action. When
   the host is down, the error names the `griddle-host --telemetry` command.
