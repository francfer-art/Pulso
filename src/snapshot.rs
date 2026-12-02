//! Daily snapshots: `data/snapshots/YYYY-MM-DD.json` with the day's metrics,
//! regime and summary. They make it possible to describe changes ("the
//! regime moved from Normal to Tense") and, in the future, to chart how the
//! metrics evolved.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::analysis::AssetMetrics;
use crate::regime::{Regime, RegimeAssessment};

/// What is written for each day. It borrows the data instead of copying it.
#[derive(Serialize)]
struct SnapshotOut<'a> {
    date: NaiveDate,
    regime: &'a RegimeAssessment,
    summary: &'a [String],
    assets: &'a [AssetMetrics],
}

/// The part of an old snapshot that is read back.
#[derive(Deserialize)]
struct SnapshotIn {
    regime: RegimeAssessment,
}

fn snapshots_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("snapshots")
}

/// Writes (or overwrites) the snapshot of `date`. The content only depends
/// on the data, so rebuilding the same day produces an identical file.
pub fn write_snapshot(
    data_dir: &Path,
    date: NaiveDate,
    regime: &RegimeAssessment,
    summary: &[String],
    assets: &[AssetMetrics],
) -> io::Result<PathBuf> {
    let snapshot = SnapshotOut {
        date,
        regime,
        summary,
        assets,
    };
    let json = serde_json::to_string_pretty(&snapshot).map_err(io::Error::other)?;
    let dir = snapshots_dir(data_dir);
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{date}.json"));
    fs::write(&path, json + "\n")?;
    Ok(path)
}

/// Writes (or overwrites) the strategy lab's record of the day as
/// `data/lab/YYYY-MM-DD.json`. It only depends on the data, so rebuilding
/// the same day produces an identical file (no timings inside).
pub fn write_lab_record(
    data_dir: &Path,
    record: &crate::lab::record::LabRecord,
) -> io::Result<PathBuf> {
    let json = serde_json::to_string_pretty(record).map_err(io::Error::other)?;
    let dir = data_dir.join("lab");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", record.date));
    fs::write(&path, json + "\n")?;
    Ok(path)
}

/// The regime of the most recent snapshot strictly before `date`, if any.
pub fn previous_regime(data_dir: &Path, date: NaiveDate) -> Option<(NaiveDate, Regime)> {
    let entries = fs::read_dir(snapshots_dir(data_dir)).ok()?;
    let previous_date = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name();
            let stem = name.to_str()?.strip_suffix(".json")?;
            NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
        })
        .filter(|&d| d < date)
        .max()?;

    let path = snapshots_dir(data_dir).join(format!("{previous_date}.json"));
    let text = fs::read_to_string(&path).ok()?;
    match serde_json::from_str::<SnapshotIn>(&text) {
        Ok(snapshot) => snapshot.regime.regime.map(|r| (previous_date, r)),
        Err(err) => {
            eprintln!("warning: ignoring {}: {err}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::blank_metrics;
    use crate::config::AssetKind;
    use crate::regime::assess;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn assessment(regime: Regime) -> RegimeAssessment {
        let mut a = assess(&[]);
        a.regime = Some(regime);
        a.score = Some(1.0);
        a
    }

    #[test]
    fn finds_the_latest_earlier_snapshot() {
        let dir = std::env::temp_dir().join(format!("pulso-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let assets = [blank_metrics("a", AssetKind::Index)];
        let summary = [String::from("Hello.")];

        write_snapshot(
            &dir,
            date("2026-11-25"),
            &assessment(Regime::Calm),
            &summary,
            &assets,
        )
        .unwrap();
        write_snapshot(
            &dir,
            date("2026-11-26"),
            &assessment(Regime::Tense),
            &summary,
            &assets,
        )
        .unwrap();
        write_snapshot(
            &dir,
            date("2026-11-27"),
            &assessment(Regime::Stressed),
            &summary,
            &assets,
        )
        .unwrap();
        fs::write(dir.join("snapshots").join("notes.txt"), "ignored").unwrap();

        assert_eq!(
            previous_regime(&dir, date("2026-11-27")),
            Some((date("2026-11-26"), Regime::Tense))
        );
        assert_eq!(previous_regime(&dir, date("2026-11-25")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_snapshots_folder_means_no_previous_regime() {
        assert_eq!(
            previous_regime(Path::new("does/not/exist"), date("2026-01-01")),
            None
        );
    }
}
