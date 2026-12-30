# Benchmarks

The same algorithm in Ayu and in other languages, each checked to give the same result.

**How to read the tables:** times are in milliseconds, and less is faster. The fastest of
each row is in **bold**, and so is one within 5% of it. An empty cell means that the
program is not written in that language.

Measured on an arm64 laptop, each time the median of several rounds; under each table is
when, and the file in [results/](results) it comes from. Ayu always
runs as Wasm; the other languages run as native programs, except in the last table. Rust is
built with LTO (link-time optimization, `lto = true`) and, but for Wasm, allocates with mimalloc.
[NOTES.md](NOTES.md) says how it is measured, what each program does, and why some are
behind.

## Programs

<!-- bench programs -->

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| `fib` | function calls | 82.8 | **53.4** | 80.5 | **53.2** |
| `collatz` | a loop of arithmetic | 117.3 | **91.3** | 137.0 | **90.9** |
| `lists` | a linked list mapped, filtered, reversed | **14.1** | 15.5 | 30.7 | 27.5 |
| `arrays` | arrays built, mapped, filtered | **3.7** | 4.5 | 11.9 | 4.7 |
| `sieve` | an array changed in place | 3.5 | **2.9** | 3.4 | 3.3 |
| `trees` | allocating and freeing | **61.7** | **62.8** | 90.0 | 85.6 |
| `maps` | a map of numbers | 4.1 | **2.9** | **2.8** | 3.3 |
| `strings` | building and splitting text | **2.5** | **2.4** | 3.4 | 4.6 |
| `words` | words counted in a map | 2.8 | **2.1** | 2.8 | 3.7 |
| `results` | errors passed up with `?` | 1.5 | 1.2 | 3.5 | **1.1** |
| `sha256` | bit operations | 14.5 | **9.6** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 10.2 | 10.5 | **8.3** |  |
| `topk` | the nearest of 50,000 vectors | 16.0 | **12.6** | 17.1 |  |
| `routes` | an HTTP router, 203 routes | 4.7 | **3.3** |  |  |

Measured on 2026-12-31 at `a6f26b1a`: the median of 3 rounds of 15 runs ([2026-12-31-programs-a6f26b1a.json](results/2026-12-31-programs-a6f26b1a.json)).

<!-- /bench -->

## JSON

Reading and writing with `std/json`, next to Rust's `serde_json` and simd-json, `JSON.parse`
on Node, and Go's `encoding/json/v2`. `simd-json owned` copies the strings out of the text, as
Ayu does; `simd-json borrowed` leaves them in it, so the text has to be kept. It also writes
into the text, and the copy made for that is not in its time. `std/json` was tuned on
these files, except the last three.

Among those that copy the strings, Ayu is the fastest with structs (`json_read` and
`json_write`). Reading any JSON into a tree, it is ahead of simd-json on eight files, level
on one and up to 1.19x behind on the other two; it is ahead of `serde_json` on ten and
behind on one. [json/](json/README.md) has the programs, and one command
that runs them all.

<!-- bench json -->

