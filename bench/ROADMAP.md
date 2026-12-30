# Performance roadmap

What is planned for Ayu's speed, and what is decided about it. SPEC §1's second aim is
speed in the class of Go and Rust. The milestone below makes that concrete. Nothing on
this page is built yet unless it says so.

## The milestone

Three parts:

- **The programs of `bench/` within about 1.5x of Rust.** These are the programs that
  `cargo run --release -p ayu-bench` runs, measured against the same algorithm in Rust.
- **Benchmarks that others wrote** *(planned)*: see below. `bench/`'s programs were
  written alongside Ayu, so they cannot carry a claim of being fast on their own.
- **A check in CI that a change makes nothing slower** *(planned)*: see below.

Where the rows stand (Rust with mimalloc, link-time optimization and one codegen unit, as
[NOTES.md](NOTES.md) says, which is faster than what earlier tables here compared with):

<!-- bench programs entrants=ayu,rust form=ratio -->

| benchmark | ayu | rust | next to rust |
| --- | ---: | ---: | --- |
| `arrays` | 3.7 ms | 4.5 ms | 1.2x faster |
| `lists` | 14.1 ms | 15.5 ms | 1.1x faster |
| `csvcheck` | 10.2 ms | 10.5 ms | 1.0x faster |
| `trees` | 61.7 ms | 62.8 ms | 1.0x faster |
| `strings` | 2.5 ms | 2.4 ms | 1.0x slower |
| `sieve` | 3.5 ms | 2.9 ms | 1.2x slower |
| `topk` | 16.0 ms | 12.6 ms | 1.3x slower |
| `collatz` | 117.3 ms | 91.3 ms | 1.3x slower |
| `results` | 1.5 ms | 1.2 ms | 1.3x slower |
| `words` | 2.8 ms | 2.1 ms | 1.3x slower |
| `maps` | 4.1 ms | 2.9 ms | 1.4x slower |
| `routes` | 4.7 ms | 3.3 ms | 1.4x slower |
| `sha256` | 14.5 ms | 9.6 ms | 1.5x slower |
| `fib` | 82.8 ms | 53.4 ms | 1.5x slower |

Measured on 2026-12-31 at `a6f26b1a`: the median of 3 rounds of 15 runs ([2026-12-31-programs-a6f26b1a.json](results/2026-12-31-programs-a6f26b1a.json)).

<!-- /bench -->

The rows that are or were above 1.5x, and what is known of why:

- **`fib`**: the calls themselves. The same compiler gives the same module as on
  2026-12-29, when it was 1.4x: the row moves with the day's measurement. What is left
  is the machine code Cranelift makes of a call and a return, next to LLVM's.
- **`lists`** is now faster than Rust's (it was 2.1x). Ayu's `map` and
  `filter` make one pass since #1284, as Rust's version does; cells are smaller since
  #1351, and a list that does not leave its function is freed at once (#1422).
- **`sieve`** is at 1.2x since #1652 (it was 1.4x to 1.6x): `if c { n = n + 1 }`, the
  count of the primes found, adds what the condition is worth, without a branch that
  was often taken the wrong way.
- **`collatz` and `results`** are below 1.5x since 2026-12-22. `collatz` went from 1.6x
  to 1.3x when greent's Cranelift tested a bit with one `tst` again and checked an
  add's overflow with the add (#1391). `results` went from 2.0x to 1.3x when a 64-bit
  constant came to be made once before a loop, not at each use inside it (#1397).
  What is left in both is the machine code Cranelift makes next to LLVM's: it keeps a
  multiply where LLVM finds one shift and add, and cannot see that `digit`'s
  `0 <= d <= 9` always holds there.
- **`sha256`**: not the bounds checks. Tried on 2026-12-12: with the round constants and
  the state as array literals, and one call of `absorb`, the range analysis follows
  their lengths and 25 of `absorb`'s 29 checks go. The time is the same (15.6 ms against
  15.5 ms, alternated), since a check that never fails is predicted and is not on the
  path the rounds wait on. So following lengths through results was not built. The
  round loop's Wasm is what Rust's is, with words in `Int` cut by a mask where Rust
  has `u32`. What is left is in the machine code Cranelift makes of it.
- **`routes`**: splitting the path, the request remade for each route tried, and the
  allocation and freeing of parameters. These come from how `std/http` uses one
  request. A radix tree like httprouter's was tried and gained nothing: the byte
  loops it needs, written in Ayu, cost what `split` and `Map` save.

