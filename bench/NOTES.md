# Notes on the benchmarks

[README.md](README.md) has the results. This page says how they are measured, what each
program does, and why it stands where it does. The tables of results there are what the
scripts print (their one form is in [tables.py](tables.py)); this page keeps none of them.

## Running the programs

Each program in [programs/](programs) stresses one thing, and [src/native.rs](src/native.rs)
has the same algorithm in idiomatic Rust. The runner compiles each program, runs both, and
fails if they do not return the same number:

```sh
cargo run --release -p ayu-bench                # all of them
cargo run --release -p ayu-bench -- maps words  # some of them
cargo run --release -p ayu-bench -- --runs 9    # the median of 9 runs each (default 5)
cargo run --release -p ayu-bench -- --json      # for tools
cargo run --release -p ayu-bench -- --trace     # built with trace points, as `ayu build` does
cargo run --release -p ayu-bench -- --compare DIR  # against modules saved with --save DIR
cargo test -p ayu-bench                         # the programs agree with their Rust versions
bench/data/fetch.sh                             # the JSON files of the json_value benchmarks
```

## What is measured

The tables of README.md are the median of rounds of `--runs 15` on an arm64 laptop with 18
cores, with no other builds or tests of ours running (2026-12-20): three rounds of the
programs, six of JSON and seven of the tasks. The versions were Go 1.27.5, Node 26.15.1,
MoonBit 0.1.20261207, Rust 1.100.1, serde_json 1.0.157, simd-json 0.19.0, mimalloc
0.1.52, and the `wasmtime` command 51.0.2. A round runs one language after the other, so a busy moment
falls on one of them; the rounds are there for that.

The runner prints these columns:

