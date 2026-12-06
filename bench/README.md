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

On an arm64 laptop (`--runs 9`):

```
benchmark     compile   wasmtime    ayu run       rust    ratio
fib            4.1 ms     3.7 ms   125.1 ms    56.3 ms     2.2x
collatz        2.1 ms     0.6 ms   166.4 ms    96.0 ms     1.7x
lists          2.1 ms     1.3 ms    78.9 ms     1.1 ms    69.6x
sieve          1.8 ms     0.8 ms    12.4 ms     4.3 ms     2.9x
trees          1.8 ms     0.8 ms   106.7 ms   240.5 ms     0.4x
maps           6.8 ms     1.8 ms    38.0 ms     7.8 ms     4.9x
strings        1.9 ms     1.3 ms    13.8 ms     9.1 ms     1.5x
words          2.4 ms     2.0 ms    26.5 ms     8.3 ms     3.2x
```

| program | what it does | what the number says |
| --- | --- | --- |
| `fib` | function calls and `Int` arithmetic | nothing here allocates: the difference is the code Cranelift makes for calls |
| `collatz` | a tight `while` loop | plain loops are within 2x |
| `lists` | `map`, `filter`, `fold`, `reverse` on linked lists | the Rust version is two `Vec`s and iterators; a list is a cell per element, and `map` and `filter` build a new one |
| `sieve` | an `Array` updated in place two million times | `at` and `set` check the index inline, and an array that is not shared is changed without a call |
| `trees` | builds and walks complete binary trees | faster than Rust: freed cells go on a free list for their size and are reused, against a general-purpose `malloc`, and a leaf is a static object |
| `maps` | inserts and lookups in a `Map[Int, Int]` | a persistent balanced tree against `BTreeMap`; a map that is not shared is updated in place |
| `strings` | interpolation, concatenation, `split`, `len` | |
| `words` | words built, joined, split again and counted in a `Map` with `String` keys | text and a map together, as a program that reads input does |

Trace points cost even when they are off (`fib` takes 182 ms with them), so `ayu run`
leaves them out unless it traces; `ayu build` keeps them, and `--trace` measures that.

## Comparing two versions of the compiler

A change to the compiler is measured against the compiler before it, not only against
Rust: build `ayu-bench` from both, run them in turn several times, and compare the best
median of each. Times on a laptop move by a few percent between runs, so a difference
that small on a program whose Wasm did not change is noise (`ayu build prog.ayu -o
prog.wasm` from both and `cmp` tells).

To see where a program spends its time, `ayu run prog.ayu --perf-map` writes the map a
sampling profiler needs to name the functions of the module, the runtime's helpers
(`ayu.alloc`, `ayu.drop[T]`, ...) included.
