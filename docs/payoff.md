# Payoff and pricing

## Inputs and arithmetic

Require a coherent underlying snapshot, valid legs, positive quantities and
multipliers, a single currency, known cost basis, and known settlement for each
curve leg. In the builder, use the later of chain capture and underlying quote
time as `asOf`. Suppress the modeled builder curve for expired or unquoted legs.
Use a valid bid/ask midpoint (`0 <= bid <= ask`, `ask > 0`) or a positive mark,
in that order. Parse Schwab IV as percent and divide by 100 at ingestion.

Let `L` be the structure count (explicit lot size or the GCD of absolute
contract quantities). Require each option-leg quantity to be divisible by
`L`. Use positive quantities with instruction-derived signs in core.

```text
s_i = +1 for long, -1 for short
n_i = absolute contract quantity / L
m_i = contract multiplier / 100
h   = total signed stock shares / (100 * L)
E   = signed entry cash / (100 * L), positive debit, negative credit
F   = total fees / (100 * L)
PL(S,t) = sum(s_i * n_i * m_i * V_i(S,t)) + h*S - E - F
P&L dollars = PL * 100 * L
value dollars = (PL + E + F) * 100 * L
```

Use the position's signed cost basis and fills through `asOf` for saved
entries. In the builder sum signed leg marks times quantity and multiplier
and add signed stock acquisition cost, unless an imported entry is supplied.
Default the multiplier to 100 (1 for NANOS) only when contract metadata lacks
it. P&L percent is `100*PL/abs(E)` when `E != 0`. Return on max risk is
`100*PL/maxLoss` when max loss is finite and positive.

Use fixed-point money and strikes with a scale of 10,000 per point. Keep
quantities and multipliers integral, use checked widened intermediates, and
carry exact ratios through aggregation and exact geometry. Quantize finite
model prices once at the pricing boundary, to nearest with ties away from
zero. Propagate model errors and out-of-range values explicitly. Use integer
milliseconds and rational exact breakeven coordinates in core.

### Position views

A tracked position is priced from its confirmed fills. Each view nets a set of
its orders into contracts and one entry amount:

| View | Contracts | Entry |
| --- | --- | --- |
| `current` | held now | every fill, so closed legs count as realized |
| `entry` | of all opening and adjustment orders | their fills |
| `closing` | of the closing orders | their fills |
| `order` | of all new orders | each one's limit, else its legs' marks |
| `combined` | held once all new orders fill | `current` plus `order` |

Opening and closing orders are never netted into one curve by `entry` or
`closing`: a closed position would be a flat line. A view is absent when it
holds no contract or a fill it needs is unknown, and `entry` also while it equals
`current`.

## Time

Use explicit `expirationAt` when it carries a UTC offset. Otherwise use the
contract's ET market date and AM settlement at 09:30 ET or PM settlement at
the applicable close, normally 16:00 ET. Use the DST-aware `America/New_York`
timezone and the confirmed early close when applicable. The AM chart instant
is a time convention for the opening settlement print.

```text
t = max(0, settlement_ms - valuation_ms) / (365.2422 * 86400000)
```

Positive days-to-expiration can supply an indicative horizon without an
instant. An absent or nonpositive fallback leaves the horizon unknown.
Require settlement instants for expiry curves and expiry metrics. Front
expiry is the earliest settlement instant. Distinct AM and PM settlements
on one date are mixed expiries.

## Model

Use Black–Scholes–Merton for European contracts. Let `z=+1` for calls and
`z=-1` for puts, `S >= 0`, `K > 0`, and volatility `sigma >= 0`.
Here `N` is the standard normal CDF.

```text
t == 0: max(0, z*(S-K))
S == 0: 0 for calls, K*exp(-r*t) for puts
v = sigma*sqrt(t)
a = S*exp(-q*t), b = K*exp(-r*t)
v == 0: max(0, z*(a-b))
lm = log1p((S-K)/K) if abs(S-K) < K/2, else ln(S) - ln(K)
d1 = (lm+(r-q)*t)/v + v/2
d2 = d1-v
price = max(0, z*(a*N(z*d1)-b*N(z*d2)))
```

