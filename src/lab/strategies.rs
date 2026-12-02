//! The strategy catalogue: simple, public, single-asset rules.
//!
//! A strategy is anything that implements the [`Strategy`] trait. The lab
//! keeps them in a `Vec<Box<dyn Strategy>>` and treats them all the same
//! way. It is the Rust version of a C table of structs holding function
//! pointers (`struct { const char *name; void (*targets)(...); }`), except
//! that the compiler checks every implementation has every function, and
//! each strategy carries its own parameters.
//!
//! Every rule decides at a close using only closes up to that day
//! (`targets[t]` depends on `closes[..=t]`); the engine executes the
//! decision at the next close.

use super::rules::Targets;
use crate::format::{format_number, format_percent};
use crate::metrics;

/// How a line on the entries-and-exits chart is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineRole {
    /// A fast-moving reference (e.g. a short average).
    Fast,
    /// A slow-moving reference (e.g. a long average).
    Slow,
}

/// A line drawn next to the price to show what a rule compares.
#[derive(Debug, Clone, PartialEq)]
pub struct Indicator {
    /// e.g. "50-session average".
    pub label: String,
    pub role: LineRole,
    /// One value per close; `None` before it can be computed.
    pub values: Vec<Option<f64>>,
}

/// A rule that decides, at each close, how much of one asset to hold.
pub trait Strategy {
    /// Short name for tables, e.g. "50-day filter".
    fn name(&self) -> String;
    /// One sentence on when the rule is in the market.
    fn description(&self) -> String;
    /// Index of the first close at which the rule can decide.
    fn first_decision(&self) -> usize;
    /// Target weight for every day (1 = invested, 0 = cash, in between =
    /// partly invested). `days_per_year` annualizes volatility if needed.
    fn targets(&self, closes: &[f64], days_per_year: u32) -> Targets;
    /// Whether the weight moves continuously (shown as a weight over time)
    /// rather than all in or all out (shown as entries and exits).
    fn continuous(&self) -> bool {
        false
    }
    /// The lines the rule compares the price with (for charts and texts).
    fn indicators(&self, closes: &[f64]) -> Vec<Indicator>;
}

/// In the market while the close is above its `window`-session average.
pub struct MovingAverageFilter {
    pub window: usize,
}

impl Strategy for MovingAverageFilter {
    fn name(&self) -> String {
        format!("{}-day filter", self.window)
    }

    fn description(&self) -> String {
        format!(
            "In the market while the close is above its {}-session average; in cash otherwise.",
            self.window
        )
    }

    fn first_decision(&self) -> usize {
        self.window.saturating_sub(1)
    }

    fn targets(&self, closes: &[f64], _days_per_year: u32) -> Targets {
        super::rules::moving_average_filter(closes, self.window)
    }

    fn indicators(&self, closes: &[f64]) -> Vec<Indicator> {
        vec![Indicator {
            label: format!("{}-session average", self.window),
            role: LineRole::Slow,
            values: metrics::moving_average_series(closes, self.window),
        }]
    }
}

/// In the market while the `fast`-session average is above the
/// `slow`-session one.
pub struct MovingAverageCrossover {
    pub fast: usize,
    pub slow: usize,
}

impl Strategy for MovingAverageCrossover {
    fn name(&self) -> String {
        format!("{}/{} crossover", self.fast, self.slow)
    }

    fn description(&self) -> String {
        format!(
            "In the market while the {}-session average is above the {}-session average.",
            self.fast, self.slow
        )
    }

    fn first_decision(&self) -> usize {
        self.slow.max(self.fast).saturating_sub(1)
    }

    fn targets(&self, closes: &[f64], _days_per_year: u32) -> Targets {
        let fast = metrics::moving_average_series(closes, self.fast);
        let slow = metrics::moving_average_series(closes, self.slow);
        fast.iter()
            .zip(&slow)
            .map(|pair| {
                let invested = matches!(pair, (Some(f), Some(s)) if f > s);
                Some(vec![if invested { 1.0 } else { 0.0 }])
            })
            .collect()
    }

