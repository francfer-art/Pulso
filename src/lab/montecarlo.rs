//! Monte Carlo (phase L5): how much a rule's result depends on the one
//! history that happened.
//!
//! **Stationary bootstrap** (Politis & Romano, 1994). A new, alternative
//! history is built by gluing together blocks of real days, starting at
//! random places, with random lengths (geometric, 20 sessions on average).
//! Blocks keep the short-term patterns of markets (calm and stormy weeks);
//! random lengths keep the result stationary. The rule's and always
//! invested's returns are resampled *on the same days*, so each scenario is
//! a fair duel. From thousands of scenarios: ranges of CAGR and maximum
//! drawdown, and the share of histories in which the rule came out ahead.
//!
//! **"Monkeys"**: thousands of random rules with the same time in the market
//! and the same number of trades as the real one, run through the engine
//! with costs. If the real rule's Sharpe ratio does not beat most of them,
//! its timing added nothing that chance could not.

use super::engine::{self, Settings};
use super::random::{SplitMix64, scenario_seed};
use super::rules::Targets;
use super::{AssetResults, LabAsset, RuleKind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Resampled histories per rule and market.
pub const SCENARIOS: usize = 2_000;
/// Random rules per rule and market.
pub const MONKEYS: usize = 1_000;
/// Average block length of the bootstrap, in sessions (about a month).
pub const MEAN_BLOCK: f64 = 20.0;

/// Day indices of one stationary-bootstrap history of `n` days: each day
/// continues the current block (wrapping around at the end) or, with
/// probability `1 / mean_block`, starts a new block at a random day.
pub fn stationary_bootstrap(n: usize, mean_block: f64, rng: &mut SplitMix64) -> Vec<usize> {
    let mut out = Vec::with_capacity(n);
    if n == 0 {
        return out;
    }
    let restart = 1.0 / mean_block.max(1.0);
    let mut day = rng.below(n);
    for k in 0..n {
        if k > 0 {
            day = if rng.next_f64() < restart {
                rng.below(n)
            } else {
                (day + 1) % n
            };
        }
        out.push(day);
    }
    out
}

/// The 5th, 50th and 95th percentiles of a set of values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantiles {
    pub p5: f64,
    pub p50: f64,
    pub p95: f64,
}

/// Percentiles with linear interpolation between sorted values.
pub fn quantiles(values: &[f64]) -> Option<Quantiles> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let position = q * (sorted.len() - 1) as f64;
        let (low, high) = (position.floor() as usize, position.ceil() as usize);
        sorted[low] + (sorted[high] - sorted[low]) * (position - low as f64)
    };
    Some(Quantiles {
        p5: at(0.05),
        p50: at(0.50),
        p95: at(0.95),
    })
}

/// Growth, worst drawdown and Sharpe ratio of one sequence of daily returns.
struct PathStats {
    growth: f64,
    max_drawdown: f64,
    /// Per period, on returns above cash.
    sharpe: Option<f64>,
}

fn path_stats(returns: impl Iterator<Item = (f64, f64)>) -> PathStats {
    let (mut equity, mut peak, mut worst) = (1.0_f64, 1.0_f64, 0.0_f64);
    let (mut n, mut sum, mut squares) = (0.0, 0.0, 0.0);
    for (r, cash) in returns {
        equity *= 1.0 + r;
        peak = peak.max(equity);
        worst = worst.min(equity / peak - 1.0);
        let e = r - cash;
        n += 1.0;
        sum += e;
        squares += e * e;
    }
    let sharpe = (n > 1.0)
        .then(|| {
            let mean = sum / n;
            let variance = (squares - n * mean * mean) / (n - 1.0);
            (variance > 0.0).then(|| mean / variance.sqrt())
        })
        .flatten();
    PathStats {
        growth: equity,
        max_drawdown: worst,
        sharpe,
    }
}

