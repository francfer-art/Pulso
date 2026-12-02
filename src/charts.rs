//! Hand-written SVG charts: sparkline, line, area, heatmap and regime gauge.
//!
//! An SVG image is just text: lines, rectangles and polylines with
//! coordinates. Every function here takes numbers and returns a `String`
//! with an `<svg>` element, ready to be inlined in a page. Colors come from
//! CSS classes (see `static/style.css`), so charts follow the light/dark theme.
//! Each chart has a `<title>` and `<desc>` for screen readers.

use std::fmt::Write;

use chrono::NaiveDate;

use crate::format::{format_number, format_percent};

/// Size of the line and area charts, in SVG units (scaled to the page width).
const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 300.0;
const MARGIN_LEFT: f64 = 64.0;
const MARGIN_RIGHT: f64 = 12.0;
const MARGIN_TOP: f64 = 12.0;
const MARGIN_BOTTOM: f64 = 30.0;

/// Escapes text for use inside SVG/XML: `S&P 500` → `S&amp;P 500`.
pub fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// "Nice" axis ticks that cover `[min, max]`: multiples of 1, 2, 2.5 or 5
/// times a power of ten, about `count` of them. The first tick is at or
/// below `min` and the last at or above `max`, so every value has a label
/// around it.
pub fn nice_ticks(min: f64, max: f64, count: usize) -> Vec<f64> {
    if !min.is_finite() || !max.is_finite() || count == 0 {
        return Vec::new();
    }
    if max <= min {
        return vec![min];
    }
    let raw_step = (max - min) / count as f64;
    let magnitude = 10f64.powf(raw_step.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * magnitude)
        .find(|&s| s >= raw_step)
        .unwrap_or(10.0 * magnitude);

    let first = (min / step).floor() as i64;
    let last = (max / step).ceil() as i64;
    // Round away floating-point noise such as -0.6000000000000001.
    (first..=last)
        .map(|k| (k as f64 * step * 1e9).round() / 1e9)
        .collect()
}

/// Decimals needed to tell ticks `step` apart: 0 for 100, 1 for 2.5, 2 for 0.05...
fn decimals_for_step(step: f64) -> usize {
    let mut decimals = 0;
    let mut scaled = step;
    while decimals < 6 && (scaled - scaled.round()).abs() > 1e-9 {
        scaled *= 10.0;
        decimals += 1;
    }
    decimals
}

/// Maps data to SVG coordinates inside the plot area.
struct Frame {
    count: usize,
    min: f64,
    max: f64,
}

impl Frame {
    fn x(&self, index: usize) -> f64 {
        let plot = WIDTH - MARGIN_LEFT - MARGIN_RIGHT;
        if self.count < 2 {
            return MARGIN_LEFT + plot / 2.0;
        }
        MARGIN_LEFT + plot * index as f64 / (self.count - 1) as f64
    }

    fn y(&self, value: f64) -> f64 {
        let plot = HEIGHT - MARGIN_TOP - MARGIN_BOTTOM;
        if self.max <= self.min {
            return MARGIN_TOP + plot / 2.0;
        }
        MARGIN_TOP + plot * (self.max - value) / (self.max - self.min)
    }
}

/// Opening tag, title and description shared by every chart.
fn open_svg(out: &mut String, id: &str, width: f64, height: f64, title: &str, description: &str) {
    let _ = write!(
        out,
        r#"<svg viewBox="0 0 {width} {height}" role="img" aria-labelledby="{id}-title {id}-desc" xmlns="http://www.w3.org/2000/svg"><title id="{id}-title">{}</title><desc id="{id}-desc">{}</desc>"#,
        escape_xml(title),
        escape_xml(description)
    );
}

/// Horizontal grid lines with labels on the left, and up to four date
/// labels along the bottom.
fn axes(
    out: &mut String,
    frame: &Frame,
    dates: &[NaiveDate],
    ticks: &[f64],
    label: impl Fn(f64) -> String,
) {
    for &tick in ticks {
        let y = frame.y(tick);
        let _ = write!(
            out,
            r#"<line class="grid" x1="{MARGIN_LEFT}" x2="{:.1}" y1="{y:.1}" y2="{y:.1}"/><text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            WIDTH - MARGIN_RIGHT,
            MARGIN_LEFT - 8.0,
            y + 4.0,
            escape_xml(&label(tick))
        );
    }
    if dates.len() < 2 {
        return;
    }
    let last = dates.len() - 1;
    for k in 0..4 {
        let index = last * k / 3;
        let anchor = match k {
            0 => "start",
            3 => "end",
            _ => "middle",
        };
        let _ = write!(
            out,
            r#"<text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="{anchor}">{}</text>"#,
            frame.x(index),
            HEIGHT - 8.0,
            dates[index].format("%b %Y")
        );
    }
}

/// Polylines for a series with gaps: a new segment starts after each `None`.
fn polylines(out: &mut String, frame: &Frame, values: &[Option<f64>], class: &str) {
    let mut points = String::new();
    let flush = |points: &mut String, out: &mut String| {
        if !points.is_empty() {
            let _ = write!(
                out,
                r#"<polyline class="{class}" points="{}"/>"#,
                points.trim_end()
            );
            points.clear();
        }
    };
    for (i, value) in values.iter().enumerate() {
        match value {
            Some(v) if v.is_finite() => {
                let _ = write!(points, "{:.1},{:.1} ", frame.x(i), frame.y(*v));
            }
            _ => flush(&mut points, out),
        }
    }
    flush(&mut points, out);
}

/// Tiny trend line for a table cell, without axes. Empty with < 2 points.
pub fn sparkline(values: &[f64], description: &str) -> String {
    const W: f64 = 120.0;
    const H: f64 = 32.0;
    const PAD: f64 = 3.0;
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.len() < 2 {
        return String::new();
    }
    let min = finite.iter().copied().fold(f64::INFINITY, f64::min);
    let max = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let x = |i: usize| PAD + (W - 2.0 * PAD) * i as f64 / (finite.len() - 1) as f64;
    let y = |v: f64| {
        if max > min {
            PAD + (H - 2.0 * PAD) * (max - v) / (max - min)
        } else {
            H / 2.0
        }
    };

    let mut points = String::new();
    for (i, &v) in finite.iter().enumerate() {
        let _ = write!(points, "{:.1},{:.1} ", x(i), y(v));
    }
    let last = finite.len() - 1;
    format!(
        r#"<svg class="sparkline" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" aria-label="{}" xmlns="http://www.w3.org/2000/svg"><polyline class="spark-line" points="{}"/><circle class="spark-dot" cx="{:.1}" cy="{:.1}" r="2.5"/></svg>"#,
        escape_xml(description),
        points.trim_end(),
        x(last),
        y(finite[last])
    )
}

