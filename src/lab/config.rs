//! Reads the lab's catalogue from `strategies.toml`.
//!
//! Each rule is an `enum` variant carrying its own parameters, the Rust
//! equivalent of a C tagged union:
//!
//! ```c
//! struct spec { enum { FILTER, CROSSOVER } kind;
//!               union { struct { int window; } filter;
//!                       struct { int fast, slow; } crossover; } u; };
//! ```
//!
//! but the compiler checks that the tag and the fields always match, and
//! serde fills it straight from the TOML `kind = "..."` key.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::portfolios::{
    CrossSectionalMomentum, DualMomentum, FixedWeights, Portfolio, RiskParity,
};
use super::strategies::{
    Momentum, MovingAverageCrossover, MovingAverageFilter, Strategy, VolatilityTarget,
};

/// The whole `strategies.toml` file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabConfig {
    #[serde(rename = "strategy", default)]
    pub strategies: Vec<StrategySpec>,
    #[serde(rename = "portfolio", default)]
    pub portfolios: Vec<PortfolioSpec>,
}

/// A single-market rule and its parameters.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StrategySpec {
    MovingAverageFilter {
        window: usize,
    },
    MovingAverageCrossover {
        fast: usize,
        slow: usize,
    },
    Momentum {
        lookback: usize,
    },
    VolatilityTarget {
        target: f64,
        window: usize,
        #[serde(default = "default_max_weight")]
        max_weight: f64,
        #[serde(default = "default_band")]
        band: f64,
    },
}

fn default_max_weight() -> f64 {
    1.0
}

fn default_band() -> f64 {
    0.10
}

/// A multi-market rule and its parameters.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortfolioSpec {
    FixedWeights {
        name: String,
        assets: Vec<String>,
        weights: Vec<f64>,
    },
    RiskParity {
        assets: Vec<String>,
        window: usize,
    },
    CrossSectionalMomentum {
        assets: Vec<String>,
        lookback: usize,
        skip: usize,
        top: usize,
    },
    DualMomentum {
        risky: Vec<String>,
        safe: String,
        lookback: usize,
    },
}

/// Everything that can go wrong while loading the catalogue.
#[derive(Debug)]
pub enum LabConfigError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Parse(toml::de::Error),
    /// A rule has parameters that make no sense; `index` counts from 1.
    Invalid {
        section: &'static str,
        index: usize,
        reason: &'static str,
    },
}

impl fmt::Display for LabConfigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            LabConfigError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            LabConfigError::Parse(err) => write!(f, "invalid strategies file: {err}"),
            LabConfigError::Invalid {
                section,
                index,
                reason,
            } => write!(f, "{section} #{index}: {reason}"),
        }
    }
}

impl std::error::Error for LabConfigError {}

