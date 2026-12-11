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

```ayu
// examples/shapes.ayu (excerpt)
struct Point {
  x: Int
  y: Int
}

enum Shape {
  Circle(center: Point, r: Int)
  Rect(top_left: Point, w: Int, h: Int)
  Empty
}

fn area(s: Shape) -> Int =
  match s {
    Circle(_, r) => 314 * r * r / 100
    Rect(_, w, h) if w == h => w * w
    Rect(_, w, h) => w * h
    Empty => 0
  }
```

```sh
cargo run -- run examples/fib.ayu           # runs `main`, prints 0 1 1 2 3 ... 55
cargo run -- run examples/fib.ayu fib 30    # => 832040
cargo run -- run examples/shapes.ayu        # structs, enums and pattern matching
cargo run -- run examples/generics.ayu      # generic types and functions
cargo run -- run examples/contracts.ayu     # requires / ensures, checked at run time
cargo run -- check --verify examples/contracts.ayu   # ...or proved with Z3 (it finds that `fact` overflows)
cargo run -- run examples/spawn.ayu         # `spawn f(x)` runs on a thread; functions and `school { }` wait for their tasks
cargo run -- run examples/chan.ayu          # channels: a pipeline, ping-pong, `for v in ch` and a worker stopped with `select`
cargo run -- run examples/echo.ayu          # TCP echo server on localhost:8080, one task per connection (try `nc localhost 8080`)
cargo run -- run examples/http.ayu          # HTTP server: parsing, routing with string patterns (try `curl localhost:8080/square/12`)
cargo run -- run examples/traits.ayu        # traits: `impl Ord` makes `<` and sorting work
cargo run -- run examples/words.ayu        # `Map`: counts words, groups them by count
cargo run -- run examples/wc.ayu -- README.md   # files and arguments (`Fs`, `Env`); counts like `wc`
cargo run -- run examples/pieces.ayu   # a file written, counted and copied a chunk at a time (`fold_chunks`, `write_chunks`)
cargo run -- build examples/wc.ayu --exe -o wc && ./wc README.md   # one executable, e.g. for a container image
cargo build --profile runner --no-default-features --features ayu-runner --bin ayu-runner   # the runner without the compiler, then:
cargo run -- build examples/wc.ayu --exe --runner target/runner/ayu-runner -o wc   # ~3.6 MB, compiled ahead of time for the runner's target
cargo run -- run examples/packages/main.ayu # packages: `import "geometry"` loads the directory geometry/
cargo run -- get github.com/owner/repo      # add a dependency (a git repo with v1.2.3 tags) to ayu.toml / ayu.lock
cargo run -- test examples/fib.ayu          # run the file's `test` blocks
cargo run --release -- bench examples/fib.ayu   # measure its `bench` blocks: time, objects and bytes of one run
cargo run -- test examples/chan.ayu --explore 100   # threads run deterministically; try 100 schedules
cargo run -- test examples/chan.ayu --systematic    # every schedule with at most 2 preemptions, depth first
cargo run -- run examples/http.ayu --record  # serve, ^C, then `ayu replay examples/http.ayurec`: same threads, same requests, no network
cargo run -- why examples/config.ayurec examples/config.ayu --output 1   # after `run examples/config.ayu --record`: why that line was printed, back to `env_var`
cargo run -- replay examples/config.ayurec --list   # the recorded calls; then `--override <selector>=<value>` or `--inject <selector>=timeout` to replay it with that answer changed
cargo run -- run examples/fib.ayu --trace   # write trace.json; open it at ui.perfetto.dev
cargo run -- run examples/fib.ayu fib 25 --profile   # time per function, and folded stacks
samply record ./target/debug/ayu run examples/fib.ayu fib 30 --perf-map   # or `perf record`; samples get Ayu names
cargo run -- caps examples/generics.ayu     # what each function may touch
cargo run -- fmt                            # format every .ayu file below `.` (`--check` for CI)
cargo run -- check --json examples/fib.ayu  # type-check; report typed holes as JSON
cargo run -- check --json --verify examples/contracts.ayu   # ...and each contract goal, with counterexamples
cargo run -- run examples/contracts.ayu --verify   # leave out the run-time checks that are proved
cargo run -- build examples/fib.ayu -o fib.wasm
cargo run -- build examples/fib.ayu --target web   # a page: examples/fib-web/index.html, ayu.js, fib.wasm
cargo run -- build examples/todo --target web  # a web app in the style of Elm (std/html); `ayu test` runs its logic
cargo run -- run examples/json.ayu          # std/json: values to JSON text, and text to typed values, with errors that say where
cargo run -- run examples/base64.ayu        # std/base64: bytes as text and back, read one way only
cargo run -- run examples/gzip.ayu          # std/gzip: gzip written the same every time, and read up to a limit, and checked
cargo run -- run examples/regex.ayu         # std/regex: matched in time linear in the text, and what goes wrong elsewhere
cargo run -- run examples/sjis.ayu          # std/sjis: a CSV for Excel in Japan, and no `?` in place of a character
cargo run -- run examples/ip.ayu            # std/ip: an address read one way, and a list of ranges that lets in what it says
cargo run -- run examples/uuid.ayu          # std/uuid: a UUID read one way, ordered as Postgres orders it, and in JSON
cargo run -- run examples/zip.ayu           # std/zip: an export of several CSV files as one zip, and an upload read with a limit
cargo run -- run examples/tar.ayu           # std/tar: a backup as a .tar.gz, and an upload read back with gzip's limit
cargo run -- run examples/invoice.ayu       # Decimal: an invoice with two rates of tax, each rounded once, and what floats did
cargo run -- run examples/hash.ayu          # std/hash: SHA-256, and a message signed with a key, compared without `==`
cargo run -- run examples/toml.ayu          # std/toml: TOML read as a type, the same way
cargo run -- run examples/csv.ayu           # std/csv: rows read as a type, a piece at a time; text is not written as a formula
cargo run -- run examples/url.ayu           # std/url: a URL made from parts, each written for where it stands
cargo run -- run examples/db.ayu            # std/db: SQL as a template, rows as types; set DATABASE_URL to a Postgres database
cargo run -- run examples/yaml.ayu          # std/yaml: YAML too, where the type says what `1.10` and `NO` are
cargo run -- run examples/xml.ayu           # std/xml: XML as a tree, and written back; no DTD is read
cargo run -- run examples/args.ayu -- Ada -n 2   # std/args: a program's arguments as a type, with --help made from it
cargo run -- run examples/config.ayu        # std/config: settings from the environment as a type; try PORT=9000 and PORT=http
cargo run -- run examples/server.ayu        # std/http: a server as one function from a request to a response; curl localhost:8080/square/12
cargo run -- run examples/client.ayu -- http://localhost:8080/square/12   # std/http's client: the status, a header and the body
cargo run -- run examples/https.ayu -- --cert cert.pem --key key.pem   # std/http inside TLS: curl --cacert cert.pem https://localhost:8443/hello
cargo run -- run examples/upload.ayu        # std/http: a form with files, read whole as a type or in pieces as it comes, and file names that do not climb
cargo run -- run examples/download.ayu -- http://localhost:8080/square/12   # a body counted as it comes (`get_fold`), a range, and an upload sent in chunks (`send_unfold`)
cargo run -- run examples/api/main.ayu      # typed endpoints: the package api/ holds them and their types, the server gives each a handler; curl localhost:8080/todos
cargo run -- endpoints examples/api/main.ayu # the same endpoints and the shape of their types, as JSON for the tools of other languages
cargo run -- run x/openapi/main.ayu -- examples/api/endpoints.json # one such tool, written in Ayu: an OpenAPI document from that list (x/ holds tools that are not part of the language)
AYU_TIMINGS=1 cargo run -- check examples/http.ayu   # time each compiler phase
```

