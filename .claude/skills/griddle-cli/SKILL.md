---
name: griddle-cli
description: Drive the local Griddle host from a coding agent using the griddle CLI.
---

# Griddle CLI

Run `griddle --help` or `cargo run -p griddle-cli -- --help`. Commands use
the bearer file at `%LOCALAPPDATA%\Griddle\api-token` and
`127.0.0.1:17345` by default. Pass `--host IP:PORT` for a different numeric
loopback address. Keep the token out of commands and logs.

Start a host with `.\run.cmd --no-open`, which is dry run. It starts
disconnected: market and account commands fail until the user connects Schwab
in the web app, by signing in or pasting a token. Never handle the token or the
app credentials yourself.

- `griddle health` shows host authentication, stream, and live-order mode.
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

1. Preview with `griddle order preview --ticket FILE` or `--ticket -`.
   Supply an API `OrderTicket` with `symbol`, `legs`, `quantity`,
   `limit` (`effect`, `price`), and `timeInForce`. For flag input pass
   `--symbol SYMBOL --leg 'buyToOpen,1,OSI' --limit-effect debit --limit-price 10000`.
   Repeat `--leg 'INSTRUCTION,QUANTITY,OSI'` for each leg. Instructions are
   `buyToOpen`, `sellToOpen`, `buyToClose`, and `sellToClose`. Quote padded
   OSI symbols to preserve spaces, or pass compact symbols. Flag input
   defaults to `--quantity 1 --time-in-force day`. Price inputs and outputs
   use 1/10,000 of a point. Specify the limit per GCD-reduced unit. Fields
   ending in `Cents` use cents.
2. Inspect the returned ticket, expiry, costs, and `liveOrders`. Never submit
   on a live host without the user's authorization.
3. Submit with `griddle order submit --preview-id ID --idempotency-key KEY`.
   Save the key before submitting. If omitted, the CLI generates one and
   echoes it as `idempotencyKey` in the result or error. On an unknown outcome,
   check open orders and history before retrying with the same preview ID
   and key.

Success prints one JSON line with times in UTC Unix ms; `--format table` prints
list commands as TSV in ET, blank where a value is missing. Use JSON for full
metadata, including unavailable quote symbols. An error is one JSON line on
stderr with `code`, `message`, and usually `traceId`.

| Exit | Meaning |
| --- | --- |
| 0 | Success |
| 2 | Invalid arguments or ticket input |
| 3 | Missing or invalid local configuration |
| 4 | HTTP transport failure |
| 5 | Host returned an API error |
| 6 | Unexpected host response or unavailable chain filter |
| 7 | Unknown submission or cancellation outcome |
| 8 | Could not write stdout |
| 9 | Order submission or cancellation rejected |

## Debug the host

1. Run `griddle telemetry trace ID` with a failed command's `traceId`.
   `--trace-id HEX32` groups several commands under one.
2. Otherwise run `griddle telemetry logs --level warning --since 4h`, or
   `traces --errors`, `metrics`, or `logs --attribute griddle.order.id=ID`;
   see [telemetry](../../../docs/telemetry.md).
3. For more, run `griddle telemetry level verbose` and repeat the action. When
   the host is down, the error names the `griddle-host --telemetry` command.
