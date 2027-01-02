<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/ayu-dark.svg">
    <img src="assets/logo/ayu.svg" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu" width="480">
  </picture>
</p>

# Ayu

A functional, verification-oriented programming language that compiles to WebAssembly.
Its checks (contracts, overflow, array bounds) go to Z3 before the program runs: one that
can fail comes with the input that breaks it, and one that is not proved stays at run time.
A proved check is left out of the compiled code: always in the standard library, and in
yours with `--verify`. Tasks and channels are Go-style; `ayu run` and executables run
them as green threads on [greent](https://github.com/azihsoyn/greent-wasmtime).

**[ayu-lang.org](https://ayu-lang.org/)**: the documentation, a tour
of the language, and a playground that runs Ayu in the browser.

Built for enterprise SaaS: API contracts, settings, secrets and personal data are types, so
the mistakes that reach production logs and customers are compile errors.

**Changes come with evidence.** For each change, Ayu says what stayed the same (proved),
what differs and on which input, and how recorded runs behave on the new version, so a
change written by an AI agent can be reviewed by what it does, not only by reading its diff.

**About the name.** *Ayu* (鮎) is the sweetfish, a favorite of Japanese river anglers. Its
kanji combines 魚 ("fish") and 占 ("divination"). Legend says Empress Jingū cast a line and
read the outcome of a coming campaign from whether an ayu took the hook. Ayu aims to do the
same for programs: tell you how they will behave before you run them, by proving contracts,
checking capabilities and exploring thread interleavings. Ayu are also fiercely territorial,
like code that may only touch what its declared capabilities allow.

The compiler is written in Rust and emits Wasm binaries directly (no LLVM, no WAT step).
The syntax is provisional: Ayu is pre-alpha. It is written by AI agents, through pull
requests, CI and review; [an article on the site](https://ayu-lang.org/blog/introducing-ayu)
says why and how.

## Install

With [Homebrew](https://brew.sh), on macOS (Apple silicon) and Linux (x86-64 and arm64):

```sh
brew install azihsoyn/tap/ayu
```

These are alphas, made now and then from `main`. The newest Ayu, and Ayu on an Intel Mac,
is built from source, with a recent stable Rust (`rustup update`):

```sh
git clone https://github.com/azihsoyn/ayu-lang && cd ayu-lang
cargo install --locked --path .
```

In a clone of this repository, which has the examples:

```sh
ayu run examples/fib.ayu
```

`ayu check --verify` needs [Z3](https://github.com/Z3Prover/z3), as the `z3` command or
at the path in `AYU_SMT`. Any recent Z3 works. `tools/z3/install.sh` installs the version
the standard library's proofs are made with (macOS and Linux), checked against its
SHA-256:

```sh
export AYU_SMT="$(tools/z3/install.sh)/z3"
ayu check --verify examples/contracts.ayu
```

It proves the example's contracts but one, and shows the input that breaks it:
`` might trap: `*` overflows (fact), e.g. when n = 4611686018427387904 ``.

The [playground](https://ayu-lang.org/playground) runs Ayu in the browser, with
nothing to install.

## Example

What a function needs and promises is in its signature, and the compiler checks it before
the program runs:

```ayu
struct User { id: Int, email: PII[String] }

// Pure: no capabilities, so it can touch nothing outside, and the proof is over its body.
fn discount(total: Int, percent: Int) -> Int
  requires 0 <= total && total <= 1000000000000 && 0 <= percent && percent <= 100
  ensures result >= 0 && result <= total
  = total - total * percent / 100

// Logs are written only under a function that says `Log`; the email is `***` in the line.
fn checkout(user: User, total: Int where 0 <= total && total <= 1000000000000) -> Int with Log
{
  let paid = discount(total, 10)
  log_info(t"user ${user.id} (${user.email}) paid ${paid}")
  paid
}
```

```console
$ ayu check --verify shop.ayu      # proves `ensures` and that nothing overflows, with Z3
$ ayu caps shop.ayu                # what each function may touch: discount is pure
$ ayu run shop.ayu                 # build to Wasm and run
$ ayu test shop.ayu --explore 100  # tests, with threads in 100 deterministic schedules
```

Without the upper bound on `total`, `ayu check --verify` finds the input that breaks it:
`` might trap: `*` overflows (discount), e.g. when total = 232229573001455395, percent = 47 ``.

Unfinished code can be a typed hole (`?name`): the program still compiles, `ayu check`
says what the hole needs, and `ayu fill` has a model fill it until the contracts are
proved. `ayu diff HEAD` proves that a change to a pure function keeps its behavior, or
shows an input where it does not. Every program can be traced (OpenTelemetry, Perfetto, a
profile) without changing its source, and a run can be recorded and replayed exactly.

[examples/](https://github.com/azihsoyn/ayu-lang/tree/main/examples) has a program for each part of the language and the
standard library (HTTP servers, JSON, databases, channels, web pages), each saying at its
top how to run it.

## Language

[The language at a glance](https://ayu-lang.org/language)
([docs/language.md](docs/language.md)) lists what Ayu has today, feature by feature, and
what it does not have yet. The [tour](https://ayu-lang.org/tour/01-hello) teaches it a
lesson at a time, and [SPEC.md](SPEC.md) is the full specification.

## How it works

The compiler is written in Rust and emits Wasm directly:

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
```

[How the compiler works](https://ayu-lang.org/internals)
([docs/internals.md](docs/internals.md)) says what each part of `src/` does.

## Performance

`cargo run --release -p ayu-bench` runs the programs in `bench/` and the same algorithms
in idiomatic Rust, and checks that they agree. Some of them, in milliseconds on an arm64
laptop (less is faster, the fastest in bold; Rust with LTO and mimalloc):

<!-- bench programs rows=trees,csvcheck,strings,lists,arrays,words,maps,fib,sha256,routes,results entrants=ayu,rust,go -->

| benchmark | what it does | ayu (ms) | rust (ms) | go (ms) |
| --- | --- | ---: | ---: | ---: |
| `trees` | allocating and freeing | **61.7** | **62.8** | 90.0 |
| `csvcheck` | 100,000 CSV rows checked | 10.2 | 10.5 | **8.3** |
| `strings` | building and splitting text | **2.5** | **2.4** | 3.4 |
| `lists` | a linked list mapped, filtered, reversed | **14.1** | 15.5 | 30.7 |
| `arrays` | arrays built, mapped, filtered | **3.7** | 4.5 | 11.9 |
| `words` | words counted in a map | 2.8 | **2.1** | 2.8 |
| `maps` | a map of numbers | 4.1 | **2.9** | **2.8** |
| `fib` | function calls | 82.8 | **53.4** | 80.5 |
| `sha256` | bit operations | 14.5 | **9.6** |  |
| `routes` | an HTTP router, 203 routes | 4.7 | **3.3** |  |
| `results` | errors passed up with `?` | 1.5 | **1.2** | 3.5 |

Measured on 2026-12-31 at `a6f26b1a`: the median of 3 rounds of 15 runs ([2026-12-31-programs-a6f26b1a.json](bench/results/2026-12-31-programs-a6f26b1a.json)).

<!-- /bench -->

Rust is the fastest in most of them, and Ayu is within about 1.5x of it: the furthest,
function calls (`fib`) and `sha256`, take 1.5 times as long. The milestone is every program within about 1.5x of Rust: [bench/ROADMAP.md](bench/ROADMAP.md)
says where each stands and why.

Reading JSON takes less time than `serde_json`, simd-json and Go on all eleven files;
simdjson, in C++, takes about half of Ayu's time on most of them.
Starting a task takes 1.7 times as long as in Go. [bench/README.md](bench/README.md) has all the tables.
Tasks are green threads that `ayu run` schedules on
[greent](https://github.com/azihsoyn/greent-wasmtime), a runtime on Wasmtime that runs
wasi-threads M:N, so a task that waits on a channel or on blocking I/O parks only itself, not
a thread of the operating system.
[bench/NOTES.md](bench/NOTES.md) says how it is all measured, and how to compare two
versions of the compiler.

## Development

```sh
cargo test
cargo test -p ayu-bench   # the benchmarks agree with their Rust versions
```

## Design

The target design lives in [SPEC.md](SPEC.md): an expression-based, functional language with ADTs and
pattern matching, Go-style `spawn`/channels compiled to wasi-threads (run M:N by `ayu run` on greent, or 1:1 on another wasi-threads host),
reference-counted shared memory, SMT-checked contracts, and C/Rust interop. The code in `src/` implements
much of it: SPEC §14, the roadmap, says what is done and what remains, and a section or a
sentence marked *(later)* or *(planned)* is not built yet. [ROADMAP.md](ROADMAP.md) is the
other roadmap: what stands between Ayu and other people using it.

Bytes are checked to be UTF-8 by the algorithm of John Keiser and Daniel Lemire,
[Validating UTF-8 In Less Than One Instruction Per Byte](https://arxiv.org/abs/2010.03090).
White space is told sixteen bytes at a time the way
[simdjson](https://github.com/simdjson/simdjson) does, by a table of each byte's low half.
A large JSON value that a derived type skips is checked by the host with simdjson's first
pass, from Geoff Langdale and Daniel Lemire,
[Parsing Gigabytes of JSON per Second](https://arxiv.org/abs/1902.08318)
(`src/runtime/jsonskip.rs`), and its UTF-8 by the
[simdutf8](https://github.com/rusticstuff/simdutf8) crate (MIT or Apache-2.0).
A `Map` is searched eight slots at a time by a byte of each entry's hash, the scheme of
Abseil's [Swiss tables](https://abseil.io/about/design/swisstables) and Rust's
[hashbrown](https://github.com/rust-lang/hashbrown), written in Ayu from their description
with a word in place of a vector (`src/prelude/17-map.ayu`).
The user's name for a Postgres connection that gives none is found as the
[whoami](https://github.com/ardaku/whoami) crate finds it (Apache-2.0, BSL-1.0 or MIT),
in `tools/whoami`, which has that one function of it.

## License

Ayu is licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the
[MIT License](LICENSE-MIT), at your option.

A program compiled by Ayu carries code of the compiler's own (the prelude, the standard
packages, the runtime's generated code); that code, in the compiled program, is under
whatever terms the program's author chooses, without those licenses' notices. See
[COPYRIGHT](COPYRIGHT).

Unless you say otherwise, any contribution you submit for inclusion in Ayu, as defined
in the Apache License, Version 2.0, is licensed as above, without any additional terms or
conditions.
