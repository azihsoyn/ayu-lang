# Ayu logo

Hand-written SVG: flat shapes, no fonts, no raster images.

| File | Candidate |
| --- | --- |
| [`logo-a.svg`](logo-a.svg) | **Silhouette.** A slender ayu (sweetfish) facing left: olive back, silver-blue body, gold fins and forked tail, and the yellow spot behind the gill that real ayu carry. |
| [`logo-b.svg`](logo-b.svg) | **One line.** The fish drawn with a single stroke that leaves the tail as a fishing line, a thread: Ayu's concurrency is threads. Only the eye and the yellow spot are filled. |
| [`logo-c.svg`](logo-c.svg) | **Fish and wordmark.** The fish of `logo-a` next to "ayu" drawn with round strokes; the descender of the `y` ends in a hook. |

**Recommended: `logo-a`**, copied to [`ayu.svg`](ayu.svg). It is the one that still reads as a
fish at 16px (a favicon), its colors work on light and dark backgrounds, and it is the shape that
`ayu version` draws in the terminal. `logo-c` is the same fish with a wordmark, for banners on light
backgrounds; `logo-b` is the most "thread"-like, but thin lines get lost at small sizes.

## Palette

| Color | Hex | Used for |
| --- | --- | --- |
| Olive | `#7A8A2E` | the back |
| Silver-blue | `#A3BFD1` | the body (and the terminal wordmark) |
| Gold | `#C9A227` | fins and tail |
| Yellow | `#F5C842` | the spot behind the gill |
| Deep river | `#24434F` | eye, gill line, outlines and the SVG wordmark |

The terminal art (`src/logo.rs`) uses the same colors as 24-bit escapes when `COLORTERM` is
`truecolor` or `24bit`, and the nearest 256-color indices otherwise (100, 110, 178, 221; the eye is
bold near-white `#E8F0F4`, since deep river is too dark on a dark terminal). It prints no colors
when output is not a terminal, or when `NO_COLOR` is set or `TERM=dumb`.
