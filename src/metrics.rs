//! Metrics: pure functions over price series (returns, volatility, moving
//! averages, drawdown, correlation...). No network or file access.
//!
//! Every function returns `None` instead of a misleading number when there is
//! not enough data or the computation is undefined (e.g. division by zero).

use chrono::{Datelike, Days, Months, NaiveDate};
use serde::Serialize;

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
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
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

// --- Log returns and volatility ---------------------------------------------

/// Daily log returns: `r_t = ln(P_t / P_{t-1})`. One value fewer than `closes`.
///
/// Log returns add up over time (the log return of a week is the sum of its
/// daily log returns), which makes them the standard input for volatility.
pub fn log_returns(closes: &[f64]) -> Vec<f64> {
    closes
        .windows(2)
        .map(|pair| (pair[1] / pair[0]).ln())
        .collect()
}

/// Arithmetic mean, or `None` for an empty slice.
pub fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    Some(values.iter().sum::<f64>() / values.len() as f64)
}

/// Sample standard deviation (divides by `n - 1`), or `None` with fewer than
/// two values.
pub fn sample_std_dev(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = mean(values)?;
    let squares: f64 = values.iter().map(|x| (x - mean).powi(2)).sum();
    Some((squares / (values.len() - 1) as f64).sqrt())
}

/// Central moments of order 2, 3 and 4 (dividing by `n`), with fewer than
/// three values or no variance giving `None`.
fn central_moments(values: &[f64]) -> Option<(f64, f64, f64)> {
    if values.len() < 3 {
        return None;
    }
    let mean = mean(values)?;
    let n = values.len() as f64;
    let (mut m2, mut m3, mut m4) = (0.0, 0.0, 0.0);
    for &x in values {
        let d = x - mean;
        m2 += d * d;
        m3 += d * d * d;
        m4 += d * d * d * d;
    }
    let (m2, m3, m4) = (m2 / n, m3 / n, m4 / n);
    (m2 > 0.0).then_some((m2, m3, m4))
}

/// Skewness, `m3 / m2^1.5`: 0 for a symmetric distribution, negative when
/// large losses are more common than large gains.
pub fn skewness(values: &[f64]) -> Option<f64> {
    let (m2, m3, _) = central_moments(values)?;
    Some(m3 / m2.powf(1.5))
}

/// Kurtosis, `m4 / m2^2` (3 for a normal distribution; more means fatter
/// tails: extreme days are more frequent than a bell curve suggests).
pub fn kurtosis(values: &[f64]) -> Option<f64> {
    let (m2, _, m4) = central_moments(values)?;
    Some(m4 / (m2 * m2))
}

/// Standard normal cumulative distribution `Φ(x)`: the probability that a
/// standard normal variable is at most `x`. Φ(0) = 0.5, Φ(1.96) ≈ 0.975.
pub fn normal_cdf(x: f64) -> f64 {
    0.5 * erfc(-x / std::f64::consts::SQRT_2)
}

/// Inverse of the standard normal CDF: the `x` with `Φ(x) = p`, for
/// `0 < p < 1`. Φ⁻¹(0.975) ≈ 1.96. Acklam's rational approximation
/// (relative error below 1.2e-9), split into a central region and two tails.
pub fn normal_quantile(p: f64) -> Option<f64> {
    if !(p > 0.0 && p < 1.0) {
        return None;
    }
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    // Horner's rule for a polynomial given from the highest coefficient.
    let poly = |coefficients: &[f64], x: f64| coefficients.iter().fold(0.0, |acc, c| acc * x + c);
    const LOW: f64 = 0.024_25;
    let x = if p < LOW {
        let q = (-2.0 * p.ln()).sqrt();
        poly(&C, q) / (poly(&D, q) * q + 1.0)
    } else if p > 1.0 - LOW {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -poly(&C, q) / (poly(&D, q) * q + 1.0)
    } else {
        let q = p - 0.5;
        let r = q * q;
        poly(&A, r) * q / (poly(&B, r) * r + 1.0)
    };
    Some(x)
}

/// Complementary error function. Rust's standard library has no `erf`, so
/// this is the Chebyshev approximation from *Numerical Recipes* (relative
/// error below 1.2e-7 everywhere, plenty for a probability shown with no
/// decimals).
fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.5 * z);
    // Horner's rule, from the highest coefficient down.
    let poly = [
        -1.265_512_23,
        1.000_023_68,
        0.374_091_96,
        0.096_784_18,
        -0.186_288_06,
        0.278_868_07,
        -1.135_203_98,
        1.488_515_87,
        -0.822_152_23,
        0.170_872_77,
    ]
    .iter()
    .rev()
    .fold(0.0, |acc, c| acc * t + c);
    let value = t * (-z * z + poly).exp();
    if x >= 0.0 { value } else { 2.0 - value }
}

