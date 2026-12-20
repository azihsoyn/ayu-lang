# Benchmarks

The same algorithm in Ayu and in other languages, each checked to give the same result.

**How to read the tables:** times are in milliseconds, and less is faster. The fastest of
each row is in **bold**, and so is one within 5% of it. An empty cell means that the
program is not written in that language.

Measured on 2026-12-20 on an arm64 laptop, each time the median of several rounds. Ayu always
runs as Wasm; the other languages run as native programs, except in the last table. Rust is
built with LTO (link-time optimization, `lto = true`) and, but for Wasm, allocates with mimalloc.
[NOTES.md](NOTES.md) says how it is measured, what each program does, and why some are
behind.

## Programs

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) |
| --- | --- | ---: | ---: | ---: | ---: |
| `fib` | function calls | 82.5 | **53.9** | 81.6 | **55.7** |
| `collatz` | a loop of arithmetic | 147.9 | **90.9** | 140.5 | **93.1** |
| `lists` | a linked list mapped, filtered, reversed | 33.9 | **15.9** | 24.0 | 28.2 |
| `arrays` | arrays built, mapped, filtered | **4.0** | 4.6 | 7.1 | 4.9 |
| `sieve` | an array changed in place | 4.2 | **2.5** | 3.5 | 3.3 |
| `trees` | allocating and freeing | 78.9 | **64.5** | 85.7 | 86.0 |
| `maps` | a map of numbers | 4.3 | 2.9 | **2.7** | 3.3 |
| `strings` | building and splitting text | 2.8 | **2.5** | 3.3 | 4.6 |
| `words` | words counted in a map | 3.1 | **2.2** | 2.7 | 3.7 |
| `results` | errors passed up with `?` | 2.5 | 1.2 | 3.5 | **1.1** |
| `sha256` | bit operations | 15.8 | **9.8** |  |  |
| `csvcheck` | 100,000 CSV rows checked | 11.6 | 10.9 | **8.1** |  |
| `topk` | the nearest of 50,000 vectors | 16.8 | **13.0** | 17.6 |  |
| `routes` | an HTTP router, 203 routes | 7.6 | **3.2** |  |  |

## JSON

Reading and writing with `std/json`, next to Rust's `serde_json` and simd-json, `JSON.parse`
on Node, and Go's `encoding/json/v2`. `simd-json owned` copies the strings out of the text, as
Ayu does; `simd-json borrowed` leaves them in it, so the text has to be kept. It also writes
into the text, and the copy made for that is not in its time. `std/json` was tuned on
these files, except the last three.

Among those that copy the strings, Ayu is the fastest with structs (`json_read` and
`json_write`). Reading any JSON into a tree, it is level with simd-json or up to a third
behind it, and ahead of `serde_json` on all but two files. [json/](json/README.md) has the
programs, and one command that runs them all.

| benchmark | what it does | ayu (ms) | serde_json (ms) | simd-json owned (ms) | simd-json borrowed (ms) | node (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `json_read` | 10,000 orders into structs | **6.8** | 9.9 | 8.2 | 8.1 | 11.2 | 22.9 |
| `json_write` | 10,000 orders written | **5.2** | 5.8 | 5.8 | 5.8 | 7.8 | 10.4 |
| `json_twitter` | tweets | 15.5 | 20.6 | 14.9 | **12.8** | 21.7 | 49.0 |
| `json_citm` | a catalogue, indented | 14.1 | 16.0 | 11.3 | **10.1** | 17.4 | 37.7 |
| `json_canada` | numbers with fractions | 28.4 | 30.1 | **22.5** | **22.6** | 42.9 | 79.8 |
| `json_github` | API events | 14.7 | 16.4 | 11.3 | **8.9** | 18.4 | 37.9 |
| `json_gsoc` | long texts | 8.9 | 8.8 | 8.9 | **6.9** | 16.7 | 28.2 |
| `json_marine` | a 3D model, mostly numbers | 26.9 | 33.4 | **25.8** | **25.1** | 40.4 | 95.3 |
| `json_instruments` | small whole numbers | 16.1 | 23.9 | 15.1 | **13.1** | 19.5 | 54.8 |
| `json_random` | small objects | 24.4 | 33.0 | 22.2 | **16.2** | 35.3 | 79.2 |
| `json_fhir` | a patient's record, made up | 18.6 | 20.9 | 13.9 | **10.6** | 26.4 | 43.7 |
| `json_gosource` | a tree of Go's source | 29.0 | 36.4 | 26.8 | **22.4** | 34.8 | 81.5 |
| `json_unicode` | texts in many scripts | 5.7 | **4.6** | 6.3 | 5.7 | 5.8 | 24.3 |

## Tasks and channels

The only table where Ayu's tasks run on
[greent](https://github.com/azihsoyn/greent-wasmtime)'s scheduler. The other tables have
programs without tasks, which run directly on the Wasmtime that greent is built on.

| benchmark | what it does | ayu (ms) | go (ms) | ayu on OS threads (ms) |
| --- | --- | ---: | ---: | ---: |
| `pingpong` | an unbuffered channel | **1.9** | 4.3 | 704.9 |
| `spawn` | 10,000 tasks started and joined | 4.6 | **2.4** | 270.0 |
| `pipeline` | a channel shared by 4 workers | **9.5** | 10.4 | 118.1 |
| `parallel` | `fib` in 8 tasks | 24.3 | **19.9** | 31.4 |

Go's `pingpong` varied between the day's rounds, 3.4 to 4.7 ms; Ayu's took 1.7 to 2.1.

## Everything as Wasm

The other languages compiled to Wasm too, and run by the `wasmtime` command, so that the
engines are nearly the same. MoonBit's wasm-gc runs on V8.

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | moonbit wasm-gc, on V8 (ms) |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | function calls | **82.5** | 93.8 | 336.3 | 124.5 | 91.4 |
| `collatz` | a loop of arithmetic | **147.9** | 159.4 | 163.4 | 156.9 | 160.3 |
| `lists` | a linked list mapped, filtered, reversed | 33.9 | 26.8 | 179.0 | 119.6 | **13.9** |
| `arrays` | arrays built, mapped, filtered | **4.0** | 4.8 | 12.2 | 9.0 | 13.1 |
| `sieve` | an array changed in place | **4.2** | **4.4** | 5.9 | 12.1 | 7.2 |
| `trees` | allocating and freeing | 78.9 | 129.9 | 623.1 | 283.3 | **50.9** |
| `maps` | a map of numbers | 4.3 | **2.9** | 6.4 | 6.4 | 3.2 |
| `strings` | building and splitting text | **2.8** | 3.8 | 6.9 | 20.8 | 3.9 |
| `words` | words counted in a map | **3.1** | **3.2** | 10.3 | 13.7 | 4.0 |
| `results` | errors passed up with `?` | 2.5 | **1.8** | 9.8 | 7.1 | 7.2 |
| `sha256` | bit operations | 15.8 | **11.6** |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | **11.6** | 17.8 | 37.4 |  |  |
| `topk` | the nearest of 50,000 vectors | 16.8 | **15.4** | 26.2 |  |  |
| `routes` | an HTTP router, 203 routes | 7.6 | **4.3** |  |  |  |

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
