//! Strategy lab: hypothetical backtests of simple, public rules.
//!
//! Everything here is a pure function over numbers already in memory: the
//! data is loaded elsewhere (`main.rs`), so every piece can be tested by hand.

pub mod cash;
pub mod clean;
pub mod engine;
pub mod positions;
pub mod rules;
pub mod stats;

use chrono::NaiveDate;

use crate::format::{NOT_AVAILABLE, format_date, format_percent, format_signed_percent};
use crate::metrics;
use crate::report::{Align, render_table};
use engine::{BacktestError, Settings, daily_returns};
use rules::Targets;
use stats::Summary;

/// Window of the trend filter used in phase L1, in sessions.
pub const FILTER_WINDOW: usize = 200;

/// One asset, ready for the lab: dividend-adjusted closes (already cleaned)
/// and the cash return of each of its days.
pub struct LabAsset {
    pub id: String,
    pub name: String,
    pub ticker: String,
    pub dates: Vec<NaiveDate>,
    pub closes: Vec<f64>,
    /// Cash return of each day, aligned with `dates`.
    pub cash: Vec<f64>,
    pub days_per_year: u32,
    /// Bad prints removed from the closes (see [`clean`]).
    pub spikes: Vec<clean::Spike>,
}

/// The rules of phase L1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    BuyAndHold,
    Filter,
    FilterNoCosts,
    Cash,
}

impl Rule {
    pub fn label(self) -> &'static str {
        match self {
            Rule::BuyAndHold => "Always invested",
            Rule::Filter => "200-day filter",
            Rule::FilterNoCosts => "200-day filter, no costs",
            Rule::Cash => "Cash (T-bills)",
        }
    }
}

/// The result of one rule on one asset.
pub struct RuleResult {
    pub rule: Rule,
    pub summary: Summary,
    /// Growth of 1 invested at the starting close, one value per day of
    /// [`AssetResults::dates`].
    pub equity: Vec<f64>,
}

/// Every rule's result on one asset, over the same window.
pub struct AssetResults {
    pub id: String,
    pub name: String,
    pub ticker: String,
    /// The close where the evaluation starts: the first day every rule can decide.
    pub from: NaiveDate,
    /// The days of the evaluation window, from `from` to the last close.
    pub dates: Vec<NaiveDate>,
    pub rules: Vec<RuleResult>,
    pub spikes: Vec<clean::Spike>,
    /// Closes of the window (cleaned, dividend-adjusted), aligned with `dates`.
    pub closes: Vec<f64>,
    /// The filter's moving average over the window, aligned with `dates`.
    pub average: Vec<Option<f64>>,
    /// Entries and exits of the filter; indices point into `dates`.
    pub switches: Vec<positions::Switch>,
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
    let average = metrics::moving_average_series(&asset.closes, FILTER_WINDOW);

    // (rule, targets, settings)
    let runs: [(Rule, &Targets, Settings); 4] = [
        (
            Rule::BuyAndHold,
            &rules::buy_and_hold(days, start),
            Settings::default(),
        ),
        (Rule::Filter, &filter, Settings::default()),
        (Rule::FilterNoCosts, &filter, free),
        (Rule::Cash, &rules::all_cash(days), Settings::default()),
    ];

    let mut results = Vec::new();
    for (rule, targets, settings) in runs {
        let backtest = engine::run(&returns, &asset.cash, targets, settings)?;
        if let Some(summary) = stats::summarize(&asset.dates, &backtest, start, asset.days_per_year)
        {
            // Growth of 1 from the starting close: returns after day `start`.
            let mut equity = vec![1.0];
            equity.extend(engine::equity_curve(&backtest.returns[start + 1..]));
            results.push(RuleResult {
                rule,
                summary,
                equity,
            });
        }
    }
    Ok(Some(AssetResults {
        id: asset.id.clone(),
        name: asset.name.clone(),
        ticker: asset.ticker.clone(),
        from: asset.dates[start],
        dates: asset.dates[start..].to_vec(),
        rules: results,
        spikes: asset.spikes.clone(),
        closes: asset.closes[start..].to_vec(),
        average: average[start..].to_vec(),
        switches: positions::switches(&asset.dates[start..], &filter[start..]),
    }))
}

