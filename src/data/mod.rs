//! Price data: the `Series` type, CSV reading and writing, validation and
//! date alignment between assets.

pub mod source;
pub mod yahoo;

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;

/// Daily closing prices of one asset, oldest first.
///
/// `dates()[i]` is the trading day of `closes()[i]`. The fields are private
/// so the only way to build a `Series` is through [`Series::new`], which
/// guarantees that both vectors have the same length.
#[derive(Debug)]
pub struct Series {
    dates: Vec<NaiveDate>,
    closes: Vec<f64>,
}

impl Series {
    /// Builds a series from parallel vectors of dates and closes.
    pub fn new(dates: Vec<NaiveDate>, closes: Vec<f64>) -> Result<Series, DataError> {
        if dates.len() != closes.len() {
            return Err(DataError::LengthMismatch {
                dates: dates.len(),
                closes: closes.len(),
            });
        }
        Ok(Series { dates, closes })
    }

    /// Trading days, oldest first.
    pub fn dates(&self) -> &[NaiveDate] {
        &self.dates
    }

    /// Closing prices, in the same order as [`Series::dates`].
    pub fn closes(&self) -> &[f64] {
        &self.closes
    }

    /// Number of closes.
    pub fn len(&self) -> usize {
        self.closes.len()
    }

    /// True if the series has no closes.
    pub fn is_empty(&self) -> bool {
        self.closes.is_empty()
    }

    /// The most recent date and close, or `None` for an empty series.
    pub fn last(&self) -> Option<(NaiveDate, f64)> {
        Some((*self.dates.last()?, *self.closes.last()?))
    }

    /// An empty series.
    pub fn empty() -> Series {
        Series {
            dates: Vec::new(),
            closes: Vec::new(),
        }
    }
}

/// Everything that can go wrong while loading price data.
#[derive(Debug)]
pub enum DataError {
    /// A file or folder could not be opened or read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The CSV itself is malformed (wrong number of fields, invalid UTF-8...).
    Csv(csv::Error),
    /// The header row is not exactly `date,close`.
    BadHeader { found: String },
    /// A date is not a valid `YYYY-MM-DD`.
    BadDate { line: usize, value: String },
    /// A close is not a finite number.
    BadClose { line: usize, value: String },
    /// `dates` and `closes` have different lengths.
    LengthMismatch { dates: usize, closes: usize },
    /// A date is earlier than the one before it.
    NotSorted { date: NaiveDate },
    /// The same date appears twice.
    DuplicateDate { date: NaiveDate },
    /// A close is zero or negative.
    NonPositiveClose { date: NaiveDate, value: f64 },
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DataError::Io { path, source } => {
                write!(f, "cannot open {}: {source}", path.display())
            }
            DataError::Csv(err) => write!(f, "malformed CSV: {err}"),
            DataError::BadHeader { found } => {
                write!(f, "expected header 'date,close', found '{found}'")
            }
            DataError::BadDate { line, value } => {
                write!(f, "line {line}: '{value}' is not a YYYY-MM-DD date")
            }
            DataError::BadClose { line, value } => {
                write!(f, "line {line}: '{value}' is not a valid closing price")
            }
            DataError::LengthMismatch { dates, closes } => {
                write!(f, "{dates} dates but {closes} closes")
            }
            DataError::NotSorted { date } => write!(f, "{date} is out of order"),
            DataError::DuplicateDate { date } => write!(f, "{date} appears more than once"),
            DataError::NonPositiveClose { date, value } => {
                write!(f, "{date}: close {value} is not positive")
            }
        }
    }
}

impl std::error::Error for DataError {}

/// Lets `?` turn a `csv::Error` into a `DataError` automatically.
impl From<csv::Error> for DataError {
    fn from(err: csv::Error) -> DataError {
        DataError::Csv(err)
    }
}

