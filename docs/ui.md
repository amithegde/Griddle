# UI spec (v1)

Options-trading web app (`web/`), served by `griddle-host`, dark theme only. Values are CSS px.

## 1. Window and layout

Designed for 1440×900; the builder needs no page or column scrolling there or at 1180×720, and below that the page scrolls. Panels are cards with 6px gaps. Right column 320 fixed. The payoff takes all remaining height.

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ Griddle  Positions  Builder  Analytics  Jobs                [DRY RUN] [◔ Token 24:10]│ 44  nav
│ [SPX ▾] [Load]  6,012.30  +8.10 (0.13%)  ● Delayed  [+ Add strategy]                 │ 36  symbol (Builder)
│ ┌──────────────────────────────────────────────────────────┐ ┌─────────────────────┐ │
│ │ EXPIRATIONS: 7d, 14d                    [Builder|Chain]  │ │ LEGS (4)    [Clear] │ │
│ │ ◂ ███ Mar ███ ████████ Apr ████████ ▸                   │ │ +1 4/21 5950P 12.40 │ │
│ │   10 11 12 13 [14] 17 18 19 20 [21] 24 25 26ᴬ            │ │ −1 4/14 5975P  9.10 │ │
│ │ STRIKES       (5950P)        SPX▾      (6075C)           │ └─────────────────────┘ │
│ │ ··5925····5950····5975····6000····6025····6050····6075·· │ ┌─────────────────────┐ │
│ │                    (5975P)             (6050C)           │ │ ORDER               │ │
│ └──────────────────────────────────────────────────────────┘ │ Qty        [ 1 ]    │ │
│ ┌‹ NET DEBIT  MAX LOSS  MAX PROFIT  CHANCE  BREAKEVENS   ›┐ │ Limit   [5.90] db   │ │
│ ┌──────────────────────────────────────────────────────────┐ │ Bid/Mid/Ask         │ │
│ │ graph or table                                           │ │ TIF     [Day]       │ │
│ │ DATE: Fri Apr 14 16:00 ET (7d)            (At expiration)│ │ Cost          $590  │ │
│ │ ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━● │ │                     │ │
│ │ RANGE ±1.6% ●━━━       AVERAGE IV 11.3% ━━●━━━━          │ │ [  Review order  ]  │ │
│ │ [Table|Graph] [P/L $ | P/L % | Contract Value | % Risk]  │ │                     │ │
│ └──────────────────────────────────────────────────────────┘ └─────────────────────┘ │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

Every page has the navigation; the rest of the diagram is the Builder page. Vertical budget: navigation 44 and symbol row 36 over the columns. Center column: expirations 62, strikes 96, stats 50, payoff flex (date 36, sliders 46, mode bar 36). Legs panel: rows of 30, scrolling past four and a half; the ticket fills the rest and scrolls if needed, with its primary button pinned at the bottom.

## 2. Components

### Navigation
- `Griddle`, the pages `Positions`, `Builder`, `Analytics` and `Jobs`, the environment badge and the user icon. The current page is marked.
- The URL fragment (`#/positions`, `#/builder`, `#/analytics`, `#/jobs`) names the page, so reload and Back work. Any other fragment opens `Builder`.
- `Positions` and `Analytics` are not built yet and say so: they will list and analyze held positions.
- Switching pages keeps the builder's state, strike scroll and ticket. The strategy dialog closes on leaving `Builder`. The not-connected banner, notices and confirmations show on every page.

