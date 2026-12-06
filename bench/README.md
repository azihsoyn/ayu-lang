# Benchmarks

Each program in [programs/](programs) stresses one thing, and [src/native.rs](src/native.rs)
has the same algorithm in idiomatic Rust. The runner compiles each program, runs both, and
fails if they do not return the same number:

```sh
cargo run --release -p ayu-bench                # all of them
cargo run --release -p ayu-bench -- maps words  # some of them
cargo run --release -p ayu-bench -- --runs 9    # the median of 9 runs each (default 5)
cargo run --release -p ayu-bench -- --json      # for tools
cargo run --release -p ayu-bench -- --trace     # built with trace points, as `ayu build` does
cargo test -p ayu-bench                         # the programs agree with their Rust versions
```

## What is measured

| column | |
| --- | --- |
| `compile` | Ayu source to a Wasm module: lexer to codegen |
| `wasmtime` | [Wasmtime](https://wasmtime.dev) compiling that module to machine code (Cranelift) |
| `ayu run` | the median time of the program's `main` in Wasmtime |
| `rust` | the median time of the same algorithm, compiled into the runner |
| `ratio` | `ayu run` over `rust` |

So the ratio compares code that Cranelift compiled from Ayu's Wasm, with Ayu's own
reference counting and allocator inside the module, against code that LLVM compiled from
Rust.

## Results

On an arm64 laptop (`--runs 15`):

```
benchmark     compile   wasmtime    ayu run       rust    ratio
fib            2.2 ms     1.0 ms   125.0 ms    56.0 ms     2.2x
collatz        2.0 ms     0.8 ms   165.3 ms    96.2 ms     1.7x
lists          2.0 ms     1.4 ms    76.7 ms     1.1 ms    67.8x
sieve          2.0 ms     0.8 ms    12.2 ms     4.3 ms     2.8x
trees          1.8 ms     0.8 ms    85.1 ms   238.1 ms     0.4x
maps           5.0 ms     1.6 ms    33.3 ms     7.6 ms     4.4x
strings        2.0 ms     1.3 ms    12.7 ms     8.9 ms     1.4x
words          2.3 ms     2.1 ms    18.4 ms     8.3 ms     2.2x
results        2.1 ms     1.2 ms    15.1 ms     1.2 ms    12.4x
```

| program | what it does | what the number says |
| --- | --- | --- |
| `fib` | function calls and `Int` arithmetic | nothing here allocates: the difference is the code Cranelift makes for calls |
| `collatz` | a tight `while` loop | plain loops are within 2x |
| `lists` | `map`, `filter`, `fold`, `reverse` on linked lists | the Rust version is two `Vec`s and iterators; a list is a cell per element, and `map` and `filter` build a new one |
| `sieve` | an `Array` updated in place two million times | `at` and `set` check the index inline, and an array that is not shared is changed without a call |
| `trees` | builds and walks complete binary trees | faster than Rust: freed cells go on a free list for their size and are reused, against a general-purpose `malloc`, and a leaf is a static object |
| `maps` | inserts and lookups in a `Map[Int, Int]` | a persistent balanced tree against `BTreeMap`; a map that is not shared is updated in place, and a lookup counts no reference |
| `strings` | interpolation, concatenation, `split`, `len` | |
| `words` | words built, joined, split again and counted in a `Map` with `String` keys | text and a map together, as a program that reads input does |
| `results` | `?` through three layers of functions that return a `Result`, an `Err` once in a thousand | each `Ok` is a cell on the heap where Rust returns it in registers; the `Ok` path of `?` is the same code with error provenance as without (SPEC §5) |

Trace points cost even when they are off (`fib` takes 180 ms with them), so `ayu run`
leaves them out unless it traces; `ayu build` keeps them, and `--trace` measures that.

## Other languages

[other/](other) has the same programs in Go ([other/go](other/go)) and MoonBit
([other/moonbit](other/moonbit)), each written the way that language is usually written,
and a script that runs them all and checks that every one returns Ayu's number:

```sh
python3 bench/other/compare.py              # needs `go` and `moon`; one that is missing is left out
python3 bench/other/compare.py --runs 15 maps words
```

Neither is part of `ayu-bench` or of CI, so building Ayu needs neither toolchain. On the
same laptop (`--runs 15`, Go 1.26, moon 0.1.20260629):

| benchmark | ayu | rust | go | moonbit wasm-gc | moonbit native |
| --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | 125.0 ms | 55.9 ms | 82.9 ms | 97.2 ms | 56.3 ms |
| `collatz` | 163.6 ms | 95.3 ms | 145.3 ms | 146.7 ms | 96.1 ms |
| `lists` | 76.5 ms | 1.1 ms | 4.9 ms | 8.9 ms | 2.7 ms |
| `sieve` | 12.2 ms | 4.3 ms | 3.6 ms | 7.7 ms | 3.8 ms |
| `trees` | 87.6 ms | 248.9 ms | 125.9 ms | 75.5 ms | 91.8 ms |
| `maps` | 33.6 ms | 8.2 ms | 3.0 ms | 4.9 ms | 5.2 ms |
| `strings` | 14.6 ms | 8.8 ms | 8.5 ms | 9.7 ms | 11.3 ms |
| `words` | 18.5 ms | 8.4 ms | 3.4 ms | 6.1 ms | 5.4 ms |
| `results` | 15.0 ms | 1.2 ms | 3.5 ms | 9.7 ms | 1.1 ms |

- Every time is the median of the program's own runs, so starting a process or a virtual
  machine is not in it.
- `moonbit wasm-gc` is the nearest to Ayu: a Wasm module too, but one that uses Wasm's
  garbage collector, run by `moon run` (V8) where Ayu's is run by Wasmtime. `moonbit
  native` is MoonBit's C backend.
- `lists` is an array in the other languages, as in Rust. `maps` and `words` use each
  language's built-in map, a hash table in Go and MoonBit, where Ayu's `Map` and Rust's
  `BTreeMap` keep their keys in order.
- `results` is `(value, error)` in Go and a function that `raise`s in MoonBit.

## Tasks and channels

[concurrent/tasks.ayu](concurrent/tasks.ayu) has four workloads on `spawn` and channels,
and [concurrent/go](concurrent/go) the same with goroutines:

```sh
python3 bench/concurrent/compare.py   # needs `go`; without it, Ayu alone
```

On the same laptop (medians of 5, each timed by the program itself; Go 1.26):

| workload | | ayu run | go |
| --- | --- | ---: | ---: |
| `pingpong` | 100 pairs of tasks, 1,000 round trips each over unbuffered channels | 931.7 ms | 3.0 ms |
| `spawn` | start and join 10,000 tasks | 232.9 ms | 3.3 ms |
| `pipeline` | 200,000 numbers through a channel of 64 to 4 workers | 222.8 ms | 9.3 ms |
| `parallel` | `fib(35)` in 8 tasks | 47.7 ms | 22.5 ms |

`ayu run` is Wasmtime, where a task is a thread of the operating system: starting and
joining one takes about 23 µs here, and a send that has to wait goes through the kernel
to wake the other thread. A goroutine is scheduled by Go's runtime, inside the program.
The first three rows measure that. `parallel` only computes: it is 2.1 times Go's, where
`fib` alone is 1.5 times, and a program with threads is compiled with a check at each
call and loop that lets the runner stop them.

Ayu leaves scheduling to the host (SPEC §8), so the first three rows are the host's: one
that runs guest threads as fibers would change them without a change to the module.

## Comparing two versions of the compiler

A change to the compiler is measured against the compiler before it, not only against
Rust: build `ayu-bench` from both, run them in turn several times, and compare the best
median of each. Times on a laptop move by a few percent between runs, so a difference
that small on a program whose Wasm did not change is noise (`ayu build prog.ayu -o
prog.wasm` from both and `cmp` tells).

To see where a program spends its time, `ayu run prog.ayu --perf-map` writes the map a
sampling profiler needs to name the functions of the module, the runtime's helpers
(`ayu.alloc`, `ayu.drop[T]`, ...) included.
