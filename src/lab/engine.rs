//! Backtest engine: turns the target weights of a strategy into the daily
//! returns of a portfolio, net of trading costs.
//!
//! Day `s` runs from the close of `s - 1` to the close of `s`:
//!
//! 1. The portfolio earns the day's returns with the weights it held at the
//!    previous close: `r_p = Σ w_i r_i + (1 - Σ w_i) c`, where `c` is the
//!    cash return. Uninvested weight earns `c`; a negative cash weight
//!    (leverage) pays it, as borrowing would.
//! 2. The weights drift with prices: `w_i ← w_i (1 + r_i) / (1 + r_p)`.
//!    An asset that rose is now a larger share of the portfolio.
//! 3. At the close of `s`, if the strategy decided a target at the close of
//!    `s - lag`, the portfolio trades to it. The turnover `Σ |target_i - w_i|`
//!    pays `cost_bps / 10,000` per unit, taken from that day's return.
//!
//! A target decided at close `t` is executed at close `t + lag` and earns
//! returns from day `t + lag + 1` on. With the default lag of 1 a rule can
//! never trade at a price it used to make its decision.

use std::fmt;

/// Default trading cost: 10 basis points (0.10%) per unit of turnover.
pub const DEFAULT_COST_BPS: f64 = 10.0;
/// Default delay, in sessions, between a decision and its execution.
pub const DEFAULT_EXECUTION_LAG: usize = 1;

/// How trades are executed and charged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Cost per unit of turnover, in basis points (1 bp = 0.01%).
    pub cost_bps: f64,
    /// Sessions between the close where a target is decided and the close
    /// where it is traded.
    pub execution_lag: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            cost_bps: DEFAULT_COST_BPS,
            execution_lag: DEFAULT_EXECUTION_LAG,
        }
    }
}

/// The result of a backtest, one value per day.
#[derive(Debug, Clone, PartialEq)]
pub struct Backtest {
    /// Net return of each day. Day 0 is the starting close: always 0.
    pub returns: Vec<f64>,
    /// Turnover traded at the close of each day (0 when there was no trade).
    pub turnover: Vec<f64>,
    /// Gross exposure `Σ |w_i|` held during each day (0 = all in cash).
    pub exposure: Vec<f64>,
}

impl Backtest {
    /// Number of days with a trade.
    pub fn trades(&self) -> usize {
        self.turnover.iter().filter(|&&t| t > 0.0).count()
    }
}

/// Inputs the engine refuses to work with.
#[derive(Debug, Clone, PartialEq)]
pub enum BacktestError {
    /// Asset returns, cash returns and targets must cover the same days.
    LengthMismatch {
        returns: usize,
        cash: usize,
        targets: usize,
    },
    /// A day has a different number of assets than the first day.
    WrongWidth {
        day: usize,
        expected: usize,
        found: usize,
    },
    /// A return or a weight is NaN or infinite.
    NotFinite { day: usize },
    /// The cost is negative, NaN or infinite.
    InvalidCost,
}

impl fmt::Display for BacktestError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            BacktestError::LengthMismatch {
                returns,
                cash,
                targets,
            } => write!(
                f,
                "inputs cover different days: {returns} days of returns, {cash} of cash, {targets} of targets"
            ),
            BacktestError::WrongWidth {
                day,
                expected,
                found,
            } => write!(f, "day {day} has {found} assets instead of {expected}"),
            BacktestError::NotFinite { day } => write!(f, "day {day} has a NaN or infinite value"),
            BacktestError::InvalidCost => write!(f, "the cost must be a finite number >= 0"),
        }
    }
}

impl std::error::Error for BacktestError {}

