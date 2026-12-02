//! Pulso: a daily market thermometer.
//!
//! Command-line entry point:
//!
//! ```text
//! pulso update   # download the prices that are missing (network)
//! pulso build    # compute metrics and generate public/ from data/ (no network)
//! pulso run      # update + build
//! ```

use std::path::{Path, PathBuf};

use anyhow::Context;
use chrono::Utc;
use clap::{Parser, Subcommand};

mod analysis;
mod charts;
mod config;
mod data;
mod format;
mod lab;
mod metrics;
mod regime;
mod report;
mod site;
mod snapshot;
mod summary;
mod update;

use analysis::AnalyzedAsset;
use config::Config;
use data::source::RetryPolicy;
use data::yahoo::Yahoo;
use update::UpdateStatus;

/// A daily market thermometer: downloads daily closes, computes descriptive
/// metrics and generates a static website.
#[derive(Parser)]
#[command(name = "pulso", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// The assets file.
    #[arg(long, global = true, default_value = "assets.toml")]
    assets: PathBuf,

    /// The data folder (prices/, snapshots/, status.json).
    #[arg(long, global = true, default_value = "data")]
    data: PathBuf,

    /// Where the website is generated.
    #[arg(long, global = true, default_value = "public")]
    out: PathBuf,

    /// Public URL of the site, for canonical and Open Graph links.
    #[arg(long, global = true, default_value = site::DEFAULT_BASE_URL)]
    base_url: String,

    /// The strategy lab's catalogue of rules.
    #[arg(long, global = true, default_value = "strategies.toml")]
    strategies: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Download the prices that are missing (needs network).
    Update,
    /// Compute the metrics and generate the website from the data folder (no network).
    Build,
    /// Update, then build.
    Run,
    /// Run the strategy lab's backtests and print them (no network).
    Lab,
}

/// Returns the one-line banner shown when the program starts.
fn banner() -> String {
    format!(
        "{} v{} - daily market thermometer",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    )
}

/// Identifies this build: the short commit hash on GitHub Actions, which
/// sets the `GITHUB_SHA` environment variable, or "local" otherwise.
fn build_id() -> String {
    match std::env::var("GITHUB_SHA") {
        Ok(sha) => sha.chars().take(7).collect(),
        Err(_) => String::from("local"),
    }
}

/// `pulso update`
fn run_update(config: &Config, data_dir: &Path) -> anyhow::Result<()> {
    let source = Yahoo::new();
    println!(
        "Updating {} assets from Yahoo Finance...",
        config.assets.len()
    );
    let now = Utc::now();
    let mut status = update::update_all(
        &source,
        config,
        data_dir,
        now,
        RetryPolicy::DEFAULT,
        update::PAUSE_BETWEEN_ASSETS,
    );

    // The strategy lab uses dividend-adjusted closes and the T-bill yield.
    println!("Updating the strategy lab's total-return data...");
    std::thread::sleep(update::PAUSE_BETWEEN_ASSETS);
    status.lab = update::update_lab_data(
        &Yahoo::adjusted(),
        config,
        data_dir,
        now.date_naive(),
        RetryPolicy::DEFAULT,
        update::PAUSE_BETWEEN_ASSETS,
    );
    update::write_status(data_dir, &status)?;

    let failed = status.assets.values().filter(|s| !s.ok).count();
    let lab_failed = status.lab.values().filter(|s| !s.ok).count();
    println!(
        "Done: {} ok, {failed} failed (lab data: {} ok, {lab_failed} failed).",
        status.assets.len() - failed,
        status.lab.len() - lab_failed
    );
    Ok(())
}

/// Reads every asset's history and computes its metrics. An asset without a
/// readable file still gets an (empty, stale) entry so it shows up as such.
fn analyze_all(config: &Config, data_dir: &Path, status: &UpdateStatus) -> Vec<AnalyzedAsset> {
    config
        .assets
        .iter()
        .map(|asset| {
            let path = update::prices_path(data_dir, &asset.id);
            let series = match data::read_csv(&path) {
                Ok(series) => series,
                Err(err) => {
                    eprintln!("warning: {}: {err}", asset.id);
                    data::Series::empty()
                }
            };
            let failed = status.assets.get(&asset.id).is_some_and(|s| !s.ok);
            let metrics = analysis::analyze(asset, &series, failed);
            AnalyzedAsset { metrics, series }
        })
        .collect()
}

