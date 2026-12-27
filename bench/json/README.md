# JSON

Reading and writing JSON in Ayu (`std/json`), Rust (serde_json, and simd-json), C++ (simdjson), JavaScript
(Node's `JSON`) and Go (`encoding/json/v2`). The results are in
[../README.md](../README.md#json).

## Running them

```sh
bench/json/run.sh                 # everything: about what README.md's table is made of
bench/json/run.sh --quick         # one round of 3 runs, for a first look
bench/json/run.sh json_twitter    # some of them
bench/json/run.sh --save out.json # every time of every run, for tools
bench/json/run.sh --keep          # the same, kept in bench/results for the site
```

It needs `cargo` and `python3`; `node`, `go` and simdjson (a C++ compiler) are left out if they are not installed. The
script fetches the files (checking each one's SHA-256), builds the programs, gives each
language its turn in each round, fails if two of them give different results, and prints the
table with the versions and the machine it ran on. The libraries' versions are those of the
`Cargo.lock` files and of [go.mod](langs/go/go.mod) (an older `go` fetches that version);
it says so if Node or Rust is another version than the one the table was measured with.

| directory | what it has |
| --- | --- |
| [langs/ayu](langs/ayu) | the Ayu programs, run by `ayu-bench` ([../src/main.rs](../src/main.rs)), and with `--doc` the files read into a `json.Doc` |
| [langs/rust-serde](langs/rust-serde) | Rust with serde_json |
| [langs/rust-simd-json](langs/rust-simd-json) | Rust with simd-json |
| [langs/cpp-simdjson](langs/cpp-simdjson) | C++ with simdjson, its DOM and its On-Demand front end; [build.sh](langs/cpp-simdjson/build.sh) fetches its release and builds it |
| [langs/node](langs/node) | JavaScript |
| [langs/go](langs/go) | Go |
| [data](data) | the files they read, once [fetch.sh](data/fetch.sh) has fetched them |

Each program prints a line for each benchmark: its name, its result, and the time of each
run in nanoseconds. Times are taken inside the program, so starting a process or a virtual
machine is not in them.

`--save` writes one JSON object: the date, the commit (which is Ayu's version), the machine,
the other versions, the `entrants` (what is compared, each with an `id` that does not
change, and a `note` where it does something else than the others), and for each benchmark
its `result`, the `bytes` of JSON one run reads or writes, and for each entrant the median
and every run of every round, in nanoseconds. Where there is no time, `missing` says why.
`--keep` writes it to [../results](../results.py), a file for each measurement, and lists it in
`index.json` there, newest first. It wants a whole measurement of a commit: no names, no
`--quick` and nothing uncommitted.

## The benchmarks

| benchmark | what it does | against |
| --- | --- | --- |
| `json_read` | `std/json` reading 10,000 orders (about 730 KB, the shape of [frontend/](../frontend)'s orders page) into a struct that derives `Json`, 10 times | against `serde_json` into a struct that derives `Deserialize`; the others are Go (`encoding/json/v2`) and JavaScript (`JSON.parse` on Node), which makes plain objects of the text |
| `json_write` | the same orders written with `json.write`, 10 times | against `serde_json::to_string`, `json.Marshal` and `JSON.stringify` |
| `json_twitter`, `json_citm`, `json_canada`, `json_github`, `json_gsoc`, `json_marine`, `json_instruments`, `json_random`, `json_fhir`, `json_gosource`, `json_unicode` | [json_value.ayu](langs/ayu/json_value.ayu): one of the JSON files below read with `json.parse` into a `json.Value` (a tree of any JSON), 20 MB's worth of times over, each tree counted: one for each value, and the bytes of each string and key | against `serde_json::Value`, simd-json's trees, simdjson's DOM and On-Demand, `encoding/json/v2` into `any`, and `JSON.parse`. These are the files other JSON libraries are measured with, and unlike the orders, they nest, mix numbers with fractions, and hold text that is not ASCII |

The column `ayu json.Doc` reads the same files with [json_doc.ayu](langs/ayu/json_doc.ayu)
(`ayu-bench --doc`): `json.index` reads each into a `json.Doc`, which makes no tree, and the
count is made at its places. The others all make a tree (simd-json's borrowed one keeps
its strings in the text), so this column is what a program gains by not making one, not
the same work done faster. Its result is the same number as the others'.

To measure how much of the time goes to navigating the tree, compare
`--doc` with [a linear scan](langs/ayu/json_doc_linear.ayu) of the same
`Doc`. Both times include indexing. The scan relies on the internal tape
layout and ignores parent boundaries. It is only for this experiment and
stays out of the comparison table. With the files fetched, run from the
repository root. The second command checks that the counts agree.

```sh
cargo run --release -p ayu-bench -- --doc --save target/json-doc
cargo run --release -p ayu-bench -- --doc-linear --compare target/json-doc
```

## How they are written

Each is the plain use of its library, as
[kostya/benchmarks](https://github.com/kostya/benchmarks) asks: what its documentation shows.
`std/json` itself is tuned by hand, as simd-json is, and it was tuned on the files measured
here but the last three. A faster way to write one of them is a welcome change.

- The JSON programs follow [serde-rs/json-benchmark](https://github.com/serde-rs/json-benchmark),
  by serde_json's author, in two things. Every Rust version allocates with a general
  allocator made to be fast (there jemalloc, here mimalloc), not with the system's, which
  simd-json's readme advises too. And the copy of the text that simd-json needs, since it
  writes into what it reads, is not in its time.
- Rust is built with link-time optimization and one codegen unit, as kostya/benchmarks
  does.
- Go's JSON is `encoding/json/v2`, which Go has from 1.27 on ([go.mod](langs/go/go.mod)
  names the version, and an older `go` fetches it). It reads these files in about half the
  time that `encoding/json` took in Go 1.26, and writes `json_write` about a quarter slower.
- On Node, the count of a tree adds up the strings' lengths as JavaScript has them. The
  count in bytes, which the other languages return, is made once, outside the time.

## The files

The `json_value` benchmarks read the files that [nativejson-benchmark](https://github.com/miloyip/nativejson-benchmark),
[serde-rs/json-benchmark](https://github.com/serde-rs/json-benchmark),
[simdjson](https://github.com/simdjson/simdjson) and
[jsonbench](https://github.com/go-json-experiment/jsonbench) measure their parsers with. They are not in
this repository, since their text is other people's: [data/fetch.sh](data/fetch.sh) fetches
each from a pinned commit and checks its SHA-256, and a benchmark whose file is
not there is left out.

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

simd-json ([langs/rust-simd-json](langs/rust-simd-json)) is a port of
[simdjson](https://github.com/simdjson/simdjson), which finds the structure of the text
with SIMD before it reads it. simdjson itself ([langs/cpp-simdjson](langs/cpp-simdjson),
Apache 2.0 or MIT, its single-header release fetched by version and SHA-256) is measured
two ways, on the files only: its DOM, a tree kept in one parser that is used again for each
text, and On-Demand, which makes no tree and reads each value where it is in the text as
the count asks for it (every number and literal is read, so the whole text is checked). A
tree of its DOM is of use only until the parser reads the next text, so it does less than
the others, which each make a tree of their own; it is in the table as the fastest there is
to aim at.

The JSON programs are measured with the standard packages' proofs (`ayu.proofs`, SPEC
§13.10) up to date. While they are stale, the checks they prove away stay in, and
`std/json` is slower.
