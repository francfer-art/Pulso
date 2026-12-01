//! The return of cash: what uninvested money earns while a strategy is out
//! of the market (and what borrowed money costs when it is leveraged).
//!
//! The cash rate is the 13-week US Treasury bill yield (`^IRX`), quoted in
//! percent per year. Money-market interest accrues per calendar day on a
//! 360-day year (the "actual/360" convention), so over the gap between two
//! sessions:
//!
//! `c_s = y / 100 × days(s-1 → s) / 360`
//!
//! where `y` is the last yield known at the close of `s - 1` (no look-ahead).
//! A Friday-to-Monday gap earns three days. `^IRX` is a discount yield, a
//! little below the true return; for a backtest the difference is small.

use chrono::NaiveDate;

/// Days in the money-market year.
const DAYS_PER_YEAR: f64 = 360.0;

/// Daily cash returns for the sessions in `dates`, from the yield history
/// (`yield_dates`, `yields` in percent; sorted, oldest first).
///
/// Element 0 is 0 (the starting close). A day before the first known yield
/// earns 0.
pub fn cash_returns(dates: &[NaiveDate], yield_dates: &[NaiveDate], yields: &[f64]) -> Vec<f64> {
    let mut returns = Vec::with_capacity(dates.len());
    if dates.is_empty() {
        return returns;
    }
    returns.push(0.0);
    for pair in dates.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        // Number of yields dated on or before `start`. `partition_point` is a
        // binary search, like C's `bsearch`, but it returns the boundary
        // instead of "found / not found".
        let known = yield_dates.partition_point(|d| *d <= start);
        let rate = match known {
            0 => 0.0,
            n => yields[n - 1] / 100.0,
        };
        let days = (end - start).num_days() as f64;
        returns.push(rate * days / DAYS_PER_YEAR);
    }
    returns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-15
    }

    #[test]
    fn accrues_per_calendar_day_with_the_last_known_yield() {
        // Thursday, Friday, then Monday.
        let dates = [date("2026-01-01"), date("2026-01-02"), date("2026-01-05")];
        // 3.6% known since Dec 31; it moves to 7.2% on Friday Jan 2.
        let yield_dates = [date("2025-12-31"), date("2026-01-02")];
        let yields = [3.6, 7.2];
        let r = cash_returns(&dates, &yield_dates, &yields);
        assert_eq!(r[0], 0.0);
        // Thu → Fri: one day at 3.6% (Friday's yield was not known on Thursday).
        assert!(close(r[1], 0.036 / 360.0));
        // Fri → Mon: three days at 7.2%.
        assert!(close(r[2], 0.072 * 3.0 / 360.0));
    }

    #[test]
    fn negative_yields_and_missing_history() {
        let dates = [date("2020-03-23"), date("2020-03-24"), date("2020-03-25")];
        let yield_dates = [date("2020-03-24")];
        let yields = [-0.036];
        let r = cash_returns(&dates, &yield_dates, &yields);
        // No yield known on Mar 23: earns nothing. Then a (tiny) negative return.
        assert_eq!(r[1], 0.0);
        assert!(close(r[2], -0.00036 / 360.0));
        assert!(cash_returns(&[], &yield_dates, &yields).is_empty());
    }
}
