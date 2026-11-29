//! `PriceSource` implementation backed by Yahoo Finance.
//!
//! Uses the public, unofficial chart endpoint (no API key):
//! `https://query1.finance.yahoo.com/v8/finance/chart/<ticker>?interval=1d&period1=..&period2=..`
//!
//! It is undocumented and intended for personal, low-volume use, so Pulso
//! identifies itself, makes one request per asset per day and pauses between
//! requests. Without a `User-Agent` header the endpoint answers 429.

use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate};
use serde::Deserialize;

use super::Series;
use super::source::{PriceSource, SourceError};

const BASE_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart/";

const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (compatible; pulso/",
    env!("CARGO_PKG_VERSION"),
    "; +https://github.com/francfer-art/Pulso)"
);

/// Yahoo stamps each daily bar at local midnight (or at the session open),
/// but converts the whole history with *today's* UTC offset. Bars from the
/// other daylight-saving season therefore show up one hour early, at 23:00
/// of the previous day. Shifting every timestamp by two hours before taking
/// the date absorbs that without needing a time-zone database.
const DST_SAFETY_SHIFT_SECONDS: i64 = 2 * 3600;

/// Yahoo Finance as a [`PriceSource`].
pub struct Yahoo {
    agent: ureq::Agent,
}

impl Yahoo {
    pub fn new() -> Yahoo {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Yahoo { agent }
    }
}

impl PriceSource for Yahoo {
    fn name(&self) -> &str {
        "Yahoo Finance"
    }

    fn daily_closes(
        &self,
        ticker: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Series, SourceError> {
        let url = chart_url(ticker, from, to);
        let mut response = self.agent.get(&url).call().map_err(|err| match err {
            ureq::Error::StatusCode(404) => SourceError::NotFound(ticker.to_string()),
            ureq::Error::StatusCode(status) => SourceError::Http(status),
            other => SourceError::Network(other.to_string()),
        })?;
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|err| SourceError::Network(err.to_string()))?;
        parse_chart(&body, ticker)
    }
}

/// Builds the request URL. `period2` is exclusive, hence `to + 1 day`.
fn chart_url(ticker: &str, from: NaiveDate, to: NaiveDate) -> String {
    let period1 = unix_midnight(from);
    let period2 = unix_midnight(to.checked_add_days(Days::new(1)).unwrap_or(to));
    format!(
        "{BASE_URL}{}?interval=1d&events=history&period1={period1}&period2={period2}",
        percent_encode(ticker)
    )
}

/// Seconds since 1970-01-01 at 00:00 UTC of `date`.
fn unix_midnight(date: NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

/// Escapes characters that are not safe in a URL path: `^GSPC` → `%5EGSPC`,
/// `GC=F` → `GC%3DF`.
fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

// The parts of Yahoo's JSON answer that we use. Any other field is ignored.

#[derive(Deserialize)]
struct ChartResponse {
    chart: Chart,
}

#[derive(Deserialize)]
struct Chart {
    result: Option<Vec<ChartResult>>,
    error: Option<ChartError>,
}

#[derive(Deserialize)]
struct ChartError {
    code: String,
    description: String,
}

#[derive(Deserialize)]
struct ChartResult {
    meta: Meta,
    // Missing when there are no bars in the requested range.
    #[serde(default)]
    timestamp: Vec<i64>,
    indicators: Indicators,
}

#[derive(Deserialize)]
struct Meta {
    gmtoffset: i64,
}

#[derive(Deserialize)]
struct Indicators {
    quote: Vec<Quote>,
}

#[derive(Deserialize)]
struct Quote {
    // `null` for days without a close (rare, e.g. a half-reported holiday).
    #[serde(default)]
    close: Vec<Option<f64>>,
}

/// Turns Yahoo's JSON answer into a [`Series`].
fn parse_chart(json: &str, ticker: &str) -> Result<Series, SourceError> {
    let response: ChartResponse =
        serde_json::from_str(json).map_err(|err| SourceError::Parse(err.to_string()))?;

    if let Some(error) = response.chart.error {
        return Err(if error.code == "Not Found" {
            SourceError::NotFound(ticker.to_string())
        } else {
            SourceError::Parse(format!("{}: {}", error.code, error.description))
        });
    }

    let result = response
        .chart
        .result
        .and_then(|results| results.into_iter().next())
        .ok_or_else(|| SourceError::Parse("no result".to_string()))?;

    let closes = result
        .indicators
        .quote
        .first()
        .map(|quote| quote.close.as_slice())
        .unwrap_or(&[]);
    if closes.len() != result.timestamp.len() {
        return Err(SourceError::Parse(format!(
            "{} timestamps but {} closes",
            result.timestamp.len(),
            closes.len()
        )));
    }

    let mut dates: Vec<NaiveDate> = Vec::new();
    let mut values: Vec<f64> = Vec::new();
    for (&timestamp, close) in result.timestamp.iter().zip(closes) {
        let Some(close) = close else {
            continue; // no close that day
        };
        let local = timestamp + result.meta.gmtoffset + DST_SAFETY_SHIFT_SECONDS;
        let date = DateTime::from_timestamp(local, 0)
            .ok_or_else(|| SourceError::Parse(format!("bad timestamp {timestamp}")))?
            .date_naive();
        // Should not happen after the shift, but never emit a date twice:
        // if it does, keep the later bar.
        if dates.last() == Some(&date) {
            values.pop();
            dates.pop();
        }
        dates.push(date);
        values.push(*close);
    }

    Series::new(dates, values).map_err(|err| SourceError::Parse(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = format!("{}/tests/fixtures/yahoo/{name}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(path).unwrap()
    }

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn parses_bars_and_fixes_daylight_saving_dates() {
        let series = parse_chart(&fixture("chart_dst.json"), "GC=F").unwrap();
        // Summer bars at 04:00 UTC with a winter offset of -5 h would naively
        // be 23:00 of the previous day. The null close on Jul 2 is skipped.
        assert_eq!(
            series.dates(),
            [date("2026-06-30"), date("2026-07-01"), date("2026-07-06")]
        );
        assert_eq!(series.closes(), [3650.5, 3661.25, 3670.0]);
    }

    #[test]
    fn not_found_error() {
        let err = parse_chart(&fixture("chart_not_found.json"), "NOPE").unwrap_err();
        assert!(matches!(err, SourceError::NotFound(t) if t == "NOPE"));
    }

    #[test]
    fn range_without_bars_is_empty() {
        let series = parse_chart(&fixture("chart_empty.json"), "^GSPC").unwrap();
        assert!(series.is_empty());
    }

    #[test]
    fn garbage_is_parse_error() {
        let err = parse_chart("<html>busy</html>", "X").unwrap_err();
        assert!(matches!(err, SourceError::Parse(_)));
    }

    #[test]
    fn encodes_special_characters() {
        assert_eq!(percent_encode("^GSPC"), "%5EGSPC");
        assert_eq!(percent_encode("GC=F"), "GC%3DF");
        assert_eq!(percent_encode("BTC-USD"), "BTC-USD");
    }

    #[test]
    fn url_covers_the_whole_last_day() {
        let url = chart_url("^IBEX", date("2026-01-02"), date("2026-01-05"));
        // 2026-01-02 00:00 UTC and 2026-01-06 00:00 UTC (exclusive end).
        assert_eq!(
            url,
            "https://query1.finance.yahoo.com/v8/finance/chart/%5EIBEX\
             ?interval=1d&events=history&period1=1767312000&period2=1767657600"
        );
    }
}