/// Reads a `date,close` CSV file into a [`Series`].
pub fn read_csv(path: &Path) -> Result<Series, DataError> {
    let file = File::open(path).map_err(|source| DataError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse_csv(file)
}

/// Parses `date,close` CSV text from any reader (a file, a byte slice...).
fn parse_csv(input: impl Read) -> Result<Series, DataError> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(input);

    let header: Vec<&str> = reader.headers()?.iter().collect();
    if header != ["date", "close"] {
        return Err(DataError::BadHeader {
            found: header.join(","),
        });
    }

    let mut dates = Vec::new();
    let mut closes = Vec::new();

    for (index, record) in reader.records().enumerate() {
        let record = record?;
        let line = index + 2; // line 1 is the header

        // The reader rejects rows with a different number of fields than the
        // header, so both fields exist; `unwrap_or("")` just avoids a panic path.
        let date_text = record.get(0).unwrap_or("");
        let close_text = record.get(1).unwrap_or("");

        let date =
            NaiveDate::parse_from_str(date_text, "%Y-%m-%d").map_err(|_| DataError::BadDate {
                line,
                value: date_text.to_string(),
            })?;

        // `str::parse` accepts "NaN" and "inf", which are not prices.
        let close = match close_text.parse::<f64>() {
            Ok(value) if value.is_finite() => value,
            _ => {
                return Err(DataError::BadClose {
                    line,
                    value: close_text.to_string(),
                });
            }
        };

        dates.push(date);
        closes.push(close);
    }

    Series::new(dates, closes)
}

/// A daily move larger than [`SUSPICIOUS_JUMP`], possibly a data error.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Jump {
    pub date: NaiveDate,
    /// Simple return from the previous close, e.g. `0.31` for +31%.
    pub change: f64,
}

/// Daily moves above this size (25%) are logged as possible data errors.
pub const SUSPICIOUS_JUMP: f64 = 0.25;

/// Checks that a series is usable: dates strictly increasing (sorted, no
/// duplicates) and every close positive. Returns the suspicious jumps, which
/// are not errors (markets do crash) but deserve a warning in the log.
pub fn validate(series: &Series) -> Result<Vec<Jump>, DataError> {
    validate_dates(series)?;
    let mut jumps = Vec::new();
    for i in 0..series.len() {
        let (date, close) = (series.dates[i], series.closes[i]);
        if close <= 0.0 {
            return Err(DataError::NonPositiveClose { date, value: close });
        }
        if i == 0 {
            continue;
        }
        let change = close / series.closes[i - 1] - 1.0;
        if change.abs() > SUSPICIOUS_JUMP {
            jumps.push(Jump { date, change });
        }
    }
    Ok(jumps)
}

/// Checks only the dates: strictly increasing (sorted, no duplicates). For
/// series whose values may be zero or negative, like interest rates.
pub fn validate_dates(series: &Series) -> Result<(), DataError> {
    for pair in series.dates.windows(2) {
        let (previous, date) = (pair[0], pair[1]);
        if date == previous {
            return Err(DataError::DuplicateDate { date });
        }
        if date < previous {
            return Err(DataError::NotSorted { date });
        }
    }
    Ok(())
}

/// Combines the stored history with freshly downloaded data. When both have
/// the same date, the new value wins (providers sometimes correct the last
/// few closes). The result is sorted by date.
pub fn merge(old: &Series, new: &Series) -> Series {
    // A BTreeMap keeps its keys sorted, so it sorts and deduplicates for us.
    let mut by_date: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    for (&date, &close) in old.dates.iter().zip(&old.closes) {
        by_date.insert(date, close);
    }
    for (&date, &close) in new.dates.iter().zip(&new.closes) {
        by_date.insert(date, close);
    }
    Series {
        dates: by_date.keys().copied().collect(),
        closes: by_date.values().copied().collect(),
    }
}

