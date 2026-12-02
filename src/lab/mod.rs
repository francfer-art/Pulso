//! Strategy lab: hypothetical backtests of simple, public rules.
//!
//! Everything here is a pure function over numbers already in memory: the
//! data is loaded elsewhere (`main.rs`), so every piece can be tested by hand.

pub mod brief;
pub mod cash;
pub mod clean;
pub mod config;
pub mod engine;
pub mod montecarlo;
pub mod overfitting;
pub mod portfolios;
pub mod positions;
pub mod random;
pub mod record;
pub mod regime_study;
pub mod rules;
#[cfg(test)]
mod snapshot_test;
pub mod stats;
pub mod strategies;

use chrono::NaiveDate;

use crate::data::{self, Series};
use crate::format::{
    NOT_AVAILABLE, format_date, format_number, format_percent, format_signed_percent,
};
use crate::report::{Align, render_table};
use engine::{BacktestError, Settings, daily_returns};
use portfolios::{FixedWeights, Panel, Portfolio};
use positions::{Change, Standing, Stays, Switch};
use rules::Targets;
use stats::Summary;
use strategies::{Indicator, LineRole, Strategy};

/// Name of the benchmark that is always fully invested.
pub const ALWAYS_INVESTED: &str = "Always invested";
/// Name of the benchmark that never invests.
pub const CASH: &str = "Cash (T-bills)";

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

/// What a row of results is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleKind {
    /// Always invested: the yardstick.
    Benchmark,
    /// A rule from the catalogue.
    Strategy,
    /// Never invested.
    Cash,
}

/// What a rule did: its changes of position and the lines it compares.
pub struct Activity {
    /// Entries and exits; indices point into [`AssetResults::dates`].
    pub switches: Vec<Switch>,
    pub stays: Option<Stays>,
    /// Lines the rule compares the price with, aligned with the window.
    pub indicators: Vec<Indicator>,
    /// Weight held each day of the window (the last target decided).
    pub weights: Vec<f64>,
    /// Whether the weight moves continuously (volatility targeting) rather
    /// than all in or all out.
    pub continuous: bool,
}

/// The result of one rule on one asset.
pub struct RuleResult {
    pub name: String,
    pub kind: RuleKind,
    /// One sentence on when the rule is in the market.
    pub description: String,
    pub summary: Summary,
    /// CAGR lost to trading costs: CAGR without costs minus CAGR with them.
    pub cost_drag: Option<f64>,
    /// Growth of 1 invested at the starting close, one value per day of
    /// [`AssetResults::dates`].
    pub equity: Vec<f64>,
    /// Entries and exits (rules from the catalogue only).
    pub activity: Option<Activity>,
    /// Bootstrap and random-rule simulations (phase L5, filled in separately).
    pub montecarlo: Option<montecarlo::MonteCarlo>,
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
    /// Closes of the window (cleaned, dividend-adjusted), aligned with `dates`.
    pub closes: Vec<f64>,
    /// Always invested first, then the catalogue in order, then cash.
    pub rules: Vec<RuleResult>,
    pub spikes: Vec<clean::Spike>,
    /// The overfitting checks of phase L4 (filled in separately).
    pub overfitting: Option<overfitting::Report>,
}

impl AssetResults {
    /// The rules from the catalogue (not the benchmarks).
    pub fn strategies(&self) -> impl Iterator<Item = &RuleResult> {
        self.rules.iter().filter(|r| r.kind == RuleKind::Strategy)
    }

    pub fn group(&self) -> ResultGroup<'_> {
        ResultGroup {
            name: &self.name,
            data: &self.ticker,
            from: self.from,
            rules: &self.rules,
        }
    }
}

/// A multi-market rule's results, next to its benchmarks.
pub struct PortfolioResults {
    /// For file names and links, e.g. "risk-parity".
    pub id: String,
    pub name: String,
    pub description: String,
    pub from: NaiveDate,
    pub dates: Vec<NaiveDate>,
    /// Equal weight first, then the rule, then cash.
    pub rules: Vec<RuleResult>,
    /// Weights decided at the last rebalancing (market name, weight).
    pub weights: Vec<(String, f64)>,
    /// Close where the last rebalancing was decided.
    pub rebalanced: Option<NaiveDate>,
}

