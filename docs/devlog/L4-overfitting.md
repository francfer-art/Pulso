# L4 · Strategy lab: searching for the best parameter mostly finds luck

## What was built

On every market, the lab now tries 67 variants of three classic rules: moving-average filters from 10 to
300 sessions, 29 average crossovers and 8 momentum lookbacks. That is what most people do with a
backtest: try many settings and keep the best. Pulso then measures how much of the winner's result
survives that search, with four tools from the research literature: sensitivity maps, the Deflated
Sharpe Ratio, the Probability of Backtest Overfitting and a walk-forward test.

## The key idea

**Pick the best using only the past, and see what happens next.** The walk-forward test does exactly
that: every January it chooses the variant with the best Sharpe ratio on all the years so far, holds it
for the year (paying the costs of switching), and moves on. The comparison is over the same years:

```
Market          Best in hindsight   Its Sharpe  Luck threshold  PBO  Walk-forward  Always invested
S&P 500         252-day momentum          0.62            0.49  38%          0.48             0.51
Nikkei 225      50/250 crossover          0.48            0.21  81%         -0.02             0.59
Euro Stoxx 50   50/300 crossover          0.30            0.32  59%          0.02             0.43
Bitcoin         40-day filter             1.41            0.25  34%          0.87             0.78
```

Choosing with the past fell short of simply staying invested on 9 of 11 markets. The **luck threshold**
is the Sharpe ratio the best of 67 skill-less variants would reach by chance:
`√V · ((1 − γ)·Φ⁻¹(1 − 1/N) + γ·Φ⁻¹(1 − 1/(N·e)))`. The **PBO** cuts the history into 16 blocks and,
for each of the 12,870 ways of choosing 8 of them, checks whether the best variant of that half lands in
the bottom half of the other: 50% means the choice carries no information.

## What I learned about Rust, coming from C

1. **Bitmasks work the same, with more help.** The 12,870 splits are the 16-bit masks with eight bits
   set: `for mask in 0u32..(1 << 16)` and `mask.count_ones() == 8`, exactly as in C, with `count_ones`
   compiling to a single POPCNT instruction.
2. **The standard library keeps surprising me.** `std::f64::consts::EULER_GAMMA` exists; clippy flagged
   my hand-typed `0.5772...` as an "approximate constant". Rust still has no inverse normal CDF, so
   Acklam's rational approximation went into `metrics.rs`, tested to 1e-8 against known values.
3. **Borrowing after a partial move.** `report.walk_forward.unwrap()` moved a field out of the struct, so
   the next `&report` didn't compile. `.as_ref().unwrap()` borrows instead: C would have let both happen
   and left me with a half-valid struct.

## Something visual

Each market page has a Sharpe-versus-lookback chart (on the S&P 500 the filter shows a plateau above about
150 sessions, rather than an isolated peak) and a heatmap of every crossover against always invested.
Screenshot: the overfitting table on the Quant analysis overview.

## LinkedIn post draft

> I let my program pick the best trading parameter every year, using only the past. On 9 markets out of
> 11, simply staying invested did better.
>
> Phase 4 of the strategy lab in Pulso, my first Rust project, is about overfitting. On each market it
> tries 67 variants of classic rules (moving averages, crossovers, momentum) and asks how much of the
> winner's result is real:
> • the luck threshold: the Sharpe ratio the best of 67 skill-less rules would show by chance;
> • the Probability of Backtest Overfitting, from 12,870 ways of splitting the history in two;
> • a walk-forward test: choose the best each January with past data only, then measure the next year.
>
> Nikkei: best variant in hindsight Sharpe 0.48; choosing with the past gave −0.02, against 0.59 for
> staying invested. Bitcoin was the one market where the trend rules held up.
>
> Rust detail: the 12,870 splits are just 16-bit masks with eight bits set, and count_ones() is a single
> CPU instruction.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #QuantitativeFinance #Overfitting
