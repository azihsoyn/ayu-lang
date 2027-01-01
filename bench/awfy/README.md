# Are We Fast Yet

Four of the benchmarks of Stefan Marr's
[Are We Fast Yet](https://github.com/smarr/are-we-fast-yet), which compares compilers by
programs that do the same work in the same way in each language, written in Ayu after the
JavaScript of commit `18be356`.

Times are in milliseconds, and less is faster. The fastest of each row is in **bold**, and so
is one within 5% of it.

| program | what it does | Ayu | Lyren | Rust, tuned | Rust | C++ | Go |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [`json`](programs/json.ayu) | parses a text of 25,820 bytes, 100 times | 32.8 | **14.1** | 16.4 | 19.7 | 28.5 | 24.3 |
| [`nbody`](programs/nbody.ayu) | the sun and four planets, 250,000 steps | 35.6 | 17.9 | **14.8** | **14.7** | 17.1 | 24.0 |
| [`havlak`](programs/havlak.ayu) | the loops of a control flow graph | 52.1 | 28.0 | **24.8** | 33.6 | 57.0 | 75.6 |
| [`storage`](programs/storage.ayu) | builds a tree of arrays, 1,000 times | 138.5 | **48.9** | 63.6 | 120.3 | 139.6 | 164.8 |

Measured on 2027-01-02 with Ayu at `22907e5b`, on an arm64 laptop (Apple M5 Pro) that other
work was also using (a load of about 7 on 18 cores): the median of 15 runs of whole
processes, the languages in turn.

## How to read it

- **The start of the process is in every time.** An Ayu program that does nothing takes
  8.3 ms, which is a good part of the shorter ones. The tables of [the other
  benchmarks](../README.md) do not count it, so their times are not to be compared with these.
- **Rust is there twice.** "Rust, tuned" is built as in the other tables, with link-time
  optimization and mimalloc; "Rust" is what `rustc -C opt-level=3` gives.
- **Ayu runs as Wasm**, compiled ahead of time into an executable. The others are native
  programs.
- **The programs are not the same to the letter.** Ayu has values where the original has
  objects with identity, so blocks and loops in `havlak` name each other by their place in an
  array. `nbody` keeps the bodies in an array and writes their fields in place. In `json` the
  parser is a value that each step gives back, and a string cut out of the text is checked to
  be UTF-8 again. Lyren's programs, too, lay out their data in their own way in places.
- Ayu's compiler was improved on these four programs (writes to the fields of structs and of
  array elements, and arrays with empty places), so they say less about other programs than
  ones it has not seen.

## What was built

| language | compiler | from |
| --- | --- | --- |
| Ayu | `ayu build --exe`, with `ayu-runner` built by the `runner` profile | [programs/](programs) |
| Lyren | commit `cd6105d9` | its own `.x/bench/awfy` |
| Rust, tuned | rustc 1.100.1, `opt-level = 3`, `lto = true`, `codegen-units = 1`, mimalloc | the ports in [Lyren's repository](https://github.com/lyren-lang/lyren), with mimalloc added |
| Rust | rustc 1.100.1, `-C opt-level=3`, the system's allocator | the same ports |
| C++ | Apple clang 21.0.0, `-O3 -ffp-contract=off -std=c++17` | the original |
| Go | Go 1.26.1 | the ports in Lyren's repository, which ask for 1.27 |

`nbody` in Go was built with `-gcflags=all=-d=fmahash=n`, so that it does not join a
multiplication and an addition into one instruction: the others do not, and the result is
checked to the last digit.

Each program checks its result as the original does, and ends with a code other than 0 at a
wrong one:

```sh
ayu build bench/awfy/programs/json.ayu --exe -o json
time ./json
```

Each file stays under the license of its original: see [LICENSE.txt](LICENSE.txt).
