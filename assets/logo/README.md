# Ayu logo

An ayu (sweetfish) leaping over brushed waves: ink-like navy strokes, an olive back, gold fins and
the two yellow spots behind the gill that real ayu carry.

| File | Use |
| --- | --- |
| [`ayu.svg`](ayu.svg) | **The logo**: the fish, the waves and the word "ayu". For light backgrounds. |
| [`ayu-dark.svg`](ayu-dark.svg) | The logo for dark backgrounds: the fish keeps its colors and gets a thin cream rim, the word is off-white and the waves are a lighter blue. |
| [`ayu-mark.svg`](ayu-mark.svg) | **The mark**: the fish alone, for icons and small sizes. For light backgrounds. |
| [`ayu-mark-dark.svg`](ayu-mark-dark.svg) | The mark with the cream rim, for dark backgrounds. |

The files are flat-color paths traced from a raster drawing: no fonts, no gradients, no embedded
images, and a transparent background.

## Palette

| Color | Hex | Used for |
| --- | --- | --- |
| Navy | `#082545` | the brush strokes of the fish and the word "ayu" |
| Wave blue | `#1B5586` | the waves (`#4F8FCC` on dark) |
| Olive | `#838E2A`, `#A3AB3C` | the back |
| Gold | `#F2B526` | fins and tail (`#C98A1C` for the fin rays) |
| Yellow | `#FCCB1E` | the two spots and the eye |
| Cream | `#F6F4E8` | the belly, and the rim on dark |
| Off-white | `#EEF2F5` | the word "ayu" on dark |

The terminal art of `ayu version` (`src/logo.rs`) is a separate, simpler drawing of the fish with
its own close colors: 24-bit escapes when `COLORTERM` is `truecolor` or `24bit`, and the nearest
256-color indices otherwise. It prints no colors when output is not a terminal, or when `NO_COLOR`
is set or `TERM=dumb`.
