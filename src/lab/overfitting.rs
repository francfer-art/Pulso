//! Overfitting checks (phase L4): what happens when you search for the best
//! parameter, as almost everybody does.
//!
//! For each market, a fixed **search space** of 67 variants (filters,
//! crossovers and momentum with many lookbacks, chosen before looking at
//! any result) is backtested with costs. Then:
//!
//! - **Sensitivity maps**: the Sharpe ratio of every variant. A "best"
//!   parameter that is an island among poor neighbours is likely noise.
//! - **Deflated Sharpe Ratio** (Bailey & López de Prado, 2014): the Sharpe
//!   ratio the best of N skill-less variants would show by luck alone, and
//!   the probability that the winner's true Sharpe is above zero once the N
//!   tries are accounted for.
//! - **Probability of Backtest Overfitting** (Bailey, Borwein, López de
//!   Prado & Zhu, 2015), by combinatorially symmetric cross-validation: split
//!   the history into 16 blocks, use every choice of 8 as the in-sample half
//!   (12,870 ways), pick the best variant there and see where it ranks in the
//!   other half. PBO is the share of splits where it lands below the median.
//! - **Walk-forward**: every January, pick the best variant using only the
//!   past, hold it for the year, and measure the stitched result.

use chrono::{Datelike, NaiveDate};

use super::LabAsset;
use super::engine::{self, BacktestError, Settings, daily_returns};
use super::positions;
use super::rules::{self, Targets};
use super::stats;
use super::strategies::{Momentum, MovingAverageCrossover, MovingAverageFilter, Strategy};
use crate::metrics;

/// Filter windows of the search space, in sessions.
pub const FILTER_WINDOWS: [usize; 30] = [
    10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160, 170, 180, 190, 200, 210,
    220, 230, 240, 250, 260, 270, 280, 290, 300,
];
/// Fast and slow averages of the crossovers (only pairs with fast < slow).
pub const CROSSOVER_FAST: [usize; 5] = [5, 10, 20, 30, 50];
pub const CROSSOVER_SLOW: [usize; 6] = [50, 100, 150, 200, 250, 300];
/// Momentum lookbacks, in sessions (one week to one year).
pub const MOMENTUM_LOOKBACKS: [usize; 8] = [5, 10, 21, 42, 63, 126, 189, 252];
/// Blocks the history is cut into for the PBO (must be even, at most 20).
pub const PBO_BLOCKS: usize = 16;
/// Years of history before the first walk-forward choice.
pub const WALK_FORWARD_MIN_YEARS: i32 = 5;

/// One variant of the search space.
pub struct Variant {
    pub name: String,
    pub strategy: Box<dyn Strategy>,
}

/// The search space: every variant tried on each market, in a fixed order.
pub fn search_space() -> Vec<Variant> {
    let mut out: Vec<Variant> = Vec::new();
    let mut add = |strategy: Box<dyn Strategy>| {
        out.push(Variant {
            name: strategy.name(),
            strategy,
        })
    };
    for window in FILTER_WINDOWS {
        add(Box::new(MovingAverageFilter { window }));
    }
    for fast in CROSSOVER_FAST {
        for slow in CROSSOVER_SLOW {
            if fast < slow {
                add(Box::new(MovingAverageCrossover { fast, slow }));
            }
        }
    }
    for lookback in MOMENTUM_LOOKBACKS {
        add(Box::new(Momentum { lookback }));
    }
    out
}

/// The Sharpe ratio a skill-less search would find by luck: the expected
/// maximum of `trials` Sharpe ratios whose true value is zero and whose
/// estimates vary with `variance` (per period):
///
/// `E[max] ≈ √V · ((1 − γ) · Φ⁻¹(1 − 1/N) + γ · Φ⁻¹(1 − 1/(N·e)))`
pub fn expected_max_sharpe(variance: f64, trials: usize) -> Option<f64> {
    if trials < 2 || variance < 0.0 {
        return None;
    }
    let n = trials as f64;
    let a = metrics::normal_quantile(1.0 - 1.0 / n)?;
    let b = metrics::normal_quantile(1.0 - 1.0 / (n * std::f64::consts::E))?;
    // γ ≈ 0.5772, the Euler-Mascheroni constant (in Rust's standard library).
    let gamma = std::f64::consts::EULER_GAMMA;
    Some(variance.sqrt() * ((1.0 - gamma) * a + gamma * b))
}

