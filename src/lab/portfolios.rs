//! Multi-asset rules: how to split money among several markets.
//!
//! Unlike a [`super::strategies::Strategy`], which runs on every market on
//! its own, a portfolio rule works on a fixed set of markets aligned on the
//! dates they all traded (a [`Panel`]). It rebalances at most once a month,
//! on the first close of each month: the targets of the other days are
//! `None`, so weights drift with prices in between.

use chrono::{Datelike, NaiveDate};

use super::rules::Targets;
use crate::format::format_percent;
use crate::metrics;

/// Several markets aligned on common dates, plus the cash return.
pub struct Panel<'a> {
    pub dates: &'a [NaiveDate],
    /// `closes[asset][day]`, in the order of [`Portfolio::assets`].
    pub closes: &'a [Vec<f64>],
    /// Cash return of each day.
    pub cash: &'a [f64],
}

impl Panel<'_> {
    /// Whether day `t` is a rebalancing day for a rule that can first decide
    /// on day `first`: that day itself, then the first close of every month.
    fn rebalances(&self, t: usize, first: usize) -> bool {
        t == first || (t > first && self.dates[t].month() != self.dates[t - 1].month())
    }

    /// Simple return of asset `a` from close `from` to close `to`.
    fn change(&self, a: usize, from: usize, to: usize) -> f64 {
        self.closes[a][to] / self.closes[a][from] - 1.0
    }
}

/// A rule that splits money among a fixed set of markets.
pub trait Portfolio {
    /// Short name, e.g. "Risk parity".
    fn name(&self) -> String;
    /// One sentence on how it splits the money; `names` are the display
    /// names of [`Portfolio::assets`], in the same order.
    fn description(&self, names: &[String]) -> String;
    /// Ids of the markets it uses (from `assets.toml`).
    fn assets(&self) -> Vec<String>;
    /// Index of the first close at which the rule can decide.
    fn first_decision(&self) -> usize;
    /// Target weights (one per asset) on rebalancing days, `None` otherwise.
    fn targets(&self, panel: &Panel) -> Targets;
}

/// "A, B and C".
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Fixed weights rebalanced every month (e.g. the classic 60/40).
pub struct FixedWeights {
    pub name: String,
    pub assets: Vec<String>,
    pub weights: Vec<f64>,
}

impl Portfolio for FixedWeights {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn description(&self, names: &[String]) -> String {
        let parts: Vec<String> = self
            .weights
            .iter()
            .zip(names)
            .map(|(w, name)| format!("{} {name}", format_percent(*w, 0)))
            .collect();
        format!(
            "{}, rebalanced on the first close of every month.",
            join_names(&parts)
        )
    }

    fn assets(&self) -> Vec<String> {
        self.assets.clone()
    }

    fn first_decision(&self) -> usize {
        0
    }

    fn targets(&self, panel: &Panel) -> Targets {
        (0..panel.dates.len())
            .map(|t| panel.rebalances(t, 0).then(|| self.weights.clone()))
            .collect()
    }
}

/// Risk parity (naive version): each market weighted by the inverse of its
/// recent volatility, so calmer markets get more money and each one
/// contributes a similar amount of risk.
pub struct RiskParity {
    pub assets: Vec<String>,
    pub window: usize,
}

impl Portfolio for RiskParity {
    fn name(&self) -> String {
        String::from("Risk parity")
    }

    fn description(&self, names: &[String]) -> String {
        format!(
            "{}, each weighted by the inverse of its volatility over the last {} sessions, so calmer markets get more money; rebalanced monthly.",
            join_names(names),
            self.window
        )
    }

    fn assets(&self) -> Vec<String> {
        self.assets.clone()
    }

    fn first_decision(&self) -> usize {
        self.window
    }

    fn targets(&self, panel: &Panel) -> Targets {
        let first = self.first_decision();
        (0..panel.dates.len())
            .map(|t| {
                if t < first || !panel.rebalances(t, first) {
                    return None;
                }
                let inverse: Vec<f64> = panel
                    .closes
                    .iter()
                    .map(|closes| {
                        let window = &closes[t - self.window..=t];
                        let returns: Vec<f64> =
                            window.windows(2).map(|p| p[1] / p[0] - 1.0).collect();
                        metrics::sample_std_dev(&returns)
                            .filter(|v| *v > 0.0)
                            .map_or(0.0, |v| 1.0 / v)
                    })
                    .collect();
                let total: f64 = inverse.iter().sum();
                let n = inverse.len() as f64;
                Some(if total > 0.0 {
                    inverse.iter().map(|x| x / total).collect()
                } else {
                    vec![1.0 / n; inverse.len()]
                })
            })
            .collect()
    }
}

/// Cross-asset momentum: every month, the `top` markets with the highest
/// return from `lookback` to `skip` sessions ago, in equal parts. Skipping
/// the last month is the standard "12-1" definition: the most recent month
/// tends to reverse.
pub struct CrossSectionalMomentum {
    pub assets: Vec<String>,
    pub lookback: usize,
    pub skip: usize,
    pub top: usize,
}