| column | |
| --- | --- |
| `compile` | Ayu source to a Wasm module: lexer to codegen |
| `wasmtime` | [Wasmtime](https://wasmtime.dev) compiling that module to machine code (Cranelift) |
| `ayu run` | the median time of the program's `main` in Wasmtime |
| `rust` | the median time of the same algorithm, compiled into the runner |
| `ayu next to rust` | how many times longer (`slower`, red on a terminal) or shorter (`faster`, green) `ayu run` is than `rust` |

So the last column compares code that Cranelift compiled from Ayu's Wasm, with Ayu's own
reference counting and allocator inside the module, against code that LLVM compiled from
Rust.

The Wasmtime is the one that greent is built on (SPEC §8.4), at the commit that `Cargo.toml`
names, which is the one `ayu` uses. A sequential program does not run on greent:
its `main` is called in one instance, on one thread. Measured against Wasmtime 51 in
turn (at greent's `c4d34d2`), the programs were within 4%, except `strings`, about 9%
slower.

## The programs

| program | what it does | what the number says |
| --- | --- | --- |
| `fib` | function calls and `Int` arithmetic | nothing here allocates: the difference is the code Cranelift makes for calls, and the overflow check of `+` (SPEC §4), which Rust's release build leaves out. `n - 1` and `n - 2` have none: in the `else` of `n < 2` the compiler proves they cannot overflow (when that was measured, `fib` took 186 ms with all three checks and 125 ms with none) |
| `collatz` | a tight `while` loop | plain loops are within 2x |
| `lists` | `map`, `filter`, `fold`, `reverse` on linked lists | the Rust version is a linked list too (`Option<Box<Cell>>`), mapped and filtered in its own cells, as Ayu does with a list nobody else holds; Ayu's `map` and `filter` go over the list twice (built backwards, then reversed), and each call of the function they are given is a call through a table |
| `arrays` | what `lists` does, on arrays: `push`, `map`, a `for` over the elements, `at` | the Rust version keeps its three `Vec`s too. Next to `lists`, it says what the linked list costs: the same work is several times faster on an `Array` |
| `sieve` | an `Array` updated in place two million times | `at` and `set` check the index inline, and an array that is not shared is changed without a call |
| `trees` | builds and walks complete binary trees | freed cells go on a free list for their size and are reused, against a general-purpose allocator in Rust (mimalloc), and a leaf allocates nothing in either. The overflow checks of `depth - 1` and the two `+` of `count` cost a fifth (when that was measured, 87 ms without them against 102 ms): `depth == 0` says nothing of a `depth` below it, and a count has no bound the compiler sees, so they stay; those of the loops' counters in `main` are proved away |
| `maps` | inserts and lookups in a `Map[Int, Int]` | a hash table written in Ayu against `HashMap`; a map that is not shared is updated in place, and a lookup counts no reference |
| `strings` | interpolation, concatenation, `split`, `len` | `line = line + ...` adds to the line where it is (SPEC §9), as the Rust version writes into one buffer, and the parts of `"w${n},"` go in one by one; the number is a string of its own first, where Rust writes it straight into the buffer |
| `words` | words built, joined, split again and counted in a `Map` with `String` keys | text and a map together, as a program that reads input does |
| `results` | `?` through three layers of functions that return a `Result`, an `Err` once in a thousand | a `Result` is returned as its tag and fields, with no cell (SPEC §9), as Rust returns it in registers; the three functions are expanded in place where they are called (SPEC §12.7), as Rust's compiler expands them; what is left is the divisions and the checked arithmetic. The `Ok` path of `?` is the same code with error provenance as without (SPEC §5) |
| `sha256` | `std/hash`'s SHA-256, written in Ayu, of a megabyte four times (the buffer is built first, a byte at a time) | bit operations on 32-bit words kept in the 64-bit `Int`, against the same rounds on `u32` in Rust with no instructions of the processor's own for SHA: each sum wraps and is masked back to 32 bits, a rotation is two shifts of the word doubled into both halves, and each word of the input is four reads of `Bytes` |
| `json_read` | `std/json` reading 10,000 orders (about 730 KB, the shape of [frontend/](frontend)'s orders page) into a struct that derives `Json`, 10 times | against `serde_json` into a struct that derives `Deserialize`; `other/` has it in Go (`encoding/json/v2`) and JavaScript (`JSON.parse` on Node), which makes plain objects of the text |
| `json_write` | the same orders written with `json.write`, 10 times | against `serde_json::to_string`, `json.Marshal` and `JSON.stringify` |
| `json_twitter`, `json_citm`, `json_canada`, `json_github`, `json_gsoc`, `json_marine`, `json_instruments`, `json_random`, `json_fhir`, `json_gosource`, `json_unicode` | [json_value.ayu](programs/json_value.ayu): one of the JSON files below read with `json.parse` into a `json.Value` (a tree of any JSON), 20 MB's worth of times over, each tree counted: one for each value, and the bytes of each string and key | against `serde_json::Value`, `encoding/json/v2` into `any`, and `JSON.parse`. These are the files other JSON libraries are measured with, and unlike the orders, they nest, mix numbers with fractions, and hold text that is not ASCII |

## Why some are behind

- **`maps`, `words`**: `Map` is a hash table, as Rust's `HashMap` and Go's map are
  (as a tree it took 22.1 ms and 14.5 ms). What is left is the code for a generic
  table written in Ayu, and in `words` the text around it.
- **`lists`**: a linked list in every language, a cell for each element. Ayu's `map`
  and `filter` each build their list backwards and then reverse it, two passes where
  the others make one, and takes twice Rust's time. Its cells come from pages of one
  size, so a list built after others were freed still lies together in memory (SPEC
  §9; it took 73.2 ms before, the later rounds walking cells from all over the heap).
  A list is not the sequence to reach for, though: `arrays` is the same work on Ayu's
  `Array`, several times faster.
- **`results`**: the three small functions are expanded in place, as Rust's are, and
  each goes straight to the arm of the `?` that takes its result apart (SPEC §12.7);
  what is left is the arithmetic, the divisions and the overflow checks.
- **`fib`, `parallel`, `collatz`**: the machine code is Cranelift's, from Wasm, against
  LLVM's and Go's own, and `Int` arithmetic checks for overflow.
- **`spawn`**: a task is a guest thread of the host's, with an instance of the module of
  its own; a goroutine is a few kilobytes of the program's own.

## JSON files

The `json_value` benchmarks read the files that [nativejson-benchmark](https://github.com/miloyip/nativejson-benchmark),
[serde-rs/json-benchmark](https://github.com/serde-rs/json-benchmark),
[simdjson](https://github.com/simdjson/simdjson) and
[jsonbench](https://github.com/go-json-experiment/jsonbench) measure their parsers with. They are not in
this repository, since their text is other people's: [data/fetch.sh](data/fetch.sh) fetches
each from a pinned commit and checks its SHA-256, and the runner leaves out a benchmark
whose file is not there (unless it is named).

| file | size | from | what it is |
| --- | ---: | --- | --- |
| `twitter.json` | 617 KB | nativejson-benchmark (MIT) | tweets found searching for "一", with their users: nesting, many keys, text in Chinese and Japanese, `\u` escapes |
| `citm_catalog.json` | 1.7 MB | nativejson-benchmark, from [json-parsers-benchmark](https://github.com/RichardHightower/json-parsers-benchmark) | a catalogue of events and seats, indented: objects keyed by numbers, many integers |
| `canada.json` | 2.2 MB | nativejson-benchmark, from [json_benchmark](https://github.com/mloskot/json_benchmark) | Canada's border in GeoJSON: almost all numbers with fractions |
| `github_events.json` | 64 KB | [simdjson-data](https://github.com/simdjson/simdjson-data) | events of GitHub's public API: URLs, dates, `null`s and booleans |
| `gsoc-2018.json` | 3.2 MB | simdjson-data | the projects of Google Summer of Code 2018: long texts, 85% of the file, with 15,000 escapes |
| `marine_ik.json` | 2.8 MB | simdjson-data | a 3D model with its animation: 245,000 numbers, whole ones and fractions mixed, nested 12 deep |
| `instruments.json` | 215 KB | simdjson-data | a music tracker's module: objects of many small whole numbers |
| `random.json` | 499 KB | simdjson-data | 1,000 made-up users: small objects, a fifth of the bytes not ASCII |
| `synthea_fhir.json` | 1.9 MB | [jsonbench](https://github.com/go-json-experiment/jsonbench) (BSD 3-Clause) | a made-up patient's record in FHIR, from Synthea: small objects, nested and indented |
| `golang_source.json` | 1.9 MB | jsonbench | the tree of Go's source with numbers for each file, nested 32 deep: 64,000 numbers, many of them small fractions of 16 and 17 digits |
| `string_unicode.json` | 18 KB | jsonbench | 60 texts, each in another script: almost nothing is ASCII |

The last three were added on 2026-12-20 to see whether `std/json` had been tuned too
closely to the others. It was first timed on them as it was. One thing was then found with
`golang_source.json` and changed: small fractions were read twice.

simd-json ([other/simdjson](other/simdjson)) is a port of
[simdjson](https://github.com/simdjson/simdjson), which finds the structure of the text
with SIMD before it reads it.

The JSON programs are measured with the standard packages' proofs (`ayu.proofs`, SPEC
§13.10) up to date. While they are stale, the checks they prove away stay in, and
`std/json` is slower.

## Routing

`routes` is `std/http`'s `http.routes()` (SPEC §13.6) on the 203 routes of the GitHub API
that Go's routers are compared on
([go-http-routing-benchmark](https://github.com/julienschmidt/go-http-routing-benchmark)):
the routes are built once, and each is asked for 200 times, 40,600 requests.

- Both versions split the path, walk the tree, name the path's parts, build a request,
  call the handler and take its response.
- The Rust version is the same tree over the same routes, with the parts as slices of the
  path. Ayu's parts are strings of their own: when a request took
  240 ns (9.9 ms for them all), splitting the path was about 50 of them, and walking the
  tree, naming the parts and building the request the handler is given about 190. (Measured by builds of the program that only split the path, or call
  the handler without routing, each as an executable, `ayu build --exe --release`.)
- `req.route(patterns)`, which tries each pattern in turn, takes about 13,000 ns a
  request on these routes.

## Tracing turned off by the program

A program can turn its tracing off and on while it runs (`set_tracing`, SPEC §12.7). Off,
each trace point stays in and armed, and reads a word of memory and branches past the call
to the host. A loop of calls of `fn tiny(n: Int) -> Int = n + 1`, each call one span, in
nanoseconds per call (the best of 5 rounds of 20 million calls, 200,000 when spans are
kept; release builds on an arm64 laptop, the mean of three runs, which agreed within
0.1 ns, and within 2 ns when spans are kept):

| how it runs | ns per call |
| --- | --- |
| no trace points (`ayu run`, not tracing) | 0.70 |
| trace points, the host not tracing (`ayu build --exe`, no OTLP endpoint) | 1.70 |
| trace points, the host tracing, the program turned it off | 1.75 |
| trace points, spans kept (`ayu run --trace`) | 42.8 |

Before the switch existed, the second row was 1.73 and the last 41.7 (on the same machine,
in turn): turned off costs a load and a branch more than a host that does not trace
(0.05 ns a call). A kept span costs about 1 ns more (two atomic loads in the host), within
the 2 ns its runs spread over.

Trace points cost even when they are off (`fib` takes 180 ms with them), so `ayu run`
leaves them out unless it traces; `ayu build` keeps them, and `--trace` measures that.

## Other languages

[other/](other) has the same programs in Go ([other/go](other/go)) and MoonBit
([other/moonbit](other/moonbit)), the json ones in JavaScript too ([other/node](other/node), run by
Node: they are what V8's `JSON.parse` and `JSON.stringify` are measured by) and in Rust with
simd-json ([other/simdjson](other/simdjson)), and a script that runs them all and checks that every one returns Ayu's number:

```sh
python3 bench/other/compare.py              # uses `go`, `moon`, `node` and `wasmtime`; one that is missing is left out
python3 bench/other/compare.py --runs 15 maps words
```

Neither is part of `ayu-bench` or of CI, so building Ayu needs neither toolchain.

- The point is to compare, so each version, the Rust one too, is written to be fast in
  its language with what its standard library has: buffers given their size, numbers
  written straight into the text being built, no list made only to be counted. A faster
  way to write one of them is a welcome change.
- The JSON programs follow [serde-rs/json-benchmark](https://github.com/serde-rs/json-benchmark),
  by serde_json's author, in two things. Every Rust version allocates with a general
  allocator made to be fast (there jemalloc, here mimalloc), not with the system's, which
  simd-json's readme advises too. And the copy of the text that simd-json needs, since it
  writes into what it reads, is not in its time.
- The programs are the plain use of each library or language, as
  [kostya/benchmarks](https://github.com/kostya/benchmarks) asks: what its documentation
  shows, with the usual data structures. `std/json` itself is tuned by hand, as
  simd-json is, and it was tuned on the files measured here but the last three.
- The script builds Rust with link-time optimization and one codegen unit, as
  kostya/benchmarks does. The `rust` column of `ayu-bench` itself has the same functions
  with Cargo's default release settings, which are up to a sixth slower.
- Go's JSON is `encoding/json/v2`, which Go has from 1.27 on ([go.mod](other/go/go.mod)
  names the version, and an older `go` fetches it). It reads these files in about half the
  time that `encoding/json` took in Go 1.26, and writes `json_write` about a quarter slower.
- On Node, the count of a tree adds up the strings' lengths as JavaScript has them. The
  count in bytes, which the other languages return, is made once, outside the time.
- Every time is the median of the program's own runs, so starting a process or a virtual
  machine is not in it.
- `moonbit` among the programs is MoonBit's C backend. `moonbit wasm-gc` is a Wasm module
  that uses Wasm's garbage collector, run by `moon run` (V8).
- `lists` is a linked list in every language, a cell for each element: a struct with a
  pointer to the next in Rust (`Option<Box<Cell>>`) and Go, mapped and filtered in its
  own cells, and the core library's `@list.List` in MoonBit, whose `map` and `filter`
  make new lists. (Until Ayu's `Array` became its usual sequence, the others were arrays
  here, and the row said 50x.) `arrays` is the same work on arrays: in every language
  one grown by `push` from nothing, one mapped from it, and one of what is kept of
  that, grown the same way.
- `maps` and `words` use each language's built-in map, a hash table in all of them;
  `words` lists the words in order, which Ayu's `Map` does when it is walked and the
  others do by sorting.
- `results` is `(value, error)` in Go and a function that `raise`s in MoonBit (a
  `Result` returned by hand is slower there).

## On the same engine

The table of programs compares Ayu on Wasmtime with other compilers and other engines at
once. With the `wasmtime` command installed, the script also prints the same programs
compiled to Wasm and run by it. Rust is built for
`wasm32-wasip1` ([other/rust](other/rust), the functions of `src/native.rs`), Go with
`GOOS=wasip1`, and MoonBit for its `wasm` target, which like Ayu keeps its objects in
linear memory and counts references.

- `collatz` is within about 10% in all four, and `fib` within about 15% in Ayu and in
  Rust: for loops and calls the engine decides.
- `trees` is where Ayu's allocator shows: a free list for each size, in the module,
  against the general allocators that Rust's and MoonBit's modules carry and Go's
  garbage collector.
- `maps`, `results`, `lists`, `sha256` and `routes` are behind Rust on the same engine
  too, so those are Ayu's own: its library, and the code it generates.

## Other languages' Wasm on greent

`ayu run` and Ayu's executables run a program with tasks on
[greent](https://github.com/azihsoyn/greent-wasmtime), a patched Wasmtime that
schedules wasi-threads as green threads. [engines.py](engines.py) checks greent
as a WASI runtime for Wasm other compilers made, beside the `wasmtime` command:

```sh
GREENT=path/to/greent python3 bench/engines.py
```

It runs bench/other's Rust, Go and MoonBit modules, and every Go and Rust program
of the Benchmarks Game whose problem is in [game/](game/README.md), built as
`run.py` builds them for wasm32-wasip1, on both. It fails unless the two print
the same bytes and both succeed or both fail. The Rust programs without crates
are built again for wasm32-wasip1-threads: only greent runs those (the
`wasmtime` command no longer has wasi-threads), and they are checked against the
Benchmarks Game's output.

On 2026-12-15 (greent at the commit Ayu pins, `wasmtime` 51.0.1), all 48 agreed
(6 of them fail on both, the same way: those checked start threads, which
wasm32-wasip1 has not), and
the 13 threaded Rust programs printed the expected output on greent. A program
that fails exits with 134 on `wasmtime` and with 1 on greent, the only
difference seen.

Their speed, timed once the same day (arm64 laptop, medians of 5; not a check):
for bench/other's programs, greent took 0.64 to 1.07 times the time of the
`wasmtime` command, mostly less (`fib` 0.79x in Rust and 0.64x in MoonBit), except
three of Go's (`maps` 1.19x, `words` 1.20x, `strings` 1.12x). Whole runs of the
Benchmarks Game's programs were level, except short Go runs: greent starts a Go
module (2.7 MB) in 56 ms against 21 ms, which shows in runs of 0.2 s.

## Batch jobs

`csvcheck` and `topk` are the yardstick for an experiment, not yet built: automatic
parallelization of a `map` over a pure function, decided from the cost the compiler
infers (SPEC §9.1). Each Ayu program is written plainly, with one `map` doing the work,
and Go runs each a second way, split by hand over the cores (`<name>_par`), which is
what the experiment has to reach without the program changing.

- **`csvcheck`**: 100,000 CSV rows, each split, its numbers read and checked, and the
  errors counted by kind. A row is little work, so splitting pays only a little: the
  experiment must also see when not to.
- **`topk`**: for each of 8 queries, the 10 of 50,000 vectors of 64 numbers most like
  it, by cosine similarity. Every score is the same work, and most of the run. Only `*`,
  `+`, `/` and `sqrt` are used, which are exact, and Go's multiply-adds are kept apart
  (`float64(a*b)`), so every language computes the same bits.

Building the input (the rows, the vectors) is part of each run and is not split. Next
to Go's hand-split versions:

| benchmark | what it does | ayu (ms) | go by hand (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: |
| `csvcheck` | 100,000 CSV rows checked | 11.6 | **4.6** | 8.1 |
| `topk` | the nearest of 50,000 vectors | 16.8 | **11.2** | 17.6 |

## Tasks and channels

[concurrent/tasks.ayu](concurrent/tasks.ayu) has four workloads on `spawn` and channels,
and [concurrent/go](concurrent/go) the same with goroutines:

```sh
python3 bench/concurrent/compare.py   # `ayu run` on greent and on OS threads, and Go
```

- A channel is where Go is: a send writes nothing that other sends wait for unless a
  `select` is asleep, what `send` and `recv` give is taken apart without a cell (SPEC
  §9), and greent leaves a woken task to the worker that woke it for a moment.
- `spawn` is the host's: a task is a guest thread, with an instance of the module of
  its own, where a goroutine is a few kilobytes of the program's own.
- `parallel` is `fib` again, in 8 tasks.

## Comparing two versions of the compiler

A change to the compiler is measured against the compiler before it, not only against
Rust:

```sh
cargo run --release -p ayu-bench -- --save /tmp/before     # before the change (or on main)
# ... change the compiler ...
cargo run --release -p ayu-bench -- --compare /tmp/before  # after it
```

`--save` writes the Wasm module of each program into the directory. `--compare` builds
each program again and runs the saved module and the new one in turn (`--runs` times
each, 5 by default), so that whatever else the machine is doing falls on both. Its output looks like this:

```
benchmark      before      after   change      bytes   change
fib          125.3 ms   125.5 ms    +0.1%        419       +0  the same module
trees         89.0 ms    83.3 ms    -6.4%       1073      +38
maps          33.1 ms    33.0 ms    -0.3%       4310      +12  within the runs' spread
```

- `the same module`: the compiler's output did not change, so the difference is the
  machine's. It shows how much to trust the other rows.
- `within the runs' spread`: the difference is smaller than the runs of one module
  differ among themselves (half the range of their middle half).
- `bytes` is the size of the new module and how it changed.
- It fails if the two modules return different numbers.

It compares what the compiler generates, on the runtime of the `ayu-bench` that runs it:
a change to the runtime itself needs two builds of `ayu-bench` run in turn.

To see where a program spends its time, `ayu run prog.ayu --perf-map` writes the map a
sampling profiler needs to name the functions of the module, the runtime's helpers
(`ayu.alloc`, `ayu.drop[T]`, ...) included.
