//! Renders the static website into `public/`.
//!
//! Templates live in `templates/` and are compiled into the program by
//! askama, so a typo in a field name is a compile error. Every value is
//! formatted here, in Rust, so the templates contain no logic beyond loops
//! and `if`s. Askama escapes HTML in every value automatically.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use askama::Template;
use chrono::{DateTime, NaiveDate, Utc};

use crate::analysis::{
    AnalyzedAsset, AssetMetrics, MIN_PERCENTILE_HISTORY, PERCENTILE_YEARS, SLOPE_LOOKBACK,
    SMA_LONG, SMA_SHORT, VOL_LONG, VOL_SHORT,
};
use crate::analysis::{CORRELATION_LAG, CORRELATION_WINDOW, Correlations};
use crate::charts::{self, Grid, Line, Marker, MarkerShape, XyLine};
use crate::data::SUSPICIOUS_JUMP;
use crate::format::{
    NOT_AVAILABLE, format_date, format_datetime, format_number, format_percent, format_price,
    format_signed_percent,
};
use crate::lab::{self, AssetResults, PortfolioResults};
use crate::metrics::{self, UNUSUAL_SIGMAS};
use crate::regime::{
    BREADTH_THRESHOLDS, MIN_SIGNALS, PERCENTILE_THRESHOLDS, REGIME_THRESHOLDS, Regime,
    RegimeAssessment, Signal,
};

const STYLE_CSS: &str = include_str!("../static/style.css");
const FAVICON_SVG: &str = include_str!("../static/favicon.svg");
/// Preview image for links shared on LinkedIn and others (they don't accept
/// SVG). `include_bytes!` embeds a binary file, as `include_str!` does text.
const OG_IMAGE_PNG: &[u8] = include_bytes!("../static/og-image.png");
const OG_QUANT_PNG: &[u8] = include_bytes!("../static/og-quant.png");

/// Public address of the site, used for canonical and Open Graph URLs.
pub const DEFAULT_BASE_URL: &str = "https://francfer-art.github.io/Pulso/";

/// Everything the website is built from.
pub struct SiteInput<'a> {
    pub assets: &'a [AnalyzedAsset],
    pub regime: &'a RegimeAssessment,
    /// Sentences of the text summary.
    pub summary: &'a [String],
    pub correlations: &'a Correlations,
    /// Name of the data provider, e.g. "Yahoo Finance".
    pub source: &'a str,
    /// When the data was last updated.
    pub updated_at: DateTime<Utc>,
    pub build_id: &'a str,
    /// Absolute URL of the site root, ending in `/`.
    pub base_url: &'a str,
    /// Strategy lab results, one entry per lab asset (may be empty).
    pub lab: &'a [AssetResults],
    /// Multi-market rules of the lab (may be empty).
    pub portfolios: &'a [PortfolioResults],
    /// What followed each regime of the thermometer, if it could be computed.
    pub regime_study: Option<&'a lab::regime_study::RegimeStudy>,
}

/// Everything that can go wrong while writing the site.
#[derive(Debug)]
pub enum SiteError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Render(askama::Error),
}

impl fmt::Display for SiteError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            SiteError::Io { path, source } => {
                write!(f, "cannot write {}: {source}", path.display())
            }
            SiteError::Render(err) => write!(f, "cannot render a page: {err}"),
        }
    }
}

impl std::error::Error for SiteError {}

impl From<askama::Error> for SiteError {
    fn from(err: askama::Error) -> SiteError {
        SiteError::Render(err)
    }
}

// --- View models: what the templates see ------------------------------------

/// Fields shared by every page (used by `base.html`).
struct Common {
    title: String,
    description: String,
    canonical_url: String,
    base_url: String,
    /// Path from the page to the site root: "" or "../", or the absolute
    /// base URL for the 404 page, which can be served from any path.
    root: String,
    source: String,
    updated: String,
    build_id: String,
    /// Preview image for shared links, and its description.
    og_image: &'static str,
    og_alt: &'static str,
}

/// A formatted number plus a CSS class (`pos`, `neg` or none). The sign is
/// always part of the text, so color is never the only signal.
struct Cell {
    text: String,
    class: &'static str,
}

impl Cell {
    fn plain(text: String) -> Cell {
        Cell { text, class: "" }
    }

    /// A signed percentage, colored by its sign.
    fn signed(ratio: Option<f64>) -> Cell {
        match ratio {
            Some(r) => Cell {
                text: format_signed_percent(r, 2),
                class: sign_class(r),
            },
            None => Cell::plain(NOT_AVAILABLE.to_string()),
        }
    }
}

fn sign_class(value: f64) -> &'static str {
    // Rounded to 2 decimals in percent, anything this small displays as 0.00%.
    if value > 0.000_05 {
        "pos"
    } else if value < -0.000_05 {
        "neg"
    } else {
        ""
    }
}

/// One labelled value on an asset page.
struct Item {
    label: String,
    value: Cell,
}

impl Item {
    fn new(label: impl Into<String>, value: Cell) -> Item {
        Item {
            label: label.into(),
            value,
        }
    }
}

struct IndexRow {
    name: String,
    href: String,
    /// Close date, plus the currency when known: "Nov 27, 2026 · USD".
    date: String,
    close: String,
    returns: Vec<Cell>,
    trend: String,
    vol: String,
    percentile: String,
    drawdown: Cell,
    stale: bool,
    /// e.g. "+2.3σ move", or empty.
    unusual: String,
    /// Inline SVG of the last 3 months.
    spark: String,
}

/// A group of rows in the home-page table, under its own heading.
struct TableSection {
    title: String,
    rows: Vec<IndexRow>,
}

/// One input of the regime, as shown in the regime card.
struct SignalRow {
    label: String,
    value: String,
    points: String,
}

/// One row of the accessible correlation table.
struct CorrelationRow {
    label: String,
    cells: Vec<String>,
}

#[derive(Template)]
#[template(path = "index.html")]
struct IndexPage {
    common: Common,
    as_of: String,
    /// One sentence from the strategy lab, linking to it ("" without data).
    lab_teaser: String,
    sections: Vec<TableSection>,
    /// Columns of the asset table (for the section heading rows).
    columns: usize,
    regime_label: String,
    regime_slug: String,
    gauge: String,
    signals: Vec<SignalRow>,
    summary: Vec<String>,
    heatmap: String,
    correlation_labels: Vec<String>,
    correlation_rows: Vec<CorrelationRow>,
    correlation_note: String,
    correlation_window: usize,
}

#[derive(Template)]
#[template(path = "asset.html")]
struct AssetPage {
    common: Common,
    name: String,
    ticker: String,
    kind: String,
    /// e.g. "USD", or empty.
    currency: String,
    date: String,
    close: String,
    day: Cell,
    stale: bool,
    unusual: String,
    is_level: bool,
    level_percentile: String,
    returns: Vec<Item>,
    risk: Vec<Item>,
    drawdown: Vec<Item>,
    /// Inline SVG charts (empty when there is not enough data).
    price_chart: String,
    drawdown_chart: String,
}

/// One rule's row in a lab results table.
struct QuantRow {
    rule: String,
    cagr: Cell,
    /// CAGR lost to trading costs, e.g. "-0.7%" (empty for benchmarks).
    cost_drag: String,
    volatility: String,
    max_drawdown: Cell,
    exposure: String,
    trades: String,
    growth: String,
}

/// One rule's risk-adjusted statistics (phase L2).
struct RiskRow {
    rule: String,
    sharpe: String,
    interval: String,
    psr: String,
    sortino: String,
    calmar: String,
    ulcer: String,
    turnover: String,
    best_year: Cell,
    worst_year: Cell,
}

/// One entry or exit of a rule, newest first.
struct DecisionRow {
    date: String,
    decision: String,
    /// "▲" or "▼", matching the chart markers.
    symbol: &'static str,
    close: String,
    /// For exits: price change while the rule was in the market.
    change: Cell,
}

/// A line in a chart legend: CSS class of the swatch and its label.
struct LegendItem {
    class: String,
    label: String,
}

/// One rule's entries and exits on a market page.
struct RuleActivity {
    /// The weight moves continuously: a weight chart instead of ▲/▼.
    continuous: bool,
    name: String,
    /// The rule's page across every market.
    href: String,
    anchor: String,
    description: String,
    position: String,
    stays: String,
    chart: String,
    legend: Vec<LegendItem>,
    decisions: Vec<DecisionRow>,
}

/// One rule's Monte Carlo row on a market page.
struct McRow {
    rule: String,
    cagr: String,
    drawdown: String,
    beats_cagr: String,
    beats_sharpe: String,
    better_than: String,
}

/// One rule's histogram of CAGR differences.
struct McFigure {
    chart: String,
    caption: String,
}

/// The Monte Carlo section of a market page (phase L5).
struct MonteCarloView {
    rows: Vec<McRow>,
    figures: Vec<McFigure>,
}

/// A market's row in a markets × rules table of the overview.
struct MatrixRow {
    name: String,
    href: String,
    cells: Vec<String>,
}

/// One walk-forward year: the variant chosen with the past only.
struct ChoiceRow {
    year: i32,
    variant: String,
}

/// The overfitting section of a market page (phase L4).
struct OverfittingView {
    sentences: Vec<String>,
    /// Sharpe ratio against the lookback, for filters and momentum.
    lookback_chart: String,
    /// Sharpe ratio of every average crossover.
    crossover_chart: String,
    choices: Vec<ChoiceRow>,
}

/// One market's page in the quant analysis section.
#[derive(Template)]
#[template(path = "quant_asset.html")]
struct QuantAssetPage {
    common: Common,
    name: String,
    ticker: String,
    since: String,
    until: String,
    years: String,
    chart: String,
    /// Drawdowns of every rule over the whole period.
    drawdown_chart: String,
    legend: Vec<LegendItem>,
    rows: Vec<QuantRow>,
    risk_rows: Vec<RiskRow>,
    notes: Vec<String>,
    activities: Vec<RuleActivity>,
    overfitting: Option<OverfittingView>,
    montecarlo: Option<MonteCarloView>,
    scenarios: String,
    monkeys: String,
}

/// One market's weight in a portfolio.
struct WeightRow {
    market: String,
    weight: String,
}

/// A multi-market rule's page.
#[derive(Template)]
#[template(path = "quant_portfolio.html")]
struct QuantPortfolioPage {
    common: Common,
    name: String,
    description: String,
    since: String,
    until: String,
    years: String,
    chart: String,
    legend: Vec<LegendItem>,
    rows: Vec<QuantRow>,
    risk_rows: Vec<RiskRow>,
    weights: Vec<WeightRow>,
    /// When the last rebalancing was decided, as a sentence.
    rebalanced: String,
}

/// One row of the regime study on the overview.
struct StudyRow {
    regime: String,
    /// CSS class of the regime's color, e.g. "regime-calm" (empty for all days).
    class: String,
    days: String,
    share: String,
    mean: Cell,
    interval: String,
    positive: String,
    volatility: String,
}

/// One portfolio on the overview.
struct PortfolioRow {
    name: String,
    href: String,
    since: String,
    cagr: Cell,
    sharpe: String,
    interval: String,
    max_drawdown: Cell,
    /// The same statistics for equal weights of the same markets.
    equal_cagr: Cell,
    equal_sharpe: String,
    weights: String,
}

/// One market's overfitting checks on the overview.
struct OverfittingRow {
    market: String,
    href: String,
    best: String,
    best_sharpe: String,
    luck: String,
    deflated: String,
    pbo: String,
    walk_forward: Cell,
    always: String,
}