impl PortfolioResults {
    pub fn group(&self) -> ResultGroup<'_> {
        ResultGroup {
            name: &self.name,
            data: "portfolio",
            from: self.from,
            rules: &self.rules,
        }
    }
}

/// A block of rows for the terminal tables: a market or a portfolio.
pub struct ResultGroup<'a> {
    pub name: &'a str,
    /// Ticker, or "portfolio".
    pub data: &'a str,
    pub from: NaiveDate,
    pub rules: &'a [RuleResult],
}

/// Lowercase words joined by dashes, for file names and anchors:
/// "20/50 crossover" → "20-50-crossover".
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Runs `targets` through the engine and summarizes it from close `start`:
/// the summary and the growth of 1 from that close.
fn evaluate(
    dates: &[NaiveDate],
    returns: &[Vec<f64>],
    cash: &[f64],
    targets: &Targets,
    settings: Settings,
    start: usize,
    days_per_year: u32,
) -> Result<Option<(Summary, Vec<f64>)>, BacktestError> {
    let backtest = engine::run(returns, cash, targets, settings)?;
    let summary = stats::summarize(dates, &backtest, cash, start, days_per_year);
    let mut equity = vec![1.0];
    equity.extend(engine::equity_curve(&backtest.returns[start + 1..]));
    Ok(summary.map(|s| (s, equity)))
}

/// Settings without trading costs, to measure what costs take.
fn without_costs() -> Settings {
    Settings {
        cost_bps: 0.0,
        ..Settings::default()
    }
}

/// CAGR lost to costs: the CAGR without costs minus the CAGR with them.
fn cost_drag(paid: &Summary, free: Option<Summary>) -> Option<f64> {
    Some(free?.cagr? - paid.cagr?)
}

/// Runs a portfolio rule on its markets, aligned on the dates they all
/// traded, next to an equal-weight portfolio of the same markets and cash.
/// `assets` must follow the order of [`Portfolio::assets`]. `None` if the
/// common history is too short.
pub fn compare_portfolio(
    rule: &dyn Portfolio,
    assets: &[&LabAsset],
    yield_dates: &[NaiveDate],
    yields: &[f64],
) -> Result<Option<PortfolioResults>, BacktestError> {
    let series: Vec<Series> = assets
        .iter()
        .filter_map(|a| Series::new(a.dates.clone(), a.closes.clone()).ok())
        .collect();
    if series.len() != assets.len() || series.is_empty() {
        return Ok(None);
    }
    let refs: Vec<&Series> = series.iter().collect();
    let (dates, closes) = data::align(&refs);
    let days = dates.len();
    let n = assets.len();
    let start = rule.first_decision();
    if days <= start + 1 {
        return Ok(None);
    }
    let cash = cash::cash_returns(&dates, yield_dates, yields);
    // returns[day][asset]: the engine's layout.
    let returns: Vec<Vec<f64>> = (0..days)
        .map(|d| {
            (0..n)
                .map(|a| {
                    if d == 0 {
                        0.0
                    } else {
                        closes[a][d] / closes[a][d - 1] - 1.0
                    }
                })
                .collect()
        })
        .collect();
    let panel = Panel {
        dates: &dates,
        closes: &closes,
        cash: &cash,
    };
    let run = |targets: &Targets, settings| {
        evaluate(&dates, &returns, &cash, targets, settings, start, 252)
    };

    let mut rules = Vec::new();
    let equal = FixedWeights {
        name: String::from("Equal weight"),
        assets: rule.assets(),
        weights: vec![1.0 / n as f64; n],
    };
    if let Some((summary, equity)) = run(&equal.targets(&panel), Settings::default())? {
        rules.push(RuleResult {
            name: String::from("Equal weight, monthly"),
            kind: RuleKind::Benchmark,
            description: String::from("The same markets in equal parts, rebalanced monthly."),
            summary,
            cost_drag: None,
            equity,
            activity: None,
            montecarlo: None,
        });
    }
    let targets = rule.targets(&panel);
    let names: Vec<String> = assets.iter().map(|a| a.name.clone()).collect();
    let description = rule.description(&names);
    if let Some((summary, equity)) = run(&targets, Settings::default())? {
        let free = run(&targets, without_costs())?.map(|(s, _)| s);
        rules.push(RuleResult {
            name: rule.name(),
            kind: RuleKind::Strategy,
            description: description.clone(),
            cost_drag: cost_drag(&summary, free),
            summary,
            equity,
            activity: None,
            montecarlo: None,
        });
    }
    if let Some((summary, equity)) = run(&rules::all_cash(days), Settings::default())? {
        rules.push(cash_result(summary, equity));
    }

    let last_decision = targets
        .iter()
        .enumerate()
        .rev()
        .find_map(|(t, w)| w.as_ref().map(|w| (t, w)));
    Ok(Some(PortfolioResults {
        id: slug(&rule.name()),
        name: rule.name(),
        description,
        weights: last_decision
            .map(|(_, w)| names.iter().cloned().zip(w.iter().copied()).collect())
            .unwrap_or_default(),
        rebalanced: last_decision.map(|(t, _)| dates[t]),
        from: dates[start],
        dates: dates[start..].to_vec(),
        rules,
    }))
}