/// One series of a [`line_chart`].
pub struct Line<'a> {
    /// One value per date; `None` where the series is not defined yet
    /// (e.g. the first 199 sessions of a 200-session average).
    pub values: &'a [Option<f64>],
    /// CSS class that sets the color and dash pattern.
    pub class: &'a str,
}

/// Shape of a chart marker. The shape, not only the color, tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerShape {
    /// ▲ drawn below the point (e.g. a rule entering the market).
    Up,
    /// ▼ drawn above the point (e.g. a rule leaving the market).
    Down,
}

/// A point to highlight on a line chart, with a tooltip.
pub struct Marker {
    /// Position in the chart's dates.
    pub index: usize,
    pub value: f64,
    pub shape: MarkerShape,
    /// Shown as a tooltip (and read by screen readers).
    pub label: String,
}

/// Line chart of one or more series over the same dates.
pub fn line_chart(
    id: &str,
    dates: &[NaiveDate],
    lines: &[Line],
    title: &str,
    description: &str,
) -> String {
    line_chart_with_markers(id, dates, lines, &[], title, description)
}

/// Line chart with markers (triangles) on top of the lines.
pub fn line_chart_with_markers(
    id: &str,
    dates: &[NaiveDate],
    lines: &[Line],
    markers: &[Marker],
    title: &str,
    description: &str,
) -> String {
    draw_line_chart(id, dates, lines, markers, false, title, description)
}

/// Line chart of drawdowns (values at or below 0): the axis tops out at 0%
/// and is labelled in percent.
pub fn drawdown_lines_chart(
    id: &str,
    dates: &[NaiveDate],
    lines: &[Line],
    title: &str,
    description: &str,
) -> String {
    draw_line_chart(id, dates, lines, &[], true, title, description)
}

fn draw_line_chart(
    id: &str,
    dates: &[NaiveDate],
    lines: &[Line],
    markers: &[Marker],
    drawdowns: bool,
    title: &str,
    description: &str,
) -> String {
    let all = lines
        .iter()
        .flat_map(|line| line.values.iter().flatten())
        .copied()
        .filter(|v| v.is_finite());
    let (min, max) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    });
    if !min.is_finite() {
        return String::new();
    }
    // A little headroom so lines don't touch the edges; drawdowns stop at 0.
    let pad = ((max - min) * 0.05).max(max.abs() * 1e-6);
    let top = if drawdowns { 0.0 } else { max + pad };
    let ticks = nice_ticks(min - pad, top, 4);
    let frame = Frame {
        count: dates.len(),
        min: ticks.first().copied().unwrap_or(min).min(min - pad),
        max: if drawdowns {
            0.0
        } else {
            ticks.last().copied().unwrap_or(max).max(top)
        },
    };
    let decimals = match ticks.as_slice() {
        [a, b, ..] => decimals_for_step(b - a),
        _ => 2,
    };

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, HEIGHT, title, description);
    axes(&mut out, &frame, dates, &ticks, |v| {
        if drawdowns {
            format_percent(v, 0)
        } else {
            format_number(v, decimals)
        }
    });
    for line in lines {
        polylines(&mut out, &frame, line.values, line.class);
    }
    for marker in markers {
        draw_marker(&mut out, &frame, marker);
    }
    out.push_str("</svg>");
    out
}

/// A small triangle next to a point: ▲ below it or ▼ above it, so it never
/// hides the line.
fn draw_marker(out: &mut String, frame: &Frame, marker: &Marker) {
    const HALF: f64 = 5.0;
    const HEIGHT: f64 = 9.0;
    const GAP: f64 = 3.0;
    let x = frame.x(marker.index);
    let y = frame.y(marker.value);
    let (class, path) = match marker.shape {
        MarkerShape::Up => {
            let tip = y + GAP;
            (
                "marker-up",
                format!(
                    "M{x:.1} {tip:.1}L{:.1} {:.1}L{:.1} {:.1}Z",
                    x - HALF,
                    tip + HEIGHT,
                    x + HALF,
                    tip + HEIGHT
                ),
            )
        }
        MarkerShape::Down => {
            let tip = y - GAP;
            (
                "marker-down",
                format!(
                    "M{x:.1} {tip:.1}L{:.1} {:.1}L{:.1} {:.1}Z",
                    x - HALF,
                    tip - HEIGHT,
                    x + HALF,
                    tip - HEIGHT
                ),
            )
        }
    };
    let _ = write!(
        out,
        r#"<path class="{class}" d="{path}"><title>{}</title></path>"#,
        escape_xml(&marker.label)
    );
}

/// Tick values for a logarithmic axis between `low` and `high` (both > 0):
/// 1, 2, 5, 10, 20, 50... inside the range, or only the powers of ten when
/// that would be too many. Falls back to evenly spaced ticks for a narrow
/// range with fewer than two of them.
fn log_ticks(low: f64, high: f64) -> Vec<f64> {
    if !(low > 0.0 && high > low && high.is_finite()) {
        return Vec::new();
    }
    let candidates = |mantissas: &[f64]| -> Vec<f64> {
        let first = low.log10().floor() as i32;
        let last = high.log10().ceil() as i32;
        (first..=last)
            .flat_map(|k| mantissas.iter().map(move |m| m * 10f64.powi(k)))
            .filter(|&v| v >= low && v <= high)
            .collect()
    };
    let ticks = candidates(&[1.0, 2.0, 5.0]);
    if ticks.len() > 6 {
        return candidates(&[1.0]);
    }
    if ticks.len() < 3 {
        // A short range (e.g. 0.75 to 3): add intermediate steps.
        let finer = candidates(&[1.0, 1.5, 2.0, 3.0, 5.0, 7.0]);
        if finer.len() >= 2 {
            return finer;
        }
    }
    if ticks.len() < 2 {
        // `nice_ticks` covers the whole range, so its ends may fall outside.
        return nice_ticks(low, high, 4)
            .into_iter()
            .filter(|&v| v >= low && v <= high)
            .collect();
    }
    ticks
}

