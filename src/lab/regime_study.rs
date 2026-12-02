//! Does Pulso's own market regime carry information?
//!
//! The thermometer's regime (Calm / Normal / Tense / Stressed) is recomputed
//! for every past session with exactly the rules of `regime.rs`, using only
//! the data available at each close. Then, for each regime, what followed:
//! the S&P 500's return and volatility over the next month.
//!
//! Honest statistics need one correction: consecutive days share almost all
//! of their next month, so `n` days hold only about `n / 21` independent
//! observations. The 95% interval of the average uses that effective size.

use chrono::NaiveDate;

use crate::analysis::{MIN_PERCENTILE_HISTORY, PERCENTILE_YEARS, SMA_LONG, VOL_SHORT};
use crate::config::AssetKind;
use crate::metrics;
use crate::regime::{self, Regime};

/// Sessions in "the next month".
pub const HORIZON: usize = 21;
/// A market whose last close is older than this is left out of the day's
/// regime (it was not trading yet, or it has a gap).
const MAX_STALENESS_DAYS: i64 = 7;
/// z-value of a two-sided 95% interval.
const Z_95: f64 = 1.959_963_985;

/// One thermometer market: its raw closes, as the home page uses them.
pub struct ThermometerSeries<'a> {
    pub kind: AssetKind,
    pub dates: &'a [NaiveDate],
    pub closes: &'a [f64],
    pub days_per_year: u32,
}

/// What each close tells the regime, precomputed once per market.
struct Signals<'a> {
    kind: AssetKind,
    dates: &'a [NaiveDate],
    /// Close above its 200-session average (`None` before it exists).
    above_average: Vec<Option<bool>>,
    /// Percentile of the 20-session volatility, or of the level (VIX).
    percentile: Vec<Option<f64>>,
}

