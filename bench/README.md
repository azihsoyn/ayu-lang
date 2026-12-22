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
| `fib` | function calls | 84.2 | **56.0** | 82.7 | **57.2** |
| `collatz` | a loop of arithmetic | 120.4 | **94.3** | 141.0 | **96.1** |
| `lists` | a linked list mapped, filtered, reversed | 25.4 | **16.2** | 30.8 | 28.8 |
| `arrays` | arrays built, mapped, filtered | **3.8** | 4.7 | 11.8 | 4.9 |
| `sieve` | an array changed in place | 4.6 | **3.3** | 3.6 | **3.3** |
| `trees` | allocating and freeing | 70.1 | **65.8** | 94.0 | 89.2 |
| `maps` | a map of numbers | 4.3 | **3.0** | **2.9** | 3.5 |
| `strings` | building and splitting text | **2.7** | **2.5** | 3.6 | 4.8 |
| `words` | words counted in a map | 2.9 | **2.2** | 3.0 | 3.9 |
| `results` | errors passed up with `?` | 1.6 | 1.2 | 3.6 | **1.1** |
| `sha256` | bit operations | 15.4 | **10.4** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 11.6 | 10.9 | **8.9** |  |
| `topk` | the nearest of 50,000 vectors | 17.1 | **13.2** | 17.8 |  |
| `routes` | an HTTP router, 203 routes | 5.2 | **3.2** |  |  |

Measured on 2026-12-22 at `b6d1c854`: the median of 3 rounds of 15 runs ([2026-12-22-programs-b6d1c854.json](results/2026-12-22-programs-b6d1c854.json)).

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

| benchmark | what it does | ayu (ms) | serde_json (ms) | simd-json owned (ms) | simd-json borrowed (ms) | node (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `json_read` | 10,000 orders into structs | **6.9** | 9.9 | 8.3 | 8.2 | 11.2 | 23.0 |
| `json_write` | 10,000 orders written | **4.9** | 5.9 | 5.7 | 5.8 | 7.8 | 10.7 |
| `json_twitter` | tweets | 13.5 | 20.9 | 15.1 | **12.8** | 22.2 | 50.1 |
| `json_citm` | a catalogue, indented | 10.9 | 16.1 | 11.5 | **10.2** | 17.5 | 38.7 |
| `json_canada` | numbers with fractions | **24.2** | 31.1 | **23.2** | **23.2** | 42.9 | 80.7 |
| `json_github` | API events | 13.8 | 16.6 | 11.6 | **8.9** | 18.5 | 38.3 |
| `json_gsoc` | long texts | 8.0 | 9.0 | 9.1 | **7.0** | 17.1 | 27.8 |
| `json_marine` | a 3D model, mostly numbers | **23.9** | 34.8 | 26.3 | 25.6 | 40.7 | 96.8 |
| `json_instruments` | small whole numbers | **13.8** | 24.4 | 15.4 | **13.2** | 19.3 | 55.3 |
| `json_random` | small objects | 20.6 | 33.5 | 22.7 | **16.4** | 35.9 | 80.2 |
| `json_fhir` | a patient's record, made up | 15.6 | 21.1 | 14.3 | **10.8** | 26.6 | 45.0 |
| `json_gosource` | a tree of Go's source | 23.6 | 37.0 | 27.5 | **22.5** | 35.0 | 82.8 |
| `json_unicode` | texts in many scripts | 5.4 | **4.6** | 6.4 | 5.7 | 5.7 | 24.6 |

Measured on 2026-12-22 at `2f287904`: the median of 3 rounds of 15 runs ([2026-12-22-json-2f287904.json](results/2026-12-22-json-2f287904.json)).

<!-- /bench -->

## Tasks and channels

The only table where Ayu's tasks run on
[greent](https://github.com/azihsoyn/greent-wasmtime)'s scheduler. The other tables have
programs without tasks, which run directly on the Wasmtime that greent is built on.

<!-- bench tasks -->

| benchmark | what it does | ayu (ms) | go (ms) | ayu on OS threads (ms) |
| --- | --- | ---: | ---: | ---: |
| `pingpong` | an unbuffered channel | **1.9** | 3.8 | 725.3 |
| `spawn` | 10,000 tasks started and joined | 4.5 | **2.4** | 261.1 |
| `pipeline` | a channel shared by 4 workers | **9.5** | 10.3 | 112.8 |
| `parallel` | `fib` in 8 tasks | 23.6 | **20.1** | 31.1 |

Measured on 2026-12-22 at `5202bffa`: the median of 7 rounds of 5 runs ([2026-12-22-tasks-5202bffa.json](results/2026-12-22-tasks-5202bffa.json)).

<!-- /bench -->

Three varied between the rounds: Go's `pingpong` took 3.0 to 4.2 ms, Ayu's `pipeline`
7.9 to 10.0, and Ayu's `parallel` 22.6 to 27.1.

## Everything as Wasm

The other languages compiled to Wasm too, and run by the `wasmtime` command, so that the
engines are nearly the same. MoonBit's wasm-gc runs on V8.

<!-- bench wasm -->

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | moonbit wasm-gc, on V8 (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | function calls | **84.2** | 95.4 | 309.6 | 125.6 | 93.3 |
| `collatz` | a loop of arithmetic | **120.4** | 164.4 | 216.7 | 160.9 | 168.4 |
| `lists` | a linked list mapped, filtered, reversed | 25.4 | 26.3 | 189.0 | 118.3 | **14.5** |
| `arrays` | arrays built, mapped, filtered | **3.8** | 4.4 | 12.0 | 9.1 | 15.7 |
| `sieve` | an array changed in place | 4.6 | **4.4** | 6.4 | 16.5 | 7.4 |
| `trees` | allocating and freeing | 70.1 | 130.4 | 631.0 | 270.4 | **53.2** |
| `maps` | a map of numbers | 4.3 | **2.9** | 6.2 | 7.0 | 3.2 |
| `strings` | building and splitting text | **2.7** | 4.1 | 7.0 | 21.1 | 4.0 |
| `words` | words counted in a map | **2.9** | 3.2 | 10.3 | 13.1 | 4.1 |
| `results` | errors passed up with `?` | **1.6** | 1.8 | 9.6 | 7.2 | 7.4 |
| `sha256` | bit operations | 15.4 | **12.1** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **11.6** | 18.3 | 37.3 |  |  |
| `topk` | the nearest of 50,000 vectors | 17.1 | **15.4** | 30.1 |  |  |
| `routes` | an HTTP router, 203 routes | 5.2 | **4.4** |  |  |  |

Measured on 2026-12-22 at `b6d1c854`: the median of 3 rounds of 15 runs ([2026-12-22-wasm-b6d1c854.json](results/2026-12-22-wasm-b6d1c854.json)).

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
