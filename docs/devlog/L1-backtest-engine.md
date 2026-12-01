# L1 · Strategy lab: an honest backtest engine

## What was built

Pulso has a second part now: a lab that asks "how would a simple, well-known rule have behaved in the
past?". The first piece is the engine that turns a rule's decisions into day-by-day results, charging
trading costs and paying interest on uninvested cash. It works on total-return data, dividends included,
and only on broad markets (indices, commodities, bonds, Bitcoin), not on hand-picked stocks. For now it
compares buy & hold with a classic trend rule: be invested only while the price is above its 200-day
average.

## The key idea

**Most backtests are wrong in quiet ways.** The engine is built around the ones that are easy to miss:

- **Look-ahead.** A decision taken at today's close is executed at tomorrow's close. A test changes every
  price and decision after day 5 and checks that days 0-4 come out identical, to the bit.
- **Drift.** A 60/40 portfolio does not stay 60/40: after a rally it is 62/38. Rebalancing costs money.
- **Costs.** 10 basis points (0.10%) per unit traded. A test checks that costs never improve a result.
- **Cash is not zero.** Out of the market, money earns the T-bill rate, accrued per calendar day
  (`c = yield × days / 360`).
- **Dividends.** Price indices leave out roughly 2% a year for stocks and 3-4% for bonds, which flatters
  any rule that spends time in cash. The lab uses total-return series (`^SP500TR`, ETFs).
- **Survivorship.** Single stocks were chosen today, knowing how they did. The configuration refuses to
  put them in the lab.

The data needed care too: the T-bill yield was negative in March 2020, one Nikkei ETF has a broken
dividend adjustment in Yahoo's data (a negative price), and the copper ETF has two one-day bad prints
(−33% then +50%), which a narrow, logged filter removes in memory.

## What I learned about Rust, coming from C

1. **`Option<Vec<f64>>` for "no decision today".** In C it would be a nullable pointer that is easy to
   forget to check. Here the compiler makes every caller handle `None`.
2. **`partition_point`** is a binary search that returns a boundary ("how many yields are dated on or
   before this day") instead of a found/not-found pointer.
3. **An `enum Values { Prices, Rates }` instead of a `bool` flag**: `refresh_full(..., Values::Rates)`
   reads clearly at the call site; `refresh_full(..., true)` would not.

## Something visual

```
Asset     Data      Since         Rule                        CAGR  Volatility  Max drawdown  In market  Trades
S&P 500   ^SP500TR  Oct 14, 1988  Buy & hold                +11.3%       17.9%        -55.3%       100%       1
                                  200-day filter             +8.9%       11.8%        -23.5%        79%     227
                                  200-day filter, no costs   +9.6%       11.8%        -21.9%        79%     227
                                  Cash (T-bills)             +3.0%        0.2%          0.0%         0%       0
```

Across 11 markets the pattern repeats: the filter usually earned less than buy & hold, with lower
volatility and smaller drawdowns, and costs took 0.7-1.1 points a year. Bitcoin was the exception
(+62% vs +60%). One rule, one parameter, in-sample: nothing here says it "works". Measuring that honestly
is what the next phases are for.

## LinkedIn post draft

> A backtest that ignores dividends, costs or what you could have known at the time will lie to you.
>
> I've started a "strategy lab" in Pulso, my first Rust project. Step one is an engine built around the
> quiet mistakes:
> • decisions at today's close are executed at tomorrow's close, and a test proves the future never
>   changes the past;
> • every trade pays costs, and idle cash earns T-bill interest;
> • total-return data, because price indices leave out dividends;
> • no hand-picked stocks, because choosing today's winners inflates any backtest.
>
> First result, S&P 500 since 1988: buy & hold +11.3% a year (worst fall −55%). The classic "200-day
> average" filter: +8.9% a year (worst fall −23.5%). Less return, much smaller falls, and trading costs
> took 0.7 points a year.
>
> Is that skill or luck? One rule, one parameter, one history: impossible to say yet. That question is
> what the next phases are about: overfitting tests, the Deflated Sharpe Ratio and Monte Carlo.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #QuantitativeFinance
