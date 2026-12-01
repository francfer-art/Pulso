//! Where a single-asset rule changed its position, and where it stands now.
//!
//! This describes what a mechanical rule *did*: it is history and current
//! state, not advice. Works with the targets of any single-asset rule, so
//! the strategies of later phases reuse it.
//!
//! Timing follows the engine: a change is **decided** at a close and
//! **executed** at the next one.

use chrono::NaiveDate;

/// Which way the position moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// More invested than before (from cash into the market).
    Entered,
    /// Less invested than before (from the market into cash).
    Left,
}

impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Change::Entered => "Entered the market",
            Change::Left => "Left the market",
        }
    }
}

/// One change of position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Switch {
    /// Day of the decision, as an index into the dates given.
    pub index: usize,
    pub date: NaiveDate,
    pub change: Change,
    /// Weight held after the change (1 = fully invested, 0 = cash).
    pub weight: f64,
}

/// The changes of position in `targets` (one per date; `None` = keep the
/// current weight). Before the first target the rule is in cash, so a first
/// target that is invested counts as an entry.
pub fn switches(dates: &[NaiveDate], targets: &[Option<Vec<f64>>]) -> Vec<Switch> {
    let mut weight = 0.0;
    let mut out = Vec::new();
    for (index, (date, target)) in dates.iter().zip(targets).enumerate() {
        let Some(new) = target.as_ref().and_then(|t| t.first().copied()) else {
            continue;
        };
        if new != weight {
            let change = if new > weight {
                Change::Entered
            } else {
                Change::Left
            };
            out.push(Switch {
                index,
                date: *date,
                change,
                weight: new,
            });
            weight = new;
        }
    }
    out
}

/// Price change while the rule was in the market, from the close where an
/// entry was executed to the close where the following exit was executed
/// (before costs). `None` if the exit has not been executed yet.
pub fn change_while_in(closes: &[f64], entry: &Switch, exit: &Switch) -> Option<f64> {
    let bought = *closes.get(entry.index + 1)?;
    let sold = *closes.get(exit.index + 1)?;
    Some(sold / bought - 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dates(n: usize) -> Vec<NaiveDate> {
        let start = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect()
    }

    fn w(weight: f64) -> Option<Vec<f64>> {
        Some(vec![weight])
    }

    #[test]
    fn finds_entries_and_exits() {
        let d = dates(6);
        let targets = [w(1.0), w(1.0), None, w(0.0), w(0.0), w(1.0)];
        let s = switches(&d, &targets);
        let kinds: Vec<(usize, Change)> = s.iter().map(|x| (x.index, x.change)).collect();
        assert_eq!(
            kinds,
            [
                (0, Change::Entered),
                (3, Change::Left),
                (5, Change::Entered)
            ]
        );
        assert_eq!(s[1].date, d[3]);
        assert_eq!(s[1].weight, 0.0);
    }

    #[test]
    fn starting_in_cash_is_not_an_exit() {
        let d = dates(3);
        let s = switches(&d, &[w(0.0), None, w(0.0)]);
        assert!(s.is_empty());
    }

    #[test]
    fn change_while_in_uses_execution_closes() {
        // Entry decided on day 0 → executed at the close of day 1 (100).
        // Exit decided on day 2 → executed at the close of day 3 (110).
        let closes = [90.0, 100.0, 120.0, 110.0];
        let d = dates(4);
        let s = switches(&d, &[w(1.0), None, w(0.0), None]);
        let change = change_while_in(&closes, &s[0], &s[1]).unwrap();
        assert!((change - 0.10).abs() < 1e-12);

        // An exit decided on the last day is not executed yet.
        let late = switches(&d, &[w(1.0), None, None, w(0.0)]);
        assert_eq!(change_while_in(&closes, &late[0], &late[1]), None);
    }
}