/// `pulso build`
fn run_build(config: &Config, cli: &Cli) -> anyhow::Result<()> {
    let status = update::read_status(&cli.data);
    let assets = analyze_all(config, &cli.data, &status);
    let metrics: Vec<analysis::AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();

    // The global picture (regime, summary, heatmap) uses only the core
    // assets; the rest get their table row and their page.
    let core_metrics: Vec<analysis::AssetMetrics> =
        metrics.iter().filter(|m| m.core).cloned().collect();
    let core_assets: Vec<&AnalyzedAsset> = assets.iter().filter(|a| a.metrics.core).collect();

    let regime = regime::assess(&core_metrics);
    let as_of = analysis::as_of_date(&metrics);
    let previous = as_of.and_then(|date| snapshot::previous_regime(&cli.data, date));
    let summary = summary::summarize(&core_metrics, &regime, previous.map(|(_, r)| r));
    let correlations = analysis::correlations(&core_assets);
    // Last line of defence: never publish a summary that reads like advice.
    if let Some(word) = summary.iter().find_map(|s| summary::find_forbidden(s)) {
        anyhow::bail!("the summary contains the forbidden expression '{word}'; not publishing");
    }

    println!("\nReturns\n");
    print!("{}", report::returns_table(&assets));
    println!("\nRisk\n");
    print!("{}", report::risk_table(&assets));
    println!(
        "\nRegime: {}",
        regime
            .regime
            .map(regime::Regime::label)
            .unwrap_or("not enough data")
    );
    for sentence in &summary {
        println!("  {sentence}");
    }
    println!();

    if let Some(date) = as_of {
        let path = snapshot::write_snapshot(&cli.data, date, &regime, &summary, &metrics)?;
        println!("Wrote {}", path.display());
    }

    // The strategy lab is optional: without its data the page says so.
    let lab = lab_results(config, cli).unwrap_or_else(|err| {
        eprintln!("warning: strategy lab skipped: {err:#}");
        LabRun::default()
    });
    if !lab.assets.is_empty() {
        println!("{}", lab.timing_line());
        if let Some(date) = as_of {
            let record =
                lab::record::record(date, &lab.assets, &lab.portfolios, lab.study.as_ref());
            let path = snapshot::write_lab_record(&cli.data, &record)?;
            println!("Wrote {}", path.display());
        }
    }

    let build = build_id();
    // `build` never touches the network: the provider name comes from the last update.
    let source = if status.source.is_empty() {
        "Yahoo Finance"
    } else {
        status.source.as_str()
    };
    let input = site::SiteInput {
        assets: &assets,
        regime: &regime,
        summary: &summary,
        correlations: &correlations,
        source,
        updated_at: status.updated_at.unwrap_or_else(Utc::now),
        build_id: &build,
        base_url: &cli.base_url,
        lab: &lab.assets,
        portfolios: &lab.portfolios,
        regime_study: lab.study.as_ref(),
    };
    site::build_site(&cli.out, &input)?;
    println!(
        "Wrote the website to {}/ (build: {build})",
        cli.out.display()
    );
    Ok(())
}

/// Everything the strategy lab produced.
#[derive(Default)]
struct LabRun {
    /// Every single-market rule on every lab market.
    assets: Vec<lab::AssetResults>,
    /// Every multi-market rule.
    portfolios: Vec<lab::PortfolioResults>,
    /// What followed each of the thermometer's regimes.
    study: Option<lab::regime_study::RegimeStudy>,
    /// How long each part took, for the logs (never saved: it changes on
    /// every run and would make the daily data commit noisy).
    timings: Timings,
}

/// Seconds spent in each part of the lab.
#[derive(Default)]
struct Timings {
    backtests: f64,
    montecarlo: f64,
    threads: usize,
    study: f64,
}

