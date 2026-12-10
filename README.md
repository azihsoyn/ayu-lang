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
cargo run -- run examples/invoice.ayu       # Decimal: an invoice with two rates of tax, each rounded once, and what floats did
cargo run -- run examples/hash.ayu          # std/hash: SHA-256, and a message signed with a key, compared without `==`
cargo run -- run examples/toml.ayu          # std/toml: TOML read as a type, the same way
cargo run -- run examples/csv.ayu           # std/csv: rows read as a type, a piece at a time; text is not written as a formula
cargo run -- run examples/url.ayu           # std/url: a URL made from parts, each written for where it stands
cargo run -- run examples/db.ayu            # std/db: SQL as a template, rows as types; set DATABASE_URL to a Postgres database
cargo run -- run examples/yaml.ayu          # std/yaml: YAML too, where the type says what `1.10` and `NO` are
cargo run -- run examples/args.ayu -- Ada -n 2   # std/args: a program's arguments as a type, with --help made from it
cargo run -- run examples/config.ayu        # std/config: settings from the environment as a type; try PORT=9000 and PORT=http
cargo run -- run examples/server.ayu        # std/http: a server as one function from a request to a response; curl localhost:8080/square/12
cargo run -- run examples/client.ayu -- http://localhost:8080/square/12   # std/http's client: the status, a header and the body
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

