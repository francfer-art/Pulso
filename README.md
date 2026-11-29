# Pulso

**A daily market thermometer, written in Rust.**

Pulso (Spanish for "pulse") is a static website that rebuilds itself every day and answers one simple
question: *is the market calm or under stress right now?*

For a handful of assets (major stock indices, gold, US Treasuries, EUR/USD, Bitcoin and the VIX), it shows
volatility, trend, drawdowns from previous highs and correlations, and sums it all up in a few
plain-language sentences.

It is also my first "non-small" Rust project, built and documented in public as a way to learn the language
coming from C.

> ⚠️ **Status: early development.** The site is not live yet.

## How it works

A small Rust program downloads daily closing prices, computes the metrics and generates static HTML
with SVG charts. GitHub Actions runs it every weekday and publishes the result on GitHub Pages,
served behind Cloudflare for HTTPS, caching and protection: no server, no database, no JavaScript
framework.

## Building from source

Requires a recent stable [Rust toolchain](https://rustup.rs/).

```sh
git clone https://github.com/francfer-art/pulso.git
cd pulso
cargo run
```

## Disclaimer

Educational and informational content. It does not constitute investment advice or a recommendation.
Data may contain errors or delays.