/// Annualized realized volatility over the last `window` daily returns:
/// `sample_std_dev(r) * sqrt(days_per_year)`. Needs `window + 1` closes.
pub fn realized_volatility(closes: &[f64], window: usize, days_per_year: u32) -> Option<f64> {
    if window < 2 || closes.len() < window + 1 {
        return None;
    }
    let returns = log_returns(&closes[closes.len() - window - 1..]);
    Some(sample_std_dev(&returns)? * f64::from(days_per_year).sqrt())
}

/// Realized volatility at every session where `window` returns are
/// available, oldest first. The last value equals [`realized_volatility`].
pub fn rolling_volatility(closes: &[f64], window: usize, days_per_year: u32) -> Vec<f64> {
    if window < 2 {
        return Vec::new();
    }
    let annualize = f64::from(days_per_year).sqrt();
    log_returns(closes)
        .windows(window)
        .filter_map(sample_std_dev)
        .map(|std_dev| std_dev * annualize)
        .collect()
}

/// Percentile rank of `value` within `history`: the share of observations
/// less than or equal to it, from 0 to 100. `None` for an empty history.
pub fn percentile_rank(history: &[f64], value: f64) -> Option<f64> {
    if history.is_empty() || !value.is_finite() {
        return None;
    }
    let at_or_below = history.iter().filter(|&&x| x <= value).count();
    Some(100.0 * at_or_below as f64 / history.len() as f64)
}

/// Percentile of the last value of `series` within its own last
/// `lookback` values (or all of them if there are fewer). `None` if fewer
/// than `min_history` values are available, since a percentile over a
/// handful of observations means little.
pub fn last_value_percentile(series: &[f64], lookback: usize, min_history: usize) -> Option<f64> {
    let &last = series.last()?;
    let start = series.len().saturating_sub(lookback);
    let history = &series[start..];
    if history.len() < min_history {
        return None;
    }
    percentile_rank(history, last)
}

// --- Moving averages and trend ----------------------------------------------

/// Simple moving average of the last `window` closes.
pub fn simple_moving_average(closes: &[f64], window: usize) -> Option<f64> {
    if window == 0 || closes.len() < window {
        return None;
    }
    mean(&closes[closes.len() - window..])
}

/// Simple moving average at every session, aligned with `closes`: `None`
/// for the first `window - 1` sessions. Uses a running sum, so it is
/// O(n) instead of O(n * window).
pub fn moving_average_series(closes: &[f64], window: usize) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(closes.len());
    if window == 0 {
        out.resize(closes.len(), None);
        return out;
    }
    let mut sum = 0.0;
    for (i, &close) in closes.iter().enumerate() {
        sum += close;
        if i >= window {
            sum -= closes[i - window];
        }
        out.push(if i + 1 >= window {
            Some(sum / window as f64)
        } else {
            None
        });
    }
    out
}

/// Slope of a moving average: its relative change over the last `lookback`
/// sessions, `SMA_t / SMA_{t-lookback} - 1`.
pub fn moving_average_slope(closes: &[f64], window: usize, lookback: usize) -> Option<f64> {
    let now = simple_moving_average(closes, window)?;
    let earlier_end = closes.len().checked_sub(lookback)?;
    let before = simple_moving_average(&closes[..earlier_end], window)?;
    simple_return(before, now)
}

/// Direction of the long-term trend, from transparent rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trend {
    /// Price above its 200-session average, and the average is rising.
    Up,
    /// Price below its 200-session average, and the average is falling.
    Down,
    /// Anything else: mixed signals.
    Sideways,
}

impl Trend {
    pub fn label(self) -> &'static str {
        match self {
            Trend::Up => "Uptrend",
            Trend::Down => "Downtrend",
            Trend::Sideways => "Sideways",
        }
    }
}

/// Classifies the trend from the price, its long moving average and the
/// slope of that average.
pub fn classify_trend(price: f64, long_average: f64, slope: f64) -> Trend {
    if price > long_average && slope > 0.0 {
        Trend::Up
    } else if price < long_average && slope < 0.0 {
        Trend::Down
    } else {
        Trend::Sideways
    }
}

// --- Drawdown ----------------------------------------------------------------

