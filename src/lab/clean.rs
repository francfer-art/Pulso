//! Removes isolated bad prints from a price series before a backtest.
//!
//! A bad print is a close that jumps far away and comes straight back the
//! next session: −33% one day and +50% the next leaves the price where it
//! was. Real crashes and rallies do not undo themselves to the cent, so the
//! rule is narrow on purpose:
//!
//! - the move into day `i` is at least [`SPIKE_MOVE`] (25%), and
//! - the next move goes the other way and brings the price back to within
//!   [`SPIKE_REVERSAL`] (5%) of the close before the spike.
//!
//! The bad close is replaced by the previous one (the day becomes "no
//! move"). Every replacement is reported, and the stored files are never
//! changed: this happens only in memory, for the lab.

use chrono::NaiveDate;

/// Minimum size of the move into a suspected bad print.
pub const SPIKE_MOVE: f64 = 0.25;
/// How close to the pre-spike price the next close must come back.
pub const SPIKE_REVERSAL: f64 = 0.05;

/// A close that was replaced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spike {
    pub date: NaiveDate,
    /// The move into the bad close, e.g. -0.33.
    pub change: f64,
}

/// Returns the cleaned closes and the spikes that were removed.
pub fn remove_spikes(dates: &[NaiveDate], closes: &[f64]) -> (Vec<f64>, Vec<Spike>) {
    let mut clean = closes.to_vec();
    let mut spikes = Vec::new();
    // `i` needs a day before (the base) and a day after (the reversal).
    for i in 1..clean.len().saturating_sub(1) {
        let base = clean[i - 1];
        let into = clean[i] / base - 1.0;
        let out = clean[i + 1] / clean[i] - 1.0;
        let back_to_base = (clean[i + 1] / base - 1.0).abs() <= SPIKE_REVERSAL;
        if into.abs() >= SPIKE_MOVE && into * out < 0.0 && back_to_base {
            spikes.push(Spike {
                date: dates[i],
                change: into,
            });
            clean[i] = base;
        }
    }
    (clean, spikes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dates(n: usize) -> Vec<NaiveDate> {
        let start = NaiveDate::from_ymd_opt(2014, 12, 1).unwrap();
        (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect()
    }

    #[test]
    fn removes_a_spike_that_comes_straight_back() {
        // Like CPER on Dec 4-5, 2014: −33% then +50%.
        let closes = [20.0, 20.1, 13.45, 20.17, 20.3];
        let (clean, spikes) = remove_spikes(&dates(5), &closes);
        assert_eq!(clean, [20.0, 20.1, 20.1, 20.17, 20.3]);
        assert_eq!(spikes.len(), 1);
        assert_eq!(spikes[0].date, dates(5)[2]);
        assert!((spikes[0].change - (13.45 / 20.1 - 1.0)).abs() < 1e-12);
    }

    #[test]
    fn keeps_real_crashes_and_partial_rebounds() {
        // −30% followed by +20%: a real crash with a partial rebound.
        let crash = [100.0, 70.0, 84.0, 85.0];
        let (clean, spikes) = remove_spikes(&dates(4), &crash);
        assert_eq!(clean, crash);
        assert!(spikes.is_empty());

        // Two big moves in the same direction.
        let rally = [100.0, 130.0, 170.0];
        assert!(remove_spikes(&dates(3), &rally).1.is_empty());

        // Too short to judge.
        assert!(remove_spikes(&dates(2), &[1.0, 2.0]).1.is_empty());
        assert!(remove_spikes(&[], &[]).1.is_empty());
    }
}