Use a numerically stable CDF in both tails. Price American contracts with the
European model before settlement and flag those values as estimated. Use
intrinsic value on or after settlement. Apply the same model and rates to
valuation and IV inversion.

Choose one `(r,q)` for all legs in this order.

1. Use explicit rates if provided.
2. Use `(0.05,0)` when any leg is American.
3. For European legs, consider call/put midpoint pairs of the front expiry when
   its horizon is at least one calendar day. With `D=S0-C_mid+P_mid > 0` and `S0 > 0`, infer
   `r=ln(K/D)/t_front`, taking spot and horizon from when the pair was read.
   From the front chain, use the median of the five pairs nearest spot. If the
   chain is unavailable or its median is out of range, use the legs' pair
   nearest spot that is in range. The range is `[-0.05, 0.10]` a year,
   inclusive, with `q=0`: a spot slightly behind the options passes for a large
   rate at a short horizon, which later expiries would then magnify.
4. Use `(0,0)` when the horizon is shorter or no pair qualifies.

The host's `asOf` is the current time. When every quote is over 20 minutes old
and the newest is within five days, `asOf` is that newest quote's time, unless
the front expiry has passed: a closing price does not decay while the market is
closed.

Per live leg, invert its mark at `asOf`, then use positive quoted IV, then use the
mean of legs with solved or quoted IV as a peer fallback. The provider's IV comes
from another model, so valuing with it would not give the mark back and a
position would open at a profit or loss. Use quoted IV before the mark when the
leg and the underlying were quoted over 20 minutes apart (90 for European legs,
whose index stands still after its close): the move in spot would pass for
volatility. For American legs the solved IV also absorbs the error of the fixed
rate and missing dividend, which grows with the horizon. Apply peer IV only to
positive horizons. Keep provenance with each IV. Expired legs use intrinsic
and retain quoted IV as metadata. If no positive IV is available for a live
leg, mark the model unavailable. Hold IV constant over scenario spot and date
(sticky strike).

Solve IV by bisection over `[0.0001,5]`, at most 200 iterations, targeting
interval width `1e-13` and price residual at most `1e-6`. Use the lower bound
when the mark is at or below its price and within residual tolerance. Reject
marks above the upper bound, marks below the lower bound by more than the
tolerance, invalid inputs, and nonconvergence.

## Curves and risk

Calculate at `asOf`, the selected date clamped to `[asOf,frontExpiry]`
(default midpoint), a later date three quarters of the way from there to front
expiry, and front expiry. Time value falls with the square root of the time
left, so about half of the selected date's remains at the later one. At first
expiry, use intrinsic for front legs and model surviving legs at their
remaining horizons. Carry settlement cash at face value. Date changes affect
the projected and later curves only. The IV control scales live-leg IVs from
10% to 300% (default 100%) and thus affects modeled curves, risk, greeks, the
chance of profit, and the table. Expiry risk stays anchored at front expiry.

Each curve carries its own breakevens. Front expiry's are the exact or modeled
geometry below. An earlier curve's are its zeros between samples of the chart's
range, so crossings outside that range are not reported.

### Exact same-expiry geometry

Evaluate at zero and sorted unique strikes. The slope beyond the last strike
is `slope = h + sum(s_i*n_i*m_i for calls)`. Use the largest node value as
max profit unless `slope > 0` (unbounded). Use `-min(0, node values)` as max
loss unless `slope < 0` (unbounded). A bounded max profit can be negative.

Return zero nodes, exact interpolated crossings for adjacent opposite signs,
and the upper-ray root if it lies strictly beyond the last strike. Represent
flat zero ranges as intervals, including a flat zero tail. Use exact sign
checks for profit bands. Round coordinates at presentation only.

### Mixed-expiry modeled geometry

Use the positive IV of the nearest-to-spot leg among the nearest usable
expiry, including horizons within half a day of that expiry. Break ties in
leg order. Use zero for window sizing when no ATM IV is available.