/// Runs a backtest.
///
/// - `asset_returns[s][i]`: simple return of asset `i` on day `s` (row 0 is
///   ignored: it is the starting close).
/// - `cash_returns[s]`: return of cash on day `s`.
/// - `targets[t]`: weights decided at the close of day `t`, or `None` to keep
///   the current (drifting) weights. Weights may add up to less than 1 (the
///   rest is cash) or more (leverage).
pub fn run(
    asset_returns: &[Vec<f64>],
    cash_returns: &[f64],
    targets: &[Option<Vec<f64>>],
    settings: Settings,
) -> Result<Backtest, BacktestError> {
    validate(asset_returns, cash_returns, targets, settings)?;

    let days = asset_returns.len();
    let n = asset_returns.first().map_or(0, Vec::len);
    let cost_rate = settings.cost_bps / 10_000.0;

    let mut result = Backtest {
        returns: vec![0.0; days],
        turnover: vec![0.0; days],
        exposure: vec![0.0; days],
    };
    // Weights held right now; the portfolio starts all in cash.
    let mut weights = vec![0.0; n];

    for day in 0..days {
        let mut day_return = 0.0;

        // 1-2. Earn the day's returns and let the weights drift.
        if day > 0 {
            let returns = &asset_returns[day];
            let invested: f64 = weights.iter().sum();
            day_return = weights.iter().zip(returns).map(|(w, r)| w * r).sum::<f64>()
                + (1.0 - invested) * cash_returns[day];
            result.exposure[day] = weights.iter().map(|w| w.abs()).sum();

            let growth = 1.0 + day_return;
            if growth > 0.0 {
                for (w, r) in weights.iter_mut().zip(returns) {
                    *w *= (1.0 + r) / growth;
                }
            } else {
                // The portfolio lost everything (only possible with leverage).
                // A loss is capped at -100%: after ruin there is nothing left.
                day_return = -1.0;
                weights.fill(0.0);
            }
        }

        // 3. Trade to the target decided `execution_lag` sessions ago, if any.
        let decided = day.checked_sub(settings.execution_lag);
        if let Some(target) = decided.and_then(|t| targets[t].as_ref()) {
            let turnover: f64 = target
                .iter()
                .zip(&weights)
                .map(|(goal, now)| (goal - now).abs())
                .sum();
            result.turnover[day] = turnover;
            day_return = (1.0 + day_return) * (1.0 - turnover * cost_rate) - 1.0;
            weights.copy_from_slice(target);
        }

        result.returns[day] = day_return;
    }
    Ok(result)
}

fn validate(
    asset_returns: &[Vec<f64>],
    cash_returns: &[f64],
    targets: &[Option<Vec<f64>>],
    settings: Settings,
) -> Result<(), BacktestError> {
    if !settings.cost_bps.is_finite() || settings.cost_bps < 0.0 {
        return Err(BacktestError::InvalidCost);
    }
    let days = asset_returns.len();
    if cash_returns.len() != days || targets.len() != days {
        return Err(BacktestError::LengthMismatch {
            returns: days,
            cash: cash_returns.len(),
            targets: targets.len(),
        });
    }

    let n = asset_returns.first().map_or(0, Vec::len);
    let all_finite = |values: &[f64]| values.iter().all(|v| v.is_finite());
    for (day, (returns, (cash, target))) in asset_returns
        .iter()
        .zip(cash_returns.iter().zip(targets))
        .enumerate()
    {
        if returns.len() != n {
            return Err(BacktestError::WrongWidth {
                day,
                expected: n,
                found: returns.len(),
            });
        }
        if let Some(target) = target
            && target.len() != n
        {
            return Err(BacktestError::WrongWidth {
                day,
                expected: n,
                found: target.len(),
            });
        }
        let target_ok = target.as_deref().is_none_or(all_finite);
        if !all_finite(returns) || !cash.is_finite() || !target_ok {
            return Err(BacktestError::NotFinite { day });
        }
    }
    Ok(())
}

/// Simple daily returns of a price series, aligned with its days: element 0
/// is 0 (there is no previous close) and element `s` is `P_s / P_{s-1} - 1`.
pub fn daily_returns(closes: &[f64]) -> Vec<f64> {
    let mut returns = Vec::with_capacity(closes.len());
    if !closes.is_empty() {
        returns.push(0.0);
    }
    returns.extend(closes.windows(2).map(|pair| pair[1] / pair[0] - 1.0));
    returns
}