### Symbol row (Builder)
- Symbol input. Enter or `Load` loads the chain. If unsent legs exist, confirm before switching symbol; legs never carry across symbols.
- An index has one name everywhere, e.g. `SPX` for `$SPX` and `SPXW`; requests and orders keep the exact symbols. The review shows a leg's exact symbol as its tooltip. AM settlement is marked `AM`.
- Spot, change abs + %, feed badge: `Live` / `Delayed` / `Stale` / `Offline`. Its tooltip has the last quote time (ET), or why the host is offline.
- Environment badge `DRY RUN` (info color) or `LIVE` (solid accent). Always visible, repeated on the review screen.
- `+ Add strategy` opens the [strategy dialog](#add-a-strategy).
- User icon at the top right. It opens the Schwab connection dialog and shows:

| State | Text |
|---|---|
| Host can refresh | `Sign-in 3d 2h` |
| Access token only | `Token 24:10`, `warn` near expiry |
| Access down, 7-day sign-in left, no app credentials | `Access token expired · sign-in 3d 0h · add app key and secret to renew` |
| Renewal refused with app credentials | `Renewal refused · check app key and secret` |
| Over | `Sign-in expired` or `Access token expired` |
| Other | `Not connected`, or `Token –` while the status is unknown |

A working token is `pos`; `Not connected` and every failed state are `neg`. It is `warn` near expiry and after a renewal that got no answer or was refused while access still works.

### Schwab connection
- 940 wide, never wider than the window, in three columns: status with `Invalidate token` │ sign-in │ token JSON. Warnings and errors span them above. It fits a 720px window without scrolling.
- App key and App secret, `Remember on this computer (encrypted)` (off by default), and `Forget saved credentials` when some are saved.
- `Refresh the access token automatically` (off by default) is the host's setting and applies on change. When on and the connected token cannot be refreshed, it says what is missing.
- Callback URL, default `https://127.0.0.1:8182`, with a note to register it exactly and to expect a certificate warning. The browser remembers an edited one.
- `Connect with Schwab` opens Schwab's page in a small popup window centred on the monitor, which the callback page closes once connected. While pending: a waiting note, a link to Schwab's page in case no window opened, and a field for the redirected address with `Finish sign-in`. The dialog and header update by themselves.
- Paste box for the token JSON with `Connect token`.
- When the access token is down and the sign-in is not over: what happened, how long the sign-in remains, and `Renew` with the app key and secret.
- Secret fields are masked, have no autocomplete, and are cleared on submit. No secret is kept in the page or browser storage.
- Status: access token issued and expiry, refresh grant issued and expiry (7 days), automatic refresh (the lead time set on [Jobs](#jobs), e.g. `5 minutes before expiry`, when the setting is on, `Only when a request needs it` when off; without app credentials, "Validity ends at access expiry"), last refresh result. Expiries, automatic refresh and the last result are `pos` when they work and `neg` when they do not. App credentials held only for this run are noted as reusable.
- `Invalidate token` asks first and says Schwab accepts the token until it expires.
- While disconnected, a banner tells the user to sign in or paste a token with the user icon.

### Add a strategy
- Left: strategies by category, each with its outlook (`Bullish`, `Bearish`, `Neutral`, `Volatile`: gains from a large move). Typed words match the name, category and outlook; the dropdown beside the search shows `All` or one outlook.
- Categories: single options, vertical spreads, calendars & diagonals, iron condors & condors, butterflies, straddles & strangles, ratios & ladders, synthetics & combinations. Only strategies of one to four option legs.
- Right: description, inputs, the resulting legs, then the host's net cost, max loss, max profit, chance of profit, breakevens and payoff for one unit, read again every 3 s.
- Expiration starts at the active one. Strategies with two dates also take a later one, by default the first at least two weeks on in the same series.
- Center price starts at spot and does not follow it. Strikes are the listed ones nearest the center plus whole multiples of the strike width, by default about 0.35% of the center in whole strike steps. A strike shared by legs is one they all list. When two strikes would coincide the dialog says so and adds nothing.
- `Add to builder`, or with legs present `Replace current legs` and `Add to current legs`. Adding joins a leg with the same contract and side, and is disabled, saying why, past four legs or when a current leg has the other side of a contract. Replacing resets the quantity, limit and what-if sliders. Either makes the near date the active expiry.

### Expirations
- Expirations and their day counts are read again when the ET date changes.
- `EXPIRATIONS:` shows the days to the legs' expiries, else the active one. `Builder | Chain` sits at the right.
- A bar per month (`Dec`, `Jan '27`), shades alternating, over its day numbers. Suffix `AM` for AM-settled expiries; AM and PM on one date are separate.
- No scrollbar: drag or turn the wheel to scroll; an end with more beyond it fades.
- Click: a selected leg moves to that date, otherwise it becomes the active expiry. Every expiry used by a leg is filled with its expiry color; the active one has an accent ring.
- After a leg menu's `Change expiration` the strip pulses and the label reads `Pick a date for 7405P` until a date or `Esc`.

### Strikes
- A number line in a linear price scale: the usual strike step near spot is 12px. A tick per listed strike of the active expiry, taller and labelled at round strikes at least 56px apart. Spot marked with the symbol. Ends fade.
- Drag, wheel, trackpad or `←`/`→` pan, within the listed strikes. It opens centered on spot once per symbol and then keeps its place.
- The strike under the pointer is marked. Clicking it (less than 4px of movement) opens the add menu: header `7450 · Dec 31`, then Buy Call, Sell Call, Buy Put, Sell Put with that contract's bid and ask. Unlisted contracts are disabled. A choice adds one contract at the active expiry.
- Leg chip `5975P`: a pill pointing at its strike, long above the line and short below, call green and put red, with an expiry badge `4/14` in the expiry color and the quantity when not 1 (`2x 5975P`). Chips that would overlap are offset. Excluded legs are dimmed. `!` + tooltip when bid is 0 or the quote is stale. A chip out of view is pinned small at that edge; clicking it scrolls there.
- Drag a chip: snaps to strikes listed for the leg's own expiry; stats and chart follow. Click opens the leg menu and selects the leg.

### Leg menu
- Header `SPX 7405P 12/31/26`. Quantity stepper (fewer/more contracts, side kept, minimum 1) beside the mid or mark.
- Bid, Ask, Volume, OI, IV, Delta, Theta, Gamma, Vega, Rho from the leg's quote, per contract, the greeks signed for the side held.
- `Switch to Call/Put` (same strike and expiry; disabled when unlisted), `Switch to Buy/Sell`, `Change expiration`, `Exclude`/`Include`, `Remove`. The menu stays open for quantity changes and quote updates.

Both menus open below their anchor, or above it, inside the window. Arrows, `Home`, `End` move; `Enter` chooses; `Esc` closes and returns focus. They close on an outside press, when their anchor scrolls, when the builder locks and when the leg is gone.

### Chain view (`Builder | Chain`)
- Replaces the strikes, payoff, sliders and mode bar; expirations and stats stay.
- Columns: calls `Δ IV Bid Ask` │ `Strike` │ puts `Bid Ask IV Δ`. Offscreen rows are not laid out; 24px rows, opens centered on spot, spot drawn as a divider row, ITM side tinted.
- Click Ask adds a long leg; click Bid adds a short leg. Clicking the same quote again increments qty.

### Legs panel
- Row: side/qty, expiry, strike+type, mark, include/exclude, remove. Click qty to edit, side sign toggles buy/sell.
- An excluded leg stays, dimmed, and is left out of the analysis, ticket and review.
- Max 4 legs in v1 (one combo order). A change that would give two legs one contract and side is refused. `Clear` removes all.

### Stats row
- `Net debit`/`Net credit` (label follows sign), `Max loss`, `Max profit`, `Chance of profit`, `Breakevens`; a second page, by the chevrons, has Delta, Theta, Gamma, Vega and Rho. A column 1500px wide shows both.
- `Above a` or `Below a` for one breakeven, `Between a - b` or `Outside a - b` for two, by where the shown curve gains; otherwise they are listed.
- Unbounded values read `Unlimited` in `neg`/`pos`.
- Legs with different expiries: values are model estimates at the earliest expiry; prefix `≈` and tooltip "Modeled at the front expiry".
- No legs or missing quote: `–`. Never show 0 for unknown.
- Stats, chart and table keep the last analysis, stats dimmed, while the next loads. The ticket uses only a current one.

### Payoff graph
- SVG. X = underlying price, Y = the measure. Round 1/2/5 ticks. Line and gradient fill `pos` above zero P/L, `neg` below, blending at zero.
- White zero line, faint grid, dotted spot line, breakeven lines with value labels above the plot.
- Hover: vertical line, price and % from spot on top, dot and value on the curve. No pan/zoom; the range slider controls X.
- Below it the valuation date, `(At expiration)` or `Modeled`, and the date slider.
- Empty state: "Add a strategy, or a leg from the strikes above or the chain."

### Payoff table
- Heat map: month and day headers over ET times, rows of price and % from spot, dashed line under the current-spot row. Cells `pos`/`neg`, stronger the larger the P/L.
- Fills the height: the largest odd number of rows from 5 to 41 at 17px or more, and 2 to 16 columns at 68px or more. Requested from the host only while shown.

### Sliders and modes
- Date: now → earliest leg expiry (right end).
- Range: ±0.5% to ±20% around spot. Fitted by the host unless moved; the target button fits again.
- Average implied volatility: multiplier ×0.1–×3 on each leg's IV, detent at ×1.
- What-if only: never changes ticket price or order data, nor ends a review.
- Keyboard: arrows step, Home/End jump, double-click resets.
- `Table | Graph`, and `Profit / Loss $ | Profit / Loss % | Contract Value | % of Max Risk`. % is of the net debit or credit, Contract Value adds it to the P/L, % of Max Risk is of the maximum loss. A measure without a usable divisor is disabled and says why. Colors follow the P/L sign.

### Order ticket (review → submit)

| State | UI | Next |
|---|---|---|
| Editing | Qty (spread multiplier), limit price, debit/credit indicator, clickable Bid/Mid/Ask from the host's package market, distance from mid, TIF `Day`/`GTC`, cost, fees, buying-power effect. Button `Review order`, disabled with the reason shown under it | Review |
| Review | Read-only host ticket with reduced leg quantities, quantity, limit per reduced strategy unit, TIF, total debit/credit, max loss/profit, fees, env badge, and warnings above the action buttons. Buttons `Back`, `Submit order` | Submitting / Editing |
| Submitting | "Submitting order…"; builder locked; closing the tab warns | Result |
| Accepted | Order id and status, followed while shown, `Cancel order` (confirm) while the host allows it, and `New order`, which asks first while the order is open. A reload also leaves the order; then cancel it at Schwab or with the CLI | Editing |
| Rejected | Broker message verbatim, `New order` | Editing |
| Unknown (timeout/disconnect) | "Status unknown. Check your orders at Schwab before resubmitting." Never auto-retry | Editing after reconciliation |

Rules:
- Limit orders only. The host validates the limit.
- The limit and its debit/credit effect follow the host midpoint until the user edits either field or selects a preset. Quote updates preserve manual entries.
- Leaving Review: any leg/qty/price change, symbol switch, the host's review deadline, an order-mode or token change, or feed `Stale`/`Offline`. Say why.
- One idempotency key per reviewed preview. A submission is marked in `localStorage` before it is sent; after a reload an unresolved one opens in Unknown.
- `Submit order` sits away from where `Review order` was (no double-click-through), is not focused by default, and has no single-key shortcut.
- Primary button: accent. Do not color it by buy/sell for multi-leg orders.

### Jobs
- Left, 460 wide: a card per job with what it does, `Active`, `Paused` or `Running`, its schedule, last result, next run (ET), and `Run now`, `Pause`/`Resume`, `Edit schedule`, `History`. `Token refresh` is paused and resumed by the same setting as the connection dialog's checkbox.
- `Edit schedule` opens in the card: interval in seconds and, for `Token refresh`, minutes before expiry, each with the host's range. A refusal shows the host's message and keeps what was typed.
- Pausing `Order tracking` asks first: order status and fills, and reconciliation of sends with unknown outcome, then update only when something lists orders.
- Right: the selected job's history, newest first, scrolling in its own panel. An entry shows `Succeeded`, `Failed` or `Skipped` in words, start time, count and latest time when runs were collapsed, summary, trigger (`Scheduled`, `Manual` or `On demand`, the last being an order read made outside the job that failed or was the first to succeed after a failure) and duration. It expands to timestamped steps; errors start `Error:`.
- Read again every 3 s while the page is open. A failed read says that what is shown may be old.

### Feedback
- Toast bottom-right for cancel results and refused actions, until dismissed.
- Disconnected: dim quote-driven values, disable Review/Submit/Cancel.
- Loading: a short text per panel.

### Keyboard
`/` symbol search · `[` `]` previous/next expiry · `C` builder/chain · `←` `→` pan the focused strike line · `Delete` remove the selected leg · `Esc` close a menu or dialog, cancel picking a date, leave Review, or deselect the leg. Off `Builder` only closing a menu or dialog works.

## 3. Theme tokens

### Color
| Token | Hex | Use |
|---|---|---|
| `bg.app`, `bg.panel` | `#06121b` | window, panels |
| `bg.raised` | `#0d2535` | inputs, menus, table headers |
| `bg.hover` | `#163247` | hover, secondary buttons |
| `bg.selected` | `#1f3d53` | selected row/segment |
| `border.subtle` | `#163247` | panel borders, grid |
| `border.strong` | `#1f3d53` | input and menu borders |
| `text.primary` | `#fafafa` | values |
| `text.secondary` | `#94a3b8` | controls, body |
| `text.muted` | `#8b9bab` | labels, headers |
| `text.disabled` | `#4a5f70` | disabled |
| `accent` | `#4fffab` | primary action, focus ring, slider fill |
| `accent.hover` | `#7dffc2` | |
| `on.solid` | `#0a1712` | text on accent and expiry fills |
| `pos` | `#4fffab` | gain, call, buy |
| `neg` | `#f34c68` | loss, put, sell |
| `chip.call`, `chip.put` | `#00884a` `#d02a4c` | leg chips, white text |
| `warn` | `#f7c948` | stale, delayed, `!` |
| `info` | `#6591ff` | breakevens, links, DRY RUN |
| `expiry.1..4` | `#2f9fe8` `#a45cff` `#ff9f43` `#e85fb0` | leg expiries, nearest first, cycling |
| `zero.line` | `#ffffff` | chart zero line |

Alpha: chart fill `pos`/`neg` 55% at the extreme → 3% at zero; heat cells 6% to 40% `pos`, 58% `neg`; buy/sell buttons 10%; ITM tint 7–9%; disabled controls 40%. P/L always carries a sign, so color is never the only cue.

### Type
- UI and numbers: Geist (OFL, bundled), `tnum` on every number. No second mono face.
- `xs` 11/14 (chip tags, axis) · `sm` 12/16 (chain, ruler) · `md` 13/18 (default) · `lg` 15/20 (stat values, weight 600) · `xl` 22/28 (spot, 600).
- Weights 400, 500 (controls), 600 (values). Section labels `xs` 600 uppercase `text.muted`.

### Spacing and shape
- Scale: 2, 4, 6, 8, 12, 16, 24. Panel gap 6; control gap 8.
- Heights: segment 22, button 26, input 28, primary button 36, chain row 24.
- Radius: 6 (inputs, buttons), 8 (panels, menus). Borders 1; focus ring 2 `accent`.
- No shadows except menus. No animation beyond the date-picking pulse, off with reduced motion.

### Number formats
Prices 2 dp; strikes without trailing zeros; money `$2,850` (cents only under $100); negative `−$120` (U+2212); percent 1 dp (chart, IV), 2 dp (spot change); times in America/New_York, labeled ET.

## 4. Web notes
- The page shows host results and applies the interaction rules above. Formatting, chart scaling and rescaling P/L into the other measures are its only calculations.
- Styles are one stylesheet, SVG attributes and positions set by script; the content security policy allows no inline styles in HTML, inline script, or remote asset.
- Unknown values show `–`, never 0.

## 5. Not implemented
- Symbol type-ahead.
- Chip warning for a spread over 10% of mid.
- Limit snapping to the tick size.
- The IV assumption in the modeled-risk tooltip.
- Fees and buying power: the host does not report them.
- Fill and reject toasts; loading skeletons.

## 6. Not in v1
Listing or analyzing positions in the web app · strategy groups, open orders and order history, which the CLI lists with positions · Light theme, theming settings · candlestick/price chart, indicators, order book, trades tape · expected move, greeks chart · optimizer, historical charts, flow · saved/shared trades · market, stop, bracket, conditional orders · modify-in-place (cancel and re-enter) · >4 legs, stock legs · multi-window, detachable or rearrangeable panels · multiple accounts · watchlists, alerts, social, deposits/transfers · mobile/compact layout · tips and promo popups.

Broker: Schwab. `LIVE` only when `griddle-host` runs with `--live-orders`. Pricing inputs: docs/payoff.md.
