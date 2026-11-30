//! Computes every metric for one asset from its configuration and price
//! series. Pure: no network, no files, no clock.

use chrono::NaiveDate;
use serde::Serialize;

use crate::config::{Asset, AssetKind};
use crate::data::{self, Series};
use crate::metrics::{self, DrawdownStats, PeriodReturns, Trend};

/// Short and long realized-volatility windows, in sessions.
pub const VOL_SHORT: usize = 20;
pub const VOL_LONG: usize = 60;
/// Short and long simple moving averages, in sessions.
pub const SMA_SHORT: usize = 50;
pub const SMA_LONG: usize = 200;
/// The slope of the long average is its change over this many sessions.
pub const SLOPE_LOOKBACK: usize = 20;
/// Percentiles compare today with (at most) this many years of history.
pub const PERCENTILE_YEARS: usize = 10;
/// Fewer observations than this and a percentile is not reported.
pub const MIN_PERCENTILE_HISTORY: usize = 252;
/// Correlations use this many daily returns...
pub const CORRELATION_WINDOW: usize = 60;
/// ...and are compared with the same window this many sessions earlier.
pub const CORRELATION_LAG: usize = 252;

/// Everything Pulso reports about one asset.
#[derive(Debug, Clone, Serialize)]
pub struct AssetMetrics {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub short_name: String,
    pub ticker: String,
    pub kind: AssetKind,
    /// Part of the global picture (regime, heatmap, summary).
    pub core: bool,
    /// Home-page table section, e.g. "Markets".
    #[serde(skip)]
    pub section: String,
    /// Currency of the prices, e.g. "USD".
    #[serde(skip)]
    pub currency: Option<String>,
    #[serde(skip)]
    pub days_per_year: u32,
    pub last_date: Option<NaiveDate>,
    pub last_close: Option<f64>,
    /// The last update failed or there is no data: values may be out of date.
    pub stale: bool,

    pub returns: PeriodReturns,
    /// Annualized realized volatility over 20 and 60 sessions.
    pub vol_short: Option<f64>,
    pub vol_long: Option<f64>,
    /// Percentile (0-100) of today's 20-session volatility within its history.
    pub vol_percentile: Option<f64>,

    pub sma_short: Option<f64>,
    pub sma_long: Option<f64>,
    /// Change of the 200-session average over the last 20 sessions.
    pub sma_long_slope: Option<f64>,
    pub trend: Option<Trend>,

    pub drawdown: Option<DrawdownStats>,
    /// Today's move in standard deviations of the last year's daily returns.
    pub move_z: Option<f64>,

    /// Only for level indicators (VIX): percentile of today's level.
    pub level_percentile: Option<f64>,
}

impl AssetMetrics {
    /// Whether today's move counts as unusual (|z| >= 2).
    pub fn has_unusual_move(&self) -> bool {
        self.move_z.is_some_and(metrics::is_unusual)
    }

    /// The asset is a level (VIX), not a price.
    pub fn is_level(&self) -> bool {
        self.kind == AssetKind::LevelIndicator
    }

    /// Relative distance from the long moving average: `price / SMA200 - 1`.
    pub fn distance_to_sma_long(&self) -> Option<f64> {
        metrics::simple_return(self.sma_long?, self.last_close?)
    }
}

/// An asset's metrics together with the price history they came from
/// (the charts need the full series).
pub struct AnalyzedAsset {
    pub metrics: AssetMetrics,
    pub series: Series,
}

