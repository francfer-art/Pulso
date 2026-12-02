# Pulso: a daily market thermometer, written in Rust

> Working name: `pulso` (Spanish for "pulse"). If you rename it, also rename the crate in `Cargo.toml`.

## What this project is

A **static website that updates itself every day** with a market "thermometer": how volatility, trend,
drawdowns from highs and correlations look for a handful of assets, plus a **plain-language summary**
of whether the market is calm or under stress.

- All the analysis is done in **Rust**: data download, calculations, SVG charts and HTML generation.
- It runs daily on **GitHub Actions** and is published on **GitHub Pages**, behind **Cloudflare**.
  No server and no database: zero hosting cost (only the custom domain).
- The content is **educational and descriptive**. It does **not** give investment recommendations.

Goals, in order of priority:
1. **Learn Rust** with a real project. The author comes from **C** and **this is their first Rust project**.
2. Build something **useful and public**: a website anyone can check daily.
3. **Share the process on LinkedIn** as a series of posts (see "Development log").

Later, as a future phase and not now, a "strategy lab" will be added: backtests of popular strategies
against buy-and-hold, with Monte Carlo/bootstrap. Design the code so that this fits in later (reusable
metrics, data clearly separated from computation), but **do not implement it**.

## How to work with Claude

- The author knows C but not Rust. **Explain every new Rust concept by comparing it with C**:
  ownership vs. `malloc`/`free`, `Option` vs. `NULL`, `Result` vs. error codes,
  `enum` with data vs. `union` + tag, traits vs. function pointers, slices vs. pointer + length, iterators vs. `for` loops, etc.
- **Work phase by phase (see "Phased plan").** Do not start a new phase until the author confirms.
- Within each phase, move in **small steps** that compile and can be tested. Before writing code,
  summarize in 3-5 lines what you are going to do.
- At the end of each step, briefly explain what is "interesting" about the Rust code you just wrote.
- Also explain **the math behind each metric** the first time it appears: formula, intuition and why it is used.
- **Collaboration mode** (the author may change this line):
  `MODE = implement` → Claude writes the code and explains it.
  <!-- Alternative: `MODE = tutor` → Claude does NOT write the full solution; it gives the design, function
       signatures and hints, reviews the code the author writes, and only gives the solution if asked. -->
- Prefer **simple, readable** code over "clever" code: no custom macros, complex generics or
  convoluted lifetimes unless they are needed.
- **Language:**
  - Chat with the author in **Spanish**.
  - Everything in the repository is in **English**: code, identifiers, comments, docs (README, this file,
    devlog), commit messages and all visible website text.

## Scope

### In scope
- Download **daily closing prices** for the configured assets and store the history as CSV in the repo.
- Compute the **metrics** described below.
- Generate a **static website** (`public/`) with:
  - **Home page**: global market regime, text summary, asset table with sparklines and a correlation heatmap.
  - **Per-asset page**: price chart with moving averages, drawdown chart, volatility and its percentile, and returns by period.
  - **Methodology**: what each metric means, how it is computed and where the data comes from.
  - A legal disclaimer in the footer of **every** page, plus the date and time of the last update.
- **Automate** the daily run with GitHub Actions and publish on GitHub Pages.

### Out of scope (unless the author asks)
- Buy/sell signals, recommendations, price targets or "predictions". (The strategy lab describes what its
  rules did and where they stand, as history; see "Strategy lab" below.)
- Real-time or intraday data.
- Backend, database, user accounts.
- JavaScript frameworks. The site works **without JavaScript**; at most, minimal optional JS for tooltips.
- `polars`, `ndarray` or technical-indicator crates: metrics are written **by hand** over `&[f64]`
  (each one is a few lines and part of the learning).

## Assets

Defined in `assets.toml` (editable): 33 assets in five home-page sections (Nov 30, 2026).