/// Deflated Sharpe Ratio of the chosen variant's daily `excess` returns,
/// given the per-period Sharpe ratios of every variant tried: the
/// Probabilistic Sharpe Ratio measured against the luck threshold
/// [`expected_max_sharpe`] instead of zero.
pub fn deflated_sharpe(excess: &[f64], trial_sharpes: &[f64]) -> Option<f64> {
    let n = excess.len();
    if n < 3 {
        return None;
    }
    let sr = metrics::mean(excess)? / metrics::sample_std_dev(excess).filter(|s| *s > 0.0)?;
    let skew = metrics::skewness(excess)?;
    let kurt = metrics::kurtosis(excess)?;
    let variance = metrics::sample_std_dev(trial_sharpes)?.powi(2);
    let threshold = expected_max_sharpe(variance, trial_sharpes.len())?;
    let spread = 1.0 - skew * sr + (kurt - 1.0) / 4.0 * sr * sr;
    if spread <= 0.0 {
        return None;
    }
    Some(metrics::normal_cdf(
        (sr - threshold) * ((n - 1) as f64).sqrt() / spread.sqrt(),
    ))
}

/// The result of the combinatorially symmetric cross-validation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pbo {
    /// Share of splits where the in-sample best ranks below the median out
    /// of sample.
    pub probability: f64,
    /// Number of splits tried.
    pub splits: usize,
}

/// Running sums of one variant over one block, to get Sharpe ratios of any
/// union of blocks without going through the days again.
#[derive(Clone, Copy, Default)]
struct BlockSums {
    count: f64,
    sum: f64,
    squares: f64,
}

/// Per-period Sharpe ratio from block sums (`None` without variance).
fn sharpe_of(blocks: &[BlockSums], mask: u32, inside: bool) -> Option<f64> {
    let mut total = BlockSums::default();
    for (k, b) in blocks.iter().enumerate() {
        if (mask >> k & 1 == 1) == inside {
            total.count += b.count;
            total.sum += b.sum;
            total.squares += b.squares;
        }
    }
    if total.count < 2.0 {
        return None;
    }
    let mean = total.sum / total.count;
    let variance = (total.squares - total.count * mean * mean) / (total.count - 1.0);
    (variance > 0.0).then(|| mean / variance.sqrt())
}

