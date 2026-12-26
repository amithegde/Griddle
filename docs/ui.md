# UI spec (v1)

Options-trading web app (`web/`), served by `griddle-host`. Values are CSS px. How to build pages from the shared components is in the [ux-design skill](../.claude/skills/ux-design/SKILL.md).

## 1. Window and layout

A collapsible navigation at the left, and beside it a page: a fixed header over content that scrolls vertically. Designed for 1440×900 and usable down to 820 wide. Panels are square cards 4px apart and from the page's edges.

```
┌───────────────┬──────────────────────────────────────────────────────────────────────────────┐
│ Griddle   [◧] │ Builder [SPX] [Load] 6,012.30 +8.10 (Live) [+ Add] [Builder|Chain]            │ 44
│               │┌───────────────────────────────────────────────────┐┌──────────────────────┐ ▲
│ ▤ Positions   ││ Expirations 7d, 14d                               ││ Legs 4       [Clear] │ █
│ ⨯ Builder     ││ ███ Mar ███ ████████ Apr ████████                 ││ + 1 5950P     12.40  │ █
│ ▥ Analytics   ││ 10 11 12 13 [14] 17 18 19 20 [21] 24 25 26ᴬ       ││     4/21   Δ · IV    │ █
│ ◷ Jobs        ││ Strikes      (5950P)     SPX      (6075C)         │└──────────────────────┘ │
│ ⚙ Settings    ││ ·5925···5950···5975···6000···6025···6050···6075·  │┌──────────────────────┐ │
│               │└───────────────────────────────────────────────────┘│ Order        [Paper] │ │
│               │┌───────────────────────────────────────────────────┐│ Quantity        [ 1 ]│ │
│               ││           [P/L $|P/L %|Value|Risk] [Graph|Table]   ││ Limit  [Debit][5.90] │ │
│               ││ graph or table                                    ││ Bid / Mid / Ask      │ │
│               ││                                                   ││ Time in force  [Day] │ │
│               ││                                                   ││ Cost           $590  │ │
│               ││ Date ━━━●     Range ●━━━     Average IV ━●━━      ││                      │ │
│               │└───────────────────────────────────────────────────┘│                      │ │
│ ●○○○○○○       │┌ Net debit  Max loss  Max profit  Chance  Breakev. ┐│                      │ │
│ ● Schwab      │└ Delta  Theta  Gamma  Vega  Rho ───────────────────┘│ [   Review order   ] │ │
│   Sign-in 3d  │┌ Implied volatility ─────┐┌ Open interest ─────────┐└──────────────────────┘ ▼
└───────────────┴──────────────────────────────────────────────────────────────────────────────┘
```