/// Bootstrap results for one rule against always invested.
#[derive(Debug, Clone, PartialEq)]
pub struct Bootstrap {
    pub scenarios: usize,
    pub cagr: Quantiles,
    pub benchmark_cagr: Quantiles,
    pub max_drawdown: Quantiles,
    pub benchmark_max_drawdown: Quantiles,
    /// Share of scenarios where the rule's CAGR beat always invested.
    pub beats_cagr: f64,
    /// Share of scenarios where the rule's Sharpe ratio beat always invested.
    pub beats_sharpe: f64,
    /// Rule CAGR minus always invested CAGR, in every scenario.
    pub differences: Vec<f64>,
}

/// Resamples the rule's and the benchmark's daily returns (and cash) on the
/// same days, `scenarios` times. `years` turns growth into CAGR.
pub fn bootstrap(
    rule: &[f64],
    benchmark: &[f64],
    cash: &[f64],
    years: f64,
    scenarios: usize,
    seed: u64,
) -> Option<Bootstrap> {
    let n = rule.len();
    if n < 2 || benchmark.len() != n || cash.len() != n || years <= 0.0 || scenarios == 0 {
        return None;
    }
    let cagr = |growth: f64| {
        if growth > 0.0 {
            growth.powf(1.0 / years) - 1.0
        } else {
            -1.0
        }
    };
    let mut rule_cagr = Vec::with_capacity(scenarios);
    let mut bench_cagr = Vec::with_capacity(scenarios);
    let mut rule_dd = Vec::with_capacity(scenarios);
    let mut bench_dd = Vec::with_capacity(scenarios);
    let mut sharper = 0;
    for s in 0..scenarios {
        let mut rng = SplitMix64::new(scenario_seed(seed, s));
        let days = stationary_bootstrap(n, MEAN_BLOCK, &mut rng);
        let a = path_stats(days.iter().map(|&d| (rule[d], cash[d])));
        let b = path_stats(days.iter().map(|&d| (benchmark[d], cash[d])));
        rule_cagr.push(cagr(a.growth));
        bench_cagr.push(cagr(b.growth));
        rule_dd.push(a.max_drawdown);
        bench_dd.push(b.max_drawdown);
        if let (Some(x), Some(y)) = (a.sharpe, b.sharpe)
            && x > y
        {
            sharper += 1;
        }
    }
    let differences: Vec<f64> = rule_cagr
        .iter()
        .zip(&bench_cagr)
        .map(|(a, b)| a - b)
        .collect();
    Some(Bootstrap {
        scenarios,
        cagr: quantiles(&rule_cagr)?,
        benchmark_cagr: quantiles(&bench_cagr)?,
        max_drawdown: quantiles(&rule_dd)?,
        benchmark_max_drawdown: quantiles(&bench_dd)?,
        beats_cagr: differences.iter().filter(|d| **d > 0.0).count() as f64 / scenarios as f64,
        beats_sharpe: sharper as f64 / scenarios as f64,
        differences,
    })
}

/// How the real rule compares with random rules of the same shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Monkeys {
    pub count: usize,
    /// The real rule's annualized Sharpe ratio.
    pub rule_sharpe: f64,
    /// Share of random rules with a lower Sharpe ratio.
    pub better_than: f64,
    /// Percentiles of the random rules' annualized Sharpe ratios.
    pub sharpes: Quantiles,
}

/// Random all-in/all-out positions from close `start`: a two-state chain
/// that is invested `exposure` of the time and changes position about
/// `changes` times over the period.
pub fn random_positions(
    days: usize,
    start: usize,
    exposure: f64,
    changes: usize,
    rng: &mut SplitMix64,
) -> Targets {
    let n = days.saturating_sub(start).max(1) as f64;
    let rate = changes.max(1) as f64 / n;
    // Leaving rate a and entering rate b such that the chain is invested
    // a fraction b / (a + b) = exposure of the time and switches at `rate`:
    // exposure · a + (1 − exposure) · b = rate.
    let leave = (rate / (2.0 * exposure)).min(1.0);
    let enter = (rate / (2.0 * (1.0 - exposure))).min(1.0);
    let mut invested = rng.next_f64() < exposure;
    (0..days)
        .map(|t| {
            if t < start {
                return None;
            }
            if t > start {
                let flip = if invested { leave } else { enter };
                if rng.next_f64() < flip {
                    invested = !invested;
                }
            }
            Some(vec![if invested { 1.0 } else { 0.0 }])
        })
        .collect()
}

