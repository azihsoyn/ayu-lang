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
| `fib` | function calls | 79.8 | **57.1** | 87.4 | **56.6** |
| `collatz` | a loop of arithmetic | 126.0 | **97.5** | 145.3 | **96.3** |
| `lists` | a linked list mapped, filtered, reversed | **14.8** | 16.5 | 32.9 | 28.7 |
| `arrays` | arrays built, mapped, filtered | **3.9** | 5.1 | 12.6 | 4.9 |
| `sieve` | an array changed in place | 4.7 | **2.9** | 3.6 | 3.4 |
| `trees` | allocating and freeing | **64.7** | **67.1** | 101.4 | 94.6 |
| `maps` | a map of numbers | 4.4 | 3.0 | **2.9** | 3.8 |
| `strings` | building and splitting text | **2.6** | **2.5** | 3.6 | 5.4 |
| `words` | words counted in a map | 2.9 | **2.2** | 3.0 | 4.4 |
| `results` | errors passed up with `?` | 1.6 | **1.2** | 3.6 | **1.2** |
| `sha256` | bit operations | 15.2 | **10.4** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 10.9 | 11.5 | **8.8** |  |
| `topk` | the nearest of 50,000 vectors | 17.7 | **14.0** | 17.8 |  |
| `routes` | an HTTP router, 203 routes | 4.8 | **3.8** |  |  |

Measured on 2026-12-29 at `ff099cc4`: the median of 3 rounds of 15 runs ([2026-12-29-programs-ff099cc4.json](results/2026-12-29-programs-ff099cc4.json)).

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
| `json_read` | 10,000 orders into structs | **7.2** |  | 10.3 | 8.3 | 8.3 |  |  | 11.5 | 23.1 |
| `json_write` | 10,000 orders written | **4.9** |  | 6.0 | 6.0 | 5.8 |  |  | 7.8 | 10.6 |
| `json_twitter` | tweets | 13.4 | 7.5 | 22.2 | 15.9 | 12.7 | **4.6** | 5.0 | 22.3 | 51.5 |
| `json_citm` | a catalogue, indented | 11.0 | 7.4 | 18.7 | 12.0 | 10.3 | **4.3** | 4.6 | 17.8 | 39.5 |
| `json_canada` | numbers with fractions | 20.3 | 16.3 | 38.9 | 23.9 | 23.3 | **12.7** | **13.0** | 46.5 | 81.2 |
| `json_github` | API events | 13.3 | 6.4 | 17.8 | 11.6 | 9.0 | **3.9** | 4.1 | 18.6 | 38.4 |
| `json_gsoc` | long texts | 8.0 | 7.1 | 11.4 | 10.7 | 7.1 | **3.9** | 4.2 | 17.1 | 28.6 |
| `json_marine` | a 3D model, mostly numbers | 23.4 | 22.1 | 38.1 | 28.4 | 25.8 | **13.8** | **14.2** | 41.1 | 96.9 |
| `json_instruments` | small whole numbers | 13.3 | 9.0 | 24.5 | 15.8 | 13.4 | **5.5** | **5.5** | 19.3 | 56.8 |
| `json_random` | small objects | 18.2 | 11.4 | 33.6 | 24.0 | 16.4 | **7.7** | **7.9** | 36.0 | 82.4 |
| `json_fhir` | a patient's record, made up | 16.1 | 7.6 | 22.8 | 15.3 | 10.8 | **4.6** | 4.8 | 26.9 | 46.0 |
| `json_gosource` | a tree of Go's source | 22.4 | 16.6 | 38.6 | 29.9 | 22.6 | **11.6** | **11.9** | 35.0 | 85.5 |
| `json_unicode` | texts in many scripts | 3.7 | **2.2** | 4.7 | 6.5 | 5.7 | 3.6 | 3.6 | 5.7 | 26.2 |

Measured on 2026-12-29 at `46ceb8bc`: the median of 3 rounds of 15 runs ([2026-12-29-json-46ceb8bc.json](results/2026-12-29-json-46ceb8bc.json)).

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
| `fib` | function calls | **79.8** | 95.9 | 312.2 | 126.7 | 96.6 |
| `collatz` | a loop of arithmetic | **126.0** | 166.1 | 220.4 | 162.7 | 173.3 |
| `lists` | a linked list mapped, filtered, reversed | **14.8** | 26.9 | 189.9 | 117.6 | 15.6 |
| `arrays` | arrays built, mapped, filtered | **3.9** | 4.8 | 12.2 | 9.1 | 16.8 |
| `sieve` | an array changed in place | 4.7 | **4.5** | 6.4 | 16.5 | 9.1 |
| `trees` | allocating and freeing | 64.7 | 131.8 | 640.3 | 270.3 | **59.5** |
| `maps` | a map of numbers | 4.4 | **2.9** | 6.2 | 7.0 | 3.3 |
| `strings` | building and splitting text | **2.6** | 4.2 | 7.0 | 21.1 | 4.0 |
| `words` | words counted in a map | **2.9** | 3.2 | 10.2 | 13.1 | 4.2 |
| `results` | errors passed up with `?` | **1.6** | 1.8 | 9.9 | 7.3 | 7.5 |
| `sha256` | bit operations | 15.2 | **12.1** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **10.9** | 18.4 | 37.2 |  |  |
| `topk` | the nearest of 50,000 vectors | 17.7 | **15.5** | 30.1 |  |  |
| `routes` | an HTTP router, 203 routes | 4.8 | **4.4** |  |  |  |

Measured on 2026-12-29 at `ff099cc4`: the median of 3 rounds of 15 runs ([2026-12-29-wasm-ff099cc4.json](results/2026-12-29-wasm-ff099cc4.json)).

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
