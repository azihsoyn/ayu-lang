# Ayu logo

Hand-written SVG: flat shapes, no fonts, no raster images. Both files work on light and dark
backgrounds.

| File | Use |
| --- | --- |
| [`ayu.svg`](ayu.svg) | **The logo.** A leaping ayu (sweetfish): a slender arc with an olive back, a silver belly, gold fins and forked tail, and the yellow spot behind the gill that real ayu carry. |
| [`ayu-mark.svg`](ayu-mark.svg) | **The mark, for small sizes** (a favicon, 32px and below). The same arc alone: body, tail, the yellow spot and the eye. |

## Palette

| Color | Hex | Used for |
| --- | --- | --- |
| Olive | `#7A8A2E` | the back (the whole body in the mark) |
| Silver | `#DCE7ED` | the belly |
| Gold | `#C9A227` | fins and tail |
| Yellow | `#F5C842` | the spot behind the gill |
| Deep river | `#24434F` | eye and gill line |

The terminal art of `ayu version` (`src/logo.rs`) draws the fish swimming level, with the same
colors (its body and the word "ayu" are silver-blue `#A3BFD1`, which reads better as text): 24-bit
escapes when `COLORTERM` is `truecolor` or `24bit`, and the nearest 256-color indices otherwise
(100, 110, 178, 221; the eye is bold near-white `#E8F0F4`, since deep river is too dark on a dark
terminal). It prints no colors when output is not a terminal, or when `NO_COLOR` is set or
`TERM=dumb`.