/// Probability of Backtest Overfitting of a search over the variants whose
/// daily excess returns are `excess[variant][day]` (all the same length).
pub fn probability_of_overfitting(excess: &[Vec<f64>], blocks: usize) -> Option<Pbo> {
    let n = excess.len();
    let days = excess.first()?.len();
    if n < 2 || blocks < 2 || !blocks.is_multiple_of(2) || blocks > 20 || days < blocks * 2 {
        return None;
    }
    // sums[variant][block]
    let sums: Vec<Vec<BlockSums>> = excess
        .iter()
        .map(|returns| {
            (0..blocks)
                .map(|k| {
                    let slice = &returns[k * days / blocks..(k + 1) * days / blocks];
                    BlockSums {
                        count: slice.len() as f64,
                        sum: slice.iter().sum(),
                        squares: slice.iter().map(|r| r * r).sum(),
                    }
                })
                .collect()
        })
        .collect();

    let mut splits = 0;
    let mut overfit = 0;
    // Every set of blocks/2 blocks, as the bits of a mask (like a C bitset).
    for mask in 0u32..(1 << blocks) {
        if mask.count_ones() as usize != blocks / 2 {
            continue;
        }
        let best = (0..n)
            .filter_map(|v| sharpe_of(&sums[v], mask, true).map(|s| (v, s)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((best, _)) = best else {
            continue;
        };
        let outside: Vec<Option<f64>> = (0..n).map(|v| sharpe_of(&sums[v], mask, false)).collect();
        let Some(target) = outside[best] else {
            continue;
        };
        // Relative rank of the in-sample winner out of sample, in (0, 1).
        let below = outside.iter().flatten().filter(|s| **s < target).count();
        let ties = outside.iter().flatten().filter(|s| **s == target).count();
        let rank = below as f64 + (ties as f64 + 1.0) / 2.0;
        let omega = rank / (n as f64 + 1.0);
        splits += 1;
        // logit(ω) ≤ 0 means "at or below the median".
        if omega <= 0.5 {
            overfit += 1;
        }
    }
    (splits > 0).then(|| Pbo {
        probability: overfit as f64 / splits as f64,
        splits,
    })
}

/// The walk-forward result over its out-of-sample period.
#[derive(Debug, Clone, PartialEq)]
pub struct WalkForward {
    /// First close of the out-of-sample period.
    pub from: NaiveDate,
    pub sharpe: Option<f64>,
    pub cagr: Option<f64>,
    /// The same period for always invested and for the classic 200-day filter.
    pub benchmark_sharpe: Option<f64>,
    pub filter_sharpe: Option<f64>,
    /// The variant chosen for each year.
    pub choices: Vec<(i32, String)>,
}

/// Everything L4 measures on one market.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub from: NaiveDate,
    pub variants: usize,
    /// Annualized Sharpe ratio of every variant, in search-space order.
    pub sharpes: Vec<(String, Option<f64>)>,
    pub benchmark_sharpe: Option<f64>,
    /// The best variant in hindsight and its annualized Sharpe ratio.
    pub best: Option<(String, f64)>,
    /// Share of variants with a higher Sharpe ratio than always invested.
    pub beating_benchmark: f64,
    /// Annualized Sharpe ratio the best of the variants would show by luck.
    pub luck_threshold: Option<f64>,
    pub deflated_sharpe: Option<f64>,
    pub pbo: Option<Pbo>,
    pub walk_forward: Option<WalkForward>,
}

impl Report {
    /// The annualized Sharpe ratio of a variant, by name.
    pub fn sharpe(&self, name: &str) -> Option<f64> {
        self.sharpes
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, s)| *s)
    }
}

/// Excess returns of a backtest after close `start` (returns minus cash).
fn excess_after(returns: &[f64], cash: &[f64], start: usize) -> Vec<f64> {
    returns[start + 1..]
        .iter()
        .zip(&cash[start + 1..])
        .map(|(r, c)| r - c)
        .collect()
}

/// Per-period Sharpe ratio of excess returns.
fn sharpe_per_period(excess: &[f64]) -> Option<f64> {
    let std = metrics::sample_std_dev(excess).filter(|s| *s > 0.0)?;
    Some(metrics::mean(excess)? / std)
}

