//! Plain-text terminal report: a table of returns per asset.

use chrono::NaiveDate;

use crate::format::{NOT_AVAILABLE, format_date, format_number, format_signed_percent};
use crate::metrics::PeriodReturns;

/// One row of the returns table.
pub struct AssetReturns {
    pub id: String,
    pub last_date: Option<NaiveDate>,
    pub last_close: Option<f64>,
    pub returns: PeriodReturns,
}

/// Horizontal alignment of a table column.
#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Right,
}

/// Builds the returns table, one line per asset, ending with a newline.
pub fn returns_table(rows: &[AssetReturns]) -> String {
    let headers = ["Asset", "Date", "Close", "1D", "1W", "1M", "YTD", "1Y"];
    let align = [
        Align::Left,
        Align::Left,
        Align::Right,
        Align::Right,
        Align::Right,
        Align::Right,
        Align::Right,
        Align::Right,
    ];

    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            vec![
                row.id.clone(),
                date_cell(row.last_date),
                close_cell(row.last_close),
                percent_cell(row.returns.day),
                percent_cell(row.returns.week),
                percent_cell(row.returns.month),
                percent_cell(row.returns.ytd),
                percent_cell(row.returns.year),
            ]
        })
        .collect();

    render_table(&headers, &cells, &align)
}

fn date_cell(date: Option<NaiveDate>) -> String {
    match date {
        Some(date) => format_date(date),
        None => NOT_AVAILABLE.to_string(),
    }
}

fn close_cell(close: Option<f64>) -> String {
    match close {
        Some(close) => format_number(close, 2),
        None => NOT_AVAILABLE.to_string(),
    }
}

fn percent_cell(ratio: Option<f64>) -> String {
    match ratio {
        Some(ratio) => format_signed_percent(ratio, 2),
        None => NOT_AVAILABLE.to_string(),
    }
}

/// Renders a table with a header, a separator line and one line per row.
/// Each column is as wide as its widest cell; columns are separated by two
/// spaces. Missing cells are left blank.
pub fn render_table(headers: &[&str], rows: &[Vec<String>], align: &[Align]) -> String {
    // Width of each column, counted in characters (not bytes).
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }

    let header_cells: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
    let separator: Vec<String> = widths.iter().map(|&w| "-".repeat(w)).collect();

    let mut out = String::new();
    out.push_str(&render_line(&header_cells, &widths, align));
    out.push_str(&render_line(&separator, &widths, align));
    for row in rows {
        out.push_str(&render_line(row, &widths, align));
    }
    out
}

fn render_line(cells: &[String], widths: &[usize], align: &[Align]) -> String {
    let padded: Vec<String> = widths
        .iter()
        .enumerate()
        .map(|(i, &width)| {
            let cell = cells.get(i).map(String::as_str).unwrap_or("");
            match align.get(i).copied().unwrap_or(Align::Left) {
                Align::Left => format!("{cell:<width$}"),
                Align::Right => format!("{cell:>width$}"),
            }
        })
        .collect();
    let mut line = padded.join("  ").trim_end().to_string();
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn aligns_columns_to_widest_cell() {
        let rows = vec![strings(&["sp500", "1.5"]), strings(&["gold", "-12.25"])];
        let table = render_table(&["Asset", "Value"], &rows, &[Align::Left, Align::Right]);
        assert_eq!(
            table,
            "Asset   Value\n\
             -----  ------\n\
             sp500     1.5\n\
             gold   -12.25\n"
        );
    }

    #[test]
    fn missing_cells_are_blank() {
        let rows = vec![strings(&["only"])];
        let table = render_table(&["A", "B"], &rows, &[Align::Left, Align::Left]);
        assert_eq!(table, "A     B\n----  -\nonly\n");
    }

    #[test]
    fn returns_table_shows_not_available() {
        let rows = [AssetReturns {
            id: String::from("empty"),
            last_date: None,
            last_close: None,
            returns: PeriodReturns::default(),
        }];
        let table = returns_table(&rows);
        let last_line = table.lines().last().unwrap();
        assert_eq!(last_line.matches("n/a").count(), 7);
    }
}