impl Portfolio for CrossSectionalMomentum {
    fn name(&self) -> String {
        format!("Cross-asset momentum (top {})", self.top)
    }

    fn description(&self, names: &[String]) -> String {
        format!(
            "Every month, holds in equal parts the {} of these markets with the highest return from {} to {} sessions ago (about a year, skipping the last month): {}.",
            self.top,
            self.lookback,
            self.skip,
            join_names(names)
        )
    }

    fn assets(&self) -> Vec<String> {
        self.assets.clone()
    }

    fn first_decision(&self) -> usize {
        self.lookback
    }

    fn targets(&self, panel: &Panel) -> Targets {
        let first = self.first_decision();
        let n = panel.closes.len();
        (0..panel.dates.len())
            .map(|t| {
                if t < first || !panel.rebalances(t, first) {
                    return None;
                }
                let mut scores: Vec<(usize, f64)> = (0..n)
                    .map(|a| (a, panel.change(a, t - self.lookback, t - self.skip)))
                    .collect();
                // Highest score first; ties keep the configured order.
                scores.sort_by(|x, y| y.1.total_cmp(&x.1));
                let chosen = self.top.min(n);
                let mut weights = vec![0.0; n];
                for &(a, _) in scores.iter().take(chosen) {
                    weights[a] = 1.0 / chosen as f64;
                }
                Some(weights)
            })
            .collect()
    }
}

/// Dual momentum (after Gary Antonacci): every month, the risky market that
/// rose most over `lookback` sessions (relative momentum), but only if it beat
/// T-bills over the same period (absolute momentum); otherwise the safe one.
pub struct DualMomentum {
    pub risky: Vec<String>,
    pub safe: String,
    pub lookback: usize,
}

impl Portfolio for DualMomentum {
    fn name(&self) -> String {
        String::from("Dual momentum")
    }

    fn description(&self, names: &[String]) -> String {
        let (risky, safe) = names.split_at(names.len().saturating_sub(1));
        format!(
            "Every month, picks whichever of {} rose more over the last {} sessions; if it did not beat T-bills over that period, holds {} instead.",
            join_names(risky),
            self.lookback,
            safe.first()
                .map(String::as_str)
                .unwrap_or("the safe market")
        )
    }

    fn assets(&self) -> Vec<String> {
        let mut assets = self.risky.clone();
        assets.push(self.safe.clone());
        assets
    }

    fn first_decision(&self) -> usize {
        self.lookback
    }

    fn targets(&self, panel: &Panel) -> Targets {
        let first = self.first_decision();
        let n = panel.closes.len();
        let safe = n - 1;
        (0..panel.dates.len())
            .map(|t| {
                if t < first || !panel.rebalances(t, first) {
                    return None;
                }
                let start = t - self.lookback;
                let best = (0..safe)
                    .map(|a| (a, panel.change(a, start, t)))
                    .max_by(|x, y| x.1.total_cmp(&y.1));
                // What cash earned over the same sessions.
                let cash = panel.cash[start + 1..=t]
                    .iter()
                    .fold(1.0, |g, c| g * (1.0 + c))
                    - 1.0;
                let mut weights = vec![0.0; n];
                match best {
                    Some((a, change)) if change > cash => weights[a] = 1.0,
                    _ => weights[safe] = 1.0,
                }
                Some(weights)
            })
            .collect()
    }
}

