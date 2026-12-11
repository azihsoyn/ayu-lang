<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/ayu-dark.svg">
    <img src="assets/logo/ayu.svg" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu" width="480">
  </picture>
</p>

# Ayu

A functional, verification-oriented programming language that compiles to WebAssembly, with
Go-style concurrency on Wasm threads.

**[azihsoyn.github.io/ayu-lang](https://azihsoyn.github.io/ayu-lang/)**: the documentation, a tour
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
The syntax is provisional.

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
fn checkout(user: User, total: Int) -> Int with Log
  requires 0 <= total && total <= 1000000000000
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
`might trap: '*' overflows (discount), e.g. when total = 232229573001455395, percent = 47`.

Unfinished code can be a typed hole (`?name`): the program still compiles, `ayu check`
says what the hole needs, and `ayu fill` has a model fill it until the contracts are
proved. `ayu diff HEAD` proves that a change to a pure function keeps its behavior, or
shows an input where it does not. Every program can be traced (OpenTelemetry, Perfetto, a
profile) without changing its source, and a run can be recorded and replayed exactly.

[examples/](https://github.com/azihsoyn/ayu-lang/tree/main/examples) has a program for each part of the language and the
standard library (HTTP servers, JSON, databases, channels, web pages), each saying at its
top how to run it.

## Language

[The language at a glance](https://azihsoyn.github.io/ayu-lang/language.html)
([docs/language.md](docs/language.md)) lists what Ayu has today, feature by feature, and
what it does not have yet. The [tour](https://azihsoyn.github.io/ayu-lang/) teaches it a
lesson at a time, and [SPEC.md](SPEC.md) is the full specification.

## How it works

The compiler is written in Rust and emits Wasm directly:

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
```

[How the compiler works](https://azihsoyn.github.io/ayu-lang/internals.html)
([docs/internals.md](docs/internals.md)) says what each part of `src/` does.

## Performance

`cargo run --release -p ayu-bench` runs the programs in `bench/` and the same algorithms
in idiomatic Rust, and checks that they agree. On an arm64 laptop:

```text
benchmark      ayu run       rust    ratio
fib            82.5 ms    53.7 ms     1.5x    calls and arithmetic
trees          79.8 ms   234.6 ms     0.3x    allocation and reference counting
maps            5.2 ms     3.0 ms     1.8x    a hash table written in Ayu against HashMap
words           4.8 ms     2.8 ms     1.7x    text counted in a Map with String keys
```

Plain loops, calls, maps and text are within about 2x of Rust, arrays a little over 2x
behind, linked lists level, and allocating trees is faster.
[bench/README.md](bench/README.md) has all the programs, what
each column measures, and how to compare two versions of the compiler.

## Development

```sh
cargo test
cargo test -p ayu-bench   # the benchmarks agree with their Rust versions
```

## Design

The target design lives in [SPEC.md](SPEC.md): an expression-based, functional language with ADTs and
pattern matching, Go-style `spawn`/channels compiled to wasi-threads (M:N scheduling is left to the host),
reference-counted shared memory, SMT-checked contracts, and C/Rust interop. The code in `src/` implements
much of it: SPEC §14, the roadmap, says what is done and what remains, and a section or a
sentence marked *(later)* or *(planned)* is not built yet. [ROADMAP.md](ROADMAP.md) is the
other roadmap: what stands between Ayu and other people using it.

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
