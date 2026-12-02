# Pulso

**A daily market thermometer, written in Rust.** → **[francfer-art.github.io/Pulso](https://francfer-art.github.io/Pulso/)**

Pulso (Spanish for "pulse") is a static website that rebuilds itself every day and answers one simple
question: *is the market calm or under stress right now?*

For about thirty assets (stock indices, commodities, US Treasuries, EUR/USD, the VIX, large banks and
tech companies from the US, Europe and Asia, and a few cryptocurrencies), it shows volatility, trend,
drawdowns from previous highs and correlations, and sums up the main markets in a few plain-language
sentences.

It is also my first "non-small" Rust project, built and documented in public as a way to learn the language
coming from C.

![Pulso home page: market regime gauge, daily summary and the table of assets](docs/screenshots/home-light.png)

<p>
  <img src="docs/screenshots/asset-light.png" alt="S&amp;P 500 page with price, moving averages and drawdown charts" width="64%">
  <img src="docs/screenshots/mobile-dark.png" alt="Home page on a phone, in dark mode" width="30%">
</p>

## How it works

A small Rust program downloads daily closing prices, computes the metrics and generates static HTML
with hand-drawn SVG charts. GitHub Actions runs it every weekday after the US close and publishes the
result on GitHub Pages, served behind Cloudflare for HTTPS, caching and protection: no server, no
database, no JavaScript. Every formula is explained on the
[methodology page](https://francfer-art.github.io/Pulso/methodology.html).

A [Quant analysis](https://francfer-art.github.io/Pulso/quant/index.html) section backtests simple, well-known
rules on broad markets with trading costs, dividends and no hindsight, and measures how much of each result
could be luck: confidence intervals, overfitting checks and Monte Carlo simulations.

## Running it locally

Requires a recent stable [Rust toolchain](https://rustup.rs/).

```sh
git clone https://github.com/francfer-art/Pulso.git
cd Pulso
cargo run -- build    # generate public/ from the data in the repository (no network)
open public/index.html
```

`cargo run -- update` downloads the latest prices and `cargo run -- run` does both. `cargo run --release -- lab`
prints the strategy lab's results in the terminal.

## Disclaimer

Educational and informational content. It does not constitute investment advice or a recommendation.
Data may contain errors or delays.
