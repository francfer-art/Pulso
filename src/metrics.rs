//! Metrics: pure functions over price series (returns, volatility, moving
//! averages, drawdown, correlation...). No network or file access.
//!
//! Every function returns `None` instead of a misleading number when there is
//! not enough data or the computation is undefined (e.g. division by zero).

use chrono::{Datelike, Days, Months, NaiveDate};

/// If the closest close on or before a target date is more than this many
/// calendar days earlier, data is missing and the return is not computed.
/// A week covers long weekends and holidays.
const MAX_BASE_GAP_DAYS: i64 = 7;

/// Simple return between two prices: `end / start - 1`.
///
/// Returns `None` if `start` is not a positive number or `end` is not finite.
pub fn simple_return(start: f64, end: f64) -> Option<f64> {
    if !start.is_finite() || start <= 0.0 || !end.is_finite() {
        return None;
    }
    Some(end / start - 1.0)
}

/// Simple return of the last close against the close `sessions` rows earlier.
///
/// `return_over_sessions(closes, 1)` is the daily return.
pub fn return_over_sessions(closes: &[f64], sessions: usize) -> Option<f64> {
    // `checked_sub` returns `None` instead of wrapping around on underflow.
    let last = closes.len().checked_sub(1)?;
    let base = last.checked_sub(sessions)?;
    simple_return(closes[base], closes[last])
}

/// Simple return of the last close against the last close on or before
/// `target` (so a weekend or holiday falls back to the previous session).
///
/// `dates` must be sorted, oldest first, and match `closes` one to one.
pub fn return_since(dates: &[NaiveDate], closes: &[f64], target: NaiveDate) -> Option<f64> {
    let base = dates.iter().rposition(|&date| date <= target)?;
    let gap_days = (target - dates[base]).num_days();
    if gap_days > MAX_BASE_GAP_DAYS {
        return None;
    }
    simple_return(*closes.get(base)?, *closes.last()?)
}

/// Simple returns over the standard periods, measured from the last close.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PeriodReturns {
    /// Against the previous session.
    pub day: Option<f64>,
    /// Against the close 7 calendar days earlier.
    pub week: Option<f64>,
    /// Against the close 1 calendar month earlier.
    pub month: Option<f64>,
    /// Year to date: against the last close of the previous year.
    pub ytd: Option<f64>,
    /// Against the close 12 calendar months earlier.
    pub year: Option<f64>,
}