/// A rule of the catalogue, as listed on the overview.
struct StrategyItem {
    name: String,
    description: String,
    /// Its page, e.g. "rule-200-day-filter.html".
    href: String,
}

/// One market on a rule's page.
struct RuleMarketRow {
    market: String,
    href: String,
    standing: StandingCell,
    cagr: Cell,
    benchmark_cagr: Cell,
    sharpe: String,
    interval: String,
    benchmark_sharpe: String,
    max_drawdown: Cell,
    benchmark_drawdown: Cell,
    cost_drag: String,
    ahead: String,
    random: String,
}

/// A rule of the catalogue across every market.
#[derive(Template)]
#[template(path = "quant_rule.html")]
struct QuantRulePage {
    common: Common,
    name: String,
    description: String,
    sentences: Vec<String>,
    forest: String,
    rows: Vec<RuleMarketRow>,
}

/// One market's data on the lab's methodology page.
struct DataRow {
    market: String,
    ticker: String,
    since: String,
}

#[derive(Template)]
#[template(path = "quant_methodology.html")]
struct QuantMethodologyPage {
    common: Common,
    data: Vec<DataRow>,
    cost_bps: String,
    cost_percent: String,
    variants: usize,
    walk_forward_years: i32,
    scenarios: String,
    monkeys: String,
    mean_block: String,
    horizon: usize,
}

/// Where one rule stands on one market.
struct StandingCell {
    symbol: &'static str,
    text: String,
    class: &'static str,
}

/// One market's row in the "where each rule stands" table.
struct StandingRow {
    name: String,
    href: String,
    cells: Vec<StandingCell>,
}

/// One recent decision on the overview.
struct RecentRow {
    date: String,
    market: String,
    href: String,
    rule: String,
    symbol: &'static str,
    decision: String,
    class: &'static str,
}

/// A link to a market page, with its period.
struct MarketLink {
    name: String,
    href: String,
    ticker: String,
    since: String,
    years: String,
}

#[derive(Template)]
#[template(path = "quant.html")]
struct QuantPage {
    common: Common,
    as_of: String,
    /// "The lab in brief": rule-based sentences.
    brief: Vec<String>,
    strategies: Vec<StrategyItem>,
    standings: Vec<StandingRow>,
    /// The latest decisions, shown first.
    recent: Vec<RecentRow>,
    /// The rest of the period's decisions, in a collapsed list.
    recent_more: Vec<RecentRow>,
    recent_days: u64,
    markets: Vec<MarketLink>,
    portfolios: Vec<PortfolioRow>,
    overfitting: Vec<OverfittingRow>,
    /// Monte Carlo: share of histories ahead of always invested, and share
    /// of random rules beaten, markets × rules.
    mc_beats: Vec<MatrixRow>,
    mc_random: Vec<MatrixRow>,
    scenarios: String,
    monkeys: String,
    variants: usize,
    /// The regime study ("" fields when it could not be computed).
    study_rows: Vec<StudyRow>,
    study_market: String,
    study_period: String,
    study_horizon: usize,
}

#[derive(Template)]
#[template(path = "404.html")]
struct NotFoundPage {
    common: Common,
}

#[derive(Template)]
#[template(path = "methodology.html")]
struct MethodologyPage {
    common: Common,
    vol_short: usize,
    vol_long: usize,
    sma_short: usize,
    sma_long: usize,
    slope_lookback: usize,
    percentile_years: usize,
    min_history: usize,
    unusual_sigmas: String,
    suspicious_jump: String,
    correlation_window: usize,
    correlation_lag: usize,
    breadth_thresholds: Vec<String>,
    percentile_thresholds: Vec<String>,
    regime_thresholds: Vec<String>,
    min_signals: usize,
}

// --- Building the pages -------------------------------------------------------

/// Writes the whole site into `out_dir`.
pub fn build_site(out_dir: &Path, input: &SiteInput) -> Result<(), SiteError> {
    let metrics: Vec<AssetMetrics> = input.assets.iter().map(|a| a.metrics.clone()).collect();
    let as_of = crate::analysis::as_of_date(&metrics)
        .map(format_date)
        .unwrap_or_else(|| NOT_AVAILABLE.to_string());
    let regime_label = input
        .regime
        .regime
        .map(Regime::label)
        .unwrap_or("Not enough data");
    let correlations = input.correlations;

    let index = IndexPage {
        common: common(
            input,
            "Pulso · Daily market thermometer",
            &format!(
                "How calm or stressed markets look today: volatility, trend, drawdowns and correlations of major assets. Closing prices as of {as_of}."
            ),
            "index.html",
            "",
        ),
        as_of: as_of.clone(),
        lab_teaser: lab::brief::brief(input.lab, input.regime_study)
            .into_iter()
            .next()
            .unwrap_or_default(),
        sections: table_sections(input.assets),
        columns: ASSET_TABLE_COLUMNS,
        regime_label: regime_label.to_string(),
        regime_slug: input
            .regime
            .regime
            .map(Regime::slug)
            .unwrap_or("none")
            .to_string(),
        gauge: charts::regime_gauge(
            "regime",
            input.regime.score,
            REGIME_THRESHOLDS,
            &format!("Market regime: {regime_label}"),
            &match input.regime.score {
                Some(score) => format!(
                    "Gauge from Calm to Stressed. The score is {} out of 3.",
                    format_number(score, 2)
                ),
                None => "Gauge from Calm to Stressed. Not enough data for a score.".to_string(),
            },
        ),
        signals: signal_rows(input.regime),
        summary: input.summary.to_vec(),
        heatmap: charts::heatmap(
            "correlations",
            &correlations.labels,
            &correlations.now,
            &correlation_changes(correlations),
            &format!("Correlation of daily returns over the last {CORRELATION_WINDOW} sessions"),
            "Matrix of Pearson correlations between every pair of assets, from -1 to 1. Each cell shows its value.",
        ),
        correlation_labels: correlations.labels.clone(),
        correlation_rows: correlation_rows(correlations),
        correlation_note: biggest_correlation_change(correlations),
        correlation_window: CORRELATION_WINDOW,
    };
    write(&out_dir.join("index.html"), &index.render()?)?;

    for item in input.assets {
        let page = asset_page(input, item);
        let path = out_dir
            .join("assets")
            .join(format!("{}.html", item.metrics.id));
        write(&path, &page.render()?)?;
    }

    let methodology = MethodologyPage {
        common: common(
            input,
            "Methodology · Pulso",
            "How every number on Pulso is computed: returns, volatility, percentiles, trend, drawdown and unusual moves.",
            "methodology.html",
            "",
        ),
        vol_short: VOL_SHORT,
        vol_long: VOL_LONG,
        sma_short: SMA_SHORT,
        sma_long: SMA_LONG,
        slope_lookback: SLOPE_LOOKBACK,
        percentile_years: PERCENTILE_YEARS,
        min_history: MIN_PERCENTILE_HISTORY,
        unusual_sigmas: format_number(UNUSUAL_SIGMAS, 0),
        suspicious_jump: format_percent(SUSPICIOUS_JUMP, 0),
        correlation_window: CORRELATION_WINDOW,
        correlation_lag: CORRELATION_LAG,
        breadth_thresholds: BREADTH_THRESHOLDS
            .iter()
            .map(|t| format_percent(*t, 0))
            .collect(),
        percentile_thresholds: PERCENTILE_THRESHOLDS
            .iter()
            .map(|t| format_number(*t, 0))
            .collect(),
        regime_thresholds: REGIME_THRESHOLDS
            .iter()
            .map(|t| format_number(*t, 2))
            .collect(),
        min_signals: MIN_SIGNALS,
    };
    write(&out_dir.join("methodology.html"), &methodology.render()?)?;

    write_quant_pages(out_dir, input)?;

    let not_found = NotFoundPage {
        common: common(
            input,
            "Page not found · Pulso",
            "This page does not exist.",
            "404.html",
            input.base_url,
        ),
    };
    write(&out_dir.join("404.html"), not_found.render()?)?;

    write(&out_dir.join("style.css"), STYLE_CSS)?;
    write(&out_dir.join("favicon.svg"), FAVICON_SVG)?;
    write(&out_dir.join("og-image.png"), OG_IMAGE_PNG)?;
    write(&out_dir.join("og-quant.png"), OG_QUANT_PNG)?;
    write(&out_dir.join("robots.txt"), robots_txt(input.base_url))?;
    write(&out_dir.join("sitemap.xml"), sitemap_xml(input))?;
    Ok(())
}

fn robots_txt(base_url: &str) -> String {
    format!("User-agent: *\nAllow: /\nSitemap: {base_url}sitemap.xml\n")
}

/// Lists every page so search engines can find them.
fn sitemap_xml(input: &SiteInput) -> String {
    let mut paths = vec![
        "index.html".to_string(),
        "methodology.html".to_string(),
        "quant/index.html".to_string(),
    ];
    paths.extend(
        input
            .assets
            .iter()
            .map(|a| format!("assets/{}.html", a.metrics.id)),
    );
    paths.extend(input.lab.iter().map(|a| format!("quant/{}.html", a.id)));
    paths.extend(
        input
            .portfolios
            .iter()
            .map(|p| format!("quant/{}.html", p.id)),
    );
    if let Some(first) = input.lab.first() {
        paths.extend(
            first
                .strategies()
                .map(|r| format!("quant/{}.html", anchor(&r.name))),
        );
        paths.push("quant/methodology.html".to_string());
    }
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    let lastmod = input.updated_at.format("%Y-%m-%d");
    for path in paths {
        xml.push_str(&format!(
            "  <url><loc>{}{}</loc><lastmod>{lastmod}</lastmod></url>\n",
            charts::escape_xml(input.base_url),
            charts::escape_xml(&path)
        ));
    }
    xml.push_str("</urlset>\n");
    xml
}

fn common(input: &SiteInput, title: &str, description: &str, path: &str, root: &str) -> Common {
    Common {
        title: title.to_string(),
        description: description.to_string(),
        canonical_url: format!("{}{path}", input.base_url),
        base_url: input.base_url.to_string(),
        root: root.to_string(),
        source: input.source.to_string(),
        updated: format_datetime(input.updated_at),
        build_id: input.build_id.to_string(),
        // The strategy lab has its own preview image.
        og_image: if path.starts_with("quant/") {
            "og-quant.png"
        } else {
            "og-image.png"
        },
        og_alt: if path.starts_with("quant/") {
            "Pulso · Quant analysis: honest backtests of simple rules, written in Rust"
        } else {
            "Pulso: a daily market thermometer"
        },
    }
}

/// The rows of the regime card: each signal, its value and its points.
fn signal_rows(regime: &RegimeAssessment) -> Vec<SignalRow> {
    let points = |signal: Option<Signal>| match signal {
        Some(s) => format!("{} of 3 pts", s.points),
        None => NOT_AVAILABLE.to_string(),
    };
    let mut rows = vec![
        SignalRow {
            label: format!("Risk assets above their {SMA_LONG}-session average"),
            value: match regime.breadth {
                Some(s) => format!(
                    "{} of {} ({})",
                    regime.risk_above,
                    regime.risk_total,
                    format_percent(s.value, 0)
                ),
                None => NOT_AVAILABLE.to_string(),
            },
            points: points(regime.breadth),
        },
        SignalRow {
            label: "Median volatility percentile".to_string(),
            value: or_na(regime.volatility.map(|s| format_number(s.value, 0))),
            points: points(regime.volatility),
        },
        SignalRow {
            label: "VIX percentile".to_string(),
            value: or_na(regime.vix.map(|s| format_number(s.value, 0))),
            points: points(regime.vix),
        },
    ];
    rows.push(SignalRow {
        label: "Average score".to_string(),
        value: or_na(
            regime
                .score
                .map(|s| format!("{} of 3", format_number(s, 2))),
        ),
        points: String::new(),
    });
    rows
}