```text
H = max(t_front, 1/365.2422)
band = max(4*S0*sigma_atm*sqrt(H), 0.02*S0)
pad = 0.25*(Kmax-Kmin) + 0.01*S0
lo = max(0, min(S0-band, Kmin-pad))
hi = max(S0+band, Kmax+pad)
grid = 600 uniform points including endpoints plus all strikes
european_tail_slope = h + sum(s_i*n_i*m_i*exp(-q*t_remaining) for calls)
```

Sample prices in pricing. Core aggregates quantized legs and finds extrema
and crossings over the resulting nodes. Use the exact signed call weights
for tail slope when `q=0`. For European legs with nonzero `q`, use a checked
quantized slope and report the tail indeterminate when its sign is within
quantization error. Report the tail indeterminate for surviving American
calls with nonzero `q` until their tail model is specified.
Treat the modeled extrema as sampled values and report unbounded sides from
a known tail sign. Window max loss can understate loss outside the window.
Report crossings within the sampled interval and an approximate upper-ray
root when supported by the tail. Use linear interpolation and round and
deduplicate modeled roots at presentation. Keep separate profit intervals
from each positive region.

### Chart range and sampling

The range is explicit bounds, a half-width `p` of 0.5% to 20% either side of
spot, or by default a fitted `p`:

```text
p% = clamp(150 * max(abs(x/S0 - 1)), 1, 20), rounded up to 0.1
```

over every strike and breakeven `x`, including interval ends. The response
reports `p`, or none for explicit bounds or no spot. With no range and no spot,
sample zero and the strikes.

Use 400 uniform samples over the range. Include in-range strikes, breakevens,
spot, and model transition samples
`K*exp(-(r-q)*t+k*sigma*sqrt(t))` for
`k = 0, +/-0.25, +/-0.5, +/-1, +/-2, +/-4`. Prefer injected points over
uniform points within `1e-4` of the domain span. Include zero in the Y range
and pad by 8% of its span.

### Greeks

Greeks are European Black–Scholes–Merton at `asOf`, current spot, and scaled IV,
in position dollars: each leg's sign times its total contracts and multiplier,
summed. Delta is per point, gamma the change in delta per point, theta per
calendar day, vega per volatility point, and rho per percentage point of rate.
An expired leg contributes its intrinsic delta only. They are unknown without
spot or a live leg's IV.

### Chance of profit

This is the risk-neutral probability of positive P&L at the front expiry, the
sum of `F(high) - F(low)` over the geometry's profit bands, clamped to
`[0,1]`. A mixed-expiry band that is profitable at the lowest sample extends to
zero. With horizon `T`, read `s(K)` from the front expiry's chain: solve the IV
of each strike's out-of-the-money midpoint with a positive bid, then scale it.
Without at least two, use the front legs' scaled IVs (settling within half a day
of front; IVs at one strike averaged).

Both the IVs and `F` use a dividend yield that puts the forward at the median of
`K+(C_mid-P_mid)*exp(r*T)` over the five pairs nearest spot, unless that is over
25% from spot. The curves do not. Otherwise a wrong rate, dividend or spot makes
puts and calls disagree at spot, which reads as skew there.

Let `w` be a quarter of a standard deviation, `0.25*S0*sigma*sqrt(T)`, with
`sigma` the IV nearest spot. `s(K)` is the least-squares line through the
strikes within `w` of `K` if there are at least three, spanning at least `w`.
Otherwise it is linear between the neighboring strikes, with no slope when they
are closer than `w`. It is flat outside the strikes and clamped to `[0.01,3.0]`.
A narrower slope would read quote noise as skew.

```text
F(K) = N(-d2(K, s(K))) + exp(r*T) * vega(K, s(K)) * s'(K)
```

`vega` is per 1.0 of volatility, `s'` is zero where clamped, `F` is clamped to
`[0,1]`, `F(0)=0`, and `F(infinity)=1`. It is unknown without geometry, spot, a
usable smile, or a positive `T`.

The host uses a front chain for up to 60 seconds, whether read for this or for
the page, and waits up to 3 seconds for one. Same-expiry order previews need no
carry and do not read it. A failed or slow read falls back to the legs.

### Table

