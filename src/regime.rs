//! Global market regime (Calm / Normal / Tense / Stressed) from documented rules.
//!
//! Three signals, each scored from 0 (relaxed) to 3 (stressed):
//!
//! 1. **Breadth**: share of risk assets (indices, stocks and crypto) whose
//!    price is above its 200-session average. Fewer above = more stress.
//! 2. **Volatility**: median of the volatility percentiles of all assets.
//!
//! The caller decides which assets take part: the site passes only the core
//! ones (see `core` in `assets.toml`).
//! 3. **VIX**: percentile of the VIX level within its last 10 years.
//!
//! The regime comes from the average score of the available signals. There
//! is no hidden weighting: the thresholds below are the whole model.

use serde::{Deserialize, Serialize};

use crate::analysis::AssetMetrics;
use crate::config::AssetKind;

/// Breadth (share above the 200-session average) at or above these values
/// scores 0, 1 and 2 points; below the last one, 3 points.
pub const BREADTH_THRESHOLDS: [f64; 3] = [0.70, 0.50, 0.30];
/// Percentiles (volatility, VIX) below these values score 0, 1 and 2
/// points; at or above the last one, 3 points.
pub const PERCENTILE_THRESHOLDS: [f64; 3] = [50.0, 75.0, 90.0];
/// Average scores below these values are Calm, Normal and Tense; at or
/// above the last one, Stressed.
pub const REGIME_THRESHOLDS: [f64; 3] = [0.75, 1.5, 2.25];
/// A regime needs at least this many signals with data.
pub const MIN_SIGNALS: usize = 2;

/// The overall state of the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Regime {
    Calm,
    Normal,
    Tense,
    Stressed,
}

impl Regime {
    pub fn label(self) -> &'static str {
        match self {
            Regime::Calm => "Calm",
            Regime::Normal => "Normal",
            Regime::Tense => "Tense",
            Regime::Stressed => "Stressed",
        }
    }

    /// Lowercase name, used as a CSS class suffix.
    pub fn slug(self) -> &'static str {
        match self {
            Regime::Calm => "calm",
            Regime::Normal => "normal",
            Regime::Tense => "tense",
            Regime::Stressed => "stressed",
        }
    }

    /// Regime for an average score between 0 and 3.
    pub fn from_score(score: f64) -> Regime {
        if score < REGIME_THRESHOLDS[0] {
            Regime::Calm
        } else if score < REGIME_THRESHOLDS[1] {
            Regime::Normal
        } else if score < REGIME_THRESHOLDS[2] {
            Regime::Tense
        } else {
            Regime::Stressed
        }
    }
}

/// One input of the regime, with the points it contributed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    pub value: f64,
    /// 0 (relaxed) to 3 (stressed).
    pub points: u8,
}

/// The regime and everything that led to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegimeAssessment {
    pub regime: Option<Regime>,
    /// Average points of the available signals, 0 to 3.
    pub score: Option<f64>,
    /// Risk assets above their 200-session average, and how many have one.
    pub risk_above: usize,
    pub risk_total: usize,
    /// Share of risk assets above their 200-session average (0 to 1).
    pub breadth: Option<Signal>,
    /// Median volatility percentile (0 to 100).
    pub volatility: Option<Signal>,
    /// VIX percentile (0 to 100).
    pub vix: Option<Signal>,
}

/// Points for breadth: the fewer assets above their average, the more stress.
pub fn breadth_points(share: f64) -> u8 {
    BREADTH_THRESHOLDS
        .iter()
        .position(|&threshold| share >= threshold)
        .unwrap_or(3) as u8
}

/// Points for a percentile: the higher, the more stress.
pub fn percentile_points(percentile: f64) -> u8 {
    PERCENTILE_THRESHOLDS
        .iter()
        .position(|&threshold| percentile < threshold)
        .unwrap_or(3) as u8
}

/// Median of a list of values, or `None` if it is empty.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    })
}

/// The breadth signal: `above` of `total` risk assets above their long
/// average. `None` without risk assets.
pub fn breadth_signal(above: usize, total: usize) -> Option<Signal> {
    (total > 0).then(|| {
        let share = above as f64 / total as f64;
        Signal {
            value: share,
            points: breadth_points(share),
        }
    })
}

/// A percentile signal (median volatility percentile, VIX percentile).
pub fn percentile_signal(value: f64) -> Signal {
    Signal {
        value,
        points: percentile_points(value),
    }
}

/// The score: the average points of the available signals, or `None` with
/// fewer than [`MIN_SIGNALS`] of them.
pub fn combine(signals: &[Option<Signal>]) -> Option<f64> {
    let available: Vec<u8> = signals.iter().flatten().map(|s| s.points).collect();
    (available.len() >= MIN_SIGNALS)
        .then(|| available.iter().map(|&p| f64::from(p)).sum::<f64>() / available.len() as f64)
}

/// Whether an asset counts as a "risk asset" for breadth.
pub fn is_risk_asset(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::Index | AssetKind::Stock | AssetKind::Crypto
    )
}

/// Assesses the regime from all assets' metrics.
pub fn assess(assets: &[AssetMetrics]) -> RegimeAssessment {
    // Breadth: among risk assets with a 200-session average, how many are above it.
    let positions: Vec<bool> = assets
        .iter()
        .filter(|a| is_risk_asset(a.kind))
        .filter_map(|a| a.distance_to_sma_long())
        .map(|distance| distance > 0.0)
        .collect();
    let risk_above = positions.iter().filter(|&&above| above).count();
    let risk_total = positions.len();
    let breadth = breadth_signal(risk_above, risk_total);

    let vol_percentiles: Vec<f64> = assets.iter().filter_map(|a| a.vol_percentile).collect();
    let volatility = median(&vol_percentiles).map(percentile_signal);

    let vix = assets
        .iter()
        .find(|a| a.kind == AssetKind::LevelIndicator)
        .and_then(|a| a.level_percentile)
        .map(percentile_signal);

    let score = combine(&[breadth, volatility, vix]);

    RegimeAssessment {
        regime: score.map(Regime::from_score),
        score,
        risk_above,
        risk_total,
        breadth,
        volatility,
        vix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadth_points_by_threshold() {
        assert_eq!(breadth_points(1.0), 0);
        assert_eq!(breadth_points(0.70), 0);
        assert_eq!(breadth_points(0.60), 1);
        assert_eq!(breadth_points(0.40), 2);
        assert_eq!(breadth_points(0.20), 3);
        assert_eq!(breadth_points(0.0), 3);
    }

    #[test]
    fn percentile_points_by_threshold() {
        assert_eq!(percentile_points(10.0), 0);
        assert_eq!(percentile_points(50.0), 1);
        assert_eq!(percentile_points(80.0), 2);
        assert_eq!(percentile_points(90.0), 3);
        assert_eq!(percentile_points(100.0), 3);
    }

    #[test]
    fn regime_from_score() {
        assert_eq!(Regime::from_score(0.0), Regime::Calm);
        assert_eq!(Regime::from_score(0.74), Regime::Calm);
        assert_eq!(Regime::from_score(0.75), Regime::Normal);
        assert_eq!(Regime::from_score(1.5), Regime::Tense);
        assert_eq!(Regime::from_score(2.25), Regime::Stressed);
        assert_eq!(Regime::from_score(3.0), Regime::Stressed);
    }

    #[test]
    fn median_by_hand() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }
}
