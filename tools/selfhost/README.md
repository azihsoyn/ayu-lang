# The Ayu compiler's modules next to the Rust compiler's

`ayu build --selfhost` builds a module with the compiler written in Ayu (`selfhost/`, SPEC §14
step 15) in place of the Rust one. The Rust compiler stays the one `ayu` runs by default until
the Ayu compiler's modules are as fast. `compare.py` says how far they are:

    cargo build --release
    python3 -I tools/selfhost/compare.py [--rounds 3] [--runs 5] [name...]

It builds each of [bench/programs](../../bench/programs) with both compilers, checks that the
two runs give the same, and times them, and it times the builds too (`--builds`, with Wasmtime's
cache on, as `ayu` uses it). The two builds are timed one after the other in each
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

### How long a build takes

The same day, with the code of #1510, under a heavier load (about 14, from work outside this
repository): the run times above came out as before (geometric mean 0.99), and these are the
builds, the median of 3 each after one not timed, in milliseconds.

| benchmark | `ayu build` (ms) | `ayu build --selfhost` (ms) | ratio |
| --- | ---: | ---: | ---: |
| `arrays` | 37 | 105 | 2.8 |
| `collatz` | 37 | 97 | 2.6 |
| `csvcheck` | 35 | 108 | 3.1 |
| `fib` | 38 | 104 | 2.7 |
| `lists` | 41 | 105 | 2.6 |
| `maps` | 42 | 107 | 2.5 |
| `results` | 38 | 101 | 2.6 |
| `routes` | 92 | 263 | 2.9 |
| `sha256` | 44 | 113 | 2.6 |
| `sieve` | 38 | 107 | 2.9 |
| `strings` | 40 | 108 | 2.7 |
| `topk` | 36 | 108 | 3.0 |
| `trees` | 40 | 107 | 2.7 |
| `words` | 44 | 111 | 2.5 |

The geometric mean of the ratios is 2.7. A larger program, the Ayu compiler itself
(`selfhost/codegen`), took about 1.0 s to build with the Rust compiler and 2.1 s with the Ayu
one; `examples/counter.ayu`, 0.14 s and 0.34 s. About 60 ms of each build with the Ayu
compiler is the same whatever the program (starting the compiler's module); the rest is
about twice the Rust compiler's.
