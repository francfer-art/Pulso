//! The two rules of phase L1, written as plain functions that return the
//! target weights for one asset. In phase L3 they become implementations of
//! a `Strategy` trait, next to the rest of the catalogue.
//!
//! A rule only looks at closes up to the day it decides: `targets[t]` uses
//! `closes[..=t]`. The engine then executes it one session later.

use crate::metrics;

/// Target weights for one asset: `Some(vec![w])`, or `None` to hold.
pub type Targets = Vec<Option<Vec<f64>>>;

/// Buy at the close of day `start` and hold to the end.
pub fn buy_and_hold(days: usize, start: usize) -> Targets {
    (0..days).map(|t| (t == start).then(|| vec![1.0])).collect()
}

/// Stay in cash all the time (the cash benchmark).
pub fn all_cash(days: usize) -> Targets {
    vec![None; days]
}

/// Trend filter: invested while the close is above its `window`-session
/// simple moving average, in cash otherwise. Before the average exists, in
/// cash.
pub fn moving_average_filter(closes: &[f64], window: usize) -> Targets {
    metrics::moving_average_series(closes, window)
        .iter()
        .zip(closes)
        .map(|(average, &close)| {
            let invested = average.is_some_and(|a| close > a);
            Some(vec![if invested { 1.0 } else { 0.0 }])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buy_and_hold_decides_once() {
        let t = buy_and_hold(4, 1);
        assert_eq!(t, [None, Some(vec![1.0]), None, None]);
    }

    #[test]
    fn filter_follows_the_average() {
        // Average of 3: undefined, undefined, 2, 3, 3.67, 3.33
        let closes = [1.0, 2.0, 3.0, 4.0, 4.0, 2.0];
        let t = moving_average_filter(&closes, 3);
        let w: Vec<f64> = t.iter().map(|x| x.as_ref().unwrap()[0]).collect();
        assert_eq!(w, [0.0, 0.0, 1.0, 1.0, 1.0, 0.0]);
    }

    #[test]
    fn filter_never_looks_ahead() {
        // The decision on day t is the same whether or not later days exist.
        let closes = [5.0, 4.0, 6.0, 7.0, 3.0, 8.0, 9.0, 2.0, 6.0, 7.0];
        let full = moving_average_filter(&closes, 3);
        for t in 0..closes.len() {
            let partial = moving_average_filter(&closes[..=t], 3);
            assert_eq!(partial[t], full[t], "day {t}");
        }
    }
}
