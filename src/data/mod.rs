//! Price data: the `Series` type, CSV reading and writing, validation and
//! date alignment between assets.

mod source;
mod yahoo;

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

/// Lists the `.csv` files directly inside `dir`, sorted by name.
pub fn list_csv_files(dir: &Path) -> Result<Vec<PathBuf>, DataError> {
    // A closure reused for both possible I/O errors below.
    let io_error = |source: std::io::Error| DataError::Io {
        path: dir.to_path_buf(),
        source,
    };

    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(io_error)? {
        let path = entry.map_err(io_error)?.path();
        if path.extension().is_some_and(|ext| ext == "csv") {
            files.push(path);
        }
    }
    files.sort(); // read_dir returns entries in no particular order
    Ok(files)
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

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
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
    fn lists_fixture_files_sorted() {
        let files = list_csv_files(Path::new(FIXTURES_DIR)).unwrap();
        let names: Vec<&str> = files
            .iter()
            .filter_map(|path| path.file_name()?.to_str())
            .collect();
        assert_eq!(names, ["falling.csv", "sample.csv"]);
    }

    #[test]
    fn listing_missing_folder_is_io_error() {
        let err = list_csv_files(Path::new("does/not/exist")).unwrap_err();
        assert!(matches!(err, DataError::Io { .. }));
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

    #[test]
    fn error_messages_are_readable() {
        let err = parse_csv("date,close\n2026-01-02,abc\n".as_bytes()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2: 'abc' is not a valid closing price"
        );
    }
}