/// Line chart on a logarithmic scale: equal vertical distances are equal
/// percentage changes, so doubling from 1 to 2 looks the same as doubling
/// from 10 to 20. Used for growth over decades. Values must be positive;
/// others are left out of the line.
pub fn log_line_chart(
    id: &str,
    dates: &[NaiveDate],
    lines: &[Line],
    title: &str,
    description: &str,
) -> String {
    // The chart works in log10 space: y = log10(value).
    let logged: Vec<Vec<Option<f64>>> = lines
        .iter()
        .map(|line| {
            line.values
                .iter()
                .map(|v| v.filter(|x| *x > 0.0 && x.is_finite()).map(f64::log10))
                .collect()
        })
        .collect();
    let (min, max) = logged
        .iter()
        .flatten()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    if !min.is_finite() {
        return String::new();
    }
    let pad = ((max - min) * 0.05).max(0.01);
    let frame = Frame {
        count: dates.len(),
        min: min - pad,
        max: max + pad,
    };
    let ticks: Vec<f64> = log_ticks(10f64.powf(frame.min), 10f64.powf(frame.max))
        .into_iter()
        .map(f64::log10)
        .collect();

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, HEIGHT, title, description);
    axes(&mut out, &frame, dates, &ticks, |log_value| {
        let value = 10f64.powf(log_value);
        // 0.5, 1.2, 10, 1,000: decimals only where the tick needs them.
        let rounded = (value * 100.0).round() / 100.0;
        if rounded.fract() == 0.0 {
            format_number(rounded, 0)
        } else {
            let text = format_number(rounded, 2);
            text.trim_end_matches('0').to_string()
        }
    });
    for (line, values) in lines.iter().zip(&logged) {
        polylines(&mut out, &frame, values, line.class);
    }
    out.push_str("</svg>");
    out
}

/// Indices that thin a series of `n` points down to at most `max_points`,
/// evenly spaced, always keeping the first and the last.
pub fn sample_indices(n: usize, max_points: usize) -> Vec<usize> {
    if n <= max_points || max_points < 2 {
        return (0..n).collect();
    }
    (0..max_points)
        .map(|k| k * (n - 1) / (max_points - 1))
        .collect()
}

/// Area chart of values at or below zero (a drawdown), filled from 0 down.
pub fn area_chart(
    id: &str,
    dates: &[NaiveDate],
    values: &[f64],
    title: &str,
    description: &str,
) -> String {
    if values.len() < 2 || values.len() != dates.len() {
        return String::new();
    }
    let lowest = values.iter().copied().fold(0.0, f64::min);
    let ticks = nice_ticks(lowest, 0.0, 4);
    let frame = Frame {
        count: values.len(),
        min: ticks.first().copied().unwrap_or(lowest).min(lowest),
        max: 0.0,
    };

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, HEIGHT, title, description);
    axes(&mut out, &frame, dates, &ticks, |v| format_percent(v, 0));

    let zero = frame.y(0.0);
    let mut path = format!("M{:.1},{zero:.1}", frame.x(0));
    for (i, &v) in values.iter().enumerate() {
        let _ = write!(path, " L{:.1},{:.1}", frame.x(i), frame.y(v.min(0.0)));
    }
    let _ = write!(path, " L{:.1},{zero:.1} Z", frame.x(values.len() - 1));
    let _ = write!(out, r#"<path class="area-dd" d="{path}"/></svg>"#);
    out
}

/// Reduces a long series to about `max_points` by keeping the minimum of
/// each bucket, so the deepest points of a drawdown are never lost.
pub fn downsample_min(
    dates: &[NaiveDate],
    values: &[f64],
    max_points: usize,
) -> (Vec<NaiveDate>, Vec<f64>) {
    let n = values.len().min(dates.len());
    if n <= max_points || max_points == 0 {
        return (dates[..n].to_vec(), values[..n].to_vec());
    }
    let mut out_dates = Vec::with_capacity(max_points);
    let mut out_values = Vec::with_capacity(max_points);
    for bucket in 0..max_points {
        let start = bucket * n / max_points;
        let end = ((bucket + 1) * n / max_points).max(start + 1);
        let mut best = start;
        for i in start..end {
            if values[i] < values[best] {
                best = i;
            }
        }
        out_dates.push(dates[best]);
        out_values.push(values[best]);
    }
    // Always end on the real last value, so the chart ends at today.
    if out_dates.last() != Some(&dates[n - 1]) {
        out_dates.push(dates[n - 1]);
        out_values.push(values[n - 1]);
    }
    (out_dates, out_values)
}

