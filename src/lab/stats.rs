//! Basic performance statistics of a backtest. Phase L2 adds the rest
//! (Sharpe, Sortino, Calmar, Probabilistic Sharpe Ratio...).

use chrono::NaiveDate;

use super::engine::{Backtest, equity_curve};
use crate::metrics;

/// Calendar days per year, to turn a date span into years.
const DAYS_PER_CALENDAR_YEAR: f64 = 365.25;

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
}

/// Statistics of `backtest` from the close of day `from` to the end.
/// `days_per_year` annualizes volatility (252, or 365 for crypto).
pub fn summarize(
    dates: &[NaiveDate],
    backtest: &Backtest,
    from: usize,
    days_per_year: u32,
) -> Option<Summary> {
    let last = dates.len().checked_sub(1)?;
    if from >= last || backtest.returns.len() != dates.len() {
        return None;
    }
    // Returns earned after the starting close: days from + 1 ..= last.
    let returns = &backtest.returns[from + 1..];
    let mut equity = vec![1.0];
    equity.extend(equity_curve(returns));

    let years = (dates[last] - dates[from]).num_days() as f64 / DAYS_PER_CALENDAR_YEAR;
    let growth = *equity.last()?;
    let cagr = (years > 0.0 && growth > 0.0).then(|| growth.powf(1.0 / years) - 1.0);
    let volatility = metrics::sample_std_dev(returns).map(|s| s * f64::from(days_per_year).sqrt());
    let max_drawdown = metrics::drawdown_series(&equity)
        .into_iter()
        .fold(0.0, f64::min);
    let exposure = metrics::mean(&backtest.exposure[from + 1..]).unwrap_or(0.0);
    let trades = backtest.turnover[from..]
        .iter()
        .filter(|&&t| t > 0.0)
        .count();

    Some(Summary {
        years,
        cagr,
        volatility,
        max_drawdown,
        exposure,
        trades,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn hand_computed_summary() {
        // Three closes two years apart in total; +10%, then -10%.
        let dates = [
            NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2021, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2022, 1, 1).unwrap(),
        ];
        let bt = Backtest {
            returns: vec![0.0, 0.10, -0.10],
            turnover: vec![1.0, 0.0, 0.0],
            exposure: vec![0.0, 1.0, 1.0],
        };
        let s = summarize(&dates, &bt, 0, 252).unwrap();
        // 731 days = 2.0014 years; growth 1.1 × 0.9 = 0.99.
        let years = 731.0 / 365.25;
        assert!(close(s.years, years));
        assert!(close(s.cagr.unwrap(), 0.99_f64.powf(1.0 / years) - 1.0));
        // Peak 1.1, then 0.99: a 10% drawdown.
        assert!(close(s.max_drawdown, -0.10));
        assert_eq!(s.exposure, 1.0);
        assert_eq!(s.trades, 1);
        // Sample std of [0.1, -0.1] is 0.1414...
        assert!(close(
            s.volatility.unwrap(),
            0.02_f64.sqrt() * 252_f64.sqrt()
        ));
    }

    #[test]
    fn window_must_have_room() {
        let dates = [NaiveDate::from_ymd_opt(2020, 1, 1).unwrap()];
        let bt = Backtest {
            returns: vec![0.0],
            turnover: vec![0.0],
            exposure: vec![0.0],
        };
        assert!(summarize(&dates, &bt, 0, 252).is_none());
    }
}
