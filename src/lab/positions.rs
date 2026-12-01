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

/// How the completed stays in the market went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stays {
    /// Stays with both the entry and the exit carried out.
    pub completed: usize,
    /// How many of them ended with a higher price than they started.
    pub with_gain: usize,
    /// Average length, in sessions (from the entry to the exit).
    pub average_sessions: f64,
    /// Average price change per stay (before costs).
    pub average_change: f64,
}

/// Pairs every entry with the exit that follows it and summarizes the
/// completed stays. `None` if there is none.
pub fn stays(closes: &[f64], switches: &[Switch]) -> Option<Stays> {
    let completed: Vec<(usize, f64)> = switches
        .windows(2)
        .filter(|pair| pair[0].change == Change::Entered && pair[1].change == Change::Left)
        .filter_map(|pair| {
            let change = change_while_in(closes, &pair[0], &pair[1])?;
            Some((pair[1].index - pair[0].index, change))
        })
        .collect();
    let n = completed.len();
    if n == 0 {
        return None;
    }
    Some(Stays {
        completed: n,
        with_gain: completed.iter().filter(|(_, change)| *change > 0.0).count(),
        average_sessions: completed.iter().map(|(len, _)| *len as f64).sum::<f64>() / n as f64,
        average_change: completed.iter().map(|(_, change)| change).sum::<f64>() / n as f64,
    })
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
    fn stays_are_summarized() {
        // In on day 0 (executed day 1), out on day 2 (executed day 3): 100 → 110.
        // In on day 4 (executed day 5), out on day 6 (executed day 7): 100 → 95.
        let closes = [90.0, 100.0, 120.0, 110.0, 99.0, 100.0, 97.0, 95.0, 96.0];
        let d = dates(9);
        let t = [
            w(1.0),
            None,
            w(0.0),
            None,
            w(1.0),
            None,
            w(0.0),
            None,
            w(1.0),
        ];
        let s = stays(&closes, &switches(&d, &t)).unwrap();
        assert_eq!(s.completed, 2, "the last entry is still open");
        assert_eq!(s.with_gain, 1);
        assert_eq!(s.average_sessions, 2.0);
        assert!((s.average_change - (0.10 - 0.05) / 2.0).abs() < 1e-12);
        assert_eq!(stays(&closes, &[]), None);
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
