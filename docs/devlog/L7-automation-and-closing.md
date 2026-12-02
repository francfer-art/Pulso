# L7 · Strategy lab: running itself every day, and a look back

## What was built

The strategy lab now runs on its own every weekday, with the rest of Pulso: after the US close, a
scheduled trigger downloads the new prices, recomputes every backtest, overfitting check and Monte Carlo
simulation, and publishes the site. Each day also leaves a small record of where every rule stood and how
it scored (`data/lab/YYYY-MM-DD.json`), so its evolution can be followed later. A snapshot test runs the
whole lab on a synthetic market and fails if any number changes unintentionally. And the section got its
own preview image for when it is shared.

## The key idea

**Reproducible by construction.** Everything the lab publishes depends only on the data: seeded random
numbers (one stream per scenario), results that do not depend on how many threads run them, numbers
rounded to four decimals in the record, and no timings inside it. Rebuilding the same day gives a
byte-identical file, so the daily data commit only contains real changes. The timings go to the log:

```
Strategy lab: 11 markets and 4 portfolios. Backtests and overfitting checks 0.6 s,
Monte Carlo 2.2 s on 8 threads, regime study 0.1 s.
```

## What I learned about Rust, coming from C

1. **Determinism is a design choice, not luck.** Floating-point code, threads and random numbers are the
   usual sources of "works on my machine". Giving each scenario its own seed and collecting results by
   index made parallel and sequential runs identical, and a test keeps it that way.
2. **`#[cfg(test)] mod snapshot_test;`** compiles a whole module only for tests: the synthetic market
   generator never reaches the release binary, like an `#ifdef TEST` that the compiler also type-checks.
3. **Serde for free.** `#[derive(Serialize)]` on the record structs is all it takes to write the daily
   JSON; the rounding happens before, in plain functions.

## Something visual

The Quant analysis section, in numbers: 22 pages, 11 markets, 5 single-market rules, 4 portfolios,
67 variants per market for the overfitting checks, about 110,000 Monte Carlo simulations a day, all
written by hand in Rust with no data or math crates. Screenshot: `static/og-quant.png`.

## What the lab found

- Always invested had the highest yearly return on 6 of 11 markets, after costs.
- Trend rules often reduced the worst falls (the 200-day filter on 10 of 11 markets) but, on risk-adjusted
  return, the data cannot tell them apart from staying invested.
- Picking the best of 67 variants every year with only the past fell short of always invested on 9 of 11
  markets: searching for the best parameter mostly finds luck.
- Good timing and good returns are different questions: the 200-day filter beat 92% of random rules on
  the S&P 500 and still trailed always invested in 88% of alternative histories.
- Pulso's own thermometer describes risk, not returns: after Stressed days, next-month volatility was more
  than twice as high as after Calm days, while average returns could not be told apart.

## LinkedIn post draft (closing the series)

> Seven phases later, my strategy lab in Rust has one main finding: most of what looks like skill in a
> backtest is luck.
>
> Pulso started as a daily market thermometer, my first Rust project. Its strategy lab now runs every
> weekday on its own, on 11 markets:
> • an honest engine: costs, dividends, interest on cash, no hindsight (and tests that prove it);
> • 5 classic rules and 4 portfolios, each with a confidence interval, not just a number;
> • 67 variants per market to measure overfitting, with the Deflated Sharpe Ratio and the Probability of
>   Backtest Overfitting;
> • about 110,000 Monte Carlo simulations a day, on every CPU core, reproducible to the last digit.
>
> What it found: staying invested had the highest return on 6 of 11 markets; choosing the "best"
> parameter every year with past data fell short on 9 of 11; and my own thermometer turned out to
> describe risk, not returns.
>
> Coming from C, the lesson I keep is how much the Rust compiler did: from catching a missing field in an
> HTML template to proving that threads could share data without a single mutex.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #QuantitativeFinance #Backtesting
