# L6 · Strategy lab: from a preview to a real section of the site

## What was built

The Quant analysis section is no longer a preview. It opens with "The lab in brief": five sentences,
written by fixed rules, that sum up every market. Each rule now has its own page showing how it did on
all eleven markets at once, with a forest plot of its Sharpe ratio and uncertainty next to always
invested. Each market page gained a chart of every rule's falls from its highs. The lab has its own
methodology page, including a section on what it cannot tell. And the home page carries one sentence
from the lab, linking to it.

## The key idea

**One picture per question.** A forest plot puts, for every market, the rule's Sharpe ratio (a dot), its
95% interval (a line) and always invested's Sharpe ratio (a hollow diamond) on one axis. For the 200-day
filter, the diamond sits inside the line on all 11 markets: the data cannot separate the two on risk-
adjusted return, even though the filter had smaller falls on 10 of them.

The lab in brief, today:

```
On 6 of 11 markets, always invested had the highest yearly return (CAGR) of all 7 rules, after costs.
Picking the best of 67 rule variants every January, using only the past, ended with a lower Sharpe
ratio than always invested on 9 of 11 markets.
After Stressed days, the S&P 500's volatility over the next month averaged 28%, against 12% after Calm
days; average returns could not be told apart.
```

## What I learned about Rust, coming from C

1. **Templates as a compile-time contract.** Moving whole sections between pages meant moving fields
   between structs. Askama turns every `{{ field }}` into a field access, so a section moved to a page
   that lacked its data simply did not compile, and the compiler listed what was missing.
2. **One function, two behaviours, no duplicated code.** The drawdown chart reuses the line chart with
   a `bool` switch inside a private function, while the public API exposes two clearly named functions
   (`line_chart_with_markers`, `drawdown_lines_chart`), much like a static helper in a C file.
3. **Closures that borrow from the surroundings.** `count(&|rule, bench| ...)` takes a predicate as a
   trait object, so the same counting code answers "higher Sharpe?", "higher CAGR?" and "smaller fall?".

## Something visual

The 200-day filter's page: a forest plot of eleven markets, and a table with where the rule stands on
each of them today. Screenshot: `quant/rule-200-day-filter.html`.

## LinkedIn post draft

> One chart that says "we can't tell": the forest plot.
>
> In Pulso, my first Rust project, every trading rule in the strategy lab now has a page that shows it on
> 11 markets at once: its Sharpe ratio (dot), its 95% interval (line) and the "always invested"
> benchmark (diamond).
>
> For the classic 200-day average filter, the diamond falls inside the line on all 11 markets. On
> risk-adjusted return, decades of data cannot separate the rule from simply staying invested, even
> though the rule's falls were smaller on 10 of them.
>
> The section is out of preview: a rule-based summary of the whole lab, a page per rule, drawdown charts,
> and a methodology page with a section on what the lab cannot tell (taxes, real spreads in a crash,
> markets chosen with hindsight).
>
> Hypothetical backtests. Past results do not predict future results.
>
> #Rust #RustLang #LearningInPublic #DataVisualization #QuantitativeFinance
