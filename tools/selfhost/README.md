# The Ayu compiler's modules next to the Rust compiler's

`ayu build --selfhost` builds a module with the compiler written in Ayu (`selfhost/`, SPEC §14
step 15) in place of the Rust one. The Rust compiler stays the one `ayu` runs by default until
the Ayu compiler's modules are as fast. `compare.py` says how far they are:

    cargo build --release
    python3 -I tools/selfhost/compare.py [--rounds 3] [--runs 5] [name...]

It builds each of [bench/programs](../../bench/programs) with both compilers, checks that the
two runs give the same, and times them. The two builds are timed one after the other in each
round, with `AYU_NO_CACHE=1`, so each time has Wasmtime's compilation in it for both alike. The
benchmark tables in [bench/](../../bench/README.md) are measured otherwise, by ayu-bench, and are
not these.

## Last measured

On an arm64 laptop on 2026-12-24, with the code of the change that gave the Ayu compiler regions
(load average about 4.5): the median of 3 rounds of 5 runs, in milliseconds. A ratio above 1
means the Ayu compiler's module is slower.

| benchmark | rust compiler (ms) | ayu compiler (ms) | ratio | module bytes (rust / ayu) |
| --- | ---: | ---: | ---: | ---: |
| `arrays` | 23.7 | 24.5 | 1.03 | 3611 / 3558 |
| `collatz` | 136.3 | 136.4 | 1.00 | 899 / 820 |
| `csvcheck` | 31.6 | 31.2 | 0.99 | 11319 / 11061 |
| `fib` | 157.4 | 156.3 | 0.99 | 684 / 610 |
| `lists` | 43.7 | 44.7 | 1.02 | 5388 / 5333 |
| `maps` | 24.4 | 22.6 | 0.93 | 7278 / 7290 |
| `results` | 24.8 | 24.7 | 1.00 | 3750 / 3496 |
| `routes` | 33.1 | 32.5 | 0.98 | 118136 / 110885 |
| `sha256` | 32.7 | 33.8 | 1.03 | 13677 / 13386 |
| `sieve` | 22.0 | 21.5 | 0.98 | 3254 / 3124 |
| `strings` | 19.7 | 20.2 | 1.03 | 7400 / 7279 |
| `topk` | 43.0 | 43.1 | 1.00 | 5674 / 5583 |
| `trees` | 92.5 | 91.6 | 0.99 | 2835 / 2856 |
| `words` | 19.7 | 20.2 | 1.03 | 17001 / 17093 |

The geometric mean of the ratios is 1.00. Before the regions (#1494), `trees` was 1.19: a
loop's round that makes a tree and lets it go gave its memory back object by object with the
Ayu compiler's module, and at once with the Rust compiler's. What is left, up to 3% either way,
is within what one measurement to the next differs by here.
