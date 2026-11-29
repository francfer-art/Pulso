# 01 · Local data and first metrics: reading prices and computing returns

## What was built

Pulso can now read price history from simple CSV files and answer a basic question for each asset:
how much has it gone up or down over the last day, week, month, year to date and year? The results are
printed as a tidy table in the terminal. There's no real market data yet (that's the next phase), so for
now it reads two small hand-made test files. When a file is broken, Pulso says exactly which line is
wrong and carries on with the other assets instead of crashing.

## The key idea

**A simple return is a ratio, not a difference:**

```
R = P_end / P_start - 1
```

Going from 100 to 106.10 is `106.10 / 100 - 1 = +6.1%`. Ratios let you compare a $100 asset with a
6,000-point index. And when there isn't enough history to compute a period, the honest answer is
"not available", not a made-up number. In Rust that's built into the return type:

```rust
pub fn return_over_sessions(closes: &[f64], sessions: usize) -> Option<f64> {
    let last = closes.len().checked_sub(1)?;   // empty series → None
    let base = last.checked_sub(sessions)?;    // not enough history → None
    simple_return(closes[base], closes[last])
}
```

Periods longer than a day use calendar dates ("the close on or before 7 days ago"), so "1 week" means
the same for stocks, which trade 5 days a week, and for crypto, which trades 7.

## What I learned about Rust, coming from C

1. **Unsigned underflow is opt-out, not a trap.** In C, `size_t last = n - 1;` with `n == 0` silently
   becomes a huge number. `checked_sub` returns `None` instead, and `?` turns that into an early
   return, with no `if` at all.
2. **Errors are a tagged union you can't misread.** `enum DataError { BadDate { line, value }, ... }`
   is C's `struct { tag; union {...} }`, except the compiler makes me handle every variant and never
   lets me read the wrong one.
3. **Ownership replaces "who frees this?" comments.** `Series::new(dates, closes)` takes the vectors
   by value. After the call they belong to the `Series`, and the compiler rejects any later use. No
   `free`, no double free.

## Something visual

```
$ cargo run
pulso v0.1.0 - daily market thermometer

Returns from tests/fixtures/

Asset    Date             Close      1D      1W   1M  YTD   1Y
-------  ------------  --------  ------  ------  ---  ---  ---
falling  Jan 15, 2026  2,318.95  -1.38%  -3.19%  n/a  n/a  n/a
sample   Jan 15, 2026    106.10  +2.12%  +3.01%  n/a  n/a  n/a
```

The test files only cover two weeks, so 1M, YTD and 1Y are correctly shown as `n/a`.

A broken file doesn't stop the run:

```
warning: skipping demo/broken.csv: line 3: 'oops' is not a valid closing price
```

40 unit tests, all with hand-computed expected values.

## LinkedIn post draft

> "n/a" might be the most honest output my program prints.
>
> Phase 1 of Pulso, my first Rust project, is done. It reads price history from CSV files and
> computes returns over a day, a week, a month, year to date and a year, printed as a table in the
> terminal.
>
> The formula is simple: end price / start price − 1. The interesting part was what to do when the
> data isn't there. With only two weeks of history, there's no "1 year return". In C I'd return -1
> or NaN and hope every caller checks. In Rust the function returns Option<f64>: either Some(value)
> or None, and the compiler won't let me use the number without handling the "None" case.
>
> Three things that clicked, coming from C:
> • checked_sub: subtracting 1 from an empty length gives None instead of wrapping to a huge number.
> • Error types are tagged unions the compiler won't let you misread.
> • Ownership: when a function takes a vector, it's gone from the caller. No "who frees this?".
>
> 40 unit tests, all checked against numbers I worked out by hand. Next: downloading real market
> data.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #CProgramming