/// Correlation heatmap. `values[i][j]` is the correlation between asset `i`
/// and asset `j` (from -1 to 1); `changes[i][j]` its change versus a year
/// ago. Each cell shows the number itself, so color is never the only cue.
pub fn heatmap(
    id: &str,
    labels: &[String],
    values: &[Vec<Option<f64>>],
    changes: &[Vec<Option<f64>>],
    title: &str,
    description: &str,
) -> String {
    const CELL: f64 = 58.0;
    const LABEL_WIDTH: f64 = 120.0;
    const HEADER_HEIGHT: f64 = 110.0;
    let n = labels.len();
    if n == 0 {
        return String::new();
    }
    let width = LABEL_WIDTH + CELL * n as f64 + 4.0;
    let height = HEADER_HEIGHT + CELL * n as f64 + 4.0;

    let mut out = String::new();
    open_svg(&mut out, id, width, height, title, description);

    // Column labels, rotated, and row labels on the left.
    for (j, label) in labels.iter().enumerate() {
        let x = LABEL_WIDTH + CELL * (j as f64 + 0.5);
        let _ = write!(
            out,
            r#"<text class="heat-label" transform="translate({x:.1},{:.1}) rotate(-40)">{}</text>"#,
            HEADER_HEIGHT - 8.0,
            escape_xml(label)
        );
    }
    for (i, label) in labels.iter().enumerate() {
        let _ = write!(
            out,
            r#"<text class="heat-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            LABEL_WIDTH - 8.0,
            HEADER_HEIGHT + CELL * (i as f64 + 0.5) + 4.0,
            escape_xml(label)
        );
    }

    for i in 0..n {
        for j in 0..n {
            let x = LABEL_WIDTH + CELL * j as f64;
            let y = HEADER_HEIGHT + CELL * i as f64;
            let value = values.get(i).and_then(|row| row.get(j)).copied().flatten();
            let change = changes.get(i).and_then(|row| row.get(j)).copied().flatten();
            // Opacity grows with |r|; capped so the number on top stays readable.
            let (style, text) = match value {
                Some(r) => {
                    let base = if r >= 0.0 { "--heat-pos" } else { "--heat-neg" };
                    (
                        format!(
                            "fill: rgba(var({base}), {:.2})",
                            0.08 + 0.55 * r.abs().min(1.0)
                        ),
                        format_number(r, 2),
                    )
                }
                None => ("fill: transparent".to_string(), "n/a".to_string()),
            };
            let tooltip = match (value, change) {
                _ if i == j => labels[i].clone(),
                (Some(r), Some(c)) => format!(
                    "{} / {}: {} ({} vs a year ago)",
                    labels[i],
                    labels[j],
                    format_number(r, 2),
                    if c >= 0.0 {
                        format!("+{}", format_number(c, 2))
                    } else {
                        format_number(c, 2)
                    }
                ),
                (Some(r), None) => {
                    format!("{} / {}: {}", labels[i], labels[j], format_number(r, 2))
                }
                _ => format!("{} / {}: not enough data", labels[i], labels[j]),
            };
            let _ = write!(
                out,
                r#"<g><title>{}</title><rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" rx="4" style="{style}"/><text class="heat-value" x="{:.1}" y="{:.1}" text-anchor="middle">{text}</text></g>"#,
                escape_xml(&tooltip),
                CELL - 3.0,
                CELL - 3.0,
                x + (CELL - 3.0) / 2.0,
                y + (CELL - 3.0) / 2.0 + 4.5,
            );
        }
    }
    out.push_str("</svg>");
    out
}

/// Histogram of `values` in `bins` equal bins, with bars at or below
/// `split` drawn as "negative" and the rest as "positive", and a vertical
/// line at `split`. `label` formats the x axis (e.g. as percentages).
pub fn histogram(
    id: &str,
    values: &[f64],
    bins: usize,
    split: f64,
    label: impl Fn(f64) -> String,
    title: &str,
    description: &str,
) -> String {
    const H: f64 = 200.0;
    const TOP: f64 = 10.0;
    const BOTTOM: f64 = 28.0;
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.len() < 2 || bins == 0 {
        return String::new();
    }
    let lo = finite
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min)
        .min(split);
    let hi = finite
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max)
        .max(split);
    if hi <= lo {
        return String::new();
    }
    let width = (hi - lo) / bins as f64;
    let mut counts = vec![0usize; bins];
    for v in &finite {
        let b = (((v - lo) / width) as usize).min(bins - 1);
        counts[b] += 1;
    }
    let tallest = counts.iter().copied().max().unwrap_or(1).max(1) as f64;
    let plot_w = WIDTH - 2.0 * MARGIN_RIGHT;
    let x = |v: f64| MARGIN_RIGHT + plot_w * (v - lo) / (hi - lo);
    let bar_w = plot_w / bins as f64;

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, H, title, description);
    for (b, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let center = lo + width * (b as f64 + 0.5);
        let height = (H - TOP - BOTTOM) * count as f64 / tallest;
        let _ = write!(
            out,
            r#"<rect class="{}" x="{:.1}" y="{:.1}" width="{:.1}" height="{height:.1}"/>"#,
            if center > split { "bar-pos" } else { "bar-neg" },
            MARGIN_RIGHT + bar_w * b as f64 + 0.5,
            H - BOTTOM - height,
            (bar_w - 1.0).max(0.5)
        );
    }
    let _ = write!(
        out,
        r#"<line class="split" x1="{sx:.1}" x2="{sx:.1}" y1="{TOP}" y2="{:.1}"/>"#,
        H - BOTTOM,
        sx = x(split)
    );
    for tick in nice_ticks(lo, hi, 5)
        .into_iter()
        .filter(|t| *t >= lo && *t <= hi)
    {
        let _ = write!(
            out,
            r#"<text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="middle">{}</text>"#,
            x(tick),
            H - 8.0,
            escape_xml(&label(tick))
        );
    }
    out.push_str("</svg>");
    out
}

/// One row of a [`forest_plot`]: an estimate with its interval, and a
/// reference value to compare it with.
pub struct ForestRow {
    pub label: String,
    pub estimate: f64,
    pub low: f64,
    pub high: f64,
    pub reference: Option<f64>,
}