/// One sentence describing where the filter stands at the last close. It
/// describes a mechanical rule; it is not advice.
pub fn describe_position(asset: &AssetResults) -> Option<String> {
    let last = asset.dates.len().checked_sub(1)?;
    let as_of = format_date(asset.dates[last]);
    let rule = Rule::Filter.label();
    let distance = match (asset.closes.get(last), asset.average.get(last)) {
        (Some(close), Some(Some(average))) => {
            let d = close / average - 1.0;
            format!(
                " The close is {} {} its {FILTER_WINDOW}-session average.",
                format_percent(d.abs(), 1),
                if d >= 0.0 { "above" } else { "below" }
            )
        }
        _ => String::new(),
    };

    let state = match asset.switches.last() {
        // Decided at this very close: carried out at the next one.
        Some(switch) if switch.index == last => format!(
            "the {rule} decided to {} the market, to be carried out at the next close.",
            match switch.change {
                positions::Change::Entered => "enter",
                positions::Change::Left => "leave",
            }
        ),
        Some(switch) => format!(
            "the {rule} is {} the market (it {} on {}).",
            if switch.weight > 0.0 { "in" } else { "out of" },
            match switch.change {
                positions::Change::Entered => "entered",
                positions::Change::Left => "left",
            },
            format_date(switch.date)
        ),
        None => format!("the {rule} has stayed out of the market for the whole period."),
    };
    Some(format!("As of the close of {as_of}, {state}{distance}"))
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
                result.rule.label().to_string(),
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
            id: String::from("sample"),
            name: String::from("Sample"),
            ticker: String::from("SMP"),
            cash: vec![0.0001; days],
            dates,
            closes,
            days_per_year: 252,
            spikes: Vec::new(),
        }
    }

    #[test]
    fn rules_share_the_same_window() {
        let asset = sample_asset();
        let results = compare_rules(&asset).unwrap().unwrap();
        assert_eq!(results.from, asset.dates[FILTER_WINDOW - 1]);
        assert_eq!(results.rules.len(), 4);
        // One equity value per day of the window, starting at 1.
        assert!(
            results
                .rules
                .iter()
                .all(|r| r.equity.len() == results.dates.len())
        );
        assert!(results.rules.iter().all(|r| r.equity[0] == 1.0));
        let years: Vec<f64> = results.rules.iter().map(|r| r.summary.years).collect();
        assert!(years.windows(2).all(|w| w[0] == w[1]));

        let by_name = |rule: Rule| {
            results
                .rules
                .iter()
                .find(|r| r.rule == rule)
                .unwrap()
                .summary
        };
        // Costs never help; cash never falls; buy & hold is always invested.
        let filter = by_name(Rule::Filter);
        let free = by_name(Rule::FilterNoCosts);
        assert!(filter.cagr.unwrap() < free.cagr.unwrap());
        assert_eq!(by_name(Rule::Cash).max_drawdown, 0.0);
        assert!(by_name(Rule::BuyAndHold).exposure > 0.99);

        // The switches come from the same window and match the filter's trades.
        assert!(!results.switches.is_empty());
        assert_eq!(results.closes.len(), results.dates.len());
        let sentence = describe_position(&results).unwrap();
        assert!(sentence.starts_with("As of the close of"));
        assert_eq!(crate::summary::find_forbidden(&sentence), None);

        let table = results_table(&[results]);
        assert!(table.contains("Always invested") && table.contains("SMP"));
    }

    #[test]
    fn position_sentences() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let dates: Vec<NaiveDate> = (0..3).map(|i| start + chrono::Days::new(i)).collect();
        let switch = |index, change, weight| positions::Switch {
            index,
            date: dates[index],
            change,
            weight,
        };
        let mut asset = AssetResults {
            id: String::from("x"),
            name: String::from("X"),
            ticker: String::from("X"),
            from: dates[0],
            dates: dates.clone(),
            rules: Vec::new(),
            spikes: Vec::new(),
            closes: vec![100.0, 104.0, 105.0],
            average: vec![Some(100.0), Some(100.0), Some(100.0)],
            switches: vec![switch(0, positions::Change::Entered, 1.0)],
        };
        assert_eq!(
            describe_position(&asset).unwrap(),
            "As of the close of Jan 3, 2026, the 200-day filter is in the market (it entered on Jan 1, 2026). The close is 5.0% above its 200-session average."
        );
        asset.switches.push(switch(2, positions::Change::Left, 0.0));
        assert!(
            describe_position(&asset)
                .unwrap()
                .contains("decided to leave the market, to be carried out at the next close")
        );
        asset.switches.clear();
        assert!(
            describe_position(&asset)
                .unwrap()
                .contains("has stayed out of the market")
        );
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