## Benchmarks that others wrote *(planned)*

Added on 2026-12-12. A claim of speed needs programs Ayu's authors did not choose, with
rules for writing them and versions in many languages. In order:

1. **[The Computer Language Benchmarks Game](https://benchmarksgame-team.pages.debian.net/benchmarksgame/)**:
   n-body, spectral-norm, fannkuch-redux, mandelbrot, binary-trees, fasta,
   k-nucleotide, reverse-complement, pidigits and regex-redux. It is the comparison
   between languages that is best known, and its programs in Rust, Go, C and others
   can be built to Wasm and run on the same Wasmtime. That makes it a test of both
   claims: next to native code, and the fastest on Wasm. Its fastest programs use
   SIMD, threads and tuning by hand. So every row says what it is compared with: the
   fastest program in each language, or a plain one.
2. **[Are We Fast Yet](https://github.com/smarr/are-we-fast-yet)** (Marr et al., 2016):
   14 programs (Richards, DeltaBlue, Havlak, CD, Json, NBody, Queens, ...) made for
   comparing languages fairly. It has rules: one algorithm, written with what every
   language has. Its programs are object oriented, and Ayu would write them with
   structs and traits.
3. **[plb2](https://github.com/attractivechaos/plb2)**: nqueen, matmul, sudoku and
   bedcov, with results for more than 20 languages.
4. **PolyBench/C**: loops over matrices, which studies of Wasm's speed use.

n-body, spectral-norm, fannkuch-redux, binary-trees and fasta are in
[game/](game/README.md), with what they showed. binary-trees was 93x the fastest Rust
on 4 cores, because Ayu's tasks passed freed objects to each other in batches of 32.
Batches that grow with a task's work, up to 64 KB of each size, took it from 33.5 s to
10.4 s (29x). Each busy task holds that much more memory. A cache for each worker
(each OS thread) rather than each task would not grow with the number of tasks *(planned)*.
4 workers still take 1.7 times the CPU of one.

A program that needs what Ayu does not have yet (floating-point functions, standard
input, big integers for pidigits, regular expressions for regex-redux) says so, and
waits for it. What is ported goes into `bench/`, next to the Rust and Go it is
measured against.

## Applications

The benchmarks above time computation. An application spends its time reading
requests, routing, and reading and writing JSON, so [server/](server/README.md) puts
one JSON API server, in Ayu, Go and Rust, under load. It first showed that a request
cost Ayu 2.4 times what it costs Go, whatever the handler does. That is down to about
1.1 times (2026-12-14), and on JSON Ayu is ahead of Go. Its memory was 91 MB against
Go's 22, and is 28 MB against 23 since tasks give back what they keep for being busy
before they wait. A change for speed is measured there too, so that a gain
in a loop is not a loss for a server.

## A check in CI that nothing got slower *(planned)*

This was put off on 2026-12-11 as a larger piece of work. What was discussed:

- **Count instructions, not time.** CI's machines are shared, and a time measured on
  them moves by 5 to 10%. wasmtime's fuel counts the Wasm instructions a run executes,
  the same count every time. `ayu-bench` would get a mode that reports it. Each pull
  request would be compared with `main`, and the check would fail above a threshold,
  for example 2% more. The size of each module would be compared as well.
- **What it cannot see.** A count of instructions is not time. Caches, branch
  prediction and the machine instructions Cranelift chooses do not show in it. When
  wasmtime is upgraded, every count moves, and the baseline is taken again.
- **What it adds to.** The pull requests for speed pin the code they make with tests
  that need no timing, as LLVM's FileCheck and Rust's codegen tests do. Examples: no
  bounds check in this loop (`tests/array_lengths.rs`), no drop in this function
  (`tests/borrowed_paths.rs`), no `i64.mul` for `3 * n` (`tests/small_multiplies.rs`),
  memory that does not grow with the rounds. A change that undoes one of them fails
  in CI already.
- **How others keep their speed**, for reference:
  - Rust's rustc-perf measures instruction counts for every merge on a dedicated
    machine, and its regressions are triaged weekly.
  - Go's changes show `benchstat` comparisons in review, and perf.golang.org records
    them.
  - V8 and CPython keep dashboards of continuous runs on fixed hardware, and bisect
    what regresses.