/// A forest plot: one row per item, a horizontal line for the interval, a
/// dot for the estimate and a hollow diamond for the reference. Overlapping
/// intervals are easy to see at a glance.
pub fn forest_plot(id: &str, rows: &[ForestRow], title: &str, description: &str) -> String {
    const ROW: f64 = 30.0;
    const LABEL_WIDTH: f64 = 210.0;
    const TOP: f64 = 8.0;
    const BOTTOM: f64 = 30.0;
    if rows.is_empty() {
        return String::new();
    }
    let values = rows
        .iter()
        .flat_map(|r| [r.low, r.high, r.estimate].into_iter().chain(r.reference))
        .filter(|v| v.is_finite());
    let (lo, hi) = values.fold((0.0_f64, 0.0_f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let ticks = nice_ticks(lo, hi, 5);
    let (lo, hi) = (
        ticks.first().copied().unwrap_or(lo).min(lo),
        ticks.last().copied().unwrap_or(hi).max(hi),
    );
    if hi <= lo {
        return String::new();
    }
    let height = TOP + ROW * rows.len() as f64 + BOTTOM;
    let plot_w = WIDTH - LABEL_WIDTH - MARGIN_RIGHT;
    let x = |v: f64| LABEL_WIDTH + plot_w * (v - lo) / (hi - lo);
    let decimals = match ticks.as_slice() {
        [a, b, ..] => decimals_for_step(b - a),
        _ => 1,
    };

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, height, title, description);
    for &tick in &ticks {
        let _ = write!(
            out,
            r#"<line class="{}" x1="{tx:.1}" x2="{tx:.1}" y1="{TOP}" y2="{:.1}"/><text class="axis-label" x="{tx:.1}" y="{:.1}" text-anchor="middle">{}</text>"#,
            if tick == 0.0 { "split" } else { "grid" },
            height - BOTTOM,
            height - 10.0,
            format_number(tick, decimals),
            tx = x(tick)
        );
    }
    for (i, row) in rows.iter().enumerate() {
        let y = TOP + ROW * (i as f64 + 0.5);
        let _ = write!(
            out,
            r#"<text class="heat-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text><line class="interval" x1="{:.1}" x2="{:.1}" y1="{y:.1}" y2="{y:.1}"/><circle class="estimate" cx="{:.1}" cy="{y:.1}" r="4.5"><title>{}: {} (95% interval {} to {})</title></circle>"#,
            LABEL_WIDTH - 10.0,
            y + 4.0,
            escape_xml(&row.label),
            x(row.low),
            x(row.high),
            x(row.estimate),
            escape_xml(&row.label),
            format_number(row.estimate, 2),
            format_number(row.low, 2),
            format_number(row.high, 2)
        );
        if let Some(reference) = row.reference {
            let rx = x(reference);
            let _ = write!(
                out,
                r#"<path class="reference" d="M{rx:.1} {:.1}L{:.1} {y:.1}L{rx:.1} {:.1}L{:.1} {y:.1}Z"><title>Reference: {}</title></path>"#,
                y - 6.0,
                rx + 6.0,
                y + 6.0,
                rx - 6.0,
                format_number(reference, 2)
            );
        }
    }
    out.push_str("</svg>");
    out
}

/// A line of (x, y) points for [`xy_chart`].
pub struct XyLine<'a> {
    pub points: &'a [(f64, f64)],
    pub class: &'a str,
    /// Draw a dot on every point (for few, discrete points).
    pub dots: bool,
}

/// Line chart over a numeric x axis (e.g. a parameter), not over dates.
pub fn xy_chart(
    id: &str,
    lines: &[XyLine],
    x_label: &str,
    title: &str,
    description: &str,
) -> String {
    let all: Vec<(f64, f64)> = lines
        .iter()
        .flat_map(|l| l.points.iter().copied())
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .collect();
    if all.len() < 2 {
        return String::new();
    }
    let fold = |f: fn(&(f64, f64)) -> f64| {
        all.iter()
            .map(f)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let (x_min, x_max) = fold(|p| p.0);
    let (y_min, y_max) = fold(|p| p.1);
    let pad = ((y_max - y_min) * 0.08).max(0.02);
    let y_ticks = nice_ticks(y_min - pad, y_max + pad, 4);
    let (lo, hi) = (
        y_ticks.first().copied().unwrap_or(y_min).min(y_min - pad),
        y_ticks.last().copied().unwrap_or(y_max).max(y_max + pad),
    );
    let plot_w = WIDTH - MARGIN_LEFT - MARGIN_RIGHT;
    let plot_h = HEIGHT - MARGIN_TOP - MARGIN_BOTTOM;
    let x = |v: f64| {
        if x_max > x_min {
            MARGIN_LEFT + plot_w * (v - x_min) / (x_max - x_min)
        } else {
            MARGIN_LEFT + plot_w / 2.0
        }
    };
    let y = |v: f64| MARGIN_TOP + plot_h * (hi - v) / (hi - lo);
    let decimals = match y_ticks.as_slice() {
        [a, b, ..] => decimals_for_step(b - a),
        _ => 2,
    };

    let mut out = String::new();
    open_svg(&mut out, id, WIDTH, HEIGHT, title, description);
    for &tick in &y_ticks {
        let _ = write!(
            out,
            r#"<line class="grid" x1="{MARGIN_LEFT}" x2="{:.1}" y1="{yy:.1}" y2="{yy:.1}"/><text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            WIDTH - MARGIN_RIGHT,
            MARGIN_LEFT - 8.0,
            y(tick) + 4.0,
            format_number(tick, decimals),
            yy = y(tick)
        );
    }
    for tick in nice_ticks(x_min, x_max, 6)
        .into_iter()
        .filter(|t| *t >= x_min && *t <= x_max)
    {
        let _ = write!(
            out,
            r#"<text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="middle">{}</text>"#,
            x(tick),
            HEIGHT - 8.0,
            format_number(tick, 0)
        );
    }
    let _ = write!(
        out,
        r#"<text class="axis-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
        WIDTH - MARGIN_RIGHT,
        HEIGHT - 22.0,
        escape_xml(x_label)
    );
    for line in lines {
        let points: Vec<String> = line
            .points
            .iter()
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|&(a, b)| format!("{:.1},{:.1}", x(a), y(b)))
            .collect();
        if points.is_empty() {
            continue;
        }
        let _ = write!(
            out,
            r#"<polyline class="{}" points="{}"/>"#,
            line.class,
            points.join(" ")
        );
        if line.dots {
            for &(a, b) in line.points {
                let _ = write!(
                    out,
                    r#"<circle class="{}-dot" cx="{:.1}" cy="{:.1}" r="3"/>"#,
                    line.class,
                    x(a),
                    y(b)
                );
            }
        }
    }
    out.push_str("</svg>");
    out
}

/// A rectangular grid of numbers (e.g. the Sharpe ratio of every parameter
/// pair), colored by how far each value is from `center`: blue above, red
/// below, stronger with the distance (full at `scale`). Every cell shows
/// its value, so color is never the only signal.
pub struct Grid<'a> {
    pub row_title: &'a str,
    pub column_title: &'a str,
    pub rows: &'a [String],
    pub columns: &'a [String],
    /// `values[row][column]`; `None` for an empty cell.
    pub values: &'a [Vec<Option<f64>>],
    pub center: f64,
    pub scale: f64,
}

