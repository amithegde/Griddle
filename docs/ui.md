# UI spec (v1)

Options-trading web app (`web/`), served by `griddle-host`, dark theme only. Values are CSS px.

## 1. Window and layout

Designed for 1440×900; below 1180×720 the page scrolls. Right column 320 fixed. Bottom panel 220 default, 140–50% of height, collapsible to its tab bar (32). Payoff area takes all remaining space (min 200); the ruler view scrolls when it does not fit.

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ Griddle   [SPX ▾]  6,012.30  +8.10 (0.13%)  ● Delayed        [DRY RUN] [◔ Token 24:10] │ 48  header
├──────────────────────────────────────────────────────────────┬───────────────────────┤
│ EXPIRY 7d,14d │  Mar          │ Apr                          │ LEGS (4)      [Clear] │
│               │ 10 11 12 13 [14] 17 18 19 20 [21] 24 25 26 ᴬ │ +1 4/21 5950P  12.40  │
├──────────────────────────────────────────────────────────────┤ −1 4/14 5975P   9.10  │
│ [Ruler|Chain]        ▼5950P               ▼6075C             │ −1 4/14 6050C   8.75  │
│  ····5925····5950····5975····6000··│·6025····6050····6075··· │ +1 4/21 6075C  11.30  │
│                              ▲5975P      ▲6050C             ├───────────────────────┤
├──────────────────────────────────────────────────────────────┤ ORDER                 │
│ NET DEBIT   MAX LOSS    MAX PROFIT   BREAKEVENS              │ Qty      [-] 1 [+]    │
│ $590        $3,090      $1,410       5,948.20 · 6,077.80     │ Limit    [  5.90 ] db │
├──────────────────────────────────────────────────────────────┤ Bid/Mid/Ask           │
│ P/L                       ┊                                  │ TIF      [Day ▾]      │
│        │        ╱▔▔▔▔▔▔▔▔▔┊▔▔▔╲        │                     │                       │
│ ───────┼──────╱───────────┊──────╲─────┼──────────  $0       │ Cost              $590│
│        │    ╱             ┊        ╲   │                     │ Fees               –  │
│                                                              │ Buying power       –  │
│ Date ━━━━━━━━━━━━━━━━━━━●  Fri Apr 14 4:00p (at expiry)      │                       │
│ Range ●━━━━━ ±1.6%        IV ━━━●━━━━ 11.3% (×1.0) [Reset]   │ [   Review order    ] │
├══════════════════════════════════════════════════════════════┴───────────────────────┤
│ Positions (2) │ Strategy groups │ Open orders (1) │ Order history                    │
│ Symbol  Expiry  Strike  Type  Qty  Avg   Mark   P/L $   P/L %   Δ    Θ        [Close] │ 220
├──────────────────────────────────────────────────────────────────────────────────────┤
│ ● Connected · quotes 09:41:07 ET                                                     │ 24
└──────────────────────────────────────────────────────────────────────────────────────┘
```

Vertical budget, center column: expiry 56, ruler 112, stats 56, chart flex, sliders 64. Legs panel: up to 6 rows × 28, then scrolls; ticket fills the rest and scrolls if needed, with its primary button pinned at the bottom.

## 2. Components

### Header
- Symbol input. Enter or `Load` loads the chain. If unsent legs exist, confirm before switching symbol; legs never carry across symbols.
- Spot, change abs + %, feed badge: `Live` / `Delayed` / `Stale` / `Offline`.
- Environment badge `DRY RUN` (info color) or `LIVE` (solid accent). Always visible, repeated on the review screen.
- User icon at the top right. It opens the Schwab connection dialog and shows:

| State | Text |
|---|---|
| Host can refresh | `Sign-in 3d 2h` |
| Access token only | `Token 24:10`, `warn` near expiry |
| Access down, 7-day sign-in left, no app credentials | `Access token expired · sign-in 3d 0h · add app key and secret to renew` |
| Renewal refused with app credentials | `Renewal refused · check app key and secret` |
| Over | `Sign-in expired` or `Access token expired` |
| Other | `Not connected`, or `Token –` while the status is unknown |

A working token is `pos`; `Not connected` and every failed state are `neg`. It is `warn` near expiry and after a renewal that got no answer.

### Schwab connection
- App key and App secret, `Remember on this computer (encrypted)` (off by default), and `Forget saved credentials` when some are saved.
- Callback URL, default `https://127.0.0.1:8182`, with a note to register it exactly and to expect a certificate warning. The browser remembers an edited one.
- `Connect with Schwab` opens Schwab's page in a small popup window centred on the monitor, which the callback page closes once connected. While pending: a waiting note, a link to Schwab's page in case no window opened, and a field for the redirected address with `Finish sign-in`. The dialog and header update by themselves.
- Paste box for the token JSON with `Connect token`.
- When the access token is down and the sign-in is not over: what happened, how long the sign-in remains, and `Renew` with the app key and secret.
- Secret fields are masked, have no autocomplete, and are cleared on submit. No secret is kept in the page or browser storage.
- Status: access token issued and expiry, refresh grant issued and expiry (7 days), whether automatic refresh is possible (without app credentials, "Validity ends at access expiry"), last refresh result. Expiries, automatic refresh and the last result are `pos` when they work and `neg` when they do not. App credentials held only for this run are noted as reusable.
- `Invalidate token` asks first and says Schwab accepts the token until it expires.
- While disconnected, a banner tells the user to sign in or paste a token with the user icon.

