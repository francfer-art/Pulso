//! Pulso: a daily market thermometer.
//!
//! Entry point. For now it prints a banner and writes a placeholder page to
//! `public/`; the `update`, `build` and `run` subcommands will be added in
//! later phases.

use std::path::Path;

mod charts;
mod config;
mod data;
mod format;
mod metrics;
mod regime;
mod site;
mod summary;

/// Directory where the generated website is written.
const OUTPUT_DIR: &str = "public";

/// Returns the one-line banner shown when the program starts.
fn banner() -> String {
    format!(
        "{} v{} - daily market thermometer",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    )
}

/// Identifies this build: the short commit hash on GitHub Actions, which
/// sets the `GITHUB_SHA` environment variable, or "local" otherwise.
fn build_id() -> String {
    match std::env::var("GITHUB_SHA") {
        Ok(sha) => sha.chars().take(7).collect(),
        Err(_) => String::from("local"),
    }
}

fn main() -> std::io::Result<()> {
    println!("{}", banner());

    let build = build_id();
    site::write_coming_soon(Path::new(OUTPUT_DIR), &build)?;
    println!("Wrote {OUTPUT_DIR}/index.html (build: {build})");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_contains_name_and_version() {
        let text = banner();
        assert!(text.starts_with("pulso v"));
        assert!(text.contains(env!("CARGO_PKG_VERSION")));
    }
}
