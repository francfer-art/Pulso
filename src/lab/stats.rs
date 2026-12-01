//! Performance statistics of a backtest (phase L2).
//!
//! Return and risk: CAGR, volatility, maximum drawdown, Ulcer index, best and
//! worst calendar year. Risk-adjusted: Sharpe, Sortino, Calmar. Uncertainty:
//! a 95% interval for the Sharpe ratio and the Probabilistic Sharpe Ratio.
//!
//! Sharpe and Sortino use **excess returns** `e_t = r_t - c_t`: what the
//! strategy earned above cash on the same day. A rule that sits in cash has
//! an excess return of zero, not a "free" return.

use chrono::{Datelike, NaiveDate};

use super::engine::{Backtest, equity_curve};
use crate::metrics;

/// Calendar days per year, to turn a date span into years.
const DAYS_PER_CALENDAR_YEAR: f64 = 365.25;
/// The Calmar ratio is only reported when the maximum drawdown is at least
/// this deep: dividing by a near-zero fall (cash) gives meaningless numbers.
const MIN_DRAWDOWN_FOR_CALMAR: f64 = 0.01;
/// z-value of a two-sided 95% interval of a normal distribution.
const Z_95: f64 = 1.959_963_985;

/// Summary of a backtest over an evaluation window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    /// Length of the window, in years.
    pub years: f64,
    /// Compound annual growth rate: `(E_end / E_start)^(1 / years) - 1`.
    pub cagr: Option<f64>,
    /// Annualized volatility of daily returns.
    pub volatility: Option<f64>,
    /// Worst fall of the equity curve from a previous high (≤ 0).
    pub max_drawdown: f64,
    /// Average gross exposure: 1 = always fully invested, 0 = always in cash.
    pub exposure: f64,
    /// Days with a trade.
    pub trades: usize,
    /// Units traded per year (going all in and all out again is 2).
    pub turnover_per_year: f64,
    /// Annualized Sharpe ratio with its uncertainty (`None` without risk,
    /// e.g. cash).
    pub sharpe: Option<SharpeEstimate>,
    /// Annualized Sortino ratio.
    pub sortino: Option<f64>,
    /// CAGR divided by the size of the maximum drawdown.
    pub calmar: Option<f64>,
    /// Ulcer index: root mean square of the drawdowns (depth and duration).
    pub ulcer: f64,
    /// Best and worst full calendar year: (year, return).
    pub best_year: Option<(i32, f64)>,
    pub worst_year: Option<(i32, f64)>,
}

/// A Sharpe ratio estimated from a sample, with how much to trust it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharpeEstimate {
    /// Annualized Sharpe ratio: `mean(e) / std(e) × √N`.
    pub annualized: f64,
    /// Two-sided 95% interval of the annualized Sharpe ratio.
    pub low: f64,
    pub high: f64,
    /// Probabilistic Sharpe Ratio against 0: the probability that the true
    /// Sharpe ratio is above zero, given the sample.
    pub psr: f64,
}

/// Estimates the Sharpe ratio of `excess` daily returns and its uncertainty.
///
/// With `SR` the per-day Sharpe ratio, `n` days, skewness `γ3` and kurtosis
/// `γ4`, its standard error is (Mertens, 2002; Bailey & López de Prado, 2012)
///
/// `σ(SR) = √((1 - γ3·SR + (γ4 - 1)/4 · SR²) / (n - 1))`
///
/// With normal returns (γ3 = 0, γ4 = 3) it is about `1/√n`: 10 years of
/// daily data give an annualized standard error of about 0.32, so an
/// annualized Sharpe of 0.5 has a 95% interval of roughly -0.1 to 1.1.
/// Negative skew and fat tails make it wider. The Probabilistic Sharpe
/// Ratio is `Φ(SR / σ(SR))`.
pub fn sharpe(excess: &[f64], periods_per_year: u32) -> Option<SharpeEstimate> {
    let n = excess.len();
    if n < 3 {
        return None;
    }
    let mean = metrics::mean(excess)?;
    let std = metrics::sample_std_dev(excess)?;
    if std <= f64::EPSILON {
        return None;
    }
    let sr = mean / std;
    let skew = metrics::skewness(excess)?;
    let kurt = metrics::kurtosis(excess)?;
    let variance = (1.0 - skew * sr + (kurt - 1.0) / 4.0 * sr * sr) / (n - 1) as f64;
    if variance <= 0.0 {
        return None;
    }
    let error = variance.sqrt();
    let scale = f64::from(periods_per_year).sqrt();
    Some(SharpeEstimate {
        annualized: sr * scale,
        low: (sr - Z_95 * error) * scale,
        high: (sr + Z_95 * error) * scale,
        psr: metrics::normal_cdf(sr / error),
    })
}

/// Annualized Sortino ratio: like Sharpe, but only falls below zero count as
/// risk. Downside deviation = `√(mean(min(e, 0)²))` over all days.
pub fn sortino(excess: &[f64], periods_per_year: u32) -> Option<f64> {
    let mean = metrics::mean(excess)?;
    let downside = metrics::mean(
        &excess
            .iter()
            .map(|e| e.min(0.0).powi(2))
            .collect::<Vec<f64>>(),
    )?
    .sqrt();
    (downside > f64::EPSILON).then(|| mean / downside * f64::from(periods_per_year).sqrt())
}

