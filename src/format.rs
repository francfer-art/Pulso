//! Formatting of numbers, percentages and dates for display, in English
//! style: `1,234.56`, `+2.12%`, `Jan 15, 2026`.

use chrono::{DateTime, NaiveDate, Utc};

/// Shown instead of a value that is missing or cannot be computed.
pub const NOT_AVAILABLE: &str = "n/a";

/// Formats a number with thousands separators and a fixed number of decimals:
/// `format_number(-1234.5, 2)` is `"-1,234.50"`.
pub fn format_number(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return NOT_AVAILABLE.to_string();
    }

    // Round first (the standard formatter does it), then add the separators.
    let digits = format!("{:.*}", decimals, value.abs());
    let (int_part, frac_part) = match digits.split_once('.') {
        Some((int_part, frac_part)) => (int_part, Some(frac_part)),
        None => (digits.as_str(), None),
    };

    let mut out = String::new();
    // A tiny negative value that rounds to zero is shown as "0.00", not "-0.00".
    if value < 0.0 && !is_zero(&digits) {
        out.push('-');
    }
    out.push_str(&group_thousands(int_part));
    if let Some(frac_part) = frac_part {
        out.push('.');
        out.push_str(frac_part);
    }
    out
}

/// Formats a price with as many decimals as its size needs: 2 for most
/// prices (`7,297.49`), 4 below 10 so currencies stay meaningful (`1.0972`).
pub fn format_price(value: f64) -> String {
    let decimals = if value.abs() < 10.0 { 4 } else { 2 };
    format_number(value, decimals)
}

/// Formats a ratio as a percentage without a sign: `0.182` is `"18.2%"`.
pub fn format_percent(ratio: f64, decimals: usize) -> String {
    if !ratio.is_finite() {
        return NOT_AVAILABLE.to_string();
    }
    format!("{}%", format_number(ratio * 100.0, decimals))
}

/// Formats a ratio as a percentage with an explicit sign:
/// `0.0212` is `"+2.12%"`, `-0.032` is `"-3.20%"`, and zero is `"0.00%"`.
pub fn format_signed_percent(ratio: f64, decimals: usize) -> String {
    if !ratio.is_finite() {
        return NOT_AVAILABLE.to_string();
    }
    let percent = ratio * 100.0;
    let magnitude = format_number(percent.abs(), decimals);
    let sign = if is_zero(&magnitude) {
        ""
    } else if percent > 0.0 {
        "+"
    } else {
        "-"
    };
    format!("{sign}{magnitude}%")
}

/// Formats a date as `"Jan 15, 2026"`.
pub fn format_date(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

/// Formats a UTC timestamp as `"Nov 29, 2026, 22:41 UTC"`.
pub fn format_datetime(moment: DateTime<Utc>) -> String {
    moment.format("%b %-d, %Y, %H:%M UTC").to_string()
}

/// Inserts a comma every three digits from the right: `"1234567"` → `"1,234,567"`.
fn group_thousands(digits: &str) -> String {
    let len = digits.len(); // ASCII digits only, so bytes == characters
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// True if a formatted number contains no digit other than zero.
fn is_zero(formatted: &str) -> bool {
    formatted.chars().all(|ch| matches!(ch, '0' | '.' | ','))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_with_separators() {
        assert_eq!(format_number(1234.56, 2), "1,234.56");
        assert_eq!(format_number(1000.0, 2), "1,000.00");
        assert_eq!(format_number(-1_234_567.891, 2), "-1,234,567.89");
        assert_eq!(format_number(100.0, 2), "100.00");
        assert_eq!(format_number(12.0, 0), "12");
    }

    #[test]
    fn number_rounding_carries_into_thousands() {
        assert_eq!(format_number(999.999, 2), "1,000.00");
    }

    #[test]
    fn number_zero_has_no_sign() {
        assert_eq!(format_number(0.0, 2), "0.00");
        assert_eq!(format_number(-0.001, 2), "0.00");
    }

    #[test]
    fn number_not_finite_is_not_available() {
        assert_eq!(format_number(f64::NAN, 2), "n/a");
        assert_eq!(format_number(f64::INFINITY, 2), "n/a");
    }

    #[test]
    fn price_decimals_depend_on_size() {
        assert_eq!(format_price(7297.490234375), "7,297.49");
        assert_eq!(format_price(23.81), "23.81");
        assert_eq!(format_price(1.0972130298614502), "1.0972");
    }

    #[test]
    fn percent_without_sign() {
        assert_eq!(format_percent(0.182, 1), "18.2%");
        assert_eq!(format_percent(-0.05, 0), "-5%");
        assert_eq!(format_percent(f64::NAN, 1), "n/a");
    }

    #[test]
    fn percent_has_explicit_sign() {
        assert_eq!(format_signed_percent(0.0212, 2), "+2.12%");
        assert_eq!(format_signed_percent(-0.032, 1), "-3.2%");
        assert_eq!(format_signed_percent(12.3456, 1), "+1,234.6%");
    }

    #[test]
    fn percent_zero_has_no_sign() {
        assert_eq!(format_signed_percent(0.0, 2), "0.00%");
        assert_eq!(format_signed_percent(-0.000_01, 2), "0.00%");
        assert_eq!(format_signed_percent(0.000_01, 2), "0.00%");
    }

    #[test]
    fn percent_not_finite_is_not_available() {
        assert_eq!(format_signed_percent(f64::NAN, 2), "n/a");
    }

    #[test]
    fn datetime_in_utc() {
        let moment = "2026-11-29T22:41:07Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(format_datetime(moment), "Nov 29, 2026, 22:41 UTC");
    }

    #[test]
    fn date_in_english() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        assert_eq!(format_date(date), "Nov 29, 2026");
        let date = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        assert_eq!(format_date(date), "Jan 2, 2026");
    }
}
