//! Plain-language text summary, built from deterministic templates and rules.
//!
//! No AI and no randomness: the same metrics always give the same text.
//! Sentences are ordered by relevance (regime changes, unusual moves,
//! volatility extremes first) and the summary keeps 3 to 6 of them.
//!
//! The language is descriptive, never prescriptive: a test fails if the
//! text ever contains words like "buy", "sell" or "you should".

use crate::analysis::{AssetMetrics, PERCENTILE_YEARS, SMA_LONG};
use crate::format::{format_date, format_number, format_percent, format_signed_percent};
use crate::regime::{Regime, RegimeAssessment};

/// The summary keeps between this many sentences...
pub const MIN_SENTENCES: usize = 3;
/// ...and this many.
pub const MAX_SENTENCES: usize = 6;
/// Volatility percentiles at or beyond these are called out as extremes.
const HIGH_PERCENTILE: f64 = 90.0;
const LOW_PERCENTILE: f64 = 10.0;
/// Drawdowns deeper than this are worth a sentence.
const NOTABLE_DRAWDOWN: f64 = -0.10;
/// At most this many unusual moves are described.
const MAX_UNUSUAL: usize = 2;

/// Expressions the summary must never contain: they would turn a
/// description into advice. Matched as whole words, ignoring case.
pub const FORBIDDEN: [&str; 12] = [
    "buy",
    "buying",
    "sell",
    "selling",
    "opportunity",
    "opportunities",
    "we recommend",
    "recommendation to",
    "you should",
    "time to get in",
    "time to get out",
    "should invest",
];

/// "1st", "2nd", "3rd", "4th", "11th", "22nd"...
pub fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// Percentile as an ordinal: 82.4 → "82nd".
fn percentile_ordinal(percentile: f64) -> String {
    ordinal(percentile.round().clamp(0.0, 100.0) as u32)
}