/// `now - year_ago` for every pair where both exist.
fn correlation_changes(c: &Correlations) -> Vec<Vec<Option<f64>>> {
    c.now
        .iter()
        .zip(&c.year_ago)
        .map(|(now_row, ago_row)| {
            now_row
                .iter()
                .zip(ago_row)
                .map(|(now, ago)| Some((*now)? - (*ago)?))
                .collect()
        })
        .collect()
}

fn correlation_rows(c: &Correlations) -> Vec<CorrelationRow> {
    let changes = correlation_changes(c);
    c.labels
        .iter()
        .enumerate()
        .map(|(i, label)| CorrelationRow {
            label: label.clone(),
            cells: (0..c.labels.len())
                .map(|j| match (c.now[i][j], changes[i][j]) {
                    _ if i == j => "1".to_string(),
                    (Some(r), Some(d)) => {
                        format!(
                            "{} ({} vs 1 y ago)",
                            format_number(r, 2),
                            signed_number(d, 2)
                        )
                    }
                    (Some(r), None) => format_number(r, 2),
                    _ => NOT_AVAILABLE.to_string(),
                })
                .collect(),
        })
        .collect()
}

fn signed_number(value: f64, decimals: usize) -> String {
    let text = format_number(value, decimals);
    if value > 0.0 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("+{text}")
    } else {
        text
    }
}

/// A sentence about the pair whose correlation changed most in a year.
fn biggest_correlation_change(c: &Correlations) -> String {
    let changes = correlation_changes(c);
    let mut best: Option<(usize, usize, f64)> = None;
    for (i, row) in changes.iter().enumerate() {
        // Only the upper triangle: each pair once, and not the diagonal.
        for (j, change) in row.iter().enumerate().skip(i + 1) {
            if let Some(d) = *change
                && best.is_none_or(|(_, _, b)| d.abs() > b.abs())
            {
                best = Some((i, j, d));
            }
        }
    }
    match best {
        Some((i, j, d)) => format!(
            "Largest change versus a year ago: {} and {}, {} (from {} to {}).",
            c.labels[i],
            c.labels[j],
            signed_number(d, 2),
            or_na(c.year_ago[i][j].map(|r| format_number(r, 2))),
            or_na(c.now[i][j].map(|r| format_number(r, 2)))
        ),
        None => String::new(),
    }
}

fn or_na(text: Option<String>) -> String {
    text.unwrap_or_else(|| NOT_AVAILABLE.to_string())
}

/// "+2.3σ move" when today's move is unusual, otherwise empty.
fn unusual_badge(asset: &AssetMetrics) -> String {
    match asset.move_z {
        Some(z) if asset.has_unusual_move() => format!("{z:+.1}σ move"),
        _ => String::new(),
    }
}

/// Columns of the home-page asset table (keep in sync with `index.html`).
const ASSET_TABLE_COLUMNS: usize = 12;

/// Groups the rows by section, keeping the order in which sections first
/// appear in `assets.toml` and the order of the assets within each one.
fn table_sections(assets: &[AnalyzedAsset]) -> Vec<TableSection> {
    let mut sections: Vec<TableSection> = Vec::new();
    for item in assets {
        let title = &item.metrics.section;
        // `position` is the index of the first match, like a linear search in C.
        match sections.iter().position(|s| &s.title == title) {
            Some(i) => sections[i].rows.push(index_row(item)),
            None => sections.push(TableSection {
                title: title.clone(),
                rows: vec![index_row(item)],
            }),
        }
    }
    sections
}

/// The close date followed by the currency, if the asset has one.
fn date_and_currency(asset: &AssetMetrics) -> String {
    let date = or_na(asset.last_date.map(format_date));
    match &asset.currency {
        Some(currency) => format!("{date} · {currency}"),
        None => date,
    }
}

fn index_row(item: &AnalyzedAsset) -> IndexRow {
    let asset = &item.metrics;
    let (returns, percentile) = if asset.is_level() {
        let empty = || Cell::plain(NOT_AVAILABLE.to_string());
        (
            vec![empty(), empty(), empty(), empty(), empty()],
            asset.level_percentile,
        )
    } else {
        let r = &asset.returns;
        (
            vec![
                Cell::signed(r.day),
                Cell::signed(r.week),
                Cell::signed(r.month),
                Cell::signed(r.ytd),
                Cell::signed(r.year),
            ],
            asset.vol_percentile,
        )
    };
    IndexRow {
        name: asset.name.clone(),
        href: format!("assets/{}.html", asset.id),
        date: date_and_currency(asset),
        close: or_na(asset.last_close.map(format_price)),
        returns,
        trend: or_na(asset.trend.map(|t| t.label().to_string())),
        vol: or_na(asset.vol_short.map(|v| format_percent(v, 1))),
        percentile: or_na(percentile.map(|p| format_number(p, 0))),
        drawdown: Cell::signed(asset.drawdown.map(|d| d.current)),
        stale: asset.stale,
        unusual: unusual_badge(asset),
        spark: sparkline(item),
    }
}

fn asset_page(input: &SiteInput, item: &AnalyzedAsset) -> AssetPage {
    let asset = &item.metrics;
    let date = or_na(asset.last_date.map(format_date));
    let close = or_na(asset.last_close.map(format_price));
    let description = format!(
        "{}: close of {date}, returns, volatility, trend and drawdown.",
        asset.name
    );

    let unusual = match asset.move_z {
        Some(z) if asset.has_unusual_move() => format!(
            "Today's move was unusual: {:.1} times the typical daily move of the last year ({}).",
            z.abs(),
            if z > 0.0 { "up" } else { "down" }
        ),
        _ => String::new(),
    };

    let r = &asset.returns;
    let returns = vec![
        Item::new("1 day", Cell::signed(r.day)),
        Item::new("1 week", Cell::signed(r.week)),
        Item::new("1 month", Cell::signed(r.month)),
        Item::new("Year to date", Cell::signed(r.ytd)),
        Item::new("1 year", Cell::signed(r.year)),
    ];

    let percent = |v: Option<f64>| Cell::plain(or_na(v.map(|v| format_percent(v, 1))));
    let average = |sma: Option<f64>| {
        Cell::plain(or_na(sma.map(|s| {
            // How far the price is from the average: price / average - 1.
            let distance = asset
                .last_close
                .and_then(|price| crate::metrics::simple_return(s, price));
            match distance {
                Some(d) => format!(
                    "{} · price {}",
                    format_price(s),
                    format_signed_percent(d, 1)
                ),
                None => format_price(s),
            }
        })))
    };
    let risk = vec![
        Item::new(
            format!("Volatility, {VOL_SHORT} sessions"),
            percent(asset.vol_short),
        ),
        Item::new(
            format!("Volatility, {VOL_LONG} sessions"),
            percent(asset.vol_long),
        ),
        Item::new(
            format!("Volatility percentile, {PERCENTILE_YEARS} years"),
            Cell::plain(or_na(asset.vol_percentile.map(|p| format_number(p, 0)))),
        ),
        Item::new(
            format!("{SMA_SHORT}-session average"),
            average(asset.sma_short),
        ),
        Item::new(
            format!("{SMA_LONG}-session average"),
            average(asset.sma_long),
        ),
        Item::new(
            format!("{SMA_LONG}-session average slope ({SLOPE_LOOKBACK} sessions)"),
            Cell::signed(asset.sma_long_slope),
        ),
        Item::new(
            "Trend",
            Cell::plain(or_na(asset.trend.map(|t| t.label().to_string()))),
        ),
        Item::new(
            "Today's move",
            Cell::plain(or_na(asset.move_z.map(|z| format!("{z:+.1}σ")))),
        ),
    ];

    let dd = asset.drawdown;
    let drawdown = vec![
        Item::new("Current drawdown", Cell::signed(dd.map(|d| d.current))),
        Item::new("Maximum drawdown", Cell::signed(dd.map(|d| d.max))),
        Item::new(
            "Last all-time high",
            Cell::plain(or_na(dd.map(|d| format_date(d.peak_date)))),
        ),
        Item::new(
            "Days since that high",
            Cell::plain(or_na(
                dd.map(|d| format_number(d.days_since_peak as f64, 0)),
            )),
        ),
    ];

    AssetPage {
        common: common(
            input,
            &format!("{} · Pulso", asset.name),
            &description,
            &format!("assets/{}.html", asset.id),
            "../",
        ),
        name: asset.name.clone(),
        ticker: asset.ticker.clone(),
        kind: asset.kind.label().replace('_', " "),
        currency: asset.currency.clone().unwrap_or_default(),
        date,
        close,
        day: if asset.is_level() {
            Cell::plain(String::new())
        } else {
            Cell::signed(asset.returns.day)
        },
        stale: asset.stale,
        unusual,
        is_level: asset.is_level(),
        level_percentile: or_na(asset.level_percentile.map(|p| format_number(p, 0))),
        returns,
        risk,
        drawdown,
        price_chart: price_chart(item),
        drawdown_chart: if asset.is_level() {
            String::new()
        } else {
            drawdown_chart(item)
        },
    }
}

// --- Quant analysis pages ---------------------------------------------------------

/// Calendar days covered by the list of recent decisions on the overview.
const RECENT_DECISION_DAYS: u64 = 30;
/// Decisions shown before the "show all" list on the overview.
const RECENT_SHOWN: usize = 12;
/// Calendar days shown in each rule's chart of entries and exits.
const DECISIONS_CHART_DAYS: u64 = 365;
/// Rows in each rule's table of latest decisions.
const DECISIONS_SHOWN: usize = 8;

