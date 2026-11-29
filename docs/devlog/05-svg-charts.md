# 05 · SVG charts, drawn by hand

## What was built

Pulso now draws its own charts: a small three-month trend line next to every asset on the home page,
and on each asset page a two-year price chart with its 50- and 200-session averages and a ten-year
drawdown chart that shows every crash and recovery. No charting library is involved. The program
writes the drawing instructions itself, and the charts follow the light/dark theme and describe
themselves to screen readers.

## The key idea

**An SVG is just text.** A line chart is a list of points:

```rust
let x = |i| left + width * i / (n - 1);                    // position in time
let y = |v| top + height * (max - v) / (max - min);       // higher value = higher on screen
// <polyline class="line-price" points="64.0,210.3 65.0,208.9 ..."/>
```

The fiddly parts were the details: "nice" axis labels (4,000 · 5,000 · 6,000 rather than 4,137 · 5,274),
breaking a line where a moving average is not defined yet, and shrinking 2,500 daily drawdowns to
720 points without losing the deepest one (each bucket keeps its minimum, and the last point is always
today's).

## What I learned about Rust, coming from C

1. **`write!` into a `String`** is `snprintf` into a buffer that grows by itself. No size calculations,
   no truncation and no overflow.
2. **Closures as tiny local functions.** `let x = |i| ...; let y = |v| ...;` capture the chart
   dimensions, so the drawing code reads like the math.
3. **`total_cmp` for floats.** `f64` doesn't implement `Ord` because of NaN, so `min_by(|a, b|
   a.total_cmp(b))` makes the ordering explicit instead of silently undefined.

## Something visual

S&P 500 page: two years of daily closes with the 50-session (dashed) and 200-session averages, and a
ten-year drawdown chart where the COVID crash (−34%, March 2020) and the 2022 bear market (−25%) stand
out. Home page: a sparkline per asset. Screenshot: `docs/screenshots/asset-light.png`.

## LinkedIn post draft

> I drew the COVID crash with a for loop.
>
> Phase 5 of Pulso, my first Rust project: charts. No charting library. An SVG image is just text
> (lines, points, rectangles), so the program writes it directly:
> <polyline points="64,210 65,208 66,205 …"/>
>
> Each asset page now has a two-year price chart with its 50- and 200-day averages, and a ten-year
> drawdown chart. You can see March 2020 (−34%) and 2022 (−25%) as deep red valleys.
>
> Small things that took the most care:
> • Axis labels at round numbers (5,000 not 5,137).
> • Shrinking 2,500 days to 720 points without losing the worst day.
> • Making the chart readable for screen readers (<title> and <desc>), and making it follow dark mode
>   through CSS variables.
>
> Coming from C: building the SVG with write! into a String felt like snprintf with the buffer sizing
> done for me. No overflow, no truncation.
>
> github.com/francfer-art/Pulso
>
> #Rust #RustLang #LearningInPublic #DataVisualization