`ayu check --verify` proves contracts before the program runs, with [Z3](https://github.com/Z3Prover/z3).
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
(`unread-field`: one that a derived struct got from its source and no function followed);
`ayu lint --fix` fixes what it can. Two
rules read performance from capabilities and types: `n-plus-one` (a `Net` call for each
element of a collection) and `quadratic-loop` (`get(i)`, `len()` or `append` on a `List`
inside a loop):

```console
$ ayu lint
main.ayu:5:1: warning[L0005 unused-capability]: 'greet' declares Net but never uses it; a function should ask only for what it needs (fix: change it to `with Stdio`)
main.ayu:18:3: warning[L0001 unused-variable]: variable 'unused' is never used (fix: rename it to '_unused')
main.ayu:31:22: warning[L0006 n-plus-one]: 'load' uses Net and is called for each element of the loop (N+1); fetch them in one request if the service allows it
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
  main.ayu:4:15: [L0007 quadratic-loop] 'list_len' ran 3001 times inside 1 call of 'sum' (at most 3001 in one), 62.142ms, 58% of the run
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

## Language (current state)

| Feature | Syntax |
| --- | --- |
| Types | `Int` (64-bit signed: `+`, `-`, `*`, `/` and `%` fail on overflow, ``integer overflow in `+` at 3:12 in 'total'``; `a.wrapping_add(b)`, `wrapping_sub`, `wrapping_mul` and `wrapping_neg()` wrap around on purpose, and `a.checked_add(b)`, `checked_sub` and `checked_mul` give an `Option[Int]`; bits are methods: `bit_and`, `bit_or`, `bit_xor`, `bit_not`, `shift_left`, `shift_right` (arithmetic), `shift_right_unsigned` (logical), `count_ones`, `leading_zeros` and `trailing_zeros`, and a shift by an amount outside 0 to 63 fails), `Float` (64-bit), `Char` (a Unicode scalar value), `Bool`, `String`, `()`, user-defined `struct` and `enum` |
| Chars | `'a'`, `'鮎'`, `'\n'`, `'\u{1F41F}'`; comparisons and `'a' => ...` patterns; `c.to_int()`, `n.to_char()` (`Option[Char]`); ASCII `is_digit()`, `is_alpha()`, `is_whitespace()`, `to_upper()`, `to_lower()`; `s.chars()` gives an `Array[Char]` |
| Floats | `1.5`, `6.02e23`; `+ - * /` and comparisons on two Floats (no implicit conversion: `n.to_float()`, `x.to_int()`); `floor()`, `ceil()`, `trunc()`, `round()`, `sqrt()`, `abs()`, `min(y)`, `max(y)`. Shown with 15 significant digits: `0.1 + 0.2` prints `0.3`. `Float32` is single precision: a literal is one where one is expected (`let x: Float32 = 0.1`), `n.to_float32()` and `x.to_float()` convert, and it prints the fewest digits that read back |
| Exact numbers | `BigInt` (any size) and `Decimal` (a BigInt times 10^-scale, for money), from the prelude, written in Ayu: `BigInt.from(n)`, `BigInt.parse("-123")`, `Decimal.parse("12.30")` (`Option`s), `Decimal.from(n)`; `+ - *`, unary `-`, `==`, `<` and `"${d}"` (`12.30` keeps its scale). Exact unless told: a sum has the larger scale, a product the sum, and `round(scale: 2, round: RoundHalfEven)`, `rescale(scale: 2)` (`None` if a digit would be lost) and `a.div(b, 2, RoundHalfUp)` say how; the modes are Java's (`RoundDown`, `RoundUp`, `RoundCeiling`, `RoundFloor`, `RoundHalfUp`, `RoundHalfDown`, `RoundHalfEven`). `1.0 == 1.00` (by value; `same_representation` also compares scales). BigInt has `div`, `rem`, `div_euclid`, `rem_euclid`, `pow(e)`, `abs()`, `sign()`, `to_int()` (`Option[Int]`). Dividing by zero fails. In JSON (`std/json`) both are strings with every digit (`"12.30"`), and in a statement of `std/db` a parameter for a `numeric` column, which is read back as one |
| Strings | `"hello, ${name}! ${n + 1} items"`: interpolation of any value whose type implements `Show`; `+`, `==`, `n.to_string()`; `s.len()`, `find(p)` (`Option[Int]`), `contains(p)`, `starts_with(p)`, `ends_with(p)`, `substring(from, to)` (clamped), `split(sep)` (`Array[String]`), `trim()`, `to_int()` (`Option[Int]`). Offsets count bytes. Escapes: `\" \\ \n \r \t \0 \$`. `$` and `{` alone are plain text; `\${` writes `${` |
| Template literals | `t"select * from users where id = ${id}"` makes a value of the type expected there (an annotation, a parameter, the result, the other arm of an `if`), through the prelude's `Template[P]` and `Hole[P]`: `R.from_template(["select * from users where id = ", ""], [id.hole()])`. Never a String, either way, and only a literal makes one: calling `from_template` outside its own impl is an error, so SQL text is always text the program wrote (SPEC §4) |
| Generics | `enum Option[T] { None, Some(T) }`, `enum Result[T, E] { Ok(T), Err(E) }` and `enum List[T] { Nil, Cons(T, List[T]) }` (built in), `fn map_or[T](o: Option[T], d: T) -> T`. Type arguments are inferred inside function bodies, and generics are monomorphized |
| Functions | `fn name(a: Int, b: Bool) -> Int { ... }` or `fn name(a: Int) -> Int = expr`. The return type defaults to `()` |
| Labelled parameters | `fn clamp(x: Int, *, low: Int, high: Int) -> Int`: the parameters after `*` are passed with their labels, `clamp(n, low: 0, high: 100)`, in the order declared, after the positional ones; the others without. One way per parameter, no defaults. Methods too (`a.div(b, scale: 2, round: RoundHalfEven)`; a trait's impls keep its labels), and `school(deadline: Duration.s(5))`. A function value (`let f = clamp`) is called by position. A missing, misplaced or unknown label is an error that shows the call to write. `ayu compat` counts a changed label as breaking |
| Exports | `pub fn` functions are exported from the Wasm module |
| Statements | One per line. `;` is optional. `else` must follow `}` on the same line |
| Bindings | `let x = 1` (immutable), `var n = 0` (mutable), `n = n + 1`, `let _ = f()` (discard), block scoping and shadowing |
| Expressions | Everything is an expression: blocks evaluate to their last expression, plus `if` / `else`, `match`, `while` and `return` |
| Structs | `struct Point { x: Int, y: Int }`, `Point { x: 1, y }`, `p.x` |
| Derived structs | `struct NewUser = User omit(id) derives Json`, `struct UserCard = User pick(id, plan)`, `struct UserPatch = User omit(id) partial`: a struct of its own, whose fields the compiler copies from others (with their `@json`, `private` and `PII`; `partial` makes each an `Option`), and `UserCard.from(user)` to narrow one. The flat row of a join joins parts with `+` and renames with `as`: `struct OrderRow = Order pick(id, total) + User pick(id as user_id, email)`, made by `OrderRow.from(order, user)`; two fields of one name are an error. Its `derives` is its own, and another package's private fields stay out |
| Enums | `enum List { Nil, Cons(Int, List) }`, `Cons(1, Nil)` |
| Patterns | `_`, bindings, integer, boolean, character and string literals (`'a' => ...`, `"/about" => ...`), nested constructors, tuples, struct patterns (below), guards (`if cond`). Matches must be exhaustive, and the error names a value no arm matches (`not covered: (true, false)`) |
| Array patterns | `match xs { [] => 0, [first, ..rest] => first + sum(rest) }` on an `Array` or a `Slice`: `[a, b]` is exactly two elements, `..` stands for the others (`[first, .., last]`, `[..init, last]`) and `..rest` binds them as a `Slice`, not copied. The arms must take every length (`not covered: [_, _, ..]`) |
| Struct patterns | `let Patch { plan, email: _ } = patch`, `Patch { plan: Some(p), email } => ...`, `db.Row { id, value }`: every field is named, with `f: _` for one left out on purpose, so a field a derived struct gains from its source is a compile error where the struct is taken apart (`does not name its field 'phone'`). No `..`. In `match`, `let`, parameters, closures and `for`; not for another package's `opaque` struct or one with `private` fields |
| Tuples | `(Int, String)`, `(1, "a")`, `t.0`, `let (q, r) = divmod(17, 5)`, `match (a, b) { (0, _) => ... }`, and as parameters: `fn((name, _): (String, Int)) -> Bool { ... }`; up to six elements. They compare element by element and print as `(1, a)` |
| Linear types | `linear struct Tx { ... }`: each value must be used exactly once. Not committing a transaction, using it twice, or using it in one branch and not the other is a compile error; reading a field is not a use, and only the type's own methods may end one. A `var` from outside a loop is used in it when each round gives it a new value (`conn = conn.send(q)`) |
| Secrets | `Secret.new(token)` wraps a value that must not be shown; it has no `Show` and no `ToJson`, so printing it, putting it in a response, interpolating it or deriving `Show` for a type holding it is a type error. `s.expose()` takes the value out where it is needed. `PII.new(email)` is for personal data: it shows as `***`, so a struct holding it still `derives Show`. `std/json` reads both (a request's `password: Secret[String]`, a setting from the environment) and writes only `PII`, and an error of reading them does not quote the value |
| Traits and impls | `trait Score { fn points(self) -> Int }`, `impl Score for Card { ... }`, methods in `impl Card { fn is_face(self) -> Bool = ... }`, default methods, bounds (`fn total[T: Score](xs: List[T])`), generic traits (`trait Hole[P]`). Calls are static. `Eq`, `Ord` and `Show` in the prelude are behind `==`, `<` and `"${x}"` |
| Derives | `struct Card derives Eq, Ord, Show { ... }` (and enums) writes the impls from the fields; `derives Json` (`ToJson` and `FromJson`) with `import "std/json"` |
| Attributes | `@json(...)` (how a type that derives `Json` is read and written), `@allow(rule)` (a lint rule off for a function), `@health(ready)` (the readiness check). An unknown attribute is an error (SPEC §4) |
| Operators | `+ - * / %`, `== != < <= > >=`, `&& \|\| !` (short-circuit), unary `-`. On a struct or enum, `+`, `-`, `*` and unary `-` call the traits `Add`, `Sub`, `Mul` and `Neg` (`a.add(b)`), and `==` and `<` call `Eq` and `Ord`; generic code bounds them (`fn sum[T: Add](...)`) |
| Pipes | `x \|> f(a)` is `f(x, a)`, and `x \|> f` is `f(x)`, with the lowest precedence. A line that starts with `\|>` or `.method(...)` continues the line before (SPEC §3, line continuation) |
| Capabilities | `fn main() with Stdio { ... }`. A function may only call functions whose capabilities it declares. One without `with` is pure |
| Files in pieces | `fold_chunks(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + count(chunk)) })` reads a file of any size in chunks of 64 KiB (`fold_range(..., from:, len:)` a part of it), `write_chunks(path, state, next)` writes one from an unfold, whole or not at all (a new file beside it, renamed at the end), and `file_size(path)` with `read_range(path, from, len, version:)` reads a version of it at any place. The host opens and closes the file in each call, so a `Stop`, an error, a trap or a cancellation (checked between chunks) leaves nothing open and no half-written file; a recording keeps what was read beside it, one file per SHA-256, up to `[record] max_blob` of each file (SPEC §6.1, §12.8) |
| Own capabilities | `pub capability AllTenants`, then `fn report() -> Report with Db, AllTenants`: a capability of the program's own propagates like `Net`, so every function that may cross tenants says so and `ayu caps` lists them; another package's is `tenancy.AllTenants` |
| Where the network goes | `[net]` in `ayu.toml`: `listen = [":8080"]`, `connect = ["db.internal:5432", "*.internal:443"]`. The host refuses any other listen, HTTP call, redirect or database connection before anything is resolved or sent, with an error that names the host and port and the key to add it under. The limits travel in the module, so an executable holds them with no `ayu.toml` beside it, and a replay gives a refused call back as it was. A dependency's own `connect` and `listen` must be within the program's, and hold the calls its code makes, through `std/http` and in its closures: `github.com/example/pay may not connect to db.internal:5432: its connect in ayu.toml is ("api.stripe.com:443"); ...`. `ayu caps` shows `Net (listen, connect)` for each function, and the lists, each module's under the program's |
| Where the files are | `[fs]` in `ayu.toml`: `read = ["data", "/etc/ssl/certs"]`, `write = ["out"]` (write implies read), relative to the directory the program starts in. Every `Fs` call (`read_file`, `write_file`, `file_exists`, `read_dir`, `file_size`, `fold_chunks`, `fold_range`, `read_range`, `write_chunks`) is checked right before it touches the file, on the path made canonical (`..` and links resolved, whole components), and a path outside is the call's `Err`: `data/../secret.txt is outside [fs] read (data, /etc/ssl/certs) and write (out)`. The limits travel in the module like `[net]`'s; a replay gives a refusal back without checking again. A dependency's own `read` and `write` must be within the program's, and hold the calls its code makes. `ayu caps` shows the lists |
| Hidden insides | `pub opaque struct Admin { id: Int }`: other packages cannot build one, read its fields or match its constructors, so holding an `Admin` proves the check that made it ran; `private hash: Int` hides one field of a struct |
| Databases | The `Db` capability: a Postgres driver in the host, beneath `std/db` (in progress), or a package's own driver given to `db.pool_with`: a pool, statements with parameters the server types itself, rows back as JSON keyed by column name, transactions, and errors as JSON with Postgres's code and constraint but not the row's values |
| Structured logs | `log_info(t"user ${user.id} signed in from ${ip}")` (and `log_debug`, `log_warn`, `log_error`) needs the `Log` capability and writes one JSON object per line: `time`, `level`, `msg`, the `template` (`user {user.id} signed in from {ip}`, the same at every call), each hole as an attribute named after its expression (`"user.id":42`), `service` from `OTEL_SERVICE_NAME`, and `trace_id` / `span_id` under tracing. A `Secret` in a hole is a type error and a `PII` is `***`. `AYU_LOG_LEVEL` filters (info by default), `AYU_LOG_FORMAT=text` is for people, and a replay prints the recorded lines |
| Tracing switched at run time | `set_tracing(false)`, `set_trace_sampling(ratio: 0.1)` and `tracing()`, under `Log`: the program turns its own tracing off and on for every thread, and keeps a share of its traces, decided when each trace starts. The runtime never offers such a switch itself (no admin endpoint, signal or file), so the program puts it behind a route of its own that checks who asks (`examples/tracing.ayu`). Off, a trace point costs a load and a branch; a replay turns tracing off where the run did |
| Contracts | `requires cond` and `ensures cond` after the signature (`result` is the return value), or on a single parameter or the result: `fn fact(n: Int where n >= 0) -> Int where result >= 1`. Loops take `invariant cond` and `decreases measure`. They are checked at run time, `ayu check --verify` proves them, and contracts may call only pure functions |
| API compatibility | `ayu compat [<old-rev>]` compares the public API with the latest `vX.Y.Z` tag (or a revision): a removed `pub` item, a changed type, an added capability, a stronger `requires` or a weaker `ensures` (proved with Z3, with the input that shows it), an added field of a struct callers build, or an added enum variant is breaking; additions are compatible; what the solver cannot decide is unknown. It prints the semver bump the changes need, and exits with 1 when a breaking change comes without a major bump (`ayu compat v1.4.0 v1.5.0`, or `--as v1.5.0`), so CI can run it |
| Language versions | `ayu = "0.1"` under `[package]` in `ayu.toml` says which version of Ayu a package is written for, and each package, a dependency too, is compiled with its own; a version may change syntax and semantics, never the values packages hand each other. `ayu version --changes` lists the changes gated by version (none yet) |
| Counterfactual replay | `ayu replay run.ayurec --override fs.read#1=... --inject db.exec#2=unique:users_email_key` replays a recording with those recorded answers changed, next to a faithful replay: its output, result or failure, and the writes that wrote something else. `--list` shows each call's selector (`[<task>/]<call>[#<n>\|#*]`) and answer. A fault must be one the call can return (`timeout`, `cancelled`, `error:<message>`, the database's `unique`, ...). It never makes a call: the first one the recording has no answer for (another call, or other arguments) stops it as an unmodeled call. `--record=<out>` records the counterfactual run, for `ayu why` |
| Typed holes | `?name` in place of an expression. It type-checks, `ayu check [--json]` reports what it needs, and it traps if reached |
| Editors | `ayu lsp` is a language server: the compiler's errors and the linter's findings as diagnostics, go to definition, find references, hover (signature, capabilities, contracts, the comment above) and symbols. The repository is a Claude Code plugin marketplace: `/plugin marketplace add azihsoyn/ayu-lang`, then `/plugin install ayu@ayu-lang` (SPEC §12.6) |
| AI agents | `ayu mcp` is a Model Context Protocol server: `check`, `verify`, `coverage`, `diff`, `compat`, `test`, `lint`, `caps`, `endpoints`, `symbols` (signatures, capabilities, contracts), `methods` (of a built-in type), `docs` (searches the SPEC built into `ayu`), `fmt` and `why` (why a value in a recorded run is what it is) as tools |
| Benchmarks | `bench "name" { let xs = prepare(); measure { work(xs) } }`: `ayu bench` runs the `measure` as many times as it takes, and reports the time, objects and bytes of one run. `--save DIR` keeps the module and `--compare DIR` measures it in turn with the one built after a change. Normal builds and `ayu test` leave benches out |
| Tests | `test "name" { assert_eq(fib(10), 55) }` next to the code. `ayu test` runs them, and normal builds leave them out. `assert(cond)` and `assert_eq(a, b)` (any type with `Eq`, both sides shown on a failure) work in any function. `assert_scales(GrowsLinear, from: 1000, make: input, run: parse)` fails when the work of `run` grows faster than declared: it counts the instructions run at three sizes, so it is deterministic and never flaky. A test that loops forever is stopped after `--max-work N` instructions (50 billion) and fails, and the others run on (SPEC §12.2) |
| Debug and release runs | `ayu run` and `ayu test` are debug runs, an `--exe` and a page are release runs (`--debug` / `--release`, `AYU_MODE`). The mode changes only what the runtime writes: in a debug run a failed `assert_eq` and an error in a log line show the value's `detailed()` (the prelude's `Detailed`, e.g. an error with the input it was about), in a release run its `Show`. A program cannot tell which: one module runs in both, and a replay runs in the recorded mode (SPEC §12.12) |
| Lists | `xs.len()`, `reverse()`, `get(i)` (`Option[T]`), `find(f)` (`Option[T]`), `contains(x)`, `map(f)`, `filter(f)`, `fold(init, f)`, `join(sep)`, `zip(ys)`, `enumerate()`. They come from the prelude (`src/prelude/`, written in Ayu), compiled only when used, and `map` / `filter` / `fold` accept functions with capabilities (`xs.map(fn(x) { print(x); x })` needs `Stdio`). A program may define its own `List` instead |
| Arrays | `[1, 2, 3]` is an `Array[Int]` (a `List` is `[1, 2, 3].to_list()`); `Array.new().push(1)`, `Array.filled(n, x)`, `xs.to_array()`; `a.len()`, `at(i)` (checked by a contract), `get(i)` (`Option[T]`), `set(i, x)`, `push(x)`, `pop()`, `last()`, `map(f)`, `filter(keep)`, `fold(init, f)`, `reverse()`, `zip(b)`, `enumerate()`, `find(f)`, `contains(x)`, `join(sep)`, `to_list()`, `for x in a`, `==` and `"${a}"`. Indexing and `push` take constant time. An array is a value: `set` returns a new array, but when nothing else refers to the old one (`a = a.set(i, x)`) it is changed in place instead of copied |
| Slices | `a.slice(from, to)` and `a.as_slice()`: a `Slice[T]`, a part of an array that is not copied (the indexes are checked by a contract). `len()`, `at(i)`, `get(i)`, `last()`, `for x in s`, `fold`, `find`, `contains`, `slice(from, to)`; `map`, `filter`, `reverse` and `to_array()` give an `Array`; `==` and `"${s}"`. |
| Bytes | `"text".to_bytes()`, `Bytes.new().push(255)`, `Bytes.filled(n, b)`; the same methods as an array (`set` and `push` check the value is a byte, 0 to 255), and `subbytes(from, to)`, `concat(other)` (in place when the bytes are not shared, so `out = out.concat(chunk)` in a loop copies each chunk once), `decode_utf8()` (`Option[String]`: `None` unless the bytes are UTF-8) |
| Base64 | `import "std/base64"`: `base64.encode(data)` and `base64.decode(text)?`, and `encode_url`/`decode_url` for a URL or a JWT (`-`, `_`, no padding); a text is read one way only, so a line break, padding that is missing or too long, and a last digit with bits no byte uses (`Zh==`) are errors, which say where and not what (SPEC §13.6) |
| gzip | `import "std/gzip"`: `gzip.compress(data)` writes gzip, the same bytes for the same data every time from the same version of Ayu (no time or name in the header, and no level to choose), and `gzip.decompress(data, limit: n)` reads what gzip wrote; both are written in Ayu and pure. The limit is not optional (a few bytes can stand for gigabytes: more is `TooLarge`); every member of a file is read, and its checksum and length are checked, so a file cut short or changed is an error and never data. `gzip.reader(limit: n)` and `gzip.fold_file(path, init, f, limit: n)` read a piece at a time, in the memory of a piece and 32 KiB, and a piece can go on to `csv.reader().feed`; `gzip.writer()` and `gzip.write_file(path, init, next)` write a piece at a time, and what they write is what `compress` writes, whatever the pieces |
| zip | `import "std/zip"`: `zip.read(data, limit: n)?` gives the files of an archive, within a limit on all of them together; a name that would be unpacked outside its folder (`../x`, `/x`, `C:x`), a symbolic link, entries that share their bytes, and an entry whose header and directory disagree are errors; `zip.write([(name, bytes), ...])?` writes the same zip for the same files; `gzip.deflate`, `gzip.inflate` and `gzip.crc32` are the parts it is made of (SPEC §13.6) |
| Shift_JIS | `import "std/sjis"`: `sjis.encode(s)` and `sjis.decode(bytes)`, Windows' code page 932 as the Encoding Standard has it (`①`, `㈱` included); a character it does not have is an error with its line and column, never a `?`, unless `sjis.encode_replacing(s, map)` says what to write (`sjis.look_alikes()` for `〜` and five more), and `ayu lint` reports a plain `sjis.encode` |
| IP addresses | `import "std/ip"`: `ip.parse("203.0.113.7")?`, `ip.prefix("10.0.0.0/8")?.contains(a)`, `ip.set([...])?` for a list of ranges (and from JSON); `010.0.0.1` and other forms that readers take differently are errors, and `::ffff:1.2.3.4` is `1.2.3.4`; `req.peer` is a request's peer, and `req.client_ip(proxies: lb)` reads `X-Forwarded-For` from the right, past the proxies named, and no further (SPEC §13.6) |
| UUIDs | `import "std/uuid"`: `uuid.parse(text)?` reads the RFC 9562 form only (36 characters, either case) and `"${id}"` writes it in lower case; `id.version()`, `id.time()` for a v7, `uuid.nil()` and `uuid.max()`; a `Uuid` is ordered by its bytes, read and written in JSON as text, and a parameter of `std/db`; `uuid.v4()` and `uuid.v7()` make one from the system's secure random bytes, the same in each run of a test (SPEC §13.6) |
| Regular expressions | `import "std/regex"`: `regex.compile("\\d+")` and `is_match`, `is_whole`, `find`, `find_all`, `captures` (with named groups), `replace_all`, `split`, in Ayu; matched in time linear in the text whatever the pattern (no back-references, so no ReDoS; look-around later), with Go's matches; `$` is the end of the text and `\d` is `[0-9]` |
| Hashes | `import "std/hash"`: `hash.hex(hash.sha256(data))`; `hash.hmac_sha256(key, message)` signs a message with a `Secret[Bytes]` key, and the `Hmac` it gives has no `==`: `mac.same(signature)` compares every byte, so the time it takes says nothing of a guess; `hash.same(a, b)` for two `Bytes`; not for a password (SPEC §13.6) |
| DER and PEM | `import "std/der"`: `der.pem(text)?` gives the blocks of a PEM text, and `der.read(bytes)?` the ASN.1 value of a key or a certificate, in DER only (BER's other ways of writing one are errors, as they hid forged signatures), nested at most 32 deep; `der.write(value)` and `der.to_pem(label, bytes)` write them (SPEC §13.6) |
| RSA signatures | `import "std/rsa"`: `rsa.public_key(pem)?` reads a certificate's or a public key's RSA key (or `public_key_jwk(n, e)`), and `rsa.verify_sha256(key, message, signature)` checks an RS256 signature; `rsa.sign_sha256(rsa.private_key(secret_pem)?, message)?` makes one. Keys under 2048 bits, even exponents and encrypted keys are errors when read (SPEC §13.6) |
| JSON Web Tokens | `import "std/auth"`: `let claims: Claims = auth.verify(token, keys, auth.rules(issuer: ..., audience: ...))?` checks an RS256 token (only RS256: `none` and HS256 are refused), its key by `kid`, `exp`, `nbf`, `iat`, `iss` and `aud`; `auth.fetch_keys(url)?` reads a JWKS or Google's certificates; `auth.with_keys(url, fn(cache) { ... })` holds them for a server, fetched again when stale, and `cache.verify(token, rules)` checks with them; `auth.sign(claims, key, kid)?` makes one (SPEC §13.6) |
| CSV | `import "std/csv"`: `csv.read(text)?` reads the rows as a type by the names of the first row, and `csv.write(rows, bom: true)?` writes them, with a `'` before text a spreadsheet would run as a formula and the byte order mark Excel needs said each time (`csv.first_row` for a file written a row at a time); `csv.fold_file(path, init, f)` folds over a file's rows a chunk at a time, so a file of some hundreds of MB is read in the memory of a chunk and a row; a `csv.reader()` is fed bytes from elsewhere (`feed`, `finish`) |
| URLs | `import "std/url"`: `url.from(t"${base}/users/${id}?tag=${tag}")?` writes each value as one segment of the path or one value of the query, so it cannot add another; `url.parse(text)?` reads a URL one way, and refuses what readers take differently (`user@host`, a `\`, a space) |
| Maps | `Map.new().insert("a", 1)`, `m.get(k)` (`Option[V]`), `get_or(k, default)`, `contains(k)`, `remove(k)`, `len()`, `keys()`, `values()`, `entries()` (arrays; `Array[(K, V)]`), `Map.from_list(pairs)`, `fold(init, f)`; `==` and `"${m}"` (`{a: 1}`). `update(k, f)` changes the value a key has, in place. Keys implement `Hash`, `Eq` and `Ord` (`derives Eq, Ord, Hash`), and are walked in order. A map is a value: `insert` returns a new map, and one that nothing else holds is changed in place (a hash table in the prelude, a constant number of steps on average). `SortedMap[K, V]` is the same as a tree, O(log n) however it is held |
| JSON | `import "std/json"`: `struct Todo derives Json { ... }`, then `json.write(todos)` and `let todos: List[Todo] = json.read(text)?`; enums derive it too (`"Red"`, `{"type": "Circle", "value": 1.5}`); `@json(name: "created_at")` before a field or a constructor names it in the JSON, `@json(strict)` before a struct refuses keys that are not its fields, `@json(omit_none)` leaves a `None` out, and `@json(names: "camelCase")` names every field by a rule; the traits are `ToJson` (`to_json`) and `FromJson` (`from_json`), `derives Json` being both, so a type that derives only `FromJson` is read from a request and cannot be put in a response; by hand for another shape; `json.parse(text)` and `json.Value` for JSON whose shape is not known; errors that say where: `todos[0].done: expected a Bool, found a String` (SPEC §13.6) |
| Database | `ayu check app.ayu --db` checks each statement against the database without running it, a search built with `db.all_of` for every filter it can have, and the rows of `db.values` and the fields of `db.set`: a column that is not there, a parameter of the wrong type, a column that may be null read as what is not an `Option`. `import "std/db"`: SQL is a template and only a template, `pool.rows(t"select id, email from customers where plan = ${plan}")`, so a value is a parameter and never a part of the statement; rows are read as types by column name (`derives FromJson`), `insert ... returning id` as an `Int`; `pool.transaction(fn ...)`; `db.ping(url)` for a readiness check; errors to match on (`db.Unique(constraint)`) that do not say what a row held. Postgres, through a driver in the host, inside TLS (verified) to a database on another machine or when the URL's `sslmode` says so (SPEC §13.6, §6.1) |
| Command-line arguments | `import "std/args"`: a struct that `derives Args` is the program's arguments, `dry_run: Bool` the flag `--dry-run`, an `Option` one that may be left out and an `Array` one given again; `@arg(positional)`, `@arg(short: "j")` and `@arg(help: "...")` say what the type cannot; an enum that derives `Args` is a program of commands (`tool upload ...`); `pub fn main() -> Int with Env, Stdio = args.run(f)` writes the help made from it and ends with 0, 1 or 2; an error names the option and never what was given (SPEC §13.6) |
| Settings | `import "std/config"`: `config.read()` reads the environment as a struct, `PORT` as the field `port: Int`; an error names the variable and not what it holds (`PORT: expected an Int`); a `Secret` that is set to nothing is an error (`API_KEY: is empty`); a field that takes a list reads the items between commas (`HOSTS=a, b`), and one that takes a struct the variables that start with its name (`db: Database` reads `DB_URL`); `config.load("settings.yaml")` reads a file (YAML, TOML or JSON), and the environment over it; `config.from(vars)` is pure, for a test (SPEC §13.6) |
| HTTP server | `import "std/http"`: `http.serve(8080, app)` with `fn app(req: http.Request) -> http.Response`, or `http.server().on("0.0.0.0", port: 8080).run(app)` to say more; a request that comes too slowly is answered 408 (10 seconds for the head, 30 for the body, unless `.head_timeout(d)` and `.body_timeout(d)` say otherwise), and a connection beyond 1000 at one time 503 (`.max_connections(n)`); a connection carries its requests one after another (keep-alive) and is closed when idle for 75 seconds (`.idle_timeout(d)`); `req.route(["GET /todos/:id", ...])` and `at.param("id")`; `req.json()` and `http.json(200, x)`; middleware as functions around a handler (`http.wrap(app, [logged, http.under("/api", guarded)])`), the first outermost; CORS that compares origins whole and never joins every origin with credentials (`http.cors(["https://app.example.com"])?.credentials()`); cookies that are `HttpOnly`, `Secure` and `SameSite=Lax` unless they say otherwise (`res.with_cookie(http.cookie(name, value)?.max_age(d))`, `req.cookie(name)`), where a value a cookie cannot hold is an error and a name that comes twice is no cookie; everything but `serve` is pure, so a server is tested without a network (SPEC §13.6); a route given to `run_streaming` takes its body not read yet, as a linear `http.Incoming` it folds over in pieces (`body.fold(init, f, limit: n, within: d)`) or refuses, and answers in pieces through a linear `http.Outgoing` (`body.reply().stream(head, init, next, within: d)`), where a response that cannot be finished is cut and not ended; `res.gzipped(req)` sends the body in gzip where the request takes it, response by response (never every response, because of BREACH), and `body.reply().gzipped(req)` a response in pieces, each sent as it is given; a form with files (`multipart/form-data`) is read whole as a type, `let p: Profile = req.multipart()?` with a file as an `http.File`, or in pieces as it comes, `body.fold_multipart(req, init, f, limit: n, within: d, parts: m)`, and a file's name is given without its directories |
| HTTP client | `http.fetch(url)`, or `http.client().timeout(Duration.s(5)).bearer(token).send(http.request("POST", url).with_json(x))`: HTTP/1.1, and `https://` with TLS 1.3 and 1.2 (rustls), certificates always verified against the public authorities built into the runner or those of `.trust(pem)`, and `.client_cert(cert, key)` for mutual TLS; a connection is kept for the next call to the same place (keep-alive), looked at before it is used, and a request it dropped is sent again only if it may be (`GET`, not `POST`), unless `.keep_alive(false)`; a `Response` whatever its status and `http.ClientError` when there is none; every call has a timeout (30 s unless said), bounded bodies (10 MiB, `.max_body(n)`), no redirect followed unless `.max_redirects(n)`, secret headers kept out of recordings and errors, `.public_only()` against SSRF, a cancelled task's call stopped, and a `traceparent` in a traced run; bodies in pieces: `.get_fold(url, init, f, limit: n)` folds over a body of any size as it comes, `.send_unfold(req, init, next)` sends one in chunks, and `.get_range(url, from: a, len: n)` reads a part of one, from a 206 or cut out of a 200, each piece kept beside a recording (SPEC §13.6); a body in gzip is read for the program, within `max_body` as read (as Go does) |
| Errors | `let n = parse(s)?` gives the value inside `Ok`, or returns the `Err` from the function (also `Some` / `None` in a function that returns an `Option`). The error types must match. A `Result` left unused on a line of its own is a compile error (discard one on purpose with `let _ = f()`). `o.unwrap_or(d)`, `is_some()`, `map(f)`, `ok_or(e)`; `r.ok()`, `err()`, `is_ok()`, `unwrap_or(d)`, `map(f)`, `map_err(f)` |
| Error provenance | An `Err` carries where it came from without a change to its type: where it was made, then each `?` that passed it on (`["config.ayu:3 read", "config.ayu:9 load"]`), and notes, `read(path).note(t"reading config ${path}")?`, a template like a log message, made only for an `Err`. Only logs show it: `log_error(t"failed: ${e}")` adds `err.trace` and `err.notes`, and no expression reads it, so equal errors stay equal and `ayu diff` and the verifier are unaffected. Kept by `?`, `Err(e)` again (also after `let e2 = e`), `map_err` and `join`; passing `e` to a function or putting it in another value drops it. The `Ok` path costs what it did |
| Closures | `fn(x) { x * k }` captures `k` by value. Function types carry capabilities: `fn(Int) -> Int with Stdio`, or a capability variable: `fn twice[e](f: fn(Int) -> Int with e, x: Int) -> Int with e` needs what `f` needs. A lambda's header may say its capabilities as a declaration does: `fn(x: Int) -> Int with Clock { ... }`. Named functions are values too: `xs.map(double)`, and one generic over capabilities is instantiated where it is used |
| Builtins | `print(Int)` and `print(String)` (need `Stdio`), imported from the host as `ayu:stdio.print` and `print_str` only when used; `eprint(...)` writes to standard error (`ayu:stdio.eprint`). SPEC §6.2 lists the builtins' names, which a program's functions may not have |
| Loops | `for x in xs { ... }` over a list or an array, `for (k, v) in m` over a map (in key order), `for i in 0..n` (or `1..=n`) over a range, and `for v in ch` over a channel. The pattern may be a tuple or a struct pattern: `for (i, x) in xs.enumerate()`, `for Point { x, y } in points`. `while cond { ... }`. `break` and `continue` work in both |
| Channels | `let ch = chan(16)` (`chan(0)` is unbuffered), `ch.send(v)` (a `Result[(), String]`), `ch.recv()` (a `Result[T, String]`), `ch.close()`. `for v in ch { ... }` receives until the channel is closed and empty. Sending on a closed channel, closing it twice, or `recv()` on a closed, empty one fails. Need `Spawn` |
| Tasks | `let t = spawn f(x)` runs a call on a thread; `t.join()` waits for its result, as a `Result[T, String]`. Functions and `school { }` blocks wait for the tasks they spawn, and a task's failure (a division by zero or a stack too deep included) travels up through `join` and schools; `t.try_join()` gives it as a value instead, `Err` with what it says. Need `Spawn` (`join` needs nothing) |
| Green threads | `ayu run` and executables run a program with tasks on [greent](https://github.com/azihsoyn/greent-wasmtime): tasks are green threads on as many OS threads as there are cores (`AYU_WORKERS`), and a task waiting on a channel, `join`, `sleep`, a socket or the database parks alone (`pingpong` in [bench/concurrent](bench/README.md#tasks-and-channels) is about 30 times faster). `AYU_RUNTIME=threads` gives each task an OS thread, as `ayu test`, recording and tracing do (SPEC §8.4) |
| Cancellation | `t.cancel()` asks a task, and the tasks it spawned, to stop: their `recv`, `send`, `join`, `sleep` and network calls (`accept`, `read`, `write`, ...) give `Err("cancelled")` instead of waiting, so `?` ends them; a call that need not wait still completes. A `Db` statement running then is stopped on the server, and a transaction the task leaves open rolls back. `cancelled()` is for loops that never wait. `for v in ch` ends, and a `select` takes its `cancelled() => ...` arm (one without it goes on waiting: it has no `Err` to give). `school(deadline: Duration.s(5)) { ... }` cancels the tasks still running in it when the time is up (needs `Clock`), and a server that got SIGTERM cancels the requests still in flight after `AYU_GRACE_MS` (25 s). Need `Spawn` |
| Select | `select { v = jobs.recv() => handle(v), quit.closed() => stop(), cancelled() => give_up(), else => idle() }` receives from the first channel that has a value (`closed()`: is closed and empty). Arms are tried in order; `cancelled()` is ready, when none is, in a cancelled task; without `else` it waits. Needs `Spawn` |
| Network | `listen(port)` gives a `Listener` on localhost, `listen_on(host, port)` one on any address (`"0.0.0.0"`); a listener has `accept()`, `port()`, `is_open()` and `close()`. Port 0 is any free port, which the host also writes to stderr (`listening on 127.0.0.1:N`). SIGTERM or ^C closes every listener, so a server stops accepting and finishes the requests in flight (`http.serve` returns `Ok`), cancelling those still running after `AYU_GRACE_MS` (25 s); a program with no listener stops at once. A `Conn` has `read()` (UTF-8 text up to 4 KiB, never ending inside a character; `""` at the end), `write(text)`, `read_bytes()` and `write_bytes(bytes)` (`Bytes` as they come), `set_deadline(d)` (a `Duration`: reads and writes after it fail; `Duration.zero()` clears it), and `close()`. All but `close` and `set_deadline` return `Result[_, String]` (`let conn = server.accept()?`). They need `Net`, block only the calling task, and are imported from `ayu:net` |
| Probes | With `AYU_ADMIN_PORT` set, `ayu run` and an `--exe` serve `GET /livez` and `GET /readyz` on that port from the host (`200 ok`, or `503` with the reason), so a probe never waits behind the program's requests. Readiness is off before a listener is open and once a shutdown begins; otherwise it is the program's readiness check, `@health(ready) fn ready() -> Result[(), String] with Fs { ... }`, called with a time limit (`AYU_READY_TIMEOUT_MS`, 800 ms). On SIGTERM readiness turns off at once, the listeners close after `AYU_DRAIN_MS` (5 s with an admin port, else 0), and the requests still running are cancelled at `AYU_GRACE_MS` (25 s): within Kubernetes's 30 s |
| Executables | `ayu build app.ayu --exe` appends the program to a runner: `ayu-runner` (about 3.5 MB: the host, greent's scheduler and its Wasmtime runtime, without the compiler or Cranelift), with the program compiled ahead of time for the runner's target, so it starts without compiling (hello world 3.6 MB and 9 ms to its first line, where it was 18.5 MB and 21 ms with `ayu` as the runner). Its tasks run on greent, as under `ayu run`; a module with tasks carries its code for OS threads too, for `AYU_RUNTIME=threads` and tracing. `--runner` names a runner built for another platform, x86-64 or arm64; `ayu` reads its target from the file. A damaged payload, or code for another Wasmtime, architecture or engine settings, is refused (SPEC §12.9) |
| Interop | `extern "math" fn twice(n: Int) -> Int` declares a function the host provides (a Wasm import `math.twice`). It takes and returns `Int`, `Float` and `Bool`, needs `Ffi`, and its `requires` and `ensures` are checked at run time on each call, since the verifier cannot read the host's code; callers still rely on its `ensures` |
| Comments | `// ...` |

Current limitations:

- Heap objects, tasks and channels included, are reference counted and freed (atomically in programs with threads; SPEC §9).
- Tests sit beside the code in ordinary files; test files (`fib_test.ayu`) come later.
- No `Mutex` or `Atomic`: threads share values through channels and `join`.
- No `spawn { ... }` blocks (a task is a call, `spawn f(x)`), no `loop` with `break value`,
  no type aliases (`type`, `newtype`), no hexadecimal or binary literals.
- No `restrict`, no `ayu deps` / `ayu impact`, and no extensions for
  `lint` and `test`.
- No TLS for servers yet: a server is put behind a proxy that adds TLS. The HTTP client
  calls `https://`, and `std/db` connects to Postgres inside TLS (SPEC §13.6, §6.1).
- A generic `pub` function is not exported from the module (it has no single Wasm
  signature); other packages can still call it.
- Every *(later)* in [SPEC.md](SPEC.md) is something not built yet.

## How it works

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
          tokens    AST       typed IR   wasm-encoder
```

- `src/lexer.rs` — hand-written lexer with line/column positions; `selfhost/lexer` is the same lexer written in Ayu, the first step to self-hosting (`ayu run selfhost/lexer -- file.ayu` prints the tokens, and `tests/selfhost.rs` checks that both agree)
- `src/parser.rs` — recursive descent parser with precedence climbing for binary operators; `selfhost/parser` is the parser written in Ayu (`ayu run selfhost/parser -- file.ayu` prints the syntax tree)
- `src/typeck.rs` — type checking and name resolution into a typed IR with resolved local indices; `selfhost/typeck` is its rewrite in Ayu, begun with the steps before function bodies: loading the packages a program imports, adding the prelude, and collecting the declarations
- `src/codegen.rs` — Wasm emission via [`wasm-encoder`](https://crates.io/crates/wasm-encoder)
- `src/effects.rs` — capability sets; `src/caps.rs` — the `ayu caps` report
- `src/endpoints.rs` — the `ayu endpoints` list: typed endpoints and the shape of their types, as JSON
- `src/holes.rs` — typed hole reports for `ayu check`; `src/json.rs` — JSON output helpers
- `src/prelude/` — the part of the standard library written in Ayu, one file per topic, read as one text (`List`, `Map`, methods of built-in types, the standard traits)
- `src/runtime/` — runs modules with [Wasmtime](https://wasmtime.dev) for `run` and `test`: greent's patched Wasmtime, and greent itself for the tasks of `ayu run` (`greent.rs`)
- `src/exe.rs` — executables (`ayu build --exe`): the payload format, what a runner says about itself, and running the program an executable carries; `src/runner.rs` — `ayu-runner`, that and nothing else
- `src/trace.rs` — spans from trace points, the profile, and Chrome trace / OTLP output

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