### Expiration strip
- Expirations and their day counts are read again when the ET date changes.
- Month labels over day chips; horizontal scroll. Label shows DTE of selected expiries.
- Suffix `AM` for AM-settled expiries; AM and PM on one date are separate chips.
- Click: with no legs, sets the active expiry. With a leg selected, moves that leg. Otherwise sets the expiry for the next added leg.
- Every expiry used by a leg is filled with its expiry color; the active expiry has a 2px accent ring.

### Strike ruler
- SVG. Ticks per listed strike, labels every Nth so they never overlap; spot marker labeled with symbol. Drag background to pan, wheel to zoom.
- Leg chip `5975P`: long above the axis, short below. Long = solid fill, short = outline. Call = `pos`, put = `neg`. Small expiry tag in the expiry color. `!` + tooltip when bid is 0 or the quote is stale.
- Drag chip: snaps to listed strikes; stats and chart update during drag. Click selects (syncs with legs panel); Delete removes.

### Chain view (`Ruler | Chain` toggle)
- Replaces ruler + stats + chart + sliders for the active expiry; stats row stays.
- Columns: calls `Δ IV Bid Ask` │ `Strike` │ puts `Bid Ask IV Δ`. Offscreen rows are not laid out; 24px rows, opens centered on spot, spot drawn as a divider row, ITM side tinted.
- Click Ask adds a long leg; click Bid adds a short leg. Clicking the same quote again increments qty. This is the primary way to add legs.

### Legs panel
- Row: side/qty, expiry, strike+type, mark. Click qty to edit, side sign toggles buy/sell, `×` removes.
- Max 4 legs in v1 (one combo order). `Clear` removes all.

### Stats row
- `Net debit`/`Net credit` (label follows sign), `Max loss`, `Max profit`, `Breakevens`. Position totals = per-share × qty × contract multiplier.
- Unbounded values read `Unlimited` in `neg`/`pos`.
- Legs with different expiries: values are model estimates at the earliest expiry; prefix `≈` and tooltip "Modeled at the front expiry".
- No legs or missing quote: `–`. Never show 0 for unknown.

### Payoff chart
- SVG. X = underlying price, Y = P/L $. Curve and two-stop gradient fill `pos` above zero, `neg` below; split the path at zero crossings.
- Zero line, faint grid, dashed spot line, vertical breakeven lines with value labels.
- Hover: crosshair + tooltip (price, % from spot, P/L). No pan/zoom; range slider controls X.
- Empty state: "Add a leg from the chain."