/// Ulcer index: `√(mean(D_t²))`, with `D_t` the drawdown at each day. Unlike
/// the maximum drawdown, it grows with how deep *and* how long the falls were.
pub fn ulcer_index(equity: &[f64]) -> f64 {
    let drawdowns = metrics::drawdown_series(equity);
    metrics::mean(&drawdowns.iter().map(|d| d * d).collect::<Vec<f64>>()).map_or(0.0, f64::sqrt)
}

/// Compounded return of every full calendar year inside the window. A year
/// is full when the window starts before it and ends after it.
/// `returns[i]` is the return of `dates[i]` (from the previous close).
pub fn calendar_year_returns(dates: &[NaiveDate], returns: &[f64]) -> Vec<(i32, f64)> {
    let (Some(first), Some(last)) = (dates.first(), dates.last()) else {
        return Vec::new();
    };
    let mut years: Vec<(i32, f64)> = Vec::new();
    for (date, r) in dates.iter().zip(returns).skip(1) {
        let year = date.year();
        if year <= first.year() || year >= last.year() {
            continue;
        }
        match years.last_mut() {
            Some((y, growth)) if *y == year => *growth *= 1.0 + r,
            _ => years.push((year, 1.0 + r)),
        }
    }
    years.into_iter().map(|(y, g)| (y, g - 1.0)).collect()
}