/// Computes all [`PeriodReturns`] for a dated series.
pub fn period_returns(dates: &[NaiveDate], closes: &[f64]) -> PeriodReturns {
    let Some(&last) = dates.last() else {
        return PeriodReturns::default(); // empty series: every period is `None`
    };

    // Target dates can themselves be `None` (only for absurd dates), so this
    // small closure skips straight to `None` in that case.
    let since = |target: Option<NaiveDate>| target.and_then(|t| return_since(dates, closes, t));

    PeriodReturns {
        day: return_over_sessions(closes, 1),
        week: since(last.checked_sub_days(Days::new(7))),
        month: since(last.checked_sub_months(Months::new(1))),
        ytd: since(NaiveDate::from_ymd_opt(last.year() - 1, 12, 31)),
        year: since(last.checked_sub_months(Months::new(12))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 10 closes in `tests/fixtures/sample.csv`.
    const SAMPLE: [f64; 10] = [
        100.00, 101.50, 100.75, 102.25, 103.00, 101.80, 104.20, 105.00, 103.90, 106.10,
    ];

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn sample_dates() -> Vec<NaiveDate> {
        [
            "2026-01-02",
            "2026-01-05",
            "2026-01-06",
            "2026-01-07",
            "2026-01-08",
            "2026-01-09",
            "2026-01-12",
            "2026-01-13",
            "2026-01-14",
            "2026-01-15",
        ]
        .iter()
        .map(|text| date(text))
        .collect()
    }

    fn assert_close(actual: Option<f64>, expected: f64) {
        match actual {
            Some(value) => assert!(
                (value - expected).abs() < 1e-9,
                "expected {expected}, got {value}"
            ),
            None => panic!("expected {expected}, got None"),
        }
    }

    // --- simple_return ---------------------------------------------------

    #[test]
    fn simple_return_up_and_down() {
        assert_close(simple_return(100.0, 110.0), 0.10);
        assert_close(simple_return(100.0, 90.0), -0.10);
        assert_close(simple_return(50.0, 50.0), 0.0);
    }

    #[test]
    fn simple_return_rejects_invalid_start() {
        assert_eq!(simple_return(0.0, 10.0), None); // division by zero
        assert_eq!(simple_return(-5.0, 10.0), None);
        assert_eq!(simple_return(f64::NAN, 10.0), None);
        assert_eq!(simple_return(10.0, f64::INFINITY), None);
    }

    // --- return_over_sessions --------------------------------------------

    #[test]
    fn daily_return_of_sample() {
        // 106.10 / 103.90 - 1
        assert_close(return_over_sessions(&SAMPLE, 1), 0.021_174_205_967);
    }

    #[test]
    fn return_over_whole_sample() {
        // 106.10 / 100.00 - 1
        assert_close(return_over_sessions(&SAMPLE, 9), 0.061);
    }

    #[test]
    fn zero_sessions_is_zero_return() {
        assert_close(return_over_sessions(&SAMPLE, 0), 0.0);
    }

    #[test]
    fn not_enough_sessions_is_none() {
        assert_eq!(return_over_sessions(&SAMPLE, 10), None);
        assert_eq!(return_over_sessions(&[100.0], 1), None);
        assert_eq!(return_over_sessions(&[], 1), None);
    }

    // --- return_since ------------------------------------------------------

    #[test]
    fn since_exact_trading_day() {
        // Jan 8 is in the data: 106.10 / 103.00 - 1
        let dates = sample_dates();
        assert_close(
            return_since(&dates, &SAMPLE, date("2026-01-08")),
            0.030_097_087_379,
        );
    }

    #[test]
    fn since_weekend_uses_previous_session() {
        // Saturday Jan 10 falls back to Friday Jan 9: 106.10 / 101.80 - 1
        let dates = sample_dates();
        assert_close(
            return_since(&dates, &SAMPLE, date("2026-01-10")),
            0.042_239_685_658,
        );
    }

    #[test]
    fn since_before_history_is_none() {
        let dates = sample_dates();
        assert_eq!(return_since(&dates, &SAMPLE, date("2025-12-31")), None);
    }

    #[test]
    fn since_with_too_large_gap_is_none() {
        // The only earlier close is 10 days before the target: data is missing.
        let dates = [date("2026-01-01"), date("2026-01-20")];
        assert_eq!(
            return_since(&dates, &[100.0, 110.0], date("2026-01-11")),
            None
        );
    }

    // --- period_returns ----------------------------------------------------

    #[test]
    fn period_returns_of_sample() {
        // Only 2 weeks of history: month, YTD and year are not available.
        let returns = period_returns(&sample_dates(), &SAMPLE);
        assert_close(returns.day, 0.021_174_205_967);
        assert_close(returns.week, 0.030_097_087_379);
        assert_eq!(returns.month, None);
        assert_eq!(returns.ytd, None);
        assert_eq!(returns.year, None);
    }

    #[test]
    fn period_returns_across_years() {
        let dates = [
            date("2025-01-14"), // 1Y base (target Jan 15 is 1 day later)
            date("2025-12-15"), // 1M base
            date("2025-12-31"), // YTD base: last close of the previous year
            date("2026-01-14"),
            date("2026-01-15"), // last close
        ];
        let closes = [88.0, 105.0, 100.0, 108.0, 110.0];
        let returns = period_returns(&dates, &closes);

        assert_close(returns.day, 110.0 / 108.0 - 1.0);
        // 1W target is Jan 8, but the closest earlier close is Dec 31: gap of 8 days.
        assert_eq!(returns.week, None);
        assert_close(returns.month, 0.047_619_047_619); // 110 / 105 - 1
        assert_close(returns.ytd, 0.10); // 110 / 100 - 1
        assert_close(returns.year, 0.25); // 110 / 88 - 1
    }

    #[test]
    fn period_returns_of_empty_series() {
        assert_eq!(period_returns(&[], &[]), PeriodReturns::default());
    }
}
