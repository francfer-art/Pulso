//! Configuration: reads the list of assets from `assets.toml`.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The whole `assets.toml` file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Each `[[asset]]` block in the file.
    #[serde(rename = "asset")]
    pub assets: Vec<Asset>,
}

/// One tracked asset.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub id: String,
    pub name: String,
    pub ticker: String,
    pub kind: AssetKind,
    /// Optional override; read it through [`Asset::days_per_year`].
    days_per_year: Option<u32>,
    /// Optional shorter name for tight spaces (chart labels).
    short_name: Option<String>,
    /// Optional currency of the prices (e.g. "USD"), shown next to them.
    pub currency: Option<String>,
    /// Optional; read it through [`Asset::is_core`].
    core: Option<bool>,
    /// Optional; read it through [`Asset::section`].
    section: Option<String>,
    /// Optional ticker of an investable version that includes dividends (a
    /// total-return index or an ETF), used by the strategy lab. Only core
    /// assets may have one; assets without it are not part of the lab.
    pub lab_ticker: Option<String>,
}

/// What kind of instrument an asset is. In the TOML file it is written in
/// snake_case: `fixed_income`, `level_indicator`...
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Index,
    /// A single company's shares.
    Stock,
    Commodity,
    FixedIncome,
    Currency,
    Crypto,
    /// A level, not a price (e.g. the VIX): no returns or drawdown.
    LevelIndicator,
}

impl AssetKind {
    /// Name as written in `assets.toml`.
    pub fn label(self) -> &'static str {
        match self {
            AssetKind::Index => "index",
            AssetKind::Stock => "stock",
            AssetKind::Commodity => "commodity",
            AssetKind::FixedIncome => "fixed_income",
            AssetKind::Currency => "currency",
            AssetKind::Crypto => "crypto",
            AssetKind::LevelIndicator => "level_indicator",
        }
    }
}

impl Asset {
    /// The short name if one is configured, otherwise the full name.
    pub fn short_name(&self) -> &str {
        self.short_name.as_deref().unwrap_or(&self.name)
    }

    /// Trading days per year used to annualize: the value from the file if
    /// given, otherwise 365 for crypto (it trades every day) and 252 for the rest.
    pub fn days_per_year(&self) -> u32 {
        match (self.days_per_year, self.kind) {
            (Some(days), _) => days,
            (None, AssetKind::Crypto) => 365,
            (None, _) => 252,
        }
    }

    /// Whether the asset is part of the "global picture": the regime, the
    /// correlation heatmap and the summary. The file decides; by default
    /// every asset is core except single stocks, so that a long list of
    /// companies does not outweigh the indices.
    pub fn is_core(&self) -> bool {
        self.core.unwrap_or(self.kind != AssetKind::Stock)
    }

    /// Heading of the home-page table section the asset is listed under:
    /// the value from the file, or "Stocks", "Crypto" or "Markets" by kind.
    pub fn section(&self) -> &str {
        match (&self.section, self.kind) {
            (Some(section), _) => section,
            (None, AssetKind::Stock) => "Stocks",
            (None, AssetKind::Crypto) => "Crypto",
            (None, _) => "Markets",
        }
    }
}