impl LabRun {
    /// One line for the logs, e.g. in GitHub Actions.
    fn timing_line(&self) -> String {
        let t = &self.timings;
        format!(
            "Strategy lab: {} markets and {} portfolios. Backtests and overfitting checks {:.1} s, Monte Carlo {:.1} s on {} threads, regime study {:.1} s.",
            self.assets.len(),
            self.portfolios.len(),
            t.backtests,
            t.montecarlo,
            t.threads,
            t.study
        )
    }
}

/// The lab market whose next-month returns are measured after each regime.
const STUDY_MARKET: &str = "sp500";

/// Loads the strategy lab's catalogue and data, and runs every rule. Only
/// reads files: no network.
fn lab_results(config: &Config, cli: &Cli) -> anyhow::Result<LabRun> {
    let catalogue = lab::config::load(&cli.strategies)?;
    let yield_path = update::cash_yield_path(&cli.data);
    let yields = data::read_csv(&yield_path)
        .with_context(|| format!("{}: run `pulso update` first", yield_path.display()))?;

    // Every lab market, cleaned and with its cash returns.
    let mut markets: Vec<lab::LabAsset> = Vec::new();
    for asset in &config.assets {
        let Some(ticker) = &asset.lab_ticker else {
            continue;
        };
        let path = update::total_return_path(&cli.data, &asset.id);
        let series = match data::read_csv(&path) {
            Ok(series) => series,
            Err(err) => {
                eprintln!("warning: lab: {}: {err}", asset.id);
                continue;
            }
        };
        let (closes, spikes) = lab::clean::remove_spikes(series.dates(), series.closes());
        markets.push(lab::LabAsset {
            id: asset.id.clone(),
            name: asset.name.clone(),
            ticker: ticker.clone(),
            cash: lab::cash::cash_returns(series.dates(), yields.dates(), yields.closes()),
            dates: series.dates().to_vec(),
            closes,
            days_per_year: asset.days_per_year(),
            spikes,
        });
    }

    let clock = std::time::Instant::now();
    let strategies: Vec<Box<dyn lab::strategies::Strategy>> =
        catalogue.strategies.iter().map(|s| s.build()).collect();
    let mut run = LabRun::default();
    for market in &markets {
        if let Some(mut result) = lab::compare(market, &strategies)? {
            result.overfitting = lab::overfitting::analyze(market)?;
            run.assets.push(result);
        }
    }
    run.timings.backtests = clock.elapsed().as_secs_f64();
    for spec in &catalogue.portfolios {
        let rule = spec.build();
        // The markets in the rule's order; skip the rule if one is missing.
        let inputs: Option<Vec<&lab::LabAsset>> = rule
            .assets()
            .iter()
            .map(|id| markets.iter().find(|m| &m.id == id))
            .collect();
        let Some(inputs) = inputs else {
            eprintln!(
                "warning: lab: {} uses a market without lab data; skipped",
                rule.name()
            );
            continue;
        };
        if let Some(result) =
            lab::compare_portfolio(rule.as_ref(), &inputs, yields.dates(), yields.closes())?
        {
            run.portfolios.push(result);
        }
    }
    run.timings.backtests = clock.elapsed().as_secs_f64();

    let clock = std::time::Instant::now();
    run.timings.threads = lab::montecarlo::simulate_all(
        &markets,
        &mut run.assets,
        lab::montecarlo::SCENARIOS,
        lab::montecarlo::MONKEYS,
    );
    run.timings.montecarlo = clock.elapsed().as_secs_f64();
    let clock = std::time::Instant::now();

    // The regime study: the thermometer's core markets (raw closes, as on
    // the home page), on the calendar of the S&P 500 total-return series.
    let thermometer: Vec<(config::AssetKind, u32, data::Series)> = config
        .assets
        .iter()
        .filter(|a| a.is_core())
        .filter_map(|a| {
            let series = data::read_csv(&update::prices_path(&cli.data, &a.id)).ok()?;
            Some((a.kind, a.days_per_year(), series))
        })
        .collect();
    let series: Vec<lab::regime_study::ThermometerSeries> = thermometer
        .iter()
        .map(
            |(kind, days_per_year, s)| lab::regime_study::ThermometerSeries {
                kind: *kind,
                dates: s.dates(),
                closes: s.closes(),
                days_per_year: *days_per_year,
            },
        )
        .collect();
    if let Some(market) = markets.iter().find(|m| m.id == STUDY_MARKET) {
        let regimes = lab::regime_study::regime_history(&series, &market.dates);
        run.study = lab::regime_study::study(&market.name, &market.dates, &market.closes, &regimes);
    }
    run.timings.study = clock.elapsed().as_secs_f64();
    Ok(run)
}