/// Writes a series as a `date,close` CSV file.
///
/// The text goes to a temporary file first and is then renamed over the
/// target, so a crash halfway never leaves a half-written history behind.
pub fn write_csv(path: &Path, series: &Series) -> Result<(), DataError> {
    let io_error = |source: std::io::Error| DataError::Io {
        path: path.to_path_buf(),
        source,
    };

    let mut text = String::with_capacity(16 + series.len() * 20);
    text.push_str("date,close\n");
    for (date, close) in series.dates.iter().zip(&series.closes) {
        // `{}` prints the shortest text that reads back as exactly the same f64.
        text.push_str(&format!("{date},{close}\n"));
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    let temporary = path.with_extension("csv.tmp");
    fs::write(&temporary, text).map_err(io_error)?;
    fs::rename(&temporary, path).map_err(io_error)?;
    Ok(())
}

/// Keeps only the dates present in every series, so assets that trade on
/// different holidays can be compared day by day. Returns the common dates
/// and, for each input series, its closes on those dates.
pub fn align(series: &[&Series]) -> (Vec<NaiveDate>, Vec<Vec<f64>>) {
    let Some((first, rest)) = series.split_first() else {
        return (Vec::new(), Vec::new());
    };

    // Start from the first series' dates and drop any date another one lacks.
    let mut common: Vec<NaiveDate> = first.dates.clone();
    for other in rest {
        common.retain(|date| other.dates.binary_search(date).is_ok());
    }

    let closes = series
        .iter()
        .map(|s| {
            common
                .iter()
                .filter_map(|date| s.dates.binary_search(date).ok())
                .map(|i| s.closes[i])
                .collect()
        })
        .collect();
    (common, closes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.csv");

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn reads_fixture() {
        let series = read_csv(Path::new(FIXTURE)).unwrap();
        assert_eq!(series.closes().len(), 10);
        assert_eq!(series.dates().len(), 10);
        assert_eq!(series.dates()[0], date("2026-01-02"));
        assert_eq!(series.closes()[0], 100.0);
        assert_eq!(series.dates()[9], date("2026-01-15"));
        assert_eq!(series.closes()[9], 106.1);
    }

    #[test]
    fn trims_whitespace() {
        let series = parse_csv(" date , close \n 2026-01-02 , 1.5 \n".as_bytes()).unwrap();
        assert_eq!(series.closes(), &[1.5]);
    }

    #[test]
    fn header_only_gives_empty_series() {
        let series = parse_csv("date,close\n".as_bytes()).unwrap();
        assert!(series.closes().is_empty());
    }

    #[test]
    fn missing_file_is_io_error() {
        let err = read_csv(Path::new("does/not/exist.csv")).unwrap_err();
        assert!(matches!(err, DataError::Io { .. }));
    }

    #[test]
    fn wrong_header_is_rejected() {
        let err = parse_csv("day,price\n2026-01-02,1.0\n".as_bytes()).unwrap_err();
        assert!(matches!(err, DataError::BadHeader { found } if found == "day,price"));
    }

    #[test]
    fn bad_date_reports_line() {
        let input = "date,close\n2026-01-02,1.0\n02/01/2026,2.0\n";
        let err = parse_csv(input.as_bytes()).unwrap_err();
        assert!(matches!(err, DataError::BadDate { line: 3, .. }));
    }

    #[test]
    fn bad_close_reports_line() {
        let err = parse_csv("date,close\n2026-01-02,abc\n".as_bytes()).unwrap_err();
        assert!(matches!(err, DataError::BadClose { line: 2, .. }));
    }

    #[test]
    fn nan_close_is_rejected() {
        let err = parse_csv("date,close\n2026-01-02,NaN\n".as_bytes()).unwrap_err();
        assert!(matches!(err, DataError::BadClose { line: 2, .. }));
    }

    #[test]
    fn missing_field_is_csv_error() {
        let err = parse_csv("date,close\n2026-01-02\n".as_bytes()).unwrap_err();
        assert!(matches!(err, DataError::Csv(_)));
    }

    #[test]
    fn new_rejects_length_mismatch() {
        let err = Series::new(vec![date("2026-01-02")], vec![]).unwrap_err();
        assert!(matches!(
            err,
            DataError::LengthMismatch {
                dates: 1,
                closes: 0
            }
        ));
    }

    fn series(rows: &[(&str, f64)]) -> Series {
        let dates = rows.iter().map(|(d, _)| date(d)).collect();
        let closes = rows.iter().map(|(_, c)| *c).collect();
        Series::new(dates, closes).unwrap()
    }

    #[test]
    fn validate_accepts_fixture() {
        let fixture = read_csv(Path::new(FIXTURE)).unwrap();
        assert_eq!(validate(&fixture).unwrap(), []);
    }

    #[test]
    fn validate_rejects_duplicates_unsorted_and_non_positive() {
        let dup = series(&[("2026-01-02", 1.0), ("2026-01-02", 2.0)]);
        assert!(matches!(
            validate(&dup),
            Err(DataError::DuplicateDate { .. })
        ));

        let unsorted = series(&[("2026-01-05", 1.0), ("2026-01-02", 2.0)]);
        assert!(matches!(
            validate(&unsorted),
            Err(DataError::NotSorted { .. })
        ));

        let zero = series(&[("2026-01-02", 1.0), ("2026-01-05", 0.0)]);
        assert!(matches!(
            validate(&zero),
            Err(DataError::NonPositiveClose { .. })
        ));
    }

    #[test]
    fn validate_reports_big_jumps() {
        // +30% then -50%: both above 25%. +10% is not.
        let s = series(&[
            ("2026-01-02", 100.0),
            ("2026-01-05", 130.0),
            ("2026-01-06", 65.0),
            ("2026-01-07", 71.5),
        ]);
        let jumps = validate(&s).unwrap();
        assert_eq!(jumps.len(), 2);
        assert_eq!(jumps[0].date, date("2026-01-05"));
        assert!((jumps[0].change - 0.30).abs() < 1e-12);
        assert!((jumps[1].change + 0.50).abs() < 1e-12);
    }

    #[test]
    fn merge_appends_and_new_values_win() {
        let old = series(&[("2026-01-02", 1.0), ("2026-01-05", 2.0)]);
        let new = series(&[("2026-01-05", 2.5), ("2026-01-06", 3.0)]);
        let merged = merge(&old, &new);
        assert_eq!(
            merged.dates(),
            [date("2026-01-02"), date("2026-01-05"), date("2026-01-06")]
        );
        assert_eq!(merged.closes(), [1.0, 2.5, 3.0]);
    }

    #[test]
    fn merge_with_empty() {
        let old = series(&[("2026-01-02", 1.0)]);
        assert_eq!(merge(&old, &Series::empty()).closes(), [1.0]);
        assert_eq!(merge(&Series::empty(), &old).closes(), [1.0]);
    }

    #[test]
    fn write_then_read_round_trips() {
        let dir = std::env::temp_dir().join(format!("pulso-test-{}", std::process::id()));
        let path = dir.join("prices").join("roundtrip.csv");
        let original = series(&[("2026-01-02", 7297.490234375), ("2026-01-05", 0.1)]);

        write_csv(&path, &original).unwrap();
        let back = read_csv(&path).unwrap();
        assert_eq!(back.dates(), original.dates());
        assert_eq!(back.closes(), original.closes()); // exact, not approximate
        assert!(!path.with_extension("csv.tmp").exists());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn align_keeps_common_dates() {
        // Different holidays: a lacks Jan 6, b lacks Jan 5.
        let a = series(&[
            ("2026-01-02", 1.0),
            ("2026-01-05", 2.0),
            ("2026-01-07", 3.0),
        ]);
        let b = series(&[
            ("2026-01-02", 10.0),
            ("2026-01-06", 20.0),
            ("2026-01-07", 30.0),
        ]);
        let (dates, closes) = align(&[&a, &b]);
        assert_eq!(dates, [date("2026-01-02"), date("2026-01-07")]);
        assert_eq!(closes, [vec![1.0, 3.0], vec![10.0, 30.0]]);
    }

    #[test]
    fn align_of_nothing_is_empty() {
        let (dates, closes) = align(&[]);
        assert!(dates.is_empty() && closes.is_empty());
    }

    #[test]
    fn error_messages_are_readable() {
        let err = parse_csv("date,close\n2026-01-02,abc\n".as_bytes()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2: 'abc' is not a valid closing price"
        );
    }
}