    fn indicators(&self, closes: &[f64]) -> Vec<Indicator> {
        vec![
            Indicator {
                label: format!("{}-session average", self.fast),
                role: LineRole::Fast,
                values: metrics::moving_average_series(closes, self.fast),
            },
            Indicator {
                label: format!("{}-session average", self.slow),
                role: LineRole::Slow,
                values: metrics::moving_average_series(closes, self.slow),
            },
        ]
    }
}

/// Time-series momentum: in the market while the close is above the close
/// of `lookback` sessions earlier (the asset went up over that period).
pub struct Momentum {
    pub lookback: usize,
}

impl Strategy for Momentum {
    fn name(&self) -> String {
        format!("{}-day momentum", self.lookback)
    }

    fn description(&self) -> String {
        format!(
            "In the market while the close is above the close of {} sessions earlier.",
            self.lookback
        )
    }

    fn first_decision(&self) -> usize {
        self.lookback
    }

    fn targets(&self, closes: &[f64], _days_per_year: u32) -> Targets {
        (0..closes.len())
            .map(|t| {
                let invested = t
                    .checked_sub(self.lookback)
                    .is_some_and(|earlier| closes[t] > closes[earlier]);
                Some(vec![if invested { 1.0 } else { 0.0 }])
            })
            .collect()
    }

    fn indicators(&self, closes: &[f64]) -> Vec<Indicator> {
        let values = (0..closes.len())
            .map(|t| t.checked_sub(self.lookback).map(|earlier| closes[earlier]))
            .collect();
        vec![Indicator {
            label: format!("close {} sessions earlier", self.lookback),
            role: LineRole::Slow,
            values,
        }]
    }
}

/// Volatility targeting: holds `target / recent volatility` of the asset (at
/// most `max_weight`), so the position shrinks when markets get bumpy. The
/// weight is only changed when it moves by at least `band`, to avoid paying
/// costs for tiny daily adjustments.
pub struct VolatilityTarget {
    /// Target annualized volatility, e.g. 0.15.
    pub target: f64,
    /// Sessions used to measure recent volatility.
    pub window: usize,
    pub max_weight: f64,
    pub band: f64,
}

impl Strategy for VolatilityTarget {
    fn name(&self) -> String {
        format!("{} volatility target", format_percent(self.target, 0))
    }

    fn description(&self) -> String {
        format!(
            "Holds {} divided by the asset's volatility over the last {} sessions (at most {} of the portfolio), adjusted only when the weight moves {} points or more.",
            format_percent(self.target, 0),
            self.window,
            format_percent(self.max_weight, 0),
            format_number(self.band * 100.0, 0)
        )
    }

    fn first_decision(&self) -> usize {
        self.window
    }

    fn continuous(&self) -> bool {
        true
    }

    fn targets(&self, closes: &[f64], days_per_year: u32) -> Targets {
        let mut held: Option<f64> = None;
        (0..closes.len())
            .map(|t| {
                // Volatility of the `window` returns ending at close t.
                let start = t.checked_sub(self.window)?;
                let vol =
                    metrics::realized_volatility(&closes[start..=t], self.window, days_per_year)?;
                let wanted = if vol > 0.0 {
                    (self.target / vol).min(self.max_weight)
                } else {
                    self.max_weight
                };
                match held {
                    Some(w) if (wanted - w).abs() < self.band => None,
                    _ => {
                        held = Some(wanted);
                        Some(vec![wanted])
                    }
                }
            })
            .collect()
    }

    fn indicators(&self, _closes: &[f64]) -> Vec<Indicator> {
        Vec::new()
    }
}