### Sliders
- Date: now → earliest leg expiry (right end, labeled `at expiry`). Shows date and time.
- Range: ±0.5% to ±20% around spot. Auto-fit on leg change unless the user has moved it.
- IV: multiplier ×0.5–×2.0 on each leg's IV, detent at ×1; shows resulting average IV.
- What-if only: never changes ticket price or order data. `Reset` restores; show "modeled" tag when date or IV differs from default.
- Keyboard: arrows step, Home/End jump, double-click resets.

### Order ticket (review → submit)

| State | UI | Next |
|---|---|---|
| Editing | Qty (spread multiplier), limit price, debit/credit indicator, clickable Bid/Mid/Ask from the host's package market, distance from mid, TIF `Day`/`GTC`, cost, fees, buying-power effect. Button `Review order`, disabled with the reason shown under it | Review |
| Review | Read-only host ticket with reduced leg quantities, quantity, limit per reduced strategy unit, TIF, total debit/credit, max loss/profit, fees, env badge, and warnings above the action buttons. Buttons `Back`, `Submit order` | Submitting / Editing |
| Submitting | "Submitting order…"; builder locked; closing the tab warns | Result |
| Accepted | Order id, status, `View order` (opens Open orders) | Editing |
| Rejected | Broker message verbatim, `Edit` | Editing |
| Unknown (timeout/disconnect) | "Status unknown. Check Open orders before resubmitting." Never auto-retry | Editing after reconciliation |

Rules:
- Limit orders only. The host validates the limit.
- The limit and its debit/credit effect follow the host midpoint until the user edits either field or selects a preset. Quote updates preserve manual entries.
- Leaving Review: any leg/qty/price change, symbol switch, the host's review deadline, an order-mode or token change, or feed `Stale`/`Offline`. Say why.
- One idempotency key per reviewed preview. A submission is marked in `localStorage` before it is sent; after a reload an unresolved one opens in Unknown.
- `Submit order` sits away from where `Review order` was (no double-click-through), is not focused by default, and has no single-key shortcut.
- Primary button: accent. Do not color it by buy/sell for multi-leg orders.

### Bottom tabs
Shared table: 24 header + 28 rows, sticky header, sortable, numbers right-aligned with tabular figures, column text in `text.muted`, row hover, offscreen rows not laid out, centered empty message. Counts in tab labels.

| Tab | Columns | Row actions |
|---|---|---|
| Positions | Symbol, Expiry, Strike, Type, Qty (signed), Avg, Mark, P/L $, P/L %, Δ, Θ | `Close` |
| Strategy groups | Name, Symbol, Legs, Opened, DTE, Net cost, Value, P/L $, P/L %; expandable to legs | `Analyze`, `Close`, rename, ungroup |
| Open orders | Time, Symbol, Description, Qty, Filled, Limit, Mid, TIF, Status | `Cancel` (confirm) |
| Order history | Time, Symbol, Description, Qty, Limit, Fill, Status (Filled/Canceled/Rejected/Expired), Order id | expand fills |

- `Close` loads the inverted legs into builder + ticket; it still goes through Review. `Analyze` loads legs without touching the ticket's submit state.
- Grouping: positions are multi-selected → `Group`.

### Status bar and feedback
- Connection dot + text, last quote time (ET).
- Toast bottom-right for cancel results and refused actions, until dismissed.
- Disconnected: dim quote-driven values, disable Review/Submit/Cancel.
- Loading: a short text per panel.

### Keyboard
`/` symbol search · `[` `]` previous/next expiry · `C` ruler/chain · `Delete` remove the selected leg · `Esc` close a dialog or leave Review · `Ctrl+J` toggle bottom panel · `Ctrl+1..4` tabs. A browser may keep `Ctrl+1..4` or `Ctrl+J` for itself.

## 3. Theme tokens

