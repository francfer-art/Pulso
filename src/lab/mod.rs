//! Strategy lab: hypothetical backtests of simple, public rules.
//!
//! Everything here is a pure function over numbers already in memory: the
//! data is loaded elsewhere (`main.rs`), so every piece can be tested by hand.

pub mod cash;
pub mod clean;
pub mod engine;
pub mod rules;
pub mod stats;

use chrono::NaiveDate;

use crate::format::{NOT_AVAILABLE, format_date, format_percent, format_signed_percent};
use crate::report::{Align, render_table};
use engine::{BacktestError, Settings, daily_returns};
use rules::Targets;
use stats::Summary;

/// Window of the trend filter used in phase L1, in sessions.
pub const FILTER_WINDOW: usize = 200;

/// One asset, ready for the lab: dividend-adjusted closes (already cleaned)
/// and the cash return of each of its days.
pub struct LabAsset {
    pub name: String,
    pub ticker: String,
    pub dates: Vec<NaiveDate>,
    pub closes: Vec<f64>,
    /// Cash return of each day, aligned with `dates`.
    pub cash: Vec<f64>,
    pub days_per_year: u32,
}

/// The result of one rule on one asset.
pub struct RuleResult {
    pub rule: &'static str,
    pub summary: Summary,
}

/// Every rule's result on one asset, over the same window.
pub struct AssetResults {
    pub name: String,
    pub ticker: String,
    /// The close where the evaluation starts: the first day every rule can decide.
    pub from: NaiveDate,
    pub rules: Vec<RuleResult>,
}

/// Runs the L1 rules on one asset. All of them are evaluated from the same
/// close (the first one with a 200-session average), so they cover exactly
/// the same days. `None` if the history is too short.
pub fn compare_rules(asset: &LabAsset) -> Result<Option<AssetResults>, BacktestError> {
    let days = asset.closes.len();
    let start = FILTER_WINDOW - 1;
    if days <= start + 1 {
        return Ok(None);
    }
    let returns: Vec<Vec<f64>> = daily_returns(&asset.closes)
        .into_iter()
        .map(|r| vec![r])
        .collect();
    let free = Settings {
        cost_bps: 0.0,
        ..Settings::default()
    };
    let filter = rules::moving_average_filter(&asset.closes, FILTER_WINDOW);

    // (label, targets, settings)
    let runs: [(&'static str, &Targets, Settings); 4] = [
        (
            "Buy & hold",
            &rules::buy_and_hold(days, start),
            Settings::default(),
        ),
        ("200-day filter", &filter, Settings::default()),
        ("200-day filter, no costs", &filter, free),
        (
            "Cash (T-bills)",
            &rules::all_cash(days),
            Settings::default(),
        ),
    ];

    let mut results = Vec::new();
    for (rule, targets, settings) in runs {
        let backtest = engine::run(&returns, &asset.cash, targets, settings)?;
        if let Some(summary) = stats::summarize(&asset.dates, &backtest, start, asset.days_per_year)
        {
            results.push(RuleResult { rule, summary });
        }
    }
    Ok(Some(AssetResults {
        name: asset.name.clone(),
        ticker: asset.ticker.clone(),
        from: asset.dates[start],
        rules: results,
    }))
}

/// Terminal table: one block of rows per asset.
pub fn results_table(assets: &[AssetResults]) -> String {
    let headers = [
        "Asset",
        "Data",
        "Since",
        "Rule",
        "CAGR",
        "Volatility",
        "Max drawdown",
        "In market",
        "Trades",
    ];
    let mut align = [Align::Right; 9];
    for column in [0, 1, 2, 3] {
        align[column] = Align::Left;
    }
    let na = || NOT_AVAILABLE.to_string();

    let mut rows = Vec::new();
    for asset in assets {
        for (i, result) in asset.rules.iter().enumerate() {
            let s = &result.summary;
            let first = i == 0;
            rows.push(vec![
                if first {
                    asset.name.clone()
                } else {
                    String::new()
                },
                if first {
                    asset.ticker.clone()
                } else {
                    String::new()
                },
                if first {
                    format_date(asset.from)
                } else {
                    String::new()
                },
                result.rule.to_string(),
                s.cagr.map_or_else(na, |c| format_signed_percent(c, 1)),
                s.volatility.map_or_else(na, |v| format_percent(v, 1)),
                format_signed_percent(s.max_drawdown, 1),
                format_percent(s.exposure, 0),
                s.trades.to_string(),
            ]);
        }
    }
    render_table(&headers, &rows, &align)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A steady uptrend with a crash in the middle, on consecutive days.
    fn sample_asset() -> LabAsset {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let days = 600;
        let dates: Vec<NaiveDate> = (0..days)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect();
        let closes: Vec<f64> = (0..days)
            .map(|i| {
                let trend = 100.0 * 1.0005_f64.powi(i as i32);
                if (350..450).contains(&i) {
                    trend * 0.7
                } else {
                    trend
                }
            })
            .collect();
        LabAsset {
            name: String::from("Sample"),
            ticker: String::from("SMP"),
            cash: vec![0.0001; days],
            dates,
            closes,
            days_per_year: 252,
        }
    }

    #[test]
    fn rules_share_the_same_window() {
        let asset = sample_asset();
        let results = compare_rules(&asset).unwrap().unwrap();
        assert_eq!(results.from, asset.dates[FILTER_WINDOW - 1]);
        assert_eq!(results.rules.len(), 4);
        let years: Vec<f64> = results.rules.iter().map(|r| r.summary.years).collect();
        assert!(years.windows(2).all(|w| w[0] == w[1]));

        let by_name = |name: &str| {
            results
                .rules
                .iter()
                .find(|r| r.rule == name)
                .unwrap()
                .summary
        };
        // Costs never help; cash never falls; buy & hold is always invested.
        let filter = by_name("200-day filter");
        let free = by_name("200-day filter, no costs");
        assert!(filter.cagr.unwrap() < free.cagr.unwrap());
        assert_eq!(by_name("Cash (T-bills)").max_drawdown, 0.0);
        assert!(by_name("Buy & hold").exposure > 0.99);

        let table = results_table(&[results]);
        assert!(table.contains("Buy & hold") && table.contains("SMP"));
    }

    #[test]
    fn short_history_is_skipped() {
        let mut asset = sample_asset();
        asset.dates.truncate(FILTER_WINDOW);
        asset.closes.truncate(FILTER_WINDOW);
        asset.cash.truncate(FILTER_WINDOW);
        assert!(compare_rules(&asset).unwrap().is_none());
    }
}
