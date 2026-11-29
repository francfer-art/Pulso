//! Plain-text terminal report: tables of returns and risk metrics per asset.

use crate::analysis::AnalyzedAsset;
use crate::format::{
    NOT_AVAILABLE, format_date, format_number, format_percent, format_price, format_signed_percent,
};

/// Horizontal alignment of a table column.
#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Right,
}

/// Returns per period, one line per asset.
pub fn returns_table(assets: &[AnalyzedAsset]) -> String {
    let headers = [
        "Asset", "Date", "Close", "1D", "1W", "1M", "YTD", "1Y", "Data",
    ];
    let mut align = [Align::Right; 9];
    align[0] = Align::Left;
    align[1] = Align::Left;
    align[8] = Align::Left;

    let rows: Vec<Vec<String>> = assets
        .iter()
        .map(|asset| {
            let m = &asset.metrics;
            vec![
                m.name.clone(),
                or_na(m.last_date.map(format_date)),
                or_na(m.last_close.map(format_price)),
                signed(m.returns.day),
                signed(m.returns.week),
                signed(m.returns.month),
                signed(m.returns.ytd),
                signed(m.returns.year),
                String::from(if m.stale { "STALE" } else { "ok" }),
            ]
        })
        .collect();
    render_table(&headers, &rows, &align)
}

/// Volatility, trend, drawdown and today's move, one line per asset.
pub fn risk_table(assets: &[AnalyzedAsset]) -> String {
    let headers = [
        "Asset",
        "Vol 20d",
        "Vol 60d",
        "Pctl",
        "Trend",
        "vs SMA200",
        "Drawdown",
        "Max DD",
        "Since high",
        "Move",
    ];
    let mut align = [Align::Right; 10];
    align[0] = Align::Left;
    align[4] = Align::Left;
    align[9] = Align::Left;

    let rows: Vec<Vec<String>> = assets
        .iter()
        .map(|asset| {
            let m = &asset.metrics;
            // For a level indicator (VIX) the percentile is that of its level.
            let percentile = if m.is_level() {
                m.level_percentile
            } else {
                m.vol_percentile
            };
            vec![
                m.name.clone(),
                or_na(m.vol_short.map(|v| format_percent(v, 1))),
                or_na(m.vol_long.map(|v| format_percent(v, 1))),
                or_na(percentile.map(|p| format_number(p, 0))),
                or_na(m.trend.map(|t| t.label().to_string())),
                signed(m.distance_to_sma_long()),
                signed(m.drawdown.map(|d| d.current)),
                signed(m.drawdown.map(|d| d.max)),
                or_na(m.drawdown.map(|d| format!("{} d", d.days_since_peak))),
                or_na(m.move_z.map(|z| {
                    let flag = if m.has_unusual_move() {
                        "  UNUSUAL"
                    } else {
                        ""
                    };
                    format!("{z:+.1}σ{flag}")
                })),
            ]
        })
        .collect();
    render_table(&headers, &rows, &align)
}

fn or_na(text: Option<String>) -> String {
    text.unwrap_or_else(|| NOT_AVAILABLE.to_string())
}

fn signed(ratio: Option<f64>) -> String {
    or_na(ratio.map(|r| format_signed_percent(r, 2)))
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
}