| benchmark | what it does | ayu (ms) | ayu json.Doc (ms) | serde_json (ms) | simd-json owned (ms) | simd-json borrowed (ms) | simdjson DOM (ms) | simdjson On-Demand (ms) | node (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `json_read` | 10,000 orders into structs | **6.5** |  | 9.5 | 8.0 | 8.1 |  |  | 11.0 | 22.6 |
| `json_write` | 10,000 orders written | **4.6** |  | 5.7 | 5.6 | 6.4 |  |  | 7.5 | 10.5 |
| `json_twitter` | tweets | 8.6 | 6.7 | 20.0 | 14.5 | 12.3 | **4.5** | **4.7** | 21.3 | 48.2 |
| `json_citm` | a catalogue, indented | 8.3 | 6.7 | 15.6 | 11.2 | 9.9 | **4.2** | **4.2** | 17.1 | 37.0 |
| `json_canada` | numbers with fractions | 18.6 | 14.4 | 29.6 | 22.3 | 22.4 | **12.4** | **12.4** | 41.6 | 76.4 |
| `json_github` | API events | 7.5 | 5.7 | 16.0 | 11.1 | 8.7 | **3.8** | **4.0** | 17.9 | 37.1 |
| `json_gsoc` | long texts | 6.4 | 6.1 | 8.6 | 8.6 | 6.8 | **3.7** | 3.9 | 16.1 | 27.3 |
| `json_marine` | a 3D model, mostly numbers | 22.0 | 19.9 | 32.8 | 24.7 | 24.0 | **13.0** | **13.5** | 39.4 | 92.8 |
| `json_instruments` | small whole numbers | 9.6 | 8.0 | 23.4 | 15.0 | 12.8 | **5.4** | **5.3** | 19.0 | 53.4 |
| `json_random` | small objects | 13.5 | 10.0 | 32.6 | 22.3 | 15.8 | **7.4** | **7.5** | 34.9 | 78.4 |
| `json_fhir` | a patient's record, made up | 8.9 | 6.5 | 20.2 | 13.8 | 10.4 | **4.2** | **4.4** | 26.0 | 43.4 |
| `json_gosource` | a tree of Go's source | 20.3 | 14.4 | 36.0 | 26.2 | 21.5 | **11.0** | **11.5** | 34.0 | 80.1 |
| `json_unicode` | texts in many scripts | 3.5 | **2.1** | 4.6 | 6.3 | 5.6 | 3.5 | 3.5 | 5.5 | 23.8 |

Measured on 2026-12-31 at `47d0cbf7`: the median of 3 rounds of 15 runs ([2026-12-31-json-47d0cbf7.json](results/2026-12-31-json-47d0cbf7.json)).

<!-- /bench -->

## Tasks and channels

The only table where Ayu's tasks run on
[greent](https://github.com/azihsoyn/greent-wasmtime)'s scheduler. The other tables have
programs without tasks, which run directly on the Wasmtime that greent is built on.

<!-- bench tasks -->

| benchmark | what it does | ayu (ms) | go (ms) | ayu on OS threads (ms) |
| --- | --- | ---: | ---: | ---: |
| `pingpong` | an unbuffered channel | **2.0** | 2.8 | 784.2 |
| `spawn` | 10,000 tasks started and joined | 5.9 | **2.6** | 321.4 |
| `pipeline` | a channel shared by 4 workers | **9.7** | 10.3 | 116.4 |
| `parallel` | `fib` in 8 tasks | 23.1 | **20.3** | 31.9 |

Measured on 2026-12-29 at `a55df825`: the median of 7 rounds of 5 runs ([2026-12-29-tasks-a55df825.json](results/2026-12-29-tasks-a55df825.json)).

<!-- /bench -->

Three varied between the rounds: Go's `pingpong` took 3.0 to 4.2 ms, Ayu's `pipeline`
7.9 to 10.0, and Ayu's `parallel` 22.6 to 27.1.

## Everything as Wasm

The other languages compiled to Wasm too, and run by the `wasmtime` command, so that the
engines are nearly the same. MoonBit's wasm-gc runs on V8.

<!-- bench wasm -->

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | moonbit wasm-gc, on V8 (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | function calls | **82.8** | 91.8 | 301.8 | 121.8 | 88.8 |
| `collatz` | a loop of arithmetic | **117.3** | 156.5 | 212.0 | 156.3 | 159.7 |
| `lists` | a linked list mapped, filtered, reversed | **14.1** | 25.5 | 180.0 | 115.2 | **13.7** |
| `arrays` | arrays built, mapped, filtered | **3.7** | 4.4 | 10.7 | 8.8 | 13.0 |
| `sieve` | an array changed in place | **3.5** | 4.3 | 6.3 | 15.6 | 7.0 |
| `trees` | allocating and freeing | 61.7 | 126.4 | 612.4 | 262.4 | **50.4** |
| `maps` | a map of numbers | 4.1 | **2.9** | 6.1 | 6.6 | 3.1 |
| `strings` | building and splitting text | **2.5** | 4.0 | 6.8 | 20.5 | 3.9 |
| `words` | words counted in a map | **2.8** | 3.1 | 10.0 | 12.8 | 3.9 |
| `results` | errors passed up with `?` | **1.5** | 1.8 | 9.4 | 6.9 | 7.1 |
| `sha256` | bit operations | 14.5 | **11.3** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **10.2** | 18.0 | 35.6 |  |  |
| `topk` | the nearest of 50,000 vectors | 16.0 | **14.9** | 28.8 |  |  |
| `routes` | an HTTP router, 203 routes | 4.7 | **4.3** |  |  |  |

Measured on 2026-12-31 at `a6f26b1a`: the median of 3 rounds of 15 runs ([2026-12-31-wasm-a6f26b1a.json](results/2026-12-31-wasm-a6f26b1a.json)).

<!-- /bench -->

## More

| page | what it has |
| --- | --- |
| [server/](server/README.md) | a JSON API server under load, in Ayu, Go and Rust |
| [game/](game/README.md) | the Computer Language Benchmarks Game, next to its own Rust, Go and C programs |
| [ROADMAP.md](ROADMAP.md) | the milestone, within about 1.5x of Rust, and what is planned |
| [NOTES.md](NOTES.md) | how everything here is measured, and how to compare two versions of the compiler |

## Running them

```sh
cargo run --release -p ayu-bench      # Ayu next to Rust
python3 bench/other/compare.py        # the tables of programs and of Wasm
bench/json/run.sh                     # the table of JSON, in every language installed
python3 bench/concurrent/compare.py   # the table of tasks and channels
```