Every function declares the capabilities it needs, and `ayu caps` shows them along with the
host imports of the compiled module:

```console
$ cargo run -q -- caps examples/generics.ayu
main             with Stdio  (exported)
length[Int]      pure
length[Bool]     pure
...

imports:
  ayu:stdio.print  (Stdio)
```

Only the functions an export or a test can reach are compiled, so a package's unused
server code adds no imports.

Functions can state contracts, and unfinished code can be left as a typed hole. The
program still compiles, `ayu check` says what each hole needs, and `ayu fill` has a model
fill it in until the contracts are proved (`AYU_FILL_CMD="claude -p" ayu fill abs.ayu`;
any command that reads a prompt on stdin and prints code works):

```ayu
fn abs(x: Int) -> Int
  ensures result >= 0
{
  if x < 0 { ?negate } else { x }
}
```

```console
$ cargo run -q -- check abs.ayu
abs.ayu:4:14: hole ?negate in 'abs' needs a value of type Int
  capabilities: none (pure)
  in scope:     x: Int
  ensures:      result >= 0
  can call:     fn abs(x: Int) -> Int ensures result >= 0
abs.ayu: ok, with 1 unfinished hole(s)
```

`abs(3)` runs normally. `abs(-3)` stops with
`reached the unfinished hole ?negate in 'abs' at 4:14`. A broken contract stops the program
the same way, for example `postcondition failed at 2:3: 'abs' ensures result >= 0, but its
result breaks it`.

