# 03 · Full metrics: volatility, trend, drawdown and unusual moves

## What was built

Pulso now measures more than "up or down". For every asset it computes how much prices are swinging
(volatility), whether that is high or low compared with the last ten years (percentile), the direction
of the long-term trend, how far the asset is below its all-time high (drawdown) and whether today's
move was unusually large. Every metric is a small function of a few lines, written by hand and
checked against values worked out on paper.

## The key idea

**Volatility, the standard way:**

```
r_t       = ln(P_t / P_{t-1})                       daily log return
σ_daily   = sample standard deviation of the last 20 r_t
σ_annual  = σ_daily × √252                          (√365 for crypto)
```

Why `√252`? If daily returns were independent, variances would add up over the 252 trading days of a
year, so the standard deviation grows with the square root of time. 1% a day is roughly 16% a year.

**Unusual move:** `z = today's return / σ of the previous year's daily returns`. `|z| ≥ 2` is flagged.
The year *before* today is used so that a huge move does not shrink its own score.

**Drawdown:** `P_t / max(P_0..P_t) − 1`. It is always ≤ 0, and it answers the question "how much would
someone who bought at the top be down today?".

## What I learned about Rust, coming from C

1. **`windows(2)` instead of index arithmetic.** `closes.windows(2).map(|w| (w[1] / w[0]).ln())`
   walks over overlapping pairs, so there's no `i - 1`, no off-by-one and no bounds to get wrong.
2. **Clippy as a teacher.** It rewrote `.filter_map(|r| sample_std_dev(r))` to
   `.filter_map(sample_std_dev)`. A function name is a value, as a function pointer is in C.
3. **`#[expect(dead_code)]` keeps a promise.** Code written now and used in a later phase is marked
   "expected to be unused". The day it gets used, the compiler fails until I remove the marker, so
   nothing stays forgotten.

## Something visual

```
Asset                          Vol 20d  Pctl  Trend      vs SMA200  Drawdown   Max DD  Since high
S&P 500                          32.5%    97  Sideways      -0.77%    -6.67%  -56.78%        52 d
Nasdaq 100                       48.3%    98  Sideways      -4.88%   -14.41%  -82.90%        52 d
Gold                             36.8%    98  Downtrend    -17.58%   -31.57%  -44.36%       302 d
US long-term Treasuries (TLT)    11.9%    49  Downtrend     -3.25%   -52.63%  -55.06%      2306 d
Bitcoin                          45.9%    37  Downtrend    -16.30%   -51.95%  -83.40%       419 d
```

The historical maximum drawdowns match known history: −57% for the S&P 500 in 2007-09, −83% for the
Nasdaq after the dot-com bubble, −83% for Bitcoin in 2018.

## LinkedIn post draft

> Someone who bought long-term US Treasuries at their 2020 peak is still down 52%, six years later.
>
> That's one line of output from Phase 3 of Pulso, my first Rust project. It now computes, for nine
> assets: volatility and how it compares with the last 10 years, the long-term trend, the distance
> from the all-time high, and whether today's move was statistically unusual.
>
> The math is old and simple:
> • Volatility = standard deviation of daily log returns × √252 (trading days per year).
> • Drawdown = price / highest price so far − 1.
> • Unusual move = today's return / typical daily move over the past year. Beyond ±2, it's flagged.
>
> Each is a few lines of Rust over a slice of f64, tested against numbers I computed by hand and
> against properties: drawdown is never positive, volatility never negative, correlation always
> between −1 and 1.
>
> Coming from C, the nicest surprise was slices and iterators: closes.windows(2) gives overlapping pairs
> without a single index, so off-by-one errors become hard to write.
>
> Descriptive, not advice. Next: turning this into a website.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #QuantFinance