/// Computes all metrics for one asset.
pub fn analyze(asset: &Asset, series: &Series, stale: bool) -> AssetMetrics {
    let closes = series.closes();
    let dates = series.dates();
    let days_per_year = asset.days_per_year();
    let lookback = PERCENTILE_YEARS * days_per_year as usize;
    let last = series.last();

    let mut out = AssetMetrics {
        id: asset.id.clone(),
        name: asset.name.clone(),
        short_name: asset.short_name().to_string(),
        ticker: asset.ticker.clone(),
        kind: asset.kind,
        core: asset.is_core(),
        section: asset.section().to_string(),
        currency: asset.currency.clone(),
        days_per_year,
        last_date: last.map(|(date, _)| date),
        last_close: last.map(|(_, close)| close),
        stale: stale || series.is_empty(),
        returns: PeriodReturns::default(),
        vol_short: None,
        vol_long: None,
        vol_percentile: None,
        sma_short: None,
        sma_long: None,
        sma_long_slope: None,
        trend: None,
        drawdown: None,
        move_z: None,
        level_percentile: None,
    };

    // A level like the VIX: only its value and where it sits in its history.
    if asset.kind == AssetKind::LevelIndicator {
        out.level_percentile =
            metrics::last_value_percentile(closes, lookback, MIN_PERCENTILE_HISTORY);
        return out;
    }

    out.returns = metrics::period_returns(dates, closes);

    out.vol_short = metrics::realized_volatility(closes, VOL_SHORT, days_per_year);
    out.vol_long = metrics::realized_volatility(closes, VOL_LONG, days_per_year);
    let vol_history = metrics::rolling_volatility(closes, VOL_SHORT, days_per_year);
    out.vol_percentile =
        metrics::last_value_percentile(&vol_history, lookback, MIN_PERCENTILE_HISTORY);

    out.sma_short = metrics::simple_moving_average(closes, SMA_SHORT);
    out.sma_long = metrics::simple_moving_average(closes, SMA_LONG);
    out.sma_long_slope = metrics::moving_average_slope(closes, SMA_LONG, SLOPE_LOOKBACK);
    out.trend = match (out.last_close, out.sma_long, out.sma_long_slope) {
        (Some(price), Some(average), Some(slope)) => {
            Some(metrics::classify_trend(price, average, slope))
        }
        _ => None,
    };

    out.drawdown = metrics::drawdown_stats(dates, closes);
    out.move_z = metrics::move_z_score(closes, days_per_year as usize);
    out
}

/// The date most assets last closed on. Bitcoin trades on weekends, so the
/// latest date of all would be misleading for everything else. On a tie,
/// the most recent date wins.
pub fn as_of_date(assets: &[AssetMetrics]) -> Option<NaiveDate> {
    let mut counts: std::collections::HashMap<NaiveDate, usize> = std::collections::HashMap::new();
    for date in assets.iter().filter_map(|a| a.last_date) {
        *counts.entry(date).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(date, count)| (count, date))
        .map(|(date, _)| date)
}

/// Correlations of daily returns between every pair of (price) assets.
pub struct Correlations {
    /// Short names, in matrix order.
    pub labels: Vec<String>,
    /// `now[i][j]`: correlation over the last [`CORRELATION_WINDOW`] common sessions.
    pub now: Vec<Vec<Option<f64>>>,
    /// The same, for the window ending [`CORRELATION_LAG`] sessions earlier.
    pub year_ago: Vec<Vec<Option<f64>>>,
}

/// Pearson correlation of the `window` returns ending `lag` returns before
/// the last one.
fn window_correlation(a: &[f64], b: &[f64], window: usize, lag: usize) -> Option<f64> {
    let end = a.len().min(b.len()).checked_sub(lag)?;
    let start = end.checked_sub(window)?;
    metrics::pearson_correlation(&a[start..end], &b[start..end])
}

/// Computes the correlation matrix of the given assets (the caller picks
/// which: the site passes the core ones). Level indicators (VIX) are left
/// out: their changes are not returns. Each pair is aligned on the dates
/// both assets traded, since markets have different holidays.
pub fn correlations(assets: &[&AnalyzedAsset]) -> Correlations {
    let included: Vec<&AnalyzedAsset> = assets
        .iter()
        .copied()
        .filter(|a| !a.metrics.is_level() && !a.series.is_empty())
        .collect();
    let n = included.len();
    let mut now = vec![vec![None; n]; n];
    let mut year_ago = vec![vec![None; n]; n];

    for i in 0..n {
        now[i][i] = Some(1.0);
        year_ago[i][i] = Some(1.0);
        for j in (i + 1)..n {
            let (_, closes) = data::align(&[&included[i].series, &included[j].series]);
            let a = metrics::log_returns(&closes[0]);
            let b = metrics::log_returns(&closes[1]);
            let current = window_correlation(&a, &b, CORRELATION_WINDOW, 0);
            let before = window_correlation(&a, &b, CORRELATION_WINDOW, CORRELATION_LAG);
            now[i][j] = current;
            now[j][i] = current;
            year_ago[i][j] = before;
            year_ago[j][i] = before;
        }
    }

    Correlations {
        labels: included
            .iter()
            .map(|a| a.metrics.short_name.clone())
            .collect(),
        now,
        year_ago,
    }
}