/// Writes the overview (`quant/index.html`) and one page per market.
fn write_quant_pages(out_dir: &Path, input: &SiteInput) -> Result<(), SiteError> {
    let cost = lab::engine::DEFAULT_COST_BPS;
    // The catalogue, in order, as run on the first market (all markets run
    // the same rules).
    let catalogue: Vec<&lab::RuleResult> = input
        .lab
        .first()
        .map(|a| a.strategies().collect())
        .unwrap_or_default();
    let rule_names: Vec<String> = catalogue.iter().map(|r| r.name.clone()).collect();
    let as_of = input
        .lab
        .iter()
        .filter_map(|a| a.dates.last())
        .max()
        .map(|d| format_date(*d))
        .unwrap_or_else(|| NOT_AVAILABLE.to_string());

    let mut recent: Vec<RecentRow> = lab::recent_decisions(input.lab, RECENT_DECISION_DAYS)
        .iter()
        .map(|d| RecentRow {
            date: format_date(d.date),
            market: d.asset.name.clone(),
            href: format!("{}.html#{}", d.asset.id, anchor(&d.rule.name)),
            rule: d.rule.name.clone(),
            symbol: change_symbol(d.change),
            decision: d.change.label().to_string(),
            class: change_class(d.change),
        })
        .collect();
    // The newest ones in view, the rest in a collapsed list.
    let recent_more = recent.split_off(recent.len().min(RECENT_SHOWN));

    let study = input.regime_study;
    let overview = QuantPage {
        common: common(
            input,
            "Quant analysis · Pulso",
            "Hypothetical backtests of simple, well-known rules on broad markets, with trading costs, dividends and no hindsight, and where each rule stands today.",
            "quant/index.html",
            "../",
        ),
        as_of,
        brief: lab::brief::brief(input.lab, input.regime_study),
        strategies: catalogue
            .iter()
            .map(|r| StrategyItem {
                name: r.name.clone(),
                description: r.description.clone(),
                href: format!("{}.html", anchor(&r.name)),
            })
            .collect(),
        standings: input
            .lab
            .iter()
            .map(|asset| standing_row(asset, &rule_names))
            .collect(),
        recent,
        recent_more,
        recent_days: RECENT_DECISION_DAYS,
        markets: input
            .lab
            .iter()
            .map(|asset| MarketLink {
                name: asset.name.clone(),
                href: format!("{}.html", asset.id),
                ticker: asset.ticker.clone(),
                since: format_date(asset.from),
                years: years_text(asset),
            })
            .collect(),
        portfolios: input.portfolios.iter().map(portfolio_row).collect(),
        overfitting: input.lab.iter().filter_map(overfitting_row).collect(),
        mc_beats: input
            .lab
            .iter()
            .map(|a| {
                matrix_row(a, &rule_names, |mc| {
                    mc.bootstrap
                        .as_ref()
                        .map(|b| format_percent(b.beats_cagr, 0))
                })
            })
            .collect(),
        mc_random: input
            .lab
            .iter()
            .map(|a| {
                matrix_row(a, &rule_names, |mc| {
                    mc.monkeys
                        .as_ref()
                        .map(|m| format_percent(m.better_than, 0))
                })
            })
            .collect(),
        scenarios: format_number(lab::montecarlo::SCENARIOS as f64, 0),
        monkeys: format_number(lab::montecarlo::MONKEYS as f64, 0),
        variants: lab::overfitting::search_space().len(),
        study_rows: study
            .map(|s| s.rows.iter().map(study_row).collect())
            .unwrap_or_default(),
        study_market: study.map(|s| s.market.clone()).unwrap_or_default(),
        study_period: study
            .map(|s| format!("{} to {}", format_date(s.from), format_date(s.to)))
            .unwrap_or_default(),
        study_horizon: lab::regime_study::HORIZON,
    };
    write(
        &out_dir.join("quant").join("index.html"),
        &overview.render()?,
    )?;

    for portfolio in input.portfolios {
        let page = quant_portfolio_page(input, portfolio);
        write(
            &out_dir.join("quant").join(format!("{}.html", portfolio.id)),
            &page.render()?,
        )?;
    }

    for name in &rule_names {
        let page = quant_rule_page(input, name);
        write(
            &out_dir.join("quant").join(format!("{}.html", anchor(name))),
            &page.render()?,
        )?;
    }

    let methodology = QuantMethodologyPage {
        common: common(
            input,
            "Quant analysis methodology · Pulso",
            "How Pulso's strategy lab works: the backtest engine, the data, every statistic, the overfitting checks, the Monte Carlo simulations and the limitations.",
            "quant/methodology.html",
            "../",
        ),
        data: input
            .lab
            .iter()
            .map(|a| DataRow {
                market: a.name.clone(),
                ticker: a.ticker.clone(),
                since: or_na(a.dates.first().map(|d| format_date(*d))),
            })
            .collect(),
        cost_bps: format_number(cost, 0),
        cost_percent: format_percent(cost / 10_000.0, 2),
        variants: lab::overfitting::search_space().len(),
        walk_forward_years: lab::overfitting::WALK_FORWARD_MIN_YEARS,
        scenarios: format_number(lab::montecarlo::SCENARIOS as f64, 0),
        monkeys: format_number(lab::montecarlo::MONKEYS as f64, 0),
        mean_block: format_number(lab::montecarlo::MEAN_BLOCK, 0),
        horizon: lab::regime_study::HORIZON,
    };
    write(
        &out_dir.join("quant").join("methodology.html"),
        &methodology.render()?,
    )?;

    for asset in input.lab {
        let page = quant_asset_page(input, asset);
        write(
            &out_dir.join("quant").join(format!("{}.html", asset.id)),
            &page.render()?,
        )?;
    }
    Ok(())
}

fn study_row(row: &lab::regime_study::RegimeOutcome) -> StudyRow {
    StudyRow {
        regime: lab::study_row_label(row).to_string(),
        class: row
            .regime
            .map(|r| format!("regime-{}", r.slug()))
            .unwrap_or_default(),
        days: format_number(row.days as f64, 0),
        share: format_percent(row.share, 0),
        mean: Cell::signed(Some(row.mean_return)),
        interval: format!(
            "{} to {}",
            format_signed_percent(row.low, 1),
            format_signed_percent(row.high, 1)
        ),
        positive: format_percent(row.positive, 0),
        volatility: format_percent(row.next_volatility, 1),
    }
}

/// The cell of a standing, shared by the overview and the rule pages.
fn standing_cell(asset: &AssetResults, rule: &lab::RuleResult) -> StandingCell {
    use lab::positions::Standing;
    let continuous = rule.activity.as_ref().is_some_and(|a| a.continuous);
    match lab::standing(asset, rule) {
        Some(Standing::In { since, weight }) if continuous => StandingCell {
            symbol: "▲",
            text: format!(
                "At {}, changed {}",
                format_percent(weight, 0),
                format_date(lab::last_weight_change(asset, rule).unwrap_or(since))
            ),
            class: "pos",
        },
        Some(Standing::In { since, .. }) => StandingCell {
            symbol: "▲",
            text: format!("In since {}", format_date(since)),
            class: "pos",
        },
        Some(Standing::Out { since: Some(since) }) => StandingCell {
            symbol: "▼",
            text: format!("Out since {}", format_date(since)),
            class: "neg",
        },
        Some(Standing::Out { since: None }) => StandingCell {
            symbol: "▼",
            text: String::from("Out for the whole period"),
            class: "neg",
        },
        Some(Standing::Entering) => StandingCell {
            symbol: "▲",
            text: String::from("Entering at the next close"),
            class: "pos",
        },
        Some(Standing::Leaving) => StandingCell {
            symbol: "▼",
            text: String::from("Leaving at the next close"),
            class: "neg",
        },
        None => StandingCell {
            symbol: "",
            text: NOT_AVAILABLE.to_string(),
            class: "",
        },
    }
}

/// A rule of the catalogue across every market: a forest plot of its Sharpe
/// ratio against always invested, and one row per market.
fn quant_rule_page(input: &SiteInput, name: &str) -> QuantRulePage {
    let pairs: Vec<(&AssetResults, &lab::RuleResult, &lab::RuleResult)> = input
        .lab
        .iter()
        .filter_map(|a| {
            let rule = a.strategies().find(|r| r.name == name)?;
            let bench = a
                .rules
                .iter()
                .find(|r| r.kind == lab::RuleKind::Benchmark)?;
            Some((a, rule, bench))
        })
        .collect();
    let description = pairs
        .first()
        .map(|(_, r, _)| r.description.clone())
        .unwrap_or_default();
    let n = pairs.len();
    let two = |v: Option<f64>| v.map_or_else(|| NOT_AVAILABLE.to_string(), |v| format_number(v, 2));
    let sharpe = |r: &lab::RuleResult| r.summary.sharpe;

    let count = |f: &dyn Fn(&lab::RuleResult, &lab::RuleResult) -> bool| {
        pairs.iter().filter(|(_, r, b)| f(r, b)).count()
    };
    let sharper = count(
        &|r, b| matches!((sharpe(r), sharpe(b)), (Some(x), Some(y)) if x.annualized > y.annualized),
    );
    let richer =
        count(&|r, b| matches!((r.summary.cagr, b.summary.cagr), (Some(x), Some(y)) if x > y));
    let shallower = count(&|r, b| r.summary.max_drawdown > b.summary.max_drawdown);
    let inside = count(
        &|r, b| matches!((sharpe(r), sharpe(b)), (Some(x), Some(y)) if x.low <= y.annualized && y.annualized <= x.high),
    );
    let mut sentences = vec![
        format!(
            "Compared with always invested, the {name} had a higher Sharpe ratio on {sharper} of {n} markets, a higher yearly return (CAGR) on {richer} and a smaller worst fall on {shallower}."
        ),
        format!(
            "On {inside} of {n} markets, always invested's Sharpe ratio lies inside the rule's 95% interval: on those, the history holds little evidence of a difference."
        ),
    ];
    let simulated: Vec<&lab::montecarlo::MonteCarlo> = pairs
        .iter()
        .filter_map(|(_, r, _)| r.montecarlo.as_ref())
        .collect();
    if !simulated.is_empty() {
        let ahead = simulated
            .iter()
            .filter(|m| m.bootstrap.as_ref().is_some_and(|b| b.beats_cagr > 0.5))
            .count();
        let with_monkeys: Vec<f64> = simulated
            .iter()
            .filter_map(|m| m.monkeys.as_ref().map(|k| k.better_than))
            .collect();
        let mut text = format!(
            "In the resampled histories it was ahead of always invested more often than not on {ahead} of {} markets",
            simulated.len()
        );
        if !with_monkeys.is_empty() {
            let most = with_monkeys.iter().filter(|b| **b > 0.5).count();
            text.push_str(&format!(
                ", and it beat most random rules with the same time in the market on {most} of {}.",
                with_monkeys.len()
            ));
        } else {
            text.push('.');
        }
        sentences.push(text);
    }

    let forest_rows: Vec<charts::ForestRow> = pairs
        .iter()
        .filter_map(|(a, r, b)| {
            let s = sharpe(r)?;
            Some(charts::ForestRow {
                label: a.name.clone(),
                estimate: s.annualized,
                low: s.low,
                high: s.high,
                reference: sharpe(b).map(|x| x.annualized),
            })
        })
        .collect();
    let forest = charts::forest_plot(
        &format!("forest-{}", anchor(name)),
        &forest_rows,
        &format!("{name}: Sharpe ratio on every market, with its 95% interval"),
        "Each line is the rule's 95% interval, the dot its Sharpe ratio, and the hollow diamond always invested's Sharpe ratio on the same days.",
    );
    let rows = pairs
        .iter()
        .map(|(a, r, b)| {
            let mc = r.montecarlo.as_ref();
            RuleMarketRow {
                market: a.name.clone(),
                href: format!("{}.html#{}", a.id, anchor(name)),
                standing: standing_cell(a, r),
                cagr: Cell::signed(r.summary.cagr),
                benchmark_cagr: Cell::signed(b.summary.cagr),
                sharpe: two(sharpe(r).map(|s| s.annualized)),
                interval: sharpe(r)
                    .map_or_else(|| NOT_AVAILABLE.to_string(), |s| lab::format_sharpe(&s).1),
                benchmark_sharpe: two(sharpe(b).map(|s| s.annualized)),
                max_drawdown: Cell::signed(Some(r.summary.max_drawdown)),
                benchmark_drawdown: Cell::signed(Some(b.summary.max_drawdown)),
                cost_drag: r
                    .cost_drag
                    .map(|d| format_signed_percent(-d, 1))
                    .unwrap_or_default(),
                ahead: mc.and_then(|m| m.bootstrap.as_ref()).map_or_else(
                    || NOT_AVAILABLE.to_string(),
                    |b| format_percent(b.beats_cagr, 0),
                ),
                random: mc.and_then(|m| m.monkeys.as_ref()).map_or_else(
                    || NOT_AVAILABLE.to_string(),
                    |k| format_percent(k.better_than, 0),
                ),
            }
        })
        .collect();

    QuantRulePage {
        common: common(
            input,
            &format!("{name} · Quant analysis · Pulso"),
            &format!(
                "{description} Hypothetical backtests on every market of the lab, with costs, dividends and no hindsight."
            ),
            &format!("quant/{}.html", anchor(name)),
            "../",
        ),
        name: name.to_string(),
        description,
        sentences,
        forest,
        rows,
    }
}