/// The default catalogue (the same as `strategies.toml`), for tests.
#[cfg(test)]
pub fn catalogue() -> Vec<Box<dyn Strategy>> {
    vec![
        Box::new(MovingAverageFilter { window: 200 }),
        Box::new(MovingAverageFilter { window: 50 }),
        Box::new(MovingAverageCrossover { fast: 20, slow: 50 }),
        Box::new(Momentum { lookback: 21 }),
        Box::new(VolatilityTarget {
            target: 0.15,
            window: 20,
            max_weight: 1.0,
            band: 0.1,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Weight held each day: the last target, forward-filled (0 at first).
    fn weights(targets: &Targets) -> Vec<f64> {
        let mut w = 0.0;
        targets
            .iter()
            .map(|t| {
                if let Some(t) = t {
                    w = t[0];
                }
                w
            })
            .collect()
    }

    #[test]
    fn crossover_by_hand() {
        // Averages of 2 and 3 over [1, 2, 3, 2, 1]:
        // fast: -, 1.5, 2.5, 2.5, 1.5   slow: -, -, 2, 2.33, 2
        let s = MovingAverageCrossover { fast: 2, slow: 3 };
        let w = weights(&s.targets(&[1.0, 2.0, 3.0, 2.0, 1.0], 252));
        assert_eq!(w, [0.0, 0.0, 1.0, 1.0, 0.0]);
        assert_eq!(s.first_decision(), 2);
        assert_eq!(s.indicators(&[1.0, 2.0, 3.0]).len(), 2);
    }

    #[test]
    fn momentum_by_hand() {
        let s = Momentum { lookback: 2 };
        let w = weights(&s.targets(&[10.0, 9.0, 11.0, 8.0, 12.0], 252));
        // Day 2: 11 > 10 in; day 3: 8 < 9 out; day 4: 12 > 11 in.
        assert_eq!(w, [0.0, 0.0, 1.0, 0.0, 1.0]);
        let line = &s.indicators(&[10.0, 9.0, 11.0])[0].values;
        assert_eq!(line, &[None, None, Some(10.0)]);
    }

    #[test]
    fn volatility_target_scales_down_when_markets_get_bumpy() {
        // Calm: ±0.5% a day; then wild: ±4% a day.
        let mut closes = vec![100.0];
        for i in 0..80 {
            let r = if i < 40 { 0.005 } else { 0.04 };
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            closes.push(closes.last().unwrap() * (1.0 + sign * r));
        }
        let s = VolatilityTarget {
            target: 0.15,
            window: 20,
            max_weight: 1.0,
            band: 0.1,
        };
        let w = weights(&s.targets(&closes, 252));
        // Calm: about 8% volatility, so the cap of 100% applies.
        assert_eq!(w[30], 1.0);
        // Wild: about 64% volatility, so about 15/64 = 23%.
        assert!(w[79] > 0.15 && w[79] < 0.3, "{}", w[79]);
        // Small moves inside the band do not trade.
        let targets = s.targets(&closes, 252);
        let changes = targets.iter().filter(|t| t.is_some()).count();
        assert!(changes < 10, "{changes} changes");
    }

    #[test]
    fn names_and_order() {
        let names: Vec<String> = catalogue().iter().map(|s| s.name()).collect();
        assert_eq!(
            names,
            [
                "200-day filter",
                "50-day filter",
                "20/50 crossover",
                "21-day momentum",
                "15% volatility target"
            ]
        );
    }

    #[test]
    fn no_strategy_looks_ahead() {
        // Every decision is the same whether or not later days exist.
        let closes: Vec<f64> = (0..300)
            .map(|i| 100.0 + 10.0 * (i as f64 / 7.0).sin() + i as f64 * 0.05)
            .collect();
        for strategy in catalogue() {
            let full = strategy.targets(&closes, 252);
            for t in (0..closes.len()).step_by(17) {
                let partial = strategy.targets(&closes[..=t], 252);
                assert_eq!(partial[t], full[t], "{} on day {t}", strategy.name());
            }
            // No decision to be invested before the rule can decide.
            let first = strategy.first_decision();
            assert!(weights(&full)[..first].iter().all(|&w| w == 0.0));
        }
    }
}
