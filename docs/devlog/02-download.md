# 02 · Download: real market data, one request per asset per day

## What was built

Pulso now downloads real daily closing prices for nine assets: four stock indices, gold, US Treasuries,
EUR/USD, Bitcoin and the VIX. The first run fetched everything available, back to 1970 for the
S&P 500. Every later run only asks for the last few days. The history is stored as plain CSV files in
the repository, so anyone can inspect or reuse it. If one download fails, the others carry on, and the
failed asset is marked as "stale" instead of breaking the whole run.

## The key idea

**The provider is a trait.** The rest of the program never talks to Yahoo directly, only to this
interface:

```rust
pub trait PriceSource {
    fn name(&self) -> &str;
    fn daily_closes(&self, ticker: &str, from: NaiveDate, to: NaiveDate)
        -> Result<Series, SourceError>;
}
```

Yahoo is one implementation. The tests use a fake one that fails on purpose, to check the retry logic
(wait 2 s, 4 s, 8 s) and that a failed download never overwrites good data. Swapping providers later
means writing one new `impl`, without touching anything else.

**The bug I almost shipped:** Yahoo stamps daily bars at local midnight but converts the whole history
with *today's* UTC offset. Summer bars for gold and EUR/USD landed at 23:00 the previous day, which
produced 534 "weekend" trading days and a duplicate date. Shifting timestamps by 2 hours before taking
the date fixed all nine assets, and a test now pins that case.

## What I learned about Rust, coming from C

1. **Traits are function-pointer tables the compiler checks.** In C I'd write
   `struct price_source { const char *(*name)(void *); int (*fetch)(void *, ...); void *ctx; }`.
   A Rust trait is the same idea, but a missing or mistyped method is a compile error, and the
   `&dyn PriceSource` "context pointer" is handled for me.
2. **`#[derive(Deserialize)]` writes the JSON parser.** I describe the parts of Yahoo's answer I need
   as structs, and serde generates the parsing code at compile time. Unknown fields are ignored,
   missing ones are errors.
3. **`Cell` for counting inside `&self`.** The fake source in the tests must count calls through a
   read-only reference. `Cell<u32>` allows that mutation in a controlled, single-threaded way, with no
   casting away `const`.

## Something visual

```
$ pulso update
Updating 9 assets from Yahoo Finance...
  sp500        ok      +14349 rows (14349 total, last 2026-11-27)
  ...
  bitcoin      warning: 2020-03-12 moved -37.2% in one day; check for a data error
Done: 9 ok, 0 failed.

$ pulso build
Asset                          Date              Close      1D      1W       1M      YTD       1Y  Data
S&P 500                        Nov 27, 2026   7,297.49  +1.60%  +5.60%   -5.50%   +6.60%   +7.12%  ok
Gold                           Nov 27, 2026   3,639.60  +2.94%  +3.53%  -10.68%  -16.16%  -12.62%  ok
EUR/USD                        Nov 27, 2026     1.0972  +0.02%  +0.02%   -1.80%   -6.60%   -5.43%  ok
Bitcoin                        Nov 29, 2026  59,937.92  +1.04%  -2.00%  -22.93%  -31.51%  -34.03%  ok
```

## LinkedIn post draft

> My program said gold traded on 534 Saturdays. It didn't.
>
> Phase 2 of Pulso, my first Rust project: downloading real market data. Nine assets, from the S&P 500
> (back to 1970) to Bitcoin and the VIX, stored as plain CSV files and updated incrementally, one small
> request per asset per day.
>
> The surprise was time zones. The data provider stamps each daily price at local midnight, but applies
> today's UTC offset to the whole history. Every summer price landed at 23:00 the day before, so half
> the history moved to the wrong date. A two-hour shift fixed it, and a test now guards that exact case.
>
> Rust things that clicked, coming from C:
> • A trait is a table of function pointers the compiler checks for me. The data provider is one, so
>   tests can plug in a fake that fails on purpose to check retries.
> • serde generates the JSON parser from a struct definition. No hand-written strcmp chains.
> • If one asset fails, the others carry on. The failed one is marked "stale" instead of crashing the run.
>
> Lesson: always look at your data before trusting it.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #DataEngineering