impl<'a> Signals<'a> {
    /// Computes the signals at every close from `first` on (earlier closes
    /// are only used as history).
    fn new(series: &ThermometerSeries<'a>, first: NaiveDate) -> Signals<'a> {
        let n = series.closes.len();
        let start = series.dates.partition_point(|d| *d < first);
        let lookback = PERCENTILE_YEARS * series.days_per_year as usize;
        let averages = metrics::moving_average_series(series.closes, SMA_LONG);
        let mut above_average = vec![None; n];
        let mut percentile = vec![None; n];

        if series.kind == AssetKind::LevelIndicator {
            for i in start..n {
                percentile[i] = metrics::last_value_percentile(
                    &series.closes[..=i],
                    lookback,
                    MIN_PERCENTILE_HISTORY,
                );
            }
        } else {
            // vols[k] is the volatility of the window ending at close k + VOL_SHORT.
            let vols = metrics::rolling_volatility(series.closes, VOL_SHORT, series.days_per_year);
            for i in start.max(VOL_SHORT)..n {
                percentile[i] = metrics::last_value_percentile(
                    &vols[..=i - VOL_SHORT],
                    lookback,
                    MIN_PERCENTILE_HISTORY,
                );
            }
            for i in start..n {
                above_average[i] = averages[i].map(|a| series.closes[i] > a);
            }
        }
        Signals {
            kind: series.kind,
            dates: series.dates,
            above_average,
            percentile,
        }
    }

    /// Index of the last close on or before `date`, if it is recent enough.
    fn at(&self, date: NaiveDate) -> Option<usize> {
        let i = self.dates.partition_point(|d| *d <= date).checked_sub(1)?;
        ((date - self.dates[i]).num_days() <= MAX_STALENESS_DAYS).then_some(i)
    }
}

/// The regime of every session in `dates`, from the thermometer's core
/// markets, with the same rules as the home page.
pub fn regime_history(markets: &[ThermometerSeries], dates: &[NaiveDate]) -> Vec<Option<Regime>> {
    let Some(first) = dates.first() else {
        return Vec::new();
    };
    let signals: Vec<Signals> = markets.iter().map(|m| Signals::new(m, *first)).collect();
    dates
        .iter()
        .map(|&date| {
            let mut above = 0;
            let mut risk = 0;
            let mut vol_percentiles = Vec::new();
            let mut vix = None;
            for s in &signals {
                let Some(i) = s.at(date) else {
                    continue;
                };
                if s.kind == AssetKind::LevelIndicator {
                    vix = vix.or(s.percentile[i]);
                    continue;
                }
                if let Some(p) = s.percentile[i] {
                    vol_percentiles.push(p);
                }
                if regime::is_risk_asset(s.kind)
                    && let Some(is_above) = s.above_average[i]
                {
                    risk += 1;
                    above += usize::from(is_above);
                }
            }
            let score = regime::combine(&[
                regime::breadth_signal(above, risk),
                regime::median(&vol_percentiles).map(regime::percentile_signal),
                vix.map(regime::percentile_signal),
            ]);
            score.map(Regime::from_score)
        })
        .collect()
}

/// What followed one regime.
#[derive(Debug, Clone, PartialEq)]
pub struct RegimeOutcome {
    /// `None` for the row of all days together.
    pub regime: Option<Regime>,
    pub days: usize,
    /// Share of all days with a regime.
    pub share: f64,
    /// Average return over the next [`HORIZON`] sessions, with a 95% interval
    /// that accounts for the overlap between consecutive days.
    pub mean_return: f64,
    pub low: f64,
    pub high: f64,
    /// Share of days followed by a positive month.
    pub positive: f64,
    /// Average annualized volatility over the next month.
    pub next_volatility: f64,
}

/// The regime study: the outcome of each regime and of all days.
#[derive(Debug, Clone, PartialEq)]
pub struct RegimeStudy {
    pub market: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Calm, Normal, Tense, Stressed (those that occurred), then all days.
    pub rows: Vec<RegimeOutcome>,
}

/// Measures what followed each regime in `regimes` (aligned with `dates`)
/// on a market with `closes` on the same dates.
pub fn study(
    market: &str,
    dates: &[NaiveDate],
    closes: &[f64],
    regimes: &[Option<Regime>],
) -> Option<RegimeStudy> {
    // (regime, next-month return, next-month volatility) for each usable day.
    let observations: Vec<(Regime, f64, f64)> = (0..dates.len().saturating_sub(HORIZON))
        .filter_map(|i| {
            let regime = (*regimes.get(i)?)?;
            let future = &closes[i..=i + HORIZON];
            let change = future[HORIZON] / future[0] - 1.0;
            let returns: Vec<f64> = future.windows(2).map(|p| p[1] / p[0] - 1.0).collect();
            let vol = metrics::sample_std_dev(&returns)? * 252_f64.sqrt();
            Some((regime, change, vol))
        })
        .collect();
    let total = observations.len();
    if total == 0 {
        return None;
    }
    let first = regimes.iter().position(Option::is_some)?;
    let outcome = |regime: Option<Regime>| -> Option<RegimeOutcome> {
        let picked: Vec<&(Regime, f64, f64)> = observations
            .iter()
            .filter(|o| regime.is_none_or(|r| o.0 == r))
            .collect();
        let days = picked.len();
        if days == 0 {
            return None;
        }
        let changes: Vec<f64> = picked.iter().map(|o| o.1).collect();
        let mean = metrics::mean(&changes)?;
        // Consecutive days overlap: about one independent month per HORIZON days.
        let effective = (days as f64 / HORIZON as f64).max(1.0);
        let error = metrics::sample_std_dev(&changes).unwrap_or(0.0) / effective.sqrt();
        Some(RegimeOutcome {
            regime,
            days,
            share: days as f64 / total as f64,
            mean_return: mean,
            low: mean - Z_95 * error,
            high: mean + Z_95 * error,
            positive: changes.iter().filter(|c| **c > 0.0).count() as f64 / days as f64,
            next_volatility: metrics::mean(&picked.iter().map(|o| o.2).collect::<Vec<_>>())?,
        })
    };
    let mut rows: Vec<RegimeOutcome> = [
        Regime::Calm,
        Regime::Normal,
        Regime::Tense,
        Regime::Stressed,
    ]
    .into_iter()
    .filter_map(|r| outcome(Some(r)))
    .collect();
    rows.extend(outcome(None));
    Some(RegimeStudy {
        market: market.to_string(),
        from: dates[first],
        to: dates[dates.len() - 1 - HORIZON.min(dates.len() - 1)],
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::load_config;
    use crate::data::read_csv;
    use crate::regime::assess;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn history_matches_the_home_page_on_the_last_day() {
        // The synthetic market of the snapshot tests.
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/market");
        let config = load_config(std::path::Path::new(&format!("{dir}/assets.toml"))).unwrap();
        let series: Vec<_> = config
            .assets
            .iter()
            .map(|a| read_csv(std::path::Path::new(&format!("{dir}/{}.csv", a.id))).unwrap())
            .collect();
        let markets: Vec<ThermometerSeries> = config
            .assets
            .iter()
            .zip(&series)
            .map(|(a, s)| ThermometerSeries {
                kind: a.kind,
                dates: s.dates(),
                closes: s.closes(),
                days_per_year: a.days_per_year(),
            })
            .collect();
        let calendar = series[0].dates();
        let history = regime_history(&markets, calendar);
        assert_eq!(history.len(), calendar.len());

        // The home page's regime, computed the usual way.
        let metrics: Vec<_> = config
            .assets
            .iter()
            .zip(&series)
            .map(|(a, s)| crate::analysis::analyze(a, s, false))
            .collect();
        assert_eq!(*history.last().unwrap(), assess(&metrics).regime);
        // Early days have too little history for a regime.
        assert_eq!(history[0], None);
    }

    #[test]
    fn outcomes_by_regime() {
        let start = date("2020-01-01");
        let n = 200;
        let dates: Vec<NaiveDate> = (0..n).map(|i| start + chrono::Days::new(i)).collect();
        // Rises 0.1% a day for 100 days, then falls 0.1% a day.
        let mut closes = vec![100.0];
        for i in 1..n {
            let r = if i < 100 { 0.001 } else { -0.001 };
            closes.push(closes[i as usize - 1] * (1.0 + r));
        }
        // Calm while it rises, stressed while it falls.
        let regimes: Vec<Option<Regime>> = (0..n)
            .map(|i| {
                Some(if i < 100 {
                    Regime::Calm
                } else {
                    Regime::Stressed
                })
            })
            .collect();
        let s = study("Test", &dates, &closes, &regimes).unwrap();
        let calm = &s.rows[0];
        let stressed = &s.rows[1];
        let all = s.rows.last().unwrap();
        assert_eq!(calm.regime, Some(Regime::Calm));
        assert_eq!(stressed.regime, Some(Regime::Stressed));
        assert_eq!(all.regime, None);
        assert_eq!(all.days, n as usize - HORIZON);
        assert_eq!(calm.days + stressed.days, all.days);
        assert!(calm.mean_return > 0.0 && stressed.mean_return < 0.0);
        assert_eq!(stressed.positive, 0.0);
        assert!(calm.low <= calm.mean_return && calm.mean_return <= calm.high);
        assert!((all.share - 1.0).abs() < 1e-12);
    }

    #[test]
    fn nothing_to_study() {
        let d = [date("2020-01-01")];
        assert_eq!(study("x", &d, &[1.0], &[Some(Regime::Calm)]), None);
    }
}