/// Statistics of `backtest` from the close of day `from` to the end.
/// `cash` is the cash return of each day (for excess returns);
/// `days_per_year` annualizes (252, or 365 for crypto).
pub fn summarize(
    dates: &[NaiveDate],
    backtest: &Backtest,
    cash: &[f64],
    from: usize,
    days_per_year: u32,
) -> Option<Summary> {
    let last = dates.len().checked_sub(1)?;
    if from >= last || backtest.returns.len() != dates.len() || cash.len() != dates.len() {
        return None;
    }
    // Returns earned after the starting close: days from + 1 ..= last.
    let returns = &backtest.returns[from + 1..];
    let excess: Vec<f64> = returns
        .iter()
        .zip(&cash[from + 1..])
        .map(|(r, c)| r - c)
        .collect();
    let mut equity = vec![1.0];
    equity.extend(equity_curve(returns));

    let years = (dates[last] - dates[from]).num_days() as f64 / DAYS_PER_CALENDAR_YEAR;
    let growth = *equity.last()?;
    let cagr = (years > 0.0 && growth > 0.0).then(|| growth.powf(1.0 / years) - 1.0);
    let max_drawdown = metrics::drawdown_series(&equity)
        .into_iter()
        .fold(0.0, f64::min);
    let calmar = cagr
        .filter(|_| -max_drawdown >= MIN_DRAWDOWN_FOR_CALMAR)
        .map(|c| c / -max_drawdown);
    let traded: f64 = backtest.turnover[from..].iter().sum();

    let yearly = calendar_year_returns(&dates[from..], &backtest.returns[from..]);
    let by_return = |a: &&(i32, f64), b: &&(i32, f64)| a.1.total_cmp(&b.1);

    Some(Summary {
        years,
        cagr,
        volatility: metrics::sample_std_dev(returns).map(|s| s * f64::from(days_per_year).sqrt()),
        max_drawdown,
        exposure: metrics::mean(&backtest.exposure[from + 1..]).unwrap_or(0.0),
        trades: backtest.turnover[from..]
            .iter()
            .filter(|&&t| t > 0.0)
            .count(),
        turnover_per_year: if years > 0.0 { traded / years } else { 0.0 },
        sharpe: sharpe(&excess, days_per_year),
        sortino: sortino(&excess, days_per_year),
        calmar,
        ulcer: ulcer_index(&equity),
        best_year: yearly.iter().max_by(by_return).copied(),
        worst_year: yearly.iter().min_by(by_return).copied(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn hand_computed_summary() {
        // Three closes two years apart in total; +10%, then -10%.
        let dates = [date(2020, 1, 1), date(2021, 1, 1), date(2022, 1, 1)];
        let bt = Backtest {
            returns: vec![0.0, 0.10, -0.10],
            turnover: vec![1.0, 0.0, 0.0],
            exposure: vec![0.0, 1.0, 1.0],
        };
        let s = summarize(&dates, &bt, &[0.0; 3], 0, 252).unwrap();
        // 731 days = 2.0014 years; growth 1.1 × 0.9 = 0.99.
        let years = 731.0 / 365.25;
        assert!(close(s.years, years));
        assert!(close(s.cagr.unwrap(), 0.99_f64.powf(1.0 / years) - 1.0));
        // Peak 1.1, then 0.99: a 10% drawdown.
        assert!(close(s.max_drawdown, -0.10));
        assert_eq!(s.exposure, 1.0);
        assert_eq!(s.trades, 1);
        assert!(close(s.turnover_per_year, 1.0 / years));
        // Sample std of [0.1, -0.1] is 0.1414...
        assert!(close(
            s.volatility.unwrap(),
            0.02_f64.sqrt() * 252_f64.sqrt()
        ));
        // Negative CAGR over a 10% drawdown.
        assert!(close(s.calmar.unwrap(), s.cagr.unwrap() / 0.10));
        // Only 2021 is a full year inside 2020-2022. Its one return is the
        // +10% that closed on Jan 1, 2021 (the -10% belongs to 2022).
        let (best, worst) = (s.best_year.unwrap(), s.worst_year.unwrap());
        assert_eq!((best.0, worst.0), (2021, 2021));
        assert!(close(best.1, 0.10));
    }

    #[test]
    fn sharpe_and_its_interval() {
        // Alternating +2% and 0%: mean 1%, sample std ≈ 1.0010%, no skew.
        let excess: Vec<f64> = (0..1000)
            .map(|i| if i % 2 == 0 { 0.02 } else { 0.0 })
            .collect();
        let est = sharpe(&excess, 252).unwrap();
        let sr = 0.01 / metrics::sample_std_dev(&excess).unwrap();
        assert!(close(est.annualized, sr * 252_f64.sqrt()));
        // Two-point distribution: skewness 0, kurtosis 1.
        let error = ((1.0 - 0.0 + (1.0 - 1.0) / 4.0 * sr * sr) / 999.0_f64).sqrt();
        assert!(close(est.low, (sr - Z_95 * error) * 252_f64.sqrt()));
        assert!(close(est.high, (sr + Z_95 * error) * 252_f64.sqrt()));
        assert!(est.low < est.annualized && est.annualized < est.high);
        // A huge t-statistic: the PSR is essentially 1.
        assert!(est.psr > 0.999);
    }

    #[test]
    fn noisy_small_edge_is_uncertain() {
        // Mean 0.01% a day with 1% noise over 250 days: a PSR far from certainty.
        let excess: Vec<f64> = (0..250)
            .map(|i| 0.0001 + if i % 2 == 0 { 0.01 } else { -0.01 })
            .collect();
        let est = sharpe(&excess, 252).unwrap();
        assert!(est.low < 0.0 && est.high > 0.0, "interval spans zero");
        assert!(est.psr > 0.5 && est.psr < 0.75, "psr {}", est.psr);
    }

    #[test]
    fn no_risk_no_sharpe() {
        assert_eq!(sharpe(&[0.0; 10], 252), None);
        assert_eq!(sortino(&[0.001; 10], 252), None, "no down days");
        assert_eq!(sharpe(&[0.01, 0.02], 252), None, "too short");
    }

    #[test]
    fn sortino_counts_only_falls() {
        let excess = [0.02, -0.01, 0.02, -0.01];
        // mean 0.005; downside √((0.0001 + 0.0001) / 4) = 0.00707...
        let expected = 0.005 / (0.0002_f64 / 4.0).sqrt() * 252_f64.sqrt();
        assert!(close(sortino(&excess, 252).unwrap(), expected));
    }

    #[test]
    fn ulcer_index_by_hand() {
        // Drawdowns 0, -0.2, 0, -0.1: √((0.04 + 0.01) / 4).
        let equity = [1.0, 0.8, 1.2, 1.08];
        assert!(close(ulcer_index(&equity), (0.05_f64 / 4.0).sqrt()));
        assert_eq!(ulcer_index(&[1.0, 2.0, 3.0]), 0.0);
    }

    #[test]
    fn only_full_calendar_years() {
        let dates = [
            date(2019, 12, 30),
            date(2020, 1, 2),
            date(2020, 12, 31),
            date(2021, 1, 4),
            date(2021, 6, 1),
        ];
        let returns = [0.0, 0.10, 0.10, 0.05, 0.05];
        // 2019 is where the window starts and 2021 where it ends: only 2020 is full.
        let years = calendar_year_returns(&dates, &returns);
        assert_eq!(years.len(), 1);
        assert_eq!(years[0].0, 2020);
        assert!(close(years[0].1, 1.1 * 1.1 - 1.0));
    }

    #[test]
    fn calmar_needs_a_real_drawdown() {
        // Cash-like: a tiny dip from one negative-rate day.
        let dates = [date(2020, 1, 1), date(2020, 6, 1), date(2021, 1, 1)];
        let bt = Backtest {
            returns: vec![0.0, -0.00001, 0.01],
            turnover: vec![0.0; 3],
            exposure: vec![0.0; 3],
        };
        let s = summarize(&dates, &bt, &[0.0; 3], 0, 252).unwrap();
        assert!(s.max_drawdown < 0.0);
        assert_eq!(s.calmar, None);
    }

    #[test]
    fn window_must_have_room() {
        let dates = [date(2020, 1, 1)];
        let bt = Backtest {
            returns: vec![0.0],
            turnover: vec![0.0],
            exposure: vec![0.0],
        };
        assert!(summarize(&dates, &bt, &[0.0], 0, 252).is_none());
    }
}
