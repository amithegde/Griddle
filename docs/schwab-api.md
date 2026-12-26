# Schwab API

Use `https://api.schwabapi.com` for OAuth and REST. Treat broker payloads as
untrusted input and keep authentication material and account data out of logs.

## OAuth

- The web app signs in through the [host](architecture.md#sign-in). To sign in
  outside it, store the app credentials with `schwab-tool store-app` before
  running
  `schwab-tool auth login --redirect-uri <registered-HTTPS-callback>`.
  Open the authorization URL it prints and paste the full redirect URL as one
  line on stdin. The tool prints the token JSON to stdout for pasting into the
  web app and writes it nowhere. Diagnostics read it from stdin.
- Authorize at `/v1/oauth/authorize` with URL-encoded `client_id` and
  `redirect_uri`, plus a random `state`. Send `redirect_uri` as the exact
  registered string. Decode the returned query `code` once. Validate the
  callback and correlate it with the pending authorization: a browser may add
  the root `/` to a callback registered without a path. Refuse a different
  `state`. It is unconfirmed that Schwab echoes it, so accept an address
  without one only when the user pastes it.
- POST form data to `/v1/oauth/token` with
  `Authorization: Basic base64(appKey:appSecret)`. Exchange with
  `grant_type=authorization_code&code=...&redirect_uri=...`. Refresh with
  `grant_type=refresh_token&refresh_token=...`. Allow gzip, deflate, and br.
- Parse `access_token`, `refresh_token`, `id_token`, `token_type`,
  `expires_in`, and `scope`. Require a nonempty access token on success.
  Keep the current refresh token if a refresh response omits it.
- The token JSON holds UTC `accessTokenIssued`, `refreshTokenIssued`, and a
  `tokenDictionary` with camelCase token fields. Read nullable or absent
  `idToken` and `expiresIn`. Follow the [host storage rules](architecture.md#schwab-token)
  for new and refreshed grants.
- Default access lifetime is 1,800 seconds. Refresh with less than 61 seconds
  left, or [ahead](architecture.md#schwab-token) when the user turns that on. A
  refresh grant lasts seven days and a new authorization renews it.
  Do not advance issuance on a refresh that returns the same token. Treat an
  invalid issuance time as expired and distinguish store failure from absence.
- Refresh needs the app key and secret: those entered by the user, else the
  stored ones. Without either, use the access token until it expires. Unreadable
  stored credentials count as absent.
- Serialize refresh per grant store. Reload the grant before refresh and adopt
  a newer issuance. On a definitive 401, reuse a fresh superseding access
  token or force refresh. Replay the buffered request once. Apply the order
  outcome rules to the replay.
- On token endpoint 408, 429, 5xx, or transport failure, keep the grant and
  clear the cached access token. Use up to three exponentially spaced attempts
  for 429 or 5xx. For other 4xx, match `invalid_grant` case-insensitively in
  the whole bounded response, including nested descriptions. Require new
  authorization on that match and stop using that grant. Other 4xx preserve
  the grant and throttle subsequent probes to one per five minutes. A refresh
  ahead keeps a working access token through any failure but `invalid_grant`,
  counts an unusable 2xx as such a refusal, and keeps a rotated refresh token.

## REST

Use bearer auth, invariant decimal formatting, lowercase booleans, CSV lists,
and omit absent parameters. Repeat `markets` parameters. Format instants as
UTC `yyyy-MM-ddTHH:mm:ss.fffZ`. Keep dates as ET market dates
(`yyyy-MM-dd`). Validate path IDs as ASCII alphanumeric and URL-encode query
symbols. Cap error reads at 16 KiB. Handle `message`, `errors`, `error`,
and `error_description` as variable shapes. Log only redacted errors and
safe metadata such as `Schwab-Client-CorrelID` and `Schwab-Resource-Version`.

Retry transient GET failures up to three times with exponential delay and
jitter. Bound each attempt, including reading its body, at 10 seconds.
Do not automatically retry trading mutations except the definitive 401
replay. Budget reads separately from trading capacity. Honor the app's
per-account mutation limit and reserve capacity for trading reads and
mutations. Bound queues and wait time. Space background chain requests by
at least one second and use `Retry-After` for a chain 429.

| Call | Endpoint and shape |
| --- | --- |
| Account IDs | `GET /trader/v1/accounts/accountNumbers` returns `[{accountNumber,hashValue}]`. Use `hashValue` in account paths. |
| Accounts | `GET /trader/v1/accounts` or `GET /trader/v1/accounts/{hash}`. Add `fields=positions` for positions under `securitiesAccount`. |
| Quotes | `GET /marketdata/v1/quotes?symbols=A,B&fields=...&indicative=false` or `GET /marketdata/v1/{encodedSymbol}/quotes`. |
| Expirations | Read `expirationList` from `GET /marketdata/v1/expirationchain?symbol=$SPX`. Preserve distinct roots and settlements sharing a date. Prefer `optionRoots` and `settlementType`, then `expirationType`, then `standard`. Cache by ET date and drop dates before today when serving. |
| Chain | `GET /marketdata/v1/chains` with underlying `symbol`, `includeUnderlyingQuote=true`, and inclusive `fromDate` and `toDate`. Use both dates equal for one expiry. Optionally set `contractType=CALL` or `PUT` and `strikeCount`. |
| Sessions | `GET /marketdata/v1/markets?markets=equity&markets=option&date=yyyy-MM-dd`. Read `equity.EQ`, `option.EQO`, and `option.IND`. |

Quote responses map symbols to entries with `realtime`, `quote`, and
`reference`. Match keys without case sensitivity. Use epoch-ms quote time,
falling back to trade time when omitted on indexes. For options read
multiplier and exercise type from `reference`, and parse an absent strike
from OSI. Preserve delayed and unknown realtime states.

Chains contain `callExpDateMap` and `putExpDateMap` of
`"yyyy-MM-dd:DTE" -> strike -> [contracts]`. Require one matching date key
per requested side. Validate contract side, strike, and written date against
the enclosing keys and request. Reject missing requested sides and mismatched
chains. Keep all validated entries until filtering by contract root.
Check any expiry datetime against its written date without zone conversion.
Use positive `underlyingPrice`, else positive underlying last, mark, or
valid midpoint in order. Divide option `volatility` by 100 for IV. Treat
`-999` Greeks and out-of-range delta as absent.

Use offset-bearing `sessionHours.regularMarket` to identify trading days.
Use an ET exchange holiday calendar to guard future dates. Cover New Year,
MLK, Presidents Day, Good Friday, Memorial Day, Juneteenth from 2022,
Independence Day, Labor Day, Thanksgiving, and Christmas. Observe Saturday
on Friday except New Year, and Sunday on Monday. Use product hours for early
closes. Equity option close is normally 16:00 ET and index option close
16:15 ET. Expiring SPXW closes at 16:00 ET on a regular trading day. On an
early-close day, use 13:00 ET for expiry-day settlement of all PM-settled
index roots, including SPXW, XSP, NDXP, RUTW, OEX, and NANOS. Use an earlier
close if the session ends before 13:00 ET.
Distinguish unavailable sessions from closed sessions.

## Symbols and settlement

OSI wire symbols use a six-character ASCII root padded on the right, six
`yyMMdd` digits, `C` or `P`, and eight decimal digits of strike times 1,000.
Example `SPXW  261231P06900000`. Round strike to three decimals with ties
away from zero, then check the representable range 0–99999.999. Parse from
the right and accept lengths 16–21 with valid date, right, and digits.
Validate and send the padded form. Resolve expiry on the ET market date.

| Underlying | Default chain root | AM roots | PM roots | Strike step |
| --- | --- | --- | --- | --- |
| `$SPX` | SPXW | SPX, SPXO | SPXW | 5 |
| `$XSP` | XSP | | XSP | 1 |
| `$NDX` | NDXP | NDX | NDXP | 5 |
| `$RUT` | RUTW | RUT | RUTW | 1 |
| `$VIX` | VIX | VIX, VIXW | | 1 |
| `$DJX` | DJX | DJX | | 1 |
| `$OEX` | OEX | | OEX | 1 |

Use the underlying for a chain request and the actual option root for a
contract. Preserve explicit AM versus PM selection. Prefer a chain symbol
only if its parsed root, date, right, and strike match the validated
contract. Use cash settlement for these indexes, European exercise except
American OEX, and a 0.05 default price tick. Equity and ETF conventions use
the ticker as root, physical PM settlement, American exercise, and a 0.01
default tick. Distinguish trading cutoff from settlement. AM SPX normally
stops trading on the prior business day.

## Orders

Use `/trader/v1/accounts/{hash}/orders` to list (GET) or place (POST).
Include `fromEnteredTime` and `toEnteredTime` in account lists with optional
`maxResults` and `status`. GET, PUT, or DELETE on `/orders/{id}` reads,
replaces with a full body, or cancels. Broker preview is
`POST /trader/v1/accounts/{hash}/previewOrder` when available. Griddle's
required preview and submit sequence is [local](architecture.md#order-submission).

Use `orderStrategyType=SINGLE`, `session=NORMAL`, and at most four legs.
Encode day orders as `duration=DAY` and good-till-canceled orders as
`duration=GOOD_TILL_CANCEL`. Encode `orderLegCollection` entries as positive
`quantity`, `instruction`, and `instrument{symbol,assetType}`. Options use
`OPTION` and `BUY_TO_OPEN`, `SELL_TO_OPEN`, `BUY_TO_CLOSE`, or
`SELL_TO_CLOSE`. Equity uses `EQUITY` and `BUY` or `SELL`. On a close,
reverse the side and use the closing instruction.

| Shape | Encoding |
| --- | --- |
| One leg | `orderType=LIMIT`, `complexOrderStrategyType=NONE` |
| Market | `orderType=MARKET`, `duration=DAY`, omit `price`. Use `NONE` for one leg and the package strategy for multiple legs. |
| Multi-leg | `NET_DEBIT`, `NET_CREDIT`, or `NET_ZERO` as appropriate. Use positive per-unit price for debit or credit, on the permitted tick. Direction is in the type. Reject all-sell debit and all-buy credit. |
| Equal opposite sides, same right | `VERTICAL` for same expiry and different strikes, `CALENDAR` for same strike and different expiries, `DIAGONAL` when both differ |
| Same-side put and call, same expiry | `STRADDLE` for same strike, `STRANGLE` for different strikes |
| Two opposite sides on the same right and expiry, with different strikes and unequal quantities | `BACK_RATIO` |
| Opposite-side put and call at one expiry, equal quantities and put strike below call strike | `COLLAR_SYNTHETIC` |
| Close one vertical and open another in the same direction | `VERTICAL_ROLL`, or `UNBALANCED_VERTICAL_ROLL` when the sizes differ |
| Two expiries with a put and a call at each | `DOUBLE_DIAGONAL` when the near pair shares a side and the far pair reverses it |
| One expiry with a put spread below a call spread | `IRON_CONDOR` or `UNBALANCED_IRON_CONDOR` when the package shape qualifies |
| One right across three or four strikes | `BUTTERFLY` or `CONDOR` for matching shapes, with the applicable `UNBALANCED_*` variant |
| Mixed roots or unmatched shape | `CUSTOM` |

Reduce quantities by their GCD for strategy ratios and per-unit price.
Preserve the original execution quantities on the wire. Check classification
against the full shape, sides, and ratios before selecting a named strategy.
Schwab's spread schema also includes `COVERED`, `COLLAR_WITH_STOCK` and
`MUTUAL_FUND_SWAP`. Griddle's builder handles option legs with Limit and Day
Market orders. The import preserves Schwab's order and spread type for option orders,
including order types placed outside Griddle.

### Leg instructions and order types

Each leg's instruction combines its buy or sell side with its opening or
closing effect. A roll can close existing legs and open replacements in
one ticket. Griddle records the order's role on the position link and sends
each leg's instruction to Schwab.

The order type sets price and trigger behavior. The Schwab schema includes
market, limit, stop, stop-limit, trailing stop, trailing stop-limit,
market-on-close, limit-on-close, exercise, cabinet, non-marketable, net debit,
net credit, and net zero. Composite OCO and trigger orders carry child strategies.
Griddle's builder submits single tickets and net-priced option packages.
Import can read the executable option children of a composite.

### Submission outcomes

Griddle persists the order claim before posting to the account's
`orders` resource and links the returned broker ID to the local order.

| Result | Classification |
| --- | --- |
| 2xx with expected order resource in `Location` and positive signed 64-bit ID | Accepted, pending read of order status |
| 2xx with absent or unusable ID, timeout, connection error, 408, 5xx | Unknown |
| Other definitive 4xx after authentication handling | Rejected |

Validate the account and terminal `/orders/{id}` path in `Location`. After a
send can reach the broker, caller cancellation must leave reconciliation
running or durably scheduled. Treat unclassified mutation outcomes as unknown.
A replacement has a new ID. Poll the original for a broker-confirmed terminal
state and keep both IDs. After a cancel acknowledgement, read the order up to
three times 250 ms apart. A fill raced with cancel must be reconciled.
Allow another cancel request for a nonterminal order after the previous
request completes or is recovered on restart. While the broker reports
`PENDING_CANCEL`, expose the cancellation as pending. Read the broker order
after a rejected cancel to detect a pending cancellation or a terminal state.
Persist the rejection before the read so a nonterminal order can be retried
while the read is in flight.

For an unknown send, list the account's orders from the start of the send
second minus 24 hours through scan time plus 24 hours, including child
strategies, with a 1,000-result cap. The extra time covers clock skew in
either direction.
Treat a truncated response as inconclusive. Match normalized
(symbol, instruction, quantity) multisets and compatible order fields and
send timing. Broker entered times have one-second precision. Any compatible
order from the lookback boundary onward blocks an absence conclusion, even
with a future or missing entered time. Exclude broker IDs already linked to
other intents. For adoption, consider matching orders from two minutes
before the send second onward, including future entered times. A compatible
order without an entered time can make adoption ambiguous. Adopt only a
unique exact match and bind the broker ID atomically. Older compatible
orders within the scan window block absence.
If the broker returns HTTP 400 for the future end time, retry with the
current time as the end. Use that response for adoption only. This fallback has
been tested with a loopback broker and remains unverified against the live API.
Conclude absence only after two complete scans at least five minutes apart,
the first at least five minutes after the attempt. Preserve unknown when
history or identity remains ambiguous.
Treat a backward clock step across either evidence timestamp as inconclusive
for absence. Expose bounded, redacted broker rejection text and status
descriptions where available.

| State class | Broker status |
| --- | --- |
| Terminal | `FILLED`, `CANCELED` (also `CANCELLED`), `REJECTED`, `EXPIRED`, `REPLACED` |
| Live | `WORKING`, `QUEUED`, `ACCEPTED`, `NEW`, `AWAITING_RELEASE_TIME` |
| Pending | `PENDING_ACTIVATION`, `PENDING_CANCEL`, `PENDING_REPLACE`, `AWAITING_PARENT_ORDER`, `AWAITING_CONDITION`, `AWAITING_STOP_CONDITION`, `AWAITING_MANUAL_REVIEW`, `AWAITING_UR_OUT` |
| Unknown | Preserve raw status. Treat as nonterminal for tracking. |

Parse timestamps with offsets including forms like `+0000`. Accept empty
status descriptions. Track fills on every status, including canceled and
expired orders. Join `orderActivityCollection[].executionLegs` by `legId`.
Use execution records with `executionType=FILL` and deduplicate stable IDs.
For a fully mapped package, net fill per unit is the absolute signed
sum of execution leg price times quantity divided by filled package units.
Treat incomplete leg or price data as unknown. The order-level `price`
is the limit. Reconcile `filledQuantity` and `remainingQuantity` separately
from the status.

## Streamer

- Fetch `GET /trader/v1/userPreference` and read `streamerInfo[0]`. Require
  `wss` for `streamerSocketUrl`. Read `schwabClientCustomerId`,
  `schwabClientCorrelId`, `schwabClientChannel`, and `schwabClientFunctionId`.
  Cache for one hour, throttle failed fetches for five minutes, and force a
  refresh on code 20.
- Use a single connection owner per user. Connect only with desired symbols.
  Send LOGOUT before graceful close or receive cancellation. Send fresh
  credentials on each LOGIN and wait for the matching response.
- Use `{"requests":[...]}` frames. A request has `service`, `command`, string
  `requestid`, `SchwabClientCustomerId`, `SchwabClientCorrelId`, and
  `parameters`. For `ADMIN/LOGIN`, send raw `Authorization` plus
  `SchwabClientChannel` and `SchwabClientFunctionId` in parameters. Use empty
  parameters for LOGOUT. Never log a LOGIN frame.
- Serialize commands. Match responses by request ID, service, and command.
  Use 15-second connect and login deadlines and 10 seconds per data command.
  Send priority keys first, up to 100 per command. `SUBS` replaces the
  service subscription. Use `ADD` for additional keys and `UNSUBS` for
  removals. Send CSV `keys` and `fields`, with keys only for UNSUBS.
- Decode `response`, `notify`, and `data` arrays item by item. Responses use
  `content.code` and `content.msg`. Notifications can carry a heartbeat or
  response-like code. Accept numeric strings for codes and timestamps.
  Reassemble fragments with a 10 MB message limit.
- Reconnect on unanswered subscription commands or failed unsubscribe.
  Invalidate cached quotes across sessions and resubscribe from desired keys.
  Use backoff from 2 to 120 seconds with 25% jitter, five minutes on 12 or 30,
  and a 15-minute breaker after eight failures. Reset after 60 seconds of
  logged-in delivery. Do not contend for a connection slot.
- Use WebSocket ping/pong deadlines of 20/30 seconds and a 15-minute no-frame
  ceiling. Application heartbeats can be about ten minutes apart. During
  market hours, mark a feed's quotes old after 60 seconds without quotes, but
  keep their merged fields and `delayed`: change frames repeat neither. Track
  equity, equity option, and index option freshness separately.

| Response codes | Handling |
| --- | --- |
| 0, 26–29 | Success |
| 3 | Login denied. Refresh and back off. |
| 9, 11, 21, 25 | Record redacted failure. Service unavailable (11) does not consume per-key attempts. |
| 12, 30 | Server closed or stopped streaming. Use long backoff. |
| 19 | Symbol limit. Drop optional keys before retrying required keys. Wait for removals when capacity is full. |
| 20 | Reconnect with fresh streamer info. |
| 22, 24 | Subscription failed. Retry up to three times per key. |
| 23 | Unsubscribe failed. Reconnect. |

Merge change frames per symbol and per field. Missing or null fields keep
their last value. Preserve the last snapshot's `delayed`; unknown is
unusable for realtime. Serve stream quotes only when from the connected
session, realtime, at most 30 seconds old, and `0 <= bid <= ask` with
`ask > 0`. Use REST otherwise. Normalize matched keys by trimming, collapsing
whitespace, and uppercasing. Send padded OSI for options. Use
`LEVELONE_OPTIONS` for OSI keys and `LEVELONE_EQUITIES` for other keys.
Use REST for index underlyings until their stream behavior is validated.

| Field | Equities | Options |
| --- | --- | --- |
| Symbol | 0 | 0 |
| Bid, ask, last | 1, 2, 3 | 2, 3, 4 |
| Bid and ask size | 4, 5 | 16, 17 |
| High, low, close | 10, 11, 12 | 5, 6, 7 |
| Volume, open interest | 8, — | 8, 9 |
| IV percent, theoretical value, underlying price | — | 10, 34, 35 |
| Delta, gamma, theta, vega, rho | — | 28, 29, 30, 31, 32 |
| Security status, mark | 32, 33 | 33, 37 |
| Quote and trade time (epoch ms) | 34, 35 | 38, 39 |
| Multiplier, strike, days to expiry | — | 13, 20, 27 |
| Settlement, root, exercise type | — | 43, 49, 55 |
| Indicative ask and bid (index options) | — | 52, 53 |

Order tracking uses REST. If enabled after validation, `ACCT_ACTIVITY` with
fields `0,1,2,3` is a refetch signal. Keep sequence order and deduplicate
`seq`. Do not conflate activity events or use them as authoritative fills.
Validate streamer preferences, index ticks, mixed-root monthly chains, and
subscription capacity with read-only live probes before relying on them.