/// Drawdowns of every rule over the period. Each line keeps the deepest
/// point of every bucket of days, so no crash disappears in the reduction.
fn drawdowns_chart(asset: &AssetResults, classes: &[(String, String)]) -> String {
    let keep = charts::sample_indices(asset.dates.len(), MAX_CHART_POINTS);
    if keep.len() < 2 {
        return String::new();
    }
    let dates: Vec<_> = keep.iter().map(|&i| asset.dates[i]).collect();
    let series: Vec<Vec<Option<f64>>> = asset
        .rules
        .iter()
        .map(|rule| {
            let drawdowns = metrics::drawdown_series(&rule.equity);
            keep.iter()
                .enumerate()
                .map(|(k, &i)| {
                    // Bucket from this kept day to the next one.
                    let end = keep
                        .get(k + 1)
                        .copied()
                        .unwrap_or(i + 1)
                        .min(drawdowns.len());
                    drawdowns[i..end.max(i + 1)]
                        .iter()
                        .copied()
                        .reduce(f64::min)
                })
                .collect()
        })
        .collect();
    let lines: Vec<Line> = series
        .iter()
        .zip(classes)
        .map(|(values, (class, _))| Line {
            values,
            class: class.as_str(),
        })
        .collect();
    let worst: Vec<String> = asset
        .rules
        .iter()
        .map(|r| {
            format!(
                "{} {}",
                r.name,
                format_signed_percent(r.summary.max_drawdown, 1)
            )
        })
        .collect();
    charts::drawdown_lines_chart(
        &format!("drawdowns-{}", asset.id),
        &dates,
        &lines,
        &format!(
            "{}: drawdown of every rule from its previous high",
            asset.name
        ),
        &format!("Worst falls: {}.", worst.join(", ")),
    )
}

/// One portfolio's row on the overview: the rule against equal weights.
fn portfolio_row(p: &PortfolioResults) -> PortfolioRow {
    let find = |kind| p.rules.iter().find(|r| r.kind == kind);
    let sharpe = |r: Option<&lab::RuleResult>| {
        r.and_then(|r| r.summary.sharpe.as_ref())
            .map(lab::format_sharpe)
            .unwrap_or_else(|| (NOT_AVAILABLE.to_string(), NOT_AVAILABLE.to_string()))
    };
    let rule = find(lab::RuleKind::Strategy);
    let equal = find(lab::RuleKind::Benchmark);
    let (rule_sharpe, interval) = sharpe(rule);
    PortfolioRow {
        name: p.name.clone(),
        href: format!("{}.html", p.id),
        since: format_date(p.from),
        cagr: Cell::signed(rule.and_then(|r| r.summary.cagr)),
        sharpe: rule_sharpe,
        interval,
        max_drawdown: Cell::signed(rule.map(|r| r.summary.max_drawdown)),
        equal_cagr: Cell::signed(equal.and_then(|r| r.summary.cagr)),
        equal_sharpe: sharpe(equal).0,
        weights: lab::portfolios::describe_weights(&p.weights),
    }
}

fn quant_portfolio_page(input: &SiteInput, p: &PortfolioResults) -> QuantPortfolioPage {
    let classes = rule_classes(&p.rules);
    QuantPortfolioPage {
        common: common(
            input,
            &format!("{} · Quant analysis · Pulso", p.name),
            &format!(
                "{} Hypothetical backtest since {}.",
                p.description,
                format_date(p.from)
            ),
            &format!("quant/{}.html", p.id),
            "../",
        ),
        name: p.name.clone(),
        description: p.description.clone(),
        since: format_date(p.from),
        until: or_na(p.dates.last().map(|d| format_date(*d))),
        years: p
            .rules
            .first()
            .map(|r| format_number(r.summary.years, 1))
            .unwrap_or_else(|| NOT_AVAILABLE.to_string()),
        chart: growth_chart(&p.id, &p.name, p.from, &p.dates, &p.rules, &classes),
        legend: legend_items(&p.rules, &classes),
        rows: result_rows(&p.rules),
        risk_rows: p.rules.iter().map(risk_row).collect(),
        weights: p
            .weights
            .iter()
            .map(|(market, w)| WeightRow {
                market: market.clone(),
                weight: format_percent(*w, 0),
            })
            .collect(),
        rebalanced: match p.rebalanced {
            Some(date) => format!(
                "Decided at the close of {} and carried out at the next close; weights drift with prices until the next monthly rebalancing.",
                format_date(date)
            ),
            None => String::from("No rebalancing yet."),
        },
    }
}

/// A URL fragment from a rule name: "20/50 crossover" → "rule-20-50-crossover".
fn anchor(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("rule-{}", slug.trim_matches('-'))
}

fn change_symbol(change: lab::positions::Change) -> &'static str {
    match change {
        lab::positions::Change::Entered => "▲",
        lab::positions::Change::Left => "▼",
    }
}

fn change_class(change: lab::positions::Change) -> &'static str {
    match change {
        lab::positions::Change::Entered => "pos",
        lab::positions::Change::Left => "neg",
    }
}

fn years_text(asset: &AssetResults) -> String {
    asset
        .rules
        .first()
        .map(|r| format_number(r.summary.years, 1))
        .unwrap_or_else(|| NOT_AVAILABLE.to_string())
}

/// One market's row of "where each rule stands", in catalogue order.
fn standing_row(asset: &AssetResults, rule_names: &[String]) -> StandingRow {
    let cells = rule_names
        .iter()
        .map(|name| match asset.strategies().find(|r| &r.name == name) {
            Some(rule) => standing_cell(asset, rule),
            None => StandingCell {
                symbol: "",
                text: NOT_AVAILABLE.to_string(),
                class: "",
            },
        })
        .collect();
    StandingRow {
        name: asset.name.clone(),
        href: format!("{}.html", asset.id),
        cells,
    }
}

/// CSS classes (chart line, legend swatch) for each rule, in order: the
/// benchmark, the strategies, cash.
fn rule_classes(rules: &[lab::RuleResult]) -> Vec<(String, String)> {
    let mut strategy = 0;
    rules
        .iter()
        .map(|rule| match rule.kind {
            lab::RuleKind::Benchmark => ("line-hold".to_string(), "l-hold".to_string()),
            lab::RuleKind::Cash => ("line-cash".to_string(), "l-cash".to_string()),
            lab::RuleKind::Strategy => {
                strategy += 1;
                let n = (strategy - 1) % 5 + 1;
                (format!("line-s{n}"), format!("l-s{n}"))
            }
        })
        .collect()
}

/// The first results table: return and risk of each rule.
fn result_rows(rules: &[lab::RuleResult]) -> Vec<QuantRow> {
    rules
        .iter()
        .map(|result| {
            let s = &result.summary;
            QuantRow {
                rule: result.name.clone(),
                cagr: Cell::signed(s.cagr),
                cost_drag: result
                    .cost_drag
                    .map(|d| format_signed_percent(-d, 1))
                    .unwrap_or_default(),
                volatility: or_na(s.volatility.map(|v| format_percent(v, 1))),
                max_drawdown: Cell::signed(Some(s.max_drawdown)),
                exposure: format_percent(s.exposure, 0),
                trades: format_number(s.trades as f64, 0),
                growth: or_na(
                    result
                        .equity
                        .last()
                        .map(|e| format!("{}×", format_number(*e, 2))),
                ),
            }
        })
        .collect()
}

/// One legend entry per rule, with the swatch of its line.
fn legend_items(rules: &[lab::RuleResult], classes: &[(String, String)]) -> Vec<LegendItem> {
    rules
        .iter()
        .zip(classes)
        .map(|(rule, (_, legend))| LegendItem {
            class: legend.clone(),
            label: rule.name.clone(),
        })
        .collect()
}

fn quant_asset_page(input: &SiteInput, asset: &AssetResults) -> QuantAssetPage {
    let rows = result_rows(&asset.rules);
    let notes = asset
        .spikes
        .iter()
        .map(|spike| {
            format!(
                "The close of {} ({} in one day, undone the next session) looks like a data error and was replaced by the previous close.",
                format_date(spike.date),
                format_signed_percent(spike.change, 1)
            )
        })
        .collect();
    let classes = rule_classes(&asset.rules);
    let legend = legend_items(&asset.rules, &classes);
    let activities = asset
        .strategies()
        .map(|rule| RuleActivity {
            continuous: rule.activity.as_ref().is_some_and(|a| a.continuous),
            name: rule.name.clone(),
            href: format!("{}.html", anchor(&rule.name)),
            anchor: anchor(&rule.name),
            description: rule.description.clone(),
            position: lab::describe_position(asset, rule).unwrap_or_default(),
            stays: lab::describe_stays(rule).unwrap_or_default(),
            chart: decisions_chart(asset, rule),
            legend: decisions_legend(rule),
            decisions: decision_rows(asset, rule),
        })
        .collect();

    QuantAssetPage {
        common: common(
            input,
            &format!("{} · Quant analysis · Pulso", asset.name),
            &format!(
                "{}: hypothetical backtests of simple rules since {}, their statistics, and their entries and exits.",
                asset.name,
                format_date(asset.from)
            ),
            &format!("quant/{}.html", asset.id),
            "../",
        ),
        name: asset.name.clone(),
        ticker: asset.ticker.clone(),
        since: format_date(asset.from),
        until: or_na(asset.dates.last().map(|d| format_date(*d))),
        years: years_text(asset),
        chart: growth_chart(
            &asset.id,
            &asset.name,
            asset.from,
            &asset.dates,
            &asset.rules,
            &classes,
        ),
        drawdown_chart: drawdowns_chart(asset, &classes),
        legend,
        rows,
        risk_rows: asset.rules.iter().map(risk_row).collect(),
        notes,
        activities,
        overfitting: asset
            .overfitting
            .as_ref()
            .map(|r| overfitting_view(asset, r)),
        montecarlo: montecarlo_view(asset),
        scenarios: format_number(lab::montecarlo::SCENARIOS as f64, 0),
        monkeys: format_number(lab::montecarlo::MONKEYS as f64, 0),
    }
}

/// "+5.7% to +12.2%": the 5th to 95th percentile of a simulation.
fn range_text(q: &lab::montecarlo::Quantiles) -> String {
    format!(
        "{} to {}",
        format_signed_percent(q.p5, 1),
        format_signed_percent(q.p95, 1)
    )
}