pub fn grid_heatmap(id: &str, grid: &Grid, title: &str, description: &str) -> String {
    const CELL_W: f64 = 52.0;
    const CELL_H: f64 = 32.0;
    const LABEL_WIDTH: f64 = 96.0;
    const HEADER_HEIGHT: f64 = 44.0;
    let (rows, columns) = (grid.rows.len(), grid.columns.len());
    if rows == 0 || columns == 0 {
        return String::new();
    }
    let width = LABEL_WIDTH + CELL_W * columns as f64 + 4.0;
    let height = HEADER_HEIGHT + CELL_H * rows as f64 + 4.0;
    let mut out = String::new();
    open_svg(&mut out, id, width, height, title, description);

    let _ = write!(
        out,
        r#"<text class="heat-title" x="{:.1}" y="14" text-anchor="middle">{}</text>"#,
        LABEL_WIDTH + CELL_W * columns as f64 / 2.0,
        escape_xml(grid.column_title)
    );
    let _ = write!(
        out,
        r#"<text class="heat-title" x="4" y="14">{}</text>"#,
        escape_xml(grid.row_title)
    );
    for (j, label) in grid.columns.iter().enumerate() {
        let _ = write!(
            out,
            r#"<text class="heat-label" x="{:.1}" y="{:.1}" text-anchor="middle">{}</text>"#,
            LABEL_WIDTH + CELL_W * (j as f64 + 0.5),
            HEADER_HEIGHT - 8.0,
            escape_xml(label)
        );
    }
    for (i, label) in grid.rows.iter().enumerate() {
        let _ = write!(
            out,
            r#"<text class="heat-label" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            LABEL_WIDTH - 8.0,
            HEADER_HEIGHT + CELL_H * (i as f64 + 0.5) + 4.0,
            escape_xml(label)
        );
    }
    for i in 0..rows {
        for j in 0..columns {
            let Some(value) = grid.values.get(i).and_then(|r| r.get(j)).copied().flatten() else {
                continue;
            };
            let x = LABEL_WIDTH + CELL_W * j as f64;
            let y = HEADER_HEIGHT + CELL_H * i as f64;
            let gap = value - grid.center;
            let base = if gap >= 0.0 {
                "--heat-pos"
            } else {
                "--heat-neg"
            };
            let strength = if grid.scale > 0.0 {
                (gap.abs() / grid.scale).min(1.0)
            } else {
                0.0
            };
            let _ = write!(
                out,
                r#"<g><title>{} {}, {} {}: {}</title><rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" rx="3" style="fill: rgba(var({base}), {:.2})"/><text class="heat-value" x="{:.1}" y="{:.1}" text-anchor="middle">{}</text></g>"#,
                escape_xml(grid.row_title),
                escape_xml(&grid.rows[i]),
                escape_xml(grid.column_title),
                escape_xml(&grid.columns[j]),
                format_number(value, 2),
                CELL_W - 3.0,
                CELL_H - 3.0,
                0.06 + 0.6 * strength,
                x + (CELL_W - 3.0) / 2.0,
                y + (CELL_H - 3.0) / 2.0 + 4.5,
                format_number(value, 2)
            );
        }
    }
    out.push_str("</svg>");
    out
}