/// Describes a weight list for texts: "60% S&P 500, 40% Gold".
pub fn describe_weights(weights: &[(String, f64)]) -> String {
    let parts: Vec<String> = weights
        .iter()
        .filter(|(_, w)| *w > 0.0005)
        .map(|(name, w)| format!("{} {name}", format_percent(*w, 0)))
        .collect();
    if parts.is_empty() {
        String::from("all in cash")
    } else {
        parts.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dates(n: usize) -> Vec<NaiveDate> {
        // One close every 10 days: months change often.
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        (0..n)
            .map(|i| start + chrono::Days::new(10 * i as u64))
            .collect()
    }

    fn panel<'a>(dates: &'a [NaiveDate], closes: &'a [Vec<f64>], cash: &'a [f64]) -> Panel<'a> {
        Panel {
            dates,
            closes,
            cash,
        }
    }

    #[test]
    fn fixed_weights_rebalance_monthly() {
        let d = dates(7); // Jan 5, 15, 25, Feb 4, 14, 24, Mar 6
        let closes = vec![vec![1.0; 7], vec![1.0; 7]];
        let cash = vec![0.0; 7];
        let p = FixedWeights {
            name: String::from("60/40"),
            assets: vec![String::from("a"), String::from("b")],
            weights: vec![0.6, 0.4],
        };
        let t = p.targets(&panel(&d, &closes, &cash));
        let days: Vec<usize> = (0..7).filter(|&i| t[i].is_some()).collect();
        assert_eq!(
            days,
            [0, 3, 6],
            "first day, then the first close of each month"
        );
        assert_eq!(t[3], Some(vec![0.6, 0.4]));
        let names = vec![String::from("Stocks"), String::from("Bonds")];
        assert_eq!(
            p.description(&names),
            "60% Stocks and 40% Bonds, rebalanced on the first close of every month."
        );
    }

    #[test]
    fn risk_parity_gives_calmer_markets_more_weight() {
        let d = dates(6);
        // a moves ±1%, b moves ±3%: inverse volatilities 3:1.
        let a: Vec<f64> = (0..6)
            .map(|i| if i % 2 == 0 { 100.0 } else { 101.0 })
            .collect();
        let b: Vec<f64> = (0..6)
            .map(|i| if i % 2 == 0 { 100.0 } else { 103.0 })
            .collect();
        let closes = vec![a, b];
        let cash = vec![0.0; 6];
        let p = RiskParity {
            assets: vec![String::from("a"), String::from("b")],
            window: 2,
        };
        let t = p.targets(&panel(&d, &closes, &cash));
        let w = t[2].as_ref().unwrap();
        assert!((w.iter().sum::<f64>() - 1.0).abs() < 1e-12);
        assert!(w[0] > 0.7 && w[0] < 0.8, "{w:?}");
    }

    #[test]
    fn cross_sectional_momentum_picks_the_leaders() {
        let d = dates(4);
        let closes = vec![
            vec![100.0, 110.0, 120.0, 0.0],
            vec![100.0, 90.0, 80.0, 0.0],
            vec![100.0, 105.0, 104.0, 0.0],
        ];
        let cash = vec![0.0; 4];
        let p = CrossSectionalMomentum {
            assets: vec!["a".into(), "b".into(), "c".into()],
            lookback: 2,
            skip: 0,
            top: 2,
        };
        let t = p.targets(&panel(&d, &closes, &cash));
        assert_eq!(t[2], Some(vec![0.5, 0.0, 0.5]));
        assert_eq!(t[0], None, "not enough history yet");
    }

    #[test]
    fn dual_momentum_falls_back_to_the_safe_market() {
        let d = dates(4);
        let cash = vec![0.0, 0.01, 0.01, 0.0];
        let p = DualMomentum {
            risky: vec!["a".into(), "b".into()],
            safe: "safe".into(),
            lookback: 2,
        };
        // Best risky market rose 1.5%, cash 2.01%: hold the safe one.
        let closes = vec![
            vec![100.0, 100.0, 101.5, 0.0],
            vec![100.0, 99.0, 98.0, 0.0],
            vec![100.0; 4],
        ];
        let t = p.targets(&panel(&d, &closes, &cash));
        assert_eq!(t[2], Some(vec![0.0, 0.0, 1.0]));
        // With a 10% rise it beats cash: hold that market.
        let closes = vec![
            vec![100.0, 100.0, 110.0, 0.0],
            vec![100.0, 99.0, 98.0, 0.0],
            vec![100.0; 4],
        ];
        let t = p.targets(&panel(&d, &closes, &cash));
        assert_eq!(t[2], Some(vec![1.0, 0.0, 0.0]));
        assert_eq!(p.assets(), ["a", "b", "safe"]);
    }

    #[test]
    fn no_portfolio_looks_ahead() {
        let n = 400;
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let d: Vec<NaiveDate> = (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect();
        let closes: Vec<Vec<f64>> = (0..3)
            .map(|a| {
                (0..n)
                    .map(|i| {
                        100.0
                            + (a as f64 + 1.0) * (i as f64 / (5.0 + a as f64)).sin() * 5.0
                            + i as f64 * 0.01 * a as f64
                    })
                    .collect()
            })
            .collect();
        let cash = vec![0.0001; n];
        let ids = || vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let rules: Vec<Box<dyn Portfolio>> = vec![
            Box::new(FixedWeights {
                name: "x".into(),
                assets: ids(),
                weights: vec![0.5, 0.3, 0.2],
            }),
            Box::new(RiskParity {
                assets: ids(),
                window: 60,
            }),
            Box::new(CrossSectionalMomentum {
                assets: ids(),
                lookback: 120,
                skip: 20,
                top: 2,
            }),
            Box::new(DualMomentum {
                risky: vec!["a".into(), "b".into()],
                safe: "c".into(),
                lookback: 120,
            }),
        ];
        for rule in rules {
            let full = rule.targets(&panel(&d, &closes, &cash));
            for t in (0..n).step_by(13) {
                let cut: Vec<Vec<f64>> = closes.iter().map(|c| c[..=t].to_vec()).collect();
                let partial = rule.targets(&panel(&d[..=t], &cut, &cash[..=t]));
                assert_eq!(partial[t], full[t], "{} on day {t}", rule.name());
            }
        }
    }

    #[test]
    fn weights_in_words() {
        let w = vec![
            ("Gold".to_string(), 0.25),
            ("Bonds".to_string(), 0.75),
            ("Oil".to_string(), 0.0),
        ];
        assert_eq!(describe_weights(&w), "25% Gold, 75% Bonds");
        assert_eq!(describe_weights(&[]), "all in cash");
    }
}