/// Runs `count` random rules with the rule's `exposure` and number of
/// `changes` through the engine (with costs), from close `start`.
/// `returns[day]` and `cash[day]` cover the whole history. `None` for a
/// rule almost always in or out (nothing to randomize).
#[allow(clippy::too_many_arguments)]
pub fn monkeys(
    returns: &[Vec<f64>],
    cash: &[f64],
    start: usize,
    exposure: f64,
    changes: usize,
    rule_sharpe: f64,
    days_per_year: u32,
    count: usize,
    seed: u64,
) -> Option<Monkeys> {
    if !(0.02..=0.98).contains(&exposure) || count == 0 {
        return None;
    }
    let days = returns.len();
    let annualize = f64::from(days_per_year).sqrt();
    let mut sharpes = Vec::with_capacity(count);
    for m in 0..count {
        let mut rng = SplitMix64::new(scenario_seed(seed, m));
        let targets = random_positions(days, start, exposure, changes, &mut rng);
        let backtest = engine::run(returns, cash, &targets, Settings::default()).ok()?;
        let stats = path_stats(
            backtest.returns[start + 1..]
                .iter()
                .zip(&cash[start + 1..])
                .map(|(r, c)| (*r, *c)),
        );
        if let Some(s) = stats.sharpe {
            sharpes.push(s * annualize);
        }
    }
    Some(Monkeys {
        count: sharpes.len(),
        rule_sharpe,
        better_than: sharpes.iter().filter(|s| **s < rule_sharpe).count() as f64
            / sharpes.len().max(1) as f64,
        sharpes: quantiles(&sharpes)?,
    })
}

/// Both simulations for one rule on one market.
#[derive(Debug, Clone, PartialEq)]
pub struct MonteCarlo {
    pub bootstrap: Option<Bootstrap>,
    pub monkeys: Option<Monkeys>,
}

/// Both simulations for rule `rule` of `results` (a market's results),
/// with `market` the same market's lab data.
pub fn analyze_rule(
    market: &LabAsset,
    results: &AssetResults,
    rule: usize,
    scenarios: usize,
    monkey_count: usize,
) -> Option<MonteCarlo> {
    let result = results.rules.get(rule)?;
    let benchmark = results
        .rules
        .iter()
        .find(|r| r.kind == RuleKind::Benchmark)?;
    // The window starts at close `start` of the market's full history.
    let start = market.dates.len().checked_sub(results.dates.len())?;
    let cash = &market.cash[start + 1..];
    let seed = super::random::seed_from(&format!("{}/{}", results.id, result.name));
    let bootstrap = bootstrap(
        &returns_from_equity(&result.equity),
        &returns_from_equity(&benchmark.equity),
        cash,
        result.summary.years,
        scenarios,
        seed,
    );

    // Random rules only make sense for all-in/all-out rules.
    let activity = result.activity.as_ref()?;
    let monkeys = match (activity.continuous, result.summary.sharpe) {
        (false, Some(sharpe)) => {
            let returns: Vec<Vec<f64>> = engine::daily_returns(&market.closes)
                .into_iter()
                .map(|r| vec![r])
                .collect();
            monkeys(
                &returns,
                &market.cash,
                start,
                result.summary.exposure,
                activity.switches.len(),
                sharpe.annualized,
                market.days_per_year,
                monkey_count,
                seed ^ 0x6D6F_6E6B_6579, // "monkey": a different stream
            )
        }
        _ => None,
    };
    Some(MonteCarlo { bootstrap, monkeys })
}