/// Semicircular gauge with four bands (Calm, Normal, Tense, Stressed) and
/// a needle at `score`, from 0 to 3. Band edges are `thresholds`.
pub fn regime_gauge(
    id: &str,
    score: Option<f64>,
    thresholds: [f64; 3],
    title: &str,
    description: &str,
) -> String {
    const W: f64 = 240.0;
    const H: f64 = 140.0;
    const CX: f64 = 120.0;
    const CY: f64 = 124.0;
    const R_OUT: f64 = 104.0;
    const R_IN: f64 = 72.0;
    const MAX_SCORE: f64 = 3.0;

    // Score 0 is on the left (180°), 3 on the right (0°).
    let point = |score: f64, radius: f64| {
        let angle = std::f64::consts::PI * (1.0 - (score / MAX_SCORE).clamp(0.0, 1.0));
        (CX + radius * angle.cos(), CY - radius * angle.sin())
    };

    let mut out = String::new();
    open_svg(&mut out, id, W, H, title, description);
    let edges = [0.0, thresholds[0], thresholds[1], thresholds[2], MAX_SCORE];
    let classes = [
        "gauge-calm",
        "gauge-normal",
        "gauge-tense",
        "gauge-stressed",
    ];
    for (k, class) in classes.iter().enumerate() {
        let (a, b) = (edges[k], edges[k + 1]);
        let (x1, y1) = point(a, R_OUT);
        let (x2, y2) = point(b, R_OUT);
        let (x3, y3) = point(b, R_IN);
        let (x4, y4) = point(a, R_IN);
        let _ = write!(
            out,
            r#"<path class="{class}" d="M{x1:.1},{y1:.1} A{R_OUT},{R_OUT} 0 0 1 {x2:.1},{y2:.1} L{x3:.1},{y3:.1} A{R_IN},{R_IN} 0 0 0 {x4:.1},{y4:.1} Z"/>"#
        );
    }
    let _ = write!(
        out,
        r#"<text class="gauge-text" x="{:.1}" y="{:.1}" text-anchor="start">Calm</text><text class="gauge-text" x="{:.1}" y="{:.1}" text-anchor="end">Stressed</text>"#,
        CX - R_OUT,
        CY + 14.0,
        CX + R_OUT,
        CY + 14.0
    );
    if let Some(score) = score {
        let (x, y) = point(score, R_OUT - 4.0);
        let _ = write!(
            out,
            r#"<line class="gauge-needle" x1="{CX}" y1="{CY}" x2="{x:.1}" y2="{y:.1}"/><circle class="gauge-hub" cx="{CX}" cy="{CY}" r="6"/>"#
        );
    }
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_ticks_by_range() {
        assert_eq!(log_ticks(0.8, 60.0), [1.0, 2.0, 5.0, 10.0, 20.0, 50.0]);
        // Too many 1-2-5 ticks: only powers of ten.
        assert_eq!(log_ticks(0.9, 3000.0), [1.0, 10.0, 100.0, 1000.0]);
        // A narrow range falls back to evenly spaced ticks.
        let narrow = log_ticks(1.02, 1.38);
        assert!(narrow.len() >= 2 && narrow.iter().all(|&t| (1.02..=1.38).contains(&t)));
        // A short range gets intermediate steps.
        assert_eq!(log_ticks(0.75, 3.2), [1.0, 1.5, 2.0, 3.0]);
        assert!(log_ticks(0.0, 2.0).is_empty());
    }

    #[test]
    fn log_line_chart_draws_positive_values() {
        let d = dates(3);
        let values = [Some(1.0), Some(10.0), Some(100.0)];
        let svg = log_line_chart(
            "g",
            &d,
            &[Line {
                values: &values,
                class: "line-a",
            }],
            "Growth",
            "Desc",
        );
        assert!(svg.contains(r#"<polyline class="line-a""#));
        assert!(svg.contains(">10<") && svg.contains(">100<"));
        // Equal ratios are equal distances: the middle point is halfway up.
        let points = svg.split("points=\"").nth(1).unwrap();
        let ys: Vec<f64> = points
            .split('"')
            .next()
            .unwrap()
            .split_whitespace()
            .map(|p| p.split(',').nth(1).unwrap().parse().unwrap())
            .collect();
        assert!(((ys[0] + ys[2]) / 2.0 - ys[1]).abs() < 0.11);
        assert!(log_line_chart("g", &d, &[], "t", "d").is_empty());
    }

    #[test]
    fn markers_are_triangles_with_tooltips() {
        let d = dates(3);
        let values = [Some(1.0), Some(2.0), Some(3.0)];
        let markers = [
            Marker {
                index: 0,
                value: 1.0,
                shape: MarkerShape::Up,
                label: "In <here>".to_string(),
            },
            Marker {
                index: 2,
                value: 3.0,
                shape: MarkerShape::Down,
                label: "Out".to_string(),
            },
        ];
        let lines = [Line {
            values: &values,
            class: "line-a",
        }];
        let svg = line_chart_with_markers("m", &d, &lines, &markers, "t", "d");
        assert!(svg.contains(r#"<path class="marker-up""#));
        assert!(svg.contains(r#"<path class="marker-down""#));
        assert!(svg.contains("<title>In &lt;here&gt;</title>"));
        // Without markers it is the plain line chart.
        assert_eq!(line_chart("m", &d, &lines, "t", "d"), {
            line_chart_with_markers("m", &d, &lines, &[], "t", "d")
        });
    }

    #[test]
    fn grid_heatmap_colors_around_the_center() {
        let rows = vec!["5".to_string(), "10".to_string()];
        let columns = vec!["50".to_string(), "100".to_string()];
        let values = vec![vec![Some(0.8), Some(0.5)], vec![None, Some(0.2)]];
        let grid = Grid {
            row_title: "Fast",
            column_title: "Slow",
            rows: &rows,
            columns: &columns,
            values: &values,
            center: 0.5,
            scale: 0.3,
        };
        let svg = grid_heatmap("g", &grid, "Title", "Desc");
        assert_eq!(svg.matches("<rect").count(), 3, "empty cells are not drawn");
        assert!(
            svg.contains("--heat-pos), 0.66"),
            "0.3 above: full strength"
        );
        assert!(svg.contains("--heat-neg), 0.66"));
        assert!(svg.contains("<title>Fast 5, Slow 50: 0.80</title>"));
        let empty = Grid { rows: &[], ..grid };
        assert!(grid_heatmap("g", &empty, "t", "d").is_empty());
    }

    #[test]
    fn histogram_bars_and_split() {
        let values: Vec<f64> = (0..100).map(|i| (i as f64 - 30.0) / 100.0).collect();
        let svg = histogram("h", &values, 10, 0.0, |v| format!("{v:.1}"), "t", "d");
        assert_eq!(svg.matches("<rect").count(), 10);
        // 30 values at or below zero: three negative bins.
        assert_eq!(svg.matches(r#"class="bar-neg""#).count(), 3);
        assert!(svg.contains(r#"class="split""#));
        assert!(histogram("h", &[1.0], 10, 0.0, |v| v.to_string(), "t", "d").is_empty());
    }

    #[test]
    fn forest_plot_draws_intervals_and_references() {
        let rows = vec![
            ForestRow {
                label: "S&P <500>".to_string(),
                estimate: 0.5,
                low: 0.2,
                high: 0.8,
                reference: Some(0.52),
            },
            ForestRow {
                label: "Gold".to_string(),
                estimate: -0.1,
                low: -0.4,
                high: 0.2,
                reference: None,
            },
        ];
        let svg = forest_plot("f", &rows, "t", "d");
        assert_eq!(svg.matches(r#"class="interval""#).count(), 2);
        assert_eq!(svg.matches(r#"class="reference""#).count(), 1);
        assert!(svg.contains("S&amp;P &lt;500&gt;"));
        assert!(svg.contains(r#"class="split""#), "a line at zero");
        assert!(forest_plot("f", &[], "t", "d").is_empty());
    }

    #[test]
    fn xy_chart_places_points_by_value() {
        let a = [(10.0, 0.2), (100.0, 0.5), (300.0, 0.4)];
        let flat = [(10.0, 0.45), (300.0, 0.45)];
        let svg = xy_chart(
            "xy",
            &[
                XyLine {
                    points: &a,
                    class: "line-s1",
                    dots: true,
                },
                XyLine {
                    points: &flat,
                    class: "line-hold",
                    dots: false,
                },
            ],
            "sessions",
            "t",
            "d",
        );
        assert_eq!(svg.matches("<circle").count(), 3);
        assert!(svg.contains(r#"class="line-s1-dot""#));
        assert!(svg.contains(">sessions<"));
        // x = 10 sits on the left margin, x = 300 on the right one.
        assert!(svg.contains(&format!("{:.1},", MARGIN_LEFT)));
        assert!(svg.contains(&format!("{:.1},", WIDTH - MARGIN_RIGHT)));
        assert!(xy_chart("xy", &[], "x", "t", "d").is_empty());
    }

    #[test]
    fn drawdown_lines_are_labelled_in_percent() {
        let d = dates(3);
        let values = [Some(0.0), Some(-0.35), Some(-0.1)];
        let svg = drawdown_lines_chart(
            "dd",
            &d,
            &[Line {
                values: &values,
                class: "line-a",
            }],
            "t",
            "d",
        );
        assert!(svg.contains(">0%<") && svg.contains("-20%"));
        assert!(!svg.contains(">10%<"), "nothing above zero");
    }

    #[test]
    fn sample_indices_keep_ends() {
        assert_eq!(sample_indices(5, 10), [0, 1, 2, 3, 4]);
        let idx = sample_indices(1000, 4);
        assert_eq!(idx, [0, 333, 666, 999]);
    }

    fn dates(n: usize) -> Vec<NaiveDate> {
        let start = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect()
    }

    /// Every number in `points="..."` / `d="..."` attributes, to check that
    /// the drawing stays inside the view box.
    fn coordinates(svg: &str) -> Vec<f64> {
        let mut out = Vec::new();
        for attr in ["points=\"", " d=\""] {
            for part in svg.split(attr).skip(1) {
                let body = part.split('"').next().unwrap();
                for token in body.split(|c: char| c == ' ' || c == ',' || c.is_ascii_alphabetic()) {
                    if let Ok(v) = token.parse::<f64>() {
                        out.push(v);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn escapes_xml() {
        assert_eq!(
            escape_xml(r#"S&P <500> "x""#),
            "S&amp;P &lt;500&gt; &quot;x&quot;"
        );
    }

    #[test]
    fn nice_ticks_are_round() {
        assert_eq!(nice_ticks(0.0, 100.0, 4), [0.0, 25.0, 50.0, 75.0, 100.0]);
        assert_eq!(nice_ticks(-0.57, 0.0, 4), [-0.6, -0.4, -0.2, 0.0]);
        assert_eq!(
            nice_ticks(6812.0, 7420.0, 4),
            [6800.0, 7000.0, 7200.0, 7400.0, 7600.0]
        );
        assert_eq!(nice_ticks(1.0, 1.0, 4), [1.0]);
        assert!(nice_ticks(f64::NAN, 1.0, 4).is_empty());
    }

    #[test]
    fn decimals_follow_the_step() {
        assert_eq!(decimals_for_step(200.0), 0);
        assert_eq!(decimals_for_step(2.5), 1);
        assert_eq!(decimals_for_step(0.05), 2);
    }

    #[test]
    fn sparkline_has_one_point_per_value() {
        let svg = sparkline(&[1.0, 3.0, 2.0, 5.0], "Last 3 months & more");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains(r#"aria-label="Last 3 months &amp; more""#));
        let points = svg
            .split("points=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert_eq!(points.split(' ').count(), 4);
        // Highest value at the top (y = padding), lowest at the bottom.
        assert!(points.ends_with("117.0,3.0"));
        assert!(points.starts_with("3.0,29.0"));
    }

    #[test]
    fn sparkline_needs_two_points() {
        assert!(sparkline(&[1.0], "x").is_empty());
        assert!(sparkline(&[], "x").is_empty());
    }

    #[test]
    fn line_chart_breaks_lines_at_gaps_and_stays_in_bounds() {
        let price = [Some(10.0), Some(12.0), Some(11.0), Some(13.0)];
        let average = [None, None, Some(11.0), Some(12.0)];
        let gappy = [Some(10.0), None, Some(12.0), Some(13.0)];
        let svg = line_chart(
            "t",
            &dates(4),
            &[
                Line {
                    values: &price,
                    class: "line-price",
                },
                Line {
                    values: &average,
                    class: "line-ma-long",
                },
                Line {
                    values: &gappy,
                    class: "x",
                },
            ],
            "Price",
            "desc",
        );
        assert_eq!(svg.matches(r#"class="line-price""#).count(), 1);
        assert_eq!(svg.matches(r#"class="line-ma-long""#).count(), 1);
        assert_eq!(svg.matches(r#"class="x""#).count(), 2); // split by the gap
        assert!(svg.contains(r#"<title id="t-title">Price</title>"#));
        for v in coordinates(&svg) {
            assert!((0.0..=WIDTH).contains(&v), "{v} out of bounds");
        }
    }

    #[test]
    fn area_chart_is_closed_and_below_zero_line() {
        let svg = area_chart("dd", &dates(3), &[0.0, -0.2, -0.1], "Drawdown", "desc");
        let d = svg
            .split(" d=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert!(d.starts_with('M') && d.ends_with('Z'));
        for v in coordinates(&svg) {
            assert!((0.0..=WIDTH).contains(&v));
        }
        assert!(svg.contains("-20%"));
    }

    #[test]
    fn downsample_keeps_the_minimum() {
        let mut values: Vec<f64> = (0..1000)
            .map(|i| if i == 537 { -0.9 } else { -0.1 })
            .collect();
        values[999] = -0.05; // today
        let (d, v) = downsample_min(&dates(1000), &values, 100);
        assert!(v.len() <= 101);
        assert_eq!(d.len(), v.len());
        assert!(v.contains(&-0.9));
        assert_eq!(v.last(), Some(&-0.05));
        let (_, short) = downsample_min(&dates(5), &[1.0, 2.0, 3.0, 4.0, 5.0], 100);
        assert_eq!(short.len(), 5);
    }

    #[test]
    fn heatmap_shows_numbers_in_every_cell() {
        let labels = vec!["S&P 500".to_string(), "Gold".to_string()];
        let values = vec![vec![Some(1.0), Some(-0.25)], vec![Some(-0.25), Some(1.0)]];
        let changes = vec![vec![Some(0.0), Some(0.1)], vec![Some(0.1), Some(0.0)]];
        let svg = heatmap("c", &labels, &values, &changes, "Correlations", "desc");
        assert_eq!(svg.matches("<rect").count(), 4);
        assert!(svg.contains(">-0.25</text>"));
        assert!(svg.contains("S&amp;P 500 / Gold: -0.25 (+0.10 vs a year ago)"));
        assert!(svg.contains("--heat-neg"));
        assert!(heatmap("c", &[], &[], &[], "t", "d").is_empty());
    }

    #[test]
    fn gauge_needle_points_at_the_score() {
        let svg = regime_gauge("g", Some(0.0), [0.75, 1.5, 2.25], "Regime", "desc");
        assert_eq!(svg.matches("<path").count(), 4);
        // Score 0: needle points straight left from the hub at (120, 124).
        assert!(svg.contains(r#"x2="20.0" y2="124.0""#));
        let none = regime_gauge("g", None, [0.75, 1.5, 2.25], "Regime", "desc");
        assert!(!none.contains("gauge-needle"));
    }
}
