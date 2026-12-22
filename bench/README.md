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
| `fib` | function calls | 84.1 | **56.1** | 84.7 | **56.9** |
| `collatz` | a loop of arithmetic | 120.3 | **94.7** | 142.8 | **94.6** |
| `lists` | a linked list mapped, filtered, reversed | 25.5 | **16.2** | 32.3 | 28.5 |
| `arrays` | arrays built, mapped, filtered | **3.7** | 4.9 | 12.2 | 5.0 |
| `sieve` | an array changed in place | 4.6 | **2.9** | 3.7 | 3.3 |
| `trees` | allocating and freeing | **69.3** | **66.7** | 95.7 | 89.4 |
| `maps` | a map of numbers | 4.3 | 3.0 | **2.8** | 3.5 |
| `strings` | building and splitting text | 2.6 | **2.5** | 3.6 | 4.7 |
| `words` | words counted in a map | 3.0 | **2.3** | 2.9 | 3.8 |
| `results` | errors passed up with `?` | 1.6 | 1.2 | 3.6 | **1.1** |
| `sha256` | bit operations | 15.4 | **10.3** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 11.7 | 11.0 | **8.7** |  |
| `topk` | the nearest of 50,000 vectors | 17.4 | **13.4** | 17.7 |  |
| `routes` | an HTTP router, 203 routes | 5.2 | **3.3** |  |  |

Measured on 2026-12-22 at `5202bffa`: the median of 3 rounds of 15 runs ([2026-12-22-programs-5202bffa.json](results/2026-12-22-programs-5202bffa.json)).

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
| `json_read` | 10,000 orders into structs | **6.7** | 9.9 | 8.3 | 8.2 | 11.5 | 23.4 |
| `json_write` | 10,000 orders written | **4.9** | 6.0 | 5.7 | 5.8 | 7.7 | 10.6 |
| `json_twitter` | tweets | **13.4** | 21.1 | 15.1 | **12.8** | 22.1 | 50.5 |
| `json_citm` | a catalogue, indented | 11.1 | 16.4 | 11.5 | **10.3** | 17.5 | 39.9 |
| `json_canada` | numbers with fractions | 24.3 | 30.9 | **23.1** | **23.7** | 43.2 | 81.5 |
| `json_github` | API events | 13.8 | 16.6 | 11.6 | **9.0** | 18.4 | 38.5 |
| `json_gsoc` | long texts | 7.7 | 9.0 | 9.1 | **7.0** | 17.7 | 28.8 |
| `json_marine` | a 3D model, mostly numbers | **24.2** | 34.6 | 26.5 | 26.4 | 41.0 | 99.9 |
| `json_instruments` | small whole numbers | **13.8** | 24.4 | 15.5 | **13.2** | 19.5 | 55.8 |
| `json_random` | small objects | 20.4 | 33.7 | 23.0 | **16.5** | 35.9 | 81.5 |
| `json_fhir` | a patient's record, made up | 15.8 | 21.9 | 14.3 | **10.8** | 26.8 | 45.1 |
| `json_gosource` | a tree of Go's source | **23.6** | 37.3 | 27.8 | **22.6** | 35.0 | 83.4 |
| `json_unicode` | texts in many scripts | 5.4 | **4.6** | 6.4 | 5.7 | 5.7 | 24.8 |

Measured on 2026-12-22 at `5202bffa`: the median of 3 rounds of 15 runs ([2026-12-22-json-5202bffa.json](results/2026-12-22-json-5202bffa.json)).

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
| `fib` | function calls | **84.1** | 95.1 | 343.2 | 126.8 | 93.9 |
| `collatz` | a loop of arithmetic | **120.3** | 160.0 | 161.4 | 160.6 | 167.4 |
| `lists` | a linked list mapped, filtered, reversed | 25.5 | 26.5 | 184.4 | 119.7 | **14.3** |
| `arrays` | arrays built, mapped, filtered | **3.7** | 4.7 | 11.3 | 9.1 | 14.4 |
| `sieve` | an array changed in place | **4.6** | **4.6** | 5.6 | 12.4 | 7.6 |
| `trees` | allocating and freeing | 69.3 | 129.6 | 636.6 | 285.6 | **52.8** |
| `maps` | a map of numbers | 4.3 | **2.9** | 6.2 | 6.5 | 3.2 |
| `strings` | building and splitting text | **2.6** | 3.8 | 7.1 | 21.1 | 4.0 |
| `words` | words counted in a map | **3.0** | 3.2 | 10.2 | 13.8 | 4.2 |
| `results` | errors passed up with `?` | **1.6** | 1.8 | 10.2 | 7.0 | 7.5 |
| `sha256` | bit operations | 15.4 | **11.8** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **11.7** | 18.2 | 37.6 |  |  |
| `topk` | the nearest of 50,000 vectors | 17.4 | **15.7** | 27.6 |  |  |
| `routes` | an HTTP router, 203 routes | 5.2 | **4.4** |  |  |  |

Measured on 2026-12-22 at `5202bffa`: the median of 3 rounds of 15 runs ([2026-12-22-wasm-5202bffa.json](results/2026-12-22-wasm-5202bffa.json)).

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