fn montecarlo_view(asset: &AssetResults) -> Option<MonteCarloView> {
    let simulated: Vec<(&lab::RuleResult, &lab::montecarlo::MonteCarlo)> = asset
        .strategies()
        .filter_map(|r| Some((r, r.montecarlo.as_ref()?)))
        .collect();
    let first = simulated.iter().find_map(|(_, mc)| mc.bootstrap.as_ref())?;
    let na = || NOT_AVAILABLE.to_string();
    // Always invested, as resampled with the first rule (each rule's
    // simulation resamples it on its own days, so ranges differ slightly).
    let mut rows = vec![McRow {
        rule: lab::ALWAYS_INVESTED.to_string(),
        cagr: range_text(&first.benchmark_cagr),
        drawdown: range_text(&first.benchmark_max_drawdown),
        beats_cagr: String::new(),
        beats_sharpe: String::new(),
        better_than: String::new(),
    }];
    let mut figures = Vec::new();
    for (rule, mc) in &simulated {
        let b = mc.bootstrap.as_ref();
        rows.push(McRow {
            rule: rule.name.clone(),
            cagr: b.map_or_else(na, |b| range_text(&b.cagr)),
            drawdown: b.map_or_else(na, |b| range_text(&b.max_drawdown)),
            beats_cagr: b.map_or_else(na, |b| format_percent(b.beats_cagr, 0)),
            beats_sharpe: b.map_or_else(na, |b| format_percent(b.beats_sharpe, 0)),
            better_than: mc
                .monkeys
                .as_ref()
                .map_or_else(na, |m| format_percent(m.better_than, 0)),
        });
        if let Some(b) = b {
            let chart = charts::histogram(
                &format!("mc-{}-{}", asset.id, anchor(&rule.name)),
                &b.differences,
                40,
                0.0,
                |v| format_signed_percent(v, 0),
                &format!(
                    "{}, {}: CAGR minus always invested in {} resampled histories",
                    asset.name,
                    rule.name,
                    format_number(b.scenarios as f64, 0)
                ),
                &format!(
                    "Bars right of the dashed line are histories where the rule had the higher CAGR: {} of them.",
                    format_percent(b.beats_cagr, 0)
                ),
            );
            figures.push(McFigure {
                chart,
                caption: format!(
                    "{}: ahead of always invested in {} of the histories (CAGR difference, median {}).",
                    rule.name,
                    format_percent(b.beats_cagr, 0),
                    format_signed_percent(
                        lab::montecarlo::quantiles(&b.differences).map_or(0.0, |q| q.p50),
                        1
                    )
                ),
            });
        }
    }
    Some(MonteCarloView { rows, figures })
}

/// One market's row of a markets × rules table: `cell` formats each rule.
fn matrix_row(
    asset: &AssetResults,
    rule_names: &[String],
    cell: impl Fn(&lab::montecarlo::MonteCarlo) -> Option<String>,
) -> MatrixRow {
    MatrixRow {
        name: asset.name.clone(),
        href: format!("{}.html#montecarlo-title", asset.id),
        cells: rule_names
            .iter()
            .map(|name| {
                asset
                    .strategies()
                    .find(|r| &r.name == name)
                    .and_then(|r| r.montecarlo.as_ref())
                    .and_then(&cell)
                    .unwrap_or_else(|| NOT_AVAILABLE.to_string())
            })
            .collect(),
    }
}

fn overfitting_row(asset: &AssetResults) -> Option<OverfittingRow> {
    let r = asset.overfitting.as_ref()?;
    let two = |v: Option<f64>| v.map_or_else(|| NOT_AVAILABLE.to_string(), |v| format_number(v, 2));
    let wf = r.walk_forward.as_ref();
    let walk = wf.and_then(|w| w.sharpe);
    let always = wf.and_then(|w| w.benchmark_sharpe);
    Some(OverfittingRow {
        market: asset.name.clone(),
        href: format!("{}.html#overfitting-title", asset.id),
        best: r
            .best
            .as_ref()
            .map_or_else(|| NOT_AVAILABLE.to_string(), |(n, _)| n.clone()),
        best_sharpe: two(r.best.as_ref().map(|(_, s)| *s)),
        luck: two(r.luck_threshold),
        deflated: r
            .deflated_sharpe
            .map_or_else(|| NOT_AVAILABLE.to_string(), lab::format_probability),
        pbo: r.pbo.map_or_else(
            || NOT_AVAILABLE.to_string(),
            |p| format_percent(p.probability, 0),
        ),
        // Colored by whether choosing with the past beat simply staying invested.
        walk_forward: Cell {
            text: two(walk),
            class: match (walk, always) {
                (Some(w), Some(a)) if w > a => "pos",
                (Some(_), Some(_)) => "neg",
                _ => "",
            },
        },
        always: two(always),
    })
}

fn overfitting_view(asset: &AssetResults, r: &lab::overfitting::Report) -> OverfittingView {
    use lab::overfitting::{CROSSOVER_FAST, CROSSOVER_SLOW, FILTER_WINDOWS, MOMENTUM_LOOKBACKS};
    let points = |lookbacks: &[usize], name: &dyn Fn(usize) -> String| -> Vec<(f64, f64)> {
        lookbacks
            .iter()
            .filter_map(|&n| Some((n as f64, r.sharpe(&name(n))?)))
            .collect()
    };
    let filters = points(&FILTER_WINDOWS, &|n| format!("{n}-day filter"));
    let momentum = points(&MOMENTUM_LOOKBACKS, &|n| format!("{n}-day momentum"));
    let reference: Vec<(f64, f64)> = r
        .benchmark_sharpe
        .map(|b| vec![(5.0, b), (300.0, b)])
        .unwrap_or_default();
    let lookback_chart = charts::xy_chart(
        &format!("sensitivity-{}", asset.id),
        &[
            XyLine {
                points: &reference,
                class: "line-cash",
                dots: false,
            },
            XyLine {
                points: &filters,
                class: "line-s1",
                dots: true,
            },
            XyLine {
                points: &momentum,
                class: "line-s2",
                dots: true,
            },
        ],
        "sessions",
        &format!(
            "{}: Sharpe ratio of every filter and momentum lookback",
            asset.name
        ),
        "Sharpe ratio (with costs) against the number of sessions of the average or of the lookback; the dashed line is always invested.",
    );

    let rows: Vec<String> = CROSSOVER_FAST.iter().map(|f| f.to_string()).collect();
    let columns: Vec<String> = CROSSOVER_SLOW.iter().map(|s| s.to_string()).collect();
    let values: Vec<Vec<Option<f64>>> = CROSSOVER_FAST
        .iter()
        .map(|fast| {
            CROSSOVER_SLOW
                .iter()
                .map(|slow| r.sharpe(&format!("{fast}/{slow} crossover")))
                .collect()
        })
        .collect();
    let crossover_chart = charts::grid_heatmap(
        &format!("crossovers-{}", asset.id),
        &Grid {
            row_title: "Fast average",
            column_title: "Slow average (sessions)",
            rows: &rows,
            columns: &columns,
            values: &values,
            center: r.benchmark_sharpe.unwrap_or(0.0),
            scale: 0.3,
        },
        &format!("{}: Sharpe ratio of every average crossover", asset.name),
        "Blue cells beat always invested, red ones fall short; the stronger the color, the larger the gap.",
    );
    OverfittingView {
        sentences: lab::overfitting::describe(r),
        lookback_chart,
        crossover_chart,
        choices: r
            .walk_forward
            .iter()
            .flat_map(|w| w.choices.iter())
            .rev()
            .map(|(year, variant)| ChoiceRow {
                year: *year,
                variant: variant.clone(),
            })
            .collect(),
    }
}

fn risk_row(result: &lab::RuleResult) -> RiskRow {
    let s = &result.summary;
    let na = || NOT_AVAILABLE.to_string();
    let number = |v: f64| format_number(v, 2);
    let (sharpe, interval) = s
        .sharpe
        .as_ref()
        .map_or_else(|| (na(), na()), lab::format_sharpe);
    let year = |y: Option<(i32, f64)>| match y {
        Some((year, r)) => Cell {
            text: format!("{} ({year})", format_signed_percent(r, 1)),
            class: sign_class(r),
        },
        None => Cell::plain(na()),
    };
    RiskRow {
        rule: result.name.clone(),
        sharpe,
        interval,
        psr: s.sharpe.map_or_else(na, |e| lab::format_probability(e.psr)),
        sortino: s.sortino.map_or_else(na, number),
        calmar: s.calmar.map_or_else(na, number),
        ulcer: format_percent(s.ulcer, 1),
        turnover: number(s.turnover_per_year),
        best_year: year(s.best_year),
        worst_year: year(s.worst_year),
    }
}

/// The latest entries and exits of a rule, newest first. For a continuous
/// rule, its latest changes of weight.
fn decision_rows(asset: &AssetResults, rule: &lab::RuleResult) -> Vec<DecisionRow> {
    let Some(activity) = &rule.activity else {
        return Vec::new();
    };
    if activity.continuous {
        let w = &activity.weights;
        return (1..w.len())
            .rev()
            .filter(|&i| w[i] != w[i - 1])
            .take(DECISIONS_SHOWN)
            .map(|i| DecisionRow {
                date: format_date(asset.dates[i]),
                decision: format!(
                    "Weight from {} to {}",
                    format_percent(w[i - 1], 0),
                    format_percent(w[i], 0)
                ),
                symbol: if w[i] > w[i - 1] { "▲" } else { "▼" },
                close: or_na(asset.closes.get(i).map(|c| format_price(*c))),
                change: Cell::plain(String::new()),
            })
            .collect();
    }
    let switches = &activity.switches;
    switches
        .iter()
        .enumerate()
        .rev()
        .take(DECISIONS_SHOWN)
        .map(|(k, switch)| {
            // For an exit, the stay that it closed: from the previous entry.
            let change = match (switch.change, k.checked_sub(1).map(|j| &switches[j])) {
                (lab::positions::Change::Left, Some(entry)) => Cell::signed(
                    lab::positions::change_while_in(&asset.closes, entry, switch),
                ),
                _ => Cell::plain(String::new()),
            };
            DecisionRow {
                date: format_date(switch.date),
                decision: switch.change.label().to_string(),
                symbol: change_symbol(switch.change),
                close: or_na(asset.closes.get(switch.index).map(|c| format_price(*c))),
                change,
            }
        })
        .collect()
}

fn indicator_class(role: lab::strategies::LineRole) -> (&'static str, &'static str) {
    match role {
        lab::strategies::LineRole::Fast => ("line-ma-short", "l-ma-short"),
        lab::strategies::LineRole::Slow => ("line-ma-long", "l-ma-long"),
    }
}

fn decisions_legend(rule: &lab::RuleResult) -> Vec<LegendItem> {
    if rule.activity.as_ref().is_some_and(|a| a.continuous) {
        return vec![LegendItem {
            class: "l-price".to_string(),
            label: "Share of the portfolio in the market".to_string(),
        }];
    }
    let mut items = vec![LegendItem {
        class: "l-price".to_string(),
        label: "Price (dividend-adjusted)".to_string(),
    }];
    if let Some(activity) = &rule.activity {
        items.extend(activity.indicators.iter().map(|line| LegendItem {
            class: indicator_class(line.role).1.to_string(),
            label: line.label.clone(),
        }));
    }
    items
}