/// Joins phrases as "a", "a and b", "a, b and c".
fn join_and(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Builds the summary.
pub fn summarize(
    assets: &[AssetMetrics],
    regime: &RegimeAssessment,
    previous: Option<Regime>,
) -> Vec<String> {
    let prices: Vec<&AssetMetrics> = assets.iter().filter(|a| !a.is_level()).collect();
    let mut sentences = Vec::new();

    // 1. A change of regime since the last snapshot.
    if let (Some(before), Some(now)) = (previous, regime.regime)
        && before != now
    {
        sentences.push(format!(
            "The overall regime moved from {} to {} since the previous update.",
            before.label(),
            now.label()
        ));
    }

    // 2. Unusual daily moves, the largest first.
    let mut unusual: Vec<&AssetMetrics> = prices
        .iter()
        .copied()
        .filter(|a| a.has_unusual_move())
        .collect();
    unusual.sort_by(|a, b| {
        let z = |m: &AssetMetrics| m.move_z.unwrap_or(0.0).abs();
        z(b).total_cmp(&z(a))
    });
    for asset in unusual.iter().take(MAX_UNUSUAL) {
        if let (Some(z), Some(day), Some(date)) = (asset.move_z, asset.returns.day, asset.last_date)
        {
            sentences.push(format!(
                "{} moved {} on {}, a {:.1}-sigma move compared with a typical day of the last year.",
                asset.name,
                format_signed_percent(day, 1),
                format_date(date),
                z.abs()
            ));
        }
    }

    // 3. Volatility extremes, high then low.
    let with_vol: Vec<(&AssetMetrics, f64)> = prices
        .iter()
        .filter_map(|a| a.vol_percentile.map(|p| (*a, p)))
        .collect();
    let total = with_vol.len();
    let mut high: Vec<(&AssetMetrics, f64)> = with_vol
        .iter()
        .copied()
        .filter(|(_, p)| *p >= HIGH_PERCENTILE)
        .collect();
    high.sort_by(|a, b| b.1.total_cmp(&a.1));
    if let Some((top, p)) = high.first() {
        sentences.push(if high.len() == 1 {
            format!(
                "{} volatility is at the {} percentile of the last {PERCENTILE_YEARS} years.",
                top.name,
                percentile_ordinal(*p)
            )
        } else {
            format!(
                "Volatility is in the top 10% of the last {PERCENTILE_YEARS} years for {} of {total} assets, highest for {} ({} percentile).",
                high.len(),
                top.name,
                percentile_ordinal(*p)
            )
        });
    }
    let mut low: Vec<(&AssetMetrics, f64)> = with_vol
        .iter()
        .copied()
        .filter(|(_, p)| *p <= LOW_PERCENTILE)
        .collect();
    low.sort_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((bottom, p)) = low.first() {
        sentences.push(if low.len() == 1 {
            format!(
                "{} volatility is unusually low, at the {} percentile of the last {PERCENTILE_YEARS} years.",
                bottom.name,
                percentile_ordinal(*p)
            )
        } else {
            format!(
                "Volatility is in the bottom 10% of the last {PERCENTILE_YEARS} years for {} of {total} assets, lowest for {} ({} percentile).",
                low.len(),
                bottom.name,
                percentile_ordinal(*p)
            )
        });
    }

    // 4. The regime and the values behind it.
    sentences.push(regime_sentence(regime));

    // 5. Drawdowns: the deepest one, and the asset closest to its high.
    let mut by_drawdown: Vec<(&AssetMetrics, f64)> = prices
        .iter()
        .filter_map(|a| a.drawdown.map(|d| (*a, d.current)))
        .collect();
    by_drawdown.sort_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((deepest, dd)) = by_drawdown.first()
        && *dd <= NOTABLE_DRAWDOWN
    {
        sentences.push(format!(
            "The deepest drawdown belongs to {}, {} below its all-time high.",
            deepest.name,
            format_percent(-dd, 1)
        ));
    }
    if let Some((closest, dd)) = by_drawdown.last() {
        sentences.push(if *dd >= 0.0 {
            format!("{} closed at an all-time high.", closest.name)
        } else {
            format!(
                "Closest to its all-time high: {}, {} below it.",
                closest.name,
                format_percent(-dd, 1)
            )
        });
    }

    // 6. The month's strongest and weakest returns.
    let mut by_month: Vec<(&AssetMetrics, f64)> = prices
        .iter()
        .filter_map(|a| a.returns.month.map(|r| (*a, r)))
        .collect();
    by_month.sort_by(|a, b| b.1.total_cmp(&a.1));
    if let (Some((best, rb)), Some((worst, rw))) = (by_month.first(), by_month.last())
        && by_month.len() >= 2
    {
        sentences.push(format!(
            "Over the last month, {} had the strongest return ({}) and {} the weakest ({}).",
            best.name,
            format_signed_percent(*rb, 1),
            worst.name,
            format_signed_percent(*rw, 1)
        ));
    }

    // Keep the most relevant ones; pad with neutral notes if data is thin.
    sentences.truncate(MAX_SENTENCES);
    let fillers = [
        "All figures are descriptive and based on daily closing prices.",
        "The methodology page explains how each number is computed.",
    ];
    for filler in fillers {
        if sentences.len() >= MIN_SENTENCES {
            break;
        }
        sentences.push(filler.to_string());
    }
    sentences
}

fn regime_sentence(regime: &RegimeAssessment) -> String {
    let Some(label) = regime.regime.map(Regime::label) else {
        return "There is not enough data yet to assess the overall regime.".to_string();
    };
    let mut parts = Vec::new();
    if regime.breadth.is_some() {
        let (above, total) = (regime.risk_above, regime.risk_total);
        parts.push(if above == 1 {
            format!("{above} of {total} risk assets is above its {SMA_LONG}-session average")
        } else {
            format!("{above} of {total} risk assets are above their {SMA_LONG}-session average")
        });
    }
    if let Some(v) = regime.volatility {
        parts.push(format!(
            "the median volatility percentile is {}",
            format_number(v.value, 0)
        ));
    }
    if let Some(v) = regime.vix {
        parts.push(format!(
            "the VIX is at its {} percentile",
            percentile_ordinal(v.value)
        ));
    }
    format!(
        "Overall, the market regime is {label}: {}.",
        join_and(&parts)
    )
}

/// The first forbidden expression found in `text`, if any. Words are
/// compared whole and in lowercase, so "Buy" matches but "buyer" does not.
pub fn find_forbidden(text: &str) -> Option<&'static str> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let normalized = format!(" {} ", words.join(" "));
    FORBIDDEN
        .iter()
        .find(|expression| normalized.contains(&format!(" {expression} ")))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AnalyzedAsset, analyze, blank_metrics};
    use crate::config::{AssetKind, load_config};
    use crate::data::read_csv;
    use crate::metrics::DrawdownStats;
    use crate::regime::assess;
    use chrono::NaiveDate;
    use std::path::Path;

    const MARKET: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/market");

    /// Loads the fixture market: a small assets file and its price CSVs.
    fn fixture_assets() -> Vec<AnalyzedAsset> {
        let dir = Path::new(MARKET);
        let config = load_config(&dir.join("assets.toml")).unwrap();
        config
            .assets
            .iter()
            .map(|asset| {
                let series = read_csv(&dir.join(format!("{}.csv", asset.id))).unwrap();
                AnalyzedAsset {
                    metrics: analyze(asset, &series, false),
                    series,
                }
            })
            .collect()
    }

    /// Compares `actual` with a stored file. Run the tests with
    /// `PULSO_UPDATE_SNAPSHOTS=1` to (re)write the expected files after a
    /// deliberate change, then review the diff in git.
    fn assert_snapshot(name: &str, actual: &str) {
        let path = Path::new(MARKET).join(name);
        if std::env::var_os("PULSO_UPDATE_SNAPSHOTS").is_some() {
            std::fs::write(&path, actual).unwrap();
            return;
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "missing {}; run with PULSO_UPDATE_SNAPSHOTS=1",
                path.display()
            )
        });
        assert_eq!(
            actual, expected,
            "{name} changed; if intended, update the snapshot"
        );
    }

    #[test]
    fn summary_snapshot() {
        let assets = fixture_assets();
        let metrics: Vec<AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();
        let regime = assess(&metrics);
        let summary = summarize(&metrics, &regime, Some(Regime::Normal));
        assert_snapshot("expected_summary.txt", &(summary.join("\n") + "\n"));
    }

    #[test]
    fn regime_snapshot() {
        let assets = fixture_assets();
        let metrics: Vec<AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();
        let regime = assess(&metrics);
        let json = serde_json::to_string_pretty(&regime).unwrap();
        assert_snapshot("expected_regime.json", &(json + "\n"));
    }

    #[test]
    fn fixture_summary_has_3_to_6_sentences() {
        let assets = fixture_assets();
        let metrics: Vec<AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();
        let summary = summarize(&metrics, &assess(&metrics), None);
        assert!((MIN_SENTENCES..=MAX_SENTENCES).contains(&summary.len()));
    }

    /// A metrics set built by hand to trigger every kind of sentence.
    fn extreme_assets(z: f64, vol: f64, dd: f64, month: f64) -> Vec<AssetMetrics> {
        let day = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        (0..4)
            .map(|i| {
                let kind = if i == 3 {
                    AssetKind::Crypto
                } else {
                    AssetKind::Index
                };
                let mut m = blank_metrics(&format!("asset{i}"), kind);
                m.last_date = Some(day);
                m.last_close = Some(100.0);
                m.sma_long = Some(if i % 2 == 0 { 90.0 } else { 110.0 });
                m.move_z = Some(z * (i as f64 + 1.0) / 2.0);
                m.returns.day = Some(z / 100.0);
                m.returns.month = Some(month * (i as f64 - 1.5));
                m.vol_percentile = Some((vol + i as f64 * 3.0).min(100.0));
                m.drawdown = Some(DrawdownStats {
                    current: dd * i as f64 / 3.0,
                    max: dd,
                    peak_date: day,
                    days_since_peak: 0,
                });
                m
            })
            .chain(std::iter::once({
                let mut vix = blank_metrics("vix", AssetKind::LevelIndicator);
                vix.level_percentile = Some(vol);
                vix
            }))
            .collect()
    }

    #[test]
    fn never_uses_prescriptive_language() {
        let mut texts = Vec::new();
        let assets = fixture_assets();
        let metrics: Vec<AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();
        for previous in [None, Some(Regime::Calm), Some(Regime::Stressed)] {
            texts.push(summarize(&metrics, &assess(&metrics), previous));
        }
        // Calm and stressed extremes, up and down moves, every regime change.
        for (z, vol, dd, month) in [
            (3.5, 99.0, -0.6, 0.2),
            (-4.0, 2.0, 0.0, -0.3),
            (0.5, 50.0, -0.05, 0.01),
            (-2.1, 92.0, -0.35, -0.1),
        ] {
            let m = extreme_assets(z, vol, dd, month);
            for previous in [
                Regime::Calm,
                Regime::Normal,
                Regime::Tense,
                Regime::Stressed,
            ] {
                texts.push(summarize(&m, &assess(&m), Some(previous)));
            }
        }
        texts.push(summarize(&[], &assess(&[]), None));

        for summary in &texts {
            assert!(
                (MIN_SENTENCES..=MAX_SENTENCES).contains(&summary.len()),
                "{summary:?}"
            );
            for sentence in summary {
                assert_eq!(find_forbidden(sentence), None, "prescriptive: {sentence}");
            }
        }
    }

    #[test]
    fn forbidden_words_are_detected() {
        assert_eq!(
            find_forbidden("Now is a good time to BUY gold."),
            Some("buy")
        );
        assert_eq!(find_forbidden("A great opportunity."), Some("opportunity"));
        assert_eq!(
            find_forbidden("You should look at bonds"),
            Some("you should")
        );
        assert_eq!(find_forbidden("We recommend caution"), Some("we recommend"));
        // Whole words only: these are fine.
        assert_eq!(find_forbidden("Buyers and sellers met."), None);
        assert_eq!(find_forbidden("The market sold off."), None);
    }

    #[test]
    fn ordinals() {
        let cases = [
            (1, "1st"),
            (2, "2nd"),
            (3, "3rd"),
            (4, "4th"),
            (11, "11th"),
            (12, "12th"),
            (13, "13th"),
            (21, "21st"),
            (22, "22nd"),
            (82, "82nd"),
            (100, "100th"),
            (111, "111th"),
        ];
        for (n, expected) in cases {
            assert_eq!(ordinal(n), expected);
        }
    }

    #[test]
    fn join_and_lists() {
        let parts: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(join_and(&parts[..1]), "a");
        assert_eq!(join_and(&parts[..2]), "a and b");
        assert_eq!(join_and(&parts), "a, b and c");
    }

    #[test]
    fn regime_change_comes_first() {
        let m = extreme_assets(0.5, 95.0, -0.2, 0.1);
        let summary = summarize(&m, &assess(&m), Some(Regime::Calm));
        assert!(summary[0].starts_with("The overall regime moved from Calm to"));
    }
}
