# L2 · Strategy lab: how much a backtest result can be trusted

## What was built

Every rule in Pulso's lab now comes with a second set of numbers: return per unit of risk (Sharpe,
Sortino, Calmar), how painful the falls were (Ulcer index), how much it trades, its best and worst years,
and above all **how uncertain all of that is**. Each Sharpe ratio is shown with a 95% interval and with
the probability that the true value is above zero. The page also says how the 200-day filter's stays in
the market went: how many ended with a gain, how long they lasted.

## The key idea

**A Sharpe ratio is an estimate, and it comes with an error bar.** With `SR` the daily Sharpe ratio, `n`
days, skewness `γ3` and kurtosis `γ4` of the daily returns (Mertens 2002; Bailey & López de Prado 2012):

```
σ(SR) = √((1 − γ3·SR + (γ4 − 1)/4 · SR²) / (n − 1))
PSR   = Φ(SR / σ(SR))      // probability that the true Sharpe is above 0
```

Fewer days, more large losses than gains (negative skew) and fat tails all widen the interval. On the
S&P 500 since 1988:

```
Rule                      Sharpe   95% interval  P(Sharpe>0)  Calmar  Ulcer  Worst year
Always invested             0.52   0.20 to 0.84        > 99%    0.20  13.5%  -37.0% 2008
200-day filter              0.53   0.21 to 0.85        > 99%    0.38   8.6%  -18.0% 2022
```

The filter earned less per year (+8.9% vs +11.3%), but its return *per unit of risk* is the same, its
worst year was half as bad, and the two intervals are almost identical: 38 years of data cannot tell them
apart on Sharpe. On copper, the filter's interval runs from −0.61 to 0.43: no evidence of anything.

## What I learned about Rust, coming from C

1. **No `erf` in the standard library.** C has `erf()` in `<math.h>`; Rust's `f64` doesn't. The normal
   CDF uses a 10-coefficient Chebyshev approximation (Numerical Recipes), written with `fold` as Horner's
   rule and tested against known values to 1e-7.
2. **`then_some` / `then` turn a condition into an `Option`.** `(m2 > 0.0).then_some((m2, m3, m4))`
   returns `None` for a series with no variance, instead of dividing by zero and returning `NaN` like C
   would, silently.
3. **`match` on `last_mut()`** to group returns by calendar year: `Some((y, g)) if *y == year => *g *= 1.0 + r`
   updates the last group in place, with no index arithmetic.

## Something visual

The "Risk-adjusted return and uncertainty" table on the Quant analysis page, for each of 11 markets, and
the second table of `pulso lab`. A test caught my own mistake: I expected 2021's return in a test to be
−10%, but the +10% move closed on Jan 1, 2021; the −10% belonged to 2022.

## LinkedIn post draft

> 38 years of S&P 500 data can't tell two strategies apart. Here's the maths that says so.
>
> In Pulso, my first Rust project, the strategy lab now reports every Sharpe ratio with an error bar.
> A Sharpe ratio measured on a finite history is an estimate; its standard error depends on how many
> days you have, and on how lopsided (skew) and fat-tailed (kurtosis) the returns are.
>
> S&P 500 since 1988, total return, with costs:
> • always invested: Sharpe 0.52 (95% interval 0.20 to 0.84), worst year −37%
> • 200-day average filter: Sharpe 0.53 (0.21 to 0.85), worst year −18%
>
> Same return per unit of risk, very different ride, and intervals that overlap almost entirely. On
> copper, the filter's interval is −0.61 to 0.43: no evidence either way.
>
> Rust detail: there's no erf() in the standard library, so the normal CDF is a 10-coefficient
> approximation tested to 1e-7.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #QuantitativeFinance #Statistics