`ayu check --verify` proves contracts before the program runs, with [Z3](https://github.com/Z3Prover/z3)
(the version the repository's proofs are made with is in `tools/z3/VERSION`; `tools/z3/install.sh`
installs it).
It also proves that the arithmetic around them does not overflow (an overflow stops the
program, as a division by zero does), or finds where it can:

```ayu
fn abs(x: Int) -> Int
  ensures result >= 0
= if x < 0 { -x } else { x }
```

```console
$ ayu check --verify abs.ayu
abs.ayu:2:3: proved: ensures result >= 0 (abs)
abs.ayu:3:14: might trap: `-` overflows (abs), e.g. when x = -9223372036854775808
```

It handles `Int`, `Bool`, `if`, `return`, `let` / `var`, calls (through the callee's
contract), `assert`, and `while` loops with `invariant` and `decreases` clauses:

```ayu
fn sum_to(n: Int) -> Int
  requires n >= 0 && n <= 1000000
  ensures result == n * (n + 1) / 2
{
  var i = 0
  var s = 0
  while i < n
    invariant 0 <= i && i <= n
    invariant s == i * (i + 1) / 2
    decreases n - i
  {
    i = i + 1
    s = s + i
  }
  s
}
```

Structs, enums, tuples and `match` are modeled exactly, and counterexamples are Ayu
values (`e.g. when xs = Cons(0, Cons(7, Nil))`). Strings and list lengths are modeled
too, so `ensures result.len() == name.len() + 7` on `"hello, " + name` is proved. Arrays
are modeled exactly, and every `a.at(i)` and `a.set(i, x)` gets a goal that `i` is in
range (`might fail: 'at' requires 0 <= index < len() (second), e.g. when a = []`).

`ayu check --coverage` measures the contracts themselves: it finds the functions whose
`ensures` leave the result open, with an example (`ensures result >= 0` allows both 0 and
1 for `x = 0`), and counts those whose contract fully determines the result.

`ayu diff <git-revision>` checks a change instead of a program: for each pure function it
proves that the new version behaves as the old one (the same failures, the same results), or
shows an input where they differ:

```console
$ ayu diff HEAD
different: 'sign' when x = 0: the old version returns 0, the new one returns 1
diff HEAD..working tree: 1 different, 1 same
```

`ayu lint` finds unused variables, parameters and functions, `var`s that could be `let`,
capabilities a function declares but does not use, and a struct's fields that nothing reads
(`unread_field`: one that a derived struct got from its source and no function followed);
`ayu lint --fix` fixes what it can. Two
rules read performance from capabilities and types: `n_plus_one` (a `Net` call for each
element of a collection) and `quadratic_loop` (`get(i)`, `len()` or `append` on a `List`
inside a loop):

```console
$ ayu lint
main.ayu:5:1: warning[L0005 unused_capability]: 'greet' declares Net but never uses it; a function should ask only for what it needs (fix: change it to `with Stdio`)
main.ayu:18:3: warning[L0001 unused_variable]: variable 'unused' is never used (fix: rename it to '_unused')
main.ayu:31:22: warning[L0006 n_plus_one]: 'load' uses Net and is called for each element of the loop (N+1); fetch them in one request if the service allows it
```

Every program can be traced without changing its source. The compiler puts a trace point at
the entry and exit of each function. They stay off until the host turns them on:

```console
$ cargo run -q -- run examples/fib.ayu fib 25 --profile
=> 75025
profile: 14.801ms in 242785 calls
        self        total      calls  function
    14.801ms     14.801ms     242785  fib
folded stacks written to profile.folded (for flame graph tools)

$ OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 cargo run -q -- run app.ayu
trace: 3 spans exported to http://localhost:4318/v1/traces
```

After the profile, `--profile` measures what the performance lint rules found, and lists the
places that actually cost something in this run:

```text
performance hints (lint rules that found these, with what this run spent on them):
  main.ayu:4:15: [L0007 quadratic_loop] 'list_len' ran 3001 times inside 1 call of 'sum' (at most 3001 in one), 62.142ms, 58% of the run
    `len()` on a List walks all of it, on every iteration; compute it once before the loop, or use an Array
```

If the program stops on a failed contract, assertion or hole, the spans it stopped in are
marked as errors, and the innermost one carries the message.

The output is a plain Wasm module, so it runs anywhere. For example, in Node.js:

```js
const bytes = require("fs").readFileSync("fib.wasm");
const { instance } = await WebAssembly.instantiate(bytes, {
  "ayu:stdio": { print: (v) => console.log(v) },
  // Trace points; build with `--no-trace` to leave them out instead.
  "ayu:trace": { enter() {}, exit() {} },
});
instance.exports.fib(20n); // 6765n (Int is i64, which maps to BigInt in JS)
```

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
