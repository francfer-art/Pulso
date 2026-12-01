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

use chrono::Utc;
use clap::{Parser, Subcommand};

mod analysis;
mod charts;
mod config;
mod data;
mod format;
// The lab is wired into the CLI (`pulso lab`) at the end of phase L1; until
// then only its tests use it.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "wired into the CLI at the end of phase L1")
)]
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
}

#[derive(Subcommand)]
enum Command {
    /// Download the prices that are missing (needs network).
    Update,
    /// Compute the metrics and generate the website from the data folder (no network).
    Build,
    /// Update, then build.
    Run,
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
    };
    site::build_site(&cli.out, &input)?;
    println!(
        "Wrote the website to {}/ (build: {build})",
        cli.out.display()
    );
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