| Section | Assets (Yahoo ticker) |
|---|---|
| Markets | S&P 500 `^GSPC`, Nasdaq 100 `^NDX`, IBEX 35 `^IBEX`, Euro Stoxx 50 `^STOXX50E`, Nikkei 225 `^N225`, gold `GC=F`, silver `SI=F`, Brent `BZ=F`, copper `HG=F`, TLT, EUR/USD `EURUSD=X`, VIX `^VIX` |
| US stocks | JPMorgan `JPM`, Goldman Sachs `GS`, BlackRock `BLK`, Apple `AAPL`, Microsoft `MSFT`, Nvidia `NVDA` |
| European stocks | Santander `SAN.MC`, BNP Paribas `BNP.PA`, ING `INGA.AS`, ASML `ASML.AS`, SAP `SAP.DE` |
| Asian stocks | Mitsubishi UFJ `8306.T`, ICBC `1398.HK`, DBS `D05.SI`, TSMC `2330.TW`, Samsung `005930.KS`, Tencent `0700.HK` |
| Crypto | Bitcoin `BTC-USD`, Ethereum `ETH-USD`, BNB `BNB-USD`, Cardano `ADA-USD` |

- Per-asset fields: `id`, `name`, `ticker`, `kind` (index | stock | commodity | fixed_income | currency | crypto |
  level_indicator) and optional `currency`, `short_name`, `days_per_year`, `section`, `core`.
- **Core assets** (`core`, default true except for stocks; ETH/BNB/ADA set it to false) make up the global
  picture: regime, summary and correlation heatmap. Others only get their table row and page, so a long
  list of companies or of Bitcoin-like coins does not outweigh the indices.
- Prices are in each asset's own currency, with no conversion. Oil is Brent because WTI closed negative
  (Apr 20, 2020) and validation requires positive prices.
- The tickers **must be verified** when implementing the download.
- The **VIX** is a level indicator: no returns or drawdown are computed on it; its value and historical percentile are shown.
- Days per year for annualization: **252** in general and **365** for crypto (configurable per asset).

## Data

- History in `data/prices/<id>.csv` with columns `date,close` (ISO date `YYYY-MM-DD`), versioned in git.
- **Incremental download**: the first time, all available history (at least 10 years if it exists);
  afterwards, only the missing days.
- **Provider behind a trait** (`PriceSource`) so it can be swapped without touching anything else.
  First implementation: Yahoo Finance (unofficial API, free, no key). When implementing it,
  **check the current endpoint and its terms of use**, and prepare an alternative that uses a key
  (e.g. Alpha Vantage, with the key in a GitHub secret, never in the repo).
- Robustness:
  - Retries with exponential backoff and pauses between requests.
  - If one asset fails, **the whole run does not fail**: that asset is marked as "stale data" on the site.
  - Validate the data: no duplicate dates, sorted, prices > 0; warn (log) about daily jumps above 25% as possible errors.