A table has an odd 5 to 41 rows of spots evenly spaced over `S0*(1-p)` to
`S0*(1+p)`, highest first with `S0` in the middle, and at most 2 to 16 dates.
Explicit bounds or no spot give no table. Dates are `asOf`, the front expiry,
and between them 09:30 and 16:00 ET on ET weekdays, omitting any within 30
minutes of either end. If too many, keep 16:00 only, then an evenly spaced
subset. Cells use the curves' valuation and terms, so the last column is the
first-expiry curve. A passed front expiry gives no table.

## Test vectors

Use one SPXW structure with multiplier 100 and fees zero unless specified.
Model fixtures use `S0=7378.44`, `asOf=2026-12-24T18:00:00Z`,
front settlement `2026-12-31T21:00:00Z`, and `q=0`. Values are points.
The exact-expiry tests compare roots and extrema as exact values. Pricing
tests use a tolerance of `1e-6` for raw prices and solved IVs and 0.002 point
for the sampled calendar and double-diagonal values after quantization.

### Exact expiry

| Structure | Entry | Fees per unit | Max profit | Max loss | Breakevens |
| --- | --- | --- | --- | --- | --- |
| +7300P, -7330P, -7420C, +7450C | 9.40 credit | 0 | 9.4 | 20.6 | 7320.6, 7429.4 |
| Same iron condor | 9.40 credit | 0.0528 | 9.3472 | 20.6528 | 7320.6528, 7429.3472 |
| +1 7400C, -2 7450C | 2.00 credit | 0 | 52 | Unbounded | 7502 |

Condor without fees, at spots 7300, 7320.6, 7378.44, 7450, yields
`[-20.6, 0, 9.4, -20.6]`. The call ratio at 7450 and 7600 yields `[52, -98]`.

### Settlement

| Contract | As of UTC | Settlement UTC | Milliseconds remaining | Years |
| --- | --- | --- | --- | --- |
| SPXW 261231 | 2026-12-24T18:00Z | 2026-12-31T21:00Z | 615600000 | 0.019507603447794366 |
| SPX 270115 | 2026-12-24T18:00Z | 2027-01-15T14:30Z | 1888200000 | 0.05983472519513535 |
| SPXW 270319 | 2027-03-12T21:00Z | 2027-03-19T20:00Z | 601200000 | 0.019051285238489233 |
| SPXW 261231 | 2026-12-31T21:00Z | 2026-12-31T21:00Z | 0 | 0 |

### Modeled calendar

Short front 7380C at 30.40, long 2027-01-08 7380C at 57.90, debit 27.50,
`r=0`. Solve IVs `0.07581744137544505`, `0.09794789967969023`.
| Spot | Current | First expiry |
| --- | --- | --- |
| 7300 | -6.74342842 | -13.58940526 |
| 7378.44 | 0 | 14.39883411 |
| 7380 | 0.00581885 | 15.17880703 |

### Modeled double diagonal

Short front 7355P (IV .11) and 7405C (.10). Long 2027-01-08 7330P
(.117179) and 7430C (.116965). Debit 28.50, `r=.046195`.
First-expiry value at spot zero is `-60.91290249`.

| Spot | Current | Projected midpoint | First expiry |
| --- | --- | --- | --- |
| 7280 | -11.07238077 | -12.07988776 | -20.46620323 |
| 7355 | 2.54044612 | 9.10172371 | 31.92886858 |
| 7378.44 | 4.02664753 | 11.47792010 | 31.30695147 |
| 7405 | 3.83426689 | 10.89627625 | 34.42410594 |
| 7500 | -9.77879455 | -11.18844481 | -19.28721736 |

With IV scaled by 1.5 and projection at `2026-12-29T21:00Z`, the three curves
give `[29.74504120,50.77092051,79.72484125]` at spot 7378.44.

### Raw European prices

| Side | S | K | t | r | IV | Price |
| --- | --- | --- | --- | --- | --- | --- |
| Call | 7378.44 | 7405 | 7/365.2422 | 0 | .10 | 28.910932534346557 |
| Put | 7378.44 | 7355 | 7/365.2422 | .045 | .11 | 31.412800033466738 |
| Put | 100 | 100 | .5 | .05 | .20 | 4.419719780513873 |
| Call | 105 | 100 | .25 | .05 | 0 | 6.2422199506118545 |