/// A blank set of metrics, for tests in other modules.
#[cfg(test)]
pub fn blank_metrics(id: &str, kind: AssetKind) -> AssetMetrics {
    AssetMetrics {
        id: id.to_string(),
        name: id.to_string(),
        short_name: id.to_string(),
        ticker: id.to_uppercase(),
        kind,
        core: true,
        section: String::from("Markets"),
        currency: None,
        days_per_year: 252,
        last_date: None,
        last_close: None,
        stale: false,
        returns: PeriodReturns::default(),
        vol_short: None,
        vol_long: None,
        vol_percentile: None,
        sma_short: None,
        sma_long: None,
        sma_long_slope: None,
        trend: None,
        drawdown: None,
        move_z: None,
        level_percentile: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn asset(kind: &str) -> Asset {
        asset_with_id("a", kind)
    }

    fn asset_with_id(id: &str, kind: &str) -> Asset {
        let text =
            format!("[[asset]]\nid = \"{id}\"\nname = \"A\"\nticker = \"T\"\nkind = \"{kind}\"\n");
        let config: Config = toml::from_str(&text).unwrap();
        config.assets[0].clone()
    }

    /// `n` business-like days of a steadily rising price with a small wiggle.
    fn rising_series(n: usize) -> Series {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let dates = (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect();
        let closes = (0..n)
            .map(|i| 100.0 * 1.001f64.powi(i as i32) * if i % 2 == 0 { 1.002 } else { 0.998 })
            .collect();
        Series::new(dates, closes).unwrap()
    }

    #[test]
    fn rising_asset_is_in_uptrend_near_its_high() {
        let m = analyze(&asset("index"), &rising_series(400), false);
        assert_eq!(m.trend, Some(Trend::Up));
        assert!(m.sma_short.unwrap() > m.sma_long.unwrap());
        assert!(m.vol_short.unwrap() > 0.0);
        let dd = m.drawdown.unwrap();
        assert!(dd.current <= 0.0 && dd.current > -0.01);
        assert!(m.vol_percentile.is_some()); // 400 sessions >= 252 needed
        assert!(!m.stale);
    }

    #[test]
    fn short_history_gives_none_instead_of_numbers() {
        let m = analyze(&asset("index"), &rising_series(30), false);
        assert!(m.vol_short.is_some()); // 20 sessions are enough
        assert_eq!(m.vol_long, None); // 60 are not
        assert_eq!(m.sma_long, None);
        assert_eq!(m.trend, None);
        assert_eq!(m.vol_percentile, None);
        assert_eq!(m.move_z, None); // needs a year of returns
    }

    #[test]
    fn level_indicator_only_gets_level_percentile() {
        let m = analyze(&asset("level_indicator"), &rising_series(400), false);
        assert_eq!(m.returns, PeriodReturns::default());
        assert_eq!(m.vol_short, None);
        assert_eq!(m.drawdown, None);
        // The last value of a rising series is (almost) its highest.
        assert!(m.level_percentile.unwrap() > 99.0);
        assert!(m.is_level());
    }

    #[test]
    fn empty_series_is_stale() {
        let m = analyze(&asset("index"), &Series::empty(), false);
        assert!(m.stale);
        assert_eq!(m.last_close, None);
    }

    #[test]
    fn correlation_matrix_is_symmetric_with_unit_diagonal() {
        let up = rising_series(400);
        let make = |id: &str, kind: &str| AnalyzedAsset {
            metrics: analyze(&asset_with_id(id, kind), &up, false),
            series: Series::new(up.dates().to_vec(), up.closes().to_vec()).unwrap(),
        };
        let assets = [
            make("a", "index"),
            make("b", "index"),
            make("v", "level_indicator"),
        ];
        let refs: Vec<&AnalyzedAsset> = assets.iter().collect();
        let c = correlations(&refs);
        assert_eq!(c.labels.len(), 2); // the level indicator is left out
        assert_eq!(c.now[0][0], Some(1.0));
        assert_eq!(c.now[0][1], c.now[1][0]);
        // Identical series: perfectly correlated, now and a year ago.
        assert!((c.now[0][1].unwrap() - 1.0).abs() < 1e-9);
        assert!((c.year_ago[0][1].unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn as_of_is_the_most_common_last_date() {
        let mut a = blank_metrics("a", AssetKind::Index);
        let mut b = blank_metrics("b", AssetKind::Index);
        let mut c = blank_metrics("c", AssetKind::Crypto);
        let friday = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        let sunday = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        a.last_date = Some(friday);
        b.last_date = Some(friday);
        c.last_date = Some(sunday);
        assert_eq!(as_of_date(&[a, b, c]), Some(friday));
        assert_eq!(as_of_date(&[]), None);
    }
}