On the Builder page the legs and ticket column is 320 wide and stays in view while the rest scrolls. The first screen holds, from the top, the expirations and strikes, the payoff, and the figures. The payoff takes the height the others leave, at least 620 in all. The [chain charts](#chain-charts) follow below with their titles in view, or stand beside the payoff when the page is at least 1504 wide. Below 896 the columns stack, the ticket before the charts.

## 2. Components

### Navigation
- `Griddle` with its mark opens the default page. The navigation lists `Positions`, `Orders`, `Builder`, `Analytics`, `Jobs` and `Settings`. The current page is marked. Theme and Schwab controls sit at the bottom.
- The button at the top or `Ctrl+B` collapses it from 216 to 56: the mark and icons, with tooltips. The browser remembers the choice; until then it starts collapsed below a 1280 window.
- The URL fragment (`#/positions`, `#/orders`, `#/builder`, `#/analytics`, `#/jobs`, `#/settings`) names the page, so reload and Back work. Any other fragment opens the default page, `Positions` until [Settings](#settings) names another.
- [Positions](#positions), [Orders](#orders) and [Analytics](#analytics) read the ledger. `Builder` in the navigation always opens a new trade; a position's own builder is at `#/builder?positionId=<id>`.
- Switching pages keeps the builder's state, strike scroll and ticket. The new trade and each position keep a draft of their own. The strategy dialog closes on leaving `Builder`. The not-connected banner, notices and confirmations show on every page.
- Theme switch: a swatch per [theme](#3-themes), applied on click; collapsed, a menu.
- Schwab button: opens the Schwab tab in Settings. A light says the state, pulsing green while access works, amber, red, or gray when unknown, with the text below beside it, or as its tooltip when collapsed.

| State | Text |
|---|---|
| Host can refresh | `Sign-in 3d 2h` |
| Access token only | `Token 24:10`, `warn` near expiry |
| Access down, 7-day sign-in left, no app credentials | `Access token expired · sign-in 3d 0h · add app key and secret to renew` |
| Renewal refused with app credentials | `Renewal refused · check app key and secret` |
| Over | `Sign-in expired` or `Access token expired` |
| Other | `Not connected`, or `Token –` while the status is unknown |

A working token is `pos`; `Not connected` and every failed state are `neg`. It is `warn` near expiry and after a renewal that got no answer or was refused while access still works.

### Positions
- Tabs: `Active` and `Closed`, with counts. Beside them a search by name or symbol, `Expand all`, `Create position` for an empty one, and `New trade`.
- Filters: when it opened (closed, on `Closed`), whether it opened on the day of its nearest expiration (`0DTE`) or earlier (`Multi-day`), and trade mode. Sort by newest, nearest expiration or highest profit.
- A row gives the symbol, name, state, mode, working orders, an unsent `Draft order`, the opening strategy and units, and in columns: days to expiration, entry debit or credit with the risk at entry, value, delta with theta, and profit or loss with its percent of the entry. A closed one shows days held, exit and realized result. Marks that are not live say so.
- Expanded position details sit within an inset panel beneath the position header. Positions in the Closed tab, including expired and unfilled positions, keep their order history, payoff, prices and strategy visible as read-only.
- `Build order` opens the position in Builder. `+ Order` opens the same draft in a modal with the option chain for custom orders and adjustments. `Closing` fills in the held legs. The existing `Close all` shortcut still opens those closing orders in Builder. The modal uses the regular Review and Submit steps.
- For a Live position that closes in one order, `Profit target` fills in the closing legs and lets you enter the target as a closing limit per spread. `Stop loss` fills in a single held option for a broker stop with an explicit trigger price. Choose a single closing leg in the custom ticket to place a stop on that option within a larger position.
- An open row has the position ID with a copy button, and the tabs `Orders`, `Payoff`, `Prices` and `Settings` (strategy, order counts, risk at entry). `Orders` lists what is held, then the orders, working ones first. `Close legs` closes what is still held of one order.
- `Payoff` draws `Position now`, `As opened` (all opening and adjustment orders) and `Closing orders`, each apart: opening and closing orders in one chart would cancel into a flat line.
- Orders without a position are in a card below, to drop on a position or `Assign…`.
- `#/positions?positionId=<id>` shows one position, open.

### Orders
- Tabs for all, working, filled and unassigned orders, with a symbol search and a mode filter. Working orders come first.
- A row gives the role, strategy, status and mode, the terms (type, limit, Day or GTC), fill progress, time, a link to its position, the price per unit, and the total paid or received. It expands to a table of legs and the order's IDs and times. `~` marks a leg price taken from the quote at the order, where fills give none.
- `Cancel order` asks first, on orders the host can cancel. A pending cancel stays visible while Schwab settles it. `Assign…` links an unassigned order to a position. `Import orders` reads a range of ET dates from Schwab.

### Analytics
- A list of positions, those holding contracts first, with their profit or loss. Beside it the selected position's payoffs and its captured contract marks. Missing samples break the line.

### Position builder
- At `#/builder?positionId=<id>` the header names the position and its mode in place of the symbol input, and `New trade` leaves for the builder without a position. Symbol, mode and strategy are the position's. A reload keeps the position.
- `Position orders` groups its orders, each with its role, strategy, amount and legs: the fill, the price now, and a button that closes that leg alone. `Close` adds the closing legs of what is still held of the order. `Roll` closes them and opens the same strikes at the active expiration when that is later, else at the next one listed of the same option series. Pressing either twice adds nothing more, and a roll to another date takes the place of the first. The legs join the current new order, or start another when it has no room. `Cancel` cancels a working order.
- `New order` holds the legs added since, for the position's next order or [several](#legs-panel). A leg that trades against a held contract becomes a closing leg.
- Dashed chips on the strike line are contracts the position holds.
- A row above the payoff chooses what it shows: `Position now`, `With new order` (the default once the order leaves any contract), `New order only`, `As opened` or `Closing orders`. Several new orders count together. Only those that apply are listed. Figures, chart and table follow the choice.
- Sending the order clears its legs and adds it to the position. A refused one stays a draft.

### Page header
- The title and controls scope the page. The builder ticket and review show their chosen trade mode.
- While the connected token gives no access, a solid red button opens the Schwab tab. It reads `Access token expired`, `Access token rejected`, `Renewal refused` or `Sign-in expired`. An expired access token the host can still renew does not show it.
- Builder: symbol input. Enter or `Load` loads the chain. If unsent legs exist, confirm before switching symbol; legs never carry across symbols.
- An index has one name everywhere, e.g. `SPX` for `$SPX` and `SPXW`; requests and orders keep the exact symbols. The review shows a leg's exact symbol as its tooltip. AM settlement is marked `AM`.
- Spot, change abs + %, colored by its sign, feed badge: `Live quotes` / `Delayed` / `Stale` / `Offline`. Its tooltip has the last quote time (ET), or why the host is offline.
- `+ Add strategy` opens the [strategy dialog](#add-a-strategy).
- `Builder | Chain` switches between the payoff with the strikes and the [chain](#chain-view-builder--chain).

### Schwab connection
- The Schwab tab puts the default account first, then connection status, sign-in, and token transfer side by side. Account labels show only the last four digits. Griddle uses the first linked account from Schwab until the user picks a default. The host saves the choice and shows the destination account in each Live order review.
- The default applies to new Live orders and positions without a strategy account override, brokerage holdings, and Schwab order imports. Existing Live positions and orders keep their account. A change to the applicable account setting requires a new review for an unsubmitted Live order using it.
- When app credentials are saved, the dialog shows their saved status and `Connect with Schwab` can reuse them. `Change app credentials` opens App key and App secret. `Remember this connection (encrypted)` saves the grant and app credentials after Schwab accepts them, so the host can restore the connection and refresh it after a restart. It starts checked for a saved connection. `Forget saved credentials` removes the encrypted grant and app credentials.
- `Refresh the access token automatically` (off by default) is the host's setting and applies on change. When on and the connected token cannot be refreshed, it says what is missing.
- Callback URL, default `https://127.0.0.1:8182`, with a note to register it exactly and to expect a certificate warning. The browser remembers an edited one.
- `Connect with Schwab` opens Schwab's page in a small popup window centred on the monitor, which the callback page closes once connected. While pending: a waiting note, a link to Schwab's page in case no window opened, and a field for the redirected address with `Finish sign-in`. The tab and navigation update by themselves.
- `Import token`: a paste box for the token JSON. `Export token`, while connected: `Copy token` puts the same JSON on the clipboard, says `Copied`, and warns what it gives access to. The token is requested on that click and never shown.
- When the access token is down and the sign-in is still valid, the tab shows what happened and how long the sign-in remains. Use `Renew` with the entered app key and secret. If the app credentials are saved, open `Change app credentials` to reach `Renew`. `Renew` is also available while access works if the host lacks app credentials.
- Secret fields are masked, have no autocomplete, and are cleared on submit. No secret is kept in the page or browser storage.
- Status: access token issued and expiry, refresh grant issued and expiry (7 days), automatic refresh (the interval set on [Jobs](#jobs), e.g. `Every 25 minutes`, when the setting is on, `Only when a request needs it` when off; without app credentials, "Validity ends at access expiry"), last refresh result. Expiries, automatic refresh and the last result are `pos` when they work and `neg` when they do not. App credentials held only for this run are noted as reusable.
- `Invalidate token` asks first and says Schwab accepts the token until it expires.
- While disconnected, a banner tells the user to sign in or import a token, with a `Connect` button.

### Add a strategy
- Left: strategies by category, each with its outlook (`Bullish`, `Bearish`, `Neutral`, `Volatile`: gains from a large move). Typed words match the name, category and outlook; the dropdown beside the search shows `All` or one outlook.
- Categories: single options, vertical spreads, calendars & diagonals, iron condors & condors, butterflies, straddles & strangles, ratios & ladders, synthetics & combinations. Only strategies of one to four option legs.
- Right: description, inputs, the resulting legs, then the host's net cost, max loss, max profit, chance of profit, breakevens and payoff for one unit, read again every 3 s.
- Expiration starts at the active one. Strategies with two dates also take a later one, by default the first at least two weeks on in the same series.
- Center price starts at spot and does not follow it. Strikes are the listed ones nearest the center plus whole multiples of the strike width, by default about 0.35% of the center in whole strike steps. A strike shared by legs is one they all list. When two strikes would coincide the dialog says so and adds nothing.
- Delta matches the nearest reported magnitude for a near-expiration leg. Enter delta points from 0 to 100, so 30 targets a call delta of 0.30 or a put delta of −0.30. Choose the reference leg when there are several in the near expiration. The other legs keep the strategy's strike offsets and width. The dialog reads a fresh chain when entering Delta mode or changing the near expiration, shows the time it read the chain, and holds that snapshot until `Refresh deltas` is pressed. If there are no usable deltas, use center price or choose another expiration.
- The leg preview labels each contract with a Call or Put pill.
- `Add to builder`, or with legs present `Replace current legs`, `Add to current legs` and `Add as order 2`. Adding to the current legs joins a leg with the same contract and side, and is disabled past four legs or when one of them has the other side of a contract. The last makes the strategy an [order of its own](#legs-panel). A warning says why a choice is disabled. Replacing resets the quantity, limit and what-if sliders. Each makes the near date the active expiry.

### Expirations
- Expirations and their day counts are read again when the ET date changes.
- The title is followed by the days to the legs' expiries, else the active one.
- A bar per month (`Dec`, `Jan '27`) over its day numbers. Suffix `AM` for AM-settled expiries; AM and PM on one date are separate.
- No scrollbar: drag or turn the wheel to scroll; an end with more beyond it fades. At its end the wheel scrolls the page, as on the strike line.
- Click: a selected leg moves to that date, otherwise it becomes the active expiry. Every expiry used by a leg is filled with its expiry color; the active one has an accent ring.
- Hovering a date shows the weekday. A leg menu's `Change expiration` expands the scrollable strip in that menu and selects the leg's current date. Choosing a date closes the menu.

### Strikes
- A number line in a linear price scale: the usual strike step near spot is 12px. A tick per listed strike of the active expiry, taller and labelled at round strikes at least 56px apart. Ends fade.
- Spot is a glowing line in the feed's color. A pill on it gives the symbol and price beside a light that pulses while quotes are live: above the line, or below it when a leg is in the way. With legs on both sides it steps aside to the nearest free place, joined to the line, and is left out only when there is none.
- Drag, wheel, trackpad or `←`/`→` pan, within the listed strikes. It opens centered on spot once per symbol and then keeps its place.
- The strike under the pointer is marked. Clicking it (less than 4px of movement) opens the add menu: header `7450 · Dec 31`, then Buy Call, Sell Call, Buy Put, Sell Put, `Call` and `Put` as pills in the leg chips' colors, with that contract's bid and ask. Unlisted contracts are disabled. A choice adds one contract at the active expiry.
- Leg chip `5975P`: a pill pointing at its strike, long above the line and short below, call green and put red, with an expiry badge `4/14` in the expiry color and the quantity when not 1 (`2x 5975P`). Chips that would overlap, dates included, are offset. What the position holds is outlined in dashes and makes way for the legs. Excluded legs are dimmed. `!` + tooltip when bid is 0 or the quote is stale. A chip out of view is pinned small at that edge, clear of the others; clicking it scrolls there and leaves the focus on the line.
- Drag a chip: snaps to strikes listed for the leg's own expiry, skipping a contract another leg holds on that side; stats and chart follow. It passes over the other legs, which keep their places until it is let go. A selection on another leg moves to the dragged one. Click opens the leg menu and selects the leg. The line shows the legs of every order, and opening or dragging one makes its order the current one.

### Leg menu
- Header `SPX 7405P 12/31/26`. Quantity stepper (fewer/more contracts, side kept, minimum 1) beside the mid or mark.
- Bid, Ask, Volume, OI, IV, Delta, Theta, Gamma, Vega, Rho from the leg's quote, per contract, the greeks signed for the side held.
- `Switch to Call/Put` (same strike and expiry; disabled when unlisted), `Switch to Buy/Sell`, open/close instruction, `Change expiration`, `Exclude`/`Include`, `Move to order 2` or `Move to a new order` with the contracts it has, `Remove`. The menu stays open for quantity changes and quote updates.

Both menus open below their anchor, or above it, inside the window. Arrows, `Home`, `End` move; `Enter` chooses; `Esc` closes and returns focus. They close on an outside press, when their anchor scrolls, when the builder locks and when the leg is gone.

### Chain view (`Builder | Chain`)
- Replaces the strikes and payoff; expirations and figures stay.
- Columns: calls `OI Delta IV Bid Ask` │ `Strike` │ puts `Bid Ask IV Delta OI`. It scrolls in its own panel. Offscreen rows are not laid out; 24px rows, opens centered on spot, spot drawn as a divider row, ITM side tinted.
- Click Ask adds a long leg; click Bid adds a short leg. Clicking the same quote again increments qty.

### Chain charts
- For the active expiry, over the payoff's price range (±5% until it has one), with spot marked. The range slider changes them too.
- `Implied volatility by strike`: puts below spot and calls from spot up, so only options out of the money.
- `Open interest by strike`: calls rise from zero, puts hang below it.
- The readout names the strike and each side's value. When the feed reports none, the panel says so.

### Legs panel
- Row: side/qty, strike+type and mark over expiry, delta (signed for the side held) and IV, then include/exclude and remove. Click qty to edit, side sign toggles buy/sell.
- An excluded leg stays, dimmed, and is left out of the analysis, ticket and review.
- An order holds four legs, Schwab's limit. A fifth starts the next order, as does `+ Order`. Up to eight orders make one trade: they are charted, reviewed and sent together, and share a position.
- With several, the legs are grouped by order under its number, quantity, limit and time in force. New legs join the current order, whose rows are open to changes and whose terms are in the ticket. Clicking another makes it current. Removing an order's last leg removes the order, and an empty one goes when another is chosen.
- A change that would give two legs of an order one contract and side is refused, as is one that has two orders trade a contract unless both open the same side. `Clear` removes all orders.

### Figures
- `Net debit`/`Net credit` (label follows sign), `Max loss`, `Max profit`, `Chance of profit`, `Breakevens at expiry`, over a smaller line with Delta, Theta, Gamma, Vega and Rho.
- `Above a` or `Below a` for one breakeven, `Between a - b` or `Outside a - b` for two, by where the shown curve gains; otherwise they are listed.
- Unbounded values read `Unlimited` in `neg`/`pos`.
- Legs with different expiries: values are model estimates at the earliest expiry; prefix `≈` and tooltip "Modeled at the front expiry".
- No legs or missing quote: `–`. Never show 0 for unknown.
- Stats, chart and table keep the last analysis, stats dimmed, while the next loads. The ticket uses only a current one.

### Payoff graph
- X = underlying price, Y = the measure. Round 1/2/5 ticks. Line and gradient fill `pos` above zero P/L, `neg` below, blending at zero.
- Three curves: solid at the selected date, dashed three quarters of the way from there to expiry, dotted at expiration. The fill and the breakeven lines belong to the solid one, so they move with the date and can differ from `Breakevens at expiry`. A legend in the plot's emptier top corner dates each curve. At the right end of the date slider only the expiration shows.
- Strong zero line, faint grid, dashed spot line, breakeven lines with value labels above the plot.
- Hover, or arrow keys when focused: vertical line, dot on the solid curve, and each curve's value, the price and % from spot beside it. No pan/zoom; the range slider controls X.
- Empty state: "Add a strategy, or a leg from the strike line or the chain."

### Payoff table
- Heat map: month and day headers over ET times, rows of price and % from spot, dashed line under the current-spot row. Cells `pos`/`neg`, stronger the larger the P/L.
- Fills the height: the largest odd number of rows from 5 to 41 at 17px or more, and 2 to 16 columns at 68px or more. Requested from the host only while shown.

### Sliders and modes
- Above the payoff, its measure and `Graph | Table`. Below it, the sliders in one row; the date only with the graph.
- Date: now (left end, the default) → earliest leg expiry (right end), with the date shown, how far off it is, and `4d remaining` or `At expiration`. With legs that expire later the chart says `First expiration`. `Last quotes` replaces `Now` when the prices are from a closed market. Stuck at the right end when no earlier date can be modeled.
- Range: ±0.5% to ±20% around spot. Fitted by the host unless moved; the target button fits again.
- Average implied volatility: multiplier ×0.1–×3 on each leg's IV, detent at ×1.
- What-if only: never changes ticket price or order data, nor ends a review.
- Keyboard: arrows step, Home/End jump, double-click resets.
- Measures: `Profit / Loss $ | Profit / Loss % | Contract Value | % of Max Risk`. % is of the net debit or credit, Contract Value adds it to the P/L, % of Max Risk is of the maximum loss. A measure without a usable divisor is disabled and says why. Colors follow the P/L sign.

### Order ticket (review → submit)

| State | UI | Next |
|---|---|---|
| Editing | Quantity, `Limit` or `Market`, price direction, clickable Bid/Mid/Ask for limits, `Day` or `GTC` for limits, and the net debit or credit. `Review order` shows why it is disabled. | Review |
| Review | Read-only host ticket with reduced leg quantities, order type, limit or market estimate per reduced spread, time in force, net cost, risk, and warnings. Buttons `Back` and `Submit order`. | Submitting / Editing |
| Submitting | "Submitting order…"; builder locked; closing the tab warns | Result |
| Accepted | Order ID and status, `Cancel order` while the host allows it, and `New order`, which asks first while the order is open. The Orders page can manage working orders after leaving the Builder. | Editing |
| Rejected | Broker message verbatim, `New order` | Editing |
| Unknown (timeout/disconnect) | "Status unknown. Check your orders at Schwab before resubmitting." Never auto-retry | Editing after reconciliation |

Several orders go through the same states as one trade:

- The ticket edits the current order, `Order 2 of 3`. Mode and strategy are the trade's. The net and `Review 3 orders` count every order with an included leg, and a reason names the order it is about.
- The review gives the trade's net, risk and warnings, then each order's own. A Live one says that the orders are sent one after another, fill on their own, and are held back once one is not accepted.
- The result lists each order's status, or why it was not sent, with `Cancel order` where the host allows it and `Open position`. Orders that were refused or not sent stay in the position's draft with their terms; the others leave it, and one that Schwab refuses later comes back. While an outcome is unresolved nothing leaves the draft and no other order can be started.

Rules:
- The limit defaults to dollars per reduced spread when all legs have a common multiplier. `Points` switches to the broker premium without changing the price. For a 100 multiplier, $955 is 9.55 points. Quantity scales the total cost separately.
- The host prices the actual buy and sell legs. An untouched limit follows the midpoint. Typing a price keeps its amount while `Auto` follows the host's direction. Selecting a direction or a Bid/Mid/Ask preset sets an explicit direction. A mixed-side spread with an unknown midpoint needs an explicit direction before review.
- With old quotes, as while the market is closed, Bid/Mid/Ask are of those quotes and the limit starts empty: choose or type one to review. The review warns that the quotes are old.
- Market orders use `Day`. Review shows a natural-price estimate from bid and ask quotes on every leg. When an option quote is stale, the review shows a warning and disables submission for the order or batch. Review again with live quotes to submit. Paper fills use the live estimate from review. Schwab determines the live fill price.
- `New order` and removing all legs return the ticket to `Limit`.
- Leaving Review: any leg/qty/price change, symbol switch, the host's review deadline, an order-mode or token change, or quotes that go old while the limit follows them. Say why.
- One idempotency key per reviewed preview. A submission is marked in `localStorage` before it is sent; after a reload an unresolved one opens in Unknown.
- Each reviewed leg starts with a pill: `BTO` or `BTC` in `pos`, `STO` or `STC` in `neg`, with the full wording as its tooltip.
- The ticket puts mode, quantity, pricing, and time in force first. `Track as` groups the position, role, and strategy fields; in a position only the role remains. Choosing a position moves the legs to its builder, and asks first when that would replace a draft there. The net debit or credit and `Review order` stay pinned at the bottom.
- `Submit order` sits away from where `Review order` was (no double-click-through), is not focused by default, and has no single-key shortcut.
- Primary button: accent. Do not color it by buy/sell for multi-leg orders.

### Jobs
- Job cards stay beside the selected job's history when the content area has room. Each card shows the state, schedule, last result, next run (ET), job ID, and its controls. The automatic refresh setting on the Schwab tab also pauses and resumes `Token refresh`. A waiting job shows what it needs and disables `Run now`.
- `Edit schedule` opens in the card: the interval, in seconds for `Order tracking`, minutes for `Token refresh` and hours for `Telemetry cleanup`, with the host's range. A refusal shows the host's message and keeps what was typed.
- `Position price capture` has a fixed three-minute interval. It waits for a Schwab connection and regular option market hours. Use History to see each capture's outcome and steps.
- Pausing `Order tracking` asks first: order status and fills, and reconciliation of sends with unknown outcome, then update only when something lists orders.
- Right: the selected job's history, newest first, scrolling with the page. An entry shows `Succeeded`, `Failed` or `Skipped` in words, start time, count and latest time when runs were collapsed, summary, trigger (`Scheduled`, `Manual` or `On demand`, the last being an order read made outside the job that failed or was the first to succeed after a failure) and duration. It expands to timestamped steps; errors start `Error:`.
- Read again every 3 s while the page is open. A failed read says that what is shown may be old.

### Settings
- `General` (`#/settings/general`, also `#/settings`): the default page and the theme, from a small preview of each, apply on selection.
- `Schwab` (`#/settings/schwab`): linked accounts and Schwab connection controls.
- `Secrets` (`#/settings/secrets`): add, replace, and remove API keys for OpenAI, Anthropic, xAI, Jev, and Alpha Vantage. The page shows each key's local storage status and masks text while it is entered.
- `Strategies` (`#/settings/strategies`): create or rename strategy labels, see position usage, and map each strategy to a linked Schwab account or the default. Old `#/strategies` bookmarks open this tab.
- `Default page`: `Positions`, `Orders`, `Builder`, `Strategies` (in Settings), `Analytics` or `Jobs`. It opens when Griddle starts without a page in its address, and from `Griddle` in the navigation. A reload keeps the current page and tab.

### Feedback
- Toast at the top right under the header for cancel results and refused actions, until dismissed. Color and icon say which: `pos` done, `info` under way, `warn` refused here or uncertain, `neg` failed or rejected.
- Disconnected: dim quote-driven values, disable Review/Submit/Cancel.
- Loading: a short text per panel.

### Keyboard
`Ctrl+B` collapse or expand the navigation · `/` symbol search · `[` `]` previous/next expiry · `C` builder/chain · `←` `→` pan the focused strike line · `Delete` remove the selected leg · `↑` `↓` choose a strategy in its dialog, also from the search · `Esc` close a menu or dialog, cancel picking a date, leave Review, or deselect the leg. Off `Builder` only the navigation, and closing a menu or dialog, work. The page behind a dialog takes no input but `Ctrl+B`. A press outside a dialog closes it like `Esc`.

## 3. Themes

| Theme | Look |
|---|---|
| Midnight | Dark navy, mint accents |
| Nebula | Dark slate, violet accents |
| Lavender | Pastel lilac, violet accents |
| Seafoam | Pastel mint, teal accents |

The pastels keep panels near white so that figures stay readable, and put the color in the canvas and navigation. Gain and loss, and calls and puts, stay green and red in every theme. Nebula uses the palette from [Nebulator](https://github.com/amithegde/Nebula/blob/2624a49e5a8d5e1590001761ac03bbdf71d1455c/themes/nebula.json).

The browser remembers the choice. With no available saved theme, the system's light or dark setting picks Seafoam or Midnight.

### Color
Values are in `web/src/themes.css`, which sets every token for every theme. A test holds text to a contrast of 4.5 and chart marks to 3.

| Token | Use |
|---|---|
| `canvas`, `surface`, `raised` | window, panels, insets and table headers |
| `hover`, `selected` | hovered and selected rows, segments |
| `line`, `line-strong` | panel borders and grid, control borders |
| `ink`, `secondary`, `muted`, `disabled` | values, body, labels, disabled |
| `primary`, `on-primary` | main action and `LIVE` |
| `accent` | focus ring, slider fill, active expiry |
| `pos`, `neg` | gain, buy, working; loss, sell, failed |
| `warn`, `info` | stale or delayed data, trade mode, breakevens, and links |
| `call`, `put`, `on-chip` | leg chips and chart series |
| `expiry-1..4`, `on-expiry` | leg expiries, nearest first, cycling |
| `sidebar*`, `beacon*` | navigation and its status light |

Alpha: chart fill `pos`/`neg` 32% at the extreme → 3% at zero; heat cells 6% to 40% `pos`, 58% `neg`; tinted buttons and badges 10–12%; ITM tint 8%; disabled controls 40%. P/L always carries a sign, so color is never the only cue.

### Type
- UI and numbers: Geist (OFL, bundled), `tnum` on every number. No second mono face.
- `2xs` 10/12 (chip tags) · `xs` 11/14 (axis, hints) · `sm` 12/16 (labels, controls, chain) · `base` 13/18 · `lg` 15/20 (figures) · `xl` 18/24 (page title) · `2xl` 22/28 (spot).
- Weights 400, 500 (controls), 600 (values, titles). Labels are in sentence case.

### Spacing and shape
- Card gap 4; control gap 8. Buttons and segments are pills, 28 high; inputs 32; the main action 36; chain rows 24.
- Radius: 0 (cards), 14 (dialogs), 8 (inputs, menus, rows). Borders 1; focus ring 2 `accent`.
- Shadows only on menus, dialogs, readouts and toasts. Motion only for the connection and spot lights and the navigation's width, off with reduced motion.

### Number formats
Prices 2 dp; strikes without trailing zeros; money `$2,850` (cents only under $100); negative `−$120` (U+2212); percent 1 dp (chart, IV), 2 dp (spot change); times in America/New_York, labeled ET.

## 4. Web notes
- The page shows host results and applies the interaction rules above. Formatting, chart scaling and rescaling P/L into the other measures are its only calculations.
- Styles are one stylesheet built by Tailwind, SVG attributes and positions set by script; the content security policy allows no inline styles in HTML, inline script, or remote asset.
- Unknown values show `–`, never 0.

## 5. Not implemented
- Symbol type-ahead.
- Chip warning for a spread over 10% of mid.
- Limit snapping to the tick size.
- The IV assumption in the modeled-risk tooltip.
- Fees and buying power: the host does not report them.
- Fill and reject toasts; loading skeletons.

## 6. Not in v1
Brokerage holdings and legacy strategy groups, available through the CLI · custom themes · candlesticks, indicators, order book, trades tape · expected move, greeks over price · optimizer, flow · saved/shared trades · stop, bracket, conditional order entry · modify-in-place · stock legs in the builder · multi-window, detachable or rearrangeable panels · watchlists, alerts, social, deposits/transfers · mobile/compact layout · tips and promo popups.

The ticket selects Paper or Live and can carry a strategy, a position, and an order role. Paper books a simulated fill at the reviewed limit. A standalone paper opening requires a strategy and creates its position when submitted. A standalone Live order can be assigned from Orders. Pricing inputs are in [payoff.md](payoff.md).
