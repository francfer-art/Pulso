//! `pulso update`: incremental download of every configured asset.
//!
//! For each asset: read the stored CSV (if any), ask the provider for the
//! days after it (plus a small overlap), merge, validate and write it back.
//! One asset failing never stops the others; the outcome of every asset is
//! recorded in `data/status.json` so the website can flag stale data.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Asset, AssetKind, Config};
use crate::data::source::{PriceSource, RetryPolicy, SourceError, fetch_with_retry};
use crate::data::{self, DataError, Jump, Series};
use crate::format::format_signed_percent;

/// Re-download this many calendar days before the last stored date. This
/// picks up late corrections and replaces provisional closes (Bitcoin's
/// "today" bar is still moving when the daily job runs).
const OVERLAP_DAYS: u64 = 10;

/// If the provider now reports a day we already had at a price this much
/// different, it has rescaled its whole history: Yahoo adjusts past prices
/// after a stock split (a 10-for-1 split divides every old close by 10).
/// Merging would then mix two scales, so the full history is downloaded again.
const RESCALE_TOLERANCE: f64 = 0.10;

/// 13-week US Treasury bill yield, in percent per year: the lab's cash rate.
pub const CASH_YIELD_TICKER: &str = "^IRX";
/// Key of the cash yield in the lab's part of `data/status.json`.
const CASH_YIELD_KEY: &str = "cash_yield";

/// Pause between two assets, to be gentle with the provider.
pub const PAUSE_BETWEEN_ASSETS: Duration = Duration::from_secs(1);

/// First date requested for an asset with no stored history: in practice,
/// "everything the provider has".
fn full_history_start() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or(NaiveDate::MIN)
}

/// Where the price history of an asset is stored.
pub fn prices_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("prices").join(format!("{id}.csv"))
}

/// Where the strategy lab's dividend-adjusted history of an asset is stored.
pub fn total_return_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("total_return").join(format!("{id}.csv"))
}

/// Where the cash yield (`^IRX`, percent per year) is stored.
pub fn cash_yield_path(data_dir: &Path) -> PathBuf {
    data_dir.join("cash_yield.csv")
}

fn status_path(data_dir: &Path) -> PathBuf {
    data_dir.join("status.json")
}

/// Outcome of the last `update`, saved as `data/status.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub updated_at: Option<DateTime<Utc>>,
    pub source: String,
    /// One entry per asset id, kept sorted so the file diffs nicely in git.
    pub assets: BTreeMap<String, AssetStatus>,
    /// The strategy lab's data: one entry per lab asset, plus the cash yield.
    /// `default` lets older status files without this field still load.
    #[serde(default)]
    pub lab: BTreeMap<String, AssetStatus>,
}

/// Outcome of the last update of one asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetStatus {
    pub ok: bool,
    pub last_date: Option<NaiveDate>,
    pub error: Option<String>,
}

/// Reads `data/status.json`. A missing or unreadable file just means "no
/// information", so it returns an empty status instead of an error.
pub fn read_status(data_dir: &Path) -> UpdateStatus {
    let path = status_path(data_dir);
    let Ok(text) = fs::read_to_string(&path) else {
        return UpdateStatus::default();
    };
    match serde_json::from_str(&text) {
        Ok(status) => status,
        Err(err) => {
            eprintln!("warning: ignoring {}: {err}", path.display());
            UpdateStatus::default()
        }
    }
}

/// Writes `data/status.json`.
pub fn write_status(data_dir: &Path, status: &UpdateStatus) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(status).map_err(std::io::Error::other)?;
    fs::create_dir_all(data_dir)?;
    fs::write(status_path(data_dir), json + "\n")
}

