# 08 · Polish: share previews, mobile, dark mode and the details

## What was built

The last phase is about the details that make a site pleasant to visit and to share. Links to Pulso now
show a proper preview card on LinkedIn. On a phone, the asset table keeps the asset name in view while
you scroll sideways. Light and dark mode follow the visitor's system setting, including inside the charts.
There's a friendly "page not found" page, and a sitemap so search engines can find every page. The
README now shows what the site looks like.

## The key idea

**Embed everything, ship one binary.** The CSS, the favicon and even the preview image are compiled
into the program:

```rust
const STYLE_CSS: &str = include_str!("../static/style.css");
const OG_IMAGE_PNG: &[u8] = include_bytes!("../static/og-image.png");
```

`pulso build` needs no other file at runtime. It writes the whole site, 440 KB for 12 pages, with no
JavaScript and one stylesheet.

**Accessibility is a set of small decisions:** signs written out (+1.6%, −5.5%) so color is never the
only signal, `<title>`/`<desc>` on every chart, a table version of the heatmap for screen readers, a
"skip to content" link and visible focus outlines.

## What I learned about Rust, coming from C

1. **`include_bytes!` vs `xxd -i`.** Embedding a binary in C means generating a header with a byte
   array. In Rust it's one macro, checked at compile time, typed as `&'static [u8]`.
2. **`impl AsRef<[u8]>`** let one `write()` function accept both text (`String`) and bytes (`&[u8]`).
   It's the generic version of C's `const void *buf, size_t len`, without losing the type.
3. **The compiler as a refactoring partner.** Changing a field from `&'static str` to `String` made
   the compiler list every place to update, so nothing was missed.

## Something visual

`docs/screenshots/`: the home page in light and dark mode, the S&P 500 page, and the phone view.
`static/og-image.png` is the 1200×630 preview card.

## LinkedIn post draft

> Eight phases, one Rust binary, zero JavaScript: Pulso is done (for now).
>
> It started as "I know C, let's learn Rust with a real project". Today it's a website that, every
> weekday, downloads market data for 9 assets, computes volatility, trends, drawdowns and correlations,
> classifies the market as Calm / Normal / Tense / Stressed with published rules, writes a short summary
> and publishes itself. Hosting: €0.
>
> In numbers: about 5,800 lines of Rust (tests included), 129 tests, 12 pages, 440 KB in total.
>
> What I'd tell another C programmer starting Rust:
> • The borrow checker felt strict for a week, then it felt like a reviewer catching bugs before they exist.
> • Option and Result replace "remember to check for NULL / -1" with "you can't forget".
> • Cargo + clippy + built-in tests remove most of the friction around the code.
>
> Everything is descriptive, not advice, and a test makes sure the text never says "buy".
>
> Site and code in the comments. Feedback very welcome.
>
> #Rust #RustLang #LearningInPublic #CProgramming
