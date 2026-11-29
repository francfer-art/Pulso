# 06 · Correlations, market regime and a summary written by rules

## What was built

The home page now answers its main question at a glance: is the market **Calm, Normal, Tense or
Stressed**? A gauge shows the answer, and right below it are the three numbers that produced it. Next to
it, a short "Today in brief" text describes the day in plain English: unusual moves, extreme volatility,
drawdowns, the month's best and worst assets. A heatmap shows how the assets move together. Every day's
numbers are also saved as a small JSON file, so changes like "the regime moved from Normal to Tense"
can be described.

## The key idea

**A regime with no black box.** Three signals, each scored 0-3:

| Signal | 0 | 1 | 2 | 3 |
|---|---|---|---|---|
| Risk assets above their 200-day average | ≥ 70% | ≥ 50% | ≥ 30% | < 30% |
| Median volatility percentile | < 50 | < 75 | < 90 | ≥ 90 |
| VIX percentile | < 50 | < 75 | < 90 | ≥ 90 |

Average score < 0.75 Calm, < 1.5 Normal, < 2.25 Tense, else Stressed. Today: 1 of 5 risk assets above
their average (3 pts), median volatility percentile 89 (2 pts), VIX percentile 82 (2 pts), so a score of
2.33: **Stressed**.

**A summary that can't give advice.** The text comes from fixed templates and rules, with no AI. A test
generates it for many extreme scenarios and fails if it ever contains "buy", "sell", "opportunity",
"you should"... And `pulso build` runs the same check before publishing and refuses to publish if it finds
one.

## What I learned about Rust, coming from C

1. **Snapshot tests.** The summary for a fixed test market is stored in a text file. If a code change
   alters the wording, the test fails and shows the diff. Updating it is a deliberate act
   (`PULSO_UPDATE_SNAPSHOTS=1 cargo test`), reviewed in git.
2. **Slice patterns.** `match parts { [] => …, [one] => …, [init @ .., last] => … }` builds
   "a, b and c" by matching on the shape of the list, with no index arithmetic.
3. **Let chains (Rust 2024):** `if let Some(d) = change && d.abs() > best { … }` combines pattern
   matching and a condition in one `if`. Clippy suggested it.

## Something visual

```
Regime: Stressed
  Volatility is in the top 10% of the last 10 years for 4 of 8 assets, highest for Nasdaq 100 (98th percentile).
  Overall, the market regime is Stressed: 1 of 5 risk assets is above its 200-session average,
  the median volatility percentile is 89 and the VIX is at its 82nd percentile.
  The deepest drawdown belongs to US long-term Treasuries (TLT), 52.6% below its all-time high.
  Closest to its all-time high: IBEX 35, 4.1% below it.
```

Correlation heatmap: S&P 500 / Nasdaq 0.96; S&P 500 / Gold went from 0.21 to 0.56 in a year.
Screenshot: `docs/screenshots/home-light.png`.

## LinkedIn post draft

> I wrote a test that fails if my program ever says "buy".
>
> Phase 6 of Pulso, my first Rust project, adds a market "regime": Calm, Normal, Tense or Stressed. It
> isn't a black box. It's three numbers with published thresholds:
> • how many stock indices and crypto trade above their 200-day average,
> • how high volatility is versus the last 10 years,
> • where the VIX stands in its own history.
> Today: 1 of 5 above their average, volatility at the 89th percentile, VIX at the 82nd, so Stressed.
>
> Next to it, a short summary written by fixed rules (no AI), from the most relevant fact to the least.
>
> The part I'm proudest of is a guardrail. A test generates the summary for extreme scenarios and fails if
> the text contains "buy", "sell", "opportunity" or "you should". The build runs the same check and
> refuses to publish otherwise. Describing is fine. Advising is not my job.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #Markets