/// Runs both simulations for every strategy on every market, in parallel,
/// and stores them in `results`. Returns the number of threads used.
///
/// Each thread takes the next job from a shared atomic counter (C's
/// `atomic_fetch_add`) until none are left, and keeps its own results; the
/// data is only read, so the compiler can prove there are no data races and
/// no mutex is needed. Every scenario has its own seed, so the results are
/// the same with 1 thread or 16.
pub fn simulate_all(
    markets: &[LabAsset],
    results: &mut [AssetResults],
    scenarios: usize,
    monkey_count: usize,
) -> usize {
    // (result index, rule index, market index) of every strategy.
    let jobs: Vec<(usize, usize, usize)> = results
        .iter()
        .enumerate()
        .filter_map(|(r, res)| {
            let m = markets.iter().position(|m| m.id == res.id)?;
            Some((r, m, res))
        })
        .flat_map(|(r, m, res)| {
            res.rules
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.kind == RuleKind::Strategy)
                .map(move |(k, _)| (r, k, m))
        })
        .collect();
    let threads = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(jobs.len())
        .max(1);

    let next = AtomicUsize::new(0);
    let shared: &[AssetResults] = results;
    let done: Vec<(usize, Option<MonteCarlo>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let j = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&(r, k, m)) = jobs.get(j) else {
                            break;
                        };
                        let outcome =
                            analyze_rule(&markets[m], &shared[r], k, scenarios, monkey_count);
                        mine.push((j, outcome));
                    }
                    mine
                })
            })
            .collect();
        // A worker can only fail by panicking; its jobs are then left empty.
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    });

    // Back on one thread: now `results` can be written.
    for (j, outcome) in done {
        let (r, k, _) = jobs[j];
        results[r].rules[k].montecarlo = outcome;
    }
    threads
}