/// Growth of 1 unit invested at the starting close: `E_s = Π (1 + r_k)`.
pub fn equity_curve(returns: &[f64]) -> Vec<f64> {
    returns
        .iter()
        .scan(1.0, |equity, r| {
            *equity *= 1.0 + r;
            Some(*equity)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < EPS
    }

    fn no_costs(lag: usize) -> Settings {
        Settings {
            cost_bps: 0.0,
            execution_lag: lag,
        }
    }

    /// One asset: its daily returns as rows of width 1.
    fn single(closes: &[f64]) -> Vec<Vec<f64>> {
        daily_returns(closes).into_iter().map(|r| vec![r]).collect()
    }

    const CLOSES: [f64; 8] = [100.0, 102.0, 99.0, 103.0, 101.0, 106.0, 104.0, 108.0];

    #[test]
    fn daily_returns_and_equity_curve() {
        let r = daily_returns(&[100.0, 110.0, 99.0]);
        assert_eq!(r.len(), 3);
        assert!(close(r[0], 0.0) && close(r[1], 0.10) && close(r[2], -0.10));
        let e = equity_curve(&r);
        assert!(close(e[2], 0.99));
        assert!(daily_returns(&[]).is_empty());
    }

    #[test]
    fn always_in_without_costs_is_buy_and_hold() {
        let returns = single(&CLOSES);
        let cash = vec![0.0; CLOSES.len()];
        // `enumerate` gives (lag, buy price): bought at the close of day `lag`,
        // so it earns from day lag + 1 on.
        for (lag, &buy_price) in CLOSES.iter().enumerate().take(3) {
            let targets = vec![Some(vec![1.0]); CLOSES.len()];
            let bt = run(&returns, &cash, &targets, no_costs(lag)).unwrap();
            let equity = equity_curve(&bt.returns);
            let expected = CLOSES[7] / buy_price;
            assert!(close(*equity.last().unwrap(), expected), "lag {lag}");
            assert_eq!(bt.trades(), 1, "rebalancing 1.0 to 1.0 is not a trade");
        }
    }

    #[test]
    fn target_takes_effect_after_the_lag() {
        let returns = single(&CLOSES);
        let cash = vec![0.0; CLOSES.len()];
        let mut targets = vec![None; CLOSES.len()];
        targets[2] = Some(vec![1.0]); // decided at the close of day 2
        let bt = run(&returns, &cash, &targets, no_costs(1)).unwrap();
        // Traded at the close of day 3, so days 0-3 are flat and day 4 is the first exposed.
        assert!(bt.returns[..=3].iter().all(|&r| r == 0.0));
        assert_eq!(bt.turnover[3], 1.0);
        assert!(close(bt.returns[4], CLOSES[4] / CLOSES[3] - 1.0));
        assert_eq!(bt.exposure[3], 0.0);
        assert_eq!(bt.exposure[4], 1.0);
    }

    #[test]
    fn cash_and_leverage_earn_or_pay_the_cash_rate() {
        let returns = vec![vec![0.0], vec![0.02], vec![0.02]];
        let cash = vec![0.0, 0.001, 0.001];
        // Half invested from the starting close.
        let half = vec![Some(vec![0.5]), None, None];
        let bt = run(&returns, &cash, &half, no_costs(0)).unwrap();
        assert!(close(bt.returns[1], 0.5 * 0.02 + 0.5 * 0.001));

        // Twice invested: borrows one unit at the cash rate.
        let double = vec![Some(vec![2.0]), Some(vec![2.0]), None];
        let bt = run(&returns, &cash, &double, no_costs(0)).unwrap();
        assert!(close(bt.returns[1], 2.0 * 0.02 - 0.001));
    }

    #[test]
    fn weights_drift_and_rebalancing_pays_costs() {
        // 60/40 bought at the start; on day 1 the first asset gains 10%.
        let returns = vec![vec![0.0, 0.0], vec![0.10, 0.0]];
        let cash = vec![0.0, 0.0];
        let settings = Settings {
            cost_bps: 10.0,
            execution_lag: 0,
        };

        let hold = vec![Some(vec![0.6, 0.4]), None];
        let bt = run(&returns, &cash, &hold, settings).unwrap();
        // Day 0 pays 10 bps on a turnover of 1; day 1 earns 0.6 × 10%.
        assert!(close(bt.returns[0], -0.001));
        assert!(close(bt.returns[1], 0.06));

        // Back to 60/40 at the close of day 1. After the move the weights were
        // 0.66 / 1.06 and 0.40 / 1.06, so the turnover is 2 × (0.66/1.06 - 0.6).
        let rebalance = vec![Some(vec![0.6, 0.4]), Some(vec![0.6, 0.4])];
        let bt = run(&returns, &cash, &rebalance, settings).unwrap();
        let turnover = 2.0 * (0.66 / 1.06 - 0.6);
        assert!(close(bt.turnover[1], turnover));
        assert!(close(bt.returns[1], 1.06 * (1.0 - turnover * 0.001) - 1.0));
    }

    #[test]
    fn costs_never_improve_a_result() {
        let returns = single(&CLOSES);
        let cash = vec![0.0001; CLOSES.len()];
        // In and out every other day: lots of trading.
        let targets: Vec<Option<Vec<f64>>> = (0..CLOSES.len())
            .map(|t| Some(vec![(t % 2) as f64]))
            .collect();
        let mut previous = f64::INFINITY;
        for cost_bps in [0.0, 1.0, 10.0, 50.0] {
            let settings = Settings {
                cost_bps,
                execution_lag: 1,
            };
            let bt = run(&returns, &cash, &targets, settings).unwrap();
            let end = *equity_curve(&bt.returns).last().unwrap();
            assert!(end < previous || cost_bps == 0.0, "cost {cost_bps}");
            previous = end;
        }
    }

    #[test]
    fn the_future_never_changes_the_past() {
        let returns = single(&CLOSES);
        let cash = vec![0.0; CLOSES.len()];
        let targets: Vec<Option<Vec<f64>>> = (0..CLOSES.len())
            .map(|t| Some(vec![if t % 3 == 0 { 1.0 } else { 0.5 }]))
            .collect();
        let base = run(&returns, &cash, &targets, Settings::default()).unwrap();

        // Change every return and every decision from day 5 on.
        let mut other_returns = returns.clone();
        let mut other_targets = targets.clone();
        for day in 5..CLOSES.len() {
            other_returns[day] = vec![-0.5];
            other_targets[day] = Some(vec![3.0]);
        }
        let other = run(&other_returns, &cash, &other_targets, Settings::default()).unwrap();
        // Days 0-4 are identical, to the bit.
        assert_eq!(base.returns[..5], other.returns[..5]);
        assert_eq!(base.turnover[..5], other.turnover[..5]);
    }

    #[test]
    fn total_loss_with_leverage_stays_at_zero() {
        let returns = vec![vec![0.0], vec![-0.6], vec![0.5]];
        let cash = vec![0.0; 3];
        let targets = vec![Some(vec![2.0]), None, None];
        let bt = run(&returns, &cash, &targets, no_costs(0)).unwrap();
        let equity = equity_curve(&bt.returns);
        // 2 × -60% = -120%, capped at -100%: everything is lost and nothing comes back.
        assert_eq!(bt.returns[1], -1.0);
        assert_eq!(equity[1..], [0.0, 0.0]);
        assert_eq!(bt.exposure[2], 0.0);
    }

    #[test]
    fn bad_inputs_are_rejected() {
        let returns = vec![vec![0.0], vec![0.01]];
        let cash = vec![0.0, 0.0];
        let ok = vec![None, None];

        let err = run(&returns, &[0.0], &ok, Settings::default()).unwrap_err();
        assert!(matches!(err, BacktestError::LengthMismatch { .. }));

        let wide = vec![Some(vec![0.5, 0.5]), None];
        let err = run(&returns, &cash, &wide, Settings::default()).unwrap_err();
        assert_eq!(
            err,
            BacktestError::WrongWidth {
                day: 0,
                expected: 1,
                found: 2
            }
        );

        let nan = vec![vec![0.0], vec![f64::NAN]];
        let err = run(&nan, &cash, &ok, Settings::default()).unwrap_err();
        assert_eq!(err, BacktestError::NotFinite { day: 1 });

        let negative = Settings {
            cost_bps: -1.0,
            execution_lag: 1,
        };
        let err = run(&returns, &cash, &ok, negative).unwrap_err();
        assert_eq!(err, BacktestError::InvalidCost);

        // No days at all is not an error: just an empty result.
        let empty = run(&[], &[], &[], Settings::default()).unwrap();
        assert!(empty.returns.is_empty());
    }
}
