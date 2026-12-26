# Telemetry

The host records OpenTelemetry logs, traces and metrics about itself in
`%LOCALAPPDATA%\Griddle\telemetry.sqlite3`, apart from the application
database. It is for debugging. Nothing is exported to another program.

No secret, account identifier or broker text is recorded, and a telemetry
failure changes nothing else: no request waits or fails because of it.

## Levels

| Level | Stored |
| --- | --- |
| `verbose` | Everything, including job steps, repeats and quick polls |
| `status` (default) | State changes, orders, warnings and errors |
| `warning` | Warnings and errors |
| `error` | Errors |

The level decides which logs are stored; `verbose` also stores every trace.
Set it for a run with `griddle-host --telemetry-level`, or for 1 to 240 minutes
(15 unless given) with `POST /v1/telemetry/level`, after which the run's own
returns.

## Events

| Event | Level |
| --- | --- |
| `host.started`, `host.stopping` | status |
| `host.start_failed`, `panic`, `job.panicked`, `storage.failed`, `storage.decode_failed` | error |
| `http.request.failed` | warning; error for status 500 |
| `broker.request.failed`, `broker.response.malformed`, `broker.budget_exhausted` | warning |
| `token.connected`, `token.removed`, `token.refreshed`, `sign_in.started` | status |
| `token.refresh_failed`, `sign_in.failed` | warning |
| `order.previewed`, `order.submitted`, `order.replayed`, `order.send_started`, `order.reconciled`, `order.status_changed` | status |
| `order.send_finished`, `order.cancel_finished` | status; warning if rejected; error if unknown |
| `order.recovered_unknown`, `order.cancel_recovered_unknown` | warning |
| `stream.connected`, `stream.disconnected` | status |
| `stream.fault`, `stream.command_rejected`, `stream.feed_stale` | warning |
| `job.step` | verbose; warning for a step that is an error |
| `job.failed`, `job.history_unsaved`, `storage.slow` | warning |

A panic is recorded with its file, line and thread, never its message.

## Traces

Spans cover each HTTP request (`GET /v1/health`), each Schwab request
(`POST /trader/v1/accounts/{account}/orders`), job runs (`job.run`),
`order.send`, `order.cancel`, `sign_in.callback` and `stream.connect`. A span
names a route or path template, never a path with its values or a query. A send
or cancellation whose outcome is unknown marks its span as an error.

A request joins the caller's `traceparent` only if it passed the Host, Origin
and bearer checks and is not the session exchange. The CLI sends one per
command and reports `traceId` with an error.

## Metrics

Delta points, exported every 60 s and when metrics are read.

| Name | Kind | Attributes |
| --- | --- | --- |
| `http.server.request.duration` | histogram, s | method, route, status, `error.type` |
| `http.client.request.duration` | histogram, s | method, `url.template`, status, `error.type` |
| `griddle.job.duration` | histogram, s | job, trigger, outcome |
| `griddle.events` | counter | `event.name`, severity |
| `griddle.telemetry.dropped`, `griddle.telemetry.suppressed` | counter | reason |

Metrics count spans and logs that volume control left out of storage.

## What may be recorded

[`record.rs`](../crates/host/src/telemetry/record.rs) lists every attribute and
its kind. Anything else is dropped and counted as `attribute`. In text, a word
that looks like a secret or an account is replaced with `[removed]`; that is a
safeguard, so a call site passes only fixed text, names, counts, error kinds
and local UUIDs. Only spans and events of `griddle_host` and `griddle_schwab`
are recorded, because a library's may carry what it sends. Symbols, prices and
quantities are not recorded: find an order in the application by its ID.

## Volume

- A trace of a `GET` or an analysis without a `traceparent`, of a telemetry
  route, or of a scheduled order read is dropped when its request or run
  succeeds within 2 s and it has no log.
- A warning or error with the same level, event, text and attributes as one
  stored less than 60 s ago is left out. State changes are always stored.
- A trace joined through a caller's `traceparent` keeps all its logs.
- `verbose` stores every trace and log.
- Records wait in a bounded queue for one writer. When it is full, or the
  database is locked, full (1 GiB) or unwritable, they are dropped and counted.
  A database that cannot be read is renamed `telemetry-corrupt.sqlite3` and a
  new one started.

## Retention

The `telemetryCleanup` [job](architecture.md#background-jobs) keeps logs and
spans for today and the 4 working days before it, and metric points back to
the same day last month. A host that is stopping ends a cleanup between
batches, and the next run finishes it. Working days are Monday to Friday in ET, holidays
included. Cutoffs are at 00:00 ET.

## Reading

Every route needs a bearer token. Reads default to the last hour and 100 rows,
at most 1,000, newest first. Times are Unix milliseconds, durations µs.

| Route | Query |
| --- | --- |
| `GET /v1/telemetry` | |
| `GET /v1/telemetry/logs` | `from`, `to`, `level`, `traceId`, `event`, `attribute=KEY=VALUE`, `before`, `limit` |
| `GET /v1/telemetry/traces` | `from`, `to`, `name`, `errorsOnly`, `minDurationMs`, `before`, `limit` |
| `GET /v1/telemetry/trace` | `traceId` |
| `GET /v1/telemetry/metrics` | `name`, `from`, `to`, `points`, `limit` |
| `POST /v1/telemetry/level` | body `{level, minutes}` |

`griddle telemetry` calls these. A `logs` read by `traceId` without `from` is
not limited to the last hour. A `metrics` read totals the whole window; with
`points`, `limit` bounds the points returned over all series, the newest kept,
and `truncated` says that some were left out.

When no host runs, `griddle-host --telemetry "logs?level=warning"` prints what
a route would answer and exits. Its argument is the route below
`/v1/telemetry`, without a leading slash, or `status`. It takes no instance
lock, opens no application database and starts no listener.