/// Calendar days covered by the list of recent decisions.
const RECENT_DAYS: u64 = 30;

/// `pulso lab`
fn run_lab(config: &Config, cli: &Cli) -> anyhow::Result<()> {
    let run = lab_results(config, cli)?;
    let results = &run.assets;
    println!(
        "\nHypothetical backtests on total-return data. Signals at the close, executed at the next close;"
    );
    println!(
        "costs of {} bps per unit traded; cash earns the 13-week T-bill rate. Past results do not predict future results.\n",
        lab::engine::DEFAULT_COST_BPS
    );
    for result in results {
        for spike in &result.spikes {
            println!(
                "note: {}: the close of {} ({} in one day, undone the next) looks like a bad print; replaced by the previous close",
                result.ticker,
                spike.date,
                format::format_signed_percent(spike.change, 1)
            );
        }
    }
    let groups: Vec<lab::ResultGroup> = results
        .iter()
        .map(lab::AssetResults::group)
        .chain(run.portfolios.iter().map(lab::PortfolioResults::group))
        .collect();
    println!();
    print!("{}", lab::results_table(&groups));
    println!(
        "\nRisk-adjusted returns and their uncertainty (Sharpe and Sortino on returns above cash):\n"
    );
    print!("{}", lab::risk_table(&groups));
    println!(
        "\nOverfitting checks: {} variants per market (Sharpe ratios annualized; walk-forward, always invested and 200-day filter over the walk-forward years):\n",
        lab::overfitting::search_space().len()
    );
    print!("{}", lab::overfitting_table(results));
    println!(
        "\nMonte Carlo: {} resampled histories (blocks of {} sessions on average) and {} random rules per rule and market:\n",
        format::format_number(lab::montecarlo::SCENARIOS as f64, 0),
        lab::montecarlo::MEAN_BLOCK,
        format::format_number(lab::montecarlo::MONKEYS as f64, 0),
    );
    print!("{}", lab::montecarlo_table(results));
    if let Some(study) = &run.study {
        println!(
            "\nWhat followed each regime of the thermometer ({}, next {} sessions, {} to {}):\n",
            study.market,
            lab::regime_study::HORIZON,
            format::format_date(study.from),
            format::format_date(study.to)
        );
        print!("{}", lab::study_table(study));
    }
    println!("\nPortfolio weights decided at the last monthly rebalancing:\n");
    for p in &run.portfolios {
        println!(
            "  {:<30}  {}  ({})",
            p.name,
            lab::portfolios::describe_weights(&p.weights),
            p.rebalanced
                .map(format::format_date)
                .unwrap_or_else(|| format::NOT_AVAILABLE.to_string())
        );
    }
    println!(
        "\nDecisions of the last {RECENT_DAYS} days, newest first (what the rules did, not advice):\n"
    );
    for d in lab::recent_decisions(results, RECENT_DAYS) {
        println!(
            "  {:<12}  {:<30}  {:<16}  {}",
            format::format_date(d.date),
            d.asset.name,
            d.rule.name,
            d.change.label()
        );
    }
    println!("\n{}", run.timing_line());
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    println!("{}", banner());
    let config = config::load_config(&cli.assets)?;

    match cli.command {
        Command::Update => run_update(&config, &cli.data),
        Command::Build => run_build(&config, &cli),
        Command::Run => {
            run_update(&config, &cli.data)?;
            run_build(&config, &cli)
        }
        Command::Lab => run_lab(&config, &cli),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn banner_contains_name_and_version() {
        let text = banner();
        assert!(text.starts_with("pulso v"));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