/// Why updating one asset failed.
#[derive(Debug)]
pub enum UpdateError {
    /// The stored file or the merged result is invalid.
    Data(DataError),
    /// The provider could not deliver.
    Source(SourceError),
    /// The provider returned nothing and there is no stored history either.
    NoData,
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            UpdateError::Data(err) => write!(f, "{err}"),
            UpdateError::Source(err) => write!(f, "{err}"),
            UpdateError::NoData => write!(f, "the provider returned no data"),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<DataError> for UpdateError {
    fn from(err: DataError) -> UpdateError {
        UpdateError::Data(err)
    }
}

impl From<SourceError> for UpdateError {
    fn from(err: SourceError) -> UpdateError {
        UpdateError::Source(err)
    }
}

/// What a successful update of one asset did.
#[derive(Debug)]
pub struct AssetUpdate {
    pub new_rows: usize,
    pub total_rows: usize,
    pub last_date: Option<NaiveDate>,
    /// Suspicious daily moves in the freshly downloaded range.
    pub jumps: Vec<Jump>,
    /// The provider had rescaled the history (split), so it was replaced.
    pub rescaled: bool,
}

/// Whether the oldest downloaded day that was already stored disagrees with
/// the stored close by more than [`RESCALE_TOLERANCE`]. The oldest one is
/// used because recent closes may legitimately change (provisional bars).
fn history_was_rescaled(stored: &Series, fetched: &Series) -> bool {
    fetched
        .dates()
        .iter()
        .zip(fetched.closes())
        // Dates are sorted, so a binary search finds the stored day (bsearch in C).
        .find_map(|(date, &new)| {
            let i = stored.dates().binary_search(date).ok()?;
            let old = stored.closes()[i];
            Some((new / old - 1.0).abs() > RESCALE_TOLERANCE)
        })
        .unwrap_or(false)
}

/// Downloads what is missing for one asset and saves the merged history.
/// On any error nothing is written, so the stored file is never damaged.
pub fn update_asset(
    source: &dyn PriceSource,
    asset: &Asset,
    data_dir: &Path,
    today: NaiveDate,
    policy: RetryPolicy,
) -> Result<AssetUpdate, UpdateError> {
    let path = prices_path(data_dir, &asset.id);
    let stored = if path.exists() {
        data::read_csv(&path)?
    } else {
        Series::empty()
    };
    // Refuse to build on top of a broken history.
    data::validate(&stored)?;

    let mut from = match stored.last() {
        Some((last_date, _)) => last_date
            .checked_sub_days(Days::new(OVERLAP_DAYS))
            .unwrap_or(last_date),
        None => full_history_start(),
    };
    let mut fetched = fetch_with_retry(source, &asset.ticker, from, today, policy)?;
    if stored.is_empty() && fetched.is_empty() {
        return Err(UpdateError::NoData);
    }

    let rescaled = history_was_rescaled(&stored, &fetched);
    let merged = if rescaled {
        // Start over: the new full history replaces the stored one.
        from = full_history_start();
        fetched = fetch_with_retry(source, &asset.ticker, from, today, policy)?;
        data::merge(&Series::empty(), &fetched)
    } else {
        data::merge(&stored, &fetched)
    };
    let jumps = data::validate(&merged)?
        .into_iter()
        .filter(|jump| jump.date >= from) // only warn about new data
        // A level like the VIX routinely moves 30-50% in a day: not suspicious.
        .filter(|_| asset.kind != AssetKind::LevelIndicator)
        .collect();
    data::write_csv(&path, &merged)?;

    Ok(AssetUpdate {
        new_rows: merged.len().saturating_sub(stored.len()),
        total_rows: merged.len(),
        last_date: merged.last().map(|(date, _)| date),
        jumps,
        rescaled,
    })
}

/// Updates every configured asset, printing progress, and returns the status
/// to save. Assets are processed one by one with a pause in between.
pub fn update_all(
    source: &dyn PriceSource,
    config: &Config,
    data_dir: &Path,
    now: DateTime<Utc>,
    policy: RetryPolicy,
    pause: Duration,
) -> UpdateStatus {
    let today = now.date_naive();
    let mut status = UpdateStatus {
        updated_at: Some(now),
        source: source.name().to_string(),
        assets: BTreeMap::new(),
        lab: BTreeMap::new(),
    };

    for (index, asset) in config.assets.iter().enumerate() {
        if index > 0 {
            thread::sleep(pause);
        }
        let entry = match update_asset(source, asset, data_dir, today, policy) {
            Ok(update) => {
                let last = update.last_date.map(|d| d.to_string()).unwrap_or_default();
                println!(
                    "  {:<12} ok      +{} rows ({} total, last {last})",
                    asset.id, update.new_rows, update.total_rows
                );
                if update.rescaled {
                    println!(
                        "  {:<12} note: the provider rescaled past prices (a split?); history downloaded again",
                        asset.id
                    );
                }
                for jump in &update.jumps {
                    eprintln!(
                        "  {:<12} warning: {} moved {} in one day; check for a data error",
                        asset.id,
                        jump.date,
                        format_signed_percent(jump.change, 1)
                    );
                }
                AssetStatus {
                    ok: true,
                    last_date: update.last_date,
                    error: None,
                }
            }
            Err(err) => {
                eprintln!("  {:<12} FAILED  {err}", asset.id);
                // Keep pointing at whatever history is already stored.
                let stored_last = data::read_csv(&prices_path(data_dir, &asset.id))
                    .ok()
                    .and_then(|series| series.last())
                    .map(|(date, _)| date);
                AssetStatus {
                    ok: false,
                    last_date: stored_last,
                    error: Some(err.to_string()),
                }
            }
        };
        status.assets.insert(asset.id.clone(), entry);
    }
    status
}

// --- Strategy lab data ----------------------------------------------------------

/// What the values of a series are, which decides how they are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Values {
    /// Prices: must be positive.
    Prices,
    /// Interest rates: may be zero or negative (T-bills in March 2020).
    Rates,
}