/// Drawdown at every session: `P_t / max(P_0..P_t) - 1`. Always <= 0; 0 on
/// a new high.
pub fn drawdown_series(closes: &[f64]) -> Vec<f64> {
    let mut peak = f64::NEG_INFINITY;
    closes
        .iter()
        .map(|&close| {
            peak = peak.max(close);
            close / peak - 1.0
        })
        .collect()
}

/// Summary of how far an asset is below its highs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct DrawdownStats {
    /// Today's drawdown (<= 0).
    pub current: f64,
    /// Deepest drawdown in the whole series (<= 0).
    pub max: f64,
    /// Date of the most recent all-time high.
    pub peak_date: NaiveDate,
    /// Calendar days from that high to the last date (0 if today is the high).
    pub days_since_peak: i64,
}

/// Drawdown statistics for a dated series. `None` if it is empty.
pub fn drawdown_stats(dates: &[NaiveDate], closes: &[f64]) -> Option<DrawdownStats> {
    let drawdowns = drawdown_series(closes);
    let &current = drawdowns.last()?;
    let max = drawdowns.iter().copied().fold(0.0, f64::min);
    // The most recent high is the last session with a drawdown of exactly 0.
    let peak_index = drawdowns.iter().rposition(|&dd| dd >= 0.0)?;
    let peak_date = *dates.get(peak_index)?;
    let days_since_peak = (*dates.last()? - peak_date).num_days();
    Some(DrawdownStats {
        current,
        max,
        peak_date,
        days_since_peak,
    })
}

// --- Unusual moves -----------------------------------------------------------

/// A daily move at least this many standard deviations from zero is unusual.
pub const UNUSUAL_SIGMAS: f64 = 2.0;

/// How unusual today's move is: `z = r_t / sigma_daily`, where `r_t` is
/// today's log return and `sigma_daily` the standard deviation of the
/// `lookback` daily returns *before* today (so today's move does not dampen
/// its own score). `None` without enough history.
pub fn move_z_score(closes: &[f64], lookback: usize) -> Option<f64> {
    let returns = log_returns(closes);
    let (&today, before) = returns.split_last()?;
    if lookback < 2 || before.len() < lookback {
        return None;
    }
    let sigma = sample_std_dev(&before[before.len() - lookback..])?;
    if sigma <= 0.0 {
        return None;
    }
    Some(today / sigma)
}

/// Whether a z-score counts as an unusual move: `|z| >= 2`.
pub fn is_unusual(z: f64) -> bool {
    z.abs() >= UNUSUAL_SIGMAS
}

// --- Correlation -------------------------------------------------------------

