//! Pulso: a daily market thermometer.
//!
//! Entry point. For now it prints a banner and writes a placeholder page to
//! `public/`; the `update`, `build` and `run` subcommands will be added in
//! later phases.

use std::path::Path;

mod charts;
mod config;
mod data;
mod format;
mod metrics;
mod regime;
mod report;
mod site;
mod summary;

use config::Config;
use data::DataError;
use report::{Align, AssetReturns};

/// The list of tracked assets.
const ASSETS_FILE: &str = "assets.toml";

/// Directory where the generated website is written.
const OUTPUT_DIR: &str = "public";

/// Folder of small fixed price files, used until real data is downloaded
/// (Phase 2). Another folder can be passed as the first argument.
const SAMPLE_DIR: &str = "tests/fixtures";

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

/// Reads every CSV in `dir` and computes its returns. A file that cannot be
/// read is reported and skipped, so one bad asset never stops the whole run.
fn load_returns(dir: &Path) -> Result<Vec<AssetReturns>, DataError> {
    let mut rows = Vec::new();
    for path in data::list_csv_files(dir)? {
        // The asset id is the file name without `.csv`: `sp500.csv` → `sp500`.
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("unknown")
            .to_string();

        match data::read_csv(&path) {
            Ok(series) => rows.push(AssetReturns {
                id,
                last_date: series.dates().last().copied(),
                last_close: series.closes().last().copied(),
                returns: metrics::period_returns(series.dates(), series.closes()),
            }),
            Err(err) => eprintln!("warning: skipping {}: {err}", path.display()),
        }
    }
    Ok(rows)
}

/// Prints the configured assets as a table.
fn print_assets(config: &Config) {
    let headers = ["Id", "Name", "Ticker", "Kind", "Days/yr"];
    let align = [
        Align::Left,
        Align::Left,
        Align::Left,
        Align::Left,
        Align::Right,
    ];
    let rows: Vec<Vec<String>> = config
        .assets
        .iter()
        .map(|asset| {
            vec![
                asset.id.clone(),
                asset.name.clone(),
                asset.ticker.clone(),
                asset.kind.label().to_string(),
                asset.days_per_year().to_string(),
            ]
        })
        .collect();
    print!("{}", report::render_table(&headers, &rows, &align));
}

fn main() -> anyhow::Result<()> {
    println!("{}", banner());

    let config = config::load_config(Path::new(ASSETS_FILE))?;
    println!("\n{} assets in {ASSETS_FILE}\n", config.assets.len());
    print_assets(&config);

    // Temporary argument handling; Phase 2 adds proper subcommands with clap.
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| String::from(SAMPLE_DIR));
    let rows = load_returns(Path::new(&dir))?;
    println!("\nReturns from {dir}/\n");
    print!("{}", report::returns_table(&rows));
    println!();

    let build = build_id();
    site::write_coming_soon(Path::new(OUTPUT_DIR), &build)?;
    println!("Wrote {OUTPUT_DIR}/index.html (build: {build})");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_contains_name_and_version() {
        let text = banner();
        assert!(text.starts_with("pulso v"));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
    }
}