fn cash_result(summary: Summary, equity: Vec<f64>) -> RuleResult {
    RuleResult {
        name: CASH.to_string(),
        kind: RuleKind::Cash,
        description: String::from("Never in the market; earns the 13-week US Treasury bill rate."),
        summary,
        cost_drag: None,
        equity,
        activity: None,
        montecarlo: None,
    }
}

/// Runs every benchmark and every strategy on one asset, all evaluated from
/// the same close (the first one where every strategy can decide), so they
/// cover exactly the same days. `None` if the history is too short.
pub fn compare(
    asset: &LabAsset,
    catalogue: &[Box<dyn Strategy>],
) -> Result<Option<AssetResults>, BacktestError> {
    let days = asset.closes.len();
    let start = catalogue
        .iter()
        .map(|s| s.first_decision())
        .max()
        .unwrap_or(0);
    if days <= start + 1 {
        return Ok(None);
    }
    let returns: Vec<Vec<f64>> = daily_returns(&asset.closes)
        .into_iter()
        .map(|r| vec![r])
        .collect();

    // Runs one set of targets and summarizes it over the window.
    let evaluate = |targets: &Targets, settings: Settings| {
        evaluate(
            &asset.dates,
            &returns,
            &asset.cash,
            targets,
            settings,
            start,
            asset.days_per_year,
        )
    };

    let mut rules = Vec::new();
    if let Some((summary, equity)) =
        evaluate(&rules::buy_and_hold(days, start), Settings::default())?
    {
        rules.push(RuleResult {
            name: ALWAYS_INVESTED.to_string(),
            kind: RuleKind::Benchmark,
            description: String::from("In the market from the first day to the last."),
            summary,
            cost_drag: None,
            equity,
            activity: None,
            montecarlo: None,
        });
    }
    for strategy in catalogue {
        let targets = strategy.targets(&asset.closes, asset.days_per_year);
        let Some((summary, equity)) = evaluate(&targets, Settings::default())? else {
            continue;
        };
        let free = evaluate(&targets, without_costs())?.map(|(s, _)| s);
        let cost_drag = cost_drag(&summary, free);
        let switches = positions::switches(&asset.dates[start..], &targets[start..]);
        let indicators = strategy
            .indicators(&asset.closes)
            .into_iter()
            .map(|line| Indicator {
                values: line.values[start..].to_vec(),
                ..line
            })
            .collect();
        rules.push(RuleResult {
            name: strategy.name(),
            kind: RuleKind::Strategy,
            description: strategy.description(),
            summary,
            cost_drag,
            equity,
            activity: Some(Activity {
                stays: positions::stays(&asset.closes[start..], &switches),
                switches,
                indicators,
                weights: positions::held_weights(&targets)[start..].to_vec(),
                continuous: strategy.continuous(),
            }),
            montecarlo: None,
        });
    }
    if let Some((summary, equity)) = evaluate(&rules::all_cash(days), Settings::default())? {
        rules.push(cash_result(summary, equity));
    }

    Ok(Some(AssetResults {
        id: asset.id.clone(),
        name: asset.name.clone(),
        ticker: asset.ticker.clone(),
        from: asset.dates[start],
        dates: asset.dates[start..].to_vec(),
        closes: asset.closes[start..].to_vec(),
        rules,
        spikes: asset.spikes.clone(),
        overfitting: None,
    }))
}

