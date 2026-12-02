//! Snapshot test of the whole strategy lab on a synthetic market.
//!
//! Three markets are generated from a seeded random walk (with calm and
//! stormy years), the full lab runs on them (rules, statistics, overfitting
//! checks, Monte Carlo, a portfolio and the brief), and the terminal tables
//! are compared with `tests/fixtures/lab/expected_lab.txt`. Any change to
//! any number fails the test. After a deliberate change, run
//! `PULSO_UPDATE_SNAPSHOTS=1 cargo test` and review the diff in git.

use std::path::Path;

use chrono::NaiveDate;

use super::random::SplitMix64;
use super::{LabAsset, brief, compare, montecarlo, overfitting, portfolios, strategies};

const EXPECTED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/lab/expected_lab.txt"
);

/// A synthetic market: `days` weekday closes from a random walk whose
/// volatility switches between calm and stormy every 250 sessions.
fn synthetic(id: &str, seed: u64, drift: f64, days: usize) -> LabAsset {
    let mut rng = SplitMix64::new(seed);
    let start = NaiveDate::from_ymd_opt(2010, 1, 4).unwrap_or(NaiveDate::MIN);
    let dates: Vec<NaiveDate> = (0..days)
        .map(|i| start + chrono::Days::new((i / 5 * 7 + i % 5) as u64))
        .collect();
    let mut closes = vec![100.0];
    for i in 1..days {
        let stormy = (i / 250) % 2 == 1;
        let vol = if stormy { 0.02 } else { 0.008 };
        // Sum of 12 uniforms minus 6: roughly a standard normal.
        let z: f64 = (0..12).map(|_| rng.next_f64()).sum::<f64>() - 6.0;
        let last = closes[i - 1];
        closes.push(last * (1.0 + drift + vol * z));
    }
    LabAsset {
        id: id.to_string(),
        name: id.to_uppercase(),
        ticker: id.to_uppercase(),
        dates,
        closes,
        cash: vec![0.000_08; days],
        days_per_year: 252,
        spikes: Vec::new(),
    }
}

fn render() -> String {
    let markets = [
        synthetic("alpha", 1, 0.0004, 1_600),
        synthetic("beta", 2, 0.0001, 1_600),
        synthetic("gamma", 3, 0.0006, 1_600),
    ];
    let catalogue = strategies::catalogue();
    let mut results = Vec::new();
    for market in &markets {
        let mut result = compare(market, &catalogue)
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                panic!("{} has too little history", market.id);
            });
        result.overfitting = overfitting::analyze(market).ok().flatten();
        results.push(result);
    }
    montecarlo::simulate_all(&markets, &mut results, 60, 40);

    let rule = portfolios::RiskParity {
        assets: vec!["alpha".into(), "beta".into(), "gamma".into()],
        window: 60,
    };
    let refs: Vec<&LabAsset> = markets.iter().collect();
    let first = markets[0].dates[0];
    let portfolio = super::compare_portfolio(&rule, &refs, &[first], &[2.0])
        .ok()
        .flatten();

    let mut groups: Vec<super::ResultGroup> = results.iter().map(|r| r.group()).collect();
    groups.extend(portfolio.iter().map(|p| p.group()));
    let mut out = String::new();
    out.push_str(&super::results_table(&groups));
    out.push('\n');
    out.push_str(&super::risk_table(&groups));
    out.push('\n');
    out.push_str(&super::overfitting_table(&results));
    out.push('\n');
    out.push_str(&super::montecarlo_table(&results));
    out.push('\n');
    for sentence in brief::brief(&results, None) {
        out.push_str(&sentence);
        out.push('\n');
    }
    out
}

#[test]
fn lab_snapshot() {
    let actual = render();
    let path = Path::new(EXPECTED);
    if std::env::var_os("PULSO_UPDATE_SNAPSHOTS").is_some() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(path).unwrap_or_else(|_| {
        panic!(
            "missing {}; run with PULSO_UPDATE_SNAPSHOTS=1",
            path.display()
        )
    });
    assert_eq!(
        actual, expected,
        "the lab's results changed; if intended, update the snapshot"
    );
}