/// Everything that can go wrong while loading the configuration.
#[derive(Debug)]
pub enum ConfigError {
    /// The file could not be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file is not valid TOML, or does not match the expected structure.
    Parse(toml::de::Error),
    /// The file has no `[[asset]]` blocks.
    NoAssets,
    /// An asset has a value that makes no sense.
    Invalid { id: String, reason: &'static str },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            ConfigError::Parse(err) => write!(f, "invalid assets file: {err}"),
            ConfigError::NoAssets => write!(f, "the assets file defines no [[asset]]"),
            ConfigError::Invalid { id, reason } => write!(f, "asset '{id}': {reason}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Reads and validates an assets file.
pub fn load_config(path: &Path) -> Result<Config, ConfigError> {
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse_config(&text)
}

/// Parses and validates the text of an assets file.
fn parse_config(text: &str) -> Result<Config, ConfigError> {
    let config: Config = toml::from_str(text).map_err(ConfigError::Parse)?;
    validate(&config)?;
    Ok(config)
}

fn validate(config: &Config) -> Result<(), ConfigError> {
    if config.assets.is_empty() {
        return Err(ConfigError::NoAssets);
    }

    let mut seen = HashSet::new();
    for asset in &config.assets {
        let invalid = |reason| ConfigError::Invalid {
            id: asset.id.clone(),
            reason,
        };

        // The id becomes a file name, so only allow characters that are safe
        // everywhere (this also rules out "../" tricks).
        let id_is_safe = !asset.id.is_empty()
            && asset
                .id
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
        if !id_is_safe {
            return Err(invalid(
                "id must use only lowercase letters, digits and underscores",
            ));
        }
        // `insert` returns false if the value was already in the set.
        if !seen.insert(asset.id.as_str()) {
            return Err(invalid("id is used by more than one asset"));
        }
        if asset.name.trim().is_empty() {
            return Err(invalid("name is empty"));
        }
        if asset.ticker.trim().is_empty() {
            return Err(invalid("ticker is empty"));
        }
        if asset.section.as_ref().is_some_and(|s| s.trim().is_empty()) {
            return Err(invalid("section is empty"));
        }
        if let Some(ticker) = &asset.lab_ticker {
            if ticker.trim().is_empty() {
                return Err(invalid("lab_ticker is empty"));
            }
            // Single stocks were picked knowing how they did (survivorship
            // bias): backtests on them would look better than they should.
            if !asset.is_core() {
                return Err(invalid("lab_ticker is only allowed on core assets"));
            }
        }
        if asset.days_per_year == Some(0) {
            return Err(invalid("days_per_year must be greater than zero"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETS_FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets.toml");

    fn asset_toml(id: &str, kind: &str, extra: &str) -> String {
        format!(
            "[[asset]]\nid = \"{id}\"\nname = \"Name\"\nticker = \"TICK\"\nkind = \"{kind}\"\n{extra}\n"
        )
    }

    #[test]
    fn repository_assets_file_is_valid() {
        let config = load_config(Path::new(ASSETS_FILE)).unwrap();
        assert_eq!(config.assets.len(), 33);
        let apple = config.assets.iter().find(|a| a.id == "apple").unwrap();
        assert_eq!(apple.kind, AssetKind::Stock);
        assert!(!apple.is_core());
        let ethereum = config.assets.iter().find(|a| a.id == "ethereum").unwrap();
        assert!(!ethereum.is_core());
        let vix = config.assets.iter().find(|a| a.id == "vix").unwrap();
        assert_eq!(vix.kind, AssetKind::LevelIndicator);
        let bitcoin = config.assets.iter().find(|a| a.id == "bitcoin").unwrap();
        assert_eq!(bitcoin.days_per_year(), 365);
    }

    #[test]
    fn parses_all_fields() {
        let config = parse_config(&asset_toml("sp500", "index", "")).unwrap();
        let asset = &config.assets[0];
        assert_eq!(asset.id, "sp500");
        assert_eq!(asset.name, "Name");
        assert_eq!(asset.ticker, "TICK");
        assert_eq!(asset.kind, AssetKind::Index);
    }

    #[test]
    fn days_per_year_defaults_and_override() {
        let text = asset_toml("a", "index", "")
            + &asset_toml("b", "crypto", "")
            + &asset_toml("c", "index", "days_per_year = 260");
        let config = parse_config(&text).unwrap();
        let days: Vec<u32> = config.assets.iter().map(Asset::days_per_year).collect();
        assert_eq!(days, [252, 365, 260]);
    }

    #[test]
    fn snake_case_kinds() {
        let text = asset_toml("a", "fixed_income", "") + &asset_toml("b", "level_indicator", "");
        let config = parse_config(&text).unwrap();
        assert_eq!(config.assets[0].kind, AssetKind::FixedIncome);
        assert_eq!(config.assets[1].kind.label(), "level_indicator");
    }

    #[test]
    fn unknown_kind_is_rejected() {
        let err = parse_config(&asset_toml("a", "bond", "")).unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn core_and_section_defaults_and_overrides() {
        let text = asset_toml("a", "index", "")
            + &asset_toml("b", "stock", "")
            + &asset_toml("c", "crypto", "core = false")
            + &asset_toml("d", "stock", "core = true\nsection = \"US stocks\"");
        let config = parse_config(&text).unwrap();
        let core: Vec<bool> = config.assets.iter().map(Asset::is_core).collect();
        assert_eq!(core, [true, false, false, true]);
        let sections: Vec<&str> = config.assets.iter().map(Asset::section).collect();
        assert_eq!(sections, ["Markets", "Stocks", "Crypto", "US stocks"]);
    }

    #[test]
    fn lab_ticker_only_on_core_assets() {
        let ok = parse_config(&asset_toml("a", "index", "lab_ticker = \"^TR\"")).unwrap();
        assert_eq!(ok.assets[0].lab_ticker.as_deref(), Some("^TR"));

        let stock = asset_toml("b", "stock", "lab_ticker = \"B\"");
        let err = parse_config(&stock).unwrap_err();
        assert_eq!(
            err.to_string(),
            "asset 'b': lab_ticker is only allowed on core assets"
        );
        assert!(parse_config(&asset_toml("c", "index", "lab_ticker = \"\"")).is_err());
    }

    #[test]
    fn empty_section_is_rejected() {
        let err = parse_config(&asset_toml("a", "stock", "section = \" \"")).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }));
    }

    #[test]
    fn unknown_field_is_rejected() {
        // A typo like "tiker" must not be silently ignored.
        let err = parse_config(&asset_toml("a", "index", "colour = \"red\"")).unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn missing_field_is_rejected() {
        let err = parse_config("[[asset]]\nid = \"a\"\n").unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn empty_file_has_no_assets() {
        let err = parse_config("asset = []").unwrap_err();
        assert!(matches!(err, ConfigError::NoAssets));
    }

    #[test]
    fn unsafe_ids_are_rejected() {
        for id in ["", "../etc", "S&P", "has space", "Upper"] {
            let err = parse_config(&asset_toml(id, "index", "")).unwrap_err();
            assert!(
                matches!(err, ConfigError::Invalid { .. }),
                "id {id:?} should be rejected"
            );
        }
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let text = asset_toml("gold", "commodity", "") + &asset_toml("gold", "commodity", "");
        let err = parse_config(&text).unwrap_err();
        assert_eq!(
            err.to_string(),
            "asset 'gold': id is used by more than one asset"
        );
    }

    #[test]
    fn zero_days_per_year_is_rejected() {
        let err = parse_config(&asset_toml("a", "index", "days_per_year = 0")).unwrap_err();
        assert!(matches!(err, ConfigError::Invalid { .. }));
    }

    #[test]
    fn missing_file_is_io_error() {
        let err = load_config(Path::new("does/not/exist.toml")).unwrap_err();
        assert!(matches!(err, ConfigError::Io { .. }));
    }
}