/// Where a rule stands at the last close of the window.
pub fn standing(asset: &AssetResults, rule: &RuleResult) -> Option<Standing> {
    let last = asset.dates.len().checked_sub(1)?;
    let activity = rule.activity.as_ref()?;
    let weight = activity.weights.get(last).copied().unwrap_or(0.0);
    Some(positions::standing(&activity.switches, last, weight))
}

/// The close where a rule last changed its weight (for continuous rules,
/// whose entries are rare but whose size changes often).
pub fn last_weight_change(asset: &AssetResults, rule: &RuleResult) -> Option<NaiveDate> {
    let w = &rule.activity.as_ref()?.weights;
    let i = (1..w.len()).rev().find(|&i| w[i] != w[i - 1])?;
    asset.dates.get(i).copied()
}

/// How far apart the lines a rule compares are at the last close, as a
/// sentence: "The close is 2.1% above the 50-session average."
fn gap_sentence(asset: &AssetResults, activity: &Activity) -> Option<String> {
    let last = asset.dates.len().checked_sub(1)?;
    let value = |line: &Indicator| line.values.get(last).copied().flatten();
    let (subject, reference) = match activity.indicators.as_slice() {
        [only] => (
            (String::from("close"), *asset.closes.get(last)?),
            (only.label.clone(), value(only)?),
        ),
        [fast, slow] if fast.role == LineRole::Fast => (
            (fast.label.clone(), value(fast)?),
            (slow.label.clone(), value(slow)?),
        ),
        _ => return None,
    };
    let gap = subject.1 / reference.1 - 1.0;
    // Two decimals for small gaps, so "0.0% below" never happens.
    let decimals = if gap.abs() < 0.01 { 2 } else { 1 };
    Some(format!(
        "The {} is {} {} the {}.",
        subject.0,
        format_percent(gap.abs(), decimals),
        if gap >= 0.0 { "above" } else { "below" },
        reference.0
    ))
}

/// One sentence describing where a rule stands at the last close. It
/// describes a mechanical rule; it is not advice.
pub fn describe_position(asset: &AssetResults, rule: &RuleResult) -> Option<String> {
    let activity = rule.activity.as_ref()?;
    let as_of = format_date(*asset.dates.last()?);
    let name = &rule.name;
    let state = match standing(asset, rule)? {
        Standing::Entering => {
            format!("the {name} decided to enter the market, to be carried out at the next close.")
        }
        Standing::Leaving => {
            format!("the {name} decided to leave the market, to be carried out at the next close.")
        }
        Standing::In { since, weight } if activity.continuous => format!(
            "the {name} holds {} of the portfolio in the market (weight last changed on {}).",
            format_percent(weight, 0),
            format_date(last_weight_change(asset, rule).unwrap_or(since))
        ),
        Standing::In { since, .. } => format!(
            "the {name} is in the market (it entered on {}).",
            format_date(since)
        ),
        Standing::Out { since: Some(since) } => format!(
            "the {name} is out of the market (it left on {}).",
            format_date(since)
        ),
        Standing::Out { since: None } => {
            format!("the {name} has stayed out of the market for the whole period.")
        }
    };
    let gap = gap_sentence(asset, activity)
        .map(|g| format!(" {g}"))
        .unwrap_or_default();
    Some(format!("As of the close of {as_of}, {state}{gap}"))
}

/// One sentence on how a rule's completed stays in the market went.
pub fn describe_stays(rule: &RuleResult) -> Option<String> {
    let s = rule.activity.as_ref()?.stays?;
    Some(format!(
        "Of its {} completed stays in the market, {} ended with a higher price; on average they lasted {} sessions and the price changed {} (before costs).",
        format_number(s.completed as f64, 0),
        format_percent(s.with_gain as f64 / s.completed as f64, 0),
        format_number(s.average_sessions, 0),
        format_signed_percent(s.average_change, 1)
    ))
}

