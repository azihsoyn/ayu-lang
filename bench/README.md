# Benchmarks

The same algorithm in Ayu and in other languages, each checked to give the same result.

**How to read the tables:** times are in milliseconds, and less is faster. The last column
says how Ayu's time compares with the column right after Ayu's. An empty cell means that
the program is not written in that language.

Measured on 2026-12-19 on an arm64 laptop, each time the median of several rounds. Ayu always
runs as Wasm; the other languages run as native programs, except in the last table.
[NOTES.md](NOTES.md) says how it is measured, what each program does, and why some are
behind.

## Programs

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | ayu next to rust |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `fib` | function calls | 83.4 | 53.9 | 80.8 | 55.2 | 1.5x slower |
| `collatz` | a loop of arithmetic | 145.2 | 92.0 | 140.0 | 91.8 | 1.6x slower |
| `lists` | a linked list mapped, filtered, reversed | 34.4 | 35.5 | 32.5 | 25.9 | the same |
| `arrays` | arrays built, mapped, filtered | 3.9 | 3.6 | 7.4 | 4.8 | 1.1x slower |
| `sieve` | an array changed in place | 4.1 | 4.4 | 3.4 | 3.5 | 1.1x faster |
| `trees` | allocating and freeing | 79.5 | 233.0 | 116.8 | 87.4 | 2.9x faster |
| `maps` | a map of numbers | 4.2 | 3.0 | 2.8 | 3.7 | 1.4x slower |
| `strings` | building and splitting text | 2.9 | 3.2 | 3.3 | 5.1 | 1.1x faster |
| `words` | words counted in a map | 3.3 | 2.8 | 2.7 | 4.7 | 1.2x slower |
| `results` | errors passed up with `?` | 2.5 | 1.2 | 3.5 | 1.1 | 2.1x slower |
| `sha256` | bit operations | 15.3 | 10.4 |  |  | 1.5x slower |
| `csvcheck` | 100,000 CSV rows checked | 11.9 | 15.1 | 18.8 |  | 1.3x faster |
| `topk` | the nearest of 50,000 vectors | 16.1 | 12.6 | 17.0 |  | 1.3x slower |
| `routes` | an HTTP router, 203 routes | 8.0 | 4.1 |  |  | 2.0x slower |

## JSON

Reading and writing with `std/json`, next to Rust's `serde_json` and simd-json, `JSON.parse`
on Node, and Go's `encoding/json/v2`. `simd-json owned` copies the strings out of the text, as
Ayu does; `simd-json borrowed` leaves them in it, so the text has to be kept. It also writes
into the text, and the copy made for that is not in its time. `std/json` was tuned on
these files, except the last three.

| benchmark | what it does | ayu (ms) | serde_json (ms) | simd-json owned (ms) | simd-json borrowed (ms) | node (ms) | go (ms) | ayu next to serde_json |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `json_read` | 10,000 orders into structs | 7.3 | 11.1 | 8.6 | 8.6 | 11.1 | 48.4 | 1.5x faster |
| `json_write` | 10,000 orders written | 5.2 | 6.2 | 5.9 | 5.9 | 7.8 | 8.4 | 1.2x faster |
| `json_twitter` | tweets | 17.1 | 29.3 | 21.9 | 12.6 | 30.0 | 93.7 | 1.7x faster |
| `json_citm` | a catalogue, indented | 15.2 | 21.1 | 17.1 | 13.2 | 21.6 | 93.5 | 1.4x faster |
| `json_canada` | numbers with fractions | 29.0 | 33.8 | 30.1 | 30.3 | 42.8 | 122.5 | 1.2x faster |
| `json_github` | API events | 17.1 | 23.3 | 17.6 | 9.9 | 26.6 | 82.8 | 1.4x faster |
| `json_gsoc` | long texts | 10.0 | 12.1 | 11.6 | 7.5 | 20.2 | 74.2 | 1.2x faster |
| `json_marine` | a 3D model, mostly numbers | 29.2 | 38.2 | 30.1 | 27.5 | 44.0 | 148.6 | 1.3x faster |
| `json_instruments` | small whole numbers | 17.9 | 31.8 | 22.6 | 14.5 | 27.6 | 99.8 | 1.8x faster |
| `json_random` | small objects | 32.0 | 48.6 | 36.6 | 18.8 | 55.0 | 118.8 | 1.5x faster |

## Tasks and channels

The only table where Ayu's tasks run on
[greent](https://github.com/azihsoyn/greent-wasmtime)'s scheduler. The other tables have
programs without tasks, which run directly on the Wasmtime that greent is built on.

| benchmark | what it does | ayu (ms) | go (ms) | ayu on OS threads (ms) | ayu next to go |
| --- | --- | ---: | ---: | ---: | --- |
| `pingpong` | an unbuffered channel | 1.8 | 4.3 | 698.5 | 2.4x faster |
| `spawn` | 10,000 tasks started and joined | 4.4 | 2.5 | 265.1 | 1.8x slower |
| `pipeline` | a channel shared by 4 workers | 9.7 | 9.5 | 117.8 | the same |
| `parallel` | `fib` in 8 tasks | 24.1 | 19.9 | 31.7 | 1.2x slower |

Go's `pingpong` varied between the day's rounds, 2.5 to 4.9 ms; Ayu's took 1.7 to 2.0.

## Everything as Wasm

The other languages compiled to Wasm too, and run by the `wasmtime` command, so that the
engines are nearly the same. MoonBit's wasm-gc runs on V8.

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) | moonbit (ms) | moonbit wasm-gc, on V8 (ms) | ayu next to rust |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| `fib` | function calls | 83.4 | 92.5 | 338.1 | 122.4 | 94.0 | 1.1x faster |
| `collatz` | a loop of arithmetic | 145.2 | 157.5 | 169.8 | 156.0 | 141.0 | 1.1x faster |
| `lists` | a linked list mapped, filtered, reversed | 34.4 | 34.8 | 200.3 | 89.8 | 26.1 | the same |
| `arrays` | arrays built, mapped, filtered | 3.9 | 4.0 | 11.7 | 9.0 | 13.0 | the same |
| `sieve` | an array changed in place | 4.1 | 4.1 | 5.8 | 10.2 | 7.6 | the same |
| `trees` | allocating and freeing | 79.5 | 309.8 | 722.8 | 226.2 | 74.9 | 3.9x faster |
| `maps` | a map of numbers | 4.2 | 3.0 | 6.4 | 6.4 | 3.2 | 1.4x slower |
| `strings` | building and splitting text | 2.9 | 5.5 | 6.7 | 20.3 | 5.0 | 1.9x faster |
| `words` | words counted in a map | 3.3 | 3.5 | 9.6 | 14.1 | 5.5 | 1.1x faster |
| `results` | errors passed up with `?` | 2.5 | 1.8 | 9.9 | 7.0 | 9.4 | 1.4x slower |
| `sha256` | bit operations | 15.3 |  |  |  |  |  |
| `csvcheck` | 100,000 CSV rows checked | 11.9 |  | 98.0 |  |  |  |
| `topk` | the nearest of 50,000 vectors | 16.1 |  | 29.0 |  |  |  |
| `routes` | an HTTP router, 203 routes | 8.0 |  |  |  |  |  |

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
python3 bench/other/compare.py        # the tables of programs, JSON and Wasm
python3 bench/concurrent/compare.py   # the table of tasks and channels
```
