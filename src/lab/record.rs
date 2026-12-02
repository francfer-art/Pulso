//! The lab's daily record: what each rule stood at and how it scored, saved
//! as `data/lab/YYYY-MM-DD.json` (written by `snapshot.rs`). Like the
//! thermometer's snapshots, it only depends on the data, so rebuilding the
//! same day gives the same file. Numbers are rounded to 4 decimals.

use chrono::NaiveDate;
use serde::Serialize;

use super::positions::Standing;
use super::regime_study::RegimeStudy;
use super::{AssetResults, PortfolioResults, RuleKind};

/// Four decimals are plenty for ratios and percentages, and keep the files
/// small and their diffs readable.
fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn round_opt(value: Option<f64>) -> Option<f64> {
    value.map(round)
}

#[derive(Debug, Serialize, PartialEq)]
pub struct LabRecord {
    pub date: NaiveDate,
    pub markets: Vec<MarketRecord>,
    pub portfolios: Vec<PortfolioRecord>,
    pub regime_study: Vec<RegimeRecord>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct MarketRecord {
    pub id: String,
    pub from: NaiveDate,
    pub rules: Vec<RuleRecord>,
    pub overfitting: Option<OverfittingRecord>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RuleRecord {
    pub name: String,
    /// "in", "out", "entering", "leaving" (benchmarks: none).
    pub standing: Option<&'static str>,
    /// Weight held at the last close (0 to 1).
    pub weight: Option<f64>,
    /// Close of the last change of position.
    pub since: Option<NaiveDate>,
    pub cagr: Option<f64>,
    pub sharpe: Option<f64>,
    pub max_drawdown: f64,
    /// Share of resampled histories ahead of always invested (CAGR).
    pub ahead: Option<f64>,
    /// Share of random rules beaten.
    pub beats_random: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct OverfittingRecord {
    pub best: Option<String>,
    pub best_sharpe: Option<f64>,
    pub luck_threshold: Option<f64>,
    pub deflated_sharpe: Option<f64>,
    pub pbo: Option<f64>,
    pub walk_forward_sharpe: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct PortfolioRecord {
    pub name: String,
    pub cagr: Option<f64>,
    pub sharpe: Option<f64>,
    pub weights: Vec<(String, f64)>,
    pub rebalanced: Option<NaiveDate>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RegimeRecord {
    pub regime: &'static str,
    pub days: usize,
    pub next_month_return: f64,
    pub next_month_volatility: f64,
}

fn market(asset: &AssetResults) -> MarketRecord {
    let rules = asset
        .rules
        .iter()
        .map(|rule| {
            let standing = super::standing(asset, rule);
            let activity = rule.activity.as_ref();
            let mc = rule.montecarlo.as_ref();
            RuleRecord {
                name: rule.name.clone(),
                standing: standing.map(|s| match s {
                    Standing::In { .. } => "in",
                    Standing::Out { .. } => "out",
                    Standing::Entering => "entering",
                    Standing::Leaving => "leaving",
                }),
                weight: activity.and_then(|a| a.weights.last().copied()).map(round),
                since: match standing {
                    Some(Standing::In { since, .. })
                    | Some(Standing::Out { since: Some(since) }) => Some(since),
                    _ => None,
                },
                cagr: round_opt(rule.summary.cagr),
                sharpe: round_opt(rule.summary.sharpe.map(|s| s.annualized)),
                max_drawdown: round(rule.summary.max_drawdown),
                ahead: round_opt(mc.and_then(|m| m.bootstrap.as_ref()).map(|b| b.beats_cagr)),
                beats_random: round_opt(mc.and_then(|m| m.monkeys.as_ref()).map(|m| m.better_than)),
            }
        })
        .collect();
    MarketRecord {
        id: asset.id.clone(),
        from: asset.from,
        rules,
        overfitting: asset.overfitting.as_ref().map(|o| OverfittingRecord {
            best: o.best.as_ref().map(|(name, _)| name.clone()),
            best_sharpe: round_opt(o.best.as_ref().map(|(_, s)| *s)),
            luck_threshold: round_opt(o.luck_threshold),
            deflated_sharpe: round_opt(o.deflated_sharpe),
            pbo: round_opt(o.pbo.map(|p| p.probability)),
            walk_forward_sharpe: round_opt(o.walk_forward.as_ref().and_then(|w| w.sharpe)),
        }),
    }
}

/// The record of `date`.
pub fn record(
    date: NaiveDate,
    assets: &[AssetResults],
    portfolios: &[PortfolioResults],
    study: Option<&RegimeStudy>,
) -> LabRecord {
    LabRecord {
        date,
        markets: assets.iter().map(market).collect(),
        portfolios: portfolios
            .iter()
            .map(|p| {
                let rule = p.rules.iter().find(|r| r.kind == RuleKind::Strategy);
                PortfolioRecord {
                    name: p.name.clone(),
                    cagr: round_opt(rule.and_then(|r| r.summary.cagr)),
                    sharpe: round_opt(rule.and_then(|r| r.summary.sharpe.map(|s| s.annualized))),
                    weights: p
                        .weights
                        .iter()
                        .map(|(name, w)| (name.clone(), round(*w)))
                        .collect(),
                    rebalanced: p.rebalanced,
                }
            })
            .collect(),
        regime_study: study
            .map(|s| {
                s.rows
                    .iter()
                    .map(|r| RegimeRecord {
                        regime: super::study_row_label(r),
                        days: r.days,
                        next_month_return: round(r.mean_return),
                        next_month_volatility: round(r.next_volatility),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab::{compare, strategies, tests::sample_asset};

    #[test]
    fn records_every_rule_rounded() {
        let market = sample_asset();
        let results = vec![compare(&market, &strategies::catalogue()).unwrap().unwrap()];
        let date = *results[0].dates.last().unwrap();
        let r = record(date, &results, &[], None);
        assert_eq!(r.markets.len(), 1);
        let rules = &r.markets[0].rules;
        assert_eq!(rules.len(), results[0].rules.len());
        // Benchmarks have no standing; strategies do.
        assert_eq!(rules[0].standing, None);
        assert!(rules[1].standing.is_some());
        let sharpe = rules[1].sharpe.unwrap();
        assert_eq!(sharpe, (sharpe * 10_000.0).round() / 10_000.0);
        // The same data gives the same record.
        assert_eq!(r, record(date, &results, &[], None));
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("\"standing\":\"in\"") || json.contains("\"standing\":\"out\""));
    }
}