/// A change of position of one rule on one market.
pub struct Decision<'a> {
    pub date: NaiveDate,
    pub asset: &'a AssetResults,
    pub rule: &'a RuleResult,
    pub change: Change,
}

/// Every decision taken in the last `days` calendar days before the latest
/// close of any market, newest first.
pub fn recent_decisions(assets: &[AssetResults], days: u64) -> Vec<Decision<'_>> {
    let Some(latest) = assets.iter().filter_map(|a| a.dates.last()).max() else {
        return Vec::new();
    };
    let cutoff = *latest - chrono::Days::new(days);
    let mut out: Vec<Decision> = assets
        .iter()
        .flat_map(|asset| {
            asset.strategies().flat_map(move |rule| {
                rule.activity
                    .iter()
                    .flat_map(|a| a.switches.iter())
                    .filter(move |s| s.date > cutoff)
                    .map(move |s| Decision {
                        date: s.date,
                        asset,
                        rule,
                        change: s.change,
                    })
            })
        })
        .collect();
    // Newest first; a stable sort keeps markets and rules in their order.
    out.sort_by_key(|d| std::cmp::Reverse(d.date));
    out
}

/// A probability as a whole percentage, never claiming certainty: "> 99%"
/// and "< 1%" at the ends, since an estimate from a sample is never sure.
pub fn format_probability(p: f64) -> String {
    if p > 0.99 {
        String::from("> 99%")
    } else if p < 0.01 {
        String::from("< 1%")
    } else {
        format_percent(p, 0)
    }
}

/// Sharpe ratio and its 95% interval, e.g. ("0.62", "0.30 to 0.94").
pub fn format_sharpe(estimate: &stats::SharpeEstimate) -> (String, String) {
    let n = |v: f64| format_number(v, 2);
    (
        n(estimate.annualized),
        format!("{} to {}", n(estimate.low), n(estimate.high)),
    )
}

/// Terminal table of the L2 statistics: risk-adjusted returns and how
/// certain they are.
pub fn risk_table(groups: &[ResultGroup]) -> String {
    let headers = [
        "Asset",
        "Rule",
        "Sharpe",
        "95% interval",
        "P(Sharpe>0)",
        "Sortino",
        "Calmar",
        "Ulcer",
        "Turnover/yr",
        "Best year",
        "Worst year",
    ];
    let mut align = [Align::Right; 11];
    align[0] = Align::Left;
    align[1] = Align::Left;
    let na = || NOT_AVAILABLE.to_string();
    let number = |v: f64| format_number(v, 2);
    let year = |y: Option<(i32, f64)>| {
        y.map_or_else(na, |(year, r)| {
            format!("{} {year}", format_signed_percent(r, 1))
        })
    };

    let mut rows = Vec::new();
    for group in groups {
        for (i, result) in group.rules.iter().enumerate() {
            let s = &result.summary;
            let (sharpe, interval) = s
                .sharpe
                .as_ref()
                .map_or_else(|| (na(), na()), format_sharpe);
            rows.push(vec![
                if i == 0 {
                    group.name.to_string()
                } else {
                    String::new()
                },
                result.name.clone(),
                sharpe,
                interval,
                s.sharpe.map_or_else(na, |e| format_probability(e.psr)),
                s.sortino.map_or_else(na, number),
                s.calmar.map_or_else(na, number),
                format_percent(s.ulcer, 1),
                number(s.turnover_per_year),
                year(s.best_year),
                year(s.worst_year),
            ]);
        }
    }
    render_table(&headers, &rows, &align)
}