/// Pearson correlation of two equally long samples, from -1 to 1. `None`
/// with fewer than 3 points, different lengths or a constant sample.
pub fn pearson_correlation(xs: &[f64], ys: &[f64]) -> Option<f64> {
    if xs.len() != ys.len() || xs.len() < 3 {
        return None;
    }
    let (mean_x, mean_y) = (mean(xs)?, mean(ys)?);
    let mut covariance = 0.0;
    let mut variance_x = 0.0;
    let mut variance_y = 0.0;
    for (x, y) in xs.iter().zip(ys) {
        let (dx, dy) = (x - mean_x, y - mean_y);
        covariance += dx * dy;
        variance_x += dx * dx;
        variance_y += dy * dy;
    }
    let denominator = (variance_x * variance_y).sqrt();
    if denominator <= 0.0 {
        return None;
    }
    // Rounding can push |r| a hair above 1; clamp to the valid range.
    Some((covariance / denominator).clamp(-1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skewness_and_kurtosis_by_hand() {
        // Symmetric: no skew. [1, 2, 3]: m2 = 2/3, m4 = 2/9, kurtosis = 1.5.
        assert!(skewness(&[1.0, 2.0, 3.0]).unwrap().abs() < 1e-12);
        assert!((kurtosis(&[1.0, 2.0, 3.0]).unwrap() - 1.5).abs() < 1e-12);
        // One big loss: negative skew.
        assert!(skewness(&[1.0, 1.0, 1.0, -5.0]).unwrap() < 0.0);
        assert_eq!(skewness(&[1.0, 1.0, 1.0]), None);
        assert_eq!(kurtosis(&[1.0, 2.0]), None);
    }

    #[test]
    fn normal_quantile_known_values() {
        let cases = [
            (0.5, 0.0),
            (0.975, 1.959_963_985),
            (0.01, -2.326_347_874),
            (0.999, 3.090_232_306),
        ];
        for (p, expected) in cases {
            let x = normal_quantile(p).unwrap();
            assert!((x - expected).abs() < 1e-8, "Φ⁻¹({p}) = {x}");
            // It is the inverse of the CDF.
            assert!((normal_cdf(x) - p).abs() < 1e-7);
        }
        assert_eq!(normal_quantile(0.0), None);
        assert_eq!(normal_quantile(1.0), None);
    }

    #[test]
    fn normal_cdf_known_values() {
        let cases = [
            (0.0, 0.5),
            (1.0, 0.841_344_746),
            (-1.0, 0.158_655_254),
            (1.96, 0.975_002_105),
            (-3.0, 0.001_349_898),
        ];
        for (x, expected) in cases {
            assert!((normal_cdf(x) - expected).abs() < 1e-7, "Φ({x})");
        }
    }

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

    // --- log returns, volatility, percentiles ------------------------------

    /// Deterministic pseudo-random closes (a tiny LCG), for property tests.
    fn pseudo_random_closes(n: usize, seed: u64) -> Vec<f64> {
        let mut state = seed;
        let mut price = 100.0;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = (state >> 11) as f64 / (1u64 << 53) as f64; // in [0, 1)
                price *= 1.0 + (u - 0.5) * 0.08; // daily moves within +-4%
                price
            })
            .collect()
    }

    fn assert_near(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn log_returns_by_hand() {
        let r = log_returns(&[100.0, 110.0, 99.0]);
        assert_eq!(r.len(), 2);
        assert_near(r[0], 0.095_310_179_804); // ln(1.1)
        assert_near(r[1], -0.105_360_515_658); // ln(0.9)
        assert!(log_returns(&[100.0]).is_empty());
    }

    #[test]
    fn mean_and_std_dev_by_hand() {
        let values = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        assert_close(mean(&values), 5.0);
        // Squared deviations sum to 32; 32 / 7 = 4.5714...; sqrt = 2.1380...
        assert_close(sample_std_dev(&values), 2.138_089_935_299);
        assert_close(sample_std_dev(&[3.0, 3.0, 3.0]), 0.0);
        assert_eq!(sample_std_dev(&[1.0]), None);
        assert_eq!(mean(&[]), None);
    }

    #[test]
    fn realized_volatility_by_hand() {
        // Returns +a, -a, +a, -a with a = ln(1.01): std = a * sqrt(4/3).
        let closes = [100.0, 101.0, 100.0, 101.0, 100.0];
        assert_close(realized_volatility(&closes, 4, 252), 0.182_392_577_298);
        assert_eq!(realized_volatility(&closes, 5, 252), None); // needs 6 closes
        assert_eq!(realized_volatility(&closes, 1, 252), None);
    }

    #[test]
    fn rolling_volatility_ends_with_realized() {
        let closes = pseudo_random_closes(80, 7);
        let rolling = rolling_volatility(&closes, 20, 252);
        assert_eq!(rolling.len(), 79 - 20 + 1);
        assert_close(
            rolling.last().copied(),
            realized_volatility(&closes, 20, 252).unwrap(),
        );
    }

    #[test]
    fn volatility_is_never_negative() {
        for seed in 1..20 {
            let closes = pseudo_random_closes(120, seed);
            assert!(
                rolling_volatility(&closes, 20, 252)
                    .iter()
                    .all(|&v| v >= 0.0)
            );
        }
    }

    #[test]
    fn percentile_rank_by_hand() {
        let history = [1.0, 2.0, 3.0, 4.0];
        assert_close(percentile_rank(&history, 3.0), 75.0);
        assert_close(percentile_rank(&history, 0.5), 0.0);
        assert_close(percentile_rank(&history, 9.0), 100.0);
        assert_eq!(percentile_rank(&[], 1.0), None);
    }

    #[test]
    fn last_value_percentile_uses_lookback() {
        // Within the last 4 values [5, 1, 2, 3], 3 is above 2 of them and equal to itself.
        let series = [10.0, 9.0, 5.0, 1.0, 2.0, 3.0];
        assert_close(last_value_percentile(&series, 4, 4), 75.0);
        assert_eq!(last_value_percentile(&series, 4, 5), None); // not enough history
    }

    // --- moving averages and trend ----------------------------------------

    #[test]
    fn moving_averages_by_hand() {
        let closes = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_close(simple_moving_average(&closes, 3), 4.0);
        assert_eq!(simple_moving_average(&closes, 6), None);
        assert_eq!(simple_moving_average(&closes, 0), None);
        assert_eq!(
            moving_average_series(&closes, 3),
            [None, None, Some(2.0), Some(3.0), Some(4.0)]
        );
    }

    #[test]
    fn moving_average_series_matches_direct_computation() {
        let closes = pseudo_random_closes(300, 3);
        let series = moving_average_series(&closes, 50);
        for end in [50, 120, 300] {
            let direct = simple_moving_average(&closes[..end], 50).unwrap();
            assert!((series[end - 1].unwrap() - direct).abs() < 1e-9);
        }
    }

    #[test]
    fn moving_average_slope_by_hand() {
        // Closes 1..=25. SMA(5) now = mean(21..25) = 23; 20 sessions ago = mean(1..5) = 3.
        let closes: Vec<f64> = (1..=25).map(f64::from).collect();
        assert_close(moving_average_slope(&closes, 5, 20), 23.0 / 3.0 - 1.0);
        assert_eq!(moving_average_slope(&closes, 5, 21), None);
    }

    #[test]
    fn trend_rules() {
        assert_eq!(classify_trend(110.0, 100.0, 0.01), Trend::Up);
        assert_eq!(classify_trend(90.0, 100.0, -0.01), Trend::Down);
        assert_eq!(classify_trend(110.0, 100.0, -0.01), Trend::Sideways);
        assert_eq!(classify_trend(90.0, 100.0, 0.01), Trend::Sideways);
        assert_eq!(classify_trend(100.0, 100.0, 0.01), Trend::Sideways);
    }

    // --- drawdown ------------------------------------------------------------

    #[test]
    fn drawdown_by_hand() {
        let closes = [100.0, 120.0, 90.0, 130.0, 117.0];
        let dd = drawdown_series(&closes);
        let expected = [0.0, 0.0, -0.25, 0.0, -0.1];
        for (a, e) in dd.iter().zip(expected) {
            assert_near(*a, e);
        }

        let dates = sample_dates();
        let stats = drawdown_stats(&dates[..5], &closes).unwrap();
        assert_near(stats.current, -0.1);
        assert_near(stats.max, -0.25);
        assert_eq!(stats.peak_date, date("2026-01-07")); // the 130 close
        assert_eq!(stats.days_since_peak, 1);
    }

    #[test]
    fn drawdown_at_new_high_is_zero() {
        let dates = sample_dates();
        let closes = [1.0, 2.0, 3.0];
        let stats = drawdown_stats(&dates[..3], &closes).unwrap();
        assert_eq!(stats.current, 0.0);
        assert_eq!(stats.days_since_peak, 0);
        assert_eq!(drawdown_stats(&[], &[]), None);
    }

    #[test]
    fn drawdown_is_never_positive() {
        for seed in 1..20 {
            let closes = pseudo_random_closes(200, seed);
            assert!(drawdown_series(&closes).iter().all(|&dd| dd <= 0.0));
        }
    }

    // --- unusual moves -------------------------------------------------------

    #[test]
    fn z_score_by_hand() {
        // Six returns alternating +-ln(1.02)-ish, then a +10% day.
        let closes = [100.0, 102.0, 100.0, 102.0, 100.0, 102.0, 100.0, 110.0];
        let z = move_z_score(&closes, 6).unwrap();
        assert_near(z, 4.393_653_988_257);
        assert!(is_unusual(z));
        assert!(!is_unusual(1.99));
        assert!(is_unusual(-2.0));
        assert_eq!(move_z_score(&closes, 7), None); // not enough history
    }

    #[test]
    fn z_score_of_flat_history_is_none() {
        assert_eq!(move_z_score(&[100.0, 100.0, 100.0, 100.0, 101.0], 3), None);
    }

    // --- correlation ---------------------------------------------------------

    #[test]
    fn correlation_by_hand() {
        let x = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_close(pearson_correlation(&x, &[2.0, 4.0, 6.0, 8.0, 10.0]), 1.0);
        assert_close(pearson_correlation(&x, &[5.0, 4.0, 3.0, 2.0, 1.0]), -1.0);
        // Symmetric around the middle: no linear relation.
        assert_close(pearson_correlation(&x, &[1.0, 4.0, 5.0, 4.0, 1.0]), 0.0);
        assert_eq!(pearson_correlation(&x, &[1.0, 1.0, 1.0, 1.0, 1.0]), None);
        assert_eq!(pearson_correlation(&x, &[1.0, 2.0]), None);
    }

    #[test]
    fn correlation_properties() {
        for seed in 1..20 {
            let a = log_returns(&pseudo_random_closes(61, seed));
            let b = log_returns(&pseudo_random_closes(61, seed + 100));
            let r = pearson_correlation(&a, &b).unwrap();
            assert!((-1.0..=1.0).contains(&r));
            assert_close(pearson_correlation(&a, &a), 1.0);
        }
    }
}
