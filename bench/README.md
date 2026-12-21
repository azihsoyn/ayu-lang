# Benchmarks

The same algorithm in Ayu and in other languages, each checked to give the same result.

**How to read the tables:** times are in milliseconds, and less is faster. The fastest of
each row is in **bold**, and so is one within 5% of it. An empty cell means that the
program is not written in that language.

Measured on 2026-12-20 (the JSON table on 2026-12-21) on an arm64 laptop, each time the median of several rounds. Ayu always
runs as Wasm; the other languages run as native programs, except in the last table. Rust is
built with LTO (link-time optimization, `lto = true`) and, but for Wasm, allocates with mimalloc.
[NOTES.md](NOTES.md) says how it is measured, what each program does, and why some are
behind.

## Programs

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| `fib` | function calls | 83.2 | **52.6** | 78.1 | **52.4** |
| `collatz` | a loop of arithmetic | 142.8 | **89.9** | 135.1 | **90.0** |
| `lists` | a linked list mapped, filtered, reversed | 25.6 | **15.1** | 29.9 | 26.9 |
| `arrays` | arrays built, mapped, filtered | **3.9** | 4.5 | 12.5 | 4.5 |
| `sieve` | an array changed in place | 4.1 | **2.6** | 3.4 | 3.2 |
| `trees` | allocating and freeing | 75.2 | **61.5** | 89.0 | 83.5 |
| `maps` | a map of numbers | 4.1 | **2.8** | **2.7** | 3.2 |
| `strings` | building and splitting text | 2.7 | **2.4** | 3.3 | 4.6 |
| `words` | words counted in a map | 3.0 | **2.1** | 2.7 | 3.7 |
| `results` | errors passed up with `?` | 2.4 | 1.2 | 3.5 | **1.1** |
| `sha256` | bit operations | 14.6 | **9.6** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 11.6 | 10.3 | **8.3** |  |
| `topk` | the nearest of 50,000 vectors | 15.9 | **12.3** | 16.8 |  |
| `routes` | an HTTP router, 203 routes | 5.1 | **3.0** |  |  |

## JSON

Reading and writing with `std/json`, next to Rust's `serde_json` and simd-json, `JSON.parse`
on Node, and Go's `encoding/json/v2`. `simd-json owned` copies the strings out of the text, as
Ayu does; `simd-json borrowed` leaves them in it, so the text has to be kept. It also writes
into the text, and the copy made for that is not in its time. `std/json` was tuned on
these files, except the last three.

Among those that copy the strings, Ayu is the fastest with structs (`json_read` and
`json_write`). Reading any JSON into a tree, it is ahead of simd-json on seven files, level
on one and up to 1.2x behind on the other three; it is ahead of `serde_json` on ten and
behind on one. [json/](json/README.md) has the programs, and one command
that runs them all.

| benchmark | what it does | ayu (ms) | serde_json (ms) | simd-json owned (ms) | simd-json borrowed (ms) | node (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `json_read` | 10,000 orders into structs | **6.8** | 9.8 | 8.0 | 8.0 | 11.1 | 22.8 |
| `json_write` | 10,000 orders written | **5.1** | 5.7 | 5.6 | 5.5 | 7.6 | 10.6 |
| `json_twitter` | tweets | 14.1 | 20.4 | 14.8 | **12.5** | 21.0 | 48.6 |
| `json_citm` | a catalogue, indented | 11.5 | 15.7 | 11.3 | **9.9** | 16.8 | 38.0 |
| `json_canada` | numbers with fractions | 25.4 | 29.6 | **22.3** | **22.5** | 42.3 | 77.2 |
| `json_github` | API events | 13.8 | 16.2 | 11.4 | **8.7** | 18.1 | 37.6 |
| `json_gsoc` | long texts | 8.0 | 8.7 | 8.7 | **6.8** | 16.4 | 28.7 |
| `json_marine` | a 3D model, mostly numbers | **24.1** | 32.7 | **25.1** | 25.5 | 39.5 | 94.6 |
| `json_instruments` | small whole numbers | 14.1 | 23.5 | 15.1 | **13.0** | 19.3 | 54.6 |
| `json_random` | small objects | 21.5 | 32.7 | 22.5 | **16.0** | 35.0 | 78.6 |
| `json_fhir` | a patient's record, made up | 16.0 | 20.2 | 14.0 | **10.3** | 26.1 | 43.8 |
| `json_gosource` | a tree of Go's source | 24.2 | 36.8 | 27.2 | **21.3** | 34.8 | 80.5 |
| `json_unicode` | texts in many scripts | 5.4 | **4.5** | 6.4 | 5.6 | 5.6 | 23.8 |

## Tasks and channels

The only table where Ayu's tasks run on
[greent](https://github.com/azihsoyn/greent-wasmtime)'s scheduler. The other tables have
programs without tasks, which run directly on the Wasmtime that greent is built on.

| benchmark | what it does | ayu (ms) | go (ms) | ayu on OS threads (ms) |
| --- | --- | ---: | ---: | ---: |
| `pingpong` | an unbuffered channel | **1.8** | 4.5 | 677.1 |
| `spawn` | 10,000 tasks started and joined | 4.1 | **2.4** | 258.3 |
| `pipeline` | a channel shared by 4 workers | **9.5** | **9.9** | 110.1 |
| `parallel` | `fib` in 8 tasks | 24.0 | **20.1** | 31.5 |

Two varied between the rounds: Go's `pingpong` took 2.8 to 4.5 ms, and Ayu's `pipeline`
7.6 to 10.3.

## Everything as Wasm

The other languages compiled to Wasm too, and run by the `wasmtime` command, so that the
engines are nearly the same. MoonBit's wasm-gc runs on V8.

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | moonbit wasm-gc, on V8 (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | function calls | **83.2** | 89.9 | 329.6 | 120.3 | **87.1** |
| `collatz` | a loop of arithmetic | **142.8** | 154.1 | 163.9 | 154.2 | 158.2 |
| `lists` | a linked list mapped, filtered, reversed | 25.6 | 25.3 | 176.8 | 116.2 | **13.4** |
| `arrays` | arrays built, mapped, filtered | **3.9** | 4.5 | 11.4 | 8.8 | 12.6 |
| `sieve` | an array changed in place | **4.1** | **4.2** | 5.4 | 11.6 | 6.8 |
| `trees` | allocating and freeing | 75.2 | 124.2 | 613.7 | 272.8 | **50.0** |
| `maps` | a map of numbers | 4.1 | **2.8** | 5.9 | 6.1 | 3.1 |
| `strings` | building and splitting text | **2.7** | 3.7 | 6.7 | 20.2 | 3.9 |
| `words` | words counted in a map | **3.0** | **3.1** | 9.9 | 13.3 | 3.8 |
| `results` | errors passed up with `?` | 2.4 | **1.7** | 9.7 | 6.9 | 7.1 |
| `sha256` | bit operations | 14.6 | **11.1** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **11.6** | 17.5 | 35.7 |  |  |
| `topk` | the nearest of 50,000 vectors | 15.9 | **15.0** | 28.3 |  |  |
| `routes` | an HTTP router, 203 routes | 5.1 | **4.2** |  |  |  |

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
