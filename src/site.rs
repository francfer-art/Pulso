//! Renders the static website pages into `public/`.

use std::fs;
use std::io;
use std::path::Path;

/// Placeholder page shown while the real site is under construction.
///
/// `include_str!` reads the file at compile time and embeds its contents in
/// the binary as a `&'static str`, so the program needs no files at runtime.
const COMING_SOON_TEMPLATE: &str = include_str!("../templates/coming_soon.html");

/// Builds the placeholder page, stamping it with `build_id`.
fn render_coming_soon(build_id: &str) -> String {
    COMING_SOON_TEMPLATE.replace("{{BUILD_ID}}", build_id)
}

/// Writes the placeholder page to `<out_dir>/index.html`, creating `out_dir`
/// if it does not exist.
pub fn write_coming_soon(out_dir: &Path, build_id: &str) -> io::Result<()> {
    fs::create_dir_all(out_dir)?;
    fs::write(out_dir.join("index.html"), render_coming_soon(build_id))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coming_soon_is_stamped_with_build_id() {
        let html = render_coming_soon("abc1234");
        assert!(html.contains("<code>abc1234</code>"));
        assert!(!html.contains("{{BUILD_ID}}"));
    }

    #[test]
    fn coming_soon_includes_disclaimer() {
        let html = render_coming_soon("local");
        assert!(html.contains(
            "Educational and informational content. It does not constitute investment \
             advice or a recommendation. Data may contain errors or delays."
        ));
    }
}