- To compare assets (correlations), align series on **common dates**, since each market has different holidays.
- **Yahoo Finance notes** (checked Nov 2026):
  - Endpoint: `https://query1.finance.yahoo.com/v8/finance/chart/<ticker>?interval=1d&period1=..&period2=..`
    (`period2` exclusive). Undocumented, no key, intended for personal low-volume use; Yahoo publishes no
    terms that authorize it and may block or change it at any time. Without a `User-Agent` it answers 429.
  - All 9 tickers verified. Daily bars are stamped at local midnight/session open but converted with
    *today's* UTC offset, so bars from the other DST season appear at 23:00 the previous day: add 2 h
    before taking the date (`DST_SAFETY_SHIFT_SECONDS`).
  - Raw closes (not adjusted): ETF returns (TLT) exclude dividends. Adjusted closes rescale the whole
    history after each dividend, which would break incremental merges.
  - Bitcoin's bar for the current UTC day is provisional; the 10-day re-download overlap fixes it next run.
    The same goes for any market still open when `update` runs (a manual run during European hours stores
    intraday prices as today's close); the scheduled 22:30 UTC run fixes them.
  - `close` is split-adjusted: after a split Yahoo rescales the whole history. `update` detects it (the
    oldest re-downloaded close differs > 10% from the stored one) and downloads the full history again.
- **Alternative provider with a key** (not implemented): Alpha Vantage free tier is 25 requests/day and
  ~100 recent points per call, with no index symbols (would need ETF proxies such as SPY/QQQ). Enough for
  daily increments after a Yahoo backfill. To add it: implement `PriceSource`, read the key from an
  environment variable filled from a GitHub secret (never in the repo), and select the source in `main`.
- `data/status.json` records the outcome of the last update per asset; the site flags failed assets as stale.
- `data/lab/YYYY-MM-DD.json` is the strategy lab's record of the day (written by `build`, ~30 KB).
- Also store a daily summary in `data/snapshots/YYYY-MM-DD.json` with the day's metrics, to be used in the future to show their evolution.

## Metrics

Exact definitions (also document them on the Methodology page). Let `P_t` be the close on day `t`.

- **Simple return** over a period: `P_t / P_base - 1`. Periods: 1 day, 1 week, 1 month, year to date (YTD) and 1 year.
  - 1 day: `P_base` is the previous session's close.
  - 1 week / 1 month / 1 year: `P_base` is the last close on or before the same date 7 days / 1 calendar month /
    12 calendar months earlier. Calendar-based so that "1 week" means the same for stocks (5 sessions) and crypto (7).
  - YTD: `P_base` is the last close of the previous calendar year (on or before Dec 31).
  - If `P_base` is more than 7 calendar days before its target date, data is missing and the return is `None`.
- **Daily log return**: `r_t = ln(P_t / P_{t-1})`.
- **Realized volatility** over 20 and 60 sessions, annualized: `sample_std_dev(r) * sqrt(days_per_year)`.
- **Volatility percentile**: where today's 20-session volatility sits within its own history (last 10 years or whatever is available).
  Percentile rank = share of observations ≤ today's value, 0-100. Not reported with fewer than 252 observations.
- **Simple moving averages** of 50 and 200 sessions; price above or below each; slope of the 200-day average (change over 20 sessions).
- **Trend** (transparent rules): *uptrend* if price is above the 200-day average and the average is rising;
  *downtrend* if price is below it and the average is falling; *sideways* otherwise.
- **Drawdown**: `P_t / max(P_0..P_t) - 1` (always ≤ 0). Compute the current drawdown, the maximum historical drawdown and the days since the last high.
- **Unusual move**: `z = r_t / σ_daily`, where `σ_daily` is the standard deviation of the last year's returns
  (`days_per_year` returns *before* today, so today's move does not dampen its own score).
  Flagged as unusual if `|z| ≥ 2` ("a 2.3-sigma move").
- **Pearson correlation** of daily returns over 60 sessions for each pair of assets, and its change versus one year ago.
- **Global regime** (documented rules, no "black box"), combining:
  share of risk assets above their 200-day average, median volatility percentile and the VIX percentile.
  Result: **Calm / Normal / Tense / Stressed**, together with the values that led to that conclusion.
  Exact rules (constants in `regime.rs`), over **core** assets only: risk assets = indices, stocks and crypto
  (in practice the 5 indices and Bitcoin). Breadth ≥70% → 0 pts, ≥50% → 1,
  ≥30% → 2, else 3. Percentiles (median vol, VIX) <50 → 0, <75 → 1, <90 → 2, else 3. Score = mean of the
  available signals (≥ 2 needed): <0.75 Calm, <1.5 Normal, <2.25 Tense, else Stressed.

All metrics are **pure functions** over `&[f64]` (or a dated series) in a `metrics` module,
with no network or file access, so they can be tested and reused in the future strategy lab.
Explicit handling of edge cases: short series, division by zero or insufficient data return `Option`/`None`.

## Text summary

- Generated with **deterministic templates and rules** in Rust, no AI. Example:
  "S&P 500 volatility is at the 85th percentile of the last 10 years. The IBEX 35 is trading 4% below its high."
- Between 3 and 6 sentences, most relevant first (unusual moves, regime changes, volatility extremes).
- **Descriptive language, never prescriptive.** There must be a test that fails if the text contains expressions such as
  "buy", "sell", "opportunity", "we recommend", "you should" or "time to get in" (match whole words,
  case-insensitive).

## Website and charts

- HTML generated with `askama` templates, plus a single hand-written CSS file. Clean, responsive design that reads well on mobile.
  Light/dark mode via `prefers-color-scheme`. Accessible: sufficient contrast, color is never the only way to
  convey information, `alt`/`title` on charts.
- **SVG charts generated by hand in Rust** (an SVG is just text: lines, rectangles and polylines). Types:
  sparkline, line (price + moving averages), area (drawdown), heatmap (correlations) and regime gauge.
  A `charts` module with functions like `fn line_chart(...) -> String`.
- English formatting for everything visible: `1,234.56`, `-3.2%`, dates `Nov 29, 2026`.
- Every page includes the data source, the time of the last update (with the time zone) and the disclaimer:
  *"Educational and informational content. It does not constitute investment advice or a recommendation. Data may contain errors or delays."*
- Open Graph tags so the link looks good when shared on LinkedIn.
- Until a custom domain is set up, the site lives under a sub-path (`https://francfer-art.github.io/Pulso/`):
  use **relative links** between pages and assets, never absolute paths starting with `/`.

## Architecture

```
src/
  main.rs        # CLI (clap): update, build, run subcommands
  config.rs      # reads assets.toml
  data/
    mod.rs       # Series { dates, closes } type, CSV read/write, validation, alignment
    source.rs    # PriceSource trait
    yahoo.rs     # Yahoo implementation
  metrics.rs     # pure metric functions (+ tests)
  analysis.rs    # all metrics of one asset (AssetMetrics), from config + series
  update.rs      # `update` command: incremental download, data/status.json
  regime.rs      # global regime rules
  snapshot.rs    # data/snapshots/YYYY-MM-DD.json (written by build; previous regime)
  summary.rs     # text generation (+ forbidden-words test)
  charts.rs      # SVG generation
  site.rs        # page rendering with askama → public/
  format.rs      # number, percentage and date formatting
  report.rs      # plain-text terminal table (returns per asset)
  lab/           # strategy lab (pure): engine (weights → returns), cash (T-bill returns),
                 # clean (bad-print filter), rules (benchmarks), strategies (trait Strategy),
                 # portfolios (trait Portfolio, Panel), config (strategies.toml), stats (L2 statistics),
                 # positions (entries/exits, standing), regime_study, overfitting (L4),
                 # random (SplitMix64), montecarlo (bootstrap, monkeys, threads), brief (L6 summary),
                 # record (daily lab record), snapshot_test (whole-lab snapshot on synthetic data),
                 # mod (comparisons, texts, tables)
strategies.toml  # the lab's catalogue of rules and portfolios (textbook parameters)
templates/       # askama templates (.html)
static/          # style.css, favicon
assets.toml
data/prices/     # CSV history (versioned)
data/snapshots/  # daily JSON summary (versioned)
tests/fixtures/  # small, fixed test CSVs
docs/devlog/     # development log for LinkedIn
.github/workflows/deploy.yml  # daily update + build + deploy to Pages
.github/workflows/ci.yml      # fmt, clippy, tests on every push/PR
```

### CLI
```
pulso update          # download missing data
pulso build           # compute and generate public/ from data/ (no network)
pulso run             # update + build
pulso lab             # strategy lab backtests, printed in the terminal (no network)
                      # global options: --assets, --data, --out, --base-url, --strategies
```

### Dependencies (add only when needed)
`ureq` (synchronous HTTP), `serde` + `serde_json` + `toml`, `csv`, `chrono` (dates), `askama` (templates),
`clap` (CLI), `anyhow` (errors in `main`; in modules, custom error types or `thiserror`).
When in doubt, ask before adding a dependency.

## Automation (GitHub Actions + Pages)

- Workflow `.github/workflows/deploy.yml` (see `docs/deploy.md`): scheduled/manual runs do `pulso run`, commit
  `data/` and deploy; pushes to `main` only do `pulso build` (no network) and deploy. `SITE_URL` repo variable
  sets the public URL; optional Cloudflare cache purge if the `CLOUDFLARE_API_TOKEN`/`CLOUDFLARE_ZONE_ID` secrets exist:
  - Triggered by `schedule` Monday to Friday after the US close (e.g. `30 22 * * 1-5` in UTC) and by `workflow_dispatch` to run it manually.
  - GitHub's schedule proved unreliable (dropped most nights, once ~12 h late), so since Dec 2, 2026 the daily
    run is started by an **external trigger** (cron-job.org → `workflow_dispatch` API, weekdays 22:30 UTC) with
    a fine-grained token (this repo only, Actions read/write) stored in that service, never in the repo. Setup
    in `docs/deploy.md`. The GitHub schedules (`30 22 * * 1-5`, backup `30 1 * * 2-6`) remain as a fallback.
  - Steps: checkout, Rust toolchain with cache, `cargo run --release -- run`, commit `data/` if it changed, deploy `public/` with `actions/upload-pages-artifact` + `actions/deploy-pages`.
  - Minimum required permissions (`contents: write`, `pages: write`, `id-token: write`).
- A separate CI workflow for push and PR: `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test`.
- **Cloudflare in front of GitHub Pages** (free plan) for HTTPS, CDN caching and DDoS/bot protection:
  - Requires a **custom domain** whose DNS is managed by Cloudflare (a `*.github.io` address cannot be
    proxied). The domain is the only expected cost (~10 €/year).
  - Setup order: point DNS to GitHub Pages with the proxy **off**, let GitHub issue its certificate and
    enable "Enforce HTTPS", then turn the proxy **on** with SSL/TLS mode **Full (strict)**.
  - The site changes daily, so make sure visitors never get a stale page: do not cache HTML for long,
    or purge the cache from the daily workflow via the Cloudflare API (token in a GitHub secret, never in the repo).
  - Optional hardening: "Always Use HTTPS", HSTS, and basic security headers via Cloudflare rules
    (GitHub Pages cannot set custom headers).

## Quality and tests

- `cargo fmt` and `cargo clippy -- -D warnings` clean before a step is considered done.
- **Unit tests for every metric** with hand-computed examples (series of 5-10 values), including edge cases.
- Basic properties: drawdown is ≤ 0, volatility is ≥ 0, correlation is in [-1, 1] and an asset's correlation with itself is 1.
- **Snapshot test** of the text summary and the regime from `tests/fixtures/market/` (seeded synthetic market).
  After a deliberate change: `PULSO_UPDATE_SNAPSHOTS=1 cargo test`, then review the diff.
- **Tests never use the network.**
- No `unwrap()`/`expect()` outside tests, except for impossible invariants with a comment. **No `unsafe`.**
- One commit per logical step, with clear messages. (For now the author makes the commits.)

## Phased plan

Tick each box when the phase is complete (`[x]`). Every phase must end with something **visible**.

- [x] **Phase 0 – Setup**: install and check the toolchain, `cargo init`, empty module structure, `cargo run`, fmt/clippy/test. Explain Cargo vs. make/gcc.
      Also: a "work in progress" placeholder page deployed to GitHub Pages on every push, to validate the deploy early.
- [x] **Phase 1 – Local data and first metrics**: `Series` type, CSV reading (with a fixture), returns by period.
      Output: a table in the terminal.
- [x] **Phase 2 – Download**: `PriceSource` trait, Yahoo implementation, incremental download, validation, `assets.toml`.
      Output: real `data/prices/*.csv` files.
- [x] **Phase 3 – Full metrics**: volatility, percentiles, moving averages, trend, drawdown and unusual moves, with all their tests.
- [x] **Phase 4 – Minimal static site**: home page with the table, per-asset pages, methodology, disclaimer and CSS.
      Output: a `public/index.html` that can be opened locally.
- [x] **Phase 5 – SVG charts**: sparklines, price with moving averages, and drawdown.
- [x] **Phase 6 – Correlations, regime and text summary**, with the forbidden-words test.
- [ ] **Phase 7 – Automation**: CI, daily workflow, GitHub Pages behind Cloudflare (custom domain) and daily snapshots. **Milestone: the site is online and updates itself.**
- [x] **Phase 8 – Polish**: dark mode, mobile, Open Graph, performance, README with screenshots.

**Strategy lab ("Quant analysis")**: started Dec 1, 2026 at the author's request.

### Strategy lab ("Quant analysis") plan

Same rules as above: one phase at a time, small steps, each phase ends with something visible and a devlog
entry. Phases are named L1-L7 to avoid confusion with phases 0-8. Code lives in `src/lab/`.

**Goal: an honest backtesting lab.** Not "which strategy wins" but "how much of a result is skill and how much
is luck or overfitting", with the academic tools for it, written by hand over `&[f64]`.

**Principles**
- Educational, never advice: "how would this rule have behaved historically?". No rankings of winners; show
  distributions, uncertainty and caveats. Every text is covered by the forbidden-words test.
- **Entries and exits are described, never recommended** (author's request, Dec 1, 2026): each rule shows
  where it entered and left the market (▲/▼ on a 2-year chart, a table of its latest decisions with the price
  change of each stay) and one sentence on where it stands at the last close ("is in / out of the market",
  "decided to leave, to be carried out at the next close"). Never "signal", "buy", "sell", "now is the time".
  `lab::positions` works for any single-asset rule; each later phase adds its evidence next to it
  (L2 statistics, L3 more rules, L4/L5 how reliable each rule's decisions have been).
- No look-ahead (tested), costs always included, robustness checks before any conclusion.
- Pure functions, offline tests with hand-computed examples, reusing `metrics.rs`.

**Decisions (Dec 1, 2026)**
- **Total return**: the lab uses dividend-adjusted closes (Yahoo `adjclose`) of an investable version of
  each asset (`lab_ticker` in `assets.toml`) and T-bills (`^IRX`) as the cash return, stored apart from the
  thermometer's raw closes in `data/total_return/<id>.csv` and `data/cash_yield.csv`. `adjclose` is rescaled
  after every dividend (~0.5%, below the 10% split detector), so `update` downloads these series **in full**
  every run (one request each) instead of merging.
- **Universe: core assets only** (indices, commodities, bonds, currency, Bitcoin). Single stocks are left out
  because they were picked today, knowing their past (survivorship bias); the site explains why.
- **Default cost: 10 bps** per unit of turnover, configurable.
- **Own PRNG** (SplitMix64) and **`std::thread`** by hand (decided Dec 2, 2026).
- **Daily recomputation** (decided Dec 2, 2026).

**Lab data notes** (checked Dec 1, 2026)
- Yahoo indices (`^GSPC`, `^IBEX`...) are price indices: their `adjclose` has no dividends. Proxies: S&P 500
  `^SP500TR` (1988), Nasdaq 100 `QQQ` (1999), IBEX `LYXIB.MC` (2008), Euro Stoxx 50 `EXW1.DE` (2008), Nikkei
  `1330.T` (2008; `1321.T` has a broken negative adjusted close in 2009), gold `GLD`, silver `SLV`, Brent
  `BNO`, copper `CPER` (ETFs, not front-month futures, which jump at each roll), `TLT`, `BTC-USD`. EUR/USD
  and the VIX are not in the lab (no investable total-return version).
- `^IRX` is a yield in percent and was negative in March 2020: stored as is (only dates are validated) and
  turned into daily cash returns by `lab::cash` (actual/360, last yield known at the previous close).
- `CPER` has isolated one-day spikes (Dec 4-5, 2014 and Feb 2-3, 2015: −33%/+50%, −29%/+46%): bad prints to
  be filtered when loading lab data (a big move fully reversed the next day), logged, raw files untouched.

**Phases**
- [x] **L1 – Backtest engine**: multi-asset portfolios with target weights per day (`None` = hold and let
      weights drift). The target decided at close *t* is executed at close *t+1*. Cost = bps × turnover
      (Σ|w_target − w_current|). Uninvested weight earns the cash rate (negative cash = borrowing at that rate).
      Total-return data (`adjclose`, `^IRX`). Tests: always-in without costs = buy & hold, costs never improve
      a result, anti-look-ahead (changing future data never changes past results), hand-computed drift.
      Output: `pulso lab` terminal table, buy & hold vs simple rules.
- [x] **L2 – Performance statistics**: CAGR, volatility, Sharpe, Sortino, max drawdown, Calmar, Ulcer index,
      exposure, turnover, best/worst year; **Probabilistic Sharpe Ratio** (Bailey & López de Prado: accounts
      for skewness, kurtosis and sample length) and Sharpe confidence intervals.
- [x] **L3 – Strategy catalogue** (Dec 1, 2026): `strategies.toml` → `lab::config` (`enum` variants with their
      parameters, read by serde from `kind = "..."`). Single-market rules (`trait Strategy`, run on every lab
      market next to always invested and cash): 200-day filter, 50-day filter, 20/50 crossover, 21-day
      momentum, 15% volatility target (continuous weight, adjusted only when it moves ≥ 10 points).
      Multi-market rules (`trait Portfolio`, on a `Panel` aligned on common dates, monthly rebalancing on the
      first close of each month, next to equal weights of the same markets and cash): 60/40, risk parity
      (inverse volatility), cross-asset momentum 12-1 (top 3 of 6), dual momentum (S&P vs Euro Stoxx, TLT as
      the safe asset). **Regime study** (`lab::regime_study`): the home page's regime recomputed for every
      session with the same `regime.rs` helpers (test: last day = `regime::assess`), and the S&P 500's next
      21 sessions after each regime, with 95% intervals using n/21 effective observations. Finding: the
      regime describes next-month volatility (11.8% after Calm, 28% after Stressed), not returns.
- [x] **L4 – Overfitting** (Dec 2, 2026): `lab::overfitting` with a fixed search space of 67 variants per market
      (30 filters 10-300, 29 crossovers 5-50 × 50-300, 8 momentum lookbacks 5-252; defined before looking at
      results). Sensitivity maps (`charts::xy_chart` Sharpe vs lookback, `charts::grid_heatmap` for crossovers),
      luck threshold (expected max Sharpe of N skill-less tries, needs `metrics::normal_quantile`, Acklam),
      Deflated Sharpe Ratio, PBO by CSCV (16 blocks, 12,870 splits, block sums + bitmasks), walk-forward
      (best variant each January on the expanding past, ≥ 5 years, stitched positions re-run with costs).
      Finding: walk-forward fell short of always invested on 9 of 11 markets; PBO 81% (Nikkei), 88% (silver);
      Bitcoin is the robust exception. On the site: an overview table and a section on each market page.
- [x] **L5 – Monte Carlo** (Dec 2, 2026): own SplitMix64 (`lab::random`, tested against the reference sequence;
      FNV-1a seeds per market/rule, one stream per scenario) and `lab::montecarlo`: stationary bootstrap
      (Politis-Romano, mean block 20 sessions) of each rule and always invested on the same days, 2,000
      histories → 5-95% ranges of CAGR and max drawdown, share of histories ahead (CAGR and Sharpe);
      "monkeys": 1,000 random all-in/all-out rules (two-state chain with the same exposure and number of
      changes) through the engine with costs → share beaten (not for the continuous volatility target).
      Parallel with `std::thread::scope` + an `AtomicUsize` job counter; a test checks parallel = sequential.
      About 110,000 simulations in ~2.5 s on 8 threads (`pulso build` ~3.6 s). New chart: `charts::histogram`.
      Finding: on the S&P 500 the 200-day filter beat 92% of random rules but was ahead of always invested
      in only 12% of the histories; Bitcoin's trend rules beat 95-100% of random rules.
- [x] **L6 – "Quant analysis" web section** (Dec 2, 2026): no more "Preview" (nav is a plain link, no tags, no
      early-preview notice; the hypothetical-backtest notice stays on every lab page). `quant/index.html` opens
      with "The lab in brief" (`lab::brief`, rule-based, forbidden-words tested) and links every rule;
      `quant/rule-<name>.html` per catalogue rule (forest plot of Sharpe intervals vs always invested,
      `charts::forest_plot`, and a market-by-market table with the current standing); `quant/methodology.html`
      (engine, data table, every statistic, overfitting, Monte Carlo, regime study, limitations); a drawdown
      chart of every rule on each market page (`charts::drawdown_lines_chart`, bucket minima so no crash is
      lost); one sentence from the lab on the home page and a link from the main methodology page.
- [x] **L7 – Automation and polish** (Dec 2, 2026): the lab is recomputed on every build, daily (author's
      decision), with per-part timings in the log (`LabRun::timing_line`; ~3 s locally); a daily lab record
      `data/lab/YYYY-MM-DD.json` (`lab::record`: standings, key statistics, overfitting, Monte Carlo,
      portfolios, regime study; rounded to 4 decimals, no timings, so the same data gives the same file);
      a snapshot test of the whole lab on a seeded synthetic market (`lab/snapshot_test.rs`,
      `tests/fixtures/lab/expected_lab.txt`); its own Open Graph image (`static/og-quant.png`, used by every
      `quant/` page); devlog and closing post.

## Development log for LinkedIn

When closing each phase, create `docs/devlog/NN-phase-name.md` (in English) with:
1. **What was built** and what it is for, explained for a non-technical reader (3-5 sentences).
2. **The key idea**, with a short code snippet or an explained formula.
3. **What I learned about Rust** coming from C (1-3 concrete points).
4. **Something visual to show**: a screenshot, chart or terminal output.
5. **A draft LinkedIn post** in English (max ~1,300 characters) with a hook in the first line.
   Honest, educational tone: no hype and no investment advice.

## Current status

**Phases 0-6 and 8 complete; Phase 7 written but not verified online yet** (Nov 29, 2026). The author asked to
go through all remaining phases without stopping; commits are made by the author.

- CLI (clap): `pulso update | build | run`, options `--assets`, `--data`, `--out`, `--base-url`.
- `update`: incremental Yahoo download (retries/backoff, validation, atomic writes), `data/status.json`.
- `build`: metrics → regime → summary (refuses to publish forbidden words) → correlations →
  `data/snapshots/<date>.json` → site in `public/` (home, methodology, one page per asset, quant analysis
  preview, 404, sitemap, robots, OG image). Prints returns/risk tables and the summary in the terminal.
- Tests: 231, all offline. fmt/clippy clean.
- Nov 30, 2026: 33 assets (stocks from the US, Europe and Asia, more commodities and crypto), home table
  grouped by section, currency shown next to prices, `core` flag for the global picture, split detection.
- Phase 7 pending verification: first push must show green CI and a green "Deploy site"; then run the
  workflow by hand (Actions → Deploy site → Run workflow) to check the update + data commit path.
- Cloudflare: documented in `docs/deploy.md`; needs a custom domain (author's decision), then the `SITE_URL`
  variable and optional `CLOUDFLARE_API_TOKEN` / `CLOUDFLARE_ZONE_ID` secrets.
- Strategy lab: **complete: L1 to L7** (Dec 2, 2026). `pulso lab` prints every market and portfolio (results,
  risk-adjusted statistics, overfitting checks, Monte Carlo, regime study, portfolio weights, decisions of the
  last 30 days) in about 3.5 s, mostly the parallel Monte Carlo. Site (22 pages under `quant/`): overview
  (`index.html`: the lab in brief, where each rule stands, recent decisions, overfitting, Monte Carlo,
  portfolios, regime study, links), one page per market, per rule and per portfolio, and the lab's own
  `methodology.html`. Shared tables in `templates/quant_tables.html`. The benchmark is labelled "Always
  invested", not "Buy & hold", because "buy" is a forbidden word on the site. Recomputed
  daily on every build; daily record in `data/lab/`; snapshot test on a synthetic market. Possible next
  steps (only if the author asks): Monte Carlo for portfolios, charts of how the lab's records evolve.
- Cloudflare + custom domain: postponed by the author.