/// Daily returns from an equity curve that starts at 1.
pub fn returns_from_equity(equity: &[f64]) -> Vec<f64> {
    equity.windows(2).map(|w| w[1] / w[0] - 1.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_indices_form_blocks() {
        let mut rng = SplitMix64::new(1);
        let idx = stationary_bootstrap(1000, 20.0, &mut rng);
        assert_eq!(idx.len(), 1000);
        assert!(idx.iter().all(|&d| d < 1000));
        // Most steps continue the block: about 1 in 20 restarts.
        let restarts = idx.windows(2).filter(|w| w[1] != (w[0] + 1) % 1000).count();
        assert!((25..80).contains(&restarts), "{restarts} restarts");
        assert!(stationary_bootstrap(0, 20.0, &mut rng).is_empty());
    }

    #[test]
    fn quantiles_by_hand() {
        let q = quantiles(&[5.0, 1.0, 3.0, 2.0, 4.0]).unwrap();
        assert_eq!(q.p50, 3.0);
        assert!((q.p5 - 1.2).abs() < 1e-12);
        assert!((q.p95 - 4.8).abs() < 1e-12);
        assert_eq!(quantiles(&[]), None);
    }

    #[test]
    fn identical_rules_never_beat_each_other() {
        let returns: Vec<f64> = (0..500).map(|i| 0.001 * ((i % 7) as f64 - 3.0)).collect();
        let cash = vec![0.0; 500];
        let b = bootstrap(&returns, &returns, &cash, 2.0, 200, 9).unwrap();
        assert_eq!(b.beats_cagr, 0.0);
        assert_eq!(b.beats_sharpe, 0.0);
        assert_eq!(b.cagr, b.benchmark_cagr);
        assert!(b.differences.iter().all(|d| *d == 0.0));
    }

    #[test]
    fn a_rule_that_avoids_the_falls_wins_most_scenarios() {
        // The benchmark alternates +1% and −1%; the rule takes the gains only.
        let benchmark: Vec<f64> = (0..600)
            .map(|i| if i % 2 == 0 { 0.01 } else { -0.01 })
            .collect();
        let rule: Vec<f64> = benchmark.iter().map(|r| r.max(0.0)).collect();
        let cash = vec![0.0; 600];
        let b = bootstrap(&rule, &benchmark, &cash, 2.4, 300, 5).unwrap();
        assert!(b.beats_cagr > 0.99);
        assert!(b.cagr.p5 > b.benchmark_cagr.p95);
        assert!(b.max_drawdown.p50 > b.benchmark_max_drawdown.p50);
    }

    #[test]
    fn same_seed_same_result() {
        let r: Vec<f64> = (0..300)
            .map(|i| 0.002 * ((i * 7 % 11) as f64 - 5.0))
            .collect();
        let c = vec![0.0001; 300];
        let x = bootstrap(&r, &c, &c, 1.2, 50, 77).unwrap();
        let y = bootstrap(&r, &c, &c, 1.2, 50, 77).unwrap();
        assert_eq!(x, y);
        let z = bootstrap(&r, &c, &c, 1.2, 50, 78).unwrap();
        assert_ne!(x.differences, z.differences);
    }

    #[test]
    fn random_positions_match_exposure_and_changes() {
        let mut rng = SplitMix64::new(3);
        let targets = random_positions(20_000, 100, 0.7, 200, &mut rng);
        let weights: Vec<f64> = targets[100..]
            .iter()
            .map(|t| t.as_ref().unwrap()[0])
            .collect();
        let exposure = weights.iter().sum::<f64>() / weights.len() as f64;
        let changes = weights.windows(2).filter(|w| w[0] != w[1]).count();
        assert!((exposure - 0.7).abs() < 0.08, "{exposure}");
        assert!((120..300).contains(&changes), "{changes}");
        assert!(targets[..100].iter().all(Option::is_none));
    }

    #[test]
    fn monkeys_rank_a_perfect_timer_at_the_top() {
        // Prices go up on even days and down on odd days; a perfect timer
        // (in on the up days) would have a huge Sharpe ratio.
        let returns: Vec<Vec<f64>> = (0..800)
            .map(|i| vec![if i % 2 == 0 { 0.01 } else { -0.01 }])
            .collect();
        let cash = vec![0.0; 800];
        let m = monkeys(&returns, &cash, 10, 0.5, 400, 10.0, 252, 100, 1).unwrap();
        assert_eq!(m.count, 100);
        assert_eq!(m.better_than, 1.0);
        assert!(m.sharpes.p95 < 10.0);
        // Nearly always invested: nothing to randomize.
        assert_eq!(
            monkeys(&returns, &cash, 10, 0.99, 3, 0.5, 252, 100, 1),
            None
        );
    }

    #[test]
    fn parallel_equals_sequential() {
        let market = crate::lab::tests::sample_asset();
        let catalogue = crate::lab::strategies::catalogue();
        let mut results = vec![crate::lab::compare(&market, &catalogue).unwrap().unwrap()];
        let threads = simulate_all(std::slice::from_ref(&market), &mut results, 40, 20);
        assert!(threads >= 1);
        for (k, rule) in results[0].rules.iter().enumerate() {
            if rule.kind == RuleKind::Strategy {
                // The same numbers as one rule computed alone, on one thread.
                let alone = analyze_rule(&market, &results[0], k, 40, 20);
                assert_eq!(rule.montecarlo, alone, "{}", rule.name);
                let mc = rule.montecarlo.as_ref().unwrap();
                assert_eq!(mc.bootstrap.as_ref().unwrap().scenarios, 40);
                let continuous = rule.activity.as_ref().unwrap().continuous;
                assert_eq!(mc.monkeys.is_none(), continuous, "{}", rule.name);
            } else {
                assert!(rule.montecarlo.is_none(), "benchmarks are not simulated");
            }
        }
    }

    #[test]
    fn equity_to_returns() {
        let r = returns_from_equity(&[1.0, 1.1, 0.99]);
        assert!((r[0] - 0.1).abs() < 1e-12 && (r[1] + 0.1).abs() < 1e-12);
    }
}