impl StrategySpec {
    fn check(&self) -> Result<(), &'static str> {
        match *self {
            StrategySpec::MovingAverageFilter { window } if window < 2 => {
                Err("window must be at least 2")
            }
            StrategySpec::MovingAverageCrossover { fast, slow } if fast < 1 || fast >= slow => {
                Err("fast must be at least 1 and shorter than slow")
            }
            StrategySpec::Momentum { lookback } if lookback < 1 => {
                Err("lookback must be at least 1")
            }
            StrategySpec::VolatilityTarget {
                target,
                window,
                max_weight,
                band,
            } => {
                if !(target > 0.0 && target < 2.0) {
                    Err("target must be between 0 and 2 (e.g. 0.15)")
                } else if window < 2 {
                    Err("window must be at least 2")
                } else if !(max_weight > 0.0 && max_weight <= 3.0) {
                    Err("max_weight must be above 0 and at most 3")
                } else if !(0.0..1.0).contains(&band) {
                    Err("band must be at least 0 and below 1")
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    /// The strategy these parameters describe.
    pub fn build(&self) -> Box<dyn Strategy> {
        match *self {
            StrategySpec::MovingAverageFilter { window } => {
                Box::new(MovingAverageFilter { window })
            }
            StrategySpec::MovingAverageCrossover { fast, slow } => {
                Box::new(MovingAverageCrossover { fast, slow })
            }
            StrategySpec::Momentum { lookback } => Box::new(Momentum { lookback }),
            StrategySpec::VolatilityTarget {
                target,
                window,
                max_weight,
                band,
            } => Box::new(VolatilityTarget {
                target,
                window,
                max_weight,
                band,
            }),
        }
    }
}

impl PortfolioSpec {
    fn check(&self) -> Result<(), &'static str> {
        match self {
            PortfolioSpec::FixedWeights {
                name,
                assets,
                weights,
            } => {
                if name.trim().is_empty() {
                    Err("name is empty")
                } else if assets.is_empty() || assets.len() != weights.len() {
                    Err("needs one weight per asset")
                } else if weights.iter().any(|w| !(0.0..=1.0).contains(w))
                    || (weights.iter().sum::<f64>() - 1.0).abs() > 1e-6
                {
                    Err("weights must be between 0 and 1 and add up to 1")
                } else {
                    Ok(())
                }
            }
            PortfolioSpec::RiskParity { assets, window } => {
                if assets.len() < 2 {
                    Err("needs at least 2 assets")
                } else if *window < 2 {
                    Err("window must be at least 2")
                } else {
                    Ok(())
                }
            }
            PortfolioSpec::CrossSectionalMomentum {
                assets,
                lookback,
                skip,
                top,
            } => {
                if assets.len() < 2 {
                    Err("needs at least 2 assets")
                } else if skip >= lookback {
                    Err("skip must be shorter than lookback")
                } else if *top < 1 || *top >= assets.len() {
                    Err("top must be at least 1 and fewer than the assets")
                } else {
                    Ok(())
                }
            }
            PortfolioSpec::DualMomentum {
                risky, lookback, ..
            } => {
                if risky.is_empty() {
                    Err("needs at least 1 risky asset")
                } else if *lookback < 1 {
                    Err("lookback must be at least 1")
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The portfolio rule these parameters describe.
    pub fn build(&self) -> Box<dyn Portfolio> {
        match self.clone() {
            PortfolioSpec::FixedWeights {
                name,
                assets,
                weights,
            } => Box::new(FixedWeights {
                name,
                assets,
                weights,
            }),
            PortfolioSpec::RiskParity { assets, window } => Box::new(RiskParity { assets, window }),
            PortfolioSpec::CrossSectionalMomentum {
                assets,
                lookback,
                skip,
                top,
            } => Box::new(CrossSectionalMomentum {
                assets,
                lookback,
                skip,
                top,
            }),
            PortfolioSpec::DualMomentum {
                risky,
                safe,
                lookback,
            } => Box::new(DualMomentum {
                risky,
                safe,
                lookback,
            }),
        }
    }
}

/// Reads and validates a strategies file.
pub fn load(path: &Path) -> Result<LabConfig, LabConfigError> {
    let text = fs::read_to_string(path).map_err(|source| LabConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    parse(&text)
}

fn parse(text: &str) -> Result<LabConfig, LabConfigError> {
    let config: LabConfig = toml::from_str(text).map_err(LabConfigError::Parse)?;
    for (i, spec) in config.strategies.iter().enumerate() {
        spec.check().map_err(|reason| LabConfigError::Invalid {
            section: "strategy",
            index: i + 1,
            reason,
        })?;
    }
    for (i, spec) in config.portfolios.iter().enumerate() {
        spec.check().map_err(|reason| LabConfigError::Invalid {
            section: "portfolio",
            index: i + 1,
            reason,
        })?;
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/strategies.toml");

    #[test]
    fn repository_file_is_valid() {
        let config = load(Path::new(FILE)).unwrap();
        let names: Vec<String> = config.strategies.iter().map(|s| s.build().name()).collect();
        assert_eq!(
            names,
            [
                "200-day filter",
                "50-day filter",
                "20/50 crossover",
                "21-day momentum",
                "15% volatility target"
            ]
        );
        assert_eq!(config.portfolios.len(), 4);
        assert_eq!(config.portfolios[0].build().name(), "60/40");
    }

    #[test]
    fn enum_variants_carry_their_parameters() {
        let config = parse(
            "[[strategy]]\nkind = \"volatility_target\"\ntarget = 0.1\nwindow = 30\n\
             [[strategy]]\nkind = \"momentum\"\nlookback = 63\n",
        )
        .unwrap();
        assert_eq!(
            config.strategies[0],
            StrategySpec::VolatilityTarget {
                target: 0.1,
                window: 30,
                max_weight: 1.0,
                band: 0.1
            }
        );
        assert_eq!(
            config.strategies[1],
            StrategySpec::Momentum { lookback: 63 }
        );
        assert!(config.portfolios.is_empty());
    }

    #[test]
    fn bad_files_are_rejected() {
        let cases = [
            ("[[strategy]]\nkind = \"astrology\"\n", "unknown kind"),
            ("[[strategy]]\nkind = \"momentum\"\n", "missing parameter"),
            (
                "[[strategy]]\nkind = \"momentum\"\nlookback = 5\nwindow = 3\n",
                "unknown key",
            ),
        ];
        for (text, why) in cases {
            assert!(
                matches!(parse(text), Err(LabConfigError::Parse(_))),
                "{why}"
            );
        }
        let err =
            parse("[[strategy]]\nkind = \"moving_average_crossover\"\nfast = 50\nslow = 20\n")
                .unwrap_err();
        assert_eq!(
            err.to_string(),
            "strategy #1: fast must be at least 1 and shorter than slow"
        );
        let err = parse(
            "[[portfolio]]\nkind = \"fixed_weights\"\nname = \"x\"\nassets = [\"a\", \"b\"]\nweights = [0.6, 0.6]\n",
        )
        .unwrap_err();
        assert!(err.to_string().contains("add up to 1"));
    }
}