/// Downloads the whole history of `ticker` and replaces the file at `path`.
/// On any error nothing is written.
fn refresh_full(
    source: &dyn PriceSource,
    ticker: &str,
    path: &Path,
    values: Values,
    today: NaiveDate,
    policy: RetryPolicy,
) -> Result<AssetStatus, UpdateError> {
    let series = fetch_with_retry(source, ticker, full_history_start(), today, policy)?;
    if series.is_empty() {
        return Err(UpdateError::NoData);
    }
    match values {
        Values::Prices => {
            data::validate(&series)?;
        }
        Values::Rates => data::validate_dates(&series)?,
    }
    data::write_csv(path, &series)?;
    Ok(AssetStatus {
        ok: true,
        last_date: series.last().map(|(date, _)| date),
        error: None,
    })
}

/// Downloads the strategy lab's data: the dividend-adjusted history of every
/// asset with a `lab_ticker`, and the cash yield.
///
/// Adjusted closes are rescaled after every dividend (each one shifts the
/// whole past a little), so they cannot be extended day by day like the raw
/// closes: the full history is downloaded again every time. It is one
/// request per asset either way.
pub fn update_lab_data(
    source: &dyn PriceSource,
    config: &Config,
    data_dir: &Path,
    today: NaiveDate,
    policy: RetryPolicy,
    pause: Duration,
) -> BTreeMap<String, AssetStatus> {
    // (status key, ticker, file, kind of values)
    let mut jobs: Vec<(String, String, PathBuf, Values)> = config
        .assets
        .iter()
        .filter_map(|asset| {
            let ticker = asset.lab_ticker.clone()?;
            let path = total_return_path(data_dir, &asset.id);
            Some((asset.id.clone(), ticker, path, Values::Prices))
        })
        .collect();
    jobs.push((
        CASH_YIELD_KEY.to_string(),
        CASH_YIELD_TICKER.to_string(),
        cash_yield_path(data_dir),
        Values::Rates,
    ));

    let mut statuses = BTreeMap::new();
    for (index, (key, ticker, path, values)) in jobs.into_iter().enumerate() {
        if index > 0 {
            thread::sleep(pause);
        }
        let status = match refresh_full(source, &ticker, &path, values, today, policy) {
            Ok(status) => {
                let last = status.last_date.map(|d| d.to_string()).unwrap_or_default();
                println!("  {key:<12} ok      {ticker} (last {last})");
                status
            }
            Err(err) => {
                eprintln!("  {key:<12} FAILED  {ticker}: {err}");
                AssetStatus {
                    ok: false,
                    // Whatever is stored stays as it was.
                    last_date: data::read_csv(&path)
                        .ok()
                        .and_then(|s| s.last())
                        .map(|l| l.0),
                    error: Some(err.to_string()),
                }
            }
        };
        statuses.insert(key, status);
    }
    statuses
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    /// A fake provider that serves a fixed list of closes (or always fails)
    /// and remembers the start date of the last request.
    struct FakeSource {
        rows: Vec<(NaiveDate, f64)>,
        fail: bool,
        last_from: Cell<Option<NaiveDate>>,
    }

    impl FakeSource {
        fn new(rows: &[(&str, f64)]) -> FakeSource {
            FakeSource {
                rows: rows.iter().map(|(d, c)| (date(d), *c)).collect(),
                fail: false,
                last_from: Cell::new(None),
            }
        }
    }

    impl PriceSource for FakeSource {
        fn name(&self) -> &str {
            "Fake"
        }

        fn daily_closes(
            &self,
            _ticker: &str,
            from: NaiveDate,
            to: NaiveDate,
        ) -> Result<Series, SourceError> {
            self.last_from.set(Some(from));
            if self.fail {
                return Err(SourceError::NotFound("X".into()));
            }
            let rows: Vec<_> = self
                .rows
                .iter()
                .filter(|(d, _)| *d >= from && *d <= to)
                .collect();
            Ok(Series::new(
                rows.iter().map(|r| r.0).collect(),
                rows.iter().map(|r| r.1).collect(),
            )
            .unwrap())
        }
    }

    fn asset(id: &str) -> Asset {
        let text =
            format!("[[asset]]\nid = \"{id}\"\nname = \"N\"\nticker = \"T\"\nkind = \"index\"\n");
        let config: Config = toml::from_str(&text).unwrap();
        config.assets[0].clone()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pulso-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    const NO_WAIT: RetryPolicy = RetryPolicy {
        attempts: 1,
        base_delay: Duration::ZERO,
    };

    #[test]
    fn first_update_downloads_full_history_then_increments() {
        let dir = temp_dir("incremental");
        let a = asset("x");
        let mut source = FakeSource::new(&[("2026-01-02", 100.0), ("2026-01-05", 101.0)]);

        let first = update_asset(&source, &a, &dir, date("2026-01-05"), NO_WAIT).unwrap();
        assert_eq!(first.new_rows, 2);
        assert_eq!(source.last_from.get(), Some(full_history_start()));

        // Next day: the provider corrects Jan 5 and adds Jan 6.
        source.rows = vec![
            (date("2026-01-02"), 100.0),
            (date("2026-01-05"), 101.5),
            (date("2026-01-06"), 102.0),
        ];
        let second = update_asset(&source, &a, &dir, date("2026-01-06"), NO_WAIT).unwrap();
        assert_eq!(second.new_rows, 1);
        assert_eq!(second.last_date, Some(date("2026-01-06")));
        // Only the last days (with overlap) were requested.
        assert_eq!(source.last_from.get(), Some(date("2025-12-26")));

        let stored = data::read_csv(&prices_path(&dir, "x")).unwrap();
        assert_eq!(stored.closes(), [100.0, 101.5, 102.0]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rescaled_history_is_downloaded_again() {
        let dir = temp_dir("rescaled");
        let a = asset("x");
        let mut source = FakeSource::new(&[("2026-01-02", 1000.0), ("2026-01-05", 1010.0)]);
        update_asset(&source, &a, &dir, date("2026-01-05"), NO_WAIT).unwrap();

        // A 10-for-1 split: the provider divides every past close by 10.
        source.rows = vec![
            (date("2026-01-02"), 100.0),
            (date("2026-01-05"), 101.0),
            (date("2026-01-06"), 102.0),
        ];
        let update = update_asset(&source, &a, &dir, date("2026-01-06"), NO_WAIT).unwrap();
        assert!(update.rescaled);
        assert_eq!(source.last_from.get(), Some(full_history_start()));

        let stored = data::read_csv(&prices_path(&dir, "x")).unwrap();
        assert_eq!(stored.closes(), [100.0, 101.0, 102.0]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn small_corrections_are_not_a_rescale() {
        let old = Series::new(
            vec![date("2026-01-02"), date("2026-01-05")],
            vec![100.0, 101.0],
        );
        let new = Series::new(vec![date("2026-01-05")], vec![101.5]);
        assert!(!history_was_rescaled(&old.unwrap(), &new.unwrap()));
        // Nothing in common (first download): not a rescale either.
        let empty = Series::empty();
        let fresh = Series::new(vec![date("2026-01-05")], vec![50.0]).unwrap();
        assert!(!history_was_rescaled(&empty, &fresh));
    }

    #[test]
    fn failure_leaves_stored_file_untouched() {
        let dir = temp_dir("failure");
        let a = asset("x");
        let good = FakeSource::new(&[("2026-01-02", 100.0)]);
        update_asset(&good, &a, &dir, date("2026-01-02"), NO_WAIT).unwrap();

        let mut bad = FakeSource::new(&[]);
        bad.fail = true;
        assert!(update_asset(&bad, &a, &dir, date("2026-01-05"), NO_WAIT).is_err());

        let stored = data::read_csv(&prices_path(&dir, "x")).unwrap();
        assert_eq!(stored.closes(), [100.0]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_download_is_not_written() {
        let dir = temp_dir("invalid");
        let source = FakeSource::new(&[("2026-01-02", 100.0), ("2026-01-05", -1.0)]);
        let err =
            update_asset(&source, &asset("x"), &dir, date("2026-01-05"), NO_WAIT).unwrap_err();
        assert!(matches!(
            err,
            UpdateError::Data(DataError::NonPositiveClose { .. })
        ));
        assert!(!prices_path(&dir, "x").exists());
    }

    #[test]
    fn nothing_at_all_is_no_data() {
        let dir = temp_dir("nodata");
        let source = FakeSource::new(&[]);
        let err =
            update_asset(&source, &asset("x"), &dir, date("2026-01-05"), NO_WAIT).unwrap_err();
        assert!(matches!(err, UpdateError::NoData));
    }

    #[test]
    fn update_all_records_failures_without_stopping() {
        let dir = temp_dir("all");
        let text = "[[asset]]\nid = \"a\"\nname = \"A\"\nticker = \"T\"\nkind = \"index\"\n\
                    [[asset]]\nid = \"b\"\nname = \"B\"\nticker = \"T\"\nkind = \"index\"\n";
        let config: Config = toml::from_str(text).unwrap();
        let mut source = FakeSource::new(&[]);
        source.fail = true;

        let now = "2026-01-05T22:30:00Z".parse::<DateTime<Utc>>().unwrap();
        let status = update_all(&source, &config, &dir, now, NO_WAIT, Duration::ZERO);
        assert_eq!(status.assets.len(), 2);
        assert!(status.assets.values().all(|s| !s.ok && s.error.is_some()));

        write_status(&dir, &status).unwrap();
        let back = read_status(&dir);
        assert_eq!(back.updated_at, Some(now));
        assert_eq!(back.source, "Fake");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lab_data_is_downloaded_in_full_for_lab_assets_only() {
        let dir = temp_dir("lab");
        let text = "[[asset]]\nid = \"a\"\nname = \"A\"\nticker = \"T\"\nkind = \"index\"\nlab_ticker = \"TR\"\n\
                    [[asset]]\nid = \"b\"\nname = \"B\"\nticker = \"T\"\nkind = \"index\"\n";
        let config: Config = toml::from_str(text).unwrap();
        // Yields may be negative (T-bills in March 2020): still accepted.
        let source = FakeSource::new(&[("2020-03-24", -0.03), ("2020-03-25", 0.02)]);

        // Prices must be positive, so the asset fails while the yield is stored.
        let statuses = update_lab_data(
            &source,
            &config,
            &dir,
            date("2020-03-25"),
            NO_WAIT,
            Duration::ZERO,
        );
        assert_eq!(statuses.len(), 2, "one lab asset plus the cash yield");
        assert!(!statuses["a"].ok);
        assert!(statuses[CASH_YIELD_KEY].ok);
        assert_eq!(source.last_from.get(), Some(full_history_start()));
        let yields = data::read_csv(&cash_yield_path(&dir)).unwrap();
        assert_eq!(yields.closes(), [-0.03, 0.02]);
        assert!(!total_return_path(&dir, "a").exists());
        assert!(!total_return_path(&dir, "b").exists());

        // With valid prices the asset's history is written.
        let good = FakeSource::new(&[("2020-03-24", 100.0), ("2020-03-25", 101.0)]);
        let statuses = update_lab_data(
            &good,
            &config,
            &dir,
            date("2020-03-25"),
            NO_WAIT,
            Duration::ZERO,
        );
        assert!(statuses["a"].ok);
        let stored = data::read_csv(&total_return_path(&dir, "a")).unwrap();
        assert_eq!(stored.closes(), [100.0, 101.0]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_status_is_empty() {
        let status = read_status(Path::new("does/not/exist"));
        assert!(status.assets.is_empty());
    }
}