/// Runs the overfitting checks on one market. `None` if its history is too
/// short for the slowest variant.
pub fn analyze(asset: &LabAsset) -> Result<Option<Report>, BacktestError> {
    let space = search_space();
    let days = asset.closes.len();
    let start = space
        .iter()
        .map(|v| v.strategy.first_decision())
        .max()
        .unwrap_or(0);
    if days <= start + PBO_BLOCKS * 2 {
        return Ok(None);
    }
    let annualize = f64::from(asset.days_per_year).sqrt();
    let returns: Vec<Vec<f64>> = daily_returns(&asset.closes)
        .into_iter()
        .map(|r| vec![r])
        .collect();
    let run = |targets: &Targets| engine::run(&returns, &asset.cash, targets, Settings::default());

    // Every variant, with costs.
    let mut targets_by_variant: Vec<Targets> = Vec::new();
    let mut excess: Vec<Vec<f64>> = Vec::new();
    for variant in &space {
        let targets = variant.strategy.targets(&asset.closes, asset.days_per_year);
        excess.push(excess_after(&run(&targets)?.returns, &asset.cash, start));
        targets_by_variant.push(targets);
    }
    let per_period: Vec<Option<f64>> = excess.iter().map(|e| sharpe_per_period(e)).collect();
    let sharpes: Vec<(String, Option<f64>)> = space
        .iter()
        .zip(&per_period)
        .map(|(v, s)| (v.name.clone(), s.map(|s| s * annualize)))
        .collect();

    let always = run(&rules::buy_and_hold(days, start))?;
    let benchmark_sharpe = sharpe_per_period(&excess_after(&always.returns, &asset.cash, start))
        .map(|s| s * annualize);
    let best_index = (0..space.len())
        .filter_map(|v| per_period[v].map(|s| (v, s)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(v, _)| v);
    let trial_sharpes: Vec<f64> = per_period.iter().flatten().copied().collect();
    let variance = metrics::sample_std_dev(&trial_sharpes).map(|s| s * s);

    Ok(Some(Report {
        from: asset.dates[start],
        variants: space.len(),
        best: best_index.and_then(|v| Some((space[v].name.clone(), sharpes[v].1?))),
        beating_benchmark: match benchmark_sharpe {
            Some(b) => {
                sharpes
                    .iter()
                    .filter(|(_, s)| s.is_some_and(|s| s > b))
                    .count() as f64
                    / space.len() as f64
            }
            None => 0.0,
        },
        luck_threshold: variance
            .and_then(|v| expected_max_sharpe(v, trial_sharpes.len()))
            .map(|t| t * annualize),
        deflated_sharpe: best_index.and_then(|v| deflated_sharpe(&excess[v], &trial_sharpes)),
        pbo: probability_of_overfitting(&excess, PBO_BLOCKS),
        walk_forward: walk_forward(asset, &space, &targets_by_variant, &excess, start)?,
        sharpes,
        benchmark_sharpe,
    }))
}

/// Every January, the variant with the best Sharpe ratio on all the history
/// so far (from `start`), held for that year. The stitched positions go
/// through the engine again, so changing variant pays its costs too.
fn walk_forward(
    asset: &LabAsset,
    space: &[Variant],
    targets: &[Targets],
    excess: &[Vec<f64>],
    start: usize,
) -> Result<Option<WalkForward>, BacktestError> {
    let dates = &asset.dates;
    let days = dates.len();
    let first_year = dates[start].year() + WALK_FORWARD_MIN_YEARS;
    let held: Vec<Vec<f64>> = targets.iter().map(|t| positions::held_weights(t)).collect();

    let mut stitched: Targets = vec![None; days];
    let mut choices = Vec::new();
    let mut oos_start = None;
    for year in first_year..=dates[days - 1].year() {
        // First close of the year, and of the next one.
        let begin = dates.partition_point(|d| d.year() < year);
        let end = dates.partition_point(|d| d.year() <= year);
        if begin >= end || begin <= start + 1 {
            continue;
        }
        // Training: the excess returns from `start` to the close before `begin`.
        let train = begin - start - 1;
        let Some(choice) = (0..space.len())
            .filter_map(|v| sharpe_per_period(&excess[v][..train]).map(|s| (v, s)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(v, _)| v)
        else {
            continue;
        };
        for t in begin..end {
            stitched[t] = Some(vec![held[choice][t]]);
        }
        choices.push((year, space[choice].name.clone()));
        oos_start.get_or_insert(begin);
    }
    let Some(oos) = oos_start else {
        return Ok(None);
    };

    let returns: Vec<Vec<f64>> = daily_returns(&asset.closes)
        .into_iter()
        .map(|r| vec![r])
        .collect();
    let run = |targets: &Targets| engine::run(&returns, &asset.cash, targets, Settings::default());
    let annual = |backtest: &engine::Backtest| {
        stats::summarize(dates, backtest, &asset.cash, oos, asset.days_per_year)
    };
    let walk = annual(&run(&stitched)?);
    let always = annual(&run(&rules::buy_and_hold(days, oos))?);
    let filter = MovingAverageFilter { window: 200 };
    let classic = annual(&run(&filter.targets(&asset.closes, asset.days_per_year))?);
    let sharpe = |s: Option<stats::Summary>| s.and_then(|s| s.sharpe).map(|e| e.annualized);
    Ok(Some(WalkForward {
        from: dates[oos],
        sharpe: sharpe(walk),
        cagr: walk.and_then(|s| s.cagr),
        benchmark_sharpe: sharpe(always),
        filter_sharpe: sharpe(classic),
        choices,
    }))
}

/// The report in plain sentences, most important first. Descriptive only.
pub fn describe(report: &Report) -> Vec<String> {
    use crate::format::{format_date, format_number, format_percent};
    let two = |v: f64| format_number(v, 2);
    let mut out = Vec::new();
    if let Some(b) = report.benchmark_sharpe {
        out.push(format!(
            "Of the {} variants tried since {} ({} moving-average filters, {} average crossovers and {} momentum lookbacks), {} had a higher Sharpe ratio than always invested ({}).",
            report.variants,
            format_date(report.from),
            FILTER_WINDOWS.len(),
            report.variants - FILTER_WINDOWS.len() - MOMENTUM_LOOKBACKS.len(),
            MOMENTUM_LOOKBACKS.len(),
            format_percent(report.beating_benchmark, 0),
            two(b)
        ));
    }
    if let (Some((name, sharpe)), Some(threshold)) = (&report.best, report.luck_threshold) {
        let mut text = format!(
            "The best in hindsight, the {name}, reached a Sharpe ratio of {}. The best of {} variants with no skill at all would show about {} by luck alone",
            two(*sharpe),
            report.variants,
            two(threshold)
        );
        if let Some(dsr) = report.deflated_sharpe {
            text.push_str(&format!(
                "; once the {} tries are counted, the probability that its true Sharpe ratio is above zero (deflated Sharpe ratio) is {}.",
                report.variants,
                super::format_probability(dsr)
            ));
        } else {
            text.push('.');
        }
        out.push(text);
    }
    if let Some(pbo) = report.pbo {
        out.push(format!(
            "Probability of backtest overfitting: {}. In {} ways of splitting the history into two halves, the best variant of one half ranked below the median in the other that share of the time (50% would mean the choice carries no information).",
            format_percent(pbo.probability, 0),
            format_number(pbo.splits as f64, 0)
        ));
    }
    if let Some(wf) = &report.walk_forward
        && let (Some(s), Some(b)) = (wf.sharpe, wf.benchmark_sharpe)
    {
        let filter = wf
            .filter_sharpe
            .map(|f| format!(" and {} for the 200-day filter", two(f)))
            .unwrap_or_default();
        out.push(format!(
            "Choosing the best variant every January using only the past (walk-forward) gave a Sharpe ratio of {} from {}, against {} for always invested{filter} over the same years.",
            two(s),
            format_date(wf.from),
            two(b)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny deterministic random generator for tests (an LCG, like C's rand()).
    struct Lcg(u64);

    impl Lcg {
        /// Roughly normal noise: the sum of 12 uniforms minus 6.
        fn noise(&mut self) -> f64 {
            (0..12)
                .map(|_| {
                    self.0 = self
                        .0
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1);
                    (self.0 >> 11) as f64 / (1u64 << 53) as f64
                })
                .sum::<f64>()
                - 6.0
        }
    }

    #[test]
    fn search_space_has_67_variants() {
        let space = search_space();
        assert_eq!(space.len(), 30 + 29 + 8);
        assert_eq!(space[0].name, "10-day filter");
        assert!(space.iter().any(|v| v.name == "5/300 crossover"));
        assert!(!space.iter().any(|v| v.name == "50/50 crossover"));
    }

    #[test]
    fn luck_threshold_grows_with_the_number_of_tries() {
        let few = expected_max_sharpe(1.0, 10).unwrap();
        let many = expected_max_sharpe(1.0, 1000).unwrap();
        // The best of 10 standard normals is about 1.54 on average.
        assert!((few - 1.54).abs() < 0.05, "{few}");
        assert!(many > few);
        assert_eq!(expected_max_sharpe(1.0, 1), None);
    }

    #[test]
    fn pure_noise_is_overfit_about_half_the_time() {
        let mut rng = Lcg(7);
        let excess: Vec<Vec<f64>> = (0..20)
            .map(|_| (0..800).map(|_| 0.01 * rng.noise()).collect())
            .collect();
        let pbo = probability_of_overfitting(&excess, 8).unwrap();
        assert_eq!(pbo.splits, 70, "8 choose 4");
        assert!(pbo.probability > 0.25 && pbo.probability < 0.75, "{pbo:?}");
    }

    #[test]
    fn a_real_edge_is_not_overfit() {
        let mut rng = Lcg(11);
        // Variant 0 earns a clear edge; the others are noise.
        let excess: Vec<Vec<f64>> = (0..20)
            .map(|v| {
                let edge = if v == 0 { 0.004 } else { 0.0 };
                (0..800).map(|_| edge + 0.01 * rng.noise()).collect()
            })
            .collect();
        let pbo = probability_of_overfitting(&excess, 8).unwrap();
        assert!(pbo.probability < 0.05, "{pbo:?}");
        // And its deflated Sharpe ratio stays high.
        let sharpes: Vec<f64> = excess.iter().filter_map(|e| sharpe_per_period(e)).collect();
        assert!(deflated_sharpe(&excess[0], &sharpes).unwrap() > 0.95);
        // The best of pure noise does not survive deflation.
        let noise_best = (1..20)
            .max_by(|&a, &b| sharpes[a].total_cmp(&sharpes[b]))
            .unwrap();
        let noise: Vec<f64> = sharpes[1..].to_vec();
        assert!(deflated_sharpe(&excess[noise_best], &noise).unwrap() < 0.9);
    }

    #[test]
    fn pbo_needs_enough_data() {
        assert_eq!(probability_of_overfitting(&[vec![0.0; 10]], 4), None);
        assert_eq!(
            probability_of_overfitting(&[vec![0.0; 10], vec![0.0; 10]], 3),
            None
        );
    }

    #[test]
    fn analyze_a_market() {
        let start = NaiveDate::from_ymd_opt(2000, 1, 3).unwrap();
        let days = 3000;
        let mut rng = Lcg(3);
        let dates: Vec<NaiveDate> = (0..days)
            .map(|i| start + chrono::Days::new((i * 7 / 5) as u64))
            .collect();
        let mut closes = vec![100.0];
        for _ in 1..days {
            let last: f64 = *closes.last().unwrap();
            closes.push(last * (1.0 + 0.0003 + 0.01 * rng.noise()));
        }
        let asset = LabAsset {
            id: String::from("x"),
            name: String::from("X"),
            ticker: String::from("X"),
            cash: vec![0.0001; days],
            dates,
            closes,
            days_per_year: 252,
            spikes: Vec::new(),
        };
        let report = analyze(&asset).unwrap().unwrap();
        assert_eq!(report.variants, 67);
        assert_eq!(report.sharpes.len(), 67);
        let (best, best_sharpe) = report.best.clone().unwrap();
        assert_eq!(report.sharpe(&best), Some(best_sharpe));
        assert!(report.luck_threshold.unwrap() > 0.0);
        let dsr = report.deflated_sharpe.unwrap();
        assert!((0.0..=1.0).contains(&dsr));
        assert_eq!(report.pbo.unwrap().splits, 12_870, "16 choose 8");
        let wf = report.walk_forward.as_ref().unwrap();
        assert!(wf.from.year() >= report.from.year() + WALK_FORWARD_MIN_YEARS);
        assert!(!wf.choices.is_empty());
        assert!(wf.sharpe.is_some() && wf.benchmark_sharpe.is_some());
        let text = describe(&report);
        assert_eq!(text.len(), 4);
        for sentence in &text {
            assert_eq!(crate::summary::find_forbidden(sentence), None, "{sentence}");
        }
    }
}