### Color
| Token | Hex | Use |
|---|---|---|
| `bg.app` | `#0E1013` | window |
| `bg.panel` | `#15181D` | panels, table body |
| `bg.raised` | `#1C2027` | inputs, chips, popovers, tooltips |
| `bg.hover` | `#232833` | hover |
| `bg.selected` | `#2A303C` | selected row/segment |
| `border.subtle` | `#262B34` | panel separators, grid |
| `border.strong` | `#3A4150` | input borders, splitter |
| `text.primary` | `#E8EAED` | values |
| `text.secondary` | `#A7AEBB` | controls, body |
| `text.muted` | `#858D9B` | labels, headers (not on `bg.selected`) |
| `text.disabled` | `#565D6A` | disabled |
| `accent` | `#F2A33A` | primary action, focus ring, active tab underline |
| `accent.hover` | `#FFB551` | |
| `on.solid` | `#0B0D10` | text on accent/pos/neg/expiry fills |
| `pos` | `#35C27A` | gain, call, buy |
| `neg` | `#F0616D` | loss, put, sell |
| `warn` | `#E8D44D` | stale, delayed, `⚠` |
| `info` | `#5B9DF5` | breakevens, links, DRY RUN |
| `expiry.1..4` | `#4AA8E8` `#A77BF3` `#3FC7B5` `#E87FB0` | leg expiries, nearest first, cycling |
| `zero.line` | `#8A919E` | chart zero and axis |

Alpha: chart fill `pos`/`neg` 40% at curve extreme → 3% at zero; depth/ITM tint 8%; disabled controls 40%. P/L always carries a sign, so color is never the only cue.

### Type
- UI and numbers: Inter (OFL, bundled), `tnum` on every number. No second mono face.
- `xs` 11/14 (table headers, chip tags, axis) · `sm` 12/16 (tables, ruler) · `md` 13/18 (default) · `lg` 15/20 (stat values, weight 600) · `xl` 22/28 (spot, 600).
- Weights 400, 500 (controls, tabs), 600 (values). Section labels `xs` 600 uppercase `text.muted`.

### Spacing and shape
- Scale: 2, 4, 8, 12, 16, 24. Panel padding 12; control gap 8; table cell padding 0 8.
- Heights: chip/small button 24, input/button 28, primary button 36, table row 28, chain row 24.
- Radius: 4 (chips, inputs), 6 (buttons, popovers), 0 (panels). Borders 1; focus ring 2 `accent`.
- No shadows except popovers/toasts. No animation beyond 100 ms hover/focus.

### Number formats
Prices 2 dp; strikes without trailing zeros; money `$2,850` (cents only under $100); negative `−$120` (U+2212); percent 1 dp (chart, IV), 2 dp (spot change); times in America/New_York, labeled ET.

## 4. Web notes
- The page shows host results and applies the interaction rules above. Formatting and chart scaling are its only calculations.
- Styles are one stylesheet and SVG attributes; the content security policy allows no inline styles in HTML, inline script, or remote asset.
- Unknown values show `–`, never 0.

## 5. Not implemented
- Symbol type-ahead.
- Grouping the positions of an order sent from the builder automatically.
- Expiry strip edge fade and drag scrolling.
- Ruler warning for a spread over 10% of mid.
- Quantity stepper and limit snapping to the tick size.
- DTE on the date slider; the IV assumption in the modeled-risk tooltip.
- Fees and buying power: the host does not report them.
- Fill and reject toasts; loading skeletons.

## 6. Not in v1
Light theme, theming settings · candlestick/price chart, indicators, order book, trades tape · P/L heatmap table, `P/L %` / contract value / % of risk chart modes · chance of profit, expected move, greeks chart · strategy templates, optimizer, historical charts, flow · saved/shared trades · market, stop, bracket, conditional orders · modify-in-place (cancel and re-enter) · >4 legs, stock legs · multi-window, detachable or rearrangeable panels · multiple accounts · watchlists, alerts, social, deposits/transfers · mobile/compact layout · tips and promo popups.

Broker: Schwab. `LIVE` only when `griddle-host` runs with `--live-orders`. Pricing inputs: docs/payoff.md.