/// Terminal table of the Monte Carlo simulations, one row per strategy.
pub fn montecarlo_table(assets: &[AssetResults]) -> String {
    let headers = [
        "Market",
        "Rule",
        "CAGR 5-95%",
        "Always inv. 5-95%",
        "Max DD 5-95%",
        "Beats (CAGR)",
        "Beats random",
    ];
    let mut align = [Align::Right; 7];
    align[0] = Align::Left;
    align[1] = Align::Left;
    let na = || NOT_AVAILABLE.to_string();
    let range = |q: montecarlo::Quantiles| {
        format!(
            "{} to {}",
            format_signed_percent(q.p5, 1),
            format_signed_percent(q.p95, 1)
        )
    };
    let mut rows = Vec::new();
    for asset in assets {
        for (i, rule) in asset.strategies().enumerate() {
            let Some(mc) = &rule.montecarlo else {
                continue;
            };
            let b = mc.bootstrap.as_ref();
            rows.push(vec![
                if i == 0 {
                    asset.name.clone()
                } else {
                    String::new()
                },
                rule.name.clone(),
                b.map_or_else(na, |b| range(b.cagr)),
                b.map_or_else(na, |b| range(b.benchmark_cagr)),
                b.map_or_else(na, |b| range(b.max_drawdown)),
                b.map_or_else(na, |b| format_percent(b.beats_cagr, 0)),
                mc.monkeys
                    .as_ref()
                    .map_or_else(na, |m| format_percent(m.better_than, 0)),
            ]);
        }
    }
    render_table(&headers, &rows, &align)
}

/// Terminal table of the overfitting checks, one row per market.
pub fn overfitting_table(assets: &[AssetResults]) -> String {
    let headers = [
        "Market",
        "Best in hindsight",
        "Sharpe",
        "Luck",
        "Deflated",
        "PBO",
        "Walk-forward",
        "Always inv.",
        "200-day",
    ];
    let mut align = [Align::Right; 9];
    align[0] = Align::Left;
    align[1] = Align::Left;
    let na = || NOT_AVAILABLE.to_string();
    let two = |v: Option<f64>| v.map_or_else(na, |v| format_number(v, 2));
    let rows: Vec<Vec<String>> = assets
        .iter()
        .filter_map(|a| {
            let r = a.overfitting.as_ref()?;
            let wf = r.walk_forward.as_ref();
            Some(vec![
                a.name.clone(),
                r.best.as_ref().map_or_else(na, |(n, _)| n.clone()),
                two(r.best.as_ref().map(|(_, s)| *s)),
                two(r.luck_threshold),
                r.deflated_sharpe.map_or_else(na, format_probability),
                r.pbo.map_or_else(na, |p| format_percent(p.probability, 0)),
                two(wf.and_then(|w| w.sharpe)),
                two(wf.and_then(|w| w.benchmark_sharpe)),
                two(wf.and_then(|w| w.filter_sharpe)),
            ])
        })
        .collect();
    render_table(&headers, &rows, &align)
}

/// Name of a row of the regime study: the regime, or "All days".
pub fn study_row_label(row: &regime_study::RegimeOutcome) -> &'static str {
    row.regime.map_or("All days", crate::regime::Regime::label)
}

/// Terminal table of the regime study.
pub fn study_table(study: &regime_study::RegimeStudy) -> String {
    let headers = [
        "Regime",
        "Days",
        "Share",
        "Next month",
        "95% interval",
        "Months up",
        "Next volatility",
    ];
    let mut align = [Align::Right; 7];
    align[0] = Align::Left;
    let rows: Vec<Vec<String>> = study
        .rows
        .iter()
        .map(|r| {
            vec![
                study_row_label(r).to_string(),
                format_number(r.days as f64, 0),
                format_percent(r.share, 0),
                format_signed_percent(r.mean_return, 2),
                format!(
                    "{} to {}",
                    format_signed_percent(r.low, 2),
                    format_signed_percent(r.high, 2)
                ),
                format_percent(r.positive, 0),
                format_percent(r.next_volatility, 1),
            ]
        })
        .collect();
    render_table(&headers, &rows, &align)
}

