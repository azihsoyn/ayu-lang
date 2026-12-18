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

**About the name.** *Ayu* (鮎) is the sweetfish, a favorite of Japanese river anglers. Its
kanji combines 魚 ("fish") and 占 ("divination"). Legend says Empress Jingū cast a line and
read the outcome of a coming campaign from whether an ayu took the hook. Ayu aims to do the
same for programs: tell you how they will behave before you run them, by proving contracts,
checking capabilities and exploring thread interleavings. Ayu are also fiercely territorial,
like code that may only touch what its declared capabilities allow.

The compiler is written in Rust and emits Wasm binaries directly (no LLVM, no WAT step).
The syntax is provisional: Ayu is pre-alpha. It is written by AI agents, through pull
requests, CI and review; [an article on the site](https://ayu-lang.org/blog/introducing-ayu.html)
says why and how.

## Install

Ayu has no releases yet: it is built from source, with a recent stable Rust (`rustup update`).

```sh
git clone https://github.com/azihsoyn/ayu-lang && cd ayu-lang
cargo install --locked --path .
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

The [playground](https://ayu-lang.org/playground.html) runs Ayu in the browser, with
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

[The language at a glance](https://ayu-lang.org/language.html)
([docs/language.md](docs/language.md)) lists what Ayu has today, feature by feature, and
what it does not have yet. The [tour](https://ayu-lang.org/tour/01-hello.html) teaches it a
lesson at a time, and [SPEC.md](SPEC.md) is the full specification.

## How it works

The compiler is written in Rust and emits Wasm directly:

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
```

[How the compiler works](https://ayu-lang.org/internals.html)
([docs/internals.md](docs/internals.md)) says what each part of `src/` does.

## Performance

`cargo run --release -p ayu-bench` runs the programs in `bench/` and the same algorithms
in idiomatic Rust, and checks that they agree. On an arm64 laptop (21 runs, the median):

```text
benchmark      ayu run       rust    next to rust
trees          87.8 ms   242.0 ms    2.8x faster    allocation and reference counting
lists          35.8 ms    37.2 ms    the same       a linked list mapped, filtered, reversed
strings         3.5 ms     3.3 ms    1.1x slower    building and splitting text
words           3.8 ms     2.9 ms    1.3x slower    text counted in a Map with String keys
maps            4.2 ms     3.1 ms    1.4x slower    a hash table written in Ayu against HashMap
arrays          4.6 ms     3.3 ms    1.4x slower    push, map and a loop
fib            86.0 ms    56.9 ms    1.5x slower    calls and arithmetic
sha256         15.5 ms     9.7 ms    1.6x slower    bit operations on 32-bit words
routes          7.1 ms     4.2 ms    1.7x slower    an HTTP router: paths split and matched
results         2.5 ms     1.2 ms    2.0x slower    `?` through small functions
```

Allocating is faster than Rust and linked lists are level. Text, maps, arrays and calls
are within 1.5x; the rest are within 2x. The milestone is every program within about
1.5x of Rust: [bench/ROADMAP.md](bench/ROADMAP.md) says where each stands and why.

Against Go ([bench/README.md](bench/README.md)'s table), channels are level: unbuffered `pingpong` takes 2.6 ms in both, and a
`pipeline` of four workers 9.5 ms against 9.4 ms. Starting a task is about 3x behind
(10,000 tasks, 8.1 ms against 2.7 ms). Tasks are green threads that `ayu run` schedules on
[greent](https://github.com/azihsoyn/greent-wasmtime), a runtime on Wasmtime that runs
wasi-threads M:N, so a task that waits on a channel or on blocking I/O parks only itself, not
a thread of the operating system.
[bench/README.md](bench/README.md) has all the programs, Go next to them, what each
column measures, and how to compare two versions of the compiler.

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
