# L3 · Strategy lab: a catalogue of rules, portfolios, and a test of Pulso itself

## What was built

The lab now runs a catalogue of well-known rules instead of one. Five single-market rules of different
speeds (200-day and 50-day average filters, a 20/50 crossover, 21-day momentum and a 15% volatility
target) run on every market. Four portfolio rules split money among several markets: 60/40, risk parity,
cross-asset momentum and dual momentum. The Quant analysis section shows where every rule stands today,
every decision of the last 30 days, and one page per market and per portfolio. And it answers a question
about Pulso itself: does the thermometer's Calm/Stressed regime tell us anything about what comes next?

## The key idea

**Rules are data, and the regime is tested with its own code.** The catalogue lives in `strategies.toml`:

```toml
[[strategy]]
kind = "volatility_target"   # weight = 15% / recent volatility, at most 100%
target = 0.15
window = 20
```

Each `kind` is a Rust `enum` variant carrying its own parameters, read by serde, and turned into a
`Box<dyn Strategy>`. To test the regime, the home page's rules were recomputed for every session since
1988, using the very same functions as the home page (a test checks the last day matches), and then the
S&P 500's next month was measured after each regime:

```
Regime     Days  Next month      95% interval  Next-month volatility
Calm      5,714      +0.89%  +0.50% to +1.27%                  11.8%
Stressed  1,187      +1.55%  -0.30% to +3.39%                  28.0%
```

The regime describes **risk**, not return: volatility after a Stressed day was more than twice as high,
while the average return cannot be told apart. Consecutive days share most of their next month, so the
intervals count only one independent observation per 21 days.

## What I learned about Rust, coming from C

1. **`enum` with data vs a tagged `union`.** `StrategySpec::VolatilityTarget { target, window, .. }` is
   C's `struct { int kind; union { ... } u; }`, except the compiler guarantees the tag and the fields
   match, and `#[serde(tag = "kind")]` parses it from TOML with no hand-written code.
2. **Trait objects vs function-pointer tables.** `Vec<Box<dyn Strategy>>` is a list of rules with
   different parameters behind one interface. A missing method is a compile error, not a NULL pointer.
3. **Refactoring for one source of truth.** Pulling `breadth_signal`, `percentile_signal` and `combine`
   out of `regime::assess` let the historical study call the same code. The compiler pointed at every
   place to update.

## Something visual

S&P 500 since 1988, with costs:

```
Rule                    CAGR   Cost drag  Max drawdown  Sharpe  95% interval
Always invested       +11.3%                   -55.3%    0.52   0.20 to 0.84
200-day filter         +8.9%      -0.7%        -23.5%    0.53   0.21 to 0.85
50-day filter          +4.6%      -1.8%        -32.9%    0.20  -0.12 to 0.52
21-day momentum        +4.5%      -2.5%        -38.7%    0.19  -0.13 to 0.50
15% volatility target +10.0%      -0.1%        -43.9%    0.57   0.25 to 0.89
```

Faster rules give fresher entries and exits, and pay for it: 885 changes of position cost the 21-day
momentum rule 2.5 points a year. No portfolio rule beat equal weights of its own markets with any
statistical confidence. Screenshots: the Quant analysis overview and the risk parity page.

## LinkedIn post draft

> I tested my own market thermometer against 38 years of data. It predicts risk, not returns.
>
> Pulso, my first Rust project, labels each day Calm, Normal, Tense or Stressed. In the strategy lab I
> recomputed that label for every day since 1988, with the same code as the live site, and measured what
> the S&P 500 did the following month:
> • after Calm days: average volatility 11.8%
> • after Stressed days: 28.0%
> • average returns: indistinguishable once you account for overlapping months.
>
> The lab now runs 5 single-market rules and 4 portfolios (60/40, risk parity, momentum), all with costs,
> dividends and no hindsight. Lesson so far: faster rules give fresher signals and pay for them in costs;
> none of the portfolios beat simply holding the same markets in equal parts with any confidence.
>
> Rust detail: each rule is an enum variant with its parameters, read straight from a TOML file.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #QuantitativeFinance
