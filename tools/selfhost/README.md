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

On an arm64 laptop on 2026-12-24, with the code of #1491: the median of 3 rounds of 5 runs, in
milliseconds. A ratio above 1 means the Ayu compiler's module is slower.

| benchmark | rust compiler (ms) | ayu compiler (ms) | ratio | module bytes (rust / ayu) |
| --- | ---: | ---: | ---: | ---: |
| `arrays` | 26.0 | 23.6 | 0.91 | 3611 / 3558 |
| `collatz` | 143.4 | 142.7 | 1.00 | 899 / 820 |
| `csvcheck` | 33.9 | 32.0 | 0.94 | 11319 / 11061 |
| `fib` | 163.9 | 162.6 | 0.99 | 684 / 610 |
| `lists` | 44.6 | 47.6 | 1.07 | 5388 / 4681 |
| `maps` | 24.3 | 23.6 | 0.97 | 7278 / 7290 |
| `results` | 27.1 | 26.7 | 0.99 | 3750 / 3496 |
| `routes` | 36.2 | 34.4 | 0.95 | 118136 / 110885 |
| `sha256` | 36.9 | 37.7 | 1.02 | 13677 / 13386 |
| `sieve` | 17.6 | 17.8 | 1.01 | 3254 / 3124 |
| `strings` | 17.3 | 18.0 | 1.04 | 7400 / 7279 |
| `topk` | 38.8 | 40.0 | 1.03 | 5674 / 5583 |
| `trees` | 91.3 | 109.0 | 1.19 | 2835 / 1883 |
| `words` | 18.2 | 17.6 | 0.97 | 17001 / 17093 |

The geometric mean of the ratios is 1.00. `trees` is behind because the Ayu compiler does not
put in regions yet (`src/region.rs`): a loop's round that makes a tree and lets it go gives its
memory back at once with the Rust compiler's module, and object by object with the Ayu one's.
