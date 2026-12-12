# The Computer Language Benchmarks Game

Ayu's programs for the problems of [The Computer Language Benchmarks
Game](https://benchmarksgame-team.pages.debian.net/benchmarksgame/), measured against
that site's own programs in Rust, Go and C. Unlike the programs of `bench/`, these
problems and their rules were chosen by others, for every language. So they test the
claim of being in the class of Go and Rust (SPEC §1), and of being the fastest on Wasm.
That is the second part of the milestone in [../ROADMAP.md](../ROADMAP.md).

```sh
cargo build --release
python3 bench/game/run.py                 # every problem Ayu has a program for
python3 bench/game/run.py --runs 5 nbody  # one, more times
python3 bench/game/run.py --small         # at the size the output is checked at
```

`fetch.sh` gets the Benchmarks Game's programs into `bench/game/target/src`. It takes them
at a fixed commit and checks their archive's SHA-256. They are under the BSD 3-clause
license, and none of them is kept in this repository.

## How it is measured

- **The same problem, the same size, the same output.** Each program runs at the
  size the Benchmarks Game measures. For n-body that is 50,000,000 steps. Before it is
  timed, it is run at the size the site checks output at, and it must print exactly that
  output. A program that prints anything else is left out, and the list at the end says
  so.
- **Every program of theirs that builds here.** Rust is built with
  `rustc -C opt-level=3 -C codegen-units=1 -C target-cpu=native`, as on its pages, with
  this machine's CPU in place of `ivybridge`. A Rust program that uses crates (`rayon`,
  `typed_arena`, ...) is built with cargo, against the newest version of the major
  version it was written for. The site builds against crates it keeps and does not say
  which versions. Go is built with `go build`, and C with `cc -O3 -march=native`. The
  Rust and Go ones are also built for Wasm (`wasm32-wasip1`, `GOOS=wasip1`) and run by
  `wasmtime`, the engine Ayu runs on.
- **What is left out.** Some programs do not build here. Those that use x86's SIMD
  instructions cannot build on an arm64 machine, and C needs OpenMP or APR, which Apple's
  compiler does not have. Most Rust and Go programs that use threads do not run on Wasm.
- **Four cores.** The Benchmarks Game measures on a machine of 4 cores, and many of its
  programs start exactly 4 threads. Every program here is given 4 (`--cores`):
  - greent, which runs Ayu's tasks, gets `AYU_WORKERS=4`.
  - Go gets `GOMAXPROCS=4`, and Rust's rayon `RAYON_NUM_THREADS=4`. A program that
    sets its own number, such as fannkuchredux.go-2, takes what it sets.
  - macOS cannot keep a process to some of the cores, so a program that starts more
    threads still runs them all.

  For this reason the CPU time is in the table, next to the time.
- **Ayu's programs.** Each is the problem's algorithm, written plainly. Where the site's
  fastest programs share the work among the cores, Ayu's do it with `spawn`. Each file says
  where its algorithm comes from.

## Results

Measured on 2026-12-12 on an arm64 laptop (Apple M-series, 18 cores), with 4 cores
given, 3 runs each, the median. The versions were Rust 1.100.1, Go 1.26.1, Apple clang and
Wasmtime as `ayu` has it. Each cell is the fastest program of that kind that printed the
right output. Its name is the Benchmarks Game's (`rust-2` is `nbody.rust-2.rust`), and
its CPU time is in brackets when it used more than one core:

| problem | ayu | rust | go | c | rust on wasm | go on wasm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| n-body | 1.94 s | 1.12 s `rust-2` | 1.39 s `go-3` | 1.54 s `gcc-6` | 1.19 s `rust-3` | 1.69 s `go-8` |
| spectral-norm | 0.42 s (1.51) | 0.09 s `rust-5` (0.30) | 0.07 s `go-2` (0.80) | 0.60 s `gcc-3` | 0.43 s `rust-7` | 1.01 s `go-2` |
| fannkuch-redux | 4.86 s (19.4) | 3.56 s `rust-5` (13.8) | 0.86 s `go-2` (14.6) | 5.11 s `gcc-2` (20.0) | 12.84 s `rust-4` | 26.15 s `go-3` |
| fasta | 0.99 s | 1.32 s `rust-3` | 1.06 s `go-2` (2.10) | 0.71 s `gcc-3` | 1.47 s `rust-3` | 2.68 s `go-1` |
| binary-trees | 10.4 s (33.4) | 0.36 s `rust-1` (2.3) | 3.22 s `go-3` (12.3) | 1.23 s `gcc-5` (7.9) | 1.96 s `rust-3` | 38.0 s `go-2` |

What the rows say:

- **n-body**, one thread in every language: 1.7x the fastest Rust, 1.4x Go. The fastest
  Rust programs know there are 5 bodies, and LLVM unrolls their loops and keeps the
  bodies in registers. On the same Wasmtime, `rust-3` is 1.6x faster than Ayu. Ayu
  writing its loop in their order (the pairs' distances first, then their magnitudes,
  then the speeds) was slower: 3.4 s.
- **spectral-norm**: 4.7x the fastest Rust, which LLVM vectorizes, two `f64` an
  instruction: it used 0.30 s of CPU where Ayu used 1.51. `go-2` sets its own number of
  threads and used 11 cores. On Wasm, where threads are not, Ayu is level with the
  fastest Rust there and 2.4x faster than Go.
- **fannkuch-redux**: 1.4x the fastest Rust, and faster than the C (`gcc-2`) and Rust
  (`rust-2`) that start 4 threads. `go-2` sets its own number of threads (256) and used
  all 18 cores; the Go programs that keep to 4 (`go-1`, `go-3`) are 1.4x faster than Ayu.
  On Wasm, Ayu is 2.6x faster than Rust and 5.4x faster than Go.
- **binary-trees**: 29x the fastest Rust, 3.2x Go, and 3.7x faster than Go on Wasm. The
  fastest Rust programs allocate their trees in an arena (`typed_arena`), which the rules
  allow, where Ayu frees every node as its count reaches 0. Ayu took 33.5 s (124.8 s of
  CPU) before its tasks' caches of freed objects grew with their work: with batches of
  32 objects between tasks, a node lay in the same cache line as another thread's, and 4
  cores took more CPU than one for the same work. It still takes 1.7 times the CPU of
  one worker (18.6 s) on 4. This row was measured later than the others, on a busier
  machine.

- **fasta**: 1.4x the fastest C, and faster than every Rust program (1.3x `rust-3`) and
  than Go's (`go-2` prints on one thread what another makes). Ayu picks a letter as
  `gcc-3` does, from a table of one for each number the generator gives, with the
  table made from integer limits as `rust-3` has them. Written as the plain Go program
  (`go-1`) is, with a search of `Float` weights for each letter, it took 2.77 s, 1.14x
  that program natively and level with it on Wasm; with `rust-3`'s integer limits and
  no table, 2.06 s. The time left goes on each letter's checked store into `Bytes`
  and the generator's multiply and remainder (by a constant, which Cranelift turns
  into a multiplication).

The other problems (k-nucleotide, reverse-complement, mandelbrot, pidigits,
regex-redux) are not ported yet *(planned)*. pidigits needs big integers, regex-redux
regular expressions, and mandelbrot writes a bitmap to standard output.
