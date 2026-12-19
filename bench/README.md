# Benchmarks

## Where Ayu stands

In one line: **plain code, maps and text are within about 2x of Rust and Go, arrays are
a little over 2x behind, linked lists are level, allocating is faster, channels are where
Go's are, and starting a task is about 3x behind Go.** So Ayu is in the class of Go and
Rust (SPEC §1's aim) for allocation and channels, and near it for loops, calls, maps,
text and sequences.

Each row is one run of the same algorithm in each language on an arm64 laptop; the
sections below say how they were measured.

[game/](game/README.md) has the problems of The Computer Language Benchmarks Game,
measured against that site's own programs in Rust, Go and C.

[ROADMAP.md](ROADMAP.md) has the milestone for speed (every row within about 1.5x of
Rust), where each row stands against it, and the check in CI that is planned.

| | benchmark | ayu | rust | go | next to rust | next to go |
| --- | --- | ---: | ---: | ---: | --- | --- |
| **Faster** | `trees`: allocate and free | 84.4 ms | 241.6 ms | 127.4 ms | 2.9x faster | 1.5x faster |
| **The same** | `lists`: a linked list mapped, filtered, reversed | 35.7 ms | 36.0 ms | 38.6 ms | the same | 1.1x faster |
| | `pingpong`: unbuffered channels | 2.6 ms | | 2.6 ms | | the same |
| | `pipeline`: a channel shared by 4 workers | 9.5 ms | | 9.4 ms | | the same |
| **Within about 2x** | `collatz`: a loop | 159.8 ms | 92.0 ms | 144.7 ms | 1.7x slower | 1.1x slower |
| | `fib`: calls | 82.8 ms | 55.9 ms | 82.5 ms | 1.5x slower | the same |
| | `parallel`: `fib` in 8 tasks | 25.0 ms | | 19.9 ms | | 1.3x slower |
| | `sha256`: bit operations | 21.1 ms | 9.3 ms |  | 2.3x slower |  |
| | `maps`: a map of numbers | 5.4 ms | 3.1 ms | 2.9 ms | 1.7x slower | 1.9x slower |
| | `strings`: building and splitting text | 5.4 ms | 3.4 ms | 3.4 ms | 1.6x slower | 1.6x slower |
| | `words`: text and a map | 4.8 ms | 2.9 ms | 2.7 ms | 1.7x slower | 1.8x slower |
| **Within about 3x** | `sieve`: an array changed in place | 8.2 ms | 4.2 ms | 3.6 ms | 2.0x slower | 2.3x slower |
| | `arrays`: `push`, `map`, a loop | 6.7 ms | 2.8 ms | 12.3 ms | 2.4x slower | 1.8x faster |
| | `spawn`: start and join 10,000 tasks | 8.1 ms | | 2.7 ms | | 3.0x slower |
| | `results`: `?` through small functions | 3.6 ms | 1.2 ms | 3.5 ms | 3.0x slower | the same |

What the rows that are behind have in common:

- **`maps`, `words`**: `Map` is a hash table, as Rust's `HashMap` and Go's map are
  (as a tree it took 22.1 ms and 14.5 ms). What is left is the code for a generic
  table written in Ayu, and in `words` the text around it.
- **`lists`**: a linked list in every language, a cell for each element. Ayu's `map`
  and `filter` each build their list backwards and then reverse it, two passes where
  the others make one, and it is level all the same: its cells come from pages of one
  size, so a list built after others were freed still lies together in memory (SPEC
  §9; it took 73.2 ms before, the later rounds walking cells from all over the heap).
  A list is not the sequence to reach for, though: `arrays` is the same work on Ayu's
  `Array`, 5 times faster.
- **`results`**: the three small functions are expanded in place, as Rust's are, and
  each goes straight to the arm of the `?` that takes its result apart (SPEC §12.7);
  what is left is the arithmetic, the divisions and the overflow checks, which take
  about 3 ms with no `Result` at all.
- **`fib`, `parallel`, `collatz`**: the machine code is Cranelift's, from Wasm, against
  LLVM's and Go's own, and `Int` arithmetic checks for overflow.
- **`spawn`**: a task is a guest thread of the host's, with an instance of the module of
  its own; a goroutine is a few kilobytes of the program's own.

## Running them

Each program in [programs/](programs) stresses one thing, and [src/native.rs](src/native.rs)
has the same algorithm in idiomatic Rust. The runner compiles each program, runs both, and
fails if they do not return the same number:

```sh
cargo run --release -p ayu-bench                # all of them
cargo run --release -p ayu-bench -- maps words  # some of them
cargo run --release -p ayu-bench -- --runs 9    # the median of 9 runs each (default 5)
cargo run --release -p ayu-bench -- --json      # for tools
cargo run --release -p ayu-bench -- --trace     # built with trace points, as `ayu build` does
cargo run --release -p ayu-bench -- --compare DIR  # against modules saved with --save DIR (below)
cargo test -p ayu-bench                         # the programs agree with their Rust versions
bench/data/fetch.sh                             # the JSON files of the json_value benchmarks (below)
```

## What is measured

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

## Results

On an arm64 laptop (`--runs 15`):

```
benchmark     compile   wasmtime    ayu run       rust  ayu next to rust
fib           10.2 ms     1.2 ms    82.5 ms    53.7 ms  1.5x slower
collatz        7.9 ms     0.7 ms   159.9 ms    92.1 ms  1.7x slower
lists          8.3 ms     1.7 ms    35.8 ms    35.8 ms  the same
arrays         7.9 ms     1.1 ms     6.7 ms     3.1 ms  2.2x slower
sieve          7.6 ms     0.8 ms     8.2 ms     4.1 ms  2.0x slower
trees          7.6 ms     0.8 ms    85.8 ms   237.0 ms  2.8x faster
maps           9.0 ms     1.4 ms     5.2 ms     3.0 ms  1.8x slower
strings        7.5 ms     1.4 ms     5.4 ms     3.2 ms  1.7x slower
words          9.0 ms     2.3 ms     4.8 ms     2.8 ms  1.7x slower
results        7.9 ms     1.4 ms     3.6 ms     1.2 ms  3.0x slower
sha256         8.6 ms     1.8 ms    20.9 ms     9.3 ms  2.2x slower
csvcheck       8.0 ms     1.6 ms    19.5 ms    15.0 ms  1.3x slower
topk           8.6 ms     1.4 ms    29.0 ms    12.8 ms  2.3x slower
```

These are with the Wasmtime that greent is built on (53.0.0-dev, greent-wasmtime at `98e50a9`,
SPEC §8.4), which is the one `ayu` uses. A sequential program does not run on greent:
its `main` is called in one instance, on one thread. Measured against Wasmtime 51 in
turn (at greent's `c4d34d2`), the programs were within 4%, except `strings`, about 9%
slower.

| program | what it does | what the number says |
| --- | --- | --- |
| `fib` | function calls and `Int` arithmetic | nothing here allocates: the difference is the code Cranelift makes for calls, and the overflow check of `+` (SPEC §4), which Rust's release build leaves out. `n - 1` and `n - 2` have none: in the `else` of `n < 2` the compiler proves they cannot overflow (when that was measured, `fib` took 186 ms with all three checks and 125 ms with none) |
| `collatz` | a tight `while` loop | plain loops are within 2x |
| `lists` | `map`, `filter`, `fold`, `reverse` on linked lists | the Rust version is a linked list too (`Option<Box<Cell>>`), mapped and filtered in its own cells, as Ayu does with a list nobody else holds; Ayu's `map` and `filter` go over the list twice (built backwards, then reversed), and each call of the function they are given is a call through a table |
| `arrays` | what `lists` does, on arrays: `push`, `map`, a `for` over the elements, `at` | the Rust version keeps its three `Vec`s too. Next to `lists`, it says what the linked list costs: the same work is 11 times faster on an `Array` |
| `sieve` | an `Array` updated in place two million times | `at` and `set` check the index inline, and an array that is not shared is changed without a call |
| `trees` | builds and walks complete binary trees | faster than Rust: freed cells go on a free list for their size and are reused, against a general-purpose `malloc`, and a leaf is a static object. The overflow checks of `depth - 1` and the two `+` of `count` cost a fifth (when that was measured, 87 ms without them against 102 ms): `depth == 0` says nothing of a `depth` below it, and a count has no bound the compiler sees, so they stay; those of the loops' counters in `main` are proved away |
| `maps` | inserts and lookups in a `Map[Int, Int]` | a hash table written in Ayu against `HashMap`; a map that is not shared is updated in place, and a lookup counts no reference |
| `strings` | interpolation, concatenation, `split`, `len` | `line = line + ...` adds to the line where it is (SPEC §9), as the Rust version writes into one buffer, and the parts of `"w${n},"` go in one by one; the number is a string of its own first, where Rust writes it straight into the buffer |
| `words` | words built, joined, split again and counted in a `Map` with `String` keys | text and a map together, as a program that reads input does |
| `results` | `?` through three layers of functions that return a `Result`, an `Err` once in a thousand | a `Result` is returned as its tag and fields, with no cell (SPEC §9), as Rust returns it in registers; the three functions are expanded in place where they are called (SPEC §12.7), as Rust's compiler expands them; what is left is the divisions and the checked arithmetic. The `Ok` path of `?` is the same code with error provenance as without (SPEC §5) |
| `sha256` | `std/hash`'s SHA-256, written in Ayu, of a megabyte four times (the buffer is built first, a byte at a time) | bit operations on 32-bit words kept in the 64-bit `Int`, against the same rounds on `u32` in Rust with no instructions of the processor's own for SHA: each sum wraps and is masked back to 32 bits, a rotation is two shifts of the word doubled into both halves, and each word of the input is four reads of `Bytes` |
| `json_read` | `std/json` reading 10,000 orders (about 730 KB, the shape of [frontend/](frontend)'s orders page) into a struct that derives `Json`, 10 times | against `serde_json` into a struct that derives `Deserialize`; `other/` has it in Go (`encoding/json`) and JavaScript (`JSON.parse` on Node), which makes plain objects of the text |
| `json_write` | the same orders written with `json.write`, 10 times | against `serde_json::to_string`, `json.Marshal` and `JSON.stringify` |
| `json_twitter`, `json_citm`, `json_canada`, `json_github`, `json_gsoc`, `json_marine`, `json_instruments`, `json_random` | [json_value.ayu](programs/json_value.ayu): one of the JSON files below read with `json.parse` into a `json.Value` (a tree of any JSON), 20 MB's worth of times over, each tree counted: one for each value, and the bytes of each string and key | against `serde_json::Value`, `encoding/json` into `any`, and `JSON.parse`. These are the files other JSON libraries are measured with, and unlike the orders, they nest, mix numbers with fractions, and hold text that is not ASCII |

### JSON files

The `json_value` benchmarks read the files that [nativejson-benchmark](https://github.com/miloyip/nativejson-benchmark),
[serde-rs/json-benchmark](https://github.com/serde-rs/json-benchmark) and
[simdjson](https://github.com/simdjson/simdjson) measure their parsers with. They are not in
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

On the arm64 laptop, every program in turn, 12 rounds of `--runs 7` each, the median of the
rounds (2026-12-19; Go 1.26.1, Node 26.15.1, serde_json 1.0.157, simd-json 0.17.3). Ayu runs
as Wasm, the others natively:

| benchmark | ayu | rust (`serde_json`) | node (`JSON.parse`, `JSON.stringify`) | go (`encoding/json`) | rust (simd-json, owned) | rust (simd-json, borrowed) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `json_read` | 7.2 ms | 10.4 ms | 11.1 ms | 47.1 ms | 8.5 ms | 8.4 ms |
| `json_write` | 5.1 ms | 5.8 ms | 7.5 ms | 8.2 ms | 5.7 ms | 5.6 ms |
| `json_twitter` | 18.2 ms | 27.7 ms | 26.8 ms | 89.8 ms | 21.6 ms | 12.9 ms |
| `json_citm` | 16.2 ms | 20.6 ms | 19.6 ms | 90.7 ms | 17.0 ms | 13.0 ms |
| `json_canada` | 28.7 ms | 32.8 ms | 41.7 ms | 117.5 ms | 29.4 ms | 29.5 ms |
| `json_github` | 17.5 ms | 22.5 ms | 23.4 ms | 78.5 ms | 17.2 ms | 9.8 ms |
| `json_gsoc` | 10.2 ms | 11.6 ms | 18.9 ms | 70.2 ms | 11.4 ms | 7.6 ms |
| `json_marine` | 29.6 ms | 36.9 ms | 41.7 ms | 144.1 ms | 29.6 ms | 26.7 ms |
| `json_instruments` | 20.2 ms | 30.5 ms | 24.4 ms | 96.5 ms | 21.9 ms | 14.2 ms |
| `json_random` | 35.5 ms | 46.6 ms | 49.0 ms | 115.4 ms | 35.7 ms | 18.4 ms |

- Ayu takes 12 to 34% less time than `serde_json`, 17 to 46% less than V8 and 38 to 85% less
  than Go.
- simd-json ([other/simdjson](other/simdjson)) is a port of
  [simdjson](https://github.com/simdjson/simdjson), which finds the structure of the text
  with SIMD before it reads it. `owned` copies each string out of the text, as Ayu does:
  Ayu takes 5 to 16% less time on six of the ten, and the two are within 3% of each other on
  `json_canada`, `json_github`, `json_marine` and `json_random`. `borrowed` leaves the strings
  in the text, which then has to be kept as long as they are: it takes 10 to 48% less time
  than Ayu on seven of the ten, and more on `json_read`, `json_write` and `json_canada`.
- The standard packages' proofs (`ayu.proofs`, SPEC §13.10) were up to date. While they are
  stale, the checks they prove away stay in, and `std/json` is slower.

Trace points cost even when they are off (`fib` takes 180 ms with them), so `ayu run`
leaves them out unless it traces; `ayu build` keeps them, and `--trace` measures that.

### Routing

`routes` is `std/http`'s `http.routes()` (SPEC §13.6) on the 203 routes of the GitHub API
that Go's routers are compared on
([go-http-routing-benchmark](https://github.com/julienschmidt/go-http-routing-benchmark)):
the routes are built once, and each is asked for 200 times, 40,600 requests. One run
(`cargo run --release -p ayu-bench -- --runs 9 routes`) on the same laptop:

```text
benchmark     compile   wasmtime    ayu run       rust  ayu next to rust
routes        53.3 ms    15.5 ms     9.9 ms     4.4 ms  2.2x slower
```

- That is about 240 ns a request in Ayu and 110 ns in Rust. Both split the path, walk
  the tree, name the path's parts, build a request, call the handler and take its
  response.
- The Rust version is the same tree over the same routes, with the parts as slices of the
  path. Ayu's parts are strings of their own: splitting a path takes about 50 ns of the
  240, and walking the tree, naming the parts and building the request the handler is
  given about 190. (Measured by builds of the program that only split the path, or call
  the handler without routing, each as an executable, `ayu build --exe --release`.)
- `req.route(patterns)`, which tries each pattern in turn, takes about 13,000 ns a
  request on these routes.

### Tracing turned off by the program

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

## Other languages

[other/](other) has the same programs in Go ([other/go](other/go)) and MoonBit
([other/moonbit](other/moonbit)), the json ones in JavaScript too ([other/node](other/node), run by
Node: they are what V8's `JSON.parse` and `JSON.stringify` are measured by) and in Rust with
simd-json ([other/simdjson](other/simdjson)), and a script that runs them all and checks that every one returns Ayu's number:

```sh
python3 bench/other/compare.py              # uses `go`, `moon`, `node` and `wasmtime`; one that is missing is left out
python3 bench/other/compare.py --runs 15 maps words
```

Neither is part of `ayu-bench` or of CI, so building Ayu needs neither toolchain. On the
same laptop (one run with `--runs 15`; Go 1.26, moon 0.1.20260629; `sha256` is in Ayu
and Rust only, and `csvcheck` and `topk`, of "Batch jobs" below, are not in MoonBit):

| benchmark | ayu | rust | go | moonbit wasm-gc | moonbit native |
| --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | 82.8 ms | 55.9 ms | 82.5 ms | 94.6 ms | 54.2 ms |
| `collatz` | 159.8 ms | 92.0 ms | 144.7 ms | 142.3 ms | 92.3 ms |
| `lists` | 35.7 ms | 36.0 ms | 38.6 ms | 26.2 ms | 26.5 ms |
| `arrays` | 6.7 ms | 2.8 ms | 12.3 ms | 15.4 ms | 4.8 ms |
| `sieve` | 8.2 ms | 4.2 ms | 3.6 ms | 7.6 ms | 3.8 ms |
| `trees` | 84.4 ms | 241.6 ms | 127.4 ms | 82.4 ms | 90.5 ms |
| `maps` | 5.4 ms | 3.1 ms | 2.9 ms | 3.2 ms | 3.6 ms |
| `strings` | 5.4 ms | 3.4 ms | 3.4 ms | 5.1 ms | 5.2 ms |
| `words` | 4.8 ms | 2.9 ms | 2.7 ms | 5.5 ms | 4.7 ms |
| `results` | 3.6 ms | 1.2 ms | 3.5 ms | 9.5 ms | 1.1 ms |
| `sha256` | 21.1 ms | 9.3 ms |  |  |  |
| `csvcheck` | 19.7 ms | 15.3 ms | 20.5 ms |  |  |
| `topk` | 29.1 ms | 12.8 ms | 17.3 ms |  |  |

- The point is to compare, so each version, the Rust one too, is written to be fast in
  its language with what its standard library has: buffers given their size, numbers
  written straight into the text being built, no list made only to be counted. A faster
  way to write one of them is a welcome change.
- Every time is the median of the program's own runs, so starting a process or a virtual
  machine is not in it.
- `moonbit wasm-gc` is the nearest to Ayu: a Wasm module too, but one that uses Wasm's
  garbage collector, run by `moon run` (V8) where Ayu's is run by Wasmtime. `moonbit
  native` is MoonBit's C backend.
- `lists` is a linked list in every language, a cell for each element: a struct with a
  pointer to the next in Rust (`Option<Box<Cell>>`) and Go, mapped and filtered in its
  own cells, and the core library's `@list.List` in MoonBit, whose `map` and `filter`
  make new lists. (Until Ayu's `Array` became its usual sequence, the others were arrays
  here, and the row said 50x.) `arrays` is the same work on arrays: in every language
  one grown by `push` from nothing, one mapped from it, and one of what is kept of
  that, grown the same way. Ayu's is behind Rust's and MoonBit's native one, and ahead
  of Go's and of MoonBit's on wasm-gc.
- `maps` and `words` use each language's built-in map, a hash table in all of them;
  `words` lists the words in order, which Ayu's `Map` does when it is walked and the
  others do by sorting.
- `results` is `(value, error)` in Go and a function that `raise`s in MoonBit (a
  `Result` returned by hand is slower there).

### On the same engine

The table above compares Ayu on Wasmtime with other compilers and other engines at once.
With the `wasmtime` command installed, the script prints a second table: the same
programs compiled to Wasm and run by Wasmtime, as `ayu run` runs Ayu's. Rust is built for
`wasm32-wasip1` ([other/rust](other/rust), the functions of `src/native.rs`), Go with
`GOOS=wasip1`, and MoonBit for its `wasm` target, which like Ayu keeps its objects in
linear memory and counts references. The `wasmtime` command, `--runs 15`:

| benchmark | ayu | rust | go | moonbit |
| --- | ---: | ---: | ---: | ---: |
| `fib` | 82.8 ms | 92.2 ms | 337.3 ms | 122.7 ms |
| `collatz` | 159.8 ms | 157.3 ms | 160.5 ms | 157.8 ms |
| `lists` | 35.7 ms | 35.0 ms | 203.0 ms | 90.6 ms |
| `arrays` | 6.7 ms | 4.0 ms | 11.7 ms | 9.0 ms |
| `sieve` | 8.2 ms | 4.3 ms | 5.9 ms | 10.3 ms |
| `trees` | 84.4 ms | 313.9 ms | 762.8 ms | 230.6 ms |
| `maps` | 5.4 ms | 3.0 ms | 6.0 ms | 6.5 ms |
| `strings` | 5.4 ms | 5.7 ms | 6.6 ms | 20.5 ms |
| `words` | 4.8 ms | 3.5 ms | 9.6 ms | 14.3 ms |
| `results` | 3.6 ms | 1.8 ms | 9.9 ms | 7.0 ms |
| `sha256` | 21.1 ms |  |  |  |
| `csvcheck` | 19.7 ms |  | 94.0 ms |  |
| `topk` | 29.1 ms |  | 26.6 ms |  |

- `collatz` is the same in all four, and `fib` in Ayu is what Rust's is: for loops and
  calls the engine decides.
- `trees` is where Ayu's allocator shows: a free list for each size, in the module,
  against the general allocators that Rust's and MoonBit's modules carry and Go's
  garbage collector.
- `maps` and `results` are behind Rust on the same engine too, so those are
  Ayu's own: its maps, and the code it generates for them (`lists`, `maps` and
  `words` are ahead of Go and MoonBit here, and `lists` level with Rust). `strings` is level with Rust's here and
  ahead of Go's, where natively Go is 1.6x ahead: that distance is the engine's.

### Other languages' Wasm on greent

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

Building the input (the rows, the vectors) is part of each run and is not split.

One run of `python3 bench/other/compare.py csvcheck topk`, on the same laptop:

| benchmark | ayu | rust | go | go split by hand |
| --- | ---: | ---: | ---: | ---: |
| `csvcheck` | 19.7 ms | 15.3 ms | 20.5 ms | 16.0 ms |
| `topk` | 29.1 ms | 12.8 ms | 17.3 ms | 11.3 ms |

## Tasks and channels

[server/](server/README.md) is an application under load: one JSON API server in Ayu,
Go and Rust, with the requests a second, the latency and the memory of each.

[concurrent/tasks.ayu](concurrent/tasks.ayu) has four workloads on `spawn` and channels,
and [concurrent/go](concurrent/go) the same with goroutines:

```sh
python3 bench/concurrent/compare.py   # `ayu run` on greent and on OS threads, and Go
```

On the same laptop (18 cores), the medians of 15 timings (three runs of each program,
which times each workload five times itself), `ayu run` with greent-wasmtime at `98e50a9` next to
Go 1.26:

| workload | `ayu run` (greent) | go | ayu next to go |
| --- | ---: | ---: | --- |
| `pingpong` | 2.6 ms | 2.6 ms | the same |
| `spawn` | 7.8 ms | 2.6 ms | 3.0x slower |
| `pipeline` | 9.5 ms | 9.4 ms | the same |
| `parallel` | 25.0 ms | 19.9 ms | 1.3x slower |

- A channel is where Go is: a send writes nothing that other sends wait for unless a
  `select` is asleep, what `send` and `recv` give is taken apart without a cell (SPEC
  §9), and greent leaves a woken task to the worker that woke it for a moment.
- `spawn` is the host's: a task is a guest thread, with an instance of the module of
  its own, where a goroutine is a few kilobytes of the program's own.
- `parallel` is `fib` again (1.4x slower than Rust above, where Go is 1.5x).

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
