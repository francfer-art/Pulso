# L5 · Strategy lab: 110,000 alternative histories, on every core

## What was built

A backtest tells one story: the history that happened. Pulso's lab now asks how each rule would have fared
in thousands of other histories that look like the real one, and how it compares with pure chance. For
every rule on every market it builds 2,000 alternative histories from blocks of real days, and runs 1,000
"monkeys": random rules that spend the same time in the market and trade as often as the real one. The
results are ranges instead of single numbers, histograms on each market's page, and two tables on the
overview. The whole simulation runs in parallel, in about two and a half seconds.

## The key idea

**Two different questions, finally separated.** On the S&P 500 since 1988, the 200-day filter:

```
Rule              CAGR 5-95%        Ahead of always invested   Beats random rules
Always invested   +6.9% to +15.6%
200-day filter    +5.7% to +12.2%   12% of histories           92%
```

Its timing is far better than chance (it beats 92% of random rules with the same exposure), and yet it
trails always invested in 88% of the histories, because being out of a rising market costs more than
the falls it avoids. Bitcoin is different: its trend rules beat 95-100% of random rules and were ahead in
about half the histories or more.

The **stationary bootstrap** (Politis and Romano) glues together runs of consecutive real days starting at
random places, with random lengths of 20 sessions on average: runs keep calm and stormy weeks intact,
random lengths keep the statistics stable. The rule and always invested are resampled **on the same
days**, so every history is a fair duel.

## What I learned about Rust, coming from C

1. **A random generator in ten lines.** SplitMix64 is the same code in C and Rust, except Rust makes
   the intended overflow explicit (`wrapping_add`, `wrapping_mul`); a test checks it against the
   reference sequence. To draw a number below `n` without `%` and its bias: `(x as u128 * n) >> 64`.
2. **Threads without fear.** `std::thread::scope` lets worker threads borrow the market data directly
   (no `Arc`, no copies), and the compiler proves they only read it, so no mutex is needed. Work is
   handed out with an `AtomicUsize` counter, C's `atomic_fetch_add`. Results only go back into the
   shared structure after all threads have joined: writing during the scope does not compile.
3. **Reproducible parallelism.** Every scenario has its own seed, derived from the market, the rule and
   the scenario number. A test checks that the parallel run gives exactly the same numbers as a
   sequential one.

## Something visual

Each market page has a histogram per rule of "CAGR minus always invested" over the 2,000 histories, blue
where the rule came out ahead and red where it did not. Screenshot: the S&P 500's Monte Carlo section.

## LinkedIn post draft

> My trading rule beat 92% of random monkeys. It still lost to doing nothing in 88% of alternative
> histories.
>
> Phase 5 of the strategy lab in Pulso, my first Rust project: Monte Carlo. For every rule and market:
> • 2,000 alternative histories, glued together from blocks of real days (a stationary bootstrap);
> • 1,000 random rules with the same time in the market and number of trades.
>
> S&P 500 since 1988, the classic 200-day average filter: its timing is clearly better than random, yet
> staying invested ended ahead in 88% of the histories. Good timing and good returns are different
> questions.
>
> Rust detail: 110,000 simulations run on all CPU cores in about 2.5 seconds. Scoped threads borrow the
> data directly, and the compiler proves there are no data races, so there isn't a single mutex. Each
> scenario has its own seed, so results are identical on 1 thread or 16.
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #MonteCarlo #QuantitativeFinance