/// Terminal table: one block of rows per asset.
pub fn results_table(groups: &[ResultGroup]) -> String {
    let headers = [
        "Asset",
        "Data",
        "Since",
        "Rule",
        "CAGR",
        "Cost drag",
        "Volatility",
        "Max drawdown",
        "In market",
        "Trades",
    ];
    let mut align = [Align::Right; 10];
    for column in [0, 1, 2, 3] {
        align[column] = Align::Left;
    }
    let na = || NOT_AVAILABLE.to_string();
    let blank_after_first = |i: usize, text: String| if i == 0 { text } else { String::new() };

    let mut rows = Vec::new();
    for group in groups {
        for (i, result) in group.rules.iter().enumerate() {
            let s = &result.summary;
            rows.push(vec![
                blank_after_first(i, group.name.to_string()),
                blank_after_first(i, group.data.to_string()),
                blank_after_first(i, format_date(group.from)),
                result.name.clone(),
                s.cagr.map_or_else(na, |c| format_signed_percent(c, 1)),
                result
                    .cost_drag
                    .map_or_else(String::new, |d| format_signed_percent(-d, 1)),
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
    pub(crate) fn sample_asset() -> LabAsset {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let days = 600;
        let dates: Vec<NaiveDate> = (0..days)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect();
        let closes: Vec<f64> = (0..days)
            .map(|i| {
                let trend = 100.0 * 1.0005_f64.powi(i as i32);
                let wave = 1.0 + 0.03 * (i as f64 / 9.0).sin();
                if (350..450).contains(&i) {
                    trend * wave * 0.7
                } else {
                    trend * wave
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
    fn every_rule_shares_the_same_window() {
        let asset = sample_asset();
        let catalogue = strategies::catalogue();
        let results = compare(&asset, &catalogue).unwrap().unwrap();
        // The slowest rule (200-day filter) decides first at index 199.
        assert_eq!(results.from, asset.dates[199]);
        assert_eq!(results.rules.len(), catalogue.len() + 2);
        assert_eq!(results.rules[0].kind, RuleKind::Benchmark);
        assert_eq!(results.rules.last().unwrap().kind, RuleKind::Cash);
        assert_eq!(results.strategies().count(), catalogue.len());
        for rule in &results.rules {
            assert_eq!(rule.equity.len(), results.dates.len(), "{}", rule.name);
            assert_eq!(rule.equity[0], 1.0);
        }
        let years: Vec<f64> = results.rules.iter().map(|r| r.summary.years).collect();
        assert!(years.windows(2).all(|w| w[0] == w[1]));

        for rule in results.strategies() {
            // Costs never help.
            assert!(rule.cost_drag.unwrap() >= 0.0, "{}", rule.name);
            let activity = rule.activity.as_ref().unwrap();
            assert!(!activity.switches.is_empty(), "{}", rule.name);
            assert!(
                activity
                    .indicators
                    .iter()
                    .all(|l| l.values.len() == results.dates.len())
            );
            assert_eq!(activity.weights.len(), results.dates.len());
            // A continuous rule (volatility target) never leaves the market,
            // so it has no completed stays.
            assert_eq!(describe_stays(rule).is_some(), !activity.continuous);
            let texts = [describe_position(&results, rule), describe_stays(rule)];
            for text in texts.iter().flatten() {
                assert_eq!(crate::summary::find_forbidden(text), None, "{text}");
            }
        }
        let cash = results.rules.last().unwrap();
        assert_eq!(cash.summary.max_drawdown, 0.0);
        assert!(results.rules[0].summary.exposure > 0.99);

        assert!(risk_table(&[results.group()]).contains("P(Sharpe>0)"));
        let table = results_table(&[results.group()]);
        assert!(table.contains("Always invested") && table.contains("21-day momentum"));
    }

    #[test]
    fn position_sentences() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let dates: Vec<NaiveDate> = (0..3).map(|i| start + chrono::Days::new(i)).collect();
        let switch = |index, change, weight| Switch {
            index,
            date: dates[index],
            change,
            weight,
        };
        let rule = |switches: Vec<Switch>, indicators: Vec<Indicator>| RuleResult {
            name: String::from("50-day filter"),
            kind: RuleKind::Strategy,
            description: String::new(),
            summary: stats::summarize(
                &dates,
                &engine::Backtest {
                    returns: vec![0.0, 0.01, 0.01],
                    turnover: vec![0.0; 3],
                    exposure: vec![1.0; 3],
                },
                &[0.0; 3],
                0,
                252,
            )
            .unwrap(),
            cost_drag: None,
            equity: vec![1.0; 3],
            activity: Some(Activity {
                weights: vec![if switches.is_empty() { 0.0 } else { 1.0 }; 3],
                switches,
                stays: None,
                indicators,
                continuous: false,
            }),
            montecarlo: None,
        };
        let average = || Indicator {
            label: String::from("50-session average"),
            role: LineRole::Slow,
            values: vec![Some(100.0); 3],
        };
        let asset = AssetResults {
            id: String::from("x"),
            name: String::from("X"),
            ticker: String::from("X"),
            from: dates[0],
            dates: dates.clone(),
            closes: vec![100.0, 104.0, 105.0],
            rules: Vec::new(),
            spikes: Vec::new(),
            overfitting: None,
        };

        let entered = rule(vec![switch(0, Change::Entered, 1.0)], vec![average()]);
        assert_eq!(
            describe_position(&asset, &entered).unwrap(),
            "As of the close of Jan 3, 2026, the 50-day filter is in the market (it entered on Jan 1, 2026). The close is 5.0% above the 50-session average."
        );
        let leaving = rule(
            vec![
                switch(0, Change::Entered, 1.0),
                switch(2, Change::Left, 0.0),
            ],
            vec![average()],
        );
        assert!(
            describe_position(&asset, &leaving)
                .unwrap()
                .contains("decided to leave the market, to be carried out at the next close")
        );
        // A crossover compares its two averages.
        let crossover = rule(
            Vec::new(),
            vec![
                Indicator {
                    label: String::from("20-session average"),
                    role: LineRole::Fast,
                    values: vec![Some(99.0); 3],
                },
                average(),
            ],
        );
        let text = describe_position(&asset, &crossover).unwrap();
        assert!(text.contains("has stayed out of the market"));
        assert!(text.contains("The 20-session average is 1.0% below the 50-session average."));
    }

    #[test]
    fn recent_decisions_newest_first() {
        let asset = sample_asset();
        let results = vec![compare(&asset, &strategies::catalogue()).unwrap().unwrap()];
        let all = recent_decisions(&results, 10_000);
        assert!(all.windows(2).all(|w| w[0].date >= w[1].date));
        let last_month = recent_decisions(&results, 30);
        let latest = *results[0].dates.last().unwrap();
        assert!(
            last_month
                .iter()
                .all(|d| d.date > latest - chrono::Days::new(30))
        );
        assert!(last_month.len() < all.len());
    }

    #[test]
    fn portfolios_run_on_common_dates() {
        let a = sample_asset();
        let mut b = sample_asset();
        b.id = String::from("other");
        b.name = String::from("Other");
        // b misses ten days: they are dropped from the common dates.
        for _ in 0..10 {
            b.dates.remove(300);
            b.closes.remove(300);
        }
        let rule = portfolios::RiskParity {
            assets: vec![a.id.clone(), b.id.clone()],
            window: 60,
        };
        let yield_dates = vec![a.dates[0]];
        let results = compare_portfolio(&rule, &[&a, &b], &yield_dates, &[2.0])
            .unwrap()
            .unwrap();
        assert_eq!(results.id, "risk-parity");
        assert_eq!(results.dates.len(), a.dates.len() - 10 - 60);
        let kinds: Vec<RuleKind> = results.rules.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [RuleKind::Benchmark, RuleKind::Strategy, RuleKind::Cash]
        );
        assert!(results.rules[1].cost_drag.unwrap() >= 0.0);
        let total: f64 = results.weights.iter().map(|(_, w)| w).sum();
        assert!((total - 1.0).abs() < 1e-9);
        assert!(results.rebalanced.is_some());
        assert!(results.description.contains("Sample and Other"));
        assert!(results_table(&[results.group()]).contains("portfolio"));
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("20/50 crossover"), "20-50-crossover");
        assert_eq!(
            slug("Cross-asset momentum (top 3)"),
            "cross-asset-momentum-top-3"
        );
        assert_eq!(slug("60/40"), "60-40");
    }

    #[test]
    fn probabilities_never_claim_certainty() {
        assert_eq!(format_probability(0.9999), "> 99%");
        assert_eq!(format_probability(0.001), "< 1%");
        assert_eq!(format_probability(0.5), "50%");
    }

    #[test]
    fn short_history_is_skipped() {
        let mut asset = sample_asset();
        asset.dates.truncate(200);
        asset.closes.truncate(200);
        asset.cash.truncate(200);
        assert!(compare(&asset, &strategies::catalogue()).unwrap().is_none());
    }
}