/// The price and the lines a rule compares, over the last year, with ▲
/// where it entered the market and ▼ where it left.
fn decisions_chart(asset: &AssetResults, rule: &lab::RuleResult) -> String {
    let (Some(activity), Some(last)) = (&rule.activity, asset.dates.last()) else {
        return String::new();
    };
    let cutoff = *last - chrono::Days::new(DECISIONS_CHART_DAYS);
    let start = asset.dates.partition_point(|d| *d < cutoff);
    let dates = &asset.dates[start..];

    if activity.continuous {
        // A weight that moves continuously: draw the weight itself.
        let weights: Vec<Option<f64>> =
            activity.weights[start..].iter().map(|&w| Some(w)).collect();
        let latest = activity.weights.last().copied().unwrap_or(0.0);
        return charts::line_chart(
            &format!("weights-{}-{}", asset.id, anchor(&rule.name)),
            dates,
            &[Line {
                values: &weights,
                class: "line-price",
            }],
            &format!(
                "{}, {}: share of the portfolio in the market, last year",
                asset.name, rule.name
            ),
            &format!(
                "Between 0 (all in cash) and 1 (fully invested); {} at the last close.",
                format_percent(latest, 0)
            ),
        );
    }
    let price: Vec<Option<f64>> = asset.closes[start..].iter().map(|&c| Some(c)).collect();

    let mut lines = vec![Line {
        values: &price,
        class: "line-price",
    }];
    for indicator in &activity.indicators {
        lines.push(Line {
            values: &indicator.values[start..],
            class: indicator_class(indicator.role).0,
        });
    }

    let markers: Vec<Marker> = activity
        .switches
        .iter()
        .filter(|s| s.index >= start)
        .filter_map(|s| {
            let close = *asset.closes.get(s.index)?;
            Some(Marker {
                index: s.index - start,
                value: close,
                shape: match s.change {
                    lab::positions::Change::Entered => MarkerShape::Up,
                    lab::positions::Change::Left => MarkerShape::Down,
                },
                label: format!(
                    "{}: {} (close {})",
                    s.change.label(),
                    format_date(s.date),
                    format_price(close)
                ),
            })
        })
        .collect();
    let entries = markers
        .iter()
        .filter(|m| m.shape == MarkerShape::Up)
        .count();
    charts::line_chart_with_markers(
        &format!("decisions-{}-{}", asset.id, anchor(&rule.name)),
        dates,
        &lines,
        &markers,
        &format!(
            "{}, {}: price and the lines the rule compares, last year",
            asset.name, rule.name
        ),
        &format!(
            "The {} entered the market {entries} times and left it {} times in this period.",
            rule.name,
            markers.len() - entries
        ),
    )
}

/// Growth of 1 for every rule, on a logarithmic scale.
fn growth_chart(
    id: &str,
    name: &str,
    from: NaiveDate,
    all_dates: &[NaiveDate],
    rules: &[lab::RuleResult],
    classes: &[(String, String)],
) -> String {
    let keep = charts::sample_indices(all_dates.len(), MAX_CHART_POINTS);
    let dates: Vec<_> = keep.iter().map(|&i| all_dates[i]).collect();
    let series: Vec<Vec<Option<f64>>> = rules
        .iter()
        .map(|rule| keep.iter().map(|&i| rule.equity.get(i).copied()).collect())
        .collect();
    let lines: Vec<Line> = series
        .iter()
        .zip(classes)
        .map(|(values, (class, _))| Line {
            values,
            class: class.as_str(),
        })
        .collect();
    let endings: Vec<String> = rules
        .iter()
        .filter_map(|r| {
            let last = r.equity.last()?;
            Some(format!("{} {}×", r.name, format_number(*last, 2)))
        })
        .collect();
    charts::log_line_chart(
        &format!("growth-{id}"),
        &dates,
        &lines,
        &format!(
            "{name}: growth of 1 since {}, logarithmic scale",
            format_date(from)
        ),
        &format!("Growth of 1 by the end: {}.", endings.join(", ")),
    )
}

// --- Charts --------------------------------------------------------------------

/// Sessions in the home-page sparkline: about 3 months.
const SPARK_SESSIONS: usize = 63;
/// Years shown in the price chart and in the drawdown chart.
const PRICE_CHART_YEARS: usize = 2;
const DRAWDOWN_CHART_YEARS: usize = 10;
/// More points than this are reduced (one per horizontal SVG unit is plenty).
const MAX_CHART_POINTS: usize = 720;

fn sparkline(item: &AnalyzedAsset) -> String {
    let closes = item.series.closes();
    let window = &closes[closes.len().saturating_sub(SPARK_SESSIONS)..];
    match (window.first(), window.last()) {
        (Some(first), Some(last)) => charts::sparkline(
            window,
            &format!(
                "{}, last 3 months: from {} to {}",
                item.metrics.name,
                format_price(*first),
                format_price(*last)
            ),
        ),
        _ => String::new(),
    }
}

fn price_chart(item: &AnalyzedAsset) -> String {
    let asset = &item.metrics;
    let (dates, closes) = (item.series.dates(), item.series.closes());
    let sessions = PRICE_CHART_YEARS * asset.days_per_year as usize;
    let start = closes.len().saturating_sub(sessions);
    let (Some(first), Some(last)) = (dates.get(start), dates.last()) else {
        return String::new();
    };

    let price: Vec<Option<f64>> = closes[start..].iter().map(|&c| Some(c)).collect();
    let (low, high) = closes[start..]
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &c| {
            (lo.min(c), hi.max(c))
        });
    let range = format!(
        "from {} to {} (low {}, high {})",
        format_date(*first),
        format_date(*last),
        format_price(low),
        format_price(high)
    );

    if asset.is_level() {
        return charts::line_chart(
            "price",
            &dates[start..],
            &[Line {
                values: &price,
                class: "line-price",
            }],
            &format!(
                "{}: level over the last {PRICE_CHART_YEARS} years",
                asset.name
            ),
            &format!("Daily closes {range}."),
        );
    }

    // Averages are computed on the full history, then cut to the window,
    // so the 200-session line is defined from the first day of the chart.
    let sma_short = metrics::moving_average_series(closes, SMA_SHORT);
    let sma_long = metrics::moving_average_series(closes, SMA_LONG);
    charts::line_chart(
        "price",
        &dates[start..],
        &[
            Line {
                values: &sma_long[start..],
                class: "line-ma-long",
            },
            Line {
                values: &sma_short[start..],
                class: "line-ma-short",
            },
            Line {
                values: &price,
                class: "line-price",
            },
        ],
        &format!(
            "{}: price and moving averages over the last {PRICE_CHART_YEARS} years",
            asset.name
        ),
        &format!(
            "Daily closes {range}, with the {SMA_SHORT}-session (dashed) and {SMA_LONG}-session averages."
        ),
    )
}

fn drawdown_chart(item: &AnalyzedAsset) -> String {
    let asset = &item.metrics;
    let (dates, closes) = (item.series.dates(), item.series.closes());
    // Drawdown is measured against the all-time high, so compute it on the
    // full history and only then keep the last years.
    let drawdowns = metrics::drawdown_series(closes);
    let sessions = DRAWDOWN_CHART_YEARS * asset.days_per_year as usize;
    let start = drawdowns.len().saturating_sub(sessions);
    let (chart_dates, values) =
        charts::downsample_min(&dates[start..], &drawdowns[start..], MAX_CHART_POINTS);

    let deepest = values
        .iter()
        .zip(&chart_dates)
        .min_by(|a, b| a.0.total_cmp(b.0))
        .map(|(v, d)| format!("{} on {}", format_signed_percent(*v, 1), format_date(*d)))
        .unwrap_or_default();
    let years = (dates.len() - start) / asset.days_per_year as usize;
    charts::area_chart(
        "drawdown",
        &chart_dates,
        &values,
        &format!("{}: drawdown over the last {years} years", asset.name),
        &format!(
            "Distance from the all-time high. Deepest point in this period: {deepest}. Today: {}.",
            or_na(asset.drawdown.map(|d| format_signed_percent(d.current, 1)))
        ),
    )
}

fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), SiteError> {
    let io_error = |source| SiteError::Io {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::write(path, contents).map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::analyze;
    use crate::config::Config;
    use crate::data::Series;
    use chrono::NaiveDate;

    const DISCLAIMER: &str = "Educational and informational content. It does not constitute \
                              investment advice or a recommendation. Data may contain errors or delays.";

    fn sample_assets() -> Vec<AnalyzedAsset> {
        let text = "[[asset]]\nid = \"up\"\nname = \"Rising <Index>\"\nticker = \"^UP\"\nkind = \"index\"\n\
                    [[asset]]\nid = \"vix\"\nname = \"VIX\"\nticker = \"^VIX\"\nkind = \"level_indicator\"\n";
        let config: Config = toml::from_str(text).unwrap();
        let start = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let dates: Vec<NaiveDate> = (0..400).map(|i| start + chrono::Days::new(i)).collect();
        let closes: Vec<f64> = (0..400)
            .map(|i| 100.0 + i as f64 * 0.1 + (i % 3) as f64)
            .collect();
        let series = Series::new(dates, closes).unwrap();
        config
            .assets
            .iter()
            .map(|a| AnalyzedAsset {
                metrics: analyze(a, &series, a.id == "vix"),
                series: Series::new(series.dates().to_vec(), series.closes().to_vec()).unwrap(),
            })
            .collect()
    }

    #[test]
    fn table_rows_are_grouped_by_section_in_file_order() {
        let mut assets = sample_assets();
        assets[0].metrics.section = String::from("Markets");
        assets[0].metrics.currency = Some(String::from("USD"));
        assets[1].metrics.section = String::from("Crypto");
        // A third asset that belongs to the first section, listed last.
        let mut extra = sample_assets().remove(0);
        extra.metrics.name = String::from("Second");
        assets.push(extra);

        let sections = table_sections(&assets);
        let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Markets", "Crypto"]);
        let names: Vec<&str> = sections[0].rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Rising <Index>", "Second"]);
        assert!(sections[0].rows[0].date.ends_with(" · USD"));
        assert!(!sections[0].rows[1].date.contains('·'));
    }

    /// A regime study with two regimes.
    fn sample_study() -> lab::regime_study::RegimeStudy {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let dates: Vec<NaiveDate> = (0..120).map(|i| start + chrono::Days::new(i)).collect();
        let closes: Vec<f64> = (0..120).map(|i| 100.0 + (i as f64 / 5.0).sin()).collect();
        let regimes: Vec<_> = (0..120)
            .map(|i| {
                Some(if i % 40 < 20 {
                    crate::regime::Regime::Calm
                } else {
                    crate::regime::Regime::Stressed
                })
            })
            .collect();
        lab::regime_study::study("S&P 500", &dates, &closes, &regimes).unwrap()
    }

    /// A risk-parity portfolio of two synthetic markets.
    fn sample_portfolios() -> Vec<PortfolioResults> {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let days = 300;
        let dates: Vec<NaiveDate> = (0..days).map(|i| start + chrono::Days::new(i)).collect();
        let market = |id: &str, wiggle: f64| lab::LabAsset {
            id: id.to_string(),
            name: id.to_uppercase(),
            ticker: id.to_uppercase(),
            dates: dates.clone(),
            closes: (0..days)
                .map(|i| 100.0 + wiggle * (i as f64 / 7.0).sin() + i as f64 * 0.05)
                .collect(),
            cash: vec![0.0; days as usize],
            days_per_year: 252,
            spikes: Vec::new(),
        };
        let (a, b) = (market("aaa", 2.0), market("bbb", 6.0));
        let rule = lab::portfolios::RiskParity {
            assets: vec!["aaa".into(), "bbb".into()],
            window: 60,
        };
        vec![
            lab::compare_portfolio(&rule, &[&a, &b], &[dates[0]], &[3.0])
                .unwrap()
                .unwrap(),
        ]
    }

    /// Lab results for a synthetic market with one bad print.
    fn sample_lab() -> Vec<AssetResults> {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
        let days = 400;
        let dates: Vec<NaiveDate> = (0..days).map(|i| start + chrono::Days::new(i)).collect();
        let closes: Vec<f64> = (0..days)
            .map(|i| 100.0 * (1.0 + 0.3 * (i as f64 / 40.0).sin()) + i as f64 * 0.2)
            .collect();
        let asset = lab::LabAsset {
            id: String::from("mkt"),
            name: String::from("Market <TR>"),
            ticker: String::from("MKT"),
            cash: vec![0.0001; days as usize],
            closes,
            dates: dates.clone(),
            days_per_year: 252,
            spikes: vec![lab::clean::Spike {
                date: dates[10],
                change: -0.4,
            }],
        };
        let mut results = lab::compare(&asset, &lab::strategies::catalogue())
            .unwrap()
            .unwrap();
        results.overfitting = lab::overfitting::analyze(&asset).unwrap();
        assert!(results.overfitting.is_some());
        let mut all = vec![results];
        lab::montecarlo::simulate_all(std::slice::from_ref(&asset), &mut all, 30, 20);
        all
    }

    fn build(dir_name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pulso-site-{dir_name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let assets = sample_assets();
        let metrics: Vec<AssetMetrics> = assets.iter().map(|a| a.metrics.clone()).collect();
        let regime = crate::regime::assess(&metrics);
        let summary = crate::summary::summarize(&metrics, &regime, None);
        let refs: Vec<&AnalyzedAsset> = assets.iter().collect();
        let correlations = crate::analysis::correlations(&refs);
        let input = SiteInput {
            assets: &assets,
            regime: &regime,
            summary: &summary,
            correlations: &correlations,
            source: "Test Source",
            updated_at: "2026-11-27T22:31:00Z".parse().unwrap(),
            build_id: "abc1234",
            base_url: DEFAULT_BASE_URL,
            lab: &sample_lab(),
            portfolios: &sample_portfolios(),
            regime_study: Some(&sample_study()),
        };
        build_site(&dir, &input).unwrap();
        dir
    }

    fn read(dir: &Path, page: &str) -> String {
        fs::read_to_string(dir.join(page)).unwrap()
    }

    const PAGES: [&str; 9] = [
        "index.html",
        "methodology.html",
        "assets/up.html",
        "assets/vix.html",
        "quant/index.html",
        "quant/mkt.html",
        "quant/risk-parity.html",
        "quant/methodology.html",
        "quant/rule-200-day-filter.html",
    ];

    #[test]
    fn every_page_has_disclaimer_source_and_update_time() {
        let dir = build("footer");
        for page in PAGES {
            let html = read(&dir, page);
            assert!(html.contains(DISCLAIMER), "{page} lacks the disclaimer");
            assert!(
                html.contains("Data: Test Source"),
                "{page} lacks the source"
            );
            assert!(
                html.contains("Last updated Nov 27, 2026, 22:31 UTC"),
                "{page}"
            );
            // The quant analysis entry links to the preview, relative to each page.
            let root = if page.contains('/') { "../" } else { "" };
            assert!(
                html.contains(&format!(r#"href="{root}quant/index.html""#)),
                "{page}"
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quant_overview_shows_standings_and_recent_decisions() {
        let dir = build("quant");
        let html = read(&dir, "quant/index.html");
        assert!(
            html.contains("Hypothetical backtests. Past results do not predict future results.")
        );
        // One column per rule of the catalogue, one row per market.
        for name in [
            "200-day filter",
            "50-day filter",
            "20/50 crossover",
            "21-day momentum",
        ] {
            assert!(html.contains(name), "{name}");
        }
        // Askama escapes "<" in names as "&#60;".
        assert!(html.contains(r#"<a href="mkt.html">Market &#60;TR&#62;</a>"#));
        assert!(html.contains("In since") || html.contains("Out since"));
        assert!(html.contains("Decisions of the last 30 days"));
        assert!(html.contains("Portfolios of several markets"));
        assert!(html.contains("Does the thermometer carry information?"));
        assert!(html.contains(r#"<a href="mkt.html#overfitting-title">"#));
        // The explanations live on the lab's methodology page.
        assert!(html.contains(r#"href="methodology.html#overfitting-help""#));
        assert!(html.contains(r#"href="methodology.html#montecarlo-help""#));
        assert!(html.contains("The lab in brief"));
        assert!(html.contains(r#"<a href="rule-200-day-filter.html">200-day filter</a>"#));
        assert!(
            !html.contains("Preview"),
            "the section is no longer a preview"
        );
        assert!(html.contains(r#"<a href="mkt.html#montecarlo-title">"#));
        assert!(html.contains("All days"));
        assert!(html.contains(r#"<a href="risk-parity.html">Risk parity</a>"#));
        assert!(html.contains(r#"href="../style.css""#));
        assert_eq!(crate::summary::find_forbidden(&html), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quant_market_page_shows_every_rule() {
        let dir = build("quant-market");
        let html = read(&dir, "quant/mkt.html");
        assert!(html.contains(r#"<a href="index.html">Quant analysis</a>"#));
        assert!(html.contains("Always invested") && html.contains("Cash (T-bills)"));
        assert!(html.contains("Cost drag") && html.contains("P(Sharpe &gt; 0)"));
        assert!(html.contains("looks like a data error"), "bad prints");
        // One entries-and-exits block per strategy, with an anchor.
        assert!(html.contains(r#"id="rule-20-50-crossover""#));
        let rules = lab::strategies::catalogue().len();
        assert_eq!(html.matches("As of the close of").count(), rules);
        assert!(html.contains(r#"class="marker-up""#) || html.contains(r#"class="marker-down""#));
        assert!(html.contains("line-s4"), "one color per strategy");
        assert!(html.contains(r#"id="overfitting-title""#));
        assert!(html.contains(r#"href="rule-20-50-crossover.html">on every market</a>"#));
        assert!(
            html.contains(r#"id="drawdowns-mkt-title""#),
            "drawdown chart"
        );
        assert!(html.contains("Monte Carlo: other possible histories"));
        assert!(html.contains(r#"class="bar-pos""#) || html.contains(r#"class="bar-neg""#));
        assert!(html.contains("of the histories (CAGR difference, median"));
        assert!(html.contains("Probability of backtest overfitting:"));
        assert!(
            html.contains(r#"id="sensitivity-mkt-title""#)
                && html.contains(r#"id="crossovers-mkt-title""#)
        );
        assert_eq!(crate::summary::find_forbidden(&html), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quant_portfolio_page() {
        let dir = build("quant-portfolio");
        let html = read(&dir, "quant/risk-parity.html");
        assert!(html.contains("AAA and BBB, each weighted by the inverse of its volatility"));
        assert!(html.contains("Equal weight, monthly") && html.contains("Cash (T-bills)"));
        assert!(html.contains("Weights at the last rebalancing"));
        assert!(html.contains("Decided at the close of"));
        assert!(html.contains("P(Sharpe &gt; 0)"), "the shared tables");
        assert_eq!(crate::summary::find_forbidden(&html), None);
        let sitemap = read(&dir, "sitemap.xml");
        assert!(sitemap.contains("quant/risk-parity.html") && sitemap.contains("quant/mkt.html"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quant_rule_page_compares_every_market() {
        let dir = build("quant-rule");
        let html = read(&dir, "quant/rule-21-day-momentum.html");
        assert!(html.contains("<h1>21-day momentum</h1>"));
        assert!(
            html.contains(
                "In the market while the close is above the close of 21 sessions earlier."
            )
        );
        assert!(html.contains("had a higher Sharpe ratio on"));
        assert!(html.contains(r#"class="interval""#), "forest plot");
        assert!(html.contains(r#"<a href="mkt.html#rule-21-day-momentum">"#));
        assert_eq!(crate::summary::find_forbidden(&html), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quant_methodology_page() {
        let dir = build("quant-method");
        let html = read(&dir, "quant/methodology.html");
        for anchor in [
            "engine-title",
            "data-title",
            "measures-title",
            "overfitting-help",
            "montecarlo-help",
            "study-help",
            "limits-title",
        ] {
            assert!(html.contains(&format!(r#"id="{anchor}""#)), "{anchor}");
        }
        assert!(html.contains("<td>MKT</td>"), "data table");
        assert!(html.contains("Taxes</strong> are not included"));
        assert_eq!(crate::summary::find_forbidden(&html), None);
        // The home page links to the lab with one sentence from it.
        let home = read(&dir, "index.html");
        assert!(home.contains("From the strategy lab:"));
        let sitemap = read(&dir, "sitemap.xml");
        assert!(
            sitemap.contains("quant/methodology.html")
                && sitemap.contains("quant/rule-20-50-crossover.html")
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rule_anchors() {
        assert_eq!(anchor("20/50 crossover"), "rule-20-50-crossover");
        assert_eq!(anchor("200-day filter"), "rule-200-day-filter");
    }

    #[test]
    fn links_are_relative_to_each_page() {
        let dir = build("links");
        let index = read(&dir, "index.html");
        assert!(index.contains(r#"href="assets/up.html""#));
        assert!(index.contains(r#"href="style.css""#));
        let asset = read(&dir, "assets/up.html");
        assert!(asset.contains(r#"href="../style.css""#));
        assert!(asset.contains(r#"href="../index.html""#));
        // No root-absolute links: the site lives under a sub-path.
        for page in PAGES {
            assert!(!read(&dir, page).contains(r#"href="/"#), "{page}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_are_html_escaped() {
        let dir = build("escape");
        let index = read(&dir, "index.html");
        assert!(index.contains("Rising &#60;Index&#62;"));
        assert!(!index.contains("Rising <Index>"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_asset_is_flagged() {
        let dir = build("stale");
        assert!(read(&dir, "index.html").contains("Stale data"));
        assert!(read(&dir, "assets/vix.html").contains("The last update of this asset failed"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pages_include_charts() {
        let dir = build("charts");
        let index = read(&dir, "index.html");
        assert_eq!(index.matches(r#"class="sparkline""#).count(), 2);
        let asset = read(&dir, "assets/up.html");
        assert!(asset.contains(r#"class="line-ma-long""#));
        assert!(asset.contains(r#"class="area-dd""#));
        let vix = read(&dir, "assets/vix.html");
        assert!(vix.contains(r#"class="line-price""#));
        assert!(!vix.contains(r#"class="area-dd""#)); // no drawdown for a level
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn writes_static_files() {
        let dir = build("static");
        assert!(dir.join("style.css").exists());
        assert!(dir.join("favicon.svg").exists());
        for image in ["og-image.png", "og-quant.png"] {
            let png = fs::read(dir.join(image)).unwrap();
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{image}"); // PNG signature
        }
        // The strategy lab's pages share their own preview image.
        assert!(read(&dir, "quant/index.html").contains("Pulso/og-quant.png"));
        assert!(read(&dir, "index.html").contains("Pulso/og-image.png"));
        let sitemap = read(&dir, "sitemap.xml");
        assert!(sitemap.contains("<loc>https://francfer-art.github.io/Pulso/assets/up.html</loc>"));
        assert!(
            read(&dir, "robots.txt")
                .contains("Sitemap: https://francfer-art.github.io/Pulso/sitemap.xml")
        );
        // The 404 page can be served from any path, so its links are absolute.
        assert!(
            read(&dir, "404.html")
                .contains(r#"href="https://francfer-art.github.io/Pulso/style.css""#)
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
