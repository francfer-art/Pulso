//! The `PriceSource` trait: any provider of daily closing prices.
//!
//! The rest of the program only talks to this trait, so the provider can be
//! swapped (or faked in tests) without touching anything else.

use std::fmt;
use std::thread;
use std::time::Duration;

use chrono::NaiveDate;

use super::Series;

/// A provider of daily closing prices.
pub trait PriceSource {
    /// Name shown on the website as the data source, e.g. "Yahoo Finance".
    fn name(&self) -> &str;

    /// Daily closes for `ticker` between `from` and `to` (both included),
    /// oldest first. An empty series is a valid answer (e.g. a weekend).
    fn daily_closes(
        &self,
        ticker: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Series, SourceError>;
}

/// Everything that can go wrong while fetching prices.
#[derive(Debug)]
pub enum SourceError {
    /// The request did not complete: DNS, connection, timeout...
    Network(String),
    /// The server answered with an HTTP error status.
    Http(u16),
    /// The provider does not know this ticker.
    NotFound(String),
    /// The answer arrived but could not be understood.
    Parse(String),
}

impl SourceError {
    /// Whether trying again later might succeed. A missing ticker or a
    /// response we cannot parse will not fix itself; a timeout, "too many
    /// requests" (429) or a server error (5xx) might.
    pub fn is_retryable(&self) -> bool {
        match self {
            SourceError::Network(_) => true,
            SourceError::Http(status) => *status == 429 || *status >= 500,
            SourceError::NotFound(_) | SourceError::Parse(_) => false,
        }
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SourceError::Network(msg) => write!(f, "network error: {msg}"),
            SourceError::Http(status) => write!(f, "HTTP error {status}"),
            SourceError::NotFound(ticker) => write!(f, "ticker '{ticker}' not found"),
            SourceError::Parse(msg) => write!(f, "unexpected response: {msg}"),
        }
    }
}

impl std::error::Error for SourceError {}

/// How many times to try a request and how long to wait between tries.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Total attempts, including the first one.
    pub attempts: u32,
    /// Wait before the second attempt; it doubles after each failure.
    pub base_delay: Duration,
}

impl RetryPolicy {
    /// 4 attempts, waiting 2 s, 4 s and 8 s in between.
    pub const DEFAULT: RetryPolicy = RetryPolicy {
        attempts: 4,
        base_delay: Duration::from_secs(2),
    };
}

/// Calls [`PriceSource::daily_closes`], retrying retryable errors with
/// exponential backoff: wait `base_delay`, then twice that, then four times...
pub fn fetch_with_retry(
    source: &dyn PriceSource,
    ticker: &str,
    from: NaiveDate,
    to: NaiveDate,
    policy: RetryPolicy,
) -> Result<Series, SourceError> {
    let mut delay = policy.base_delay;
    let mut attempt = 1;
    loop {
        match source.daily_closes(ticker, from, to) {
            Ok(series) => return Ok(series),
            Err(err) if err.is_retryable() && attempt < policy.attempts => {
                eprintln!(
                    "  {ticker}: {err}; retrying in {:.0?} (attempt {}/{})",
                    delay,
                    attempt + 1,
                    policy.attempts
                );
                thread::sleep(delay);
                delay *= 2;
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A fake source that fails a given number of times, then succeeds.
    struct FlakySource {
        failures: u32,
        status: u16,
        // `Cell` lets `daily_closes(&self)` count calls even though `self` is
        // borrowed read-only (the trait method takes `&self`, not `&mut self`).
        calls: Cell<u32>,
    }

    impl FlakySource {
        fn new(failures: u32, status: u16) -> FlakySource {
            FlakySource {
                failures,
                status,
                calls: Cell::new(0),
            }
        }
    }

    impl PriceSource for FlakySource {
        fn name(&self) -> &str {
            "flaky"
        }

        fn daily_closes(&self, _: &str, _: NaiveDate, _: NaiveDate) -> Result<Series, SourceError> {
            self.calls.set(self.calls.get() + 1);
            if self.calls.get() <= self.failures {
                Err(SourceError::Http(self.status))
            } else {
                Ok(Series::empty())
            }
        }
    }

    const NO_WAIT: RetryPolicy = RetryPolicy {
        attempts: 4,
        base_delay: Duration::ZERO,
    };

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()
    }

    #[test]
    fn succeeds_after_transient_failures() {
        let source = FlakySource::new(3, 503);
        assert!(fetch_with_retry(&source, "X", day(), day(), NO_WAIT).is_ok());
        assert_eq!(source.calls.get(), 4);
    }

    #[test]
    fn gives_up_after_all_attempts() {
        let source = FlakySource::new(10, 429);
        let err = fetch_with_retry(&source, "X", day(), day(), NO_WAIT).unwrap_err();
        assert!(matches!(err, SourceError::Http(429)));
        assert_eq!(source.calls.get(), 4);
    }

    #[test]
    fn does_not_retry_permanent_errors() {
        let source = FlakySource::new(10, 404);
        assert!(fetch_with_retry(&source, "X", day(), day(), NO_WAIT).is_err());
        assert_eq!(source.calls.get(), 1);
    }

    #[test]
    fn retryable_classification() {
        assert!(SourceError::Network("timeout".into()).is_retryable());
        assert!(SourceError::Http(429).is_retryable());
        assert!(SourceError::Http(502).is_retryable());
        assert!(!SourceError::Http(403).is_retryable());
        assert!(!SourceError::NotFound("X".into()).is_retryable());
        assert!(!SourceError::Parse("bad".into()).is_retryable());
    }
}
