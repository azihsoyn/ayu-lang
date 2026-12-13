# Ayu language specification (draft)

Status: **draft v0.1**. The surface syntax is provisional.
Sections marked *(later)* are planned but not part of the first implementation milestones.

Name: *Ayu* (鮎), the sweetfish. Its kanji is 魚 "fish" + 占 "divination": a language that
tells you the outcome before you run it. Source files use the `.ayu` extension, and the
toolchain command is `ayu`.

## 1. Goals

**Where Ayu is going.** Two aims decide what gets built, and what does not:

- **Know what a program will do before it runs.** The name says it: 鮎 is the fish with
  divination in its character. Every feature should let a person, or a tool, learn more about
  a program without running it in production: its shape (types), what it may touch
  (capabilities, §6), what it computes and where it can fail (contracts and proofs, §7.1),
  whether every interleaving is right (§8.5), what a change breaks or changes (`ayu compat`,
  `ayu diff`), and how its work grows with its input. What already happened can be known
  exactly too (record and replay, §12.8). This is what lets people trust code they did not
  read line by line, which matters more as AI agents write more of it. So a program
  cannot tell a debug run from a release run (§12.12): the mode changes only what the
  runtime writes for a person, and what was proved, tested or recorded holds in both.
- **Speed in the class of Go and Rust, always pursued.** Ayu may not match them everywhere,
  but the gap is measured against their versions of the same programs (`bench/`) and kept
  closing. What Ayu knows ahead of time is also how it gets faster: a check that is proved
  away costs nothing (§4, Int arithmetic), and a fact the compiler knows is one the machine
  does not have to test.

A feature that serves neither aim needs a strong reason. One that makes programs harder to
predict, such as implicit conversions or user macros (§2), is turned
down even when it is convenient.

1. **Compiles to WebAssembly with real multithreading.** A program with threads has the
   standard [wasi-threads](https://github.com/WebAssembly/wasi-threads) layout (shared
   memory, `wasi.thread-spawn`, `wasi_thread_start`), so threads run 1:1 on a wasi-threads
   host and M:N on one that schedules guest threads as fibers (e.g.
   [greent](https://github.com/azihsoyn/greent-wasmtime)). Its capabilities are imports of
   its own (`ayu:stdio`, `ayu:net`, ..., §6.1), so a program that uses one needs a host
   that provides Ayu's imports: the `ayu` runner, an executable from `ayu build --exe`, or
   the page runtime of `--target web`.
2. **Go-like simple concurrency.** `spawn`, channels and `select`, without `async`/`await` or
   function coloring.
3. **Expressive types.** Algebraic data types, generics, traits, exhaustive pattern matching.
   Everything is an expression but an assignment (§5).
4. **Functional feel.** Immutable values by default, first-class functions, pipelines.
5. **Verification.** Contracts (`requires` / `ensures` / `invariant` / `decreases`) checked
   statically by an SMT solver. Lean-style theorems and tactics later.
6. **Fast.** Compiled ahead of time to native code through Wasm, M:N scheduled on the
   host, with checks the compiler proves unnecessary left out. Measured against Go and Rust
   versions of the same programs (`bench/README.md`).
7. **AI-native.** Easy for both humans and language models to read, write and repair (see §2).
   Typed holes let an AI fill in code that the compiler then verifies (§7.3).
8. **Interop.** Call into and be called from C, Rust and other Wasm code (see §10).
9. **Capabilities.** Every effect a function may perform appears in its type, and the compiled
   module imports only the host functions those effects need (§6).
10. **Reproducible concurrency.** Thread interleavings can be recorded, replayed and
    systematically explored (§8.5).
11. **Fast, explainable builds.** A content-addressed build cache with early cutoff, and
    tools that show what depends on what (§13).
12. **Tracing out of the box.** Every program can be traced with OpenTelemetry without
    changing its source, and traces follow work across tasks and threads (§12.7).
13. **Enterprise SaaS native.** What a business application must not get wrong is in the
    types: an API's contract (§10.6), its settings (§13.6, `std/config`), secrets and
    personal data that must not reach a log (§4, Secrets), what each dependency may
    touch (§6), and who a request acts for and what it may do (§16, "Authentication and
    authorization").
14. **Cloud native, Envoy native.** A program runs well on Kubernetes and in a service
    mesh without extra code: probes, a shutdown that matches the platform's, the mesh's
    headers and deadlines followed, and calls to other services routed by xDS with or
    without a sidecar. Ayu can also be what runs inside Envoy, as a Proxy-Wasm filter (§16,
    "Cloud native").

## 2. Design principles ("AI-native")

- **Familiar surface, distinctive semantics.** The syntax deliberately looks like Rust,
  MoonBit and Go, because models (and people) write familiar syntax correctly. What sets
  Ayu apart is in the types and the toolchain, not in novel notation: capabilities,
  contracts and holes, verified concurrency, and explainable builds.
- **One obvious way.** No implicit conversions, no user-defined macros, and only a small,
  fixed set of operators that can be overloaded through traits. An error's provenance
  (§5) is not a conversion: it travels beside the error, never in its type, so `E` is the
  same type with or without it and `?` still needs the same `E`.
- **Signatures are documentation.** Top-level items need full type annotations. Inference
  is local only, inside function bodies. A signature says what a function may do (its
  capabilities), which the compiler checks, and what it may cost (§7.1), which `ayu test`
  measures.
- **Small, regular grammar.** It can be parsed by recursive descent with a single token of
  lookahead in nearly every case. Generics use `[T]`, not `<T>`, so `a < b` is never ambiguous.
- **One canonical formatter.** `ayu fmt` has no options.
- **Machine-readable diagnostics.** `check --json` and `lint --json` give errors and
  findings with their spans, and lint findings with their fixes (§12). Stable error codes
  are *(later)*.
- **Single-file spec.** This document is one file, so that a model can search it as a
  whole (`ayu mcp`'s `docs` tool, §12.10). It is too long to read in one sitting, or to
  fit in every context window: the table of contents and the section numbers are the way
  in, and an agent usually reads the sections it needs.

## 3. Lexical structure

- Comments: `// line` and `/// doc comment`. A doc comment says what the declaration right
  below it (after its attributes) does, for its users; `ayu docs` and `ayu mcp` show it,
  and only it. A `//` comment is a note on the code. A `///` block at the top of a
  package's first file, before a blank line, is the package's.
- Statements end at a newline. The rule follows Go: a newline ends a statement when the
  line's last token could end an expression. `;` is allowed but `fmt` removes it.
- **Line continuation.** This is the one rule (`src/lexer.rs`, and the header parser);
  other sections refer to it. A line goes on to the next one when:
  - it ends with a token that cannot end an expression: an operator (`+`, `&&`, `==`,
    `|>`, ...), `=`, `->`, `=>`, `,`, `.` or an opening bracket;
  - it is inside a `${ }`, where newlines are ignored, or the next line closes the `( )`
    or `[ ]` it is in;
  - the next line starts with `|>`, with `.name` (a method call or a field), or with `&&`
    or `||`, which cannot start an expression; lines that hold only a comment between
    them are passed over, so a comment may stand between the steps of a chain;
  - in a function's header, the next line starts with `with`, `requires`, `ensures`,
    `same as` or `cost` followed by a name or a number (§7.1), `=` or, after a clause,
    the body's `{`; in a `while` loop's, with `invariant`, `decreases` or, after one,
    the `{`.

  Anything else that starts a line starts a statement, or in `( )` and `[ ]` the next
  element of the list: a line that starts with `+` or `-`
  is a new expression (`-x` is one), so a long sum ends its line with the operator. A long
  condition can break either way:

  ```ayu run
  fn fits(name: String) -> Bool =
    name != ""
      && name.len() <= 8
      && !name.contains(" ")

  pub fn main() with Stdio {
    let ok = fits("ayu") &&
      !fits("a fish")
    print("${ok}")
  }
  ```

  ```output
  true
  ```
- **Separators.** The elements of a list, in `( )`, `[ ]` or `{ }` (arguments,
  parameters, type arguments, arrays, tuples, patterns, fields, variants, arms), are
  separated by `,`, by a line end, or by both; any list may end with one, and `,,` is an
  error. A `;` written out separates statements only. In `( )` and `[ ]`, `ayu fmt` writes
  a list on one line with `, ` between its elements and none after the last, and a list
  over several lines with a line end after each element and no `,` (a `,` after `*`,
  which ends no element, stays). *(later)* The same for the lists in `{ }`, which it
  leaves as written.

  ```ayu run
  fn area(
    w: Int
    h: Int
  ) -> Int = w * h

  pub fn main() with Stdio {
    let sizes = [
      (2, 3)
      (4, 5)
    ]
    for s in sizes { print(area(s.0, s.1)) }
  }
  ```

  ```output
  6
  20
  ```

- **Nesting.** Brackets, blocks, types, patterns and prefix operators nest at most 128
  levels deep, and one expression is at most 256 levels deep, counting each binary
  operator, call or field after a value, `|>` and `else if` of a chain as a level. An
  array literal is one level however many elements it has: `[1, 2, ..., 10000]` is no
  deeper than `[1]`, though an element nested deeply still counts. The same holds for
  the arguments of a call, the fields of a struct literal and the holes of a string
  template. Past either, the program is a compile error (`nested too deeply`), not a
  compiler that runs out of stack.
- Identifiers: `snake_case` for values and functions, `UpperCamel` for types, traits and
  constructors. The compiler enforces this, so a name always shows its namespace: the
  first letter says which kind of name it is, and a name that mixes the cases is an error
  that gives its spelling (`myFunc` is written `my_func`, `My_Point` `MyPoint`).
- **Reserved words.** These are never names:
  - keywords: `fn`, `pub`, `let`, `var`, `if`, `else`, `match`, `while`, `for`, `in`,
    `break`, `continue`, `return`, `with`, `requires`, `ensures`, `invariant`,
    `decreases`, `where`, `spawn`, `school`, `select`, `struct`, `enum`, `true`,
    `false` and `_`;
  - the other words that start an item: `trait`, `impl`, `newtype`, `capability`,
    `extern`, `import`, `test` and `bench`.

  The words the grammar reads in one place only (`as`, `derives`, `pick`, `omit`,
  `partial`, `cost`, `same`, `t` before a `"`) are names everywhere else.
- Literals:
  - integers: `42`, `1_000`; *(later)* `0xff`, `0b1010`
  - floats: `3.14`, `1e9`
  - characters: `'a'`
  - strings: `"text ${expr}"`, with interpolation of any value whose type implements
    `Show` (§4). Escapes are `\"`, `\\`, `\n`, `\r`, `\t`, `\0`, `\$` and `\u{...}`.
    Only the pair `${` starts an interpolation, so `$` and `{` alone are plain
    text (`"$5"`, `"{\"a\": 1}"`), and `\${` writes `${` itself. There is no `$name`
    shorthand and no format mini-language; formatting is a method call. *(later)*
    Formatting methods such as `"${x.fixed(2)}"`.
  - template literals: `t"select ${id}"`, a string right after a `t`; not a String
    (§4, template literals)
  - unit: `()`

## 4. Types

| Type | Meaning | Wasm representation |
| --- | --- | --- |
| `Int` | 64-bit signed integer; arithmetic whose result does not fit fails, as division by zero does, and wrapping around is asked for by name (below) | `i64` |
| `Float` | IEEE 754 double | `f64` |
| `BigInt` | Signed integer of any size, from the prelude | struct: a sign and an `Array[Int]` of base-10^9 limbs |
| `Decimal` | Exact decimal number: a `BigInt` coefficient times 10^-scale, from the prelude | struct: the coefficient and the scale |
| `Bool` | `true` / `false` | `i32` |
| `Char` | Unicode scalar value | `i32` |
| `String` | Immutable UTF-8 text | pointer to an RC heap object |
| `Unit` / `()` | No information | (no value) |
| `(A, B, ...)` | Tuple | RC heap object (small tuples may be unboxed later) |
| `Array[T]` | Persistent array; updated in place when uniquely owned | RC heap object |
| `Bytes` | Persistent array of bytes, as `Array` is | RC heap object |
| `List[T]`, `Map[K, V]`, `Option[T]`, `Result[T, E]` | Standard library | RC heap object |
| `fn(A, B) -> R` | Function value (closure) | RC heap object (table index + environment) |
| `Chan[T]`, `Task[T]` | Concurrency primitives (§8) | RC heap object in shared memory |
| `Mutex[T]`, `Atomic[T]` *(later)* | Shared mutable state (§8.3) | RC heap object in shared memory |

**`Int` arithmetic implemented:** `+`, `-`, `*`, unary `-`, `/` and `%` fail when the
result does not fit in 64 bits, `MIN / -1` and `MIN % -1` included (`MIN % -1` would be
0, but it fails as in Rust, so `%` and `/` agree):
``integer overflow in `+` at 3:12 in 'total'``. Each operator is a site of its own (kind
`overflow` in `ayu:sites`, §7.1), so an overflow is a failure like a division by zero: it
stops the program, fails the task it happens in (`join` passes it up, `t.try_join()` gives
its text as an `Err`, and `std/http`'s guard turns it into a 500, §13), and backtraces,
`ayu why` and recordings show it as they show any failure. Comparisons do not fail, and
neither do conversions: `x.to_int()` on a `Float` saturates (below). Bit operations are
methods, not operators (below).
- Wrapping is written out: `a.wrapping_add(b)`, `wrapping_sub(b)`, `wrapping_mul(b)` and
  `wrapping_neg()` give the result modulo 2^64, for hashes, checksums and random number
  generators. `a.checked_add(b)`, `checked_sub(b)` and `checked_mul(b)` give an
  `Option[Int]`, `None` where the operator would fail. The `wrapping_` methods are the
  compiler's (one Wasm instruction each); the `checked_` ones are the prelude's, with
  contracts the verifier knows. `n.abs()` is the distance from zero, and fails for the
  smallest Int, as `-n` does.
- Why fail rather than wrap: correctness comes first. A sum that wraps around is a wrong
  answer that looks like a right one, and for money or counts that is worse than
  stopping. Swift traps on overflow, and so does Rust in debug builds; Ayu does it in
  every build, and leaves wrapping to the code that says so. `ayu check --verify` proves
  where an operation cannot overflow (§7.1), and `ayu build --verify` leaves out the checks
  it proves.
- Cost: Wasm has no overflow flag, so each check is a comparison or two and a branch to
  code out of the way. `x + 1` compares the result with `x`; `c - x` and `x * c` (with
  `c` written in the code) check that `x` is in range; `a + b` and `a - b` test the
  operands' and the result's signs; `a * b` tests that both fit in 32 bits, and only if
  they do not, divides. A divisor written as a number other than 0 and -1 needs no check
  at all. After its check, `x * 3`, `x * 5`, `x * 9` and `x * 17` are a shift and an
  add, which the machine does as one instruction: `3 * n + 1` in `collatz` of `bench/`
  ran 2.8% faster (`tests/small_multiplies.rs`).
- The compiler leaves out the checks it proves cannot fail, in every build: it follows
  the interval each `Int` variable lies in through a function, from literals, `len()`
  (never negative), `x % c`, the bit methods (`x.bit_and(255)` is in [0, 255],
  `count_ones()` in [0, 64]), and the conditions of `if`, `while`, `match` arms and guards,
  `assert` and `requires`, on each side of the branch (an early `return` included); a
  loop's variables are followed until their intervals stop growing: two rounds as they
  are, so that `x = (x * a + c) % m` from a seed in 0 to `m - 1` is known to stay
  there, then with each bound that still moves taken all the way. What a function
  returns is known where it is called: an `Int`, and the `Int` in an object it returns
  (`Ok(n)`, `Some(n)`, a struct with one), which a `match` or a `?` takes out, so
  `digit(a)? * 10 + digit(b)?` has no check when `digit` gives `Ok` of 0 to 9 only (on
  `bench/`'s `results`, about a quarter of the time). What a private function is given
  is known too, from the calls of it in the program: `make(depth - 1)` has no check when
  every call gives `make` 0 to 20 and it stops at 0 (2% of `bench/`'s `trees`). A `pub`
  function, a test, a closure and a spawned function are given anything, as is one
  whose arguments have not settled after 64 rounds. So `n - 1` in the
  `else` of `if n < 2` and `i + 1` in `for i in 0..n` have no check; a division has no
  zero check where its divisor cannot be 0, no `MIN / -1` check where the dividend
  cannot be `MIN` or the divisor -1, and a shift none where its amount is 0 to 63
  (`x.shift_left(n.bit_and(63))`). A product by a constant is a multiple of it, so
  `i * 64 + j` with `j` in 0 to 63 checks the product only: the largest multiple of 64
  an `Int` holds is 63 below the largest `Int` (the place of element `j` of row `i`).
  A `/` or `%` whose dividend cannot be negative and whose divisor is at least 1 is
  the unsigned instruction, which gives the same number and by a constant is the
  cheaper one (nothing to correct for a negative dividend): a loop of
  `x = (x * 1103515245 + 12345) % 2147483648` and `x % 2001` takes 40% less time, and
  `bench/`'s `topk` 12% (`tests/unsigned_division.rs`).
  `lo <= x && x <= hi`, for an `Int` variable and constants (each side either way
  round, `<` or `<=`), is one unsigned comparison of `x - lo` with `hi - lo`, where
  the two would be a comparison, a branch and another comparison: `d >= 0 && d <= 9`
  in `bench/`'s `results` takes it 13% less time (`tests/range_and.rs`).
  A condition `x * x <= n` (or `<`, either way round) bounds `x` by the square root
  of the most `n` can be, either side of 0: the product was checked, or the
  comparison would not have been reached. `while i * i <= n` in a sieve with `n` at
  most 2,000,000 keeps `i` within 1414, and the inner loop's `j = i * i` and
  `j = j + i` need no check: `bench/`'s `sieve` takes 7% less time
  (`tests/square_bound.rs`).
  One thing is assumed rather than shown: a run takes fewer than 2^62 steps, over a
  century at a step a nanosecond. A variable that a loop writes only as `n = n + 1`
  (or `1 + n`), and that comes into the loop below 2^62, then stays below what it came
  in with plus 2^62, so a loop's counter has no check: `count = count + 1` in
  `bench/`'s `collatz` takes it 4 to 8% less time (`tests/ranges.rs`). One that adds
  more, is given anything else in the loop, or comes in unknown (a parameter) keeps
  its check.
  Their sites stay, as empty lines of `ayu:sites`
  (§7.1). It changes no result: it is not `--verify`, and `AYU_NO_RANGE=1` turns it off.
- On the benchmarks of `bench/` the checks left cost little or nothing measurable, but
  where a body is little else than checked operations around recursive calls they show:
  `fib`, with only its `+` checked, takes about 15% longer than with no checks (it was 50%
  with `n - 1` and `n - 2` checked too), and `trees`, whose `depth - 1` and sums are not
  proved, about 25%.
- Bits are methods, on the 64 bits of the two's complement: `a.bit_and(b)`, `bit_or(b)`,
  `bit_xor(b)` and `bit_not()`; `a.shift_left(n)`, `shift_right(n)` (arithmetic: the sign
  bit is copied in, so `(-8).shift_right(1)` is `-4`, rounding toward negative infinity
  where `/` rounds toward zero) and `shift_right_unsigned(n)` (logical: zeros come in);
  and `count_ones()`, `leading_zeros()` and `trailing_zeros()` (0 to 64). Each is one or
  two Wasm instructions (`i64.and`, `i64.shl`, `i64.popcnt`, ...), for hashes, encodings,
  checksums and flags (`examples/bits.ayu` writes base64 and FNV-1a with them).
  - `a.rotate_right32(n)` and `rotate_left32(n)` rotate a 32-bit word: the low 32 bits
    of `a`, unsigned, by `n` modulo 32, so the result is 0 to 2^32 - 1 and a rotation
    never fails (rotating by 32 is rotating by 0, not a wrap nobody asked for). Hashes
    and ciphers of 32-bit words (SHA-256, ChaCha20, MurmurHash3) are written with them,
    and each is one `i32.rotr` or `i32.rotl`: written with shifts in 64 bits, a
    rotation of a word was four instructions and a mask, and `std/hash`'s SHA-256 took
    14% longer. A 64-bit rotation is written with the shifts:
    `x.shift_left(13).bit_or(x.shift_right_unsigned(51))`.
  - A shift's amount must be 0 to 63. Wasm takes it modulo 64, which would be a wrap
    around nobody asked for, so outside that range the shift fails, at a site of its own
    (kind `shift`, §7.1), as an overflow does:
    ``shift by 64 out of range in `shift_left` at 3:12 in 'f'`` (`t.try_join()` gives
    the same without the amount). An amount written in the code is checked when
    compiling instead: `x.shift_left(64)` does not compile, and one in range costs
    nothing at run time.
  - `shift_left` is a bit operation, not a multiplication: the bits shifted out are
    dropped, and it never fails for that (`1.shift_left(63)` is the smallest `Int`). For
    arithmetic, `*` fails on overflow and `checked_mul` gives `None`.
  - Why methods: the operators are a small, fixed set (§2), `|` already separates
    patterns and starts `|>`, and bit operations are rare outside hashes, encodings and
    flags, so a name says more than a symbol there. Gleam (`int.bitwise_and`) and Elm
    (`Bitwise.and`) chose the same.
  - `ayu check --verify` and `ayu diff` compute them exactly, on bit-vectors (§7.1).

```ayu run
fn flags(read: Bool, write: Bool) -> Int =
  (if read { 4 } else { 0 }).bit_or(if write { 2 } else { 0 })

pub fn main() with Stdio {
  let f = flags(true, false)
  print("read: ${f.bit_and(4) != 0}")
  print("write: ${f.bit_and(2) != 0}")
  print((-8).shift_right(1))
  print((-1).shift_right_unsigned(60))
  print(255.count_ones())
  print(2147483649.rotate_right32(1))
}
```

```output
read: true
write: false
-4
15
8
3221225472
```

```ayu error out of range
pub fn f(x: Int) -> Int = x.shift_left(64)
```

**`String` implemented so far:** literals with interpolation of any `Show` value, and the
escapes `\"`, `\\`, `\n`, `\r`, `\t`, `\0`, `\$` and `\u{1F41F}` (1 to 6 hex
digits naming a Unicode scalar value, as in a `Char`); `+` (concatenation), `==` and `!=`; `s.len()` (bytes); `to_string()` on any `Show`
value; `print(String)`; and `assert_eq` on strings, which shows both sides
as quoted text. Methods for parsing text: `find(p) -> Option[Int]`, `contains(p)`,
`starts_with(p)`, `ends_with(p)`, `substring(from, to)` (byte offsets, clamped to the string,
so it never fails; a new string, as `subbytes(from, to)` on a `Bytes` is new bytes: the word `slice` is kept for a part that is not copied), `trim()` (ASCII whitespace) and `to_int() -> Option[Int]` (an optional
sign and decimal digits, within `Int`), `to_float() -> Option[Float]` (what Rust's
`f64::from_str` reads: a sign, digits with a point before, among or after them, an exponent,
or `inf`, `infinity` or `nan` in any case; the nearest Float, halfway to the even one, and
infinity past the largest; the reader `std/json` uses), `to_float32() -> Option[Float32]`
(the same texts, as the nearest `Float32`), `split(sep) -> Array[String]`,
`split_once(sep) -> Option[(String, String)]` (before and after the first `sep`),
`to_upper()` and `to_lower()` (ASCII only, as `Char`'s: other characters stay as they
are; sixteen bytes an instruction, so a megabyte takes 0.1 ms and a header's name 13 ns),
`replace(from, to)` (every occurrence, left to right and not overlapping; an empty
`from` occurs nowhere, as with `split`), `repeat(n)` (`s` written `n` times; empty for
`n <= 0`; built by doubling, in as many steps as `n` has bits) and
`lines() -> Array[String]` (without `\n` or `\r\n`; a last line break starts no empty
line). The search under `find`, `contains`, `split`, `split_once`, `replace` and
`lines` looks for the pattern's first byte in 16 bytes at a time (Wasm's 128-bit
vectors, as `decode_utf8` on a `Bytes` below) and compares the rest only where it is:
two megabytes are cut into lines of 200 bytes in 0.33 ms, where a search byte by
byte took 1.26 ms (`tests/str_find.rs`). `==` and the order of two strings (`<`,
`compare`) also read 16 bytes at a time, and a string shorter than that in two reads of
8 or of 4 bytes: two equal megabytes are compared in 0.1 ms where they took 0.7, and two
header names in 1.6 ns where they took 2.8 (`tests/str_equal.rs`). `split` by one byte
(a path's `/`, a comma) counts the separators the same way, makes the array once with
room for every part and cuts them in one go: a path of seven parts takes 62 ns where
it took 107 (`tests/str_split.rs`). Byte offsets can split a UTF-8 character; `Char`
iteration will give a safe way to walk text. A string is a pointer to `[0] len | [4..] UTF-8 bytes`, after the object
header of §9. Literals sit in a data segment below the heap with a negative count, so they
are never freed.

```ayu run
pub fn main() with Stdio {
  match "name = ayu = fish".split_once(" = ") {
    Some((key, value)) => print("${key}: ${value}")
    None => print("no =")
  }
  for line in "first\r\nsecond\n\nfourth\n".lines() {
    print("[${line}]")
  }
}
```

```output
name: ayu = fish
[first]
[second]
[]
[fourth]
```

**`Array[T]` implemented:** a growable array whose elements sit side by side, for
indexing and appending in constant time where a `List` takes linear time. It is a value
like any other: `a.set(i, x)`, `push(x)` and `pop()` return a new array and leave `a` as
it was. When the array they are given has no other reference, which Perceus arranges for
the usual `a = a.set(i, x)` (its last use moves it there, §9), they change it in place
instead of copying it, so a loop of updates costs what it would with a mutable array.
Only a shared array is copied (once: the copy is then unique), and an array that must
grow doubles its capacity, so `push` is amortized constant time.
- **`[1, 2, 3]` is an `Array`**: the sequence a program gets when it writes one, as in
  Rust, Go, Swift and Kotlin, since it is the one that is fast to index, to walk and to
  build (`bench/`: the same work is several times faster on an array than on a list).
  `[]` is the empty array, of the element type its use gives it. The literal is built in
  one allocation, each element written to its place in the order written, and is one
  level of the tree however many elements it has (§3).
- **A `List`** (`Cons(first, rest)` and `Nil`, an enum of the prelude) stays for what a
  linked list is good at, a sequence that shares its rest with others (a syntax tree, a
  stack with many tops). One is written `[1, 2, 3].to_list()`, or with `Cons` and `Nil`.
  There is no literal of its own, and a literal does not become a list where one is
  expected: `fn f(xs: List[Int])` called as `f([1, 2])` is an error that names both
  types (no implicit conversions, §2).
- Making an array otherwise: `Array.new()`, `Array.with_capacity(n)`, `Array.filled(n, x)`
  and `xs.to_array()` on a `List`. `filled` writes its elements at once, the bytes of
  an `Array[Bool]` or a `Bytes` with `memory.fill`: a million numbers in 0.27 ms where
  a push for each took 0.56, a million bytes in 0.01 (`tests/array_fill.rs`).
- Reading: `a.len()`, `a.get(i) -> Option[T]`, `a.at(i)` with `requires 0 <= index <
  len()`, `last() -> Option[T]`, `is_empty()`, `for x in a`, `map(f)`, `filter(keep)`,
  `fold(init, f)`, `reverse()`, `zip(b)`, `enumerate()`, `find(f) -> Option[T]`,
  `all(f)`, `any(f)`, `contains(x)` (when `T` is `Eq`), `join(sep)` (on `Array[String]`) and `to_list()`:
  what a `List` has under the same names, with the same results. Arrays alone have
  `take(n)`, the first `n` elements (all when there are fewer, none for `n <= 0`), and
  `sum_by(groups, key, value) -> Array[Int]`: for each group `0..groups`, the sum of
  `value(x)` over the elements whose `key(x)` is that group, in one pass that calls each
  function once per element in order (a key outside the groups counts in none; a count is
  `value` giving 1). `==` and `"${a}"` (`[1, 2, 3]`) for elements with `Eq` and `Show`.
- Changing: `set(i, x)` (same `requires` as `at`), `push(x)`, `pop()` (an empty array
  stays empty).
- Ordering: `sort()` by `compare` (when `T` is `Ord`), and `sort_by(cmp)` by a function
  that, as `compare` does, gives a negative `Int` when its first argument goes first, 0
  when either may, and a positive one when the second does. Both are stable (equal
  elements keep their order) merge sorts, and give a new array as `push` does.
- The compiler implements `len`, `push`, `pop`, `at` and `set`; the index check of `at`
  and `set` is inline and fails with a `requires` site of its own (`'at' requires 0 <=
  index < len()`). Four more primitives that only the prelude can call (`raw_get`, `raw_set`, `raw_push`,
  `raw_pop`) trap on an index out of range. The other methods are prelude code built on
  them, so memory stays safe even where a contract is not checked.
- `ayu check --verify` models arrays exactly (§7.1), so the index checks of `at` and
  `set` are goals: proved where a contract or the code shows the index in range,
  refuted with an array as the counterexample (`a = []`) elsewhere.
- Layout: `[0] len | [4] capacity | [8..] slots`, 8 bytes per element, after the object
  header of §9. An `Array[Bool]` keeps an element in one byte, as `Bytes` does: a
  million flags take a megabyte, not eight, and a sieve over two million runs in 6.7
  ms where it took 8.2 (`tests/array_bool.rs`). Dropping an array drops its elements.

**`Slice[T]` implemented:** a part of an array, from one index up to another, that is
not copied: it holds the array and where the part is. It is a value like any other, and
read only. `slice` means this, a part that is shared; a copy of a part of a `String` or
a `Bytes` is `substring(from, to)` or `subbytes(from, to)`.
- Making one: `a.as_slice()` (all of `a`) and `a.slice(from, to)`, with `requires 0 <=
  from && from <= to && to <= len()`: the indexes are checked, not clamped as
  `substring`'s are, so a part that is not there is found by `--verify` or fails where it
  is asked for. `s.slice(from, to)` is a part of a slice, counted from the slice's start.
- Reading: `len()`, `is_empty()`, `at(i)` (with `requires 0 <= index && index < len()`),
  `get(i) -> Option[T]`, `last()`, `for x in s`, `fold(init, f)`, `find(f)`, `all(f)`,
  `any(f)`, `contains(x)`.
  `map(f)`, `filter(keep)`, `reverse()` and `to_array()` give an `Array`. There is no
  `push` or `set`: to change the elements, make an array of them.
- `==` (when `T` is `Eq`) is the same elements in the same order, wherever they are;
  `"${s}"` is as an array's, `[1, 2]`. A slice and an array are not compared: there is no
  implicit conversion (§2), so it is `s == a.as_slice()`.
- **Which to take.** A function that others call takes an `Array`. A `Slice` is for a
  function that goes through a sequence a part at a time, calling itself with the rest;
  it is called with `a.as_slice()`.
- While a slice is held, its array has a reference more: a change to the array then
  copies it once, and the slice keeps what it had. A small slice of a large array keeps
  the whole array; `to_array()` lets go of it.
- The elements of a slice are not of a linear type (below): a slice could give one out
  twice.
- It is written in Ayu, in the prelude: a struct of the array, the start and the count.
- A `match` takes one apart by its length, as it does an array (§5, "Array patterns"):
  `[] => ...`, `[first, ..rest] => ...`, where `rest` is a slice.

**`Bytes` implemented:** binary data, an array of bytes. It is an `Array` whose elements
take one byte each: the same primitives (`len`, `at`, `set`, `push`, `pop`), updated in
place in the same way, and the elements are `Int`s from 0 to 255.
- Making one: `Bytes.new()`, `Bytes.with_capacity(n)`, `Bytes.filled(n, b)`, and
  `s.to_bytes()`, a string's UTF-8 bytes.
- Reading: `b.len()`, `get(i) -> Option[Int]`, `at(i)`, `is_empty()`, `for x in b`,
  `fold(init, f)`, `to_list()`, `subbytes(from, to)` (clamped, as `substring` on a string),
  `concat(other)`, `==` and `"${b}"` (below). `subbytes` and `concat` copy
  their bytes at once (`memory.copy`, through a primitive of the prelude's that checks
  its range itself): a megabyte is cut out in 12 microseconds, where a loop that
  pushed each byte took 730 (`tests/bytes_append.rs`).
- Shown: `"${b}"` is `b"..."`, the printable ASCII (0x20 to 0x7e) as it is but `"` and
  `\` escaped (`\"`, `\\`), and every other byte written one way: `\n`, `\r` and `\t`
  for 0x0a, 0x0d and 0x09, else `\x` and two hex digits in lower case (`\x00`, `\x7f`,
  `\xc3\xa9` for `é`: the bytes are not read as UTF-8). So `"GET /\r\n".to_bytes()`
  shows `b"GET /\r\n"`, the text is always printable ASCII on one line, which a terminal
  or a log line takes as it is (no escape sequence, no line break, no bidirectional
  control), and no two byte strings show the same. It is the whole of the bytes, cut
  nowhere, as a `to_string()` is a value and not only a view. A hash or a key is shown
  with `hash.hex(b)` (§13.6), which other tools write too. A `b"..."` literal, if the
  language gets one, reads exactly this text back, escapes and all, and has no holes.
  `b.preview(n)` (`requires n >= 0`) shows the first `n` bytes the same way and, if
  there are more, how many there are in all, after the closing quote, where no byte's
  escape can write it: `b"GET /" ... (1500 bytes)`. With `n` at least `b.len()` it is
  `"${b}"`. It is what a log line wants of a body whose size the peer chose.
- Changing: `set(i, b)` and `push(b)`, whose `requires` also checks that `b` is a byte
  (`'push' requires 0 <= byte <= 255`), and `pop()`.
- Text: `b.decode_utf8() -> Option[String]` is `None` unless the bytes are UTF-8 (no
  byte that cannot start a character, no character cut short or encoded longer than it
  needs, no surrogate, nothing beyond U+10FFFF), so a `String` stays valid UTF-8.
  A run of ASCII is passed 16 bytes at a time: `raw_scan(from, x, y, lo, hi)`, which
  only the prelude and the standard packages can call (it is safe with any arguments,
  and kept out of programs so that it is no part of the language; `std/json` finds the
  end of a string with it, a quote, a backslash or a control character, and `std/csv`
  the end of a run of a field's plain bytes, `tests/csv_runs.rs`), gives the
  index of the first
  byte at or after `from` that is `x` or `y`, or below `lo`, or `hi` or above (the
  length where there is none), and the module compares 16 bytes with each in one
  instruction of Wasm's 128-bit vectors, which Wasmtime and the browsers have; the
  last bytes, fewer than 16, go one at a time. It never reads past the end, and gives
  what a loop over single bytes gives (`tests/bytes_scan.rs`). A megabyte of ASCII is
  checked in 0.07 ms where the loop in Ayu took 1.3 ms.
- Layout: `[0] len | [4] capacity | [8..] bytes`, after the object header of §9.

**`Char` implemented:** a Unicode scalar value (an `i32`). Literals `'a'`, `'鮎'`,
`'\n'`, `'\''`, `'\u{1F41F}'`. Comparisons (`<` and friends by code point) and `==`; no
arithmetic: `c.to_int()` gives the code point and `n.to_char()` an `Option[Char]` (`None`
outside 0..=0x10FFFF or for a surrogate). `to_string()`, interpolation and `print` give
its UTF-8 text. ASCII-only helpers: `is_digit()`, `is_alpha()`, `is_whitespace()`,
`to_upper()`, `to_lower()` (other characters answer `false` / stay as they are; Unicode
tables would make every program that uses them larger). Character patterns in `match`
(`'a' => ...`). `s.chars()` decodes a string into an `Array[Char]`; it is prelude code over
an internal byte accessor, so a string cut inside a character by `slice` decodes its
stray bytes as single characters rather than failing.

**`Float` implemented:** literals `1.5`, `2.0`, `6.02e23`, `1e9` (a point needs digits on
both sides, so `5.to_string()` stays an `Int` call); `+ - * /`, comparisons, `==`, unary
`-`. **No implicit conversion**: `1 + 1.5` is a type error, and `n.to_float()` /
`x.to_int()` convert (`to_int` rounds toward zero; NaN gives 0 and out-of-range values the
nearest `Int`, Wasm's saturating conversion). `%` is `Int` only. Methods `floor()`,
`ceil()`, `trunc()`, `round()` (half away from zero), `sqrt()`, `abs()`, `min(y)`,
`max(y)`; `Float.pi()` and `Float.e()`, `to_radians()` and `to_degrees()`; `sin()`, `cos()`,
`tan()`, `asin()`, `acos()`, `atan()`, `y.atan2(x)` (the order of C's `atan2(y, x)` and Go's
`math.Atan2`), `exp()`, `ln()`, `log10()`, `log2()`, `pow(y)` and `rem(y)` (C's `fmod`: the
sign of `x`, and NaN for `rem(0.0)`), `min(y)` and `max(y)` IEEE 754's (Wasm's `f64.min`
and `f64.max`: a NaN on either side gives NaN, and `-0.0` is less than `0.0`; `Float`'s
`Ord` has them, so a generic `T: Ord` gets the same), with C99's edge cases (`(-0.0).pow(-1.0)` is `-inf`,
NaN to the power `0.0` is `1.0`, `(-8.0).pow(1.0 / 3.0)` is NaN). These are written in Ayu in the
prelude, ported from musl's (fdlibm's, and Arm's for `exp`, `ln`, `log2` and `pow`), so
every host gives the same bits. `==` is IEEE equality (NaN is not equal to itself).
Text (`to_string`, interpolation, `print`): 15 significant digits, correctly rounded, with
trailing zeros dropped, as Lua's `%.14g` does, so `0.1 + 0.2` shows as `0.3`. It always
has a point or an exponent (`2.0`, `1.0e-6`, `1.5e20`); scientific form is used below
`1e-5` and from `1e15`. The formatter is written in Ayu in the prelude (scaling by powers
of ten in double-double arithmetic, so no digit is off), not imported from the host, so
imports stay exactly the program's capabilities. `s.to_float()` reads one from text (above).

**`Float32` implemented:** IEEE 754 single precision, for numbers kept by the million
(an embedding, a matrix of weights, samples of sound), where half the memory matters more
than the digits. There is no literal of its own: a float literal is a `Float32` where one
is expected (`let x: Float32 = 0.1`, an argument, a field, the other side of a `Float32`'s
`+`) and a `Float` everywhere else, and it is then the `Float32` nearest to what is
written. Nothing converts unasked: `n.to_float32()` on an `Int` (rounded once, to the
nearest) and on a `Float` (to the nearest; beyond the range, `inf`), `x.to_float()` (the
same number, always), `x.to_int()` (as a `Float`'s). `+ - * /`, comparisons, `==`, unary
`-`, and `floor()`, `ceil()`, `trunc()`, `round()`, `sqrt()`, `abs()`, `min(y)`, `max(y)`
give the bits a single-precision machine gives; for the rest of `Float`'s (`sin`, `pow`,
...), convert. Its text is the fewest digits that read back as the same `Float32`, in
`Float`'s form (`0.1`, `2.0`, `1.0e-6`).

```ayu run
fn norm(v: Array[Float32]) -> Float32 {
  var sum: Float32 = 0.0
  for x in v { sum = sum + x * x }
  sum.sqrt()
}

pub fn main() with Stdio {
  let x: Float32 = 0.1
  print(x)
  print(x.to_float())
  print(16777217.to_float32())
  print(norm([0.6, 0.8]))
  print("${x + 0.2 == 0.3}")
}
```

```output
0.1
0.100000001490116
16777216.0
1.0
true
```

A `Float32` is four bytes in an `Array[Float32]` (a million of them, four megabytes: half
an `Array[Float]`'s) and a Wasm `f32` in a variable, so a loop over one is as fast as the
loop over Floats: 200 dot products of a million elements take 0.14 s either way. In a
struct or a variant it has a field of eight bytes, as every value has. `map` over one with
a closure of arithmetic takes four elements an instruction (§5): a million through
`fn(x) { x * k + 1.0 }` take 0.1 ms, half a `Float`'s time. `s.to_float32()` reads what
`s.to_float()` reads, as the `Float32` nearest to the number written (Rust's
`f32::from_str`; it is not always the nearest `Float` rounded again, and the difference
is decided on the digits). In JSON (§13.6) a `Float32` is written with the digits it
shows (`0.1`) and read as the `Float32` nearest to the Float the number is read as; a
number past the largest `Float32` is an error, not infinity. The verifier knows nothing
about it, as with `Float`.

**`BigInt` and `Decimal` (implemented).** Exact numbers, for money and for integers that
do not fit 64 bits. Both are structs of the prelude, written in Ayu, so they work wherever
the Wasm module runs (`ayu run`, the playground, an `--exe`) with no import from the host.

```ayu fragment
let price = match Decimal.parse("19.99") { Some(d) => d, None => Decimal.from(0) }
let net = price * Decimal.from(3)                     // 59.97
let total = (net + net * rate).round(scale: 2, round: RoundHalfEven) // rounded once, as said
let share = total.div(Decimal.from(3), scale: 2, round: RoundDown) // no `/`: both said
let n = BigInt.from(2).pow(100)                       // 1267650600228229401496703205376
```

- **`BigInt`**: `BigInt.from(n)`, `BigInt.parse(s) -> Option[BigInt]` (an optional `+`
  or `-` and decimal digits, leading zeros allowed, nothing else); `+`, `-`, `*` and unary
  `-` (the operator traits, below), `==` and `<` (`Eq`, `Ord`), and `Show` (decimal
  text). `div` and `rem` round toward zero as `Int`'s `/` and `%` do (the remainder has
  the dividend's sign), `div_rem` gives both, and `div_euclid` / `rem_euclid` keep the
  remainder from 0 to `|b| - 1`; each `requires !other.is_zero()`, so dividing by zero
  fails like `Int`'s. `pow(e)` (`requires e >= 0`), `abs()`, `sign()` (-1, 0 or 1),
  `is_zero()` and `to_int() -> Option[Int]` (`None` outside `Int`'s range).
  - Representation: a sign and the magnitude in base 10^9, least significant limb first,
    with no zero limb at the top; zero has no limbs and is never negative. Base 10^9 keeps
    every product of two limbs below 10^18, so the arithmetic fits an `Int` with room for
    a carry and never relies on wrapping around, and the decimal text is the limbs side by
    side (printing and parsing are linear). Multiplication is schoolbook, O(n·m)
    (Karatsuba *later*); division is Knuth's algorithm D.
- **`Decimal`** is `coefficient × 10^-scale` with a `BigInt` coefficient and a scale of 0
  or more: `12.30` is 1230 with scale 2. Its precision is not bounded, so a Postgres
  `numeric` (up to 131072 digits before the point and 16383 after) round-trips exactly; a
  fixed 128-bit decimal would be faster but would refuse some `numeric`s and need its own
  overflow rules.
  - Making one: `Decimal.parse(s) -> Option[Decimal]` reads an optional sign, digits, a
    point with digits after it, then an optional exponent (`-12.30`, `1.5e3`, `2E-4`; the
    exponent from -100000 to 100000). The scale is the number of digits after the point
    less the exponent, and at least 0: `12.30` has scale 2, `1.5e3` is `1500`. `.5`, `5.`,
    spaces, `NaN` and `Infinity` are `None`. `Decimal.from(n)` has scale 0, and
    `Decimal.new(coefficient, scale: n)` gives both (`requires scale >= 0`).
  - Reading one: `d.scale()`, `d.coefficient()`, `is_zero()`, `sign()`, `abs()`.
  - Text keeps the scale: `12.30` shows as `12.30`, never in exponent form, and zero has
    no sign (`-0.00` parses and shows as `0.00`).
  - **Nothing rounds unless asked.** `+` and `-` are exact at the larger scale of the
    two, `*` at the sum of the scales (`1.10 * 2.5` is `2.750`). The operations that drop
    digits take the scale wanted and a `Rounding`, each by its label (§6), so a call says
    which number is the scale: `scale:` wherever a scale is passed, `round:` for the mode.
    - `d.round(scale: n, round: mode)`: to `n` digits after the point (a larger scale adds
      zeros).
    - `d.rescale(scale: n) -> Option[Decimal]`: the same, but `None` where a digit that is
      not 0 would be dropped (`1.50` to scale 1 is `1.5`, to scale 0 `None`).
    - `a.div(b, scale: n, round: mode)`: the quotient at scale `n`, rounded once from the
      exact value (`requires !other.is_zero() && scale >= 0`). There is no `/` on decimals, as
      a quotient of two is not one in general (`1 / 3`).
    - `d.normalized()` drops the zeros at the end of the fraction (`1.500` is `1.5`); it
      never changes the value.
  - `enum Rounding` is Java's `RoundingMode`, each name with `Round` before it so that
    the prelude does not take `Up` or `Floor` from a program: `RoundDown` (toward zero),
    `RoundUp` (away from zero), `RoundCeiling`, `RoundFloor`, `RoundHalfUp` (to the
    nearest, a tie away from zero), `RoundHalfDown` (a tie toward zero) and `RoundHalfEven`
    (a tie to the even neighbor: banker's rounding). On ties, `2.5` gives 3, 2, 3, 2, 3, 2,
    2 and `-2.5` gives -3, -2, -2, -3, -3, -2, -2, in that order. Java's `UNNECESSARY` is
    `rescale`, which gives `None` instead of failing.
  - **Equality is by value**: `1.0 == 1.00`, and `<` agrees, so `Ord` is a total order on
    values and a `Map[Decimal, V]` has one key for both. `a.same_representation(b)` also
    compares the scales, which `Show` makes visible. (Java's `BigDecimal.equals` compares
    scales too, and `compareTo` does not; sets and maps then disagree with `<`, which
    surprises people, so Ayu's `==` is the value.)
  - There is no conversion from a `Float` (its binary value is rarely the decimal that
    was meant) and none to one yet; `"${d}"` and `Decimal.parse` go through text.
- Both implement `Hole[LogValue]`, so a log writes them as JSON strings with every digit
  (`"amount":"12.30"`).
- **JSON** (`std/json`, §13.6): a `BigInt` or a `Decimal` is written as a JSON string
  (`"12.30"`), so a reader with only binary floats loses no digit (an id past 2^53 in
  JavaScript, an amount in any language), and read from a string or from a JSON number
  without a fraction (an `Int`); a number with a fraction or an exponent is refused,
  because the parser has made a `Float` of it and its digits are gone. The string is
  what `BigInt.parse` and `Decimal.parse` read, and nothing else: no spaces, `0x`,
  `1_000`, `1,5`, `NaN` or digits of another script.
- **A database** (`std/db`, §13.6): a `Decimal` or a `BigInt` in a statement
  (`${price}`) is a parameter sent with every digit, which the server reads as the
  column's `numeric`, and a `Decimal` field of a struct that `derives FromJson` reads a
  `numeric` column, whose rows give it as text. A `double precision` column is not read
  as a `Decimal` (its digits are a Float's), nor a `numeric` that is `NaN` or
  `Infinity`, nor one with a fraction as a `BigInt`: each is the error `db.Row`.
- `ayu check --verify` treats both as opaque: their operations are pure functions whose
  contracts are known (`BigInt.from(n)` and `Decimal.from(n)` say when they are zero), not
  what they compute, so a goal about the arithmetic itself is reported as might fail
  rather than proved wrongly, and checked at run time.
- *(later)* Literals (`12.30d`), conversions to and from `Float`, Karatsuba
  multiplication.
- An amount with its currency is not a standard type (§16, "Decided against"):
  `Decimal` and `Rounding` are what money needs of the language, and a currency, its
  digits and how a sum is split are a program's (`examples/invoice.ayu` splits one
  without losing a cent).

**Arithmetic operator traits (implemented).** `+`, `-` and `*` on a struct or an enum call
`add`, `sub` and `mul` of the prelude's traits `Add`, `Sub` and `Mul`, and unary `-` calls
`neg` of `Neg`:

```ayu fragment
trait Add { fn add(self, other: Self) -> Self }   // Sub, Mul likewise; Neg: fn neg(self) -> Self
impl Add for Money { fn add(self, other: Money) -> Money = Money { cents: self.cents + other.cents } }
fn sum[T: Add](xs: List[T], zero: T) -> T = xs.fold(zero, fn(a: T, x: T) -> T { a + x })
```

- Both sides have the same type; there is no conversion (`big + 1` is a type error). The
  set is fixed: `/` and `%` stay `Int`'s (and `Float`'s `/`), since a division of decimals
  needs a scale and a rounding, and the comparisons go through `Eq` and `Ord` as before.
- `Int` and `Float` implement all four, so a function bounded by `Add` takes them too.
  A type parameter without the bound is an error that says to add it
  (`` `+` needs type T to implement trait 'Add'; bound the type parameter: `[T: Add]` ``).
- The prelude's own code calls the functions behind these (`big_add`), never the
  operators on its types, so a program that defines a trait `Add` of its own leaves out
  only the prelude's traits and impls of that name: unlike `==`, `+` is not counted as a
  use of the trait (§4, the prelude).

**The prelude (implemented).** Part of the standard library is written in Ayu, in
`src/prelude/` (one file per topic, read as one text), and added to every program: `enum List[T] { Nil, Cons(T, List[T]) }` and
the functions behind methods of built-in types. A method of a built-in type that the
compiler does not implement itself is the prelude function `<type>_<method>`: `xs.m(args)`
on a `List` calls `list_m(xs, args)`, and `s.m(args)` on a `String` calls `string_m(s,
args)` (likewise `int_`, `float_`, `char_`, `array_` and `bytes_`). The prelude's helpers
that are not methods have other names, and an error for a method that does not exist lists
the type's methods from both sources. As in any package, only the prelude's functions with
`pub` are a program's to call, as functions or as methods; the others are its own
(`libm_high`, `mag_add`), and calling one is an error that says so. Some of the `pub`
ones are there for the standard packages (`decimal_value`, `filled_array`), which are
outside the prelude like any program. So far: `xs.len()`, `reverse()`, `get(i) ->
Option[T]`, `find(f) -> Option[T]`, `all(f)` and `any(f)` (`all` is true of an empty list, `any` false), `contains(x)` (when `T` is `Eq`), `append(x)`, `map(f)`, `filter(f)`, `fold(init, f)`, `join(sep)` (on `List[String]`), `zip(ys)` and
`enumerate()`; and `s.split(sep)`, an `Array[String]`. The functions use loops, not recursion, so long lists do not overflow the
stack. Other functions of the prelude include `Map`, `BigInt`, `Decimal` and
`assert_scales` (§12.2).
- Prelude functions are instantiated only when called, so a program pays only for what it
  uses, and typed holes do not list them.
- A program may define a name the prelude defines (a `List`, `Map` or `Range` of its own,
  `Nil`, `args`). The name then means the program's definition, in the program:
  - The prelude's type of that name stays, for the prelude itself and for imported
    packages, which keep the prelude's meaning: a package's `0..n`, `[a, b]` and `for`
    work whatever types the program defines. It is shown as `prelude:Range`, a name a
    program cannot write. The prelude's methods are not the program's type's: with its
    own `List`, `xs.len()` is a method of its own or none.
  - The prelude's function of that name is left out, along with every prelude item that
    refers to a name left out. (A method call `x.len()` counts as a reference to every
    `<type>_len`, and a comparison or `"${}"` to the trait behind it; `+`, `-` and `*`
    are not, as the prelude never uses them through `Add`, `Sub` and `Mul`.)
- `map`, `filter` and `fold` are generic over capabilities (§5): they need what their
  function argument needs.
- The operators and interpolation go through the prelude's traits (`Eq`, `Ord`, `Show`,
  below); the methods above stay functions of the prelude, found by name, until a lazy
  `Iterator` trait (§14, step 9) can carry them.

User-defined types:

```ayu
struct Point { x: Float, y: Float }

enum Shape {
  Circle(radius: Float)
  Rect(w: Float, h: Float)
}

// enum Option[T] { None, Some(T) } is built in, like Task and Chan
```

**Named fields of a variant (implemented).** A variant's fields may be named, as
`Circle(radius: Float)` above. A value of it, and a pattern for it, then name them as a
call names its labelled parameters (§4): `Rect(w: 2.0, h: 3.0)`, `Rect(w: a, h: b) => a * b`.

- A field the declaration names is always given by its name, so a value or a pattern
  reads the same wherever it is written: `Rect(2.0, 3.0)` is an error (``'Rect' names
  its fields, so they are given by name: field 1 is `w:`, as in 'Rect(w: ..., h: ...)'``),
  and a field it does not name is given by position.
- A variable of the field's own name names it, as in a struct literal or pattern (§5):
  `Rect(w, h: 3.0)` builds one from the variable `w`, and `Rect(w, h) =>` binds `w`
  and `h`.
- A label names the field in its place, in the order declared, and no field is left out
  (a pattern names one it does not use as `h: _`). A label that is another field's name,
  or one where the declaration names none (`Some(value: 1)`), is an error.
- The names change nothing else: a variant is still built and matched by position, and
  `derives Json` reads them as it did (§13.6).

**Invariants (implemented).** A struct may be followed by `where` and a condition over
its fields that holds of every value of it, as a parameter's `where` holds of its value
(§7.1):

```ayu
pub opaque struct Reader {
  bit: Int
  total: Int
  limit: Int
} where 0 <= bit && bit < 8
  && 0 <= total && total <= limit
```

- The condition is a `Bool` expression over the fields, by their names, and pure, as a
  `requires` is (§7). Each part joined by `&&` at its top is a clause of its own,
  checked and reported on its own; a condition with `||` (or `|>`, `..`) at its top is
  one clause.
- Where a value is built (`Reader { ... }`, and so in the functions `derives` adds), the
  values given are passed to a function the compiler adds, `invariant Reader`, that
  `requires` the clauses. So they are checked as any `requires` is: the verifier proves
  them where it can (§7.1), and the rest are checked at run time: `invariant failed at
  4:21: a 'Reader' was built that breaks bit < 8`.
- Where a field of a value is read, the verifier knows the clauses of it, as no value
  of the type is made but through that check: `r.limit - r.total` cannot be negative,
  and `1.shift_left(r.bit)` is in range. Not yet for a generic struct, whose values are
  checked as they are built all the same.
- Only the struct's own package may build one: a public struct with a `where` must be
  `pub opaque` (§13.1), or another package could build one where it is not checked.
- Since a value cannot change, nothing else breaks it: a new value with a field changed
  is built, and checked, like any other. So it is a fact about the type, not about a
  point in the program as a loop's `invariant` is.

**Newtypes (implemented).** `newtype` makes a type of its own from another one, so that
an id is not taken for a count, nor a duration in milliseconds for one in seconds:

```ayu
newtype UserId = Int derives Eq, Ord, Hash, Show

impl UserId {
  fn next(self) -> UserId = UserId(self.0 + 1)
}

fn describe(id: UserId) -> String = match id {
  UserId(0) => "root"
  UserId(n) => "user ${n}"
}
```

- `UserId(41)` builds one, `id.0` reads the value it wraps, and a pattern `UserId(n)`
  takes it apart, in `match`, `let` and wherever patterns go. It is an enum with one
  constructor named as the type, and is written like one everywhere else.
- It is a type of its own: a `UserId` is not an `Int`, nor the other way round, and it
  has none of `Int`'s methods, operators or traits. What it needs it gets from `derives`
  (`Eq`, `Ord`, `Hash`, `Show`, which shows `UserId(42)`) or from impls of its own
  (`impl Add for UserId`).
- It costs nothing at run time: once the program is checked, every newtype becomes the
  type it wraps (`UserId(41)` is `41`, `id.0` is `id`, and an `Array[UserId]` is an
  `Array[Int]`), so it is never on the heap and never counted.
- `opaque newtype` hides the value outside its package: only the package builds one,
  reads `.0` or takes it apart, and others use its functions and methods (§13.1).
- Type parameters as an enum takes them: `newtype Ids[T] = Array[T]`, with
  `impl[T] Ids[T] { ... }`. A newtype may not contain itself (`newtype N = Option[N]`):
  as the value it wraps, that type would have no end, so the error says to make it an
  enum, which stays on the heap.
- `derives Json` (or `ToJson`, `FromJson`) writes and reads the value it wraps:
  `UserId(7)` is `7`, and `Ids(["a"])` is `["a"]`.

**Time (implemented).** Three opaque newtypes of the prelude, each a count of
nanoseconds in an `Int`:

| Type | What it is | Made by |
|---|---|---|
| `Duration` | a length of time, up to about 292 years either way | `Duration.ns(n)`, `.us`, `.ms`, `.s`, `.min`, `.h`, `Duration.zero()`, `Duration.parse("1h30m")` |
| `Instant` | a reading of the monotonic clock, for measuring | `Instant.now()` (needs `Clock`) |
| `Time` | a moment in UTC, from 1677-09-21 to 2262-04-11 | `Time.now()` (needs `Clock`; to the nanosecond), `Time.now_unique()`, `Time.date(y, m, d)`, `Time.unix(s)`, `.unix_ms`, `.unix_ns`, `Time.parse_rfc3339(text)` |

```ayu
fn timed(start: Instant) -> String with Clock {
  let took = start.elapsed()
  if took > Duration.ms(200) { "slow: ${took}" } else { "ok" }
}
```

- A unit is always said: `Duration.ms(200)`, never a bare `200`. The constructors are
  hidden (`Duration(5)` is an error outside the prelude), so this is the one way to make
  one, and an `Int` of milliseconds is never taken for one of seconds.
- `Duration`: `+`, `-` and unary `-` (`Add`, `Sub`, `Neg`), `Eq`, `Ord` and `Hash`;
  `d.times(n)`, `d.div(n)`, `d.abs()`, `d.truncate(m)` and `d.round(m)`; `d.as_ns()`,
  `.as_us()`, `.as_ms()`, `.as_s()` (whole units, toward zero) and `.as_s_float()`. It
  shows as Go shows one (`1h2m3.5s`, `1.5s`, `200ms`, `3µs`, `0s`), and
  `Duration.parse` reads what Go's `time.ParseDuration` reads (a sign, then numbers with
  units `ns`, `us` or `µs`, `ms`, `s`, `m`, `h`, as in `-1.5h` or `2h45m`), exact to the
  nanosecond, with an `Err` that says what is wrong.
- In JSON (`std/json`, §13.6) a `Duration` is written as ISO 8601 writes one
  (`"PT1H30M"`, `"PT1.5S"`, `"-PT30S"`, in hours at most): the format JSON Schema and
  OpenAPI call `duration`, which Java's `Duration.parse` and JavaScript's
  `Temporal.Duration` read. It is read from that (a week as 7 days, a day as 24 hours;
  a year or a month, which have no one length, is refused) or from what
  `Duration.parse` reads, as Go, Kubernetes and Prometheus write one; so `std/config`
  reads `TIMEOUT=30s`. **A number is refused**: it does not say its unit, and Go wrote
  a `Duration` as nanoseconds, so a `30` meant as seconds was 30 nanoseconds.
- `Instant`: `i.since(earlier)` and `i.elapsed()` give a `Duration`; `i.add(d)`,
  `i.sub(d)`; `Eq`, `Ord`, `Hash`. It does not show: its number means nothing outside the
  run.
- `Time`: `t.since(earlier)`, `t.add(d)`, `t.sub(d)`; `t.as_unix()` (seconds, rounded
  down), `.as_unix_ms()`, `.as_unix_ns()`; `Eq`, `Ord`, `Hash`. It shows in RFC 3339,
  with as many digits of the second as it needs (`2026-01-01T00:00:00.5Z`), and
  `Time.parse_rfc3339` reads what Go's `time.Parse(time.RFC3339, ...)` reads, with any
  offset (`+09:00`). A moment outside its range is an `Err` when read, and a contract
  failure for `Time.unix` and `Time.unix_ms`.
- In JSON a `Time` is its RFC 3339 string, in UTC (`"2026-01-01T00:00:00.5Z"`), as Go
  writes one. It is read with `Z` or an offset; **one without an offset is refused**
  (it says nowhere whose 15:00 it is), and **so is a number** (it does not say whether
  it counts seconds or milliseconds). A field whose JSON is a number says so by its
  type: `json.UnixSeconds` (`1767225600`, as Unix and a JWT's `exp` count) and
  `json.UnixMillis` (`1767225600000`, as JavaScript's `Date.now()`), newtypes of a
  `Time` (`f.0` is the Time) that write it rounded down to their unit. Any other form
  is a newtype of one's own with `ToJson` and `FromJson`.
- Measuring and telling the time are kept apart: an `Instant` is not a `Time`, so a
  duration measured across a change of the wall clock is still right.
- **The calendar**, the proleptic Gregorian one, in UTC:
  - `Time.date(2026, 1, 31)` is midnight at the start of that day; the time of day is
    added as a `Duration`. A day that does not exist (`Time.date(2026, 2, 30)`) fails
    the contract rather than becoming another, as Go's `time.Date` makes it March 2 and
    `java.time` refuses it.
  - `t.year()`, `t.month()` (1 to 12), `t.day()`, `t.hour()`, `t.minute()`,
    `t.second()`, `t.nanosecond()`, `t.year_day()` (1 to 366) and `t.weekday()`, a
    `Weekday`: `Monday` to `Sunday`, in ISO 8601's order, with `w.iso_number()` (Monday
    1 to Sunday 7, as `java.time` and PostgreSQL's `isodow`). A `Weekday` has `Eq`,
    `Hash` and `Show` but no `Ord`: the week goes round, so sort by `iso_number()`.
  - `t.add_months(n)` and `t.add_years(n)` keep the time of day, and a day the month
    does not have becomes its last: 2026-01-31 plus a month is 2026-02-28, and
    2024-02-29 plus a year is 2025-02-28, as PostgreSQL's `date + interval`, Temporal
    and `java.time` have it (Go's `AddDate` carries over, to March 3). So adding a month
    and taking one away need not come back to the day it started from. Days are added
    as a `Duration`: in UTC a day is always 24 hours.
  - `t.truncate(d)` and `t.round(d)` go to a multiple of `d` since
    1970-01-01T00:00:00Z: `t.truncate(Duration.h(24))` is the start of its day.
  - A `Duration` holds no months: how long a month is depends on where it starts, so it
    is added to a `Time`, never compared or converted on its own.
- All three are values that never change, and every function on them computes from its
  arguments alone, with nothing shared (no cache, no formatter object), so they can be
  used from any number of threads at once. Only `Time.now()`, `Time.now_unique()` and
  `Instant.now()` read the host's clock.
- `Time.now_unique()` is `Time.now()`, but after every `Time` it gave before in the
  process, from any task: a nanosecond after the last when the clock has not moved on,
  or went back. It is for what must come out in the order it was made, such as a UUID v7
  (RFC 9562 §6.2, method 3), as PostgreSQL keeps the last one it made; not for timing.
- **Dates on the wall**, in no zone: a `Date` is a day of the calendar, from year 1 to
  9999 (a birthday, PostgreSQL's `date`), and a `DateTime` a date and a time of day,
  from 1678 to 2261 as a `Time` (09:00 on a day, before it is known where). Neither is a
  moment: a `Time` is.
  - `Date.of(2026, 12, 31)` (a day that does not exist fails the contract, as
    `Time.date`), `Date.parse("2026-12-31")`; `d.year()`, `d.month()`, `d.day()`,
    `d.year_day()`, `d.weekday()`; `d.add_days(n)`, `d.add_months(n)` and
    `d.add_years(n)` (a missing day becomes the month's last, as for a `Time`);
    `d.days_until(other)`; `d.at(9, 30)`, a `DateTime`; `d.start_utc()`; and
    `t.utc_date()`, the day a `Time` is in UTC. It shows as `2026-12-31`.
  - `DateTime.parse("2026-12-31T09:00:00")` refuses an offset or a `Z`: with one, the
    text is a `Time`. `dt.date()`, `dt.hour()` and the rest as a `Time` has them;
    `dt.add(d)` on the wall clock, where a day is always 24 hours; `dt.add_months(n)`;
    `dt.in_utc()`, and `t.utc_date_time()` back. It shows as `2026-12-31T09:00:00`,
    with as many digits of the second as it needs.
  - Both have `Eq`, `Ord` and `Hash`, and their JSON is the string they show as.
- **Time zones.** A `Zone` is the rules of a place's clocks: an IANA zone
  (`Zone.named("Asia/Tokyo")`), `Zone.utc()`, or one offset all year
  (`Zone.offset(Duration.h(9))`, named `+09:00`). A `Zoned` is a `Time` seen in a
  `Zone`.
  - The zones come from the IANA database the compiler bundles (`src/tzdata`, release
    `2026f`, which `ayu version` prints), never from the host's: a program says the same
    offset on every machine, and in a replay. A newer compiler may say another for a zone
    whose rules changed.
  - A program carries only the zones it can use, which the compiler writes into the
    module. The name given to `Zone.named` must be a literal that the database has: a
    variable is an error that points to `Zone.find`, and an unknown name is one, with the
    name it differs from only in case (`"asia/tokyo"`: did you mean `"Asia/Tokyo"`?).
    `Zone.find(name) -> Option[Zone]` takes a name known when the program runs (an IANA
    name, `"UTC"`, or `"+05:30"`), and a program that can call it carries every zone,
    about 100 kB. One that uses no zone carries none.
  - `z.name()`, `z.offset_at(t)`, `z.at(t)` (a `Zoned`), and `z.start_of(d)`, the first
    moment of a `Date` there (a day that a change skips starts later).
  - `z.time_of(dt)` is the moment its clocks read a `DateTime`, as Temporal's
    "compatible": a reading the clocks skip (02:30, when they go from 02:00 to 03:00) is
    read with the offset before the change, so an hour later (03:30); one they show
    twice is the earlier. `z.resolve(dt)` tells the cases apart: `Exact(t)`,
    `Skipped(earlier, later)` or `Repeated(earlier, later)`, a `Local`.
  - A `Zoned` has `time()`, `zone()`, `offset()`, `date_time()`, `date()` and the parts
    as a `DateTime` has them. `zd.add(d)` is a length of time later; `zd.add_days(n)`
    and `zd.add_months(n)` keep the reading of the clocks, read as `time_of` does, so a
    day of 23 or 25 hours keeps the time of day. It shows as RFC 9557,
    `2026-12-11T18:00:00+09:00[Asia/Tokyo]`, and `Zoned.parse` reads that form,
    refusing an offset that disagrees with the zone at that moment (it calls
    `Zone.find`). Two are equal when the moment and the zone are; it has no order, so
    sort by `time()`.
  - Their JSON is the string they show as: a `Zone`'s name and a `Zoned`'s RFC 9557
    form. Reading either finds the zone with `Zone.find`.
  - Zone abbreviations (`JST`, `CST`) are not kept: one names several zones.
- `Zone.local() -> Result[Zone, String] with Env, Fs` is the host's zone: the
  environment variable `TZ` (`Asia/Tokyo`, `:Asia/Tokyo`, a path into a `zoneinfo`
  directory, or empty for UTC), else the zone `/etc/localtime` links to.
  - That link is read by its own builtin, `fs_local_zone()`, which gives where it points
    and nothing of any file, so `[fs]` need not list `/etc`; the signature still says
    `Fs`.
  - Where the zone came from is logged at `info` (written in a call of a function that
    says `Log`, §6.1), so that a time the program shows can be traced to its source: `time zone Asia/Tokyo from /etc/localtime ->
    /usr/share/zoneinfo/Asia/Tokyo` (attributes `zone` and `source`), or `from
    TZ=Asia/Tokyo`. A zone it cannot find is logged at `warn`, with its source, and is
    an `Err`.
  - Both answers are recorded, so a replay sees the same zone, and `ayu replay
    --override fs.local_zone=...` tries another. A program that calls it carries every
    zone.
- *(later)* Other formats.

*(later)* Type aliases:

```ayu later
type Celsius = Float              // alias, no new type
```

Generics are written `[T]`. A bound is written `[T: Show + Eq]`. Traits:

```ayu
struct Point { x: Float, y: Float }

trait Describe {
  fn describe(self) -> String
}

impl Describe for Point {
  fn describe(self) -> String = "(${self.x}, ${self.y})"
}
```

Methods go in inherent `impl Point { ... }` blocks and are called as `p.norm()`.

**Traits (implemented).**

```ayu
trait Score {
  fn points(self) -> Int
  fn beats(self, other: Self) -> Bool = self.points() > other.points()   // a default
}

struct Card { rank: Int, suit: String }

impl Card {
  fn new(rank: Int, suit: String) -> Card = Card { rank: rank, suit: suit }  // Card.new(3, "♥")
  fn is_face(self) -> Bool = self.rank >= 11                                // c.is_face()
}

impl Score for Card { fn points(self) -> Int = if self.is_face() { 10 } else { self.rank } }

fn total[T: Score](xs: List[T]) -> Int = xs.fold(0, fn(n: Int, x: T) -> Int { n + x.points() })
```

- **Methods.** An `impl` block's functions are methods of its type when their first
  parameter is `self`, and associated functions (`Card.new(...)`) otherwise. Inside the
  block, `Self` is the type. A generic type's impl names its parameters: `impl[T] Box[T]`.
  Methods can be defined for any named type, including `Int` and `String`, and for `()`
  (`impl ToJson for ()`, so that `()` can stand for "nothing" in a generic type), but not
  for a type parameter or a function type. Methods are visible wherever their type is.
- **Traits** declare methods. A method with a body is a default, which an impl may leave
  out. `impl Trait for Type` must give every other method, with the trait's signature
  (`Self` replaced by the type); its capabilities may be fewer than the trait's. A type
  implements a trait at most once (a generic trait, once for each list of arguments). A
  trait's methods cannot yet have type parameters of their own.
- **Bounds.** `[T: Show + Eq]` lets a generic function call the traits' methods on `T`
  (and use the operators below), and their functions without `self` on the type itself:
  with `trait Make { fn make(n: Int) -> Self }`, `fn build[T: Make](n: Int) -> T =
  T.make(n)` makes a value of whatever type `T` is. Likewise `Self.make(n)` in a trait's
  default method, and `Box.make(n)` calls a trait's default function for `Box`. Every call is checked: the type argument must implement
  the traits, or for a type parameter, be bounded by them. A generic impl can require
  bounds too: `impl[T: Show] Show for List[T]`.
- **Generic traits.** A trait can have type parameters, which its methods use like the
  type's: a method of `trait Hole[P]` has the type parameters `Self` and `P`.

  ```ayu fragment
  trait Hole[P] { fn hole(self) -> P }            // the prelude's (template literals, below)
  trait Make[P] { fn make(pieces: Array[String], parts: Array[P]) -> Self }

  impl Hole[Part] for Int { fn hole(self) -> Part = ... }
  impl Hole[Html] for Int { fn hole(self) -> Html = ... }   // the same type again
  impl[T: Show] Hole[Text] for List[T] { ... }

  fn part[H: Hole[Part]](x: H) -> Part = x.hole()
  fn render[T: Make[P], P, H: Hole[P]](pieces: Array[String], xs: Array[H]) -> T =
    T.make(pieces, xs.map(fn(x: H) -> P { x.hole() }))
  ```

  - A bound or an impl gives the trait its arguments, as many as it has parameters:
    `[H: Hole[Part]]`, `[T: Hole[P] + Show, P]`, `pkg.Hole[pkg.Part]`. A type parameter
    that only a bound mentions (`P` above) is decided by it: `render(pieces, [1, 2])`
    where a `Sql` is expected is `T = Sql`, and `P` is what `impl Make[...] for Sql`
    says.
  - One type can implement a generic trait more than once, with other arguments; with
    the same arguments it is an error. A method call on a known type that more than one
    of its impls has (`5.hole()`) means the impl that the arguments fit, decided in this
    order: the only impl, if there is one; else a bound in scope (in `part` above,
    `x.hole()` means `Hole[Part]` whatever type `H` is); else the types around it
    (`let p: Part = 5.hole()`, an argument, the function's result). If that leaves more
    than one, the call is an error that lists them; a type annotation or a function
    bounded by the one meant decides it. Associated functions are chosen the same way:
    `Sql.make(pieces, parts)`, `T.make(...)`.
  - Calls go straight to the impl's function, as for any trait (static dispatch, below).
- **Template literals** *(implemented)*. `t"..."` keeps text apart from the values in
  it, for SQL, HTML, shell commands and anything else where a value pasted into text
  could change what the text means. It is written like a string, with the same escapes
  and the same `${expr}` holes, after a `t` with no space between (`t` alone stays a
  name: `let t = 1`, `t + 1`). It is not a String: it makes a value of the type
  expected where it stands, through two traits of the prelude:

  ```ayu fragment
  trait Template[P] { fn from_template(pieces: Array[String], parts: Array[P]) -> Self }
  trait Hole[P] { fn hole(self) -> P }

  impl Template[Part] for Sql { fn from_template(pieces: Array[String], parts: Array[Part]) -> Sql = ... }
  impl Hole[Part] for Int { fn hole(self) -> Part = Value(self) }
  impl Hole[Part] for Sql { fn hole(self) -> Part = Text(self.text) }   // nested

  fn find(id: Int, active: Bool) -> Sql {
    let only: Sql = if active { t" and active" } else { t"" }
    t"select * from users where id = ${id}${only}"
  }
  ```

  - `t"a ${x} b ${y} c"` where a type `R` is expected is checked and compiled as
    `R.from_template(["a ", " b ", " c"], [x.hole(), y.hole()])`: both are arrays,
    built as the literals `[...]` are, in one allocation each. The pieces are always
    one more than the holes (`t""` is `from_template([""], [])`), and the holes are
    evaluated left to right. An ordinary function takes the value: `conn.one(t"...")`.
  - `R` must implement `Template[P]` for exactly one `P`, which decides what the holes
    become: each hole's type must implement `Hole[P]` for that `P`, so one type can be a
    hole of several templates (`impl Hole[Part] for Int` and `impl Hole[Esc] for Int`
    for an `Html`). A hole whose type has no impl is an error that names the trait with
    its argument (`type Bool does not implement trait 'Hole[Part]', ...`); a `Secret`
    says to take the value out with `.expose()`.
  - `R` is the type expected where the literal stands: an annotation, a parameter's
    type, the function's result, or the other arms of an `if` or a `match`; any use that
    decides it in the body will do, since a literal's type is decided once the body is
    checked. Where nothing does (`let q = t"..."`, or a literal in a hole of another),
    the error asks for a type annotation.
  - **Never a String.** A String where a template's type is expected, or a literal where
    a String is, is a type error (`a t"..." literal makes a value of a type that
    implements Template, not a String; for text use "..."`). There is no conversion either
    way.
  - **Made only by a literal.** Calling `from_template` by hand (`Sql.from_template(...)`,
    `T.from_template(...)`, or inside a closure) is an error, except in the code the
    compiler writes for a literal and inside an `impl Template[...]` block itself. So the
    text of every `Sql` is text the program wrote; a package that must make one from a
    String gives an escape hatch of its own, named so that a reviewer sees it (such as
    `db.unsafe_sql`).
  - **Hole names.** With the prelude's `Template`, a literal is
    `R.from_template_named(pieces, parts, names)`: `names`, an `Array[String]`, holds each hole's expression
    when it is a variable or a field of one (`"user.id"` for `${user.id}`), else `""`.
    Its default is `R.from_template(pieces, parts)`, so a template that does not need
    them implements only `from_template`; logs name their attributes with them (§12.7,
    structured logs). It too is called only by a literal.
  - **Holes that are errors.** When a hole is a variable that has an error's provenance
    (§5), or a `Result`, the literal is `R.from_template_errors(pieces, parts, names,
    errors)`: `errors`, an array, holds each hole's provenance, `Nil` for the others. Its default is
    `from_template_named`, and only the prelude's impls define it (an impl of the
    program's own that does is a compile error), so only logs see them.
  - The typed program keeps each literal as written beside the call it becomes: its
    pieces, its holes' types and the type it makes (`TemplateInfo` on each function), so
    that `ayu check --db` can prepare each template's static text against a database
    (§13.6, `std/db`).
  - *Why.* Interpolation that builds a String is how injection happens: C#'s
    `$"... {x}"` passed to a query API is still text, and injections followed. Java
    previewed string templates (`STR."..."`, JEP 430) and withdrew them in JDK 23 to
    rethink the design; Python moved from f-strings, which make a `str`, to t-strings
    (PEP 750, Python 3.14), which make a `Template` that a library interprets. Ayu takes
    the t-string's shape and makes it typed: the receiving API states its type, the
    literal is checked against it, and no String can stand in for one.
- **Static dispatch.** Generic functions are instantiated for each type (§9), so a trait
  method call is a direct call; there are no trait objects *(later)*.
- **The standard traits** live in the prelude:
  - `Eq` (`eq`, and `ne` by default): `a == b` and `a != b` on a type other than `Int`,
    `Float`, `Char`, `Bool` and `String` call `eq`. `assert_eq` works on any `Eq` type,
    and shows the two sides on failure if the type implements `Show`.
  - `Ord` (`compare`, negative, zero or positive; `min` and `max` by default): `a < b` (and
    `<=`, `>`, `>=`) on a type other than a number or `Char` is `a.compare(b) < 0`.
    Strings compare by bytes, which for UTF-8 is by code points, and lists
    lexicographically.
  - `Show` (`to_string`): `"${x}"` calls it. Its other method, `shown()`, is the value
    as it is shown inside another (an element, an option's value, a field): by default
    its `to_string()`, but a `String` or a `Char` quoted, as a literal that reads back as
    it. So `["a, b"]` shows `["a, b"]` and `["a", "b"]` shows `["a", "b"]`, where both
    were `[a, b]`; `Some('x')` shows `Some('x')`. The quote and `\` are escaped (`\"` in
    a string, `\'` in a character), `${` in a string is `\${`, `\n`, `\r` and `\t` are
    written so, and these are `\u{...}` in lower-case hex, as Unicode 16.0 has them:
    the controls (C0, DEL, C1); the format characters (Cf), the line and paragraph
    separators, and what is drawn as nothing (Default_Ignorable_Code_Point: the
    bidirectional controls, the zero-width ones, the byte order mark, the Hangul
    fillers, the variation selectors, so `"✔️"` is `"✔\u{fe0f}"`, the tags); the
    noncharacters; and private use, which looks like whatever the reader's font says.
    Each character is written one way, so two strings that differ show apart, and a
    shown string cannot break a line, move the cursor or reorder what a terminal draws.
    Other text is as it is (`"鮎 🐟"`, a space of another width), and an unassigned code
    point too: a terminal draws it as a box. The set is fixed for a version of Ayu, and
    a later one may add to it. A `String` on its own (`"${s}"`, `print(s)`) is its text,
    as it was. Every `Show` of the prelude that holds other values calls `shown()` on
    them, and so does a derived one; a program's own `Show` of a container should too.
  - `Detailed` (`detailed`): a value's text with what `Show` leaves out, such as the
    input an error was about. A program calls it where it wants it; the runtime calls
    it only in a debug run, where it writes a value for a person (§12.12). It is not
    derived.
  - `Add`, `Sub`, `Mul` and `Neg`: `+`, `-`, `*` and unary `-` on a struct or an enum
    (above).
  - `Int`, `Float`, `Char`, `Bool` and `String` implement `Eq`, `Ord` and `Show` (`Bool`
    not `Ord`), `Option` and `Result` implement `Eq` and `Show`, and `List` implements
    `Eq`, `Ord` and `Show` (`[1, 2, 3]`), each when its elements do. `()` implements `Eq` and `Show`
    (`()`), so that a `Result[(), E]` compares and shows.
- A program that defines its own `Eq`, `Ord`, `Show`, `Detailed`, `Add`, `Sub`, `Mul` or `Neg` trait leaves out the prelude's,
  and the prelude items that use it (§4, the prelude). Likewise `Template` and `Hole`:
  template literals then use the program's own, which must have the prelude's shape.
- **Deriving (implemented).** `struct Card derives Eq, Ord, Hash, Show { ... }` (or `enum ...
  derives ...`) writes the impls from the fields:
  - `Json`, both traits of `std/json`, and `ToJson` and `FromJson`, each of them: see
    §13.6. `Xml`, `ToXml` and `FromXml` are `std/xml`'s in the same way.
  - `Eq`: equal when the variants are the same and every field is equal.
  - `Ord`: by the variants' order, then field by field, lexicographically.
  - `Hash` (for a `Map`'s keys, above): which variant, then every field, in order.
  - `Show`: `Card { rank: 3, suit: '♥' }` for a struct, `Rect(2.0, 3.0)` and `Dot` for
    variants, each field by its `shown()` (above): `User { name: "Ann" }`.
  - A generic type's impl bounds every parameter: `struct Pair[A, B] derives Eq` gives
    `impl[A: Eq, B: Eq] Eq for Pair[A, B]`.
  - A field whose type lacks the trait is an error at the trait's name in `derives`.
  - `With`, for a struct, is no trait. It writes the struct's own method `with_<field>(v)`
    for each field: a copy with that field replaced. It is how a value that changes one
    field is written, since a struct literal names every field and there is no spread
    (§16). The field that changes is named in the call, as it would be in the literal:

    ```ayu run
    struct Bar derives With {
      running: Bool
      status: String
      runs: Int
    }

    fn finish(b: Bar, ms: Int) -> Bar =
      b.with_running(false).with_status("ran in ${ms} ms").with_runs(b.runs + 1)

    pub fn main() with Stdio {
      let b = finish(Bar { running: true, status: "running", runs: 0 }, 12)
      print("${b.running} ${b.status} ${b.runs}")
    }
    ```

    ```output
    false ran in 12 ms 1
    ```

    A method of the same name written for the struct is an error, as two methods of one
    name are, and `With` on an enum is refused: its values are made by constructors.
- *(later)* Trait objects; supertraits; associated types.

**Derived structs** *(implemented)*. A struct can be declared as some of the fields of
others: the row a table gives, the one an `insert` takes, the few a list shows, a change
that may leave any of them out, the flat row of a join.

```ayu
import "std/json"

struct User derives Json {
  id: Int
  email: PII[String]
  plan: String
  created_at: String
}

struct Order { id: Int, user_id: Int, total: Int }

struct NewUser = User omit(id, created_at) derives Json   // email, plan
struct UserCard = User pick(id, plan) derives Json        // id, plan
struct UserPatch = User omit(id) partial derives FromJson // each field an Option

// select o.id, o.total, u.id as user_id, u.email from orders o join users u ...
struct OrderRow = Order pick(id, total) + User pick(id as user_id, email) derives FromJson

fn card(user: User) -> UserCard = UserCard.from(user)                   // narrows a User
fn row(order: Order, user: User) -> OrderRow = OrderRow.from(order, user) // one value of each part
```

- It is `struct Name[T] = Part + Part ... partial derives ...`. A part is
  `Source[Args] rule`, where the rule is `omit(f, ...)` (every field but these) or
  `pick(f, ...)` (only these), and a part without one keeps every field. One part alone
  needs a rule or `partial` (`struct A = User` would only be a copy); with two or more,
  any part may be bare (`Order + User pick(email)`). `partial` comes last and applies to
  every field. `omit`, `pick`, `partial` and `as` mean this only there: elsewhere they are
  names. A line that ends in `+` goes on to the next (§3, line continuation).
- It is a struct like any other, with a name of its own: Ayu stays nominal (a `NewUser` is
  not a `User`, and no function takes "any struct with an `email`"). The compiler writes
  its fields for it, part by part and each in its source's order, with the source's types
  and its type arguments put in (`struct Page[T] = Paged[T] pick(items, total)`).
  `partial` makes each field an `Option`; one that is an `Option` already stays as it is,
  not `Option[Option[T]]`.
- `pick(id as user_id)` renames a field: it has the source's type and what the field says
  of itself, but its name in the struct is the new one. Only `pick` renames: an `omit` or a
  bare part keeps the names, so to rename a field, pick it.
- Two fields of one name are an error, from two parts or from a rename, and the error
  names both and says `pick(id as ...)`, as `std/db` refuses a row with two columns of one
  name. A join of two tables with an `id` picks one of them under another name.
- What a field says of itself is copied with it: its `@json(...)`, `private`, and a type
  such as `PII[String]` or `Secret[String]`. A renamed field leaves behind the
  `name: "..."` of its `@json`, as the new name is the point, and keeps the rest
  (`omit_none`); the derived struct's own `@json(names: ...)` applies to it as to any
  field. A `@json` on a field of a struct that does not derive `Json` means nothing there,
  and is not an error. What a source says of itself is not copied: its `derives`, its
  `@json(...)` and its modifiers (`opaque`, `linear`). A derived struct says its own, as a
  struct does, and nothing is implied (§2).
- `Name.from(source)` makes one from a value of the source, taking the fields it keeps
  (and, for `partial`, putting each in `Some`). With several parts it takes one value of
  each, in the parts' order: `OrderRow.from(order, user)`, as each field comes from one
  part, and a renamed field from its original. It is still only a narrowing. The sources'
  methods are not copied, and there is no way back but a struct literal: a `User` from a
  `NewUser` needs the fields the `NewUser` does not have.
- A derived struct may be the source of another, declared before or after it.
- It may be `pub`. A struct of another package can be a source only if it is `pub` and
  not `opaque`, and only for the fields that package lets others see: keeping a `private`
  field, by `pick` or by an `omit` (or a bare part) that leaves it in, is an error. Within
  a package a derived struct keeps `private` on the fields it copies. Each part follows
  these rules on its own.
- Errors: a source that is not a struct (an enum, a built-in type, an unknown name), a
  field the source does not have, one named twice in a rule, a rename in `omit`, a rename
  to the same name, a struct that would have no fields or a part that keeps none, two
  fields of one name, the wrong number of type arguments, and a struct derived from
  itself, through any part and through others or not.
- `std/db` reads rows into a derived struct as into any other (`pool.rows` with a struct
  of parts that `derives FromJson`, its columns named as its fields: `u.id as user_id`),
  and `ayu check --db` compares its fields with the statement's columns.
- How: the parser keeps the parts and their rules (and checks the `derives` clause). Once
  every package is loaded, the fields are copied, as another package names their types,
  and then `from` and the `derives` impls are written from them, as for a struct written
  out; the type checker sees an ordinary struct.
- A struct pattern (§5) names every field, so `let UserPatch { email, plan, note } = p`
  stops compiling when `User` gains a field, and says which.
- Spreading a value into a struct literal (`User { id: 1, ..new_user }`) is not planned
  (§16, "Decided against"); `derives With` (above) writes `u.with_id(1)`. A part on a line that starts with `+` is a new line, as
  everywhere (§3, line continuation): end the line before with `+`.

**Attributes** *(implemented)*. An attribute says something about the declaration that
follows it, for the compiler or for a derive to read:

```ayu
import "std/json"

@json(strict)
struct Todo derives Json {
  id: Int
  @json(name: "created_at")
  created: String
}

enum Status derives Json {
  @json(name: "in_progress")
  InProgress
  Done
}
```

- It is `@name(arguments)`, on its own line before what it is about: a function, a struct
  or an enum, a field of a struct, or a constructor of an enum. Several may precede one
  declaration, one to a line. `@experimental` is the one exception: it is about the file,
  and goes at the top of it, before its imports (§13.9).
- An argument of the attributes implemented so far is a lowercase word (`strict`,
  `unused_variable`) or a word with a value (`name: "created_at"`). A value is a literal:
  a string, an integer, a float, `true` or `false`. Arguments are separated by commas, and
  there is at least one. The planned attributes below need more: a string alone
  (`@export("add")`) and a type name (`@plugin(api.SearchEngine)`), so the grammar of
  arguments will grow with them.
- The attributes are a fixed set, each with the places it may stand and the arguments it
  takes. The compiler knows the implemented ones (`src/parser.rs`, `ATTRIBUTES`); the
  others are what this specification plans, and are errors until they are built:

  | Attribute | Status | Before | Says |
  | --- | --- | --- | --- |
  | `@allow(rule, ...)` | implemented | a function | these lint rules do not report here (§12.3) |
  | `@health(ready)` | implemented | a function `fn() -> Result[(), String]` of the main package | it is the program's readiness check, which the admin server's `/readyz` calls (§12.9) |
  | `@json(...)` | implemented | a type that derives `Json`, its fields and constructors | how it is read and written (§13.6) |
  | `@xml(...)` | implemented | a type that derives `Xml`, and its fields and constructors | how it is read and written as XML (`std/xml`, §13.6): on the type `name`, `space` and `strict`, on a field `attr`, `text`, `name` and `space`, on a constructor `name` and `space` |
  | `@arg(...)` | implemented | a field of a type that derives `Args` | how it is read from the command line (§13.6) |
  | `@experimental(feature, ...)` | implemented | the top of a file, before its imports | turns on, for that file alone, experimental features that are syntax (§13.9) |
  | `@export("name")` | *(planned)* | a function | export it from the Wasm module under that name (§10.1) |
  | `@export_c("name")` | *(stage 2)* | a function | make it callable from C or Rust (§10.2) |
  | `@plugin(Trait)` | *(planned)* | the one function of a plugin package | it makes the plugin's value (§10.7) |
  | `@budget(alloc: 0)` | *(replaced)* | a function | by the `alloc` clause of a signature (§9.1) |

- Anything else is an error, never ignored, so that a misspelling cannot silently do
  nothing: an attribute that is not implemented, one in a place it may not stand, an
  argument it does not take, the same argument twice, and `@json` in a type that does not
  derive `Json`.
- An attribute does not change what a program means beyond what its row says: there are
  none that a program defines, and none that run code at compile time.

**Maps (implemented).** `Map[K, V]`, in the prelude, maps keys to values. It is a hash
table written in Ayu, and a value like any other: `insert`, `remove` and `update` return
a new map and leave the old one as it was. A map that nothing else holds is changed in
place, as an `Array` is (§9), so the usual `m = m.insert(k, v)` takes a constant number
of steps on average; one that something else holds too is copied first, whole. The
table's index keeps the top half of each entry's hash beside the entry's place, so a
search passes the entries of other hashes without reading them
(`tests/map_slots.rs`).

```ayu run
pub fn main() with Stdio {
  let words = ["the", "a", "the", "a", "the", "the"]
  let counts = words.fold(Map.new(), fn(m: Map[String, Int], w: String) -> Map[String, Int] {
    m.insert(w, m.get_or(w, 0) + 1)
  })
  print("${counts}")
}
```

```output
{"a": 2, "the": 4}
```

- **Keys** implement `Hash`, `Eq` and `Ord`: `Int`, `Char`, `Bool`, `String`, `BigInt`,
  `Decimal` (`1.0` and `1.00` are one key), an `Option`, `List` or `Array` of those, and
  a struct or enum that `derives Eq, Ord, Hash`. Not `Float`.
- `Map.new()`, `m.insert(k, v)`, `remove(k)`, `get(k) -> Option[V]`, `get_or(k, default)`,
  `contains(k)`, `len()`, `is_empty()`: a constant number of steps on average, and in
  the worst case (keys that collide) as many as the map has keys.
- **What a program sees depends on the keys and values alone**, never on their hashes or
  on the order they were put in. `keys()`, `values()`, `entries()` (arrays: `Array[(K, V)]`),
  `fold(init, f)` (`f(acc, k, v)`, generic over capabilities like `List.fold`), `for (k,
  v) in m` and `"${m}"` (`{a: 1, b: 2}`) go in key order: the entries are sorted for the
  walk (n log n steps), unless the keys were inserted in ascending order and none was
  removed, when they are in order as they are. `==` is the same keys with equal values.
  `Map.from_list(pairs)` builds a map; a later pair's value wins.
- **`m.update(k, f)`** sets `k` to `f` of the value it had (`Some(v)`, or `None`), with
  one search for the key, where `m.insert(k, f(m.get(k)))` makes two. The
  value is taken out of the map first, so `f` is given one that nothing else holds: a
  map inside a map, or an array, is then changed in place. This is how a value inside a
  map is changed:

  ```ayu run
  pub fn main() with Stdio {
    var by_team: Map[String, Map[String, Int]] = Map.new()
    for (team, user) in [("b", "x"), ("a", "y"), ("b", "z"), ("b", "x")] {
      by_team = by_team.update(team, fn(users: Option[Map[String, Int]]) -> Map[String, Int] {
        users.unwrap_or(Map.new()).update(user, fn(n: Option[Int]) -> Int { n.unwrap_or(0) + 1 })
      })
    }
    print("${by_team}")
  }
  ```

  ```output
  {"a": {"y": 1}, "b": {"x": 2, "z": 1}}
  ```

  Written as `by_team.insert(team, by_team.get_or(team, Map.new()).insert(user, 1))`
  the inner map is still in `by_team` when it is added to, so it is copied each time,
  and a loop of n such steps takes n² (`assert_scales`, §12.2, finds it).
- **`SortedMap[K, V]`** is the same map as a tree (an AVL tree), for keys that implement
  `Ord`, with the same methods. Every operation takes O(log n) steps however the map is
  held: one that something else holds too shares all of its tree but the path to the
  key. So it is the map to keep older versions of, and to change a map inside a map
  without `update`; a `Map` is several times faster where neither is needed
  (`bench/README.md`).
- **`Hash`** is `fn hash(self, state: Int) -> Int`: `state` with the value mixed in. Equal
  values give the same result from the same `state`. `derives Hash` folds the fields in,
  in order (and which variant, for an enum); an `impl` written by hand does the same
  with the `hash` of each part. The hash of a `String` (its bytes) and of an `Int`, `Char`
  or `Bool` (eight bytes) is SipHash-1-3, the keyed hash Rust's and Swift's maps use,
  under the key `state` and `state ^ 0x9e3779b97f4a7c15`; a value of several parts is
  hashed part by part, each under the hash of the one before. A string is read eight
bytes at a time, and what is left of it in two reads or three: a key of 1 to 44 bytes
is hashed in 5 ns where it took 10, and looked up in a `Map` in 11.5 ns where it took
16 (`tests/str_hash.rs`). A `Map` starts from the
  run's seed (below), which no program can read, so keys cannot be chosen to collide.
- *(later)* Iterators over a map, and `Set`.

**The hash seed (implemented).** A run has a
hash seed: 64 bits that the prelude's hash tables start each key's hash from, so that a
client who chooses the keys (a JSON object's, a request's headers) cannot make them all
collide and turn every lookup into a walk through the table. `Map` is its only reader
(and `Set`, *(later)*).

- **Results never depend on it.** Only `Map` and `Set` read it, and only to choose a
  key's slot: what they return, the order they walk in and what they print are the same
  under every seed. A program cannot read it: `hash_seed()` is the prelude's, and a call
  of it anywhere else is an error (`'hash_seed' is the prelude's: a Map reads it to place
  its keys, and nothing a program computes may depend on it`). So what is proved, tested,
  compared or recorded holds whatever the seed (§1, the first aim).
- **An `impl Hash` treats `state` as opaque.** `Hash` is
  `fn hash(self, state: Int) -> Int`, a fold over the value's parts that `Map` starts
  from the seed. An `impl` passes `state` on, through the `hash` of each part, and never
  tests it, compares it, or drops it for a value of its own: a hash that ignores `state`
  collides the same way under every seed, and one that looks at it computes something
  that depends on the seed.
- **Work can vary with it.** Which keys collide depends on the seed, and so does how many
  instructions a lookup takes: a count of work (`--max-work`, `assert_scales`, §12.2) may
  come out a little differently from one run to the next. Not under `ayu test`, where the
  seed is fixed (below), so a test's work is the same every time.
- **How it is compiled.** `hash_seed()` reads a mutable `i64` global, exported as
  `ayu_hash_seed`, whose value until the host sets it is a constant that is not 0. A
  module whose code never reaches `hash_seed()` has no such global. No import and no
  capability comes with it, so a function that uses a `Map` stays pure (§6).
- **Where it comes from.** The host draws it once per run and writes the same value into
  every instance before any of its code runs: the main task's, each task's, the
  readiness check's (§12.9), and on greent each instance as greent makes or reuses it
  (§8.4). Maps live in the shared memory and cross tasks, so it is never drawn per
  instance: a task would not find the keys another put in.

  | Run | Its seed |
  | --- | --- |
  | `ayu run`, `ayu bench`, an executable (on greent or on OS threads) | 64 random bits from the operating system, drawn as the process starts; `AYU_DEBUG_HASH_SEED` fixes it |
  | `ayu test` | fixed by the schedule seed (`--seed`, 1 by default; a `--schedule` run takes `--seed`'s), so a test runs the same every time and a failure's seed reproduces it (§8.5) |
  | `ayu replay`, `ayu why`, a counterfactual replay | the recording's (§12.8) |
  | a page of `ayu build --target web` | 64 bits of `crypto.getRandomValues`, as `ayu.js` loads the module, if it has the global; `run(source, { hashSeed })` fixes it |
  | the site's playground | as a page; a test, and a program with threads (which runs under the deterministic scheduler), as `ayu test` |
  | a plugin (§10.7, planned) | the run's, as every instance has: a `Map` crosses into a plugin as a list of pairs and is built again, so another seed would also do, but one seed per run is the simpler rule |

- **`AYU_DEBUG_HASH_SEED=<n>`** fixes the seed of `ayu run`, `ayu bench` and an
  executable, to measure runs that differ in nothing else: a 64-bit integer in decimal,
  signed or not. A value that is not one stops the run before it starts. With it set, a
  run starts with a warning on stderr: `warning: AYU_DEBUG_HASH_SEED is set: maps are
  open to keys chosen to collide; not for production`. `ayu test` and `ayu replay` do not
  read it: their seeds are fixed already.

**Tuples (implemented).** `(A, B)` is a type, `(a, b)` a value and a pattern, for two to
six elements; `(x)` only groups, and `()` is the unit.

```ayu run
fn divmod(a: Int, b: Int) -> (Int, Int) = (a / b, a % b)

pub fn main() with Stdio {
  let (q, r) = divmod(17, 5)        // destructuring: `match e { (q, r) => rest of block }`
  let s = match (q > 2, r) { (true, 0) => "a", (true, _) => "b", (false, _) => "c" }
  print("${(q, r)} ${(q, r).1} ${s}")
}
```

```output
(3, 2) 2 b
```

- They are the prelude's enums `Tuple2[A, B] { Tuple2(A, B) }` to `Tuple6`, so they are
  heap objects like any other enum value, and matching on them is matching on a variant.
  `t.0` reads an element (`t.0.1` the element of an element).
- They derive `Eq` and `Ord` (element by element) and show as `(1, a)`.
- `xs.zip(ys)` and `xs.enumerate()` give lists of pairs, `m.entries()` a map's pairs (an array), and
  `Map.from_list(pairs)` builds a map.

**Linear types (implemented, a first version).** A value of a `linear struct` or
`linear enum` must be used exactly once, so a transaction that is neither committed nor
rolled back, or one used after it was committed, is a compile error:

```ayu
pub linear struct Tx { id: Int, writes: Int }

impl Tx {
  fn commit(self) -> Int = self.writes    // its own methods end it
  fn rollback(self) -> Int = 0
}

fn transfer(tx: Tx) -> Int {
  if tx.id > 2 { tx.commit() } else { tx.rollback() }
}                                         // forgetting both: `tx` is not used
```

- `linear` comes before `struct` or `enum` (after `pub`). It is a keyword there and a
  name everywhere else. It changes what the type checker allows, which an attribute may
  not do, so it is not one.
- A type that holds a linear value through its type arguments is linear too:
  `Result[Tx, String]`, `Option[Tx]`, `List[Tx]`. A struct or enum that has a field of a
  linear type must be declared linear itself.
- **Using** a value gives it away: passing it, returning it, matching on it, putting it
  in another value. Reading a field (`tx.id`) does not.
- Each variable of a linear type is used **exactly once** on every path: not left unused
  when its block ends or the function returns (`return` and `?` included), not used again
  or read after it was used, and used in all branches of an `if` or `match` or in none.
- Only the type's own methods (in its `impl`, taking `self`) may end a value without
  passing it on: they are where it is committed or closed.
- Assigning to a variable that still holds a value is an error, in a loop or not
  (`var conn = open()` then `conn = open()`): it would drop that one. One that was used
  may be given a new value.
- A `var` from outside a loop may be used inside it if it is given a new value before the
  next round: used once each round, refilled before the next.

  ```ayu run
  linear struct Session { sent: Int }

  impl Session {
    fn send(self, q: Int) -> Session = Session { sent: self.sent + q }
    fn close(self) -> Int = self.sent
  }

  fn open() -> Session = Session { sent: 0 }

  pub fn main() with Stdio {
    var conn = open()
    for q in [1, 2, 3] {
      conn = conn.send(q)       // used, and given a new value
    }
    print(conn.close())         // after the loop it holds one: used once more
  }
  ```

  ```output
  6
  ```

  - **On to the next round.** On every path to the end of the body and to each
    `continue`, the variable holds a value exactly when it did as the round began. One
    used in the round and not given a new value is an error ("`conn` is used in this
    loop but not given a new value before the next round"), and so is one given a value
    in a round that began without one and not used in it.
  - **Out of the loop.** Every way out of a loop leaves the variable the same: its
    normal end and each `break`. A `while` or `for` ends normally at the top of a round,
    after its condition, where by the rule above the variable is as it was before the
    loop; so a `break` leaves it so too (holding a value, if it held one before). A
    `while true` has no normal end, and its `break`s agree with each other. After the
    loop the usual rules go on: a variable that holds a value is used once later.
  - **`return` and `?`** in a loop are as anywhere: a path that returns while the
    variable holds a value is an error, and one that returns after it was used is not.
    In `conn = conn.send(q)?`, a failing `send` was given the value, and ends it.
  - **Nested loops** hold the rule at each level.
  - **A `let`** from outside a loop cannot be used inside it, since it cannot be given a
    new value; the error says to declare it with `var`.
- A closure cannot capture a linear variable. A linear value cannot be dropped by a
  statement, by `let _ =` or by `_` in a
  pattern, and cannot go through a generic prelude function such as `is_some` or `map`,
  which could copy or drop it.
- No channel carries a linear value (`Chan[Tx]`, or `Chan[Option[Tx]]`): one left in the
  channel when it goes, or one whose `send` fails, would be dropped. A task takes one by
  `spawn work(tx)`, which hands it over exactly once.
- A generic function of the program or the standard library is checked once for each
  set of type arguments it is used with, with the linear type in place: `fn keep[T](x:
  T) -> T = x` takes a linear value, `fn dup[T](x: T) -> (T, T) = (x, x)` is refused
  for one ("in `dup[Tx]`: `x` is used again"), and a linear type's own generic method
  (`fn fold[S](self, init: S, ...)`) ends it like any other of its methods.
- The check runs after the type checker, on each function. *(later)* Linear values in
  generic code declared once for every type (a bound that says a type parameter is
  used once, so the prelude's generic functions could take them), a function that only
  borrows one, and the standard library's resources (files, connections) as linear
  types.

**Secrets (implemented, a first version).** `Secret[T]`, from the prelude, holds a value
that must not be shown: a password, a token, a key.

```ayu fragment
let password = Secret.new(env_var("DB_PASSWORD").unwrap_or(""))
connect(user, password.expose())      // taken out where it is needed
print("${password}")                  // error: a Secret is never shown, printed or written as JSON
```

- It implements neither `Show` nor `ToJson`, so the type checker already refuses to print
  it, put it in a string or a response, or log it, and a type that holds one cannot
  derive `Show` or `Json`. The error says to use `expose()`.
- It is read: `Secret[T]` has `FromJson` (§13.6) when `T` has, so a request's password
  and a setting from the environment (`std/config`) are secrets from the start, and the
  type that holds them derives `FromJson`.
- `Secret.new(v)` makes one and `s.expose()` gives the value back: the places a secret
  leaves its wrapper are explicit, and a review or `grep` finds them.
- `s.to_bytes()` turns a `Secret[String]` into a `Secret[Bytes]` (its UTF-8) without
  leaving the wrapper, so a key read as text (`std/config`) is used as bytes (`std/hash`)
  with no `expose()` where nothing leaves. There is no general `map`: a function given
  the value could still put it in a failure's message.
- `PII[T]`, next to it, is for personal data (a customer's name, email, address): data
  that must go back to its owner in a response and into a store, but not into a log. Its
  `Show` is `***`, so a struct holding one keeps `derives Show` and shows `email: ***`;
  it has `Eq` when `T` has. `PII.new(v)` and `expose()` work as for `Secret`. Card
  numbers and keys stay `Secret`. (An abbreviation that does not read as a word is
  written in capitals: `PII`, not `Pii`.) `std/json` reads and writes it as `T`.
- An error of reading either does not quote what was found (`password: expected a
  String`), since an error is logged.
- **Recordings hold what the host answered, untyped.** `ayu run --record` (§12.8) records
  each capability call's answer at the Wasm boundary, where it is bytes, not a `Secret`:
  the value of `DB_PASSWORD` is in the recording as the environment gave it, and so are a
  network read and a database row that held a password or personal data. Treat recording
  files as sensitive. `ayu why` (§12.8) masks only values the program holds as `Secret` or
  `PII`, not what the call returned before the program wrapped it.
  `AYU_RECORD_REDACT=DB_PASSWORD,API_KEY` keeps the values of the named variables out
  (§12.8); a replay that reads one stops and says to give it with `--override`.
- *(later)* Marking secrets at the boundary by their type, so that a recording leaves out
  or encrypts every answer that becomes a `Secret` or a `PII` (§16); zeroing a secret's
  memory when it is freed; and following a value once exposed (information flow), so that
  what is computed from a secret is not shown either.

*(later)* Refinement types built on the contract machinery, written with `where`
(`type Nat = Int where self >= 0`, §7.1), not with braces, which read like a block or a
struct.

## 5. Expressions

Everything is an expression but an assignment. A block `{ ... }` evaluates to its last
expression.

- **Assignment is a statement.** `count = count + 1` is a line of a block, or what
  follows a `match` or `select` arm's `=>` (`Some(n) => total = total + n`, an arm that
  gives no value). Where a value is wanted it is an error, with what such code usually
  means: `f(x = 5)` is `f(x: 5)` (a labelled argument, §6), `if x = 5` is `if x == 5`,
  and `let y = x = 5` is two lines.

```ayu
enum Shape {
  Circle(Float)
  Rect(Float, Float)
}

fn tour(n: Int, shape: Shape, xs: List[Int]) -> Float with Stdio {
  let one = 1                       // immutable binding
  var count = 0                     // mutable local (a closure cannot capture it, see §8.3)
  count = count + one

  let kind = if n < 0 { "neg" } else if n == 0 { "zero" } else { "pos" }

  let area = match shape {
    Circle(r) => 3.14159 * r * r
    Rect(w, h) if w == h => w * w
    Rect(w, h) => w * h
  }

  let evens = xs.filter(fn(x) { x % 2 == 0 }).map(fn(x) { x * x })
  let primes = [2, 3, 5, 7]                   // an Array[Int]

  for p in primes { print("${p} ${kind} ${evens}") }
  while count < 10 { count = count + 1 }
  area
}
```

*(later)* `loop { ... break value ... }`, a loop that evaluates to the value given to
`break`.

- `match` must be exhaustive. Patterns: literals, `_`, bindings, constructors, tuples,
  struct fields `Point { x, y: 0.0 }`, alternatives `A | B`, ranges `1..=9`, and guards
  `if cond`.
  - *Implemented:* literals, `_`, bindings, constructors, tuples and struct patterns,
    nested to any depth, guards, and alternatives at the top of an arm
    (`"a" | "e" => ...`; a line may end in `|`). An arm with alternatives is one arm for
    each, with the same guard and body, so an alternative binds no name: the body would
    see a different one in each. *(later)* Alternatives inside a pattern
    (`Some(1 | 2)`) and ranges. The check is exact for nested patterns (Maranget's
    usefulness algorithm): an arm with a guard does not count, and the error names values
    no arm matches, such as `not covered: Some(false)`, `(true, false)` or
    `Patch { plan: None, email: _ }`.
- **Array patterns (implemented).** An arm of a `match` on an `Array` or a `Slice` (§4)
  takes it apart by its length:

  ```ayu run
  fn sum(xs: Slice[Int]) -> Int = match xs {
    [] => 0,
    [first, ..rest] => first + sum(rest),
  }

  fn ends(a: Array[Int]) -> String = match a {
    [] => "none",
    [only] => "one: ${only}",
    [first, .., last] => "${first} to ${last}",
  }

  pub fn main() with Stdio {
    let a = [3, 4, 5]
    print("${sum(a.as_slice())} ${ends(a)}")
  }
  ```

  ```output
  12 3 to 5
  ```

  - `[]` is the empty one and `[a, b]` one of exactly two elements. `..` stands once for
    the elements not named, at the start, the end or between: `[first, ..]`,
    `[.., last]`, `[first, .., last]`. `..rest` binds them, as a `Slice`: a part that
    is not copied, whether an array or a slice is matched. An arm that is a name or `_`
    takes the whole.
  - An element is any pattern (`[0, ..]`, `[(key, _), ..]`), and an arm may have a guard.
  - The arms must take every length, and the error names those left: `not covered: [_,
    _, ..]`. An arm counts when its elements match anything and it has no guard, so
    `[]` with `[x, ..rest]` is all of them, and so is `[]`, `[x]`, `[x, y, ..]`. An arm
    after those that take every length is an error: it is never reached.
  - It is a `match` on the length, as written by hand with `len()` and `at(i)`: the
    elements are read where they are, without a check, since the length was tested.
    `--verify`, `ayu diff` and the linear check see that code.
  - A `List` is not matched this way: it is `Cons(first, rest)` and `Nil`.
  - *(later)* An array pattern inside another pattern (`Some([x, ..])`, `([], [])`), in
    `let`, in a parameter and in `for`; on `Bytes`.
- **Struct patterns (implemented).** `Point { x, y: 0 }` takes a struct apart. A field
  written alone (`x`) binds a variable of its name; `f: pattern` matches the field
  against a pattern of its own, as `plan: Some(p)` or `email: _`.

  ```ayu
  struct Patch { plan: Option[String], email: Option[String] }

  fn summary(patch: Patch) -> String {
    let Patch { plan, email } = patch
    let Patch { plan: chosen, email: _ } = patch   // `_`: left out on purpose
    if plan.is_none() && chosen.is_none() { return email.unwrap_or("") }
    match patch {
      Patch { plan: Some(p), email: _ } => p
      Patch { plan: None, email } => email.unwrap_or("")
    }
  }
  ```

  - **Every field is named.** A field left out is an error that lists those missing and
    suggests `name: _` for each; there is no `..`, and writing one is an error that says
    why. This is what makes a struct pattern worth more than field reads: a derived
    struct (§4) gets a field when its source does, and the code that takes it apart
    (the `set` of an update built from a `Patch`, §13.6) stops compiling until it says
    what to do with the new one, instead of dropping it unseen.
  - A field named twice, a field the struct does not have, a name that is not a struct
    (a constructor's fields go in parentheses) and a struct of another type are errors.
  - A generic struct is written without its type arguments, which come from the value:
    `Page { items, total }`. A struct of another package is written with the package's
    name, `db.Row { id, value }`; it can be taken apart only where it could be built: not
    if it is `opaque`, nor if a field is `private` (§13.1).
  - They go wherever patterns do: `match` arms, `let`, parameters of functions and
    closures, `for`, and inside constructor, tuple and other struct patterns. In `let`,
    parameters and `for` the pattern must match every value, so `let Patch { plan:
    Some(p), email } = patch` is an error naming the value it misses; `match` that.
  - Taking a linear struct apart uses it, and each linear field it binds must then be
    used once (`_` on one is an error, as for constructors).
- **Patterns in parameters and `let` (implemented).** A parameter of a function or a
  closure may be a pattern that matches every value of its type: a tuple, `_`, or a
  constructor of an enum that has one, or a struct pattern (`fn len(Meters(m): Meters) ->
  Int`, `fn norm(Point { x, y }: Point) -> Int`,
  `pairs.find(fn((name, _): (String, Int)) -> Bool { name == wanted })`). `let` takes the
  same: `let (q, r) = divmod(17, 5)`, `let Meters(m) = d`, `let Point { x, y } = p`.
  - The body matches the parameter (`fn f(p: T) = match p { pattern => body }`), so a
    pattern that misses a value is an error at the parameter, naming the value. A
    parameter that is `_` matches nothing, so it may have any type, `()` too
    (`fn(_: ()) -> Int { 0 }`), though a `match` on a `()` is an error.
  - Contracts see the parameter's names, not the names its pattern binds: a function
    whose `requires` speaks of a part takes the whole and names it.
- **`for` (implemented).** `for p in xs { body }` runs the body for each element of a
  `List`, for each `(key, value)` pair of a `Map` in key order, for each Int of a range,
  or for each value received from a channel until it is closed and empty (§8). Its value
  is `()`.
  - The pattern must match every element: a name, `_`, or a tuple or struct pattern of
    those, as in `for (i, x) in xs.enumerate()`, `for (k, v) in counts` or
    `for Point { x, y } in points`.
  - `a..b` is a `Range` (`Range { start: a, end: b }`, from the prelude): the Ints from `a`
    up to, but not including, `b`; `a..=b` includes `b`. A range binds more loosely than
    arithmetic (`0..n + 1`). `for i in a..b` works out `a`, then `b`, once, makes no
    `Range`, and counts up to the end it keeps: a counting loop as fast as `while`, in
    which `i` is known to be below `b` (so `i * n + j` under `for i in 0..n` and
    `for j in 0..n`, `n` a number, has no overflow check, §4). The end of any other
    `for` is read once too (an array's length; nothing can change what is walked).
    Ranges also have `len()`, `is_empty()`, `contains(n)` and `to_list()`.
  - A list or a map is walked in a loop, not by recursion, so long lists are fine.
    `return` works in the body.
  - *(later)* `for` over other types: a lazy `Iterator` trait needs associated types
    (`type Item`), which traits do not have yet.
- **`break` and `continue` (implemented)** leave the innermost `while` or `for`, or go on
  with its next round (in a `for` over a list or range, the next element). They have type
  `Never`, so they fit anywhere an expression does: `match n { 0 => break, _ => () }`.
  They refer to a loop of the same function: a closure's body has its own, and they cannot
  leave a `school` block, which must wait for its tasks. *(later)* `loop { ... break
  value ... }`.
- `if` without `else` has type `()`.
- Comparisons do not chain: `a < b < c` and `a == b == c` are errors that say to write
  `a < b && b < c`, or to put the first in parentheses. `==` and `!=` bind more loosely
  than `<`, `<=`, `>` and `>=`, so `a < b == c < d` compares two Bools.
- `x |> f(a)` means `f(x, a)`.
- Lambdas use `fn(params) { body }`. Their parameter types are inferred.
  - A lambda's header is a function declaration's without the name, type parameters and
    labelled parameters (`*`: a closure is called by position), and each part may be left
    out: `fn(x: Int) -> Int with Clock { ... }`, `fn(x: Int) with Stdio { ... }`,
    `fn(x) { ... }`. Without `with`, its capabilities come from the function type it is
    used as, or else from what its body calls; with `with`, its body may use only those.
  - A function type is written `fn(A, B) -> R with E`; `-> ()` and an empty `with` may be
    left out. The capabilities are part of the type: calling a closure needs them, and a
    closure body may use only the ones its type allows. A closure needing fewer
    capabilities can be passed where more are allowed. Making a closure needs none.
  - A function type written without `with` is pure, wherever it is written, a lambda's
    parameter included: `fn(next: fn(Int) -> Int) { ... }` takes only pure functions.
    Passed to a function generic over capabilities, such a lambda fixes what its
    variable may stand for: `under(fn(next: fn(Int) -> Int) { ... }, h)` compiles when
    `h` is pure, and with a `Stdio` handler it is an error that says the parameter's type
    is pure. Write the capabilities (`fn(Int) -> Int with e`, where `e` is a variable of
    the enclosing function), or leave the parameter's type out to take it from the call.
  - At a call, a capability variable is bound to what the arguments give it wherever it
    is in a parameter's type: in `with e` of the parameter, and of the functions the
    parameter takes and returns. Each argument is then checked against its parameter
    with the variables bound, so what a middleware's result does is the call's: a
    returned closure that prints makes the call need `Stdio`.
  - A variable that no argument fixes takes what the call's expected type gives it: the
    type of the `let` the call is bound to, or of the parameter it is passed to. With
    `fn same[e](m: fn(Int) -> Int with e) -> fn(Int) -> Int with e`,
    `let f: fn(Int) -> Int with Stdio = same(g)` binds `e` to `Stdio` before `g`, a
    function generic over capabilities, is instantiated. Without an expected type such a
    variable stands for none.

    ```ayu run
    // A middleware: the handler it returns may use what `next` uses, and the clock.
    fn timed[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with Clock, e =
      fn(x: Int) -> Int with Clock, e {
        let start = Instant.now()
        next(x) + start.elapsed().as_ns() * 0
      }

    fn under[e](
      wrap: fn(fn(Int) -> Int with e) -> fn(Int) -> Int with e,
      next: fn(Int) -> Int with e,
    ) -> fn(Int) -> Int with e = wrap(next)

    fn add_one[e](next: fn(Int) -> Int with e) -> fn(Int) -> Int with e = fn(x) { next(x) + 1 }

    fn double(x: Int) -> Int = x * 2

    pub fn main() with Stdio, Clock {
      let app = timed(under(add_one, double))         // a generic function as a value
      let show = fn(n: Int) with Stdio { print(n) }
      show(app(20))
    }
    ```

    ```output
    41
    ```
  - Closures capture by value. Capturing a `var` is a compile error, because changes would
    not be shared; copy it into a `let` or pass it as an argument. (This is unlike Go,
    whose closures share the variable.)
  - A named function can be used as a value: `xs.map(double)`. A function type has no
    labels, and neither has a closure: a function value is called by position, even one
    made from a function declared with labelled parameters (§6). One generic over
    capabilities is instantiated where it is used, from the function type expected there,
    as the lambda `fn(x) { name(x) }` would be: `under(add_one, double)` above.
  - So can a constructor with fields: `Typed` is `fn(String) -> Msg`, as `fn(s) {
    Typed(s) }` would be, its parameters the fields in order (by position, even where
    the fields are named). A generic one takes its types from the function type expected
    there, or from its uses; with neither, the compiler asks for an annotation. A
    constructor without fields is still a value.

    ```ayu run
    enum Msg derives Show {
      Typed(String)
      Moved(x: Int, y: Int)
    }

    pub fn main() with Stdio {
      print("${["a", "b"].map(Typed)}")
      let move: fn(Int, Int) -> Msg = Moved
      print("${move(1, 2)}")
      print("${Some(3).map(Some)}")
    }
    ```

    ```output
    [Typed("a"), Typed("b")]
    Moved(1, 2)
    Some(Some(3))
    ```
  - **Implemented so far:** all of the above, including closures returned from functions,
    nested closures, and closures passed to spawned tasks. Parameter types come from
    annotations or from the function type a closure is passed as (`xs.map(fn(x) { ... })`),
    or are inferred from the body. A closure is a heap object `[0] table index | [8..]
    captured values`. Its body is a Wasm function taking the object first, called with
    `call_indirect` through a function table. `[4]` holds the table slot of a function
    that drops the captured values.
  - **A closure that is known where it is passed is called by name** (implemented). In
    `xs.map(fn(x) { x * 3 })` the closure's body is known where `map` is called. The
    prelude's `map` calls its `f` through the table, so it is compiled once more for
    that closure, with the call of `f` a call of the closure's body, and the call
    site calls that copy (`arrays` in `bench/` is 8% faster for it). The closure is still made and passed:
    its body reads what it captured from it. This is done for a function of the prelude
    or of a standard package that is small and calls a parameter it never assigns, given
    a closure literal or a variable set once to one; a program's own function is
    compiled once (its name is in the module once, which is how the host tells whose
    code a frame is, §12.5). With trace points (`ayu build`) every function is compiled
    once too, so its spans are its own. In that copy, a closure whose body is small
    and only computes with numbers (arithmetic, comparisons and `if` over its
    parameters and the numbers it captured, as `fn(x) { x * 3 + r }`) is not called at
    all: its body stands where the call was, as if the loop had been written out
    (a `map`, a `filter` and a `fold` over a million numbers take 11 ms, 6 and 8,
    where they took 14, 10 and 9). What fails in it, an overflow or a division by
    zero, is reported at the closure as before. And a `map` from an `Array[Float]` to
    an `Array[Float]` whose closure is arithmetic of Floats alone (`+ - * /`, unary
    `-`, `sqrt`, `abs`, `floor`, `ceil`, `trunc`, over the element, constants and
    Floats it captured) takes two elements an instruction, with Wasm's 128-bit
    vectors: each result depends on its element alone and has the bits the loop
    over single elements gives, a NaN's included (`tests/float_map.rs`), and a
    million elements through `fn(x) { x * k + 1.0 }` take 0.18 ms where they took
    0.93. The same holds from an `Array[Float32]` to an `Array[Float32]`, four
    elements an instruction (0.1 ms where they took 1.2). A `fold` stays one element
    after another: adding Floats in another order rounds differently.
  - Capability variables (implemented): `fn map[T, U, e](xs: List[T], f: fn(T) -> U with e)
    -> List[U] with e` needs whatever `f` needs. Lower-case names among a function's type
    parameters are capability variables (at most 7). At a call, each variable is bound to
    the capabilities of the functions passed for it, and the caller needs the result: a
    pure closure keeps the call pure, a printing one makes it need `Stdio`. Variables only
    affect checking, so instances are not duplicated per capability set. The prelude's
    `map`, `filter` and `fold` are generic this way.
  - **A struct's capability variable** (implemented): `struct Routes[e]`, written after
    its type parameters (one, for now), is what the functions in its fields need.
    `Routes[T, Net, Db]` gives the type arguments, then the capabilities; `Routes[T]`
    holds pure functions. An `impl[e] Routes[e]` names it for its methods, so
    `fn serve(self, path: String) -> Response with e` needs what the handlers need. A
    handler that needs less than `e` goes in, as it goes to any parameter. Where nothing
    has fixed it, the variable is inferred from what is put in it:
    `routes().get("/health", health).get("/users", users)` needs what `health` and
    `users` need together, with no type written. A call that needs it (`serve`), or a
    field read, fixes it then; after that, a handler that needs more is a type error, as
    it is for a type written down (`let app: Routes[Net] = ...`). A struct's types are
    otherwise exact: a `Routes[Net]` is not a `Routes[Net, Db]`.

    ```ayu run
    struct Routes[e] {
      handlers: Array[(Int, fn(Int) -> Int with e)]
    }

    fn routes[e]() -> Routes[e] = Routes { handlers: [] }

    impl[e] Routes[e] {
      fn get(self, path: Int, h: fn(Int) -> Int with e) -> Routes[e] =
        Routes { handlers: self.handlers.push((path, h)) }

      fn serve(self, path: Int) -> Int with e {
        for (p, h) in self.handlers {
          if p == path {
            return h(path)
          }
        }
        404
      }
    }

    fn health(p: Int) -> Int = p + 1

    fn loud(p: Int) -> Int with Stdio {
      print(p)
      p + 2
    }

    pub fn main() with Stdio {
      let app = routes().get(1, health).get(2, loud)   // a Routes[Stdio]
      print(app.serve(2))
    }
    ```

    ```output
    2
    4
    ```

    Not yet: variables inside enums and other types (`List[fn() with e]`), more than one
    for a struct, and a struct's variable that grows with each call (`Routes[e]` to
    `Routes[e, f]`).
- `x |> f(a)` is `f(x, a)`; `x |> f` is `f(x)`; `x |> Some` is `Some(x)`; any other right
  side is a function value applied to `x`. It is resolved by the parser and has the lowest
  precedence (`a + b |> f` is `f(a + b)`), so an operator on its right side is an error
  that says to write the pipe in parentheses: `(x |> f) == y`. A line that starts with `|>` or `.name`
  continues the previous line (§3, line continuation), so pipelines and method chains can
  be written one step per line. Methods are not functions in scope: `xs |> map(f)` does
  not find `List`'s `map`; write `xs.map(f)`.
- Errors use `Result[T, E]` and `?`. `?` on an `Option` is allowed inside functions that
  return an `Option`.
  - Implemented: `Option` and `Result` are built in. `e?` is checked as
    `{ let t = e; match t { Ok(v) => v, Err(err) => return Err(err) } }` (or with
    `Some` / `None`), so it returns from the innermost function or closure. The error
    types must be the same: there are no implicit conversions (§2), so `map_err` changes
    one error into another.
  - A `Result` must not be ignored: one standing as a statement (`write_file(p, t)` on a
    line of its own) is a compile error, as an error would pass unnoticed. Handle it with
    `?` or `match`, or discard it on purpose with `let _ = ...`.

    ```ayu error is ignored, so an error would pass unnoticed
    fn save(path: String) with Fs {
      write_file(path, "data")
      ()
    }
    ```
  - Their methods are prelude functions (`option_<name>`, `result_<name>`): on an
    `Option`, `is_some()`, `is_none()`, `unwrap_or(default)`, `unwrap_or_else(f)`,
    `map(f)`, `and_then(f)` (`f` gives an `Option`), `or(other)` and `ok_or(e)`; on a
    `Result`, `is_ok()`, `is_err()`, `ok()` and `err()` (each side as an `Option`),
    `unwrap_or(default)`, `unwrap_or_else(f)` (`f` is given the error), `map(f)`,
    `and_then(f)` (`f` gives a `Result`; an error passes with its provenance),
    `map_err(f)`, and `note(t"...")` (below), which the compiler implements. An
    `_or_else` runs `f` only when it is needed.
- **Error provenance (implemented).** An `Err` carries where it came from, as Zig's error
  return traces do, without a change to its type: `Result[T, E]` keeps its `E` (`String`,
  `db.Error`, ...), `?` needs the same `E` as before, and no program has to change. It is
  shown only in logs.

  ```ayu fragment
  fn load(path: String) -> Result[Config, String] {
    let text = read_file(path).note(t"reading config ${path}")?
    parse(text)
  }

  match load("app.toml") {
    Ok(c) => run(c)
    Err(e) => log_error(t"start failed: ${e}")   // adds err.trace and err.notes
  }
  ```

  - **The trace.** Where the `Err` was made comes first: `Err(x)` built from a value that
    has no provenance, or a builtin that failed (a network call, `sleep` or `recv`
    when cancelled, a failed task under `try_join`). Then each `?` that passed it on adds
    its place, and so does a `join` that took it out of a task, as `... (join)`. A place
    is `file:line function`, such as `config.ayu:12 load`; a program given as text (the
    playground, a test that compiles a string) is `<text>`. Places in the prelude are not
    recorded: the trace shows the program and its packages.
  - **Notes.** `r.note(t"reading config ${path}")` gives `r` back, with the note added
    when it is an `Err`. The note is a `LogMessage` (§12.7): a template literal whose holes
    are its attributes, so a `Secret` in it is a type error (with the `.expose()` hint)
    and a `PII` is `***`, and a String is not one. It is made only for an `Err`: on `Ok`
    the literal is not evaluated, and costs nothing.
  - **Only logs show it.** A log line whose hole is the error, `${e}` or `${r}`, writes
    the trace and the notes as `err.trace` and `err.notes` (§12.7). No expression of the
    program reads it: `r.trace()`, `r.notes()`, `error_trace(e)` and `error_notes(e)` do
    not exist, and each is a compile error that says to log the error instead.
    Equal errors are equal everywhere, as `==` says, so a pure function gives equal
    results for equal arguments: the verifier treats a pure callee as a function of its
    arguments (§7.1), and `ayu diff` reports `same` only as a proof, which a result made
    of `file:line` strings would break whenever a line moved. Adding a note, a `?` or a
    blank line changes what a log line shows, not what any function returns (`ayu diff`
    says `same`). For the same reason, only the prelude's impls of `Template` define
    `from_template_errors`, which hands a log line the provenance (§4). Tools see it where
    the logs do: a recording holds the lines, and a replay prints them again.
  - **Where it lives.** In a hidden second field of the `Err` cell (`[8] the error | [16]
    the provenance`): an immutable, reference-counted list of steps, newest first, which
    errors made from one another share. Inside a function, a variable that an `Err(e)`
    pattern binds directly (`Err(e)`, not `Err(Some(e))`) has a hidden companion that
    holds the provenance; the type checker leaves out a companion that nothing reads, so
    a `match` that only looks at `e` takes nothing more out of the cell.
  - **What keeps it.** The `Result` value, wherever it goes (returned, stored, sent on a
    channel, a task's result); `?`; `Err(e)` built again from a variable that has it,
    which adds no place; `r.map_err(f)` (the error changes, not where it went), `r.map(f)`
    and `r.note(...)`; `join` and `try_join`. A variable has it when an `Err(e)` pattern
    of the same function bound it, or when it is moved into another: `let e2 = e` (a
    `let`, not a `var`) gives `e2` the provenance of `e`, and so does a `let` whose value
    is a `match`, an `if` or a block that yields such a variable in every arm that yields a
    value (`let e = match r { Ok(x) => return Ok(x), Err(e) => e }`). So extracting a
    variable does not change a log.
  - **What loses it.** Only the error goes on when `e` is passed as an argument
    (`forget(e)` starts a new trace where it makes its `Err`), assigned to a `var`,
    captured by a closure or put in another value (`Some(e)`, a struct, `"${e}!"`), and
    `Err(f(e))` is a new error (`map_err` keeps the old one's provenance). `r.ok()`,
    `r.err()` and `r.unwrap_or(d)` give plain values, which have none.
  - **Not part of the value.** `==`, `match`, `Show`, `ayu check --verify` and `ayu diff`
    see the error alone: two errors that differ only in where they went are equal.
  - **Cost.** Only an error's path pays: making an `Err` and each `?` that passes one on
    is a call of the prelude (`error_made`, `error_passed`) that adds a step, a cell and
    a list cell. The `Ok` path of `?` is the code it was, and allocates nothing
    (`bench/programs/results.ayu`): the `Ok` is returned without a cell (§9).
  - *(later)* Which task a `join` waited for and where it was spawned; a trap of a task
    written as an `error` log line with the backtrace and the task's spawn path.
- A failure (a contract or an assertion that does not hold, a division by zero, a trap)
  fails the task it happens in, not the whole program: it travels through `join` and
  schools to `main`, unless code in between handles it with `try_join` or a guard task
  (§8.2). There is no exception handling. *(later)* `panic("msg")`, a failure with a
  message (the `Panic` effect of §6.1).

## 6. Functions and effects

```ayu fragment
fn name[T: Bound](a: A, b: B) -> R {
  body
}

fn short(x: Int) -> Int = x * 2   // expression-bodied form
```

**Labelled parameters (implemented).** The declaration decides which parameters a call
names. Those after a `*` are *labelled*: every call writes each with its label, `name:
value`. The others are positional and are written without one. So each parameter has
exactly one way to be passed, and a call such as `div(b, 2, RoundHalfEven)` cannot mix
up the scale and the mode. An argument `name: value` is told from an expression by its
second token, as an assignment `name = value` is.

```ayu run
fn clamp(x: Int, *, low: Int, high: Int) -> Int
  requires low <= high
  = if x < low { low } else if x > high { high } else { x }

pub fn main() with Stdio {
  print(clamp(140, low: 0, high: 100))
  // The prelude's Decimal takes its scale and rounding by label.
  let third = Decimal.from(1).div(Decimal.from(3), scale: 4, round: RoundHalfEven)
  print("${third}")
}
```

```output
100
0.3333
```

```ayu error is required
pub fn main() -> Decimal = Decimal.from(1).div(Decimal.from(3), 4, RoundHalfEven)
```

- **Order.** Positional arguments come first, in order, then the labelled ones, in the
  order the declaration lists them. The order is required, not free: a call then reads
  like its signature, `fmt` has nothing to reorder, the arguments are evaluated in the
  order written, which is the order of the parameters, and the compiler only checks the
  labels and drops them. Contracts (`requires low <= high`) speak of the parameters by
  name as before, and the verifier sees an ordinary call.
- **No defaults, no overloading.** Every parameter is passed at every call; there are no
  optional arguments, and two functions cannot share a name by differing in labels.
- **Where.** Functions, methods in an `impl` (`fn round(self, *, scale: Int, round:
  Rounding)`, called `d.round(scale: 2, round: RoundHalfEven)`), associated functions
  (`Decimal.new(c, scale: 2)`), `spawn f(x, times: 3)` and `x |> f(low: 0, high: 9)`,
  whose piped value is the first positional argument. A trait's method and its impls
  have the same labels; an impl that differs is an error. A labelled parameter is a
  name, not a pattern. Constructors take their fields by position (`Some(x)`) or by name
  in a struct literal, as before, and take no labels.
- **Function values are called by position.** Labels belong to the declaration, not to
  the type: `fn(Int, Int, Int) -> Int` has none, so `let f = clamp` and then `f(n, 0,
  100)`, and a function passed to `map` is called as any function value is. A label in a
  call of a function value, a closure, a builtin or a constructor is an error.
- **`school(deadline: d) { ... }`** (§8.2) is the same: `deadline` is a labelled
  parameter of `school`, and its errors are those of any call.
- **Errors** say what to write, with the call as the declaration shapes it:
  - `` `scale:` is required: `div` takes it by its label, as in `div(other, scale: ...,
    round: ...)` `` for an argument without its label, or one left out;
  - `` `other` is passed by position: write the argument without `other:` ``;
  - `` `round:` comes before `scale:`: labelled arguments are written in the order `div`
    declares them `` and `` `x` is missing before `low:`: the arguments passed by position
    come first ``;
  - `` 'div' has no parameter `rounding`; did you mean `round:`? `` (or the labels it
    has), and `` `scale:` is given twice ``.
- **Tools.** `ayu fmt` keeps the labels and the `*`, spaced as other arguments and
  parameters (`(x: Int, *, low: Int)`); signatures, in holes (§7.3), `ayu mcp` and the
  language server (§12.6), show the `*`. For `ayu compat` (§7.1) a label added, removed or renamed, or a
  parameter that becomes labelled or positional, is breaking; renaming a positional
  parameter is not.

### 6.1 Effects are capabilities

A function's signature lists the effects it may perform after `with`. A function without a
`with` clause is **pure**: it uses no capabilities. Termination is not checked yet: that
is the reserved `Diverge` effect below, so a pure function may still loop forever or fail.

```ayu fragment
fn area(s: Shape) -> Float = ...                       // pure
fn read_config(path: String) -> Result[Config, IoError] with Fs
fn fetch(url: String) -> Result[Bytes, NetError] with Net
fn main() with Fs, Net, Clock, Spawn { ... }
```

Built-in effects:

| Effect | Allows | Wasm imports it unlocks |
| --- | --- | --- |
| `Fs` | Files and directories | `ayu:fs` functions |
| `Net` | Sockets and HTTP | `ayu:net` functions |
| `Clock` | Wall clock, monotonic clock, `sleep` | `ayu:clock` functions |
| `Random` | Randomness | `ayu:random` functions |
| `Env` | Arguments and environment variables | `ayu:env` functions |
| `Stdio` | Standard input, output and error | `ayu:stdio` functions |
| `Spawn` | `spawn` and channels | `ayu:spawn` functions, and `wasi.thread-spawn` with shared memory |
| `Ffi` | Calling `extern` functions (§10) | the declared imports |
| `Dom` | Drawing a web page and reading the event being handled (§10.4) | `ayu:dom` functions |
| `Db` | A database, through a driver: the host's (Postgres), or a package's (§13.6) | `ayu:db` functions |
| `Log` | Structured logs, and turning the program's tracing on and off (§12.7) | `ayu:log` functions |
| `Signal` | Receiving signals: SIGHUP to reload, or ^C to clean up (§8.2, "Signals and graceful shutdown") | `ayu:signal` functions |
| `Process` | Running other programs, the ones `[process]` lists (§12.5) | `ayu:process` functions |
| `Panic` | `panic`, and any trapping operation the verifier cannot rule out | (none) |
| `Diverge` | Loops or recursion the verifier cannot prove terminate | (none) |

Rules:

- **Checking.** The compiler infers the effects of a function body. The inferred set must be
  a subset of the declared set. Undeclared effects are an error, and the error suggests the
  `with` clause to add.
- **Higher-order functions.** They are effect-polymorphic: `fn map[T, U, e](xs: List[T], f:
  fn(T) -> U with e) -> List[U] with e`.
- **Restricting a call** *(later)*. `restrict Net { call_plugin(x) }` would type-check a
  block with the effect taken away, so that nothing in it can use `Net`. It is a
  restriction checked at compile time on code built from source, not a sandbox: code
  loaded at run time is held to its grants by the host instead (§10.7).
- **Minimal imports.** The compiler emits only the host imports needed by the calls that are
  actually made. Only the functions an export or a test can reach (through calls, spawns and
  closures) are compiled; the type checker still checks every function. So importing a
  package whose server needs `Net` and `Spawn` costs nothing when only its pure functions
  are called: no `ayu:net` imports, no shared memory. Each import lives in a module named after its capability (`ayu:stdio`,
  `ayu:net`, ...). Reading a `.wasm` file's import section is therefore an exact list of what
  the program can touch. A host such as greent can enforce that list. The one other import
  module is `ayu:trace` (§12.7), which only observes and cannot affect the program. `ayu caps` prints the
  capabilities of every compiled function and the resulting imports.
- **What each capability offers so far:**
  - `Stdio`: `print`, and `eprint`, which writes its line to standard error instead.
    Both take an `Int`, a `Float`, a `Char` or a `String`. Standard input: `read_line()
    -> Option[String]`, a line without its line break (`\n` or `\r\n`), `None` at the
    end; and `read_input() -> String`, the rest. Bytes that are not UTF-8 are read as
    U+FFFD. `stdin_is_terminal()`, `stdout_is_terminal()` and `stderr_is_terminal()`
    say whether each is a terminal rather than a file or a pipe (whether to color, or to
    ask). A recording keeps what was read and what they answered. Under `ayu test` there
    is no input and no terminal, so a test never waits on a person. The builtins beneath
    them, `stdin_read`, `stdin_take` and `stdio_is_terminal`, are the prelude's.
- **Exit status.** What `main` returns is the program's exit status, under `ayu run` and
  in an executable: nothing is 0; an `Int` is the status, from 0 to 255 (another is an
  error); and a `Result[(), String]` is 0 for `Ok`, and for `Err(why)` writes `why` to
  standard error and is 1. (The build adds `ayu_main_status`, which calls such a `main`
  and makes its status, and says in the section `ayu:main` how `main` ends.) Any other
  type is 0. A failure (a trap, a broken contract) is 1. `ayu run file.ayu f` runs
  another function and prints its result as `=> n`. *(later)* `exit(code)`, to end from
  anywhere, if returning the status from `main` proves too far.
  - `Log`: where logs are written. Any function may call `log_debug`, `log_info`,
    `log_warn` and `log_error` (§12.7, structured logs), a library's and a pure one's as
    well, as a Go or Rust library logs without asking its callers. The line is written
    only while a function whose signature says `Log` is running (in its body, the
    functions it calls and the tasks it spawns), and is dropped anywhere else. So a
    program without `Log` in `main` writes no log at all, a library logs without changing
    its callers' signatures, and `ayu caps` shows the functions where logs leave the
    process. `Log[Warn]` writes only warnings and errors from the calls below it
    (`Debug < Info < Warn < Error`; plain `Log` writes every level). A call narrows what
    its caller writes and never widens it, so a wrapper quiets a noisy library for good:

    ```ayu
    // A library's: it logs, and says nothing about it in its signature.
    fn parse_all(lines: List[String]) -> Int {
      log_info(t"parsing ${lines.len()} lines")
      lines.len()
    }

    // The program's: `parse_all`'s info is dropped here, its errors written.
    fn load(lines: List[String]) -> Int with Log[Error] = parse_all(lines)
    ```

    Levels are a threshold, not a set: there is no "debug and errors only". A function
    that says `Log` needs its caller to say it too, as any capability does, so whether a
    program logs is in `main`'s signature. Also `set_tracing`, `set_trace_sampling` and
    `tracing`, which turn the run's tracing on and off and read it (§12.7): what leaves
    the process about the program is the program's to decide, in the functions whose
    signatures say `Log`. Only `Log` takes an argument: `Stdio[Warn]` is an error.
  - `Fs`: `read_file(path) -> Result[String, String]` (UTF-8 text),
    `write_file(path, text) -> Result[(), String]`, `file_exists(path)`, and
    `read_dir(path) -> Result[Array[String], String]`: the names in a directory, files and
    directories alike, sorted by their bytes (what a compiler written in Ayu needs to read
    a package). And a file of any size in pieces, below. With `[fs]` in `ayu.toml`
    (§12.5), each of them is checked against its directories right before it touches the
    file, and a path outside is the call's `Err` (`file_exists` is `false`).
  - **Files in pieces**: files of hundreds of megabytes (a CSV import or export), read and
    written without holding them whole. The host opens and closes the file; the program
    writes only what to do with each piece, so nothing can be left open, and the language
    needs nothing new. They are prelude functions, like `read_file` (there is no `std/fs`):

    ```ayu run
    fn newlines(chunk: Bytes) -> Int = chunk.fold(0, fn(n: Int, b: Int) -> Int { if b == 10 { n + 1 } else { n } })

    fn lines(path: String) -> Result[Int, String] with Fs {
      fold_chunks(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + newlines(chunk)) })
    }

    fn header(path: String) -> Result[String, String] with Fs {
      let first = fold_chunks(path, "", fn(s: String, chunk: Bytes) -> Step[String] {
        Stop(chunk.decode_utf8().unwrap_or("?"))
      })?
      Ok(first.split("\n").get(0).unwrap_or(""))
    }

    pub fn main() with Stdio, Fs, Env {
      let path = "${env_var("TMPDIR").unwrap_or("/tmp")}/ayu-spec-rows.csv"
      let written = write_chunks(path, 0, fn(i: Int) -> Option[(Bytes, Int)] {
        if i < 3 { Some(("row,${i}\n".to_bytes(), i + 1)) } else { None }
      })
      print("${written.is_ok()}")
      print("${lines(path).unwrap_or(-1)} lines")
      print(header(path).unwrap_or("none"))
    }
    ```

    ```output
    true
    3 lines
    row,0
    ```

    - **Reading is a fold.** `fold_chunks(path, init, f)`, with `f: fn(S, Bytes) ->
      Step[S]`: the host reads the file in chunks of 64 KiB, in order, and calls `f` with
      the state so far and the chunk; `f` returns `Continue(state)` or `Stop(state)`
      (`pub enum Step[S]` in the prelude), and the call returns the last state, in a
      `Result[S, String]`. A chunk may end anywhere, inside a UTF-8 character or a CSV
      field: a reader that needs whole units keeps the incomplete end in its state.
      `fold_range(path, init, f, from: n, len: m)` folds over the `m` bytes from `n`
      (`requires 0 <= from && 0 <= len`); a range past the end is an error, not cut short.
      There are two functions because a call passes every parameter (§6, no defaults).
    - **Writing is an unfold.** `write_chunks(path, init, next)`, with `next: fn(S) ->
      Option[(Bytes, S)]`: the host calls `next` with its state until it returns `None`,
      writing each `Some((chunk, next_state))`. The file appears whole or not at all: the
      host writes a new file beside it (`.<name>.<pid>-<n>.ayu-new`, with the old file's
      permissions) and renames it onto the path at the end, after writing it out to the
      disk. An error, a trap in `next`, or a cancellation leaves the old file, and the new
      one is removed: by the host on an error or a cancellation, and when the task ends on
      a trap.
    - **Random access without a handle.** `file_size(path) -> Result[(Int, FileVersion),
      String]` gives the length and a `FileVersion` (an opaque value: the length, the
      modification time, and the device and inode on Unix); `read_range(path, from, len,
      version: v) -> Result[Bytes, String]` (`requires 0 <= from && 0 <= len`) reads
      that range, and fails if the file is no longer that version (`data.csv: the file
      changed: it is no longer the version it was when its size was read`), or if the
      range is past its end (`data.csv: bytes 8 to 12 are past its end, at 10`). That
      reads formats with an index at the end (ZIP, Parquet) without holding the file, and
      without reading a file that changed under it. A fold takes the version as it starts
      and holds every chunk to it, so it never mixes two versions of a file.
    - **How the host does it.** Beneath them are builtins only the prelude may call
      (`'fs_chunk' is the prelude's: the host opens and closes the file; call
      fold_chunks, ...`): `fs_stat` (the size and version), `fs_chunk` and `fs_range`
      (one piece: open, check the version, read, close, in one call), `fs_take_bytes`,
      and `fs_create`, `fs_append` and `fs_commit` (the new file, by a handle the host
      keeps for the task that made it). The loop that calls `f` is the prelude's, in
      Ayu, so the host never calls into the program. So no file is open between two
      calls: a `Stop`, an error, a trap in `f` or a cancellation leaves nothing open,
      whenever it comes. The new file of a write is removed by the call that fails, and
      by the host when the task that made it ends (a trap included), or on a second
      signal.
    - **Cancellation and deadlines** are checked between chunks: in a cancelled task, or
      one past its school's deadline (§8.2), the next chunk is `Err("cancelled")`, and a
      write's new file is removed. A deadline covers the whole fold, not one chunk. Each
      read and write runs on greent's blocking pool (§8.4), as every host call that may
      wait does, and on the task's own thread under `AYU_RUNTIME=threads`.
    - **Capabilities**: all of them need `Fs`. A fold is one call in `ayu caps`. Under
      `[fs]` (§12.5), `file_size`, every chunk of a fold and `read_range` are checked
      for reading, and `write_chunks` for writing, its new file going beside the target
      in the same directory.
    - **Record and replay** (§12.8): each piece read is kept beside the recording by its
      content, up to `[record] max_blob` (§12.5) of each file; a write is kept by its hash.
    - The HTTP client reads and sends bodies the same way (§13.6, "Bodies in pieces"),
      and the server reads a request's body and sends a response so on the routes that
      say so. See §16, "Data in pieces", for what is still to come: handles.
  - `Env`: `args() -> Array[String]` (what follows `--` in `ayu run prog.ayu -- a b`),
    `env_var(name) -> Option[String]`, and `env_vars() -> Array[(String, String)]`: every
    variable, sorted by name (one that is not UTF-8 text is left out).
  - `Clock`: `Time.now()`, `Time.now_unique()` and `Instant.now()` (§4, time), and
    `sleep(d)` for a `Duration`, a `Result[(), String]` that is `Err("cancelled")` in a
    cancelled task (§8.2). The builtins beneath the first three, `now_ns`,
    `unique_now_ns` and `monotonic_ns`, are the prelude's.
  - `Random`: `random_int(lo, hi)` (from `lo` up to, not including, `hi`),
    `random_float()`, `random_bytes(n) -> Bytes` and `secure_bytes(n) -> Secret[Bytes]`.
    All of them draw from the operating system's secure random source (`getrandom(2)` on
    Linux, `getentropy` on macOS, `crypto.getRandomValues` in a browser), so any of them
    may make what must not be guessed. They differ in what a recording keeps (§12.8):
    `random_bytes` is for what is not secret, such as a UUID or an identifier in a URL,
    and a recording keeps it, so a replay is exact; `secure_bytes` is for key material,
    such as a key, a session token or a password-reset link, and a recording leaves it
    out. Under `ayu test` all of them draw from a stream that the seed fixes (§8.5).
  - `Net`: TCP (`listen` on localhost, `listen_on` on any address, `accept`, `is_open`,
    `read`, `write`, `read_bytes`, `write_bytes`, and `peer_address(conn) -> Option[(String, Int)]`,
    the IP and port of the other end as the socket has them, so the client cannot make
    them up: an IPv4 address that a dual-stack listener gives mapped (`::ffff:1.2.3.4`)
    comes as IPv4, and a closed connection has none; a recording keeps it as
    `conn.peer`), and calling other servers over HTTP
    (`std/http`'s client, §13.6, on the builtins `http_send` and `http_take`, and
    for bodies in pieces `http_range` and the prelude's `http_open`, `http_chunk`,
    `http_close`, `http_begin`, `http_write` and `http_finish`); and `conn_mark` and
    `conn_unmark`, the bytes a connection read from a point on (§13.6, how `std/http`
    knows a body was read to its end).
  - `Spawn`: `spawn` and channels (§8).
  - `Dom`: drawing pages (§10.4).
  - `Ffi`: calling `extern` functions (§10.1).
  - Signatures, which need no capability: `rsa_verify_sha256(public_key, message,
    signature) -> Bool` and `rsa_sign_sha256(private_key: Secret[Bytes], message) ->
    Result[Bytes, String]`, RSASSA-PKCS1-v1_5 with SHA-256 (RS256, for JWTs). The public
    key is a PKCS#1 RSAPublicKey in DER (`std/der` takes it out of a certificate or a
    SubjectPublicKeyInfo) of 2048 to 8192 bits; a shorter or malformed key, or any
    signature that is not exactly right, is `false`. The private key is PKCS#8 or PKCS#1
    DER, and the error never holds it. They are pure functions the host computes, in
    constant time with aws-lc (`ayu:crypto`; written in Ayu, signing would take time that
    depends on the key): their results depend on their arguments alone, so a recording
    leaves them out and a replay computes them again, and `ayu caps` lists their imports
    as "pure". `ecdsa_p256_verify_sha256(public_key, message, signature) -> Bool` is
    ECDSA on P-256 with SHA-256 (ES256): the public key is an uncompressed SEC1 point
    (`0x04 || x || y`, 65 bytes), and the signature `r || s` (64 bytes), as JWS writes
    it; anything else is `false`. In a browser there is neither: a signature does not
    verify, and signing fails. `rsa_sign` and `crypto_take` beneath them are the
    prelude's.
  - `Db`: a database through a driver in the host, Postgres first, under `std/db`
    (§13.6). The builtins beneath it, which `std/db` wraps:
    - `db_open(url, options)` gives a pool's handle and connects once, so a wrong URL or
      password fails here; the URL is never shown in an error. The options are JSON, each
      optional: `pool_size` (10), `connect_timeout_ms` (5000; also how long a call waits
      for a connection of the pool), `statement_timeout_ms` (30000) and
      `max_rows` (10000), each a whole number of at least 1: 0 means neither "none" nor
      "zero" and is refused, as `std/db`'s setters refuse it.
    - `db_query(handle, sql, params)` gives the rows as JSON, an array of objects keyed by
      column name, and `db_exec(handle, sql, params)` how many rows a statement changed.
      The parameters are a JSON array of tagged values (`{"null": true}`, `{"bool": b}`,
      `{"int": "123"}`, `{"float": 1.5}`, `{"text": "x"}`, `{"bytes": "<base64>"}`),
      each sent in Postgres's text format with no type, so the server reads it as the
      column needs (a text against a `uuid` or `timestamptz` column, an int against
      `numeric`). In the rows, `int2`/`int4`/`int8` are numbers (written in full beyond
      2^53), `float4`/`float8` numbers (`"NaN"` and `"Infinity"` as text), `bool` a
      boolean, `json`/`jsonb` nested JSON, arrays JSON arrays, `bytea` base64, and
      `uuid`, `numeric`, dates, times and intervals (ISO 8601) text; a type not listed is
      an error that says to cast it to text. Two columns of one name are an error.
    - `db_begin(pool)` gives a transaction, with a connection of its own until
      `db_commit(tx)` or `db_rollback(tx)`; `query` and `exec` take a pool's handle or a
      transaction's. `db_close(pool)` closes the pool. A handle used after it was closed
      gives an error of kind `closed`, not a trap.
    - In a cancelled task (§8.2), `query`, `exec` and `begin` give an error of kind
      `cancelled` instead of waiting, for a connection or for the server: a statement
      running when the cancellation comes is stopped on the server (Postgres's cancel
      request). `commit`, `rollback` and `close` still run: they are the clean-up of the
      error path. A transaction its task leaves open, because the task failed, was
      cancelled or returned without ending it, rolls back when the task ends, and its
      connection goes back to the pool.
    - An error is JSON: `kind` (`connect`, `query`, `constraint`, `timeout`,
      `too_many_rows`, `closed`, `cancelled`, `params`, `type`, ...), then Postgres's `code`
      (`23505`), its primary `message`, and `constraint` and `detail` when it gives them.
      `detail` may hold the row's values (`Key (email)=(...) already exists`), so
      `std/db` leaves it out of what it shows.
    - With `[net]` in `ayu.toml` (§12.5), `db_open` connects only to a host and port
      its `connect` lists: each `host` of the URL with its port, and each `hostaddr`,
      where the connection goes when one is given. Any other is an error of kind
      `connect`, before anything is resolved or sent.
    - Calls are recorded and replayed like the others, so a recorded run replays without a
      database: TLS is below the recorded calls, and a replay connects to nothing.
    - **TLS** (`sslmode` in the URL), with rustls in the host, as the HTTP client's
      (§13.6, "TLS"). `disable` connects in the clear. `require`, `verify-ca` and
      `verify-full` connect inside TLS and verify the server's certificate and its host
      name, all three alike: libpq's `require` checks no certificate and its `verify-ca`
      no name, and Ayu does not offer a connection that anyone on the path could take
      over. `prefer` and `allow`, which go on in the clear whenever the server (or anyone
      on the path) says it has no TLS, are refused with an error that says what to
      write; so is any other value. Without `sslmode`, a database on this machine
      (`localhost`, a loopback address, a Unix socket) is connected to in the clear, and
      any other inside TLS, verified: managed databases (RDS, Cloud SQL, Neon) require
      it, and a database on a trusted network without TLS says `sslmode=disable`, which
      its error names. The authorities trusted are the runner's public ones, or those of
      the option `trust` (PEM; `db.pool(url).trust(pem)`, for a cloud's own authority or a
      test's); `trust` for a connection in the clear (on this machine without `sslmode`,
      or `sslmode=disable`) is an error of kind `options`, `trust is given, and the
      connection is not inside TLS: write sslmode=verify-full`, not a setting that does
      nothing. A host counts as this machine only when every host is `localhost`, a
      loopback address or a Unix socket and every `hostaddr` (where tokio-postgres
      connects when it is given) is a loopback address. `sslrootcert`, `sslcert` and the
      other settings that name a file are not read (`Db` reads no files), and an unknown
      setting makes the URL not valid. A
      cancel request (above) goes inside TLS as the pool's connections do. ALPN says
      `postgresql`. A TLS error is of kind `connect` and names the host at most: `the
      certificate of db.example.com is not trusted: no authority the client trusts issued
      it`. *(later)* Client certificates (`sslcert`, `sslkey`, as a `Secret`), channel
      binding (SCRAM-SHA-256-PLUS), and only `std/db` calling these.
  - These are prelude functions over builtins that leave a string of any length with the
    host and return its length, so that the guest allocates exactly as much
    (`fs_take(n)`). Every result is recorded by `ayu run --record` (§12.8).
- **Current status.** The capability effects (`Stdio`, `Fs`, `Net`, `Clock`, `Random`,
  `Env`, `Spawn`, `Ffi`, `Dom`, `Db`, `Log`, `Process`, `Signal`) are checked. `Panic` and `Diverge` are reserved. They will be
  tracked once the verifier can rule out traps and non-termination (roadmap step 10). Until
  then, "pure" means "uses no capabilities".
- **Proofs.** Only pure functions, meaning functions with no `with` clause, may be used in
  contracts, `decreases` clauses and theorems (§7). That they terminate is not checked
  yet (`Diverge` is reserved).
- **Capabilities of the program's own** (implemented). A package declares one with
  `capability`, and a function lists it after `with` like a built-in one:

  ```ayu fragment
  pub capability AllTenants              // crossing tenants, for auditing

  fn monthly_report() -> Report with Db, AllTenants { ... }
  ```

  It propagates as the built-in ones do: a caller must list it too, so the functions
  that cross tenants are exactly those whose signatures say so, and `ayu caps` lists
  them. It is a name and nothing more: no host function, no handler. Another package's
  is written `tenancy.AllTenants` and must be `pub`. A name of a built-in capability
  cannot be declared, and a program declares at most 32. *(later)* The capability budgets
  of dependencies (§13.2) naming them.
- **Custom effects with handlers**, in the style of algebraic effects in Koka or OCaml 5,
  are waiting (§16, "Decided against"): capabilities and record and replay (§12.8) give
  the test doubles they would mostly be for.

`pub` makes an item visible outside its module. A `pub` function in the root module is also
exported from the Wasm module (§9).

### 6.2 Builtin functions

The compiler implements some functions itself: those of the capabilities (§6.1), `assert`
and `assert_eq` (§12.2), `chan` and `cancelled` (§8), the ones beneath the prelude's
functions (`fs_read` beneath `read_file`), and `hash_seed` and `tz_data`, which only the
prelude may call (§4, "The hash seed" and "Time zones"). A function of the program may not have one of
their names (`'read' is a builtin function`), though a method may. The names, which
`cargo test --test docs` checks against the compiler:

```text
accept arg_count assert assert_eq cancelled chan close conn_mark conn_peer conn_unmark
crypto_take db_begin db_close db_commit db_exec db_open db_query db_rollback db_take
dom_attr dom_close dom_commit dom_emit dom_give dom_on dom_open dom_take dom_text
dom_value
ecdsa_p256_verify_sha256 env_arg env_list
env_lookup env_take eprint error failed file_exists fs_append fs_chunk fs_commit fs_create
fs_list fs_local_zone fs_range fs_read fs_stat fs_take fs_take_bytes fs_write hash_seed
http_begin
http_chunk http_close http_finish http_open http_range http_send http_take http_write
is_open listen listen_on log_level log_write monotonic_ns now_ns port print process_run process_take
random_bits read read_bytes rsa_sign rsa_verify_sha256 secure_bits set_deadline
signal_cancel_on_stop signal_close signal_listen signal_next sleep stdin_read stdin_take
stdio_is_terminal tls_accept trace_enable trace_flags trace_ratio trace_sample
tz_data unique_now_ns write write_bytes
```

## 7. Contracts and proofs

```ayu fragment
fn div(a: Int, b: Int where b != 0) -> Int = a / b

fn binary_search(xs: Array[Int], target: Int) -> Option[Int]   // pure: no `with` clause
  requires is_sorted(xs)
  ensures match result { Some(i) => xs.at(i) == target, None => !contains(xs, target) }
{
  var lo = 0
  var hi = xs.len()
  while lo < hi
    invariant 0 <= lo && lo <= hi && hi <= xs.len()
    decreases hi - lo
  { ... }
}
```

### 7.1 Contracts

A condition on a single parameter, or on the result, can be written on the parameter or
the return type itself. It means exactly the same as the `requires` / `ensures` clause:

```ayu fragment
fn fact(n: Int where n >= 0) -> Int where result >= 1     // same as below
fn fact(n: Int) -> Int requires n >= 0 ensures result >= 1

fn clamp(x: Int, lo: Int, hi: Int) -> Int
  requires lo <= hi              // a relation between parameters: use `requires`
```

- A parameter's `where` clause may use that parameter and the ones before it, never later
  ones. A clause on the return type uses `result`.
- The rule of thumb: a fact about one value goes on that value. A relation between several
  goes in `requires` / `ensures`. If the same relation keeps appearing, the values probably
  form a type of their own: `struct Range { lo: Int, hi: Int } where lo <= hi`, checked
  whenever a `Range` is built (§4, invariants). `ayu fmt` moves each clause to the place
  this rule gives (§12.1), so a signature reads one way: a `requires` that names one
  parameter goes on it, an `ensures` that names only `result` goes on the return type,
  and a `where` that names an earlier parameter becomes a `requires`. Named refinements, such as
  `type Nat = Int where self >= 0`, are also planned *(later)*. They are checked at
  function boundaries, and inside a body they are plain `Int`.

- `requires`, `ensures`, `invariant` and `decreases` take `Bool` expressions built only from
  calls to pure functions (§6.1). Inside `ensures`, `result` names the return value.
- The compiler turns each contract into verification conditions and discharges them with
  an SMT solver (Z3 or cvc5). It checks each one locally, assuming the contracts of the
  functions it calls.
- **Run-time checks.** Every `requires` clause is checked when the function is called,
  and every `ensures` clause when it returns (an early `return` included), unless the
  build leaves out the ones the verifier proved (`--verify`, below). A failure stops the program with a message that names the clause and
  who broke it: the caller for `requires`, the function for `ensures`.
- A `while` loop takes `invariant` and `decreases` clauses between its condition and its
  body, each on the same line or a line of its own. At run time every `invariant` is
  checked whenever the condition is about to be tested: on entry, and after each pass or
  `continue`. The `decreases` measure, an `Int`, is checked when a pass starts: it must be
  at least 0, and smaller than at the start of the pass before.
- **`same as`.** A function may say it gives what another one gives, for every argument
  its `requires` allows: a plain version that says what it means, beside a fast one that
  is hard to read.

  ```ayu
  // What `sum` means.
  fn sum_reference(xs: Array[Int]) -> Int = xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })

  pub fn sum(xs: Array[Int]) -> Int
    same as sum_reference
  {
    var total = 0
    var i = 0
    while i < xs.len() {
      total = total + xs.at(i)
      i = i + 1
    }
    total
  }
  ```

  - The other function takes the same parameters and gives the same result, and neither
    has capabilities (§6.1): their results are all they do. Not yet for generic ones.
  - It is the goal `result == sum_reference(xs)`, which the verifier proves where it
    can, as `ayu diff` proves two versions of a function the same; where it cannot, it
    says so, with values that break it when it finds some.
  - `ayu test` runs both at each call, so every test that calls `sum` compares them:
    `not the same at 4:3: 'sum' gave another result than 'sum_reference' does for its
    arguments`.
  - It also compares them without a test written for it: when each parameter's type
    has `Arbitrary`, `ayu test` runs a `for` test (§12.2) named `same as sum_reference:
    sum`, which calls `sum` with 100 inputs its `requires` allows and shows the smallest
    one that differs (`for xs = [1]`). A function with a parameter of another type, a
    method, or one in an imported package gets none.
  - Two `Float` (or `Float32`) results are the same when they are equal or both NaN.
- **`cost`.** A function may say how its work grows with the size of its input, which
  `ayu test` measures. It is for the standard packages above all: a caller knows what a
  call costs from its signature, and a change that makes it slower than it says fails.

  ```ayu
  fn sorted[T: Ord](xs: Array[T]) -> Array[T]
    cost n * log(n) where n = xs.len()
  = xs.sort()

  fn count_to(n: Int) -> Int
    cost n
  {
    var i = 0
    while i < n { i = i + 1 }
    i
  }
  ```

  - The growth is one of `1`, `log(n)`, `n`, `n * log(n)` and `n * n`, of one size `n`.
    The size is a parameter of type `Int`, or the `len()` of one that is an array, a
    list or a string, named with `where n = ...` unless it is the parameter itself.
  - `ayu test` runs a test of each, named `cost n * log(n) where n = xs.len(): sorted`:
    `assert_scales` (§12.2) calls the function with inputs of sizes 64, 256 and 1024,
    made from their types (§12.2, generated inputs; a type parameter is `Int`), and fails
    if its work grows faster than the clause says: `grows faster than linear: 64 ->
    174,547 instructions, ...`. The other parameters are made once.
  - It measures the inputs it makes, not the worst ones, and it tells growths apart only
    as far as `assert_scales` does: `n * n` from `n`, not `n * log(n)` from `n`.
  - A build does not measure it, and nothing is compiled for it. Not yet for a function
    with capabilities, a method, or one whose other parameters' types have no
    `Arbitrary` (those are not measured).
  - A build does not: computing the plain version beside the fast one is what the fast
    one is for avoiding. So it is not a run-time check, and the verifier does not assume
    it where the function is called. The plain version is not compiled into the build, and lint does
    not call it unused.
  - It is kept as what the function means, which the fast one cannot drift from; a
    rewrite checked once needs only `ayu diff`.
- `ayu check --verify` runs the verifier. With `ayu build --verify` (or `ayu run --verify`),
  a clause it proves is no longer checked at run time. Clauses it cannot prove keep their
  checks. *(later)* A build that asks to erase those too.
- **Implemented:** `ayu check --verify` with Z3 (the `z3` command, or `$AYU_SMT`), fed
  SMT-LIB 2. It reports each goal as proved, as *might fail* with values of the
  parameters that break it, or as not checked, and exits non-zero if any might fail.
  Each query has a 5-second timeout, and each run of Z3 is given at most 60 seconds and
  2 GB of memory (`-T:`, `-memory:`), so verifications run side by side cannot exhaust
  the machine; past a limit the goal is not checked. So is every goal of a function whose
  formulas grow past 4 MB, which no code should need (a growth faster than the code's is
  a bug in the verifier), before they take the machine's memory.
  The goals of one function have 30 seconds together (`AYU_VERIFY_BUDGET_MS` sets
  another time); those still to be solved when it is up are not checked, so a long
  function of hard goals takes half a minute, not one query's timeout for each.
  - **What is checked.** Every function of the program's own packages, and of the
    packages it imports (the standard ones, dependencies) those that its own can reach:
    through calls, spawns, closures and contracts. A goal in a function the program never
    reaches cannot fail in it, and std/http has far more functions than one server uses.
    The report ends with how many functions of each package were left out ("not reached:
    85 function(s) of std/http"; in `--json`, `"unreached": {"std/http": 85}`). A
    package's own tests (`cargo test --test std_verifies`, `tests/verify/`) check all of
    it.
  - Goals:
    - every `ensures` clause
    - every `assert` / `assert_eq` outside tests
    - the `requires` clauses of every call
    - each loop's `invariant` (on entry, and kept by each pass) and `decreases` (at least
      0 when a pass runs, smaller after it)
    - in a function with any of those, that each `+`, `-`, `*`, unary `-`, `/` and `%`
      does not overflow, which would fail: ``might trap: `-` overflows (abs), e.g. when
      x = -9223372036854775808``
    - in such a function, that each shift by an amount not written in the code shifts by
      0 to 63: ``might trap: `shift_left` shifts by an amount outside 0 to 63 (f), e.g.
      when n = 64``. These goals are listed, proved or not.
  - Each function is checked on its own, assuming its `requires`. A call is replaced by
    what the callee's contract says. A pure callee is an uninterpreted function, so equal
    arguments give equal results; a callee with capabilities gives a fresh value.
    Recursive calls assume the contract, so for recursion this proves partial
    correctness: a `decreases` clause on functions comes *(later)*.
  - A call to a small helper of the caller's own package (at most 120 expressions,
    without capabilities, loops, closures or recursion) is read through as well: the
    result is what its body computes from the arguments, so `fn byte(b: Bytes, i: Int)
    -> Int = match b.get(i) { Some(c) => c, None => -1 }` needs no `ensures` restating
    it for a caller to know `-1 <= byte(b, i) <= 255`. Calls into another package are
    seen through its contracts only: they are what it promises, and its bodies may
    change. `ayu diff` and contract compatibility keep to the contracts too.
  - `Int` is a mathematical integer: an operation whose result does not fit in 64 bits
    fails, so wherever the program goes on, the two agree. (Bit-vectors would model 64-bit
    arithmetic directly, but Z3 gives up on their multiplication: `s == i * (i + 1) / 2`
    timed out.) Division rounds toward zero, as Wasm does, and `MIN / -1` and `MIN % -1`
    are overflow goals like `+`, `-` and `*`. `wrapping_add` and the like are the exact
    result modulo 2^64, with no goal. The bit methods (§4) are exact too: an operand is a
    64-bit bit-vector whose two's complement value is the `Int` (the same bit-vector for
    the same value), the operation is the bit-vector's (`bvand`, `bvshl`, `bvashr`, ...),
    and the result is its value again; a chain of them stays in bits.
    Where the other operand is written in the code, the same result is written in
    integer arithmetic, which the solver handles better: `x.bit_and(255)` is `x mod 256`
    (so it is between 0 and 255), `x.shift_right(3)` is `x` divided by 8 rounding down.
    Proofs that mix bits and arithmetic in other ways (that `x.bit_and(x - 1) == 0` means
    one bit is set) may time out. Paths that fail (division by zero, overflow, a shift
    out of range) or fail an `assert` stop there, and later goals assume they did not:
    `ensures result > x` is proved of `x + 1`, and the goal left is that `+` might trap.
  - A loop is checked once for any pass: the locals it sets may hold any values that
    satisfy its invariants and its condition. Past the loop, the invariants hold and the
    condition does not.
  - Where a function has a loop and a goal left unproved, a second pass looks for
    invariants of a few shapes over the `Int` locals the loop sets: that each stays at
    least or at most where it started, and at least 0; for each comparison `a < b` (and
    `<=`, `>`, `>=`) in the condition outside `||`, that `a <= b` or `a <= b + 1`; for two
    of them, that their difference stays on one side of where it started. The candidates
    that hold on entry and that every pass keeps, given the others, are kept (Houdini):
    `var i = 0; while i < n { i = i + 1 }` is known to end with `i == n`, and an index
    that starts at 0 and goes up stays in range. Each answer is checked as an invariant
    would be, so what is found is true; a goal proved by the first pass stays proved.
    Other invariants (a sum, a property of an array's contents) are still written.
  - **Ranges of elements.** An array of `Int`s (not `Bytes`, whose elements are bytes
    already) has a range: two numbers that every element lies between, its least and its
    greatest. A literal's are its least and greatest element, `Array.filled(n, x)`'s are
    `x`; `set` and `push` widen them by the element written, `pop` keeps them, and an
    element read is within them. A contract states one with `all`: `requires
    lengths.all(fn(l: Int) -> Bool { 0 <= l && l <= 15 })`, a closure that compares its
    parameter with bounds alone (numbers, or values it captures), joined with `&&`; it is
    read as "the range is within those bounds", which is the same thing, and checked at
    run time like any clause. So `counts.set(l, ...)` on an array of 16 is proved for
    each length `l`. In a loop, the second pass also looks for an upper and a lower
    bound of the range of each array the loop sets: 0, the numbers the loop has (and one
    less), the `Int` locals it sets (a counter), and a counter plus how far the
    greatest element was above it on entry (an element raised by one a pass, with the
    counter); and that its length stays where it started. Each is kept only where every pass keeps it, as above. No quantifier
    reaches the solver: the ranges are functions of the array (`lo_D`, `hi_D`) that it
    knows only through those facts.
  - Structs, enums and tuples are SMT datatypes, one per instance of a generic type
    (`List[Int]`), so `match`, constructors and fields are exact. Counterexamples are
    written as Ayu values: `xs = Cons(0, Cons(7, Nil))`, `s = Span { lo: 0, hi: 5 }`.
    A datatype also holds values with `Int`s beyond 64 bits, so a recursive predicate
    (`valid_D`) states that the program's values do not, and is assumed of parameters,
    loop locals and call results.
  - Values of other types are uninterpreted: they can only be passed and compared.
    `==` on a struct or enum calls its `Eq` impl, which is a pure function like any
    other: its contract is known, not what it computes.
  - The prelude's `BigInt` and `Decimal` are values of this kind too, though they are
    structs: their limbs are not what a contract is about, and a counterexample made of
    them would show values the prelude never makes. `a + b` on them is a call of a pure
    function, so a goal about their arithmetic is reported as might fail and stays
    checked at run time; a `requires` that their contracts settle (`x.div(BigInt.from(2))`
    divides by something that is not zero) is proved.
  - Modeled: `Int` and `Bool` arithmetic and comparisons, `&&` / `||`, `if`, `match`
    (with guards; not on characters or strings), structs, enums, tuples, `return`,
    `let` / `var`, blocks, calls, `assert` and `while` (without `break` / `continue`). A
    function that uses `Float`, closures or tasks is reported as not checked.
  - **Lengths.** `xs.len()` on a `List` is a recursive function over the datatype, so it
    follows `Cons` and `Nil` exactly. Every list and string has at most 2^32 elements (a
    value in Wasm's 32-bit memory has fewer elements than the memory has bytes), so
    `1 + count(t)` cannot overflow when `count`'s contract ties it to the length.
  - **Strings** are SMT strings: literals, `+`, `==`, `"${...}"`, `starts_with` and
    `ends_with` are exact. `s.len()` counts bytes and the solver counts characters, so
    the byte length is a function known exactly for literals and concatenations and,
    elsewhere, between one and four bytes a character. `find`, `slice`, `trim` and the
    text of an `Int` are values with what is known of them (`trim` is no longer than its
    argument, `find` is -1 exactly when the text is absent). Counterexamples are string
    literals: `s = "a\" (x)"`. `<` on strings, and matching on them, are not modeled.
  - **Arrays.** An `Array[T]` is a datatype of its length and an SMT array from index to
    element. `len()`, `at`, `set`, `push`, `pop` and `Array.new()` are exact, so
    `a.push(x).at(a.len()) == x` and `a.set(i, x).len() == a.len()` follow from the
    code, and every `at` and `set` gets a goal that its index is within the array (past
    it, the index was). An array has at most 2^28 elements, as the allocator allows; an
    element read from one is a value the program made (64-bit, valid). Counterexamples
    show arrays as Ayu writes them (`items: [1, 2]`, or the length of a long one). The
    prelude's array functions (`map`, `get`, `filled`, ...) are calls with trusted
    contracts, like the list functions. `Bytes` is an array of `Int`s that are bytes:
    an element read is one, `set` and `push` get a goal that the value is, and
    `s.to_bytes().len() == s.len()`. The index checks stay in the code even when
    proved: they cost little, and they keep memory safe whatever the proof assumed.
  - **The prelude's contracts.** The list functions state what they do to lengths
    (`xs.map(f).len() == xs.len()`, `xs.filter(f).len() <= xs.len()`, `xs.get(i)` is
    `Some` exactly when `0 <= i < xs.len()`, `s.split(sep).len() >= 1`, ...). These
    `ensures` are *trusted*: the verifier assumes them of calls, and they are not compiled,
    so they cost nothing at run time and keep no value alive. The test suite runs them as
    checks instead (`AYU_CHECK_PRELUDE=1`, in CI), on each function's edge cases. A closure
    is a value the verifier can pass along (to `map`, say) but not call.
  - `AYU_SMT_DUMP=1` prints each SMT-LIB script sent to the solver.
  - The proved overflow goals are counted, not listed.
  - `ayu build --verify` and `ayu run --verify` verify the program and leave out the
    run-time checks that are proved, and say how many of how many:
    - every `ensures`, `assert` / `assert_eq`, `invariant` and `decreases` of a function
      whose goals are all proved (a proof leans on the function's `requires`, its
      callees' contracts and the absence of overflow, so one goal not proved keeps all
      of the function's checks)
    - a `requires` that every call proves, in such functions, unless the function is
      exported (the host may pass anything) or called from code the verifier does not
      check (closures)
    - the overflow checks of `+`, `-`, `*` and unary `-` that are proved, in such
      functions: the operator becomes its `wrapping_` form, the same where nothing
      overflows. They are counted apart: `verify: 2 of 4 contract check(s) and 1 overflow
      check(s) proved and left out`

    A shift's check of its amount stays, proved or not: it is one comparison.

    The checks go before the Perceus pass, so memory is planned for the code that
    remains. Plain builds keep every check of the program's own code and do not need Z3.
  - **Proved once for every build: the standard packages.** They are built into the
    compiler, so what `--verify` proves of them is the same in every program.
    Each package's `ayu.proofs` (`src/std/gzip/ayu.proofs`, §13.10) lists those checks (by
    function, kind, clause and position) under a hash of what its proofs rest on: its files, those of the standard
    packages it imports, and the parts of the prelude its functions reach through the
    typed program's calls (named in the file's `prelude`; the declarations
    of the prelude's types and traits always count, comments never), so a change to a
    prelude function no package calls leaves the files as they are. Every build, run, test and bench leaves them
    out, as `ayu build --verify` would, so a loop invariant proved in `std/gzip` costs
    nothing at run time (decompressing a small stream 20,000 times: 0.80 s with the
    checks, 0.14 s without). A package whose sources no longer match its hash keeps all
    of its checks. A `requires` goes only where every caller is a standard package's
    function outside a closure or a test: the program's own calls are not verified.
    `ayu check --verify` still sees every check, since its proofs build on them.
    A change need not write them: once it is on main, CI proves the stale packages again
    and merges their files through a pull request of its own
    (`.github/workflows/proofs.yml`; on a branch it shows what it would write), and until then they keep their checks. Whether the verifier still proves
    what they list is checked when they are written again, not in every run: what the solver
    proves depends on its version (through the invariants inferred with it), and a proof
    once found stays valid for the same sources.
    `AYU_BLESS=1 cargo test --test std_proofs -- --ignored` writes them again, keeping the
    file of each package whose hash is unchanged (a goal near the solver's time limit would
    otherwise come and go with every rewrite); `AYU_BLESS=fresh` proves every package again,
    after a change to the verifier.
  - `ayu check --json --verify` adds the goals to the JSON report (§7.3), and exits 1
    if any might fail:

    ```text
    "verified": {"proved": 1, "might_fail": 1, "unchecked": 1},
    "goals": [
      {"function": "abs", "kind": "overflow", "callee": null, "clause": "-", "part": null,
       "line": 3, "col": 14, "outcome": "might_fail",
       "counterexample": [{"name": "x", "value": "-9223372036854775808"}]},
      {"function": "neg", "kind": "ensures", "callee": null, "clause": "result <= 0",
       "part": null, "line": 5, "col": 3, "outcome": "unchecked",
       "reason": "the verifier does not handle holes yet"}, ...]
    ```

    `kind` is `ensures`, `requires` (with the `callee`), `assert`, `assert_eq`,
    `invariant`, `decreases`, `overflow` (the `clause` is the operator) or `shift` (the
    `clause` is the method). `part` says,
    for loop clauses, which half of the proof it is: `on entry` / `kept by each pass`,
    `at least 0` / `goes down`. If the solver cannot run, `verify_error` says why.
- **Spec coverage.** A contract can be proved and still say too little: `ensures result
  >= 0` holds of `abs`, and of a function that always returns 0. `ayu check --coverage`
  measures the specification instead of the code. For each function with `ensures`, it
  asks the solver for arguments that meet `requires` and two *different* results that
  both meet every `ensures`, without reading the body:

  ```text
  abs.ayu:1:1: open: the contract of 'weak_abs' allows more than one result; e.g. when x = 0, both result = 0 and result = 1 meet it
  coverage: the contracts of 4 of 5 function(s) with `ensures` determine their result
  ```

  - A function is *determined* when no such pair exists: its contract is a complete
    specification, and any body that meets it computes the same function. *Open* is not
    an error; a contract may leave choices to the code on purpose (which element of a
    set to return). The example shows where the specification has room.
  - Callees in a clause are uninterpreted functions, as in `--verify`, and the same
    things are unchecked. Instances of a generic function are reported once.
  - `--json` adds `"coverage"`: per function, `outcome` (`determined`, `open` or
    `unchecked`), and for `open` the `arguments` and the two `results`.
  - A determined contract is what `ayu diff` needs to compare two versions of a function
    by their contracts alone *(later)*.
- **Behavioral diff.** `ayu diff <old-rev> [<new-rev>] [<program>]` says how each
  function's behavior changed since a git revision (the new version is the working tree
  unless a second revision is given). It checks the change, not the program: a refactoring
  is proved to change nothing, and a change in behavior comes with an input that shows it.

  ```text
  $ ayu diff HEAD
  different: 'sign' when x = 0: the old version returns 0, the new one returns 1
  different: 'ratio' when a = 0, b = 0: the old version fails, the new one returns 0
  diff HEAD..working tree: 2 different, 1 not compared, 9 same
  ```

  - Functions are matched by name. For two versions of a pure function with the same
    signature, the solver looks for arguments that both versions' `requires` accept on
    which one fails (a division by zero, an overflow, an assertion, a callee's `requires`) and the other
    does not, or both return and the results differ. None: `same`.
  - A call is assumed to give the same result in both versions when the callee has the same
    signature and contract in both, and the callee is compared on its own; so the report as
    a whole covers every function, and for recursion it is partial equivalence. A callee
    whose contract changed is not shared (two different contracts of one function could
    contradict each other and prove anything).
  - Operations the verifier does not compute (string searches, `Int` to text) are
    functions of their arguments, so the same code compares the same. Where it only
    approximates a value (past a loop, it knows the invariants), a difference it finds may
    not be real: the function is reported as not compared, with that reason. `same` is
    always a proof.
  - `Int` is a mathematical integer, as in `--verify`, and an overflow is a failure, as a
    division by zero is: `x + 1 - 1` and `x` differ when x = 9223372036854775807.
  - Also reported: `added`, `removed`, `signature changed` (parameters, result or
    capabilities), and `contract changed`, with the comparison of the bodies under both
    versions' `requires`. Functions with capabilities are not compared: their behavior is
    the effects they perform, for a replay against a recording *(later)*.
  - Only what changed is printed, then a count; `--all` prints every function, and `--json`
    gives a list of `{"function", "change", ...}` with `arguments`, `old` and `new` for
    `different`. The old version is read with `git archive`.
- **API compatibility.** `ayu compat [<old-rev> [<new-rev>]] [<program>]` says whether the
  public API (the main package's `pub` items) still serves the callers written against an
  old version, and which version bump the changes need. Where `ayu diff` asks whether
  behavior changed, `compat` asks whether a caller can tell: each change is `compatible`,
  `breaking` or `unknown`, with a reason. The old version is the latest `vX.Y.Z` tag, else
  `HEAD`, read with `git archive` as for `diff`; the new one is the working tree unless a
  second revision is given.

  ```text
  $ ayu compat --as v1.5.0
  breaking: fn clamp: requires more: a call the old version accepted is refused (requires lo <= hi -> requires lo < hi); e.g. when x = 0, lo = 0, hi = 0
  breaking: fn load: needs capability Fs: every caller must declare it, and its capability budget allow it
  breaking: enum Shape: variant 'Triangle' added: a match written against the old version is no longer exhaustive
  breaking: fn legacy: removed (or renamed)
  compatible: fn perimeter: added
  compatible: struct Canvas: its fields changed, but it is opaque: other packages never saw them
  compat v1.4.0..working tree: 4 breaking, 2 compatible, 0 unknown, 2 unchanged
  needs a major bump (next: v2.0.0)
  v1.4.0 -> v1.5.0 is a minor bump: a breaking change needs a major one
  not checked: behavior the contracts do not state (`ayu diff` compares it), termination, resource use, traits and their impls
  ```

  The rules, matched by name; an added item is always compatible:

  | Item | Breaking | Compatible |
  | --- | --- | --- |
  | `pub fn` | removed or no longer `pub`; other parameter or result types, type parameters or bounds; a labelled parameter (§6) added, removed or renamed, or a parameter becoming labelled or positional: calls write the labels | renamed positional parameters (no call writes their names) or type parameters |
  | its capabilities | one added after `with`: every caller must declare it, and its capability budget (§13.2) allow it | one removed |
  | its `requires` | the new ones refuse a call the old ones accept (`old ⇒ new` refuted, with the arguments) | `old ⇒ new` proved |
  | its `ensures` | under both versions' `requires`, a result the new ones allow breaks the old ones (`new ⇒ old` refuted, with the arguments and result) | `new ⇒ old` proved |
  | `pub struct` | a field removed, renamed, retyped or made `private`; a field added, if other packages could build it (no field was `private`): their literals lack it | any change to an `opaque` struct's fields, or to `private` ones |
  | `pub enum` | a variant added (a `match` written against the old version is no longer exhaustive), removed, or with another payload | any change to an `opaque` enum's variants |
  | both | becoming `opaque`; other type parameters; a trait dropped from `derives` | a trait added to `derives`; no longer `opaque` |

  - The contracts are compared when their text changed, by the solver, as `--verify` reads
    them; the bodies are not read. A function a contract calls is a different unknown
    function in each version (its body may have changed), so a proof holds whatever it
    does, but a counterexample may not be real: that is `unknown`, as are a generic
    function's contract (there is no instance to read), what the verifier does not model,
    and a timeout. `unknown` is never counted as compatible.
  - **Semver.** The bump needed is major for a breaking change, minor for any other
    change, and patch when the API is the same. Before 1.0 everything moves down one place,
    as Cargo and Go read 0.x: a minor bump may break, a patch bump may add. When both
    versions are known (the revisions are `vX.Y.Z` tags, or `--as vX.Y.Z` names the version
    the working tree will be released as), a breaking change without a major bump exits
    with 1, for CI. A missing minor bump is only a note. `--strict` counts `unknown` as
    breaking.
  - Not checked, and printed so: behavior the contracts do not state (`ayu diff` compares
    it), termination, resource use, traits and their impls, and the package's own
    capabilities.
  - `--json` gives `{"old", "new", "changes", "unchanged", "needs", "bump", "ok",
    "not_checked"}`, each change `{"item", "verdict", "reason", "example"}`.
- **How failures are reported.** Contract clauses, holes and the `Int` operations that can
  fail (`divide`, `overflow`, `shift`) are *sites*. A failing site stores its id in the exported
  global `ayu_fail` and traps. The custom section `ayu:sites` describes every site, one per
  line: `kind<TAB>function<TAB>line<TAB>col<TAB>source text`, and site `n` is line `n`
  (an empty line for a site of code that was not compiled, or of a check the compiler
  proved cannot fail, §4). Any host can therefore explain a failure, and failing needs no
  import, so the import section still lists only capabilities (§6.1).
- A pure function's contract may also be used to prove that a `Panic` effect cannot happen.
  For example, with `requires b != 0`, the division above cannot trap, so `div` does not
  need `with Panic`. Overflow counts the same way: an `x + 1` whose overflow goal is
  proved cannot trap either, and one that is not proved is a trap the verifier cannot
  rule out.

### 7.2 Theorems *(later)*

- Lean-style theorems:

  ```ayu later
  theorem rev_rev[T](xs: List[T]) : xs.reverse().reverse() == xs := by induction xs <;> simp
  ```

### 7.3 Typed holes (the "AI writes, compiler proves" loop)

`?name` marks a missing expression. A program with holes still type-checks, and `build`
compiles each hole to a trap that reports the hole (§7.1). `build` and `run` warn about every
hole. A hole takes its type from its context, so `let x = ?y` needs a type annotation. A
hole standing as a statement in a block has type `()`: it is code run for its effect, such as
a loop over the block's `var`s, and the reports mark which variables in scope are `var`s
(`var s: Int`; `"mutable": true` in JSON).

```ayu fragment
fn sort(xs: Array[Int]) -> Array[Int]
  ensures is_sorted(result) && is_permutation(result, xs)
= ?impl
```

`check --json` reports, for every hole *(the first three are implemented)*:

- the expected type and the allowed effects
- the bindings in scope, and the functions it may call (those whose capabilities fit),
  with their signatures and contracts: the program's functions and its impls' methods,
  not the prelude's (§4), a trait's own declarations, or `from_template`, which only a
  template literal calls
- the contracts of the enclosing function that the filled-in code must satisfy
- if the user requests it, candidate fills from type-directed search

The intended workflow:

1. A human or an AI writes the signature, the effects and the contract.
2. An AI fills in the holes.
3. `check --verify` either proves the contract or returns a counterexample, as structured
   JSON (`check --json --verify`, §7.1), which the AI uses to try again.
4. This repeats until there are no holes and every contract is proved.

Because effects are part of the signature, a filled-in implementation can never acquire
capabilities beyond those the human declared.

`ayu fill` drives this loop with a configured model. *(later)* Its prompts are built
with the prompt features in §11.

- **Implemented:** `ayu fill <program> [--tries N]` fills the holes one after another.
  - **The model is a command**: `$AYU_FILL_CMD` (for example `claude -p`) runs with `sh -c`, gets the prompt on stdin, and prints the code. Ayu holds no API keys and works with any model.
  - **The prompt** has:
    - a short primer on Ayu
    - the file
    - what `ayu check --json` says the hole needs (type, capabilities, bindings, callable functions, contracts)
    - each earlier try, with why it was rejected
  - **A try is kept when**, with the expression in place of the hole:
    - the program compiles
    - it has one hole fewer
    - no goal of the enclosing function might fail

    The goals are checked once the function has no holes left. Without a solver, compiling is enough.
  - **A statement hole** (type `()`) is answered with statements, one per line; the prompt says so.
  - **Feedback on a rejected try** is the compile error, or the failing goals as JSON with their counterexamples (§7.1).
  - **The expression replaces the hole in place**, in parentheses only where an operator next to the hole could bind into it. A file that was formatted is formatted again; others keep their layout.
  - **After `--tries` tries (3 by default)** without success, the file is left as it was, and so it is when the model command fails.

## 8. Concurrency

### 8.1 Primitives

```ayu run
fn compute(n: Int) -> Int = n * 2

fn produce(ch: Chan[Int]) with Spawn {
  for i in 0..3 {
    let _ = ch.send(i)
  }
  ch.close()
}

fn demo() -> Result[Int, String] with Stdio, Spawn {
  let t: Task[Int] = spawn compute(21)  // starts a new guest thread
  let v = t.join()?                     // waits until it finishes

  let ch: Chan[Int] = chan(16)          // capacity 16; chan(0) is unbuffered
  ch.send(v)?                           // waits while the channel is full
  let w = ch.recv()?                    // waits while it is empty

  let numbers = chan(0)
  spawn produce(numbers)
  for n in numbers { print("got ${n}") } // ends when the channel is closed

  let quit: Chan[Int] = chan(1)
  quit.close()
  let s = select {
    let x = ch.recv() => x
    quit.closed() => -1
  }
  Ok(w + s)
}

pub fn main() with Stdio, Spawn {
  print("${demo()}")
}
```

```output
got 0
got 1
got 2
Ok(41)
```

*(later)* `spawn { ... }` with a block (today a task is a call, `spawn f(x)`), and
`timeout` and `send` arms in `select` (§8.4).

A channel is one value that both sends and receives, as in Go; the element type is
inferred from its uses. `join`, `recv` and `send` give a `Result`, `Err("cancelled")`
when the task is cancelled instead of waiting (§8.2), so `?` passes that on. A send on an unbuffered channel returns once a receiver has taken
the value. The name `spawn` stays (rather than Go's `go`): an ayu is a fish, and fish spawn.

### 8.2 Structured concurrency

A task never outlives the code that spawned it, so a signature tells the whole story: when a
function returns, the work it started is finished.

- **Every function is a school** (a school of fish). Before a function returns, it waits
  for every task it spawned. A function without `Spawn` can therefore never leave work
  running behind it.
- **A returned task is handed over.** If the function's result is a `Task`, that task is
  not waited for; the caller adopts it into its own school.
- **`school { ... }` blocks** do the same for part of a function. The block waits at its
  end for the tasks spawned directly inside it, and its value can be a `Task` to hand over.

```ayu
fn sum(xs: List[Int]) -> Int = xs.fold(0, fn(n: Int, x: Int) -> Int { n + x })

fn total(left: List[Int], right: List[Int]) -> Result[Int, String] with Spawn {
  let (a, b) = school {
    let a = spawn sum(left)
    let b = spawn sum(right)
    (a.join(), b.join())
  }                                   // both tasks have finished here
  Ok(a? + b?)
}
```

Go has no such construct: the same code there needs a `sync.WaitGroup` or
`errgroup.Group`, and forgetting `Wait()` compiles and leaks goroutines.

**Failures.** A task that fails (a broken contract, an assertion, a hole, a division by
zero, a trap of the machine such as a stack too deep) records the failure instead of
ending the program. `join` fails in the joining task with the same
failure, and so does the end of the school if nobody joined the task. A school also
reports a failed task the next time it spawns, once nothing but the school holds the task
(code that still has it may handle the failure), so a loop that never ends still sees it.
A failure therefore travels up through schools to `main`, unless code in between handles
it: `task.try_join()` waits like `join` but gives `Result[T, String]`, `Err` with the text
the failure would end the program with (an `assert_eq` without its two values). The
failure is then handled: the school does not throw it again, though `join` on the task
still fails with it. A library such as `http.serve` runs each request in a guard task
that turns a failure into a 500 response:

```ayu
fn respond(conn: Conn) with Net {
  let _ = conn.write("HTTP/1.1 204 No Content\r\n\r\n")
}

fn internal_error(why: String) -> String = "HTTP/1.1 500 Internal Server Error\r\n\r\n${why}"

fn handle(conn: Conn) with Net, Spawn {
  let t = spawn respond(conn)
  match t.try_join() {
    Ok(_) => {},
    Err(why) => { let _ = conn.write(internal_error(why)) },
  }
  conn.close()
}
```

Tasks are started freely inside loops; waiting happens only where the school ends. A
server is therefore written as in Go, with one task per connection:

```ayu
pub fn main() with Net, Spawn, Stdio {
  match listen(8080) {
    Ok(server) => {
      while server.is_open() {
        match server.accept() {
          Ok(conn) => { let _ = spawn handle(conn) } // one task per connection
          Err(_) => ()
        }
      }
    }
    Err(e) => print(e)
  }
}                                     // reached when the listener closes: waits for the
                                      // requests in flight, a graceful shutdown for free

fn handle(conn: Conn) with Net {      // no Spawn: leaves nothing running
  let _ = conn.write("hello\n")
  conn.close()
}
```

This is the built-in TCP layer (`examples/echo.ayu`, and `examples/http.ayu`, which
parses requests and routes them by hand; `std/http`, §13.6, is the package that does it,
with `http.serve` running the loop): `listen(port)` (on localhost) or `listen_on(host, port)`
(`"0.0.0.0"` for every interface), `server.accept()`, `server.is_open()`, `conn.read()`, `conn.write(text)`,
`conn.read_bytes()`, `conn.write_bytes(bytes)`, `conn.set_deadline(d)` and `close()`, imported from `ayu:net`.
`read` gives UTF-8 text and never ends inside a character: a character cut off at the
end of what arrived waits for the next `read`, and bytes that are not UTF-8 are an error
(they are left for `read_bytes`). `read_bytes` gives the bytes as they came, as `Bytes`.
Both give at most 4 KiB, and nothing at the end of input. Every call but `close`
returns `Result[_, String]` with the host's message (`listen on 127.0.0.1:8080: Address
already in use`), so a task can pass an error on with `?` and end without stopping the
server. Port 0 is any free port the system chooses: `server.port()` says which, and
the host writes it to stderr (`listening on 127.0.0.1:53817 (port 0: the system chose
it)`), for whoever started a server whose listener the program does not hold
(`http.serve(0, handle)`), such as a test. The
host keeps the error of each thread's last call; the guest asks for it (`failed()`,
`error(buffer, capacity)`) to build the `Err`. *(later)* A typed `NetError` in place of
the `String`.
`conn.set_deadline(d)` gives a connection a deadline a `Duration` `d` from now: a read
or write still waiting then, and every one after it, fails with `read: the connection's
deadline passed` (or `write: ...`); `set_deadline(Duration.zero())` (or less) clears it. A server uses it for its
time limits (a client slow to send its headers or body, an idle keep-alive connection).
It returns `()`; on a closed connection it fails like any use of one.
`server.accept_tls(chain, key)` accepts the next connection inside TLS (implemented): the
server shows `chain` (PEM certificates, its own first) and proves it holds `key` (a
`Secret[String]`, a PEM private key: PKCS #8, PKCS #1 or SEC 1). TLS 1.2 and 1.3, rustls on
aws-lc-rs as for the client (§13.6, "TLS"), ALPN `http/1.1`, no client certificate asked
for. The connection is a `Conn` like any other: `read` and `write` take and give
plaintext, and `close` sends TLS's `close_notify`. The handshake is done on the
connection's first read or write, in the task that serves it, so a slow or hostile client
holds up that task alone and never the accepting loop; a handshake that fails is that
read's or write's error (`TLS: ...`). A chain or key that does not read, or a key that
does not fit the certificate, is `accept_tls`'s error at once, before it waits, and no
error quotes the key. A configuration is made once for a chain and key and reused. A
recording names the chain by a hash and holds nothing of the key. *(later)* Several
certificates chosen by the name the client asks for (SNI), and certificates reloaded
while the server runs.

`std/http` moves the loop into the library: `http.serve(8080, handle)`, with `handle` a
function from a `Request` to a `Response` (§13.6). A school keeps only its live tasks, so the list does not grow with finished requests. On
plain Wasmtime every request is an OS thread; under greent it is a fiber, as cheap as a
goroutine.

**Signals and graceful shutdown** *(implemented under `ayu run` and in executables, on
Unix)*. SIGTERM, SIGINT (^C), SIGHUP and SIGQUIT are handled alike:

- **The first one closes every listener**, which is all a shutdown needs: an `accept`
  waiting on one returns `Err` (`accept: the listener was closed: the program got
  SIGTERM`), `listener.is_open()` is false, so the loop above ends, and the school waits
  for the requests in flight. `http.serve` returns `Ok(())` then. The run prints
  `SIGTERM: stopping: ...` to stderr and ends as it normally would, with status 0.
  With an admin port (`AYU_ADMIN_PORT`, §12.9) the signal first turns readiness off,
  and the listeners close only after a drain delay (`AYU_DRAIN_MS`, 5 seconds there,
  none without an admin port), while the platform stops sending requests.
- **A program with no listener open** (a command-line tool) stops at once, as a signal
  stops any process, with the status a shell gives it (128 + the signal's number: 130
  for ^C). So does any program on a second signal, when a request does not finish.
- `ayu run --record` writes out what it recorded before such an exit.
- **The requests still in flight after a grace period are cancelled**: `AYU_GRACE_MS`
  milliseconds after the first signal (25 seconds if not set, within Kubernetes's
  default of 30 before it kills the process; the drain delay is part of it), every
  task is cancelled, so their waits
  give `Err("cancelled")` and they end through their own clean-up (below). The run
  prints `SIGTERM: the grace period is over: ...`, and ends as before once they have.
  `std/http` answers such a request 503 (§13.6).
- **A program that handles signals itself** (`std/signal`, with the capability `Signal`;
  `src/runtime/signal.rs`). The default above stays: a program that says nothing stops at
  the first ^C, at once, even in the middle of a loop that waits on nothing. Only code
  that asks handles a signal, so `ayu caps` shows which functions do:

  ```ayu fragment
  import "std/signal"

  fn reload(hups: signal.Signals) -> Result[(), String] with Fs, Signal {
    loop {
      let _ = hups.next()?            // waits for SIGHUP; Err("cancelled") on shutdown
      config.store(load_config()?)
    }
  }

  pub fn main() -> Result[(), String] with Fs, Net, Spawn, Signal {
    let hups = signal.listen([signal.Hup])?
    spawn reload(hups)
    serve(...)
  }
  ```

  - `signal.listen(list) -> Result[Signals, String]` takes the signals in `list`
    (`Hup`, `Int`, `Term`, `Quit`, `Usr1`, `Usr2`, and `Winch`, the terminal's new
    size, for a full-screen tool) from the moment it returns: they no longer stop the
    program (`Winch` never does), but wait in the `Signals` (as connections wait for a
    listener's `accept`) until `.next()` takes them, the oldest first, one each time.
    `.next()` waits as any wait does, so a cancelled task gets `Err("cancelled")`.
    `.close()` gives them back to the default; *(later)* so does the end of the code
    that holds it.
  - **^C always gets through.** A signal that comes again while the one before it has
    not been taken stops the program at once, as a second signal does now. So a program
    that takes `Int` and then gets stuck still stops on the second ^C.
  - `signal.cancel_on_stop()` is the one line for a tool that cleans up on ^C: from
    then on, the first SIGINT, SIGTERM, SIGHUP or SIGQUIT that is not taken cancels every
    task, as the end of a grace period does, instead of stopping at once. The waits give
    `Err("cancelled")`, the tasks end through their own clean-up, and the program ends
    with 128 + the signal's number. With a listener open, the graceful shutdown above
    applies, as before. It cancels tasks, as the end of a grace period does, so the
    work runs in one (`let t = spawn work()`, then `t.join()`); `main`'s own waits go
    on *(later: `main` as a task too)*. A loop that waits on nothing does not see the
    cancellation until it waits, so the line is for programs that wait; the second
    signal stops it at once.
  - A recording keeps each signal `.next()` took, and a replay gives the same ones at
    the same `.next()`, without a real signal. Under `ayu test` no signal comes, unless
    a test sends one (`signal.send_in_test(sig)`, *(later)*).
  - Not the others: ^Z (SIGTSTP, SIGCONT) stays the shell's; the runtime handles
    SIGCHLD (`Process`) and SIGPIPE (a write to a closed pipe is that write's error);
    `sleep` and deadlines stand for SIGALRM; SIGKILL and SIGSTOP cannot be taken. On
    Windows, Ctrl-C and Ctrl-Break come as `Int`. In a browser there are no signals.

  Readiness, the program's readiness check and the drain delay are in §12.9.

**Cancellation** *(implemented)*. Cancelling a task asks
it to stop; it stops itself, through its own `?` and its own clean-up, so no code is cut off
half way:

```ayu
fn fetch(port: Int) -> Result[String, String] with Net {
  let conn = listen(port)?.accept()?   // stands in for a request
  let text = conn.read()?
  conn.close()
  Ok(text)
}

fn crawl(ports: List[Int]) -> Result[Int, String] with Net, Spawn, Clock {
  for port in ports {
    let _page = fetch(port)?          // Err("cancelled") once the task is cancelled
    sleep(Duration.ms(100))?          // so is every wait
  }
  Ok(ports.len())
}

fn start(ports: List[Int]) with Net, Spawn, Clock {
  let t = spawn crawl(ports)
  t.cancel()                          // returns at once; `t` stops at its next wait
}
```

- `task.cancel()` marks the task and its school's tasks, and those they spawn, as
  cancelled. It needs `Spawn`, returns `()` and does not wait; `join` waits for the end.
  Cancelling a task that has ended does nothing. The main thread is never cancelled.
- **Every call that waits returns a `Result`**, and in a cancelled task gives
  `Err("cancelled")` instead of waiting: at once if the task is cancelled already, or
  when the cancellation comes while it waits: `ch.recv()` and `ch.send(v)`
  (`Result[T, String]` and `Result[(), String]`), `task.join()` (`Result[T, String]`:
  cancelling the joining task, not the joined one), `sleep(d)`
  (`Result[(), String]`), and the network calls, which return a `Result` already:
  `accept`, `read`, `write`, `read_bytes` and `write_bytes` (so the `std/http` server
  too), and the `Db` calls, whose error is of kind `cancelled` and which stop a
  statement running on the server (§6.1). Computation that does not wait is not interrupted: a task in a long loop with no wait
  checks `cancelled()` (needs `Spawn`) itself.
- **A call that need not wait completes**, even in a cancelled task: a `recv` on a
  channel that has a value gets it, a `send` with room sends, a `join` of a task that
  has ended gives its result, an `accept` with a connection waiting or a `read` with
  bytes arrived gets them. So a send that gives back a resource (a server's slot for
  a connection) still happens in a cancelled task, and a loop that never waits still
  needs `cancelled()`. `sleep` always waits, so it gives `Err` at once. A `send` on
  an unbuffered channel that is cancelled while it waits for a receiver takes its value
  back: `Err` means the value was not sent.
- `for v in ch` in a cancelled task ends, as if the channel were closed, when it would
  wait. `try_join` in a cancelled task gives `Err("cancelled")` when it would wait.
- **`select` has a `cancelled() => ...` arm**, ready when no channel arm is and the task
  is cancelled: at once if it is already, or when the cancellation comes while the
  select waits. Like a call that need not wait, an arm whose channel is ready is still
  taken in a cancelled task, whatever the arm's place; with `_` too, `cancelled()`
  comes first. A select has at most one, and binds nothing (`let v = cancelled()` is an
  error).

  ```ayu
  fn next(jobs: Chan[Int]) -> Result[Int, String] with Spawn {
    select {
      let job = jobs.recv() => Ok(job * 2)
      cancelled() => Err("cancelled")
    }
  }
  ```

  A `select` without the arm has no `Result` to give `Err` in, so in a cancelled task
  it goes on waiting for its channels, as before. That is the rule that changes least:
  the arms say everything a select can do, and the program says what cancellation
  does by writing the arm. Such a task holds up the school (or the shutdown) that waits
  for it; under `ayu test` a run in which it is the last to wait is a deadlock, which
  says `waits in a select`. One with `_` never waits.
- The error is the text `cancelled`, a `String` like the network calls' errors, so `?`
  passes it on in the same functions. *(later)* A typed error, with the typed `NetError`.
- `join` on a task that failed fails as before; `try_join` stays the way to handle a
  failure. A cancelled task that ends with `Err("cancelled")` has simply returned that.
- What cancels: `cancel()`; a school's deadline; and the shutdown's grace period, which
  cancels the requests still in flight `AYU_GRACE_MS` after the first signal (above).
  Each lets the tasks end themselves, and what waits for them waits as before.
- **A school's deadline**, `school(deadline: d) { ... }`, is the `Duration` `d`
  from the block's start (evaluated there; zero or less has passed already).
  `deadline` is a labelled parameter (§6): `school(Duration.s(5))` is an error that
  says `deadline:` is required. When it passes, the tasks spawned in the block, and those they spawn, are
  cancelled, as if `cancel()` were called on each: their waits give `Err("cancelled")`
  and `cancelled()` is true. It needs `Clock`, since what runs then depends on the time.

  ```ayu
  fn fetch(port: Int) -> Result[String, String] with Net {
    let conn = listen(port)?.accept()?
    conn.read()
  }

  fn fastest(primary: Int, mirror: Int) -> Result[String, String] with Net, Spawn, Clock {
    let (a, b) = school(deadline: Duration.s(2)) {
      let a = spawn fetch(primary)
      let b = spawn fetch(mirror)
      (a.join(), b.join())
    }                                   // at most about two seconds
    match a? {
      Ok(text) => Ok(text)
      Err(_) => b?
    }
  }
  ```

  - The block's own code is not cancelled (the main thread never is): a `join` in it
    gives what the cancelled task returned. The block still ends by waiting for its
    tasks, so it ends once they have stopped, soon after the deadline if they wait
    through calls that give `Err`.
  - The deadline is passed down, as Go's `context` is: a task takes the deadline of
    the code that spawns it, so a function called in the block that spawns tasks of its
    own, and the tasks those spawn, have it too. Nested deadlines take the earlier.
    A task the block hands over (its value) keeps its deadline.
  - Only the tasks see it, at their next wait or `cancelled()`: every 10 ms while they
    wait, as for a task below a cancelled one.
- A linear value alive in a cancelled task is still used exactly once: the error path
  must end it, as any `?` must.
- `ayu test`'s deterministic scheduler runs cancellation deterministically: `cancel` is
  an ordinary step of the schedule, and `cancelled()` is a point where it may switch
  threads (so a loop that checks it lets the canceller run; `--systematic` lets the
  others go first there, so this is no preemption). Time is virtual under it (§8.5), so
  deadlines are deterministic too: a school's deadline passes when every thread waits
  (or only one checking `cancelled()` can run) and the deadline is the next thing on
  the clock, and `sleep(Duration.min(1))` in a test takes no minute. *(later)* It explores a
  cancellation arriving at each wait, so a test can show that a task cleans up wherever
  it is cancelled.
- How it works: a task records the task that spawned it (and holds a reference to it),
  and a task is cancelled if it or any task above it is marked, so `cancelled()` walks
  up the chain. Before a wait it can stop, a task stores the address it waits at in its
  record; `cancel` sets the mark and wakes that address. The tasks below a cancelled one
  see the mark when their wait next times out (every 10 ms), or at once where `cancel`
  wakes every waiting thread: under the deterministic scheduler, and on a host that can
  (greent, §8.4), where a wait has no timeout. A module that spawns imports
  `greent.wake_all: () -> i32` for that, and its first `spawn` calls it once: a count of
  the threads woken (0 or more) says that the host can, and -1 that it cannot, which every
  host with an OS thread for each task answers, in a recording and its replay too. A
  thread that does not wait yet when it is called returns from its next wait at once, so
  a task between its check of the mark and its wait is not missed. A task with a
  deadline still waits in slices of 10 ms, as nothing wakes it when the deadline
  passes, and so does a wait for a channel's lock, which is short and which no
  cancellation ends. The host's waits
  check the mark between slices of 10 ms, reading the task from the module's
  `ayu_task` global: `sleep`; `read` and `write`, whose socket times out every slice
  (and at the connection's deadline); `accept`, which polls its listener (made not to
  block) for a slice at a time; and a `Db` statement, beside which a thread watches the
  mark and sends Postgres's cancel request when it is set (a wait for a free
  connection of the pool is sliced too). The main thread, which is never cancelled,
  waits without slices. A transaction belongs to the thread that began it; when a
  task's thread ends, by returning or on a failure, the host rolls back what it left
  open.
- Deadlines: each thread keeps, in a second global, the deadline of the tasks it spawns
  now, which a task starts with its own; `spawn` copies it into the new task's record,
  and a school with a deadline sets it to the earlier of the two for its block. The
  host gives a deadline (`ayu:clock.deadline(ms)`) and says whether one passed
  (`ayu:clock.passed`), on a monotonic clock or the scheduler's virtual one. They are not
  recorded as reads of the clock; what they decided is: in a recording build every check
  of a cancellation (`cancelled()`, and those of `recv`, `send`, `select`, `join` and
  `try_join`) passes through `ayu:replay.cancelled`, which records each check that found
  the task cancelled, by a `cancel`, a deadline or the shutdown, and a replay answers each
  check from the recording, not from the clock or the memory (§12.8).
  `cancelled()` checks the task's deadline before the marks above it, and so do the
  host's waits. A select with a `cancelled()` arm stores the address it waits at (the
  count of sends), so `cancel` wakes it. The shutdown cancels every task by setting a
  word of the shared memory that `cancelled()` and the host's waits read, and then
  waking every task that waits, on a host where their waits have no timeout.
- Stages: (1) `cancel`, `cancelled`, and the `Result` of `recv`, `send`, `join` and
  `sleep` *(implemented)*; (2) the network calls and the `Db` calls, and the rollback
  of a transaction whose task ends without ending it *(implemented)*; (3) the
  `cancelled()` arm of `select`, school deadlines and the shutdown's grace period
  *(implemented)*.

### 8.3 Sharing rules (no data races by construction)

- Values are immutable, so they can always be shared between threads.
- A closure cannot capture a `var` (§5), so no closure passed to a task can share one.
  The compiler rejects such code.
- Threads communicate through `Chan[T]`, and a task's result comes back through `join`;
  there is no shared mutable state. *(later)* `Mutex[T]` and `Atomic[T]` as the only
  shared mutable state.

### 8.4 Execution model

- `spawn` becomes a call to `wasi.thread-spawn`. Each guest thread is a separate Wasm
  instance sharing one linear memory.
- `Chan`, `Task.join` and `school` are implemented in the guest with atomics and
  `memory.atomic.wait32` / `wait64` / `memory.atomic.notify`.
- Blocking WASI calls are written as ordinary synchronous calls.
- **The language runtime contains no scheduler.** On a plain wasi-threads host every task
  is an OS thread. On an M:N host such as greent, tasks are fibers: waiting or blocking I/O
  parks the fiber, not the OS thread.
- Thread creation goes through a single internal interface, so the backend can move to the
  shared-everything-threads `thread.spawn` once it is standardized.
- **Implemented so far:**
  - `spawn f(args)` on a call to a function of the program, giving a `Task[T]`, and
    `task.join()`, a `Result[T, String]` (`Err("cancelled")` in a cancelled task, §8.2).
    Joining a task again returns the same result. `spawn` needs `Spawn`; `join` needs no
    capability. `task.try_join()` gives the task's failure as `Err` (§8.2).
    `task.cancel()` and `cancelled()` need `Spawn`.
  - `chan(capacity)`, `ch.send(v)` and `ch.recv()`, all needing `Spawn`; `send` gives a
    `Result[(), String]` and `recv` a `Result[T, String]`. A capacity outside
    `0..=16777216` fails like a broken `requires` of `chan`.
  - Schools (§8.2): functions and `school { }` blocks wait for their tasks, returned
    tasks are adopted by the caller, and failures travel up through `join` and schools.
    `return` inside a `school` block is not supported yet.
  - `select { let v = a.recv() => ..., b.recv() => ..., _ => ... }` (needs `Spawn`):
    receives from the first arm whose channel has a value and runs its body; the arms'
    bodies have one type, like `match`. Arms are tried in source order, so earlier arms
    take priority (Go picks at random among ready arms; an order is deterministic and
    lets a quit channel come first). An arm that receives names the value with `let`,
    which takes a pattern that matches every value, as a `let` in a block does
    (`let (id, reply) = jobs.recv() => ...`); `let _` or no `let` drops it. With a `_`
    arm, as in `match`, a select that finds nothing ready runs it instead of waiting. Otherwise it sleeps until the next send on any channel
    (a global send counter it waits on) and tries again; deadlock reports say "waits in
    a select". A send moves that counter only when a select is asleep: the select
    counts itself and looks at its channels once more before it sleeps, so a send either
    is found or finds the select counted, and a program whose selects are not waiting
    has no word of memory that all its sends write. An arm `ch.closed() => ...` is ready once the channel is closed and
    empty; a `recv` arm on such a channel never is. An arm `cancelled() => ...` is
    ready in a cancelled task when no other is (§8.2). Not yet: `send` arms and
    timeouts.
  - `ch.close()` (needs `Spawn`): values sent before it are still received. Then
    `send` fails, as does a second `close` and `recv()` on the closed channel once
    it is empty (each like a broken `requires`, as Go panics). `for v in ch { body }`
    receives until the channel is closed and empty; it is the way to drain a channel
    (`for` also walks lists, maps and ranges, §5).
  - Each channel has a 64-bit state word (flags and a count of changes) that every
    send, receive and `close` bumps; blocked senders and receivers sleep on it, so a
    `close` between checking and sleeping is never missed.
  - Under `ayu run` a program in which every thread waits forever hangs; under
    `ayu test` the deterministic scheduler reports the deadlock. *(later)* `spawn { ... }`
    blocks (§8.1).
- **Module layout.** Only modules that use threads or channels take the wasi-threads form,
  so other modules are unchanged. They import a shared memory as `env.memory` (and still
  export it as `memory`). Modules that `spawn` also import `wasi.thread-spawn` and export
  `wasi_thread_start`. These names come
  from wasi-threads rather than the `ayu:<capability>` scheme, so any wasi-threads host can
  start its threads; the imports of its capabilities still need a host of Ayu's (§1), and
  so does `greent.wake_all` (§8.2), which a host that cannot wake every thread gives as a
  function that returns -1. The heap's bump offset moves from a global, which is per instance and so
  per thread, to address 0, and allocation takes it with an atomic add. A task is a heap
  object: `[0] state | [4] failed site | [8] function | [12] next task in the school |
  [16] result | [24] [32] failed values | [40] cancelled | [44] the task that spawned it |
  [48] the address it waits at | [52] [64] when its school next looks for finished tasks |
  [56] deadline | [72..] arguments`. Each thread keeps its
  task in a global, `ayu_task` (0 in the main thread), and the deadline of the tasks it
  spawns in another. `wasi_thread_start` calls the
  function, stores the result, sets the state and wakes `join` with
  `memory.atomic.notify`. `join` waits with `memory.atomic.wait32`.
- **Schools** link their tasks through the `next` field and wait for them at the end
  (`ayu.school_end`). A `spawn` first unlinks the tasks that have finished
  (`ayu.school_prune`), and throws the failure of one that failed and that only the
  school holds. It walks the list only when a task has failed since it last did (a count
  of failed tasks changed), when that walk left a failed task that code still held, or
  after as many spawns as the walk kept tasks: a failure is thrown at the same `spawn`
  as if every one walked, and a school with many live tasks does not pay for all of
  them at each new one. A task handed over by a return is marked `next = -1`, and the
  caller links it into its own school (`ayu.adopt`). A function ends a school only if
  one of its tasks could be in it: its body has a `spawn`, a `school` block, or an
  expression of type `Task` (a call or a `join` that hands one over). Any other function,
  one that only computes, is the same code in a program with threads as in one without.
- **Failures in threaded modules** throw the Wasm exception `ayu.fail` instead of trapping,
  because wasi-threads ends the whole program when any thread traps. A failed check
  calls one function of the module with its site, `ayu.fail`, which holds the module's
  only `throw`: a function with a `throw` of its own ran several times slower under
  Wasmtime, even when the check never failed.
  `wasi_thread_start` catches it and stores the site and values in the task, and `join`
  or the school's end throws it again in the parent. `try_join` marks it as handled
  instead (task state 3) and finds its text in a table of the sites' texts, which the
  module has only when it uses `try_join`. An `Int` division checks its divisor and
  fails at its own site (`division by zero at 3:12 in 'ratio'`), and so does arithmetic
  that overflows (``integer overflow in `+` at 3:12 in 'total'``). The sites of the
  prelude's functions that a program does not call are empty lines of `ayu:sites`, and
  have no text in the table. A trap of the machine
  in a task (stack exhaustion, an out-of-bounds access) cannot be caught in Wasm, so the
  host does what `wasi_thread_start` would: it marks the task failed with site -1, drops
  the thread's reference and wakes the waiters. The other tasks go on; `try_join` gives
  `Err("the task stopped on a Wasm trap ...")`, and `join` or the school ends the run
  with `a spawned task failed:` and the trap's message. The task's memory is not freed.
  Under the deterministic scheduler (`ayu test`) such a trap still ends the run.
- **Channels** are ring buffers behind a lock: `[0] lock | [4] slots | [8] unbuffered |
  [16] received | [24] sent | [32] sleepers | [36] senders being received | [40..] slots`.
  The two 64-bit counters only grow, so a waiter sleeps with `memory.atomic.wait64` until
  the counter it watches changes. An unbuffered channel has one slot, and its `send` also
  waits until the receive count passes its own value. A thread counts itself in the
  channel before it sleeps, and a send, a receive or a close wakes threads
  (`memory.atomic.notify`) only when the count is not zero: the sleeper counts itself
  before it looks at what it waits for and the other reads the count after changing that,
  so one of them sees the other. `select` is counted the same way, next to the send
  counter it waits on. Under the deterministic scheduler nothing is counted, and every
  change goes to the scheduler. The lock is 0 when free, 1 when held and 2 when held and a thread
  sleeps for it, so freeing it wakes a thread (`memory.atomic.notify`) only when one
  sleeps. Under the deterministic scheduler every unlock still goes to the scheduler,
  which may switch threads there.
- **Ending a run.** The called function, being a school, waits for its tasks. Tasks left
  behind by a failure that unwound their school are stopped when the call ends, and a trap
  in any thread stops every thread. On OS threads the runner stops them with Wasmtime's
  epoch interruption; on greent, greent stops the run (below).
- **The runtimes.** `ayu run` and executables (§12.9) run a module with threads on
  [greent](https://github.com/azihsoyn/greent-wasmtime) (a pinned commit, embedded as a
  library): its tasks are green threads that a few threads of the operating system, the
  workers, take turns running, as many as the machine has cores (`AYU_WORKERS` sets the
  number; greent's own `GREENT_*` variables are read too). Each green thread is an instance
  of the module of its own, as on OS threads. greent does the wasi-threads imports itself:
  `wasi.thread-spawn`, and `memory.atomic.wait32/64` and `notify`, which it rewrites into
  calls to its scheduler, so a `join`, a channel or a lock that waits parks the green thread
  and the worker runs another. The host's calls that wait park only their green thread too:
  `read` and `write` on a connection do not block, and wait for its socket to be ready on
  greent's reactor (greent's `wait_ready`), with no OS thread of their own; `accept`, a
  connection inside TLS, a recorded or replayed run, and every `Db` call run on greent's
  pool of OS threads while the green thread is parked (greent's `blocking`), and `sleep`
  waits on greent's timer. A wait of the module (`join`, a channel, a `select`) has no timeout
  there: greent wakes every task that waits when a `cancel` or the end of a shutdown's
  grace period asks it to (`greent.wake_all`, §8.2, §12.9), and when the run is stopped.
  The host calls still wait in slices of 10 ms that see the task's cancellation, its
  deadline and the end of the grace period, and so does a wait of the module in a task
  with a deadline: a deadline that passes while a task waits is seen only at the end of
  a slice. *(planned)* A task with a deadline waits for the time that is left of it. The readiness check is a green thread of its own,
  called from the admin server's thread (greent's `call_aside`). When the called function
  returns, the run is stopped: the tasks still running end at once, at their wait or their
  next preemption. Failures are as on OS threads: a failed check names its site, in `main`,
  a task or the readiness check, and a task that stops on a trap of the machine fails only
  its task, which `join` and its school see (§8.2). A debug run (§12.12) is one in every
  task: greent tells the host of each instance it makes, before the instance runs
  anything (also one it reuses for another task), and the host sets that instance's
  switch. So the mode is chosen when the run starts, and one compiled module serves both.
  Green threads are preempted at greent's tick (1 ms), by a signal where greent
  supports it, and the stacks of parked ones are compacted. The runtime takes about 1% of a
  core while the program is idle, for that tick.
  `AYU_RUNTIME=threads` runs every task on an OS thread of its own, with Wasmtime's own
  threads, as before; so does everything that needs one OS thread per task or Ayu's own
  control of each thread: `ayu test` (the deterministic scheduler, §8.5, and the work
  limits of `assert_scales` and `--max-work`), `ayu run --record`, `ayu replay` and `ayu
  why`, tracing (`--trace`, `--profile`, OTLP), `--perf-map` and a module without
  threads. An executable carries a module with threads compiled ahead of time for both,
  greent's code and Wasmtime's, and runs greent's unless `AYU_RUNTIME=threads` or tracing
  asks for the other (§12.9). Wasmtime is greent's patched one in every case, so the
  binary has one Wasmtime.
- **Spectre hardening.** On both runtimes, code the compiler made from the program's own
  source is compiled without Cranelift's Spectre hardening of memory accesses
  (`enable_heap_access_spectre_mitigation`). That hardening keeps one part of a process
  from reading another part's memory through speculation; here the program is the whole
  process, as a Go or Rust binary is, so there is nothing for it to guard, and it costs
  about 9% on code that copies bytes (a bounds check before every `memory.copy` and
  `memory.fill`). Wasm built by someone else, plugins (§10.7), runs in an engine of its
  own that keeps it.
- Tracing follows tasks (§12.7): every thread records its own spans, and a task's first
  span is a child of the span that spawned it.

### 8.5 Deterministic testing

Every point where a guest thread can block or interleave passes through the standard
library: spawn, channel operations, `join`, `cancel` and `cancelled()`, and the atomic
wait/notify underneath them (and `Mutex` and `Atomic`, once they exist). That makes a whole-program schedule observable and controllable.

- **Test mode.** `ayu test` links a deterministic scheduler shim. Only one guest
  thread runs at a time, and the shim chooses which thread runs next at each
  synchronization point.
- **Record and replay.** A failing run prints its schedule seed, or under `--systematic`
  its schedule. Running `ayu test --seed S` or `ayu test --schedule P` reproduces the same
  interleaving exactly, including
  `select` choices and `Clock` and `Random` results, because those effects are routed
  through the shim.
- **Exploration.** `ayu test --explore N` runs N schedules, each chosen at random from
  its seed (implemented). `ayu test --systematic` runs every schedule with at most K
  preemptions, and says whether it covered them all (implemented). *(later)* Randomized
  priority scheduling (PCT), to find bugs that only occur at shallow interleaving depth,
  and dynamic partial-order reduction (DPOR): one schedule per order of the dependent
  operations, rather than per order of all of them.
  Threads share no mutable memory (§8.3), so two operations depend on each other only if
  they act on the same channel or task, which makes the reduction exact.
- **Built-in checks.** It detects deadlocks (every thread blocked), tasks left running when
  a school ends (which should be impossible by construction), and contract violations
  reached on any explored schedule.
- **Host integration** *(later)*. A host protocol lets an M:N runtime such as greent run in
  the same deterministic mode, so that a trace recorded in production can be replayed
  locally.

Ordinary builds do not include the shim and pay nothing for it.

**Implemented so far:**

- Test builds with threads import `ayu:sched.wait`, `notify` and `yield` in place of
  `memory.atomic.wait32/64` and `notify`, and yield at `spawn`, `send`, `recv`, `join`
  and `cancelled()`. `cancel` notifies the address -1, which wakes every waiting thread.
  The host runs one thread at a time. At each of those points it picks the next runnable
  thread with SplitMix64 seeded by the schedule seed, so a seed determines the whole
  interleaving and the program's output.
- Time is virtual: it stands still while a thread can run. `sleep` waits for the
  virtual clock to reach its end, and when no thread can run the clock jumps to the
  next timer, the end of a sleep or a school's deadline (§8.2); a deadline wakes every
  waiting thread, which checks again whether it is cancelled. The program's own
  `cancelled()` calls `ayu:sched.idle`, a yield at which the clock also moves on if no
  other thread can run, so a loop that only checks it reaches its deadline. A run is
  deadlocked only when no thread can run and no timer is left.
- `Time.now()` and `Instant.now()` read the virtual clock too: under `ayu test`,
  `Time.now()` starts at 2026-01-01T00:00:00Z and `Instant.now()` at 0, and only sleeps
  and deadlines move them, so a seed determines the output of a test that reads the time.
  A test without threads has a virtual clock of its own, which `sleep` moves at once.
  `Time.now_unique()` reads the same clock, and keeps its last reading for the test, so
  two readings without a sleep between them are a nanosecond apart.
  `ayu run` reads the real clocks. `Random` is seeded the same way: under `ayu test`
  `random_int`, `random_bytes` and `secure_bytes` draw from a stream that the seed fixes,
  one of its own, so drawing a number moves no schedule, and the same in a test with
  threads and without.
- `ayu test --seed S` (default 1) and `--explore N`, which tries the `N` seeds from `S` on
  and stops at the first failure. A failure prints its seed, and rerunning that
  seed replays it; the seed is the replay key, so no trace file is needed yet. `--json`
  includes `"seed"`.
- The schedule seed also fixes the run's hash seed (§4, "The hash seed"), in a test with
  threads or without, so a seed gives the same run, work counts included, every time.
- `ayu test --systematic [--preemptions K]` (K is 2 by default) runs schedules depth first
  instead of by seed. Where more than one thread can run, option 0 is the thread that was
  running, if it can go on, and the others follow in order; a schedule is the list of
  options taken. Taking any option but 0 from a thread that could go on is a preemption.
  It runs every schedule with no preemption, then every one with at most one, and so on
  up to K (as CHESS does), so a failure found is one with the fewest preemptions. It
  stops at the first failure, and prints its schedule: options joined by dots, without
  trailing zeros, which `ayu test --schedule 0.0.1` replays. A test that passes says
  whether it ran every schedule within K (`all 65 schedule(s) with at most 2
  preemption(s)`) or stopped at the limit, 10,000 schedules or `--explore N`; `--json`
  adds `"schedules"` and `"complete"`, and `"schedule"` for a failure.
  - Without DPOR, two switch points whose operations are independent still make two
    schedules, so the count grows quickly with the number of switch points: the mode is
    for small tests.
- Deadlocks: when no thread can run, the test fails with what each thread waits for and
  where, e.g. `deadlock: every task is waiting (main waits to receive from an empty
  channel in test "t"; task 1 waits for a receiver to take its value in send_one)`.
  Tasks that failed are listed too (`task 1 failed: assertion failed at 3:3 in 'bad'`),
  since the others were probably waiting for them. A run stopped by a failure is not a
  deadlock.
- Later: PCT priorities instead of a uniform random choice, and a bounded systematic mode.
  Runs outside tests are recorded and replayed with `ayu run --record` and `ayu replay`
  (§12.8).

## 9. Memory model and compilation target

- **Linear memory with reference counting.** Wasm GC is not used, because GC references
  cannot be shared between threads today.
  - The compiler inserts reference count increments and decrements, and elides redundant
    pairs in the style of Perceus (Koka).
  - In a module without threads every count is a plain load and store. In a module with
    threads every count changes atomically (below). *(later)* Objects that start out
    thread-local with non-atomic counts, and are marked shared, with everything reachable
    from them, when they escape to another thread (through a `spawn` argument or
    `Chan.send`): Lean 4's scheme.
  - When a value is uniquely owned (count = 1), functional updates reuse it in place
    (functional but in-place, FBIP).
  - Reference cycles are not collected. Immutable data cannot form a cycle; once `Mutex`
    and `Atomic` exist, cycles made through them are the programmer's responsibility.
    *(later)* A cycle detector or weak references.
- **Implemented so far:**
  - Every heap object (struct, enum, `String`, closure) has a header `[-8] size | [-4]
    count`. A negative count marks a static object.
  - Allocation pops a free list per size class (multiples of 8 up to 1 KiB; larger objects
    share one first-fit list) and bumps the heap otherwise. Freed objects go back on their
    list, except, in a module without threads, an object of more than 128 bytes that is
    the last of the heap: the heap's end moves back to where it began. Reused memory still holds the freed object: whoever allocates writes
    every field it will read. Only tasks and channels, whose states and counters start
    at zero, are filled with zeros first.
  - In a module without threads, objects of at most 128 bytes (a list's cells, a tree's
    nodes, most structs and short strings) live in **pages** of 4 KiB, each of one size,
    so that objects allocated one after another lie together however memory was freed
    before. With one list a size, freed objects from all over the heap come back in the
    order they were freed, and a program that builds and drops lists gets slower as it
    runs, each new list being walked across more of memory: `lists` in `bench/` does the
    same work 20 times, and took 1.3 ms the first time and 7 ms the last (now 1.4 ms and
    2.0 ms; 79 ms to 36 ms in all). A size's list holds the freed objects of its
    *current* page only. An object freed in another page goes on that page's own list,
    and the page on a stack of pages with freed objects; allocation uses up the current
    page, its freed objects and then the part never used, before it takes the next page
    off the stack, or a new one. A page starts at a multiple of its size, so an object's
    page is its address with the low bits cleared, and the page's first words say which
    list a freed object goes on: freeing reads that, and does not ask which page it is
    in. Memory needed is what is live at the worst moment, counted a size at a time: a
    freed object of a size is used before a new page is made for that size
    (`tests/alloc_pages.rs`). What it costs: 4 KiB for each size a program uses, and
    one call of the allocator for each page of objects where there was none
    (`trees`, which allocates the most, is 3% slower).
    Where a constructor builds a struct or an enum, the size is known, and the pop is
    written out in place of the call: load the head of that size's list, and if there
    is one, make its link the new head. Only an empty list calls the allocator.
    A drop function likewise puts the object on its list itself, where it would call
    `ayu.free`.
    (Modules with threads always call it: it takes a lock.)
  - A value without fields (`Nil`, `None`, a struct with no fields) is a static object,
    one per constructor tag for the whole program, since such a value is only its tag.
    Building one allocates nothing, and counting ignores it.
  - The compiler inserts the counting. Every expression yields an owned reference.
    Reading a variable adds a reference. Functions own their parameters and drop them on
    return, with the variables, pattern bindings and `match` scrutinees they own.
    Assigning drops the old value. A field read borrows the object it reads from.
    Without threads, a reference is added where it is needed, in four instructions and
    two branches (the object is there; it is not static), not by a call: passing strings
    and arrays around adds references more than it does anything else, and the call was
    a good part of each (`routes` in `bench/` −7%, `words` −3%).
  - At zero, a drop function per type drops the fields, then frees the object. A field of
    the object's own type, such as a list's tail, is dropped in a loop, so dropping a long
    list does not grow the stack. Closures carry the table slot of a function that drops
    their captured values.
  - With threads, counts change atomically: a drop subtracts atomically, and only the
    thread that takes a count from 1 to 0 frees. A task has a cache of freed objects of its own, a
    list for each size, which it allocates from and frees to without a lock or an atomic
    instruction. Only whole batches go between a cache and the shared lists: a list that
    reaches a batch becomes the cache's spare batch, and the spare it replaces goes to the
    shared list; an empty list takes the spare, or a batch from the shared list. So what
    one task frees another can allocate, and the lock that guards the shared lists is
    taken once a batch, not every time (objects over 1024 bytes have one shared list, and
    take it every time). Popping an object off the cache, and pushing one on while
    its list is short of a batch, are functions of their own, which call another
    for anything else: in one function with the rest, every allocation and every
    free saved and restored the ten registers the rest needs, and a program that
    reads and writes JSON on a module with threads ran 20% slower than on one
    without (100 MB/s read, now 125). A batch is 32 objects at first, and doubles each time the task
    passes one to or takes one from the shared lists, up to 64 KB of objects of the size:
    a task that frees and allocates many objects keeps more of them, so the nodes of its
    trees are not spread among other threads' in the same lines of the CPU's cache, and
    one that does little holds little (binary-trees of the Benchmarks Game, 4 threads:
    34 s to 10.4 s). New memory comes to a task in chunks of its own, which it cuts its
    objects from, 2 KB at first and twice the last one up to 64 KB, for the same reason.
    A task that ends gives what it kept because it was busy (its grown batches, the rest of
    a chunk after its first) back to the shared lists, so a cache no task uses holds little. A thread that finds it held sleeps
    (`memory.atomic.wait32`) until it is freed, since a host may have stopped the thread
    that holds it; it is held only inside the allocator, which never blocks, so the
    deterministic scheduler never switches threads while it is held. A task that ends
    leaves its cache, with what is in it, to a task that starts later, on a list that
    both change with a compare-and-exchange: starting and ending a task takes no lock (one stopped by a
    trap of the machine does not, as it does not free what it held either). The thread that is
    not a task (it runs `main`) takes a cache the first time it allocates or frees, and
    keeps it. Ownership moves with
    `spawn` arguments and `send`; `recv` returns an owned value; `join` adds a reference,
    because the task keeps its result.
  - A task starts with three references: the `spawn` expression's value, the school's
    list, and the thread running it, which drops its reference when the task ends. A
    school drops its reference when it removes a finished task or ends. The last
    reference drops the result of a finished task (one `ayu.drop[Task]` serves every task
    type, finding the result's type from the task's spawn case) and frees the task. A
    channel's last reference drops the values still buffered in it.
  - **Last uses are moves** (`src/perceus.rs`, the first Perceus optimization). A
    backward liveness pass over each function finds the reads after which a variable is
    never read again, on any path. Such a read takes the variable's reference instead of
    adding one and leaves the variable empty, so the drop at the function's exit does
    nothing for it. Loops are analysed to a fixpoint; a failed pattern or guard falls
    through to the next arm; `return` and `ensures` see what is live at the exit. Field
    reads and `len()` borrow, so they never move, with one exception: the read of a
    reference-counted field at the variable's last use takes the variable's reference
    and releases the object there, so the field is not shared with an object that is
    about to go. In `SortedMap { tree: sorted_insert(self.tree, key, value), size: size }` the
    tree of a map that is not shared reaches `sorted_insert` unshared, and is updated in
    place. Channel, task, `select` and assertion
    expressions are left as they are for now. In the examples this removes about half of
    the reference increments in the code.
  - **Fields move out of a variable that does not read them again.** The liveness pass
    tracks a variable read only through its fields by those fields (`s.text`, and
    `s.a.b` as a path), apart from reads of it whole. A read of a reference-counted
    field (`s.f`, `s.a.b`) of a variable that owns its value moves the field out when,
    after it, the variable is not read whole and that field is not read again, nor a
    field inside it (other fields may be: `var text = so_far.text`, then
    `so_far.params` and `so_far.count`). The check is made at run time: if every object
    on the way (`s`, `s.a`) has a count of 1, the field's reference goes to the reader
    and its slot is cleared, so dropping the object later does not drop it, and nothing
    is counted; otherwise the field gets a reference of its own, as any read gives it,
    and the object is left as it is. A count of 1 held by this thread cannot change
    under it, so the check is the same with threads. The field is then the only
    reference to a value that was not shared, and updates on it happen in place: a
    function that reads `var text = so_far.text` out of the struct it is given, adds to
    the text and gives back a struct with it, called once for each of n parts, takes
    time in proportion to n instead of n², as does `acc = Acc { text: acc.text.concat(part), n: acc.n + 1 }` in a loop
    (a `String`, `Bytes` and an `Array` all grow in place). For the object to be owned, a parameter whose field goes to `set`, `push`
    or `pop`, or into a variable that is assigned again or given to one of them
    (`var items = a.items`, then `Acc { items: items.push(x), ... }`), is not borrowed
    (see below; `tests/updated_field.rs`).
    The same holds for a part a pattern takes out: in `match held { Some(a) => a.push(x),
    ... }`, and in `let Bag { items, n } = bag` followed by `items.push(x)`, the
    parameter matched on is owned, so the `match` takes it apart and the part is the only
    reference when nothing else holds the whole (a loop of such calls on an array of n
    elements takes time in proportion to n, not n²). So is one whose part goes to a
    function that changes that parameter in place.
  - **Reuse in place** (FBIP, the second Perceus optimization). A `match` arm whose
    pattern takes a constructor apart and whose body builds a constructor value with as
    many fields (the same object size) gets a reuse local. After the pattern and guard
    match, if the scrutinee's count is 1, its fields are dropped (the bindings hold
    their own references) and its memory goes to the reuse local instead of being freed;
    the first such constructor in the arm takes it instead of allocating. Memory the arm
    did not use is freed at the end of the arm (or at the function's exit, after a
    `return`). Because last uses are moves, a list passed along by its last use reaches
    the `match` uniquely owned, so `fn inc(xs) = match xs { Cons(h, t) => Cons(h + 1,
    inc(t)), Nil => Nil }` and `reverse` rewrite a unique list in place; a shared one is
    copied as before. The cell may change element type (`List[Int]` to `List[String]`).
    A struct pattern reuses too, for a struct of as many fields (`match p { Point { x, y }
    => Point { x: x + 1, y: y } }`); what counts is the size of the object, a
    constructor's being its tag and its fields, so a struct taken apart may become a
    constructor's value of that size, and the other way.
    Without a `match`, a struct built after the last read of a variable of its type
    takes that variable's memory the same way: where the variable owns its value and
    only statements of the body before the one the struct is built in read or write
    it, the struct is built over the object if nothing else holds it, what is left in
    its fields let go first. `Map.insert` reads `self`'s arrays out (`take`), then
    builds the new map over `self`: `bench/`'s `maps` takes 5% less time, and `words`
    3% (`tests/struct_shell.rs`). (A last read of a field that is an object takes the
    variable whole and lets it go there, so there is then nothing left to reuse.)
  - **Leaving in the middle of an expression.** In `Pair(f()?, g()?)` or `x + g()?`,
    `g()?` may return when the first operand is already made. So where a later operand
    of a constructor, a literal, a call or an operator holds a `?`, a `return`, a
    `break` or a `continue`, the operands up to it are kept in variables of the
    compiler's own, in the order written, and the function drops them on its way out as
    it does any other variable. An expression that cannot leave is compiled as before.
  - **Drop specialization.** An arm that takes the owned scrutinee apart (with no guard)
    releases it at once, specialized to the pattern. If its count is 1, the variables
    bound to its fields take over the object's references, the other fields are dropped,
    and the memory is freed or kept for reuse. Otherwise the bound variables get
    references of their own and the object's count goes down by one. So no reference is
    added to a field only to be dropped again when the cell goes, and the cell goes as
    soon as the arm starts rather than at the function's exit. A struct pattern on an
    owned struct is released the same way.
  - **A `String` is added to where it is.** `a + b` copies `b` in after `a`, in `a`'s
    memory, when nothing else holds `a` (its count is 1, which a string literal's never
    is) and that memory has room; `a` is then the result, and nobody can see that it
    changed. Otherwise the result is a new string, and one that takes the place of such
    an `a` of 32 bytes or more is given half as much room again as it needs. So `s = s +
    part` in a loop takes time in proportion to what it builds: each byte is copied a
    constant number of times, where every turn would copy all of `s`. What it costs is
    memory: a string made by adding to one may hold up to half as much again as its
    text, until it is freed. A string held anywhere else (another variable, a field, a
    list, a closure, a task) is never changed: adding to it makes a new one, as before.
    In `s = s + "w${n},"` (or `s = s + a + (b + c)`), each part of what is added goes
    after `s` in turn, in the order written, so the parts are not first put together in
    a string of their own. An `Int` written out (`${n}`, `n.to_string()`) is a part
    like the others, and its digits are written straight after `s` when `s` has the
    room, with no string made for them; when it has not, or is held elsewhere (the
    literal `"w"` of `"w${n}"`), they go into one new string after its text, which
    is not made for the digits first either (`words` in `bench/` takes 6.7% less
    time, and `csvcheck` 6.1%: `tests/append_int.rs`). So is a literal of one to eight bytes (`","`,
    `"</li>"`): when `s` has eight bytes of room, they are written after it in one
    store, and its length grows by the literal's. The store's bytes past that length
    are beyond the text, where nothing reads them.
    A text shorter than 32 bytes is copied by the module's own code, 8 bytes at a
    time, in `+`, in `substring` and for each part `split` cuts (a part of a path, a
    field of CSV): `memory.copy` is a call into the engine, which costs more than so
    few bytes (`strings` in `bench/` takes 14.7% less time with it in `split`, `routes`
    7.2%: `tests/str_split.rs`).
  - **A `Result` or an `Option` is returned without its cell.** A function that returns
    one returns its tag and its fields (an `Err`'s provenance too, §5) as Wasm values,
    so `Ok(x)` at the end of a function allocates nothing, and what another such
    function returns is passed on as it is. A caller that takes the value apart at once
    (`f(x)?`, `match f(x) { Ok(v) => ..., Err(e) => ... }`, or a `let` whose value only
    such a `match` reads) tests the tag and gives the fields to the variables of the
    pattern, with the references they hold: the value is never in memory. Any other
    caller (one that keeps the value, passes it on, or matches with a guard or a pattern
    inside the pattern) puts what was returned in a cell, as the function would have,
    and a function that returns a value it was given takes its cell apart. Functions
    that something else calls return the cell: exported ones and tests, a closure, a
    function a `spawn` starts, one with an `ensures`. Under `ayu why`, all do. A
    channel's `send` and `recv` give their `Result` the same way: `ch.recv()?` and
    `match ch.recv() { ... }` allocate nothing for an `Ok`.
  - **A matched variable that only some arms read again** moves into the `match`. In the
    usual loop over a list, `match rest { Cons(x, tail) => { ...; rest = tail }, Nil =>
    going = false }`, the `Cons` arm assigns `rest` before anything reads it, but the
    `Nil` arm leaves it for the loop's next test, so the read is not a last use, and the
    scrutinee would be a second reference: never unique, never reused. Instead the
    variable moves, and each arm that still reads it (in its guard, its body, or after
    the `match`) gives it a reference back once its pattern matches. The other arms own
    the value alone, so they take it apart without counting and reuse its memory:
    `map`, `filter` and `reverse` on a list that is not shared change it in place (the
    list benchmark: 146 ms to 105 ms).
  - **Borrowed parameters.** A parameter that is only inspected is passed without a
    reference: the caller neither adds one nor gives one up, and the callee drops
    nothing. Inspecting means a `match` (unless an arm reuses the memory, or changes in
    place a part its pattern binds: both need ownership), a field read (unless the field goes straight to a function that owns
    it, as `self.tree` above, or to `set`, `push` or `pop`, or into a variable that is
    assigned again or given to one of those: then the object is owned, so that the
    field can move out of it),
    `len()`, a comparison of strings (`compare`, `<`, `==`, `!=`), a read of a byte of
    one (as the prelude's hash of a string does: so hashing a key of a `Map` and looking for it count nothing), or
    passing it, or a field of it, on to another borrowed parameter (a field goes in a new
    variable that is borrowed too);
    the variables a pattern binds in a borrowed value are borrowed too, under the same
    rule, and so is a variable that is only ever assigned borrowed values: a borrowed
    parameter or variable, a field of one, or an element of such an array (`var rest =
    xs`, then `rest = tail` in a loop; `var t = self.tree`, then `t = l` down a tree;
    `let node = tree.at(at)`, then `node.fixed.get(part)`). `std/http` finds a route that
    way, counting no node, map or part of the path: `routes` in `bench/` took 9.4 ms for
    10.6 ms, and `words` 4.2 for 4.4 (`tests/borrowed_elements.rs`). The way from a
    borrowed variable may take any number of fields and elements (`tree.at(at).ends`,
    `t.rows.at(i).cells.at(2)`): its handler reads the routes that end at a node so,
    and `routes` took 7.3 ms for 7.6 (`tests/borrowed_paths.rs`). Whatever is borrowed is a
    parameter's value or a part of one, which the caller keeps alive until the function
    returns. So the loops of `len`, `fold`, `get` and `find` on a list and of `SortedMap.get`
    count nothing. The largest consistent set is found by starting from every candidate and
    dropping those with other reads, across all functions, until nothing changes.
    Parameters of exported functions, tests, closures and spawned functions stay owned,
    as their callers pass references. An argument for a borrowed parameter is a
    variable, which keeps the value alive during the call; any other argument is first
    stored in a new one (before the `match` when the call is what a `match` is on, so
    that it still takes an `Option` or a `Result` without a cell: `match
    node.fixed.get(part)`, `tests/match_on_lent_call.rs`), and a variable read there for the last time is dropped after
    the call: always when it is the last argument, and whatever the other arguments are
    when the call returns a value with a reference count, which may be a part of what
    was lent (`held.unwrap_or(default)` gives what `held` had: it is then the only
    reference, and `push` on it is in place), or when the argument was a field
    (`count(b.items, x)`: the field can then move out of `b` and be changed in place,
    as `var items = b.items` then `items.push(x)` does). Otherwise a variable lent
    before another argument stays until it is assigned again or the function returns. With these two, `length`, `sum` and `contains` on a list, and `size` on a
    tree, change no reference count at all; a benchmark of list and tree functions runs
    in less than half the time (0.61 s to 0.28 s).
  - **Closure calls.** A closure's body borrows the closure: it reads the captured
    values from it and does not drop it. The variables it reads them into are
    borrowed too, under the rule for borrowed variables above, so a call that only
    looks at what was captured counts none of it (`std/http`'s handler captures the
    route tree and five values more; `routes` in `bench/` took 7.5 ms for 7.9, and
    `topk` 17.5 for 18.1: `tests/closure_captures_borrowed.rs`). A call through a variable (`f(x)`, in a loop
    of `map`) adds no reference, as the variable holds the closure until the call
    returns: its reads in the arguments are then not moves (`f(f(x))`), and if an
    argument assigns it, the call takes a reference of its own. A closure that is not
    in a variable (`make_adder(7)(1)`, a field) is dropped after the call.
  - **Reads of a field of a variable.** A read that needs an array or a string only
    for a moment (its length, an element, a byte) takes no reference when it is a
    variable, and none when it is a field of one (`m.keys.at(i)`, `s.title.len()`,
    `a.b.c.at(i)`): what the variable holds keeps the field alive. If an element's
    index gives the variable away or assigns it, the read takes a reference as before.
    A lookup in a `Map` reads three such arrays for each slot it tries.
  - **Strings that are compared.** `==` and `!=` on strings, and a string pattern in a
    `match`, only read: a side that is a variable, a field of one, an element of such
    an array (`keys.at(i) == key`) or a literal takes no reference, unless the other
    side gives its variable away or assigns it. A string made for the comparison is
    dropped after it. A comparison with a literal (a string pattern, `s == "GET"`)
    is made in place, without a call: the length first, where most arms of a `match`
    on names end, then the bytes, which for a literal of up to eight are one or two
    loads compared with constants. A `match` on a string whose first arms are
    literals with no guard (32 or more) does not try them in turn: it finds the arm
    by the string's length, then among the literals of that length by their first
    bytes, halving each time, and jumps to it, so it costs by the logarithm of the
    number of arms (6 million lookups among 60 names take 36 ms and among 1,000 take
    54). With fewer arms they are tried in turn, which is then as fast or faster:
    the branches of the arms not taken are predicted, where a jump to an arm that
    changes each time is not. A `match` on an `Int` or a `Char` does the same: where the literals lie
    close together (the days of a week, the letters) the value is the index of a
    jump table, and where they do not the arm is found by halving (6 million
    lookups among 1,000 numbers take 53 ms and 65, where trying each took 2,000 and
    4,700). The arm taken is the one trying them in the order written would take;
    the arms after the literals are tried in turn. A `match` on an `Int` or a
    `Char` whose arms are all constants (`'a' => 10`, with `_` or a name last, and
    four literals or more that lie close together) has no branch among its arms at
    all: the constants are a table in the module's data, and the value is read
    from it at the scrutinee less the smallest literal. A number between two
    literals that no arm names reads the last arm's constant, so the last arm must
    be a constant too where there is such a number. 12 million lookups of numbers
    drawn at random take 29 ms whether the arms are 4 or 32, where trying them in
    turn takes 85 ms and 120. A `match` on an enum with 32 arms or more that
    name a variant reads the tag once and jumps to the first arm written for that
    variant (or the first that names none), and goes on in turn from there, so the
    arms of the other variants are not tried: 6 million values of an enum of 200
    variants take 60 ms to match, where trying each arm took 540.
  - **Arguments that read the same variable.** Arguments run left to right, so in
    `a.set(i, a.at(i) + 1)` the first `a` is not its last use, and `set` would get a
    shared array and copy it. When a variable passed to a call is read by another of its
    arguments too, and no argument assigns it, the arguments that are not variables are
    first stored in new ones, in order, and the variables are read at the call: the
    variable's read there is its last use and moves. Reading a variable has no effect,
    so the program means the same.
  - **Arrays** (`Array[T]` and `Bytes`, §4). `set`, `push` and `pop` first check, inline, that the
    array has a count of 1 and room enough: then it is changed in place with no call.
    Otherwise they call `ayu.array_own`, and the elements are copied (`memory.copy`)
    into a new array, with the capacity doubled if it must grow. In a module without
    threads, a unique array that must grow is not copied when its object already has
    the room (a large object is taken from its list whole, however much larger it is
    than what was asked for), nor when it is larger than 1 KiB and the last object of
    the heap: the heap's end moves past the doubled capacity. So `xs = xs.push(x)` in a
    loop that builds a large array copies nothing while nothing is allocated after it,
    and needs about as much memory as the array, where copying at each doubling needed
    about twice that (`topk` in `bench/` −13%, `arrays` −13%). A smaller array is copied,
    as its size's list would never get back an object that grew out of it. A unique array is then freed without dropping its
    elements, which moved; a shared one keeps them, so each gets a reference more. In a
    module with threads, other threads may drop their references meanwhile: when the
    count reaches zero there, the copy holds every element, so each loses one reference
    without reaching zero, and the old array is freed. `len()` and `get` borrow a
    variable, as field reads do.
    **A loop that only pushes to an array keeps its length in a local.** `push` reads
    the length and writes the new one, and the next `push` waits for that write: in
    `while ... { a = a.push(x) }` that wait is most of each turn. Where `a = a.push(x)`,
    `a.len()` and `a.at(i)` are all a `while` says of `a` (and it has no `return`, and
    no `break` or `continue` in the middle of a `push`), the length is read once before
    the loop and written back once after it, about halving what a `push` costs. Nobody
    can see it: once a `push` has changed the array in place, nothing else holds it,
    since the loop gives nobody a reference, and a `push` that copies or grows writes
    the length first.
    **A loop that has room for its pushes makes sure of it once.** Where such a loop is
    `while i < end` (or `<=`; `end` a variable it leaves alone, a constant or an array's
    length), takes the step `i = i + 1` every round and no other, pushes to the array
    at most once a round, and has no loop or `continue` in it, it runs at most
    `end - i` rounds. It is written twice: where it begins, if `i >= 0` and the array
    has one reference and that much room left, the copy whose `push`es have nothing to
    check runs, and otherwise the loop as written. `array_map`, and every loop that
    fills an `Array.with_capacity(n)`, is one: `bench/`'s `arrays` takes about 10%
    less time, and `sieve` about 7% (`tests/reserved_push.rs`). A loop that pushes in
    every round (not in a branch) and that only its condition ends (no `break` or
    `return`) pushes exactly `end - i` times: where it begins, it makes room for them
    all at once (up to about a million elements; one that fails early asks no more
    than that), and the copy without checks runs. The room is the length it ends
    with, where growing as it filled would have held the old array and a new one
    twice the size: `xs = xs.push(i)` from `Array.new()` in `arrays` takes 12.7% less
    time (`tests/reserve_ahead.rs`).
    **A loop that only sets elements of an array makes the array its own once.** A
    `set` changes the array in place if nothing else holds it and copies it first
    otherwise, so each `set` reads the array's count. Where `a = a.set(i, x)`,
    `a = a.push(x)`, `a.len()` and `a.at(i)` are all a `while` or a `for` says of `a`,
    the count is read once, where the loop begins (the outermost such loop), and the
    copy made there if something else holds the array; the `set`s in the loop go
    without. Up to sixteen arrays are made a loop's own at once: n-body, of The
    Computer Language Benchmarks Game, sets six, the bodies' places and speeds, and
    with a call left in its loop Cranelift kept no `Float` in a register across it
    (`tests/owned_arrays.rs`). An array one variable alone holds stays so until the variable is read as
    a value, which such a loop does not do. A loop that then sets nothing has copied a
    shared array for nothing, which nobody can see. If the loop does not push to the
    array either, its length cannot change in it, so the length is read once there
    too, and the bounds checks of the loop's `at` and `set` compare with a local
    instead of loading the length each time.
  - **A counted loop checks its reads once.** In `for j in from..to`, a read `a.at(j)`
    or `a.at(k + j)` is in bounds in every round when `from >= 0`, `k >= 0` and
    `k + to <= a.len()`, provided the loop assigns neither `a` nor `k`. That is asked
    once, before the first round: the loop is in the module twice, without these
    checks for when it holds, and as it is written for when it does not, which then
    fails at the round and the read where it would have. Only a loop with no loop in
    it, so no body is written four times, and not in a build with trace points or
    for `ayu why`, which keep one copy. A dot product of 64 floats out of a larger
    array takes 22% less time (`tests/loop_bounds.rs`).
  - **A read within a known length has no check.** The range analysis (§4) follows
    the length of each array variable as an interval: `Array.filled(n, x)` and a
    literal say it, `set` keeps it, `push` and `pop` change it by one, a private
    function's parameter is as long as every call's argument, and a call is as long
    as what the function returns. A read or `set` whose index lies within it has no
    bounds check: `var w = Array.filled(64, 0)`, then `w.at(t - 15)` with `t` in 16 to
    63. SHA-256's message schedule in `std/hash` reads and sets its 64 words so, and
    `sha256` in `bench/` takes 4.4% less time (`tests/array_lengths.rs`).
  - **Where a function returns**, what its variables own is dropped: a check of each
    that may hold an object. A variable that `f(x)?` keeps a call's value in only for
    the `match` that takes it apart holds none, since the value goes to the arms
    without its cell, and neither does that `match`'s own; neither is checked, in the
    function or in a copy of it expanded into a caller. That was four or five checks
    on the way out for every `?`, `Ok` or not: `bench/`'s `results` takes 11% less
    time (`tests/unheld_locals.rs`).
  - Not yet: marking objects shared only when they cross threads (every count is atomic
    in a module with threads), objects of failed tasks (which leak), and dropping a
    variable right after its last use when that use is not a move.
- **Module layout.** A module exports its memory, its `pub` functions (`main`, and the
  tests under `ayu test`) and the globals the host reads (`ayu_fail`, `ayu_trace`, ...).
  Only a module with threads takes the wasi-threads conventions (§8.4):
  - memory is imported, `shared`, with a declared maximum, and still exported
  - `wasi_thread_start` is exported, and `wasi.thread-spawn` imported
  - each instance keeps its thread's state (its task, its deadline) in its own globals
- **Allocation** is the language's own allocator, described above: free lists by size
  class, a bump pointer, and per-task caches with threads. *(stage 2)* Sharing one
  allocator with C and Rust code linked in (§10.2).

### 9.1 Cost

What a function may cost is said by its `cost` clause (§7.1) and measured by `ayu test`,
never proved by the compiler: a signature says how work grows, and a change that makes
it grow faster fails a test, with the sizes and instruction counts that show it. Proving
bounds (amortized resource analysis, RAML) was planned here and decided against (§16):
the proof covers only what the analysis can bound, a clause it cannot show would be a
second way to write the same promise, and measuring by counting instructions never
flakes.

- *(later)* **`alloc`**, in the same style: a clause that `ayu test` checks by counting
  the objects a call allocates as its input grows, `alloc 0` among them (§16, "Functions
  checked not to allocate").
- *(next)* **Cost on recorded traffic.** `ayu replay --cost` runs recordings made in
  production (§12.8) against another build, counting instructions and allocations for
  each request. The counts are the same on any machine, so a CI job can say: "this
  change makes 95% of the recorded requests do 1.3 times the work; the most in
  `parse_query`." That needs no benchmark to write and has no noise, and it measures the
  real inputs, which a bound in a signature cannot see.

## 10. Interop

### 10.1 Imports and exports (stage 1)

```ayu later
extern "env" fn host_log(level: Int, msg: String)    // becomes a Wasm import
extern "greent" fn now_ns() -> Int

@export("add")
pub fn add(a: Int, b: Int) -> Int = a + b
```

Only *ABI-safe* types may cross the boundary:

- `Int`, `Float`, `Bool` and `Char` are passed as Wasm scalars.
- `String` and `Bytes` are passed as a `(ptr: i32, len: i32)` pair. A borrowed view
  is valid only for the duration of the call.
- `Ptr[T]` is a raw pointer into the shared memory. It is only usable inside `unsafe { }`.

This stage works with any host (greent's Rust code, wasmtime, a browser) and with any other
Wasm module that is linked at instantiation time.

**Implemented so far** (`extern fn`; `@export` and `String`, `Bytes` and `Ptr[T]` are next):

```ayu
extern "math" fn twice(n: Int) -> Int
  requires n >= 0
  ensures result == n * 2

pub fn four(n: Int) -> Int with Ffi
  requires n >= 0
  ensures result == n * 4
= twice(twice(n))                         // proved: from what `twice` ensures
```

- `extern "module" fn name(params) -> T` is the Wasm import `module.name`. It has no body,
  and it may have `requires` and `ensures` (the line after the header, as for any function).
- Its parameters are `Int`, `Float` and `Bool`, and so is its result, or it has none. It
  cannot be generic, and it needs `Ffi` (written or not), and nothing else: what the host's
  code does is the host's business, so calling it needs `Ffi`, and `ayu caps` lists the
  import (`math.twice  (Ffi: an extern function)`).
- **The contract is checked where the host's code meets Ayu's.** The verifier cannot read
  the host's code, so it does not prove an `extern` function's `ensures`: `ayu check
  --verify` reports it as checked at run time. Its `requires` are checked before the
  import is called, and its `ensures` after, as any function's are. Callers rely on the
  `ensures`, as on any function's, so the boundary is where a host that breaks its
  promise is caught, not somewhere downstream.
- A host provides the imports. `ayu run` provides none: calling one fails with `extern
  "math" fn twice: this host does not provide it`. A Rust host that embeds the runner
  gives them as `HostFn`s (`Runner::with_externs`).

### 10.2 Static linking with C and Rust (stage 2)

- The compiler can emit a **relocatable Wasm object file** (the `linking` and `reloc.*`
  custom sections). It is linked with `wasm-ld` against C or Rust objects built for
  `wasm32-wasip1-threads` and against wasi-libc. Rust's toolchain already ships `wasm-ld`
  and the threads-enabled wasi-libc.
- After linking there is one module with one memory, one `malloc` and one implementation of
  `wasi_thread_start`. The language runtime reuses wasi-libc's thread start code and
  thread-local storage instead of duplicating them.
- The calling convention is the C ABI for wasm32 (the "BasicCABI"). `extern "C" fn` declares
  a C or Rust function. `@export_c("name")` makes a function callable from C or Rust.
- `ayu bindgen` *(later)* generates a C header and a Rust `extern "C"` block from a
  module's exports.

### 10.3 Go

- Go's own `wasip1` port has its own scheduler and GC and does not support threads, so it
  cannot be linked into the same module. Go code can be used as a separate module (§10.1),
  or through the host.
- TinyGo can produce objects that link more easily. Whether that works is *to be evaluated*.

### 10.4 The web

`ayu build <program> --target web [-o dir]` writes a page: the module, the JavaScript
runtime `ayu.js`, and an `index.html` that runs `main` and shows what it prints. The module
is the same one the command line runs; `ayu.js` supplies its host imports.

- `run(source, { entry, args, print })` loads a module from a URL, a `Response` or its
  bytes and calls an exported function. Ints are BigInts.
- Its failures are thrown as `AyuFailure`, with the message the command-line runner
  prints. The message is read from the module's `ayu:sites` section, so the page needs
  nothing else.
- What a page can do is checked when it is built. It supplies `Stdio` (printing), `Log`
  (each line printed as JSON, from `info` up) and `Dom`. A program that uses another
  capability is rejected, with the capability named (`ayu caps` shows which functions use
  it), and so is a program with threads, rather than failing when the page loads.
- Pages are built without trace points for now.
- A page leaves out its functions' names (the module's `name` section), which only a
  browser's stack traces show: a failure's message comes from `ayu:sites`. `--debug`
  keeps them, and `ayu dev` builds its page that way.

**Web apps (`std/html`).** Pages are written in the style of Elm. An app is three things:

- a state;
- `update(state, msg) -> state`, which makes the next state from a message;
- `view(state) -> Html[Msg]`, which describes the page for a state.

```ayu
import "std/html"

enum Msg { Inc, Dec }

fn update(n: Int, msg: Msg) -> Int = match msg { Inc => n + 1, Dec => n - 1 }

fn view(n: Int) -> html.Html[Msg] =
  html.div([], [
    html.button([html.on_click(Dec)], [html.text("-")]),
    html.text("${n}"),
    html.button([html.on_click(Inc)], [html.text("+")]),
  ])

pub fn main() -> html.App[Int, Msg] with Dom = html.app(0, update, view)
```

- **`update` and `view` are pure, and their types say so.** `html.app` takes `fn(S, M) -> S`
  and `fn(S) -> Html[M]`, which have no capabilities, so an `update` that prints or
  fetches does not type-check. Only `std/html` has `Dom`, and `ayu caps` shows it. Pure
  functions are also what makes the logic easy to test: `ayu test` runs it without a
  browser (the command-line runner's `ayu:dom` draws nothing), and
  `html.dispatch(app, handler)` sends a handler's message as a click would.
- `Html[M]` is `Element(tag, attrs, children)` or `Text(s)`, with the attributes and the
  children each an `Array`. An `Attr[M]` is a property
  (`class`, `value`, ...), `On(event, msg)`, or an event whose message is made from what
  it says:
  - `OnInput(fn(String) -> M)`, from the input's value;
  - `OnCheck(fn(Bool) -> M)`, from whether a checkbox (or a radio button) is checked
    after its `change`;
  - `OnKey(key, msg)`, a key pressed in the element, named as the browser names it
    (`KeyboardEvent.key`: `"Enter"`, `"Escape"`, `"a"`). An element may have one for each
    key: `ayu.js` listens to `keydown` once, and a key without one sends nothing.
  - `OnFile(make)`, a file input's `change`: each file picked sends the message `make`
    gives of an `html.File { name, mime, bytes }`, in the order picked. `ayu.js` reads
    each file whole and hands its bytes over as they are (copied with `dom_take`, as a
    call's answer of `Bytes` is), with no text and no base64; `mime` is the type the
    browser says, `""` when it does not know one.

  There are helpers for common elements and attributes: `div`, `button`, `input`,
  `class`, `on_click`, `on_input`, `on_check(Toggled)`, `on_key("Enter", Add)` and so on.
  `ayu screens` checks and unchecks a checkbox and presses each key (`press Enter in
  input "What needs doing?"`). Markup has words for them, as it has `oninput=`:
  `oncheck=${Toggled}` is `on_check(Toggled)`, `onfile=${Picked}` is `on_file(Picked)`
  (`<input type="file" onfile=${Picked}>`), and `onkeydown=${html.key("Enter", Add)}`
  is `on_key("Enter", Add)`, the event's name as HTML has it and the key in the value.
  (`onchange` is not the checkbox's word: on a `<select>` it means the value chosen.)
- **Drawing.** `std/html` walks the page and calls `ayu:dom.open/attr/on/text/close`, then
  `commit`. `ayu.js` builds a description from those calls and updates the document to
  match it, changing only what differs. An element whose tag is the same is kept, so an
  input keeps its focus and caret; `value` and `checked` are set as properties.
- **Events.** Handlers are numbered in the order they are drawn. The page keeps the `App`
  that `main` returned. For an event it calls `ayu_dispatch(app, handler)`, which the
  compiler generates for `main`'s types. That finds the handler's message, calls `update`
  and then `view`, and draws the new page. The page then keeps the new `App`. An `input`
  event's value is read with `dom_value()`.
- **Updates in place.** The `App` is owned and passed along, never shared, so the state
  reaches `update` uniquely owned. A state that `update` rebuilds with the same shape
  reuses its memory (§9).
- `ayu.js` exports `start(source, element, { print, onFailure, onEmit })`. Without an
  element (`null`), it keeps only the description, so `app.dispatch(handler, value)` and
  `app.html()` can drive and inspect an app under Node.
- **Commands.** `update` stays pure, yet an app has more to do than draw: wait, ask the
  page's JavaScript, call its server. So `update` may return, with the next state, what
  is to happen, as values: `html.program(init, update, view)` takes an `update` that
  returns `(S, Array[html.Cmd[M]])`, and an `init` that is the first state with what to
  do once it is shown. `[]` is nothing to do, and `[a, b]` both, in that order. `std/html`
  carries them out after the page is drawn.
  - `html.after(ms, msg)` sends `msg` once `ms` milliseconds have passed (`setTimeout` in
    `ayu.js`, which hands the timer's number back as handler `-2`).
  - `html.to_js(value)` hands a value to the page's JavaScript, as JSON (below).
  - `html.call(endpoint, request, reply)` calls an endpoint of the page's own server, and
    sends `reply`'s message made of the answer (§10.6). An answer of `Bytes` comes as
    they are (`ayu.js` hands them back as handler `-7`, and the module copies them with
    `dom_take`).
  - `html.download(name, mime, bytes)` hands the browser a file the page made to save,
    named `name` (a CSV, a picture). The bytes go out as they are through `dom_give`, and
    `ayu.js` saves them by a link to a `Blob`, clicked; under Node, `start`'s
    `onDownload(name, type, bytes)` gets them instead.

  `Cmd` is opaque (§13.1): only these functions make one, so what an app can ask for is
  what they offer, whatever code computed it. Commands derive `Eq` and `Show`, so a test
  of `update` checks them as values, with no page and no clock:

  ```ayu
  import "std/html"

  enum Msg derives Eq, Show { Save, Hide }

  fn update(toast: String, msg: Msg) -> (String, Array[html.Cmd[Msg]]) = match msg {
    Save => ("saved", [html.after(3000, Hide)])
    Hide => ("", [])
  }

  fn view(toast: String) -> html.Html[Msg] =
    html.div([], [html.button([html.on_click(Save)], [html.text("Save")]), html.text(toast)])

  pub fn main() -> html.App[String, Msg] with Dom = html.program(("", []), update, view)

  test "a save shows a note, and hides it later" {
    let (toast, cmds) = update("", Save)
    assert_eq(toast, "saved")
    assert_eq(cmds, [html.after(3000, Hide)])
  }
  ```

  `html.app(state, update, view)` is a program whose `update` returns no commands.
  What else an app does is added by its methods, each returning the app with it:
  `.subs(f)` (below) and `.js(from_js)` (below), as in
  `html.program(init, update, view).subs(subs)`. Ayu has no default arguments (§4), so a
  feature an app does not use is not written, and a new one adds a method, not a
  parameter to every app. Commands are a list and not one value (Elm's `Cmd.none` and `Cmd.batch`), so that
  "nothing" and "both" read as any list does; F#'s Elmish is a list underneath too.
- **Subscriptions.** A command happens once; some things an app hears for as long as it
  is in a state: a clock's tick, a key pressed wherever the focus is. The app's method
  `.subs(subs)`, with `subs: fn(S) -> Array[html.Sub[M]]`, says for each state what the
  app listens to, as `view` says what it shows. After each update `std/html` compares what the
  new state says with what it listens to: what is new starts, and what is no longer said
  stops, so a timer never outlives the state that asked for it and is never started twice.
  An app without `.subs` listens to nothing. (`.keep_on_reload()` is the third method:
  §10.6, "`ayu dev`".)
  - `html.every(ms, msg)` sends `msg` every `ms` milliseconds (`setInterval` in `ayu.js`).
  - `html.page_key(key, msg)` sends `msg` when `key` is pressed anywhere on the page
    (one `keydown` listener on the document; `key` as the browser names it, `"Escape"`).
  - `html.window_size(resized)` sends `resized(width, height)`, the window's size in CSS
    pixels: once when it starts, so a state can lay out for the window it is in, and after
    each change (`resize` on the window). `resized` is often a constructor,
    `html.window_size(Resized)`. Having a function, it compares and shows by the message it
    makes of a size.
  - `html.events(endpoint, req, got)` sends `got(ev)` for each event the page's own server
    sends (server-sent events, an `EventSource` in `ayu.js`; §10.6, "Events from the
    server"). It compares and shows by its address.

  Two that hear the same thing (`every(1000, A)` and `every(1000, B)`) are one, the first
  said; what it sends is that of the latest state. `ayu.js` hands what fired back as
  handler `-3`. `Sub` is opaque and derives `Eq` and `Show`, as `Cmd` does, so a test checks
  `subs` as a value, and `ayu screens` follows them as it follows handlers: "wait 1000 ms",
  "press Escape on the page", and for the window's size a wide window and a phone's, "make
  the window 1280×800" and "make the window 390×844". *(later)* Events from the server,
  which it does not know before the server sends them.

  ```ayu
  import "std/html"

  struct Watch derives Eq, Show {
    running: Bool
    seconds: Int
  }

  enum Msg derives Eq, Show { Toggle, Tick }

  fn update(w: Watch, msg: Msg) -> (Watch, Array[html.Cmd[Msg]]) = match msg {
    Toggle => (Watch { running: !w.running, seconds: w.seconds }, [])
    Tick => (Watch { running: w.running, seconds: w.seconds + 1 }, [])
  }

  fn view(w: Watch) -> html.Html[Msg] =
    html.button([html.on_click(Toggle)], [html.text("${w.seconds} s")])

  fn subs(w: Watch) -> Array[html.Sub[Msg]] =
    if w.running { [html.every(1000, Tick), html.page_key("Escape", Toggle)] } else { [] }

  pub fn main() -> html.App[Watch, Msg] with Dom =
    html.program((Watch { running: false, seconds: 0 }, []), update, view).subs(subs)

  test "a stopped watch listens to nothing" {
    assert_eq(subs(Watch { running: false, seconds: 5 }), [])
  }
  ```

  Elm's subscriptions are the model: a function of the state, not a call to start and
  one to stop, which a program can forget.
- **An app and the page's JavaScript.** Some of a page is not the app's: an editor, a
  worker, a library. The app's method `.js(from_js)` makes it work with it, in both directions, each in a type of the program's own, which
  `derives Json` (§13.6):
  - What the JavaScript is to do: the command `html.to_js(value)`. `std/html` hands
    the value to the page as JSON after the page is drawn (the builtin `dom_emit`), and
    `start`'s `onEmit(message, app)` gets it parsed, once the event is handled or the app
    has started, so it may answer at once.
  - What the JavaScript has to say, an `In`: `app.send(message)` sends it as JSON (read
    as an input's value is, handler `-1`, whatever its length), and `from_js: fn(In) ->
    M` makes the message. Nothing else reaches the app from outside, so `In` lists all
    that can, whatever the page shows. What does not read as an `In` (a constructor
    misspelled, a field of the wrong type) is refused: the app goes on as it was, and
    `send` throws with what `std/json` found wrong.

  `update` keeps no capabilities: it says what is to happen, and `std/html` does it after
  drawing the page. An app without `.js` hears nothing (`send` throws). `ayu
  screens` takes either; for a program it starts from `init`'s state and leaves aside
  the commands and what might be sent. *(later)* `ayu build` writing the two types for
  the JavaScript (a `.d.ts`).

  ```ayu
  import "std/html"
  import "std/json"

  enum Msg { Run, Finished(String) }

  // What the page's JavaScript is asked to do, and what it says back.
  enum ToPage derives Json { Work(how: String) }
  enum FromPage derives Json { Done(result: String) }

  fn update(running: Bool, msg: Msg) -> (Bool, Array[html.Cmd[Msg]]) = match msg {
    Run => (true, [html.to_js(Work(how: "fast"))])
    Finished(_) => (false, [])
  }

  fn view(running: Bool) -> html.Html[Msg] =
    html.button([html.on_click(Run)], [html.text(if running { "running" } else { "Run" })])

  fn from_js(sent: FromPage) -> Msg = match sent {
    Done(result) => Finished(result)
  }

  pub fn main() -> html.App[Bool, Msg] with Dom =
    html.program((false, []), update, view).js(from_js)
  ```

  ```js
  const app = await start("app.wasm", element, {
    onEmit: (message, app) =>
      message.type === "Work" &&
      work(message.value.how).then((result) => app.send({ type: "Done", value: { result } })),
  });
  ```
- **The pages an app reaches** (a prototype). `html.screens(init, update, view, texts,
  depth)` uses every handler on each page, from the start, up to `depth` steps (an
  `oninput` once for each of `texts`), without a browser, and returns each page it
  reaches once, as HTML, with the shortest way to it: `type "milk" into input "What needs
  doing?", click button "add"`. An element is named as a person would name it: its
  `aria-label`, its text, or its `placeholder`. Pages are told apart by their HTML.
  `ayu screens examples/todo --text milk --depth 4` does it for an app whose `main` is
  `html.app(state, update, view)` (or `html.program`, with its methods, above:
  `html.screens_cmds`) and
  writes them out: `examples/todo-screens/index.html`
  draws every page with the steps to it, and `screens.txt` has a page in two lines (`screen
  3: type "milk" into input "What needs doing?", click button "add"`, then its HTML), so
  that `git diff` of it after a change shows which pages changed. Without `--text`, inputs
  get `""` and `"text"`; without `--depth`, 3 steps.
- **Keyed children.** A child with a key (`html.Key(k)` among its attributes, which
  `$for ... key k` adds) is matched with the old child of the same key wherever it was, and
  its node is moved rather than redrawn, so an input in a reordered list keeps what was
  typed in it. A child without a key is matched by its place, as before.
- Not yet: other events' data (the pointer, a file chosen), and threads, which need
  `SharedArrayBuffer` and cross-origin isolation. Tracing to the browser's performance
  timeline is also not done yet.

**Markup (a prototype, experimental).** A view can be written in the shape of HTML, as
an expression. Ayu goes inside with `$`, as `${...}` does in a string: a value is `${...}`,
and Ayu's own `if`, `for` and `match` are `$if`, `$for` and `$match`, whose bodies are
markup. It is the experimental feature `markup` (§13.9): a package that writes it turns it
on in its `ayu.toml`, or a file turns it on for itself with `@experimental(markup)` at its
top, before its imports; without either the first element is an error, `'markup' is
experimental; add it to [experimental] features in ayu.toml, or write
`@experimental(markup)` at the top of this file`. A program given as text (the
playground) uses the line.

```toml
[experimental]
features = ["markup"]
```

```ayu run experimental=markup
import "std/html"

struct Item {
  id: Int
  text: String
  done: Bool
}

enum Msg { Toggle(Int) }

fn view(items: Array[Item]) -> html.Html[Msg] =
  <ul class="todo">
    $for t in items key t.id {
      <li class=${if t.done { Some("done") } else { None }}>
        <button type="button" onclick=${Toggle(t.id)}>${t.text}</button>
      </li>
    }
    $if items.is_empty() {
      <li>Nothing to do. Write fn() { } to start, $0 a month.</li>
    }
  </ul>

pub fn main() with Stdio {
  print(html.render(view([Item { id: 1, text: "milk", done: true }])))
  print(html.render(view([])))
}
```

```output
<ul class="todo"><li class="done"><button type="button">milk</button></li></ul>
<ul class="todo"><li>Nothing to do. Write fn() { } to start, $0 a month.</li></ul>
```

- **Where it starts.** A `<` followed by a letter where an expression starts (after `=`,
  `(`, `[`, `,`, `=>`, `{`, `return`, an operator, or at the start of a line) is a tag;
  after a value (`a < b`, `a <b`) it is less-than. The lexer decides it alone.
- **Strict going in.** Every element is closed, and an element without content is
  written `<input ... />`. A closing tag names the element it closes, and a wrong one is
  an error (`expected </li>, found </ul>`). Tag and attribute names are HTML's, in
  lowercase: `<Card>` and `className` are errors that say what to write.
- **Text** is text: `{`, `}` and a `$` before anything but `{`, `if`, `for` or `match`
  are written as they are. `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&nbsp;` and `&#digits;`
  are the references; `<` in text is written `&lt;`. Whitespace with a line break at
  either end of a run of text is dropped, so indenting markup changes nothing; in `<pre>`
  and `<textarea>` text is kept as written.
- **Values.** In content, `${...}` takes a `String` (escaped), an `Int`, an `Html[M]` or
  an `Array[Html[M]]`, through `std/html`'s trait `Nodes`. An attribute is `"text"` (an
  Ayu string, with `${...}`) or `${...}`: a `String` or an `Int`; a `Bool`, present when
  `true`; an `Option[String]`, absent when `None`. `onclick=${msg}` and other `on...`
  attributes take a message, `oninput=${f}` a function from the input's text, `oncheck=${f}`
  one from whether a checkbox is checked, `onfile=${f}` one from each file picked (an
  `html.File`), and `onkeydown=${html.key(key, msg)}` a key and
  its message (an element may have one for each key).
- **Bodies.** An empty body `{}` draws nothing, so an `$if` without `else` and
  `None => {}` need no empty value. A `$match` arm is an element or a body.
- **What it is.** The parser reads markup into calls of `std/html`: `<p class="x">${v}</p>`
  is `html.element("p", [Some(html.Prop("class", "x"))], [html.nodes(v)])`, so the file
  must `import "std/html"`, and the type checker and the code generator see ordinary
  calls. An error is still about the markup: a value a `${...}` cannot hold is reported
  at the value (`markup cannot show a value of type S: ...`), not as a call of
  `html.nodes`, and so is a message of another type in `onclick=${...}` (`a message of
  type Other in markup whose messages are Msg`), not at the element. `html.render(h)` writes a page as HTML text, with `<!DOCTYPE html>`
  before an `<html>`. `examples/todo` draws its page in markup.
- **`ayu fmt`** lays out markup as it does code: an element keeps its line breaks as
  written, and each of its lines is indented by how deep it is, two spaces a level (inside
  an element, a body of `$if`, `$for` or `$match`, a `${...}`, or an attribute list over
  lines); a line that starts with a closer (`</p>`, `}`, `/>`) is one level less. Where
  spaces are content it keeps them: inside `<pre>` and `<textarea>`, and the lines of a
  text after its first. It does not break or join lines.
- **Accessibility.** What a person cannot do with markup is a compile error where it is
  written, with nothing to silence it. A pressing event (`onclick`, `ondblclick`,
  `onkeydown`, `onkeyup`, `onkeypress`) is only on an element a keyboard reaches and a
  screen reader names (`a`, `button`, `input`, `select`, `textarea`, `summary`,
  `option`): `<li onclick=${...}>` is `onclick on <li> needs a mouse: ...; put the event
  on a <button> (or an <a href>, an <input>) inside it`. An `<img>` has `alt`, which says
  what it shows, or `alt=""` for one that only decorates. *(later)* A name for every
  input, content rules (a `div` in a `p`), and the rest of §10.8's list.
- **Markup without events.** Markup whose message type nothing decides (it has no event,
  and is not where an `Html[M]` is expected) is an `Html[()]`, so `let p = <p>hi</p>` needs
  no annotation. *(later)* An `Html` that can have no messages, so that an event on a
  static page is a type error: `Never` cannot be written yet.
- **Keys.** `$for t in xs key t.id { ... }` keys each element of the body by `t.id`, a
  `String` or an `Int` (`html.keyed`): the first as `7`, the next ones as `7#1`, `7#2`.
  `ayu.js` matches a list's children by key when the page changes (above). A key of
  another type is an error at the key.
- Not yet: static parts are not kept apart from holes (each `view` builds the whole tree).

### 10.5 Component model *(later)*

Generating WIT bindings is a natural fit for AI-friendly interop, but components do not
support threads yet. This is revisited once shared-everything-threads lands in the
component model. Plugins written in Ayu (§10.7) do not wait for it: they are core
modules whose boundary already follows the component model's canonical ABI, and
components are the later step for plugins in other languages.

### 10.6 Full-stack apps

An app's server is written in Ayu, and what calls it shares the types of what goes between
them. Stage 1 below is implemented (`std/json`, `std/http`, `Endpoint` and
`ayu endpoints`, §13.6; `examples/api`). Of stage 2, the page calls the server
(`html.call`); building and running both from one project is planned, and this section
fixes its direction.

**The goal** is what makes this pleasant elsewhere (Hono's RPC client, tRPC): change the
shape of an API, and both sides stop compiling until they agree.

It comes in two stages. The first is useful alone, and everything in it is used by the
second.

| Stage | The server | What calls it | Needs of the language |
| --- | --- | --- | --- |
| 1 | Ayu | any language: the API is written out for its tools | nothing new |
| 2 | Ayu | a page written in Ayu, which imports the API's package | a type with private insides, a constructor as a function |

**An endpoint is a typed value in a package**, in both stages.

```ayu
// api/api.ayu
import "std/http"
import "std/json"

pub struct Todo derives Eq, Json { id: Int, text: String, done: Bool }

pub struct NewTodo derives Json { text: String }   // *(later)* where text.trim().len() > 0

pub fn list_todos() -> http.Endpoint[(), List[Todo]] = http.get("/todos")
pub fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos")
```

`Endpoint[Req, Res]` is opaque (§13.1): only `http.get` and the like make one, so a
status its methods refuse, or a path `ayu endpoints` cannot read, cannot be written by
hand. It holds a method and a path; its type parameters are what is sent and
what comes back. `Req` says where what is sent is read from (`http.Path[T]`,
`http.Query[T]`, `http.Body[T]`, or a tuple of them; §13.6), and `Res` must implement
`Json`. There are no top-level values, so an endpoint is a function without parameters.

**An endpoint that answers `Bytes`** (a file, a picture, a format that is not JSON) sends
them as they are, with `Content-Type: application/octet-stream`, and a page's
`html.call` hands them to the app as they are: no JSON, no base64. The type decides it:
`ToJson` and `FromJson` have `raw` and `from_raw`, which are `None` for every type but
`Bytes`. Inside JSON (a field of a struct), `Bytes` is a string of its base64, as
OpenAPI's `format: byte` says, and a page reads that too when another server sends it so.

```ayu
import "std/http"

pub fn report() -> http.Endpoint[(), Bytes] = http.get("/report.csv")
```

**The server** gives each endpoint a handler of its types, and `http.serve` (§13.6) runs
them: one task per request, and a failure in a handler becomes a 500 response.

```ayu fragment
// main.ayu
fn add(new: api.NewTodo) -> Result[api.Todo, http.Error] with Fs { ... }

fn app(req: http.Request) -> http.Response with Fs =
  http.router(req).handle(api.list_todos(), list).handle(api.add_todo(), add).response()

pub fn main() with Net, Fs, Spawn, Stdio {
  match http.serve(8080, app) { ... }
}
```

The request goes from one `handle` to the next until one answers it. So the capabilities
of `app` are those of its handlers and no more, with no table of functions to hold
them.

#### Stage 1: the server in Ayu, the API written out

What calls the server is written in whatever its authors write: TypeScript with React, a
mobile app in Swift, another service. Ayu does not generate their code. It writes the API
out as data, and the tools they already use make typed clients from that.

- **One command lists the endpoints and their types**, as JSON (`ayu endpoints`): each endpoint's method
  and path, and the shape of its `Req` as it is read and of its `Res` as it is written
  (`FromJson`, `ToJson`) (the names `@json` gives, which fields may be missing, an enum's `"type"`).
- **OpenAPI is made from that list by a tool outside the compiler**, not by `ayu`
  itself: the standard has versions to follow, and that is not the language's work. The
  list holds what such a tool needs and no more.
- A `where` on a type is checked by the server when it reads a request (§7.1, also
  planned). In the list it is text: a tool may turn the simple ones into the limits
  OpenAPI has (`minLength`, `minimum`).
- An `Int` beyond 2^53 is written as it is (§13.6). The list says which fields are
  `Int`, so that a client in JavaScript can choose how to read them.

What it is built from, in order:

1. **`std/json` and `derives Json`** *(done, §13.6)*. `ToJson` and `FromJson` (`Json`
   derives both) turn a value into JSON and back. Reading reports where it failed (`todos[2].done: expected a Bool, found
   "yes"`), never a bare parse error. `derives Json` writes the impl from the fields, as
   `derives Eq` does, and `@json` on the type says what the other side expects: its
   names for the fields (`@json(names: "camelCase")`), and whether a key it does not
   know is an error (`@json(strict)`). A body travels as `Bytes` (`json.read_bytes`,
   `json.write_bytes`).
2. **`std/http`, the server** *(done, §13.6)*. Reading a request and writing a response (what
   `examples/http.ayu` does by hand), routing by method and path, and `http.serve`
   (§8.2); a handler's failure is a 500, and a body is `Bytes`. One thing it waits for
   in the language, and what it does until then:

   | Not yet | Until then |
   | --- | --- |
   | a router built on a struct's capability variable (§5, done in the language), so that each handler has its own | every handler has the same capabilities, which the package fixes |

3. **`Endpoint[Req, Res]`** and `handle` *(done, §13.6)*, which reads the request
   as `Req`, calls the handler and writes its `Res`: a thin layer over 1 and 2
   (`examples/api`).
4. **The list of endpoints** *(done, §13.6)*: `ayu endpoints`.

#### Stage 2: the page in Ayu too

The page imports the package of the API, as the server does: the types are the same
ones, with nothing written out between. This is for an app whose page is mostly state and
logic (§10.4). A page that is mostly markup, or that is built on what exists for
JavaScript, is better served by stage 1.

**The page** calls the same endpoint. `update` stays pure: it returns the next state and
a *command* (§10.4), a value that describes a call. `ayu.js` makes the call with `fetch`
and sends the result back as a message. So the page's code never has `Net`: the rule
"`Net`, `Fs` and `Spawn` are the server's, `Dom` is the page's" holds as it does today.

**No capability of its own.** A page that calls its server is `with Dom`, as any page
is:

```ayu later
pub fn main() -> html.App[Model, Msg] with Dom = html.program(init, update, view)
```

A capability (a `Fetch`, once planned here) would say little. `update` and the
packages it uses stay pure, and a pure function may return a command, so the capability
would sit on `main` alone, say only that something is called, and constrain no
dependency. What bounds a page is what a command can be (below), and what `ayu caps`
lists is better than a capability's name: the endpoints themselves.

- `std/html` performs the command with the builtin `dom_emit`, as it does a timer, so no
  host import is added and only a page (`with Dom`) can reach it. `ayu.js` calls `fetch`
  (the `fetch` option of `start`, for a test) and hands the answer back as handler `-2`:
  the call's number, its status and its body. A number is never used again, and is
  forgotten once answered. The answer enters the program as the event's value does
  (`dom_value`), so that is the one place a recording of a page has to keep. An answer
  of `Bytes` (`application/octet-stream`) is handed back as handler `-7` instead, with
  how many bytes there are, and `dom_take(n)` copies them in: a recording keeps those
  too.
- What `Req` holds is written into the request by the trait `http.Asked`, the
  counterpart of `Sent`: `http.Path[T]` fills the path's `:name` parts, `http.Query[T]`
  the query (a `None` left out), `http.Body[T]` the body as JSON, each part
  percent-encoded. `endpoint.call(req)` is the request, an `http.Call`.
- A 2xx answer is read as `Res` (no body as `null`, so `()` for a 204). A failed call
  reaches the app as the `Err` of a `Result[Res, http.Error]`, in a message like any
  other: the status and the `detail` of the problem the server wrote (§13.6), a body
  that does not read as `Res`, or status 0 when the network failed.
- Two calls are the same command when they ask the same thing (method, path, query and
  body); what makes the message is a function and is not compared. A call shows as its
  method and path, never its body, which may hold what is not for a log.
- A server that calls another service uses `Net`; commands are for pages.

**A page can only call its own server's endpoints.** `update` is pure, yet it returns
commands, so pure code (a dependency, or code a model wrote into a hole) decides what is
called. What it can decide is kept small:

- A command is made only by `html.call`, from an `Endpoint`. For that, code outside
  `std/html` and `std/http` cannot build a `Cmd` or an `Endpoint` by hand. A public
  type's constructors and fields are public with it unless the type is `opaque` (§13.1):
  `Endpoint` and `Cmd` are opaque. *(later)* `ayu.js` refusing a call that is not in the
  list of endpoints made when the page was built.
- An endpoint's path is written out where it is made, `http.post("/todos")`, and is on
  the page's own server: it starts with `/`, does not start with `//` (which names
  another host) and has no `\`. A path built as the program runs, or another host's, is
  a compile error at it. `ayu.js` still refuses any other path, answering it with status
  0 without calling anything.
- `ayu caps` lists the endpoints the program makes, rather than a capability that says
  only that something is called: those `main` reaches, through calls and closures,
  as `POST /todos` and `DELETE /todos/:id` (`"endpoints"` in `--json`). For a page,
  they are all it can call; for a server, what it answers. An endpoint nothing uses, or
  only a test, is not listed.
- Calling any other address is a different feature, for later, that asks for a
  capability where the command is made, or lists the hosts in `ayu.toml`.

```ayu
import "std/html"
import "std/http"
import "std/json"

// In a package both sides import (`api`), with the server's handlers.
pub struct Todo derives Eq, Show, Json {
  id: Int
  text: String
}

pub struct NewTodo derives Json {
  text: String
}

pub fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos").status(201)

// The page.
struct Model {
  items: Array[Todo]
  draft: String
  error: String
}

enum Msg {
  Add
  Added(Result[Todo, http.Error])
}

fn update(m: Model, msg: Msg) -> (Model, Array[html.Cmd[Msg]]) = match msg {
  Add => (m, [html.call(add_todo(), http.Body(NewTodo { text: m.draft }), Added)])
  Added(Ok(todo)) => (Model { items: m.items.push(todo), draft: "", error: "" }, [])
  Added(Err(e)) => (Model { items: m.items, draft: m.draft, error: e.message }, [])
}
```

What it is built from, after stage 1:

1. **Commands in `std/html`** *(done, §10.4)*: `html.program`, whose `update` returns
   `(S, Array[Cmd[M]])`, with timers and `to_js`.
2. **A constructor used as a function** *(done, §5)*: `Added` for `fn(r) { Added(r) }`.
3. **A public type with private insides** (done: `opaque` and `private`, §13.1), so
   that only `std/http` makes an `Endpoint` and only `std/html` and `std/http` a `Cmd`; `std/json` can use the same
   (§13.6, the plan for speed).
4. **`html.call`** *(done)*: a thin layer over 1 to 3, with `http.Asked` to write a
   request.
5. **Building both.** One command builds the server for the command line and the page
   for the browser from one project.

What it gives beyond types that agree:

- **A capability says where code runs.** A package both sides import can hold only what
  both can do: pure functions and types. A function `with Fs` is not in the page's build,
  and one `with Dom` is not in the server's. Putting a server's secret into the page is a
  compile error, and the error says so in those words ("`read_secret` needs `Fs`, which a
  page does not have; it can only run on the server").
- **A contract is the validation, written once.** A `where` on a shared type (§7.1, also
  planned) is checked whenever a value of it is built. So it is checked when the server
  reads a request, and the page checks the same condition before it sends one. There is
  no second schema.
- **The page is tested without a server, and the two together without a browser.** In a
  test, a command is answered by a function: the server's own handlers, or stand-ins.
  Under the deterministic scheduler (§8.5) the answers to two calls arrive in an order
  the seed chooses, so "the second answer came back first" is a test that fails the same
  way every time.
- **Errors in both sides' terms.** One `ayu check` of the project reports a changed
  endpoint at its handler and at its calls. At run time, a page built against an older
  API gets an answer that names the endpoint and the field that did not match.
- **`ayu dev`.** One command runs a project while it is written: `ayu dev server` runs
  the server (`ayu run`) and runs it again on each save that still checks; a save that
  does not check is shown, and the server that ran keeps running. That is all an API
  needs. `ayu dev server --page page` also builds the page (`--target web`) and serves it
  on a dev entry (`--port`, 3000), which passes every other request on to the server
  (`--to`, `127.0.0.1:8080`), so the page calls its API on its own host as it will in
  production; after each rebuild, once the server listens again, it tells the page to
  reload (server-sent events). What runs is given on the command line, never read from
  `ayu.toml`, so `ayu build` and `ayu dev` do what they say: a project lays out its
  server, its page and the package both import (`api/`) in directories of its choosing.
  **A reload keeps the state** of an app given `.keep_on_reload()` (its state's type
  derives `Json`): an app's state is one value and `update` is pure, so before the reload
  the entry writes the state out (`app.keep()` in `ayu.js`, handler `-5`), and after it
  the app goes on from it (`start`'s `kept`, handler `-4`), if it still reads as the
  state's type; code whose state changed shape starts as `init` says. The page changes
  under a form that stays filled in. `init`'s commands run again; the subscriptions are
  those of the kept state. Outside `ayu dev` the method does nothing.

#### Events from the server

A page that shows what changes on the server (a chat, a job's progress, a list another
user edits) hears it as a subscription: server-sent events (`text/event-stream`), which the
browser keeps connected and connects again when the connection drops. They go one way,
from the server to the page, as a subscription does; the page tells the server something
with `html.call`. A WebSocket, both ways at once, is not needed for that, and would need a
protocol of its own beside HTTP.

- **An endpoint both sides import**, as for a call: `http.events[Req, Ev](path)` is an
  `http.Events[Req, Ev]`, a `GET` whose `Req` is read as an endpoint's is (`http.Path[T]`,
  `http.Query[T]`, or `()`) and whose events are each an `Ev`, as JSON. It is opaque, as
  `Endpoint` is.
- **The server** answers its requests with `events.serve(req, body, open, next, within:)`,
  under `run_streaming` (with `events.pattern()` in its list): `open` reads `Req` and gives
  the first state, or the error to answer instead; `next` says, from the state, what comes
  next, and may wait (on a channel) until there is something: `http.Push(ev, state)` sends
  an event, a `data:` line of JSON; `http.Ping(state)` a comment line, which keeps a quiet
  connection from being closed by a proxy; `http.Close` ends the stream. Each is sent as
  it is given (`Outgoing.stream`, §13.6). A request of another path or method is 404 or
  405, and a `Req` that does not read 422, as `Router.handle` answers them. `within` is how
  long one connection may last; the browser then connects again.
- **The page** listens with `html.events(endpoint, req, got)` (§10.4, "Subscriptions"):
  while its state says so, `ayu.js` keeps an `EventSource` open on the address
  (`events.url(req)`, the path's parts and query filled in) and hands each event's data
  back as handler `-3`; `got` makes the message of it. An event that does not read as `Ev`
  is dropped. The address must be a path of the page's own server, as a call's is.

```ayu
import "std/html"
import "std/http"
import "std/json"

// In the package both sides import.
pub struct Progress derives Eq, Show, Json {
  done: Int
}

pub fn progress() -> http.Events[(), Progress] = http.events("/job/progress")

// The server: ten steps, then the end.
fn next(done: Int) -> http.Pushed[Progress, Int] =
  if done >= 10 { http.Close } else { http.Push(Progress { done: done + 1 }, done + 1) }

fn job(req: http.Request, body: http.Incoming) -> http.Response with Net =
  progress().serve(req, body, fn(nothing: ()) -> Result[Int, http.Error] { Ok(0) }, next, within: Duration.s(60))

// The page: listens until the job is done.
enum Msg derives Eq, Show {
  Moved(Progress)
}

fn update(done: Int, msg: Msg) -> (Int, Array[html.Cmd[Msg]]) = match msg {
  Moved(p) => (p.done, [])
}

fn view(done: Int) -> html.Html[Msg] = html.p([], [html.text("${done} of 10")])

fn subs(done: Int) -> Array[html.Sub[Msg]] = if done < 10 { [html.events(progress(), (), Moved)] } else { [] }

pub fn main() -> html.App[Int, Msg] with Dom = html.program((0, []), update, view).subs(subs)
```

#### Not decided

- Stage 1:
  - The command's name, and the exact shape of the list.
  - Whether a path's parameters (`/todos/:id`) are part of `Req` or a third type
    parameter.
  - Authentication; anything but JSON on the wire.
- Stage 2:
  - Later: running both sides in the site's playground, the server as a function call in
    the page.

### 10.7 Plugins at run time *(planned)*

Part of an application can be built and shipped as a separate Wasm module, a **plugin**,
and loaded, and replaced, while the program keeps running: a server updates its search
or pricing plugin without a restart and without dropping a request. The interface is an
ordinary trait. The program declares a **slot** for it, with the capabilities a plugin in
that slot may have written in the source, and the boundary checks what the type checker
cannot see across it: that the module is signed by someone allowed to fill that slot,
that its exports have exactly the interface's types, that it touches only what the slot
grants, that it stays within its limits, and that it keeps the trait's contracts.
Nothing here is implemented; this section fixes the design of a first version and the
steps after it.

```ayu
// package github.com/example/search-api: the interface, shared by both sides
pub struct Doc { id: Int, title: String, score: Float }

pub trait SearchEngine {
  fn search(self, q: String, limit: Int) -> List[Doc] with Db
}
```

```ayu later
// the plugin, its own package and its own build:
//   ayu build --plugin -o fts.wasm && ayu sign --key release.key fts.wasm
import "github.com/example/search-api" as api

struct Fts { table: String }

impl api.SearchEngine for Fts {
  fn search(self, q: String, limit: Int) -> List[api.Doc] with Db = ...
}

@plugin(api.SearchEngine)
pub fn start() -> Fts = Fts { table: "docs" }
```

```ayu later
// the program: a slot, filled at start and replaced while it runs
import "std/plugin"
import "github.com/example/search-api" as api

fn find(search: plugin.Slot[api.SearchEngine], q: String) -> List[api.Doc] with Db, Plugin =
  match search.search(q, 10) {           // Result[List[api.Doc], plugin.CallError]
    Ok(docs) => docs,
    Err(_) => [],                        // a failed call is a value: fall back
  }

pub fn main() with Fs, Net, Db, Plugin, Log {
  let search = plugin.slot[api.SearchEngine]("search", [plugin.Db],
    plugin.limits().memory_mb(64).timeout(Duration.ms(200)))
  // serve requests, calling find(search, q) ...
}
```

```toml
# ayu.toml: who may sign a plugin for each slot
[slots.search]
keys  = ["ed25519:4f1c...e2a9"]          # release key; more than one during a rotation
watch = "/plugins/search"                # optional: load what appears here
canary = { share = 5, promote_after_ms = 3600000 }   # optional: start each one as a canary
```

**Decisions**, each with the reason for it:

1. **The interface is a trait; a plugin says so with one attribute.**
   - An interface is a `pub` trait whose methods all take `self`. It lives in a package
     that both sides import, usually a module of its own, so that its version is a tag
     (§13.2). No new declaration: a trait already says what must be implemented, and
     `ayu compat` (§7.1) compares a package's versions.
   - A plugin package marks one function `@plugin(Trait)`: it takes no parameters and
     returns a value of a type that implements the trait. That value is the plugin's
     `self`, made once per instance, and it may declare capabilities like any function.
     `ayu build --plugin` builds the package into a plugin module, and is an error
     without exactly one `@plugin` function. The attribute rather than a flag
     (`--plugin <trait>`), because the source then says what it is, and `ayu caps` and
     `lint` see it.
   - The first version takes traits without type parameters. A generic trait given its
     arguments (`Slot[Store[Doc]]`) comes later.

2. **What crosses, and how: the component model's canonical ABI, without components.**
   - The two sides have separate linear memories, so every value is copied. The copy
     follows the canonical ABI of the component model: its value types, and its rules for
     lowering a value into a memory and lifting it out (flattening into core parameters
     and results, strings as UTF-8, lists as a pointer and a length, allocation in the
     receiver through a `realloc` function it exports, `cabi_realloc` by convention).
     Plugins stay core modules; nothing else of the component model is adopted until
     components have threads (§10.5).
   - Why the canonical ABI rather than an encoding of Ayu's own: its rules are written
     down and already implemented by others; lifting validates what it reads (string
     encoding, `char` ranges, discriminants, bounds), so a module that sends nonsense
     fails the call instead of corrupting the program; and the step to components and
     WIT for plugins in other languages (decision 10) becomes a change of packaging, not
     of the boundary.
   - A type crosses if it is `Int` (`s64`), `Float` (`f64`), `Bool`, `Char` (`char`),
     `String` (`string`), `Bytes` (`list<u8>`), `()`, or a tuple, `List`, `Array`
     (`list`), `Option`, `Result`, struct (`record`) or enum (`variant`, or `enum` when
     no case has data) of types that cross; a `Map` crosses as a list of pairs, and
     `Secret[T]` and `PII[T]` as `T`, keeping their type on both sides. It must be
     declared in the interface's package, the prelude or `std`. Nothing else does: no
     function types (a closure is code and an environment in the sender's memory), no
     `Chan`, `Task`, `Mutex`, `Atomic` or `Ptr` (addresses in one memory, which the other
     side has no threads in), and no `Slot`. The compiler rejects an interface whose
     signature names one, at the trait.
   - **Linear values cross by moving.** Passing a linear value is already a use (§4), so
     the sender cannot touch it after the call, and the receiver gets the only copy. This
     holds for linear types made of data. One that stands for something the host holds
     (a transaction of `std/db`) does not cross in the first version: its handle means
     something only in the instance whose imports made it. *(later)* The canonical ABI's
     owned resource handles (`own<T>`) are the model for moving one.

3. **Slots: what may be loaded, declared in the source; what is loaded, decided at run
   time.**
   - `plugin.slot[I](name, grant, limits) -> plugin.Slot[I]` declares a slot. The name
     and the grant must be literals (a string and a list of `plugin.Cap` values,
     `plugin.Db`, `plugin.Net`, ...), so `ayu caps` lists each slot with its interface
     and its grant, and a program's reviewers see everything a plugin could ever be
     given without running it. Two slots of one name are a compile error.
   - A slot is a handle, shared by any number of tasks, like a channel. It starts empty;
     with a `watch` directory configured it is filled before `main` goes on (decision 4).
   - `slot.method(args)` calls the current plugin: the trait's methods, each giving
     `Result[R, plugin.CallError]` instead of `R`, because a call across the boundary can
     fail in ways the trait's own signature does not say. `Slot[I]` does not implement
     `I`; an adapter that does, deciding what a failed call means, is ordinary code.
     `Slot[I]` and `slot[I]` are the only places a trait stands where a type goes; Ayu
     has no trait objects (§4), and a slot is not one.
   - `plugin.CallError`: `Empty` (nothing loaded, or what was loaded was revoked,
     decision 5), `Trapped(String)` (a Wasm trap,
     with wasmtime's message), `Failed(String)` (a failure of Ayu code in the plugin: a
     `panic`, a broken `requires` of its own), `Contract(String)` (decision 8),
     `Capability(String)` (a host call outside what this method may do),
     `OutOfFuel`, `Timeout`, `OutOfMemory`, `TooManyCalls`, `Malformed(String)` (a
     result that does not lift as the type) and `Cancelled`.
   - **A plugin's failure is the caller's value, never the caller's crash.** The plugin
     runs in a store of its own (decision 6), and a trap in it unwinds to the host's call
     into wasmtime, where it becomes `Err`. The program's threads, memory and tasks are
     untouched. An instance that trapped or was interrupted is dropped, not returned to
     the pool: its memory may be half updated, and wasmtime's fuel count is not exact
     after a trap.

4. **Reloading while running: verify everything first, then switch new calls; never a
   half swap.**
   - A slot is filled or refilled in two ways, both through the same steps:
     - `slot.load(path)` or `slot.load_bytes(bytes)`, from the program's own code, which
       gives `Result[plugin.Loaded, plugin.Error]` (`Loaded` has the digest, the
       plugin's and the interface's versions, and the signer);
     - a `watch` directory, from the slot's configuration: the host loads the newest
       module that appears there (written under another name and renamed in, so a
       half-written file is never read), at start and whenever one is added. This is
       what a deployment uses: copy a signed module in, or update a mounted volume.
   - Not in the first version: an endpoint on the admin port (§12.9). That port answers
     on every address without authentication, which is right for probes and wrong for
     uploading code. A program that wants an upload endpoint writes one, with its own
     authentication, and calls `load_bytes`; the signature is checked all the same.
   - **The steps of a load**, each of which, on failure, leaves the slot as it was:
     1. read the module and compute its SHA-256;
     2. check its signature against the slot's keys (decision 5), and its digest against
        a pin, if the slot has one;
     3. check it against the interface (decision 7) and its imports against the grant
        (decision 5);
     4. compile it (the host's own compilation; decision 6);
     5. instantiate one instance and run `@plugin`'s function.

     Only then does the slot switch. A failure is reported three ways: `Err` to the
     caller of `load` (a watched directory has none), a log line at `warn` with the
     reason (`plugin slot 'search': fts-1.4.0.wasm refused: not signed by a key of this
     slot`), and a counter, `ayu_plugin_load_failures_total{slot}`. The old plugin keeps
     serving throughout.
   - **The switch.** The slot holds a pointer to its current version, and a call takes
     the version that is current when it starts. Switching replaces the pointer
     atomically: calls that start afterwards go to the new version, calls already
     running finish on the old one, and the old version's instances are dropped when the
     last of those calls returns. Loads into one slot are serialized; a module with the
     digest of the current one is a no-op.
   - **Rollback.** The slot keeps the version before the current one, compiled and ready.
     `slot.rollback()` switches back to it the same way (`Err` if there is none). Loading
     a module whose own version is older than the current one is otherwise refused
     (`Downgrade`), so a validly signed old version with a known bug cannot be put back
     by whoever can write to the watched directory.
   - **Canary: a new version takes a share of the calls first.** Instead of switching
     every call at once, a version can start as the slot's canary:
     - `slot.canary(path, policy)` or `slot.canary_bytes(bytes, policy)` loads a module
       through the same five steps and, if they pass, sends it the policy's share of the
       calls; the rest stay on the current version. A watched directory does the same
       when its slot's configuration has a `canary` entry. `plugin.canary()` is the
       policy, set like the limits: `share(percent)` (5 by default),
       `promote_after_ms(ms)` and `promote_after_calls(n)` (neither by default: promotion
       is then manual), `max_error_rate_increase(points)` (1 percentage point by
       default) and `min_calls(n)` (500 by default).
     - `slot.promote()` makes the canary the current version, as a switch would, and the
       version it replaces becomes the kept previous one; so does reaching
       `promote_after_ms` or `promote_after_calls` without having been rolled back.
       `slot.rollback()` during a canary drops the canary and leaves the current version
       as it was.
     - **Automatic rollback.** Once the canary has served `min_calls` calls, its error
       rate since it started is compared with the current version's over the same time,
       after every call it serves; when it is higher by more than
       `max_error_rate_increase` points, the canary is dropped. The errors that count are
       those that are the plugin's fault: `Trapped`, `Failed` (a `panic` in the plugin is
       a bug in it), `Contract`, `Malformed`, `Capability`, `OutOfFuel`, `OutOfMemory`,
       `TooManyCalls` and `Timeout`. `Cancelled` and `Empty` do not: the caller or the
       slot caused them, not the version. A call's `Ok` result that the program's own
       code then treats as wrong is invisible here; that is what promotion by hand is
       for.
     - **Routing.** `slot.route(key).method(args)` routes by a key the caller gives (an
       account, a tenant, a user id; a `String`): the call goes to the canary when the
       SHA-256 of the canary's digest and the key, read as a number, falls in the share.
       The same key always reaches the same version for the life of one canary, in every
       process of a fleet, and the next canary draws a different set of keys. A call
       without a key goes to the canary at random, with the share as its probability.
       *(later)* The actor of the call (§16, "Authentication and authorization") as the
       default key.
     - One canary per slot at a time. `load` or `canary` while one runs is refused
       (`CanaryRunning`): promote it or roll it back first. Revocation (decision 5)
       applies to it like any version.
     - During a canary both versions have instances, each with its own pool and the
       slot's limits, so a slot's memory can double for that time. Every call is counted
       in `ayu_plugin_calls_total{slot,version,result}`, `result` being `ok` or the
       `CallError` case; a canary's start, promotion and rollback (with its reason, the
       two error rates and the call counts) are log lines, `info` for the first two and
       `warn` for a rollback, and trace events.
   - **Why this is safe, and simpler than "Changing code while it runs" (§16).** A
     plugin instance keeps nothing between calls that the program depends on: a
     long-lived instance means one that was set up once, by `@plugin`'s function, and
     every call sees that `self`, which is immutable. So a swap has no state to carry
     over, no migration function, and no task stopped halfway through old code: the
     only thing that changes is which version the next call is given. The research item
     keeps a running program's state across a change of its own code; a slot never has
     that problem.
   - Every load, refusal, swap, canary, promotion, rollback and revocation is a log line
     and a trace event: the slot, the digest, the plugin's and the interface's versions,
     the key that signed it, and the time.

5. **Trust and capabilities: signed modules, denied unless granted, enforced by
   linking.**
   - **Signatures.** A module that arrives after the program was built cannot be pinned
     by the program's build, so a slot names who may sign for it: `keys` in the slot's
     section of `ayu.toml`, ed25519 public keys, more than one during a rotation. A
     deployment may give the keys instead in a file named by `AYU_PLUGIN_TRUST`, in the
     same form, so that a key is rotated without rebuilding.
   - `ayu sign --key k plugin.wasm` appends a custom section, `ayu:signature`, at the
     end of the module: the key's id and an ed25519 signature over a fixed context
     string and the SHA-256 of every byte before the first `ayu:signature` section. A
     module may carry several, one per key that signs it. The `ayu:plugin` section,
     which names the interface and the versions, comes before them, so it is signed too.
   - A module without a valid signature by one of the slot's keys is refused
     (`Unsigned`, `BadSignature`, `UnknownKey`). Unsigned modules load only under
     `ayu run --allow-unsigned-plugins`, for local development, and each such load is a
     `warn` log line; an executable (§12.9) has no such switch.
   - **Revocation unloads at once.** A version stays in its slot only while at least one
     key that signed it is still trusted for that slot.
     - The trust file is watched: the host re-reads `AYU_PLUGIN_TRUST` when it changes
       (a file-system notification, and a check of its modification time every second
       where there is none). Not on a signal: a key is revoked because something went
       wrong, and that must not wait for someone to remember a second step. A key
       removed from `ayu.toml` is gone in the next build of the program, which a deploy
       starts fresh.
     - When a key leaves the trust, every version in a slot that only it signed is taken
       out. If that is the current version, the slot rolls back to the kept previous
       one when that is signed by a key still trusted, and is otherwise empty, so new
       calls give `Err(Empty)`. A revoked canary is dropped; a revoked previous version
       is forgotten. Calls already running finish, as they do for a swap.
     - **How fast:** calls that start after the file was re-read, within about a second
       of the change, no longer reach the revoked version, and the last call on it ends
       within its `timeout_ms`. So a revocation is complete at most about one second
       plus the slot's `timeout_ms` after the file changes.
     - Each revocation is a log line at `error` (the slot, the key, the digest, and what
       the slot holds now), a trace event, and a count in
       `ayu_plugin_revocations_total{slot}`.
     - A trust file that cannot be read or parsed leaves the keys as they were and
       refuses every load until a valid one is read, with an `error` log line and
       `ayu_plugin_trust_errors_total`: a broken file must neither empty every slot nor
       let anything new in.
   - A slot may also pin digests (`pin = ["sha256:..."]`), which then must match as
     well: for a deployment that wants to list exactly the builds it runs.
   - **Capabilities.** Loading and calling plugins is a capability of its own, `Plugin`,
     whose imports are `ayu:plugin` (to be added to §6.1's table), so the import section
     stays an exact list of what a program can do, `ayu caps` shows the functions that
     declare slots or call them, and a dependency's budget (§13.2) can leave it out.
   - The grant may name only capabilities that some method of the trait declares; the
     trait is the most a plugin can be given, and a slot may give less.
   - **The host holds what it grants.** `plugin.slot` needs, after `with`, every
     capability in its grant, as well as `Plugin`. A call `search.search(q, 10)` needs
     `Plugin` and what `search` declares, checked like any call. So the authority a
     plugin can exercise is authority its caller visibly has, and
     `restrict Net { search.search(q, 10) }` (*(later)*, §6.1) is to work as it does
     for in-process code: a type error when `search` declares `Net`. `restrict` is the compile-time form, for
     code compiled into the program; a grant is the run-time form, for code that was not.
   - **Enforcement is in what the instance is linked with.** The loader links each
     instance with the host functions of the granted capabilities and nothing else, plus
     `ayu:trace`, which only observes (§12.7). An import of anything else cannot be
     satisfied, so the module cannot be instantiated; checking the imports first only
     gives a better error (`NotGranted`). A signature says who vouches for a module,
     not what it may do: a module signed by the right key is still held to the grant.
   - **Each call is held to its own method's capabilities.** During a call to `search`,
     a host function of a granted capability that `search` does not declare fails the
     call with `Capability`, so a method the trait calls pure does no I/O even in a
     plugin granted `Db` for another method.
   - Not in the first version: `Spawn` (decision 6), `Ffi`, `Env` and `Stdio` (a plugin
     reports through its results, and logs through `Log` when granted). Custom
     capabilities (§6.1) have no imports, so nothing at run time can hold a plugin to
     them; they are a matter of trust (decision 8).
   - *(later)* Narrowed grants, the run-time half of "Narrower capabilities" (§16): `Fs`
     under a directory, `Net` to some hosts, a database role.
   - This is the run-time counterpart of capability budgets (§13.2): a budget limits a
     dependency built from source, at build time, from its types; a grant limits a
     module that arrives built, at load time, by its imports.

6. **Isolation, limits and threads: a store per instance, pooled; no threads in a
   plugin.**
   - Plugins get a wasmtime `Engine` of their own, configured with fuel
     (`Config::consume_fuel`) and epoch interruption (`Config::epoch_interruption`).
     Fuel instruments all code an engine compiles, so the program's own code, in its
     own engine, pays nothing for it. The plugins' engine keeps Cranelift's Spectre
     hardening, which the program's own engine leaves out (§8.4). Values cross through the host's Rust code, which
     reads one memory and writes the other, so the two engines share nothing.
   - Each instance has its own `Store`, memory and limits; a store is used by one thread
     at a time (calls take it by `&mut`).
   - **What wasmtime enforces**, given the store's settings:
     - memory, with `StoreLimits` (`StoreLimitsBuilder::memory_size`, applied when the
       memory is created and whenever it grows) and `trap_on_grow_failure(true)`, so
       running out is a trap the host reports as `OutOfMemory`;
     - computation, with fuel (`Store::set_fuel` before each call): deterministic, so
       the same call on the same input always finishes or always runs out;
     - wall-clock time and cancellation, with epoch interruption: a ticker advances the
       plugin engine's epoch (every 10 ms, to be measured), and the store's
       `epoch_deadline_callback` checks the call's deadline and its task's cancellation
       at each tick (`UpdateDeadline::Interrupt` or `Continue`). A callback, not a
       lowered deadline, because lowering the deadline does not affect Wasm frames
       already running;
     - stack depth, with `Config::max_wasm_stack` on the plugin engine.
   - **What the host enforces**, in its own host functions: host calls per call
     (`TooManyCalls`), the per-method capability check, the size of what is copied each
     way, and the number of instances.
   - Every limit is set with `plugin.limits()`: `memory_mb`, `fuel`, `timeout_ms`,
     `host_calls`, `max_copy_kb` and `instances`, with conservative defaults.
   - **Instances are pooled and reused.** A version of a plugin has a pool of instances
     (`instances`, 1 by default), each set up once and serving one call at a time; a
     call that finds none free waits, and that wait gives `Cancelled` in a cancelled
     task (§8.2). `plugin.limits().fresh()` gives each call a new instance instead, for
     calls that must not share one, such as calls for different tenants: an Ayu plugin
     keeps nothing between calls, but the host cannot know that of every module it is
     given, and only a new instance guarantees it. Instantiating from a prepared
     `InstancePre` and wasmtime's pooling allocator make that cheaper; both are measured
     in phase 1. An instance is also replaced when its memory passes a high-water mark.
   - **Cancellation.** A call in a cancelled task gives `Cancelled` without entering the
     plugin. One running when its task is cancelled, or past the task's deadline (§8.2)
     or its own `timeout_ms`, whichever is earlier, is interrupted at the next epoch tick
     and gives `Cancelled` or `Timeout`; the instance is dropped. Host functions the
     plugin calls (`Db`) already give their own `cancelled` errors (§6.1).
   - **Compiled code** is cached by digest, compiled by the host itself. wasmtime's
     `Module::deserialize` is `unsafe` and trusts its input, so compiled artifacts from
     anyone else are never accepted.
   - **No threads in a plugin.** A plugin module may not import `wasi.thread-spawn` or a
     shared memory (`NotGranted` for `Spawn`). Each call runs on the caller's thread,
     synchronously; concurrency comes from the program's tasks and the pool. This is the
     simplest model that is safe: the memory is an ordinary one, which `StoreLimits`
     limits (a shared memory grows outside the store's limiter in wasmtime, bounded only
     by the maximum its type declares); a trap ends one call, not a group of threads
     that would all have to be stopped; draining a version for a swap means waiting for
     calls, not for threads; and the plugin needs no locks. *(later)* Plugins with
     threads, if a need appears that a pool does not meet.

7. **Interfaces and versions, checked at load time.**
   - **The types, exactly.** The `ayu:plugin` section describes each method of the
     interface in canonical ABI types. The loader requires every method of the
     program's interface to be there with exactly the program's types, and each export's
     core function type to be what the canonical ABI flattens those types to; exports
     the program does not use are ignored. This check needs no trust: it compares the
     module with the program, and a module that describes itself falsely still has to
     lift every value it returns (decision 2), so it fails its calls with `Malformed`.
     A mismatch is `WrongInterface`, naming the method and the types.
   - **The version.** The section names the interface module's path and the version the
     plugin was built against. The loader accepts the program's interface module at the
     same major version (`Incompatible` otherwise). That a major version means what it
     should is checked when the interface is released, not when a plugin is loaded:
     each release of an interface module runs `ayu compat` against the one before it, in
     the implementer's direction (a plugin built against the earlier one still meets
     it: no new method, no stronger `ensures` asked of it, no capability added), and a
     breaking change needs a new major version. No solver runs in the server.
   - *(later)* Adapters between major versions are ordinary Ayu: an
     `impl v2.SearchEngine for FromV1` that holds a `Slot[v1.SearchEngine]`.

8. **Contracts: proved where the source is known, checked at the boundary where it is
   not, trusted only where nothing else is possible, and said which.**
   - Contracts on trait methods (`requires` and `ensures` in a trait, kept by every
     `impl`) are new to the language. Their design is its own step, in phase 3; this
     section fixes only what the boundary does with them.
   - `requires` is the caller's obligation, and the caller is the program, built from
     source: proved, or checked before the call, as for any function (§7.1).
   - `ensures` is the plugin's promise, and the level at which the program can rely on
     it is stated:

     | Level | When | What holds |
     | --- | --- | --- |
     | Run-time enforcement | Every plugin loaded into a slot, by default | After each call the result is lifted and the trait's `ensures` checked in the program's own code before the caller sees it; a broken one is `Contract`. Capabilities and limits are enforced the same way |
     | Static proof | A plugin built from source in the program's own build and pinned by digest | The verifier proved the `impl` keeps the trait's contracts, and the slot's pin says this module is that build; the boundary may skip checking `ensures` |
     | Trust | What neither reaches | Custom capabilities; what a granted capability was used for (which rows a plugin with `Db` wrote); anything the contracts do not state; and, for the signer's key, that it signs only what it should |

   - An interface's contracts may name the arguments and `result`, not `self`, which
     lives in the plugin's memory. Contracts are pure (§7.1), so the program checks them
     without the plugin's help. `ayu status` (§16) lists each interface's contracts at
     the level they hold.
   - A signature is not a proof: it says who built a module, not what the module does.

9. **Record and replay, and tracing: a plugin call is a capability call.**
   - A call goes through `ayu:plugin`, so `ayu run --record` (§12.8) records its result,
     or its `CallError`, with the digest of the version that served it, and a replay
     gives the recorded result without loading any plugin. A load, swap, canary,
     promotion, rollback or revocation is recorded as an event, in its place among the
     calls; since each call names its version, a replay of a run in which a slot was
     swapped is as exact as any other. A canary's random choice for a call without a key
     is drawn from the host's random source and recorded with the call, as `Random` is
     (§12.8), and a keyed choice is a function of the key and the digest, so a replay of
     a canary run sends every call where it went. A timeout or an interruption replays
     as what was recorded.
   - The plugin's own host calls are recorded too, nested under the call, so `ayu why`
     can show a plugin call as the source of a value and *(later)* a replay can run
     inside the plugin as well.
   - Each call is a span (§12.7), `plugin search SearchEngine.search`, with the digest,
     the versions, the fuel used, the bytes copied each way, and the outcome. A plugin
     built with trace points records its own spans as children of that span through its
     `ayu:trace` import.

10. **Relation to other plans, and what is not in the first version.**
    - Components and WIT (§10.5) are for plugins in other languages, once components
      have threads. The boundary already uses the canonical ABI, so a slot can later
      take a component whose interface is the WIT form of the trait.
    - The toolchain's extensions (§12.4) use the same loader, with interfaces the toolchain
      defines, and the same grants, limits and signatures.
    - "Changing code while it runs" (§16) stays a separate research item: it keeps the
      state of a running program across a change of its own code, which slots avoid by
      keeping no state in plugins (decision 4).
    - Not in the first version: finding plugins by the capability or the interface they
      offer; composing plugins into pipelines; downloading plugins from a registry;
      compiler extensions beyond §12.4; an admin endpoint for loading (decision 4); more
      than one canary per slot at a time.

**Phases.** Each lands behind an experimental flag (§13.9).

| Phase | What | For |
| --- | --- | --- |
| 1 | A trusted local plugin in a slot, reloaded while running: the attribute, `ayu build --plugin`, the canonical ABI at the boundary, the exact check of types, `slot`, `load`, the watched directory, the switch and its draining, `rollback`, a canary split by hand (`canary`, `route`, `promote`, and `rollback` of the canary), per-version metrics, pooled instances, traps as `CallError`; only under `--allow-unsigned-plugins`, linked with the whole grant | Proving the shape, and that a swap never drops or breaks a call |
| 2 | Signatures (`ayu sign`, slot keys, pins, `Downgrade`), revocation from the watched trust file, a canary's automatic rollback on errors and automatic promotion, grants enforced by linking with the per-method check, and limits: memory, fuel, timeout, host calls, cancellation, `fresh` | Running code the program does not trust; nothing untrusted is loaded before this |
| 3 | Contracts on trait methods (designed in this phase), `ensures` checked after each call, static proofs for pinned plugins built from source, the major version check with `ayu compat` at each interface release | Plugins released apart from the program |

- **Phase 1, accepted when:** a program calls each method of a trait through a slot with
  every kind of type that crosses and gets the same results as calling the `impl`
  directly; an interface that names a closure, a `Chan` or a non-data linear type is a
  compile error at the trait; a non-literal grant or slot name is a compile error, and
  `ayu caps` lists each slot with its grant; under load, a new version dropped into the
  watched directory takes every call that starts after the switch, while calls already
  running finish on the old version, none fails, and the old version's instances are
  freed once they have; a module that is not a plugin, has a method of the wrong type, or
  traps in `@plugin`'s function is refused, logged and counted, and the old version keeps
  serving every call; `rollback` restores the previous version; a plugin that traps gives
  `Trapped` while other calls go on, and its instance is not reused; a recording of a run
  with a swap replays exactly, without the plugin files; a canary at 10% takes about a
  tenth of the calls without a key, every call routed by one key reaches the same version
  until the canary ends, and calls are counted per version; `promote` makes the canary
  current with no call dropped, and `rollback` during a canary leaves the current version
  serving; a recording of a canary run, keyed and random calls mixed, replays with every
  call on the version it was served by.
- **Phase 2, accepted when:** an unsigned module, one signed by a key not of the slot, one
  whose bytes or `ayu:plugin` section were changed after signing, and an older version
  than the current one are each refused with the old version still serving;
  `--allow-unsigned-plugins` is absent from executables; a plugin that imports a
  capability its slot does not grant is refused, and one that uses a granted capability
  in a method declared pure gives `Capability`; a loop without end gives `OutOfFuel`, or
  `Timeout` with only a timeout; growing past `memory_mb` gives `OutOfMemory`; too many
  host calls give `TooManyCalls`; a call in a task cancelled while the plugin spins, or
  past its school's deadline, returns within two epoch ticks; a module that imports
  `wasi.thread-spawn` or a shared memory is refused; eight tasks calling a pool of four
  instances all get correct results, and under `fresh` no call sees another's instance;
  a canary that traps on a share of its calls above the threshold is rolled back once it
  has served `min_calls`, logged at `warn`, while one whose errors are only `Cancelled`
  is not; a canary without regressions is promoted after `promote_after_calls`; removing
  a key from the trust file takes its versions out of their slots within the stated time,
  rolling back to a previous version signed by another key, or leaving the slot empty
  with calls giving `Empty`, while calls in flight finish; an unparseable trust file
  changes nothing loaded and refuses new loads.
- **Phase 3, accepted when:** a result that breaks `ensures` gives `Contract`; a pinned
  plugin built from source is proved and its calls do not check `ensures`; a plugin
  built against an earlier minor version of the interface loads, and one built against
  another major version is refused with `Incompatible`; releasing an interface version
  that `ayu compat` finds breaking for implementers without a new major version fails.
- **Measured in each phase**, in `bench/`, against calling the same `impl` in the
  program: the time to load (reading, verifying, compiling, and with compiled code
  cached), the time from the start of a load to the switch and from the switch to the
  first call on the new version, how long the old version takes to drain under load, the
  time to instantiate (with and without `InstancePre` and the pooling allocator), the
  overhead of an empty call, the cost of copying per KB each way, and the memory one
  instance holds after `start`, and, during a canary, the cost of routing a call and the
  memory of the two pools. Phase 2 adds checking a signature, the time from a change of
  the trust file to the last call on a revoked version, fuel on a
  compute-bound plugin and the epoch callback; phase 3, checking `ensures`. The numbers
  decide the defaults (pool size, the epoch tick) and are reported as measured, never as
  promises.

#### Not decided

- The names `Plugin` (the capability) and `Slot`.
- Where a slot's keys live by default (`ayu.toml`, built into the program, or only a
  deployment's trust file). (Decided: a revoked key's versions are unloaded at once,
  decision 5.)
- Whether "older" for `Downgrade` is the plugin's own version alone, or also a counter
  the signer increments, so a key can retire a build without a new version number.
- An admin endpoint for loading, once the admin port (§12.9) has authentication of its
  own.
- Whether `fresh` becomes the default for slots whose calls carry an actor of another
  tenant (§16, "Authentication and authorization").

### 10.8 Web apps known before they run *(later)*

This section is a direction, not a design: none of it is built except what says it was
tried, and each part gets its own section (or a place in §10.4 and §10.6) when it is.
It applies §1's first aim to the user interface: **know what an app will do before it
runs**, meaning every screen it can reach, the data each screen needs, where each line
runs, and which orders of events break it, from the compiler rather than from running the app.

**Why Ayu can.** Most of what web frameworks do at run time stands in for facts their
language does not give them. JavaScript cannot say that a function is pure, so a
framework watches what a piece of the page reads (signals) or re-runs it and compares
the trees (a virtual DOM). It cannot say where code may run, so the split between server
and page is written by hand. Ayu has these facts as types, though none of them was decided for the web:

| Decided for another reason | What it gives a framework |
| --- | --- |
| capabilities in types (§6) | `view` and `update` are known to be pure; where code may run follows from its type |
| SQL made only by `t"..."` (§13.6) | the tables a handler reads and writes are known from static text |
| `Endpoint`, an opaque typed value (§10.6) | what a page calls is known |
| no implicit conversions, no struct spread (§2, §16) | which fields `update` writes can be read from the source |
| contracts proved by SMT (§7.1) | an app's edge cases are proved, not tested |
| the whole program compiled at once (§9) | no file boundary for analysis to stop at |
| a deterministic scheduler, record and replay (§8.5, §12.8) | orders of answers are explored, sessions replayed |

A feature that loses one of these facts (`db.unsafe_sql`, reflection) can exist, but
where it is used the framework falls back to the safe choice (fetch again, assume
anything) and the tools say that it did. The claim is not that everything is known, but
that what is known is visible and the rest is handled safely.

**The division of work.** Models write most of the code and people check it, so the
framework is built to make checking fast rather than writing:

| Layer | Who | What |
| --- | --- | --- |
| intent | people decide | the data's types, endpoints, contracts, permissions, budgets |
| code | models write | `update`, `view`, handlers |
| checks | the machine runs | types, proofs, exploring screens, accessibility, budgets |
| evidence | people look at | the screens and their diff, the contracts and whether they are proved, the capabilities and their diff, replays |

So the framework is not one library. It is what the compiler knows about an app, plus
the standard packages and tools grown until the four layers are there.

#### Contracts on the app

`update` is pure, so §7.1's contracts apply to it as they are. An invariant that `init`
establishes and every message keeps holds after any sequence of messages. The proof is
about `update` itself, so a disabled button is not enough: a message can come from an
old page or a test, and `update` must guard it.

*Tried with today's verifier.* Written the obvious way, the two functions below were refuted by
`ayu check --verify` one counterexample at a time, each a bug real apps have: a row out
of range selected (`Select(-2)`), the selection left past the end after deleting the
selected last row, and a form sent twice by Submit while saving. With these guards both
are proved, with nothing added to the language:

```ayu
struct Model { items: Array[String], selected: Int }

enum Msg { Select(Int), DeleteLast, Add(String) }

fn update(m: Model, msg: Msg) -> Model
  requires m.selected >= -1 && m.selected < m.items.len()
  ensures result.selected >= -1 && result.selected < result.items.len()
{
  match msg {
    Select(i) if i >= -1 && i < m.items.len() => Model { items: m.items, selected: i },
    Select(_) => m,
    DeleteLast => {
      let items = m.items.pop()
      Model { items: items, selected: if m.selected < items.len() { m.selected } else { items.len() - 1 } }
    },
    Add(s) => Model { items: m.items.push(s), selected: m.selected },
  }
}

struct Form { draft: String, saving: Bool }

enum FormMsg { Typed(String), Submit, Saved }

enum Cmd { Nothing, Save(String) }

fn update_form(m: Form, msg: FormMsg) -> (Form, Cmd)
  // never sends an empty draft, and never sends while a save is in flight
  ensures match result {
    (_, Save(text)) => text != "" && !m.saving,
    (_, Nothing) => true,
  }
{
  match msg {
    Typed(s) => (Form { draft: s, saving: m.saving }, Nothing),
    Submit if m.draft != "" && !m.saving => (Form { draft: m.draft, saving: true }, Save(m.draft)),
    Submit => (m, Nothing),
    Saved => (Form { draft: "", saving: false }, Nothing),
  }
}

pub fn main() {}
```

| Layer | Example | Checked by | Today |
| --- | --- | --- | --- |
| state | the selection is in range | Z3 | works (above) |
| commands | no save while one is in flight | Z3 | works (above) |
| the boundary | the page never sends a request the server would refuse | Z3, where the request is built | needs `where` on types *(later, §7.1)* |
| the screen | while saving, the button Save is disabled | exploring states and drawing them | needs a contract to name part of a view *(later)* |
| orders of events | answers in any order leave the state valid | §8.5's scheduler | needs commands (§10.6, stage 2) |

`examples/todo` does the same for a whole app: its `update` states what each message does
to the rows (typing and toggling keep them, clearing never adds one, adding adds one that
is not empty or nothing), and CI proves it. The first try was refuted at `Toggle`, with
`i = -9223372036854766863`: the verifier knows a callee by its contract, and `toggle` had
none. Stating that it keeps the length proved it.

What the language needs for it *(later)*: `where` on a type, so that `init` and `update`
are checked against one invariant without `requires` and `ensures` on each; a way for a
contract to name part of a view, by role and accessible name ("the button Save") rather
than a tag or an id; and verifying functions that use closures, which `update` often does.

**Counterexamples as steps from the start** *(later)*. Z3 refutes one step: a state and
a message. That state may be one the app never reaches. So the tools then search for
messages that lead from `init` to it, within a bound, and report them as a test that
replays ("add an item, select it, delete the last"), or say that none was found within N
messages, so the invariant is true but not inductive, or the bug is far.

#### What it should do *(later)*

- **Every reachable screen, listed.** `update` is pure and messages are an enum, so the
  states an app reaches from `init` can be explored, as §8.5 explores interleavings: a
  catalog of the screens the app really reaches, including those nobody drew (an empty
  list with a delete button, a form being saved twice). `html.screens` (§10.4) is a first
  version, in a test or as `ayu screens`: on `examples/todo` it finds 7 pages within 4
  steps. It found that a row was toggled by `click li "[ ] milk"`, an element a keyboard
  cannot press, which is now an error (§10.4, "Accessibility"); the row has a button.
  *(later)* Messages that no page sends, and `ayu diff` for the UI, comparing the
  catalogs itself, which says what a change does to the screens ("this changes the screen when the
  cart is empty; the other 37 states draw the same").
- **One program, split by capabilities.** A function `with Fs` or `with Db` runs on the
  server, one `with Dom` on the page, and the calls between are generated (as Links,
  Ur/Web and Eliom did), with the split shown before it runs, as `ayu caps` shows
  capabilities. A `Secret` value on a path to the page is a compile error.
- **The data a screen needs comes from what it reads.** The compiler knows which fields
  `view` reads, so the server sends those, and with `std/db` the query follows (a join
  where a list reads `t.author.name`; no N+1 queries).
- **What to fetch again is derived.** The compiler knows the tables each handler writes
  and each endpoint reads, so after `add_todo` the page fetches `list_todos` again
  without being told (in TanStack Query that is `invalidateQueries`, written by hand and
  checked by nobody). Loading, failure and success are a type a `match` must cover.
  Writes the compiler cannot see (another service, a batch job) need a notice from the
  server.
- **A session is a list of messages.** State is one value and answers are recorded
  (§12.8), so a bug report is a recording that replays exactly and becomes a test. A
  recording has two levels: the screen level names an element by its role and accessible
  name ("the button Add", as Playwright's `getByRole`), and the message level is the
  messages and answers, which replay in `ayu test` without a browser. It is saved as Ayu
  code, so a change to `Msg` fails to compile a stale one. One recording gives every order
  of its answers under §8.5's scheduler. A recording can be written out as a Playwright
  script for what needs a real browser (layout, CSS animation); roles and names follow
  WAI-ARIA, not a tool.
- **Hotfixes checked before they ship.** §12.9 swaps a running server's program. A page
  or an app that carries Ayu's Wasm can take a fix the same way (as CodePush and EAS
  Update did, without their accidents) when the compiler shows it is safe: the same
  imports, exports and endpoint types; no new capabilities; the same `Model` type or a
  declared migration; the contracts still proved; recorded sessions replayed on both
  versions ("of 10,000 sessions, 3 behave differently, and here they are"); and the
  reachable screens' diff. Otherwise it is a normal deploy.
- **For agents.** For a state, the messages that can be sent and their `requires`, as
  JSON, so an agent using the app reads what it can do as types and goes through `update`
  like a person.
- **Why.** "Why is Save disabled?" answered by the chain the value came from, as `ayu why`
  (§12.8) answers for values.

#### HTML, styles and design *(later)*

Markup (§10.4) is strict going in and standard HTML coming out. What plain HTML lacks:

- **Accessibility as types.** Attributes typed per element, so the clear cases are type
  errors that nothing silences: an event only on what can be pressed (not `<div
  onclick>`), `alt` on `img` (`alt=""` said outright for decoration), a name for every
  input. The first two are built, for markup (§10.4). Judgments (the order of headings) are lint findings (§12.3); what needs a drawn
  page (contrast) is checked on every reachable screen. Content rules too: a `div` in a
  `p`, an `li` outside a list.
- **Operations by role.** A button is activated, a textbox filled, a dialog dismissed, as
  in the ARIA Authoring Practices, derived from the markup. Tests, recordings, contracts
  and agents use this one vocabulary, and "fill the button Save" is a type error.
- **A closed vocabulary of styles.** Utility classes checked against a list made from
  design tokens in the W3C Design Tokens format; a color outside them is a compile error
  that names the nearest token. A design system's components are Ayu functions, their
  variants an enum. An app may be kept to the design system's components, as
  capabilities keep a package from what it may not touch.
- **Motion.** Transitions declared on elements and done by the browser (CSS transitions
  with `@starting-style`, the View Transitions API with names from `key`). Motion is not
  state: `Model` moves at once and the framework keeps a leaving element until it has
  animated out, so contracts, screens and replay are untouched. `prefers-reduced-motion`
  is respected without being written.

  ```ayu later
  $for t in m.items key t.id {
    <li transition=${Fade} animate=${Move}>${t.text}</li>
  }
  ```

- **Previews.** Samples of a component written as Ayu values, type-checked so they
  cannot go stale, written out as a catalog of plain HTML (`ayu preview`, a placeholder
  name). Live, an edit redraws the page with its state kept (the new program takes the
  old `Model`, or replays the recorded messages when its type changed), beside every
  reachable screen and the contracts' results.

  ```ayu later
  preview "Button" {
    button(Primary, "Save", false, ())
    button(Primary, "A label long enough to wrap onto two lines", false, ())
  }
  ```

- **Editing the output, back to the source.** Each node of the output can point to the
  place in a template it came from, so a person (a designer) fixing a label, a margin or
  the order of two buttons on the page changes the source; a CSS value becomes the
  nearest token's class, and what cannot go back mechanically goes to a model, checked
  against the edited page and every other screen. This is tooling, not the lenses §16
  turns down.

#### Drawing the page *(later)*

No virtual DOM and no run-time signals, in two stages. First, a template's static parts
are kept as data and only its holes are compared with their last values (as lit-html
does), with no analysis needed. Second, the compiler matches the fields each branch of
`update` writes with those each hole reads, and skips the holes that cannot have
changed; where analysis cannot follow, the first stage still applies. Signals would find
out at run time what Ayu knows from types, and bring back shared mutable state (Svelte 5
moved to them because Svelte 4's analysis stopped at a file's edge; Ayu compiles the
whole program).

Wasm does not make the DOM faster; the cost is in the browser. Edits are written to
memory as a list and applied in one call, and static parts are sent ahead. A page whose holes `update` never writes sends no Wasm: plain HTML, an island found by the
compiler rather than marked by hand. Drawing to a canvas is not the way: it loses
accessibility, IME, selecting text and find in page.

#### Considered and set aside

- **Markup as Ayu blocks** (`ul(class: "todos") { li { ... } }`, as Maud): hard to read
  as a page, and HTML cannot be pasted. **Template literals** (`t"<li>${x}</li>"`):
  branches and lists become strings in strings.
- **Separate template files and natural templates** (Svelte, Jinja, Thymeleaf): a second
  set of control flow beside Ayu's (§2), expressions inside attribute strings, directives
  with an implied order. **`<script type="text/ayu">`** in HTML: module boundaries and
  server and page code mixed in one file.
- **Run-time signals**, and **components with mutable state**: state is one value changed
  by `update`, and a derived value is a function.
- **A separate language of screens and interactions**: its vocabulary is kept (operations
  by role), derived from the markup instead of written a second way.
- **User interaction as an effect** (`input("Name")`): a form edited in any order is not
  a sequence of inputs.

#### Not decided

- **The one problem it solves first.** Candidates: edge cases in a page's logic
  (contracts), keeping a page in step with the server's data (derived fetching), a
  design system and accessibility, checking what a model wrote. The second is where most
  time goes in business apps.
- **Where it stands beside JavaScript's tools.** Remaking the view layer to arrive where
  Svelte is would not be worth it; what those tools cannot reach (proofs over every
  state, capabilities, replay) is the reason to build. Options: the whole framework; an
  app's logic only, compiled to Wasm and called from an existing page; server rendering
  only. The first user is Ayu's own site.
- How large apps divide one state value; how a contract names part of a view.
- The order to build in. A possible one: drawing stage 1 and server output; `where` on
  types; previews; contracts checked by the framework; the reachable screens; drawing
  stage 2; the split by capabilities and data derived from reads.
- How to present it. A candidate: *accessibility-native*, meaning that what a person can
  see and do (roles and names, as WAI-ARIA defines them) is part of the types, and tests,
  recordings, contracts and agents use the same words. Others raised: *designer-native*
  (every state seen and fixed where it is seen), *hotfix-native*. To decide after
  building Ayu's site.
- Held until the basics are measured: incremental computation past drawing stage 2
  (Adapton); versions of types across a deploy (as Cambria does for schemas); running a
  program with holes (Hazel); journeys written as programs.

## 11. Prompts *(planned)*

Native, injection-safe LLM prompting. What it does is decided and recorded in §16
("Prompts as typed templates"): data kept apart from instructions, `Untrusted[T]` for
what comes from outside, the result read as a type, a model's tools within the caller's
capabilities, responses recorded and replayed, and the API key kept by the host. Still
open: the syntax and the API, which this section will hold.

## 12. Tooling

A single binary contains the whole toolchain, as with Go. The built-in commands cover the
common case with no setup. *(later)* `lint` and `test` extended with sandboxed Wasm
**extensions** (§12.4), which are not the plugins a program loads at run time (§10.7).

This table is checked against the usage text that `ayu` prints (`tests/docs.rs`): every
command and flag there has a row, and a row that `ayu` does not have yet says *(later)*.

| Command | Purpose |
| --- | --- |
| `ayu build [-o <out>] [--no-trace] [--verify]` | Compile to `.wasm`; `--verify` leaves out the checks `ayu check --verify` proves (§7.1); `--target web` writes a page (§10.4), without its functions' names unless `--debug`; `--exe` makes one executable, with `--runner` choosing the `ayu` it carries (§12.9), which runs in release mode unless `--debug` (`--release` says so; §12.12); `--obj` emits a relocatable object *(stage 2)* |
| `ayu run [--trace[=file]] [--profile[=file]] [--perf-map] [--verify] [--debug \| --release]` | Build and run with the bundled runner, optionally traced (§12.7); a debug run unless `--release` (§12.12) |
| `ayu run --record[=file.ayurec]` | Record the run, to replay it exactly (§12.8) |
| `ayu dev [<server>] [--page <page>] [--port N] [--to <host:port>]` | Run the server again on each save that checks; with a page, serve it and pass the rest on to the server, reloading the page after each rebuild (§10.6) |
| `ayu replay <file.ayurec> [--trace] [--profile]` | Replay a recorded run, without the network (§12.8); `--list [--json]` lists the calls a counterfactual replay can change, and `--override` / `--inject` change them, with `--record` to keep the new run |
| `ayu why <file.ayurec> <file.ayu>:<line> <variable> [--nth N] [--depth D] [--json] [--program P]` | Why a variable had its value in a recorded run, or with `--output N` a printed line (§12.8) |
| `ayu check [--verify] [--coverage] [--json] [--db [<url>]]` | Type check and report typed holes (§7.3). `--verify` runs the contract verifier (§7.1); `--coverage` finds contracts that leave a result open; `--db` checks the statements of `std/db` against the database at the URL, or at `DATABASE_URL`, without running them (§13.6) |
| `ayu caps [--json]` | Capabilities of every function, which way the connections of each function with `Net` go, the module's host imports (§6.1), the peers `[net]` allows, the directories `[fs]` allows (§12.5), and the endpoints the program makes (§10.6) |
| `ayu endpoints` | A program's typed endpoints and the shape of their types, as JSON (§13.6, `std/http`) |
| `ayu screens <program> [--depth N] [--text S]... [-o <dir>]` | The pages a web app reaches from its start, with the steps to each (§10.4): `<dir>/index.html`, a catalog, and `<dir>/screens.txt`, to compare between versions |
| `ayu diff <old-rev> [<new-rev>] [--json] [--all]` | How each function's behavior changed, proved with Z3 (§7.1) |
| `ayu compat [<old-rev> [<new-rev>]] [--as vX.Y.Z] [--strict] [--json]` | Whether the public API still serves callers of the old version, and the semver bump it needs (§7.1) |
| `ayu fmt [--check]` | Canonical formatter (§12.1) |
| `ayu test [--json] [--seed S] [--explore N] [--systematic [--preemptions K]] [--schedule P] [--max-work N] [--debug \| --release]` | Run tests (§12.2, §8.5); a debug run unless `--release` (§12.12) |
| `ayu test --affected` *(later)* | Run only the tests a change can affect (§13.4) |
| `ayu bench [--json] [--time MS] [--samples N] [--save DIR] [--compare DIR]` | Measure the `bench` blocks: the time, objects and bytes of one run of each `measure`; `--save` keeps the module and `--compare` measures it in turn with the one built now (§12.11) |
| `ayu lint [--fix] [--json]` | Run the built-in lint rules (§12.3); `ayu lint std/yaml` lints a standard package |
| `ayu fill [--tries N]` | Fill in typed holes with a model (`$AYU_FILL_CMD`) until the code compiles and its contracts are proved (§7.3) |
| `ayu docs [-o <dir>] [--check]` | The reference of the command line, the prelude and the standard packages, `docs/cli.md`, `docs/prelude.md` and `docs/std/<package>.md`, made from their doc comments; CI checks the committed files are current |
| `ayu mcp` | The toolchain as a Model Context Protocol server for AI agents (§12.10) |
| `ayu get [host/owner/repo[@vX.Y.Z]]...` | Add or update dependencies in `ayu.toml`, fetch them and write `ayu.lock` (§13.2) |
| `ayu version [--changes \| --experimental]` | The compiler's version and the language versions it compiles; `--changes` lists the changes gated by language version (§13.7), `--experimental` the experimental features (§13.9) |
| `ayu lsp` | Language server over stdio: diagnostics, definitions, references, hover and symbols (§12.6) |
| `ayu deps [--path]` *(later)* | Dependency graph (§13.4) |
| `ayu impact` *(later)* | Impact of a change (§13.4) |
| `ayu mod verify` / `vendor` *(later)* | Dependency integrity and vendoring (§13.2) |

`ayu`, `ayu help`, `ayu --help` and `ayu -h` print the usage text; `help` and `--help`
exit with status 0, and a mistake in a command's arguments exits with 1.

**Environment variables.** Each is described where it applies; those that change how a
run goes are `AYU_MODE` (§12.12), `AYU_RUNTIME` and `AYU_WORKERS` (§8.4), `AYU_ADMIN_PORT`,
`AYU_DRAIN_MS`, `AYU_GRACE_MS` and `AYU_READY_TIMEOUT_MS` (§12.9), `AYU_LOG_LEVEL` and
`AYU_LOG_FORMAT` (§12.7), `AYU_RECORD_REDACT` (§12.8) and `AYU_DEBUG_HASH_SEED` (§4). A
variable that is not meant for production says so in its name: it starts `AYU_DEBUG_`,
and a run that reads one set says so on stderr as it starts, so that it is not left on
in a deployment by accident. `AYU_DEBUG_HASH_SEED` is the first: it fixes the hash seed,
which leaves maps open to keys chosen to collide.

**The command's own memory is capped.** A program's memory is its Wasm memory, 4 GiB at
most, but the `ayu` command around it (the compiler, the verifier, the host of a run, a
test's explorations) is bounded by nothing else, and several side by side can exhaust a
machine. Each `ayu` command checks its memory ten times a second (the physical footprint
on macOS, the resident set on Linux) and stops with an error past `AYU_MAX_MEMORY_MB`,
8192 by default; `0` turns the cap off. An executable made by `ayu build --exe` (§12.9)
has no cap: a service's memory is for its deployment to bound.

Commands that report problems give them as JSON with `--json`. The shapes so far:

- `check --json`: one object, `{"file", "ok", "error"}` when the program does not compile
  (`error` has `line`, `col` and `message`), or `{"file", "ok": true, "holes"}` with each
  typed hole (§7.3), and `verified` and `goals` with `--verify` (§7.1).
- `check --json --db` adds `db` to that object (§13.6): `{"checked", "skipped",
  "problems"}`, where `checked` is how many statements were prepared, each of
  `problems` has `file`, `line`, `col` and `message`, and each of `skipped` (a call
  whose statement depends on the run) has `file`, `line`, `col` and `why`. When the
  database is not reached it is `db_error` instead, a text without the URL. It exits 1
  for a problem and for `db_error`; `ok` says that the program compiles, as without
  `--db`.
- `lint --json`: `{"diagnostics": [...]}`, each with a stable `code` (`L0001`), its
  `rule`, `severity`, `file`, `line`, `col`, `message` and `fixes`, each fix a message and
  a list of text edits (§12.3).
- `test --json`: one line per test (§12.2).
- `caps --json`: `{"functions", "imports", "net", "fs"}`. Each compiled function has `name`,
  `caps` (its capabilities), `exported`, and with `Net` also `net`, the directions it
  reaches (`["listen", "connect"]`, or `[]` for one that only reads and writes
  connections it was given); `imports` are the module's capability imports
  (`ayu:net.http_send`), `net` is the program's `[net]`, `{"listen", "connect"}`, or
  `null` without one, and `fs` its `[fs]`, `{"read", "write"}` as written, or `null`
  (§12.5).
- *(later)* One schema for the diagnostics of `check`, `lint` and `test`, with stable codes
  for compile errors too (`E0042`), so that an agent reads all three the same way.
### 12.1 `fmt`

- **One canonical style with no configuration**, as with `gofmt`. There is no config file and
  there are no flags that change the output.
- The formatter keeps comments and blank lines. Formatting is idempotent.
- `fmt --check` exits non-zero if any file would change. Use it in CI.
- **Implemented:** `ayu fmt [--check] [path...]` formats `.ayu` files in place
  (directories recursively, `.` by default), and `ayu::fmt::format` is the library
  function. It works on tokens, not on the syntax tree (which has dropped comments and
  expanded sugar): every token keeps its text, and only the space between tokens changes.
  - Two spaces of indentation per open bracket; brackets opened on one line count once.
  - A line that continues the one before (after an operator, `=`, `->` or `=>`, or
    starting with `.method`, `|>`, `requires`, `ensures` or `with`) goes one level
    in (what continues a line is §3's rule). After `=` or `=>` an expression
    begins, and its own continuations go one level further.
  - One space around binary operators, `=`, `->`, `=>` and `|>`, after `,` and `:`, and
    inside `{ }`; none inside `( )` and `[ ]`, around `.` and `..`, or after a unary `-`
    or `!`. Interpolated strings are kept as written.
  - Line breaks stay where they are, except that a block written over several lines has
    its `{` end a line and its `}` start one. A `;` at the end of a line goes.
  - At most one blank line in a row, and none at the start or end of a block or file.
    Comments after code on consecutive lines are aligned, as `gofmt` does.
  - The layout's output must lex to the same tokens as its input, or `fmt` refuses (a
    bug of the formatter), so it never changes what a program means.
  - A `,` that a line end or the closing bracket makes unneeded goes, in `( )` and `[ ]`
    (§3, "Separators"), which means the same.
  - One pass before the layout does move tokens: each contract goes where §7.1's rule
    of thumb puts it (`requires b != 0` becomes `b: Int where b != 0`, `ensures result
    >= 0` becomes `-> Int where result >= 0`, and a `where` relating two parameters
    becomes a `requires`), which means the same. It leaves a clause where it is when its
    place already has one, when a comment follows it, or when the function has `cost`
    or `same as`, or no body.
  - *(later)* Breaking long lines, which needs the syntax tree with its comments.
- The formatter is also exposed as a library function. `fill` (and the language server,
  *(later)*) format every edit they make, so AI-written code always reaches a human already in
  canonical form.
- The formatter is deliberately **not extensible**. A single style is the point.

### 12.2 `test`

A `test` block sits beside the code it tests, in any file of the package:

```ayu
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }

test "fib of small numbers" {
  assert_eq(fib(10), 55)
}

test "reads config" with Fs {          // tests declare their capabilities too
  let text = read_file("testdata/a.toml")
  assert(text.is_ok() || text.is_err())
}
```

- **Implemented:** `test "name" [with Caps] { ... }`, `assert(cond)` and
  `assert_eq(left, right)` for any type with `Eq` (showing both sides on a failure when
  the type has `Show`), and `ayu test <program> [--json] [filter]` on a file or a
  package. A normal build leaves tests out entirely. Under `ayu test` each one is exported
  as `test:<name>` and runs in a fresh instance. A test body must not produce a value.
- Assertions fail like contracts (§7.1), through a site, with no import needed.
  `assert_eq` also stores both sides in the exported globals `ayu_fail_left` and
  `ayu_fail_right`. A failure therefore reads
  `assertion failed at 4:14 in test "add": left = 5, right = 4`, followed by whatever the
  test printed. `assert` and `assert_eq` need no capability and work in any function, but
  not in contracts. `ayu test` is a debug run (§12.12), so a side whose type implements
  `Detailed` shows as its `detailed()`, and `--release` shows its `Show`.
- A test gets only the capabilities in its `with` clause. Everything else is denied by the
  test host.
- Tests that use `Spawn` run under the deterministic scheduler and support `--explore`,
  `--systematic`, `--seed` and `--schedule` (§8.5). `Clock` and `Random` are recorded and
  can be replayed.
- **Generated inputs (implemented).** `test "name" for x: T, ...` takes inputs, which
  `ayu test` makes from their types and runs the test with, 100 of them:

  ```ayu
  fn sorted(xs: Array[Int]) -> Array[Int] = xs.sort()

  test "sorting keeps the length" for xs: Array[Int] {
    assert_eq(sorted(xs).len(), xs.len())
  }

  test "sorting twice changes nothing" for xs: Array[Int] {
    assert_eq(sorted(sorted(xs)), sorted(xs))
  }
  ```

  - A type is given to a test by the prelude's `Arbitrary`: `fn arbitrary() -> Self`
    makes a value, and `fn written(self) -> String` writes it as a program would. `Int`,
    `Float`, `Float32`, `Bool`, `Char`, `String`, `Array`, `List`, `Option`, `Result` and tuples of
    two or three have it; a program writes it for its own types, from those. Not having
    it is an error at the input: ``a `for` test's inputs are made from their types, and
    P does not implement 'Arbitrary', which says how``.
  - Values are made of choices the runner gives, numbers from 0 up, and 0 makes the
    simplest value: `0`, `false`, `'a'`, `""`, `[]`, `None`. An `Int` is mostly below
    16, sometimes up to 2^32, now and then up to 2^63, either sign; a collection has about
    seven elements, at most 64.
  - When an input fails, the runner makes it as small as it can, the way Hypothesis does:
    it runs the test again with fewer choices and smaller ones, and keeps those that still
    fail. Then it shows the smallest:

    ```text
    FAIL  every array is sorted (4.4ms, 3 input(s))
          assertion failed at 15:3 in test "every array is sorted"
          for xs = [1, 0]
    ```

  - The inputs follow from the seed (`--seed`, 1 unless given), so a run fails the same
    way every time (§2, deterministic tests); another seed tries others. `--json` gives
    a `for` test's `runs` and, on a failure, its `inputs`.
  - Making a value needs no capability, and only `ayu test` gives the choices: a program
    run any other way that makes one stops (``inputs are generated only for a `for` test``).
  - A `bench` takes no inputs.
- **How work grows (implemented).** `assert_scales` fails a test when the work of a call
  grows with its input faster than declared: a quadratic loop that a lint cannot see,
  because it is spread over functions or recursion, fails in CI the day it is written.

  ```ayu
  import "std/toml"

  fn keys(n: Int) -> String = (0..n).to_list().map(fn(i: Int) -> String { "k${i} = ${i}" }).join("\n")

  test "a table of n keys is read in linear time" {
    assert_scales(GrowsLinear, from: 1000, make: keys, run: toml.parse)
  }
  ```

  ```text
  FAIL  a table of n keys is read in linear time
        assert_scales failed in test "a table of n keys is read in linear time": grows faster
        than linear: 100 -> 6,266,831 instructions, 400 -> 80,512,178, 1,600 -> more than
        532,251,091 (stopped there: linear allows no more)
  ```

  (That is std/toml before it kept its tables in a map, at `from: 100`.)
  - `assert_scales[T, U, e](growth: Growth, *, from: Int, make: fn(Int) -> T with e,
    run: fn(T) -> U with e) with e` is a prelude function: no new syntax. `make(n)` builds
    an input of size `n` and is not counted; `run` is given it, and what it does is.
    Building the input is often as slow as the work or slower, so it stays out. The input
    and `run`'s result are dropped after the count stops, so freeing them is not counted
    either.
  - `Growth` is `GrowsConstant`, `GrowsLog`, `GrowsLinear`, `GrowsNLogN` or
    `GrowsQuadratic`. Each name starts with `Grows`, as `Rounding`'s start with `Round`,
    so that they do not take a name a program wants (`Linear`).
  - **What is counted** is the instructions `run` executes, from Wasmtime's fuel: the
    same on every machine, under any load, so the assertion is never flaky. Not time,
    and not allocations (an allocation is instructions of `ayu.alloc`, which are
    counted). Only the thread that calls `assert_scales` is counted: what a task it
    spawns does is not, and waiting for one counts nothing.
  - **The rule.** It runs at `n = from`, `4n` and `16n`, giving work `w1`, `w2`, `w3`.
    The work added from `4n` to `16n` may be at most `1.5 * r` times that added from `n`
    to `4n`, plus `w1`: `w3 - w2 <= 1.5 * r * (w2 - w1) + w1`, where `r` is 0 for constant, 1 for logarithmic, 4 for linear,
    `(f(16n) - f(4n)) / (f(4n) - f(n))` with `f(x) = x ln x` for n log n (4.6 to 7 at
    the usual sizes), and 16 for quadratic. Comparing what is added, not the totals,
    cancels the work that does not grow (a call, a setup inside `run`); the added `w1`
    lets a step pass (a table that doubles, a tree one level deeper). Quadratic work at
    `16n` fails `GrowsLinear` (16 against 6), and cubic work fails `GrowsQuadratic` (64
    against 24); n log n cannot be told from linear at these sizes, nor logarithmic
    from constant.
  - **Choosing `from`.** Big enough that the work that grows is most of the work at
    `from`, and small enough that `16 * from` is quick: an input of a few hundred to a
    few thousand items. A quadratic term is caught once it is a twentieth of the
    linear one at `from`. The failure prints the counts, so a test whose numbers are
    mostly constant shows it.
  - **Stopped early.** The third size is stopped as soon as it has run more than the
    class allows, so a loop that grows much faster fails in about the time the
    allowed work takes.
  - **Where it counts.** Only `ayu test` counts, with the fuel it has for every test
    (below). `ayu run`, `ayu bench` and executables run without fuel, and there
    `assert_scales` fails, saying that this host does not count instructions; the
    playground skips a test that calls it.
  - Under `--explore` and `--systematic` the first schedule measures and the others
    pass over `assert_scales` without running `make` or `run`: the count of the calling
    thread does not depend on the schedule.
  - The imports (`ayu:scale.scale_counting`, `scale_start`, `scale_stop`) are not a
    capability and are not recorded (§12.8): like trace points they only observe, and
    `ayu caps` lists them so. A failure is a test failure like an assertion's, without
    a line and column yet: it names the test.
  - It is a measurement, not a contract: §16 leaves `complexity` contracts out, since
    they cannot be proved.
- **A test that loops forever is stopped (implemented).** Each thread of a test may run
  `--max-work N` instructions, 50,000,000,000 unless said (`ayu test --max-work N`), and
  one that runs more is stopped, and fails the test: `the test did more than
  50,000,000,000 instructions of work, and was stopped: it may loop forever (raise the
  limit with ayu test --max-work N)` (`the task` for a spawned one). The other tests run
  on.
  - Work is counted in instructions, as for `assert_scales`, so where a test stops does
    not depend on the machine or its load, and a test never fails for being slow on a
    busy one. Each thread has its own count: under the deterministic scheduler only one
    runs at a time, a thread that waits counts nothing, and a run where every thread
    waits is a deadlock (§8.5), so every test ends.
  - The default is about ten times the largest test in the repository (the YAML
    reader's long document, 5,200,000,000), which is 1 to 20 seconds of work. `--json`
    gives each test's `work`, the instructions of its own thread, to choose a limit by.
  - Counting costs every test build some speed: Wasmtime's fuel adds a count to each
    block of the code. Running every test of the repository's examples, tour, tools and
    self-hosted compiler takes about 18% longer with it. `ayu run` is not limited and
    does not count.
  - The playground stops a run or a test after 5 seconds, by ending the worker it runs
    in, says so, and starts a new worker for the next run.
- `--json` prints one line of JSON per test, after it has run: `{"test", "result"
  ("pass" or "fail"), "elapsed_ms", "output", "work"}` (the lines it printed, and the
  instructions its thread ran), with the failure's message and, for a test with
  threads, the seed or schedule that replays it. *(later)*
  An event stream like `go test -json`, with tests starting and their output as it comes.
- *(later)* **Test files**, as in Go: the tests for `fib.ayu` in `fib_test.ayu`.

  ```ayu later
  // fib_test.ayu
  test "reverse is an involution" for xs: List[Int] {   // generated inputs (above)
    assert_eq(xs.reverse().reverse(), xs)
  }
  ```

  - A file whose name ends in `_test.ayu` belongs to the same package as the files next
    to it (§13.1), so its tests can call private functions. Only test files may contain
    `test` blocks, and they may also define helper functions used by the tests.
    `ayu build`, `ayu caps` and every non-test command ignore test files completely.
  - `ayu test fib.ayu` runs the tests in `fib_test.ayu`; `ayu test` on a package runs
    the tests in all of its test files. Fixtures go in a `testdata/` directory, which the
    build ignores.
  - Why separate files: the code stays short to read, for people and for models. A change
    to tests never changes what the build depends on, so it does not invalidate the build
    cache or show up in `ayu impact` for production code (§13.4). The capability report
    (`ayu caps`) describes only what ships.
  - Until then `test` blocks stay in ordinary files, as in the examples. Once test files
    exist, a `test` block in an ordinary file becomes an error, with a fix that moves it
    into the test file.
- *(later)* External tests, like Go's `package foo_test`, that see only `pub` items, for
  checking a package's public API the way its users will.
- *(later)* Code blocks in doc comments (`///`) are run as tests too.

### 12.3 `lint`

- Built-in rules have stable codes and short names, such as `L0001 unused_variable`. Each
  rule has a default severity, and many come with an automatic fix (`lint --fix`).
- A finding can be suppressed at the item it applies to with `@allow(unused_variable)`,
  on the line before a function or a method. The suppression must name the rule: an unknown name is
  an error, so a typo cannot silently suppress nothing.
- Rules and their severities are configured in the project manifest (§12.5). A level is
  `"allow"`, `"warn"` or `"deny"`; a `deny` finding makes `ayu lint` fail. Names of rules
  this version does not know are ignored, so a manifest can name rules of later versions.
- The rules so far:

  | Code | Rule | Finds | Fix |
  |------|------|-------|-----|
  | L0001 | `unused_variable` | a `let`, `var`, `for` or pattern binding that is never read | rename it to `_x`; a struct pattern's field written alone, `x: _` |
  | L0002 | `unused_parameter` | a parameter that is never read | rename it to `_x` |
  | L0003 | `unused_function` | a private function that nothing calls | |
  | L0004 | `needless_var` | a `var` that is never assigned after its declaration | `var` → `let` |
  | L0005 | `unused_capability` | a capability in `with` that the body never uses | drop it from `with` |
  | L0006 | `n_plus_one` | a call that uses `Net`, made for each element of a collection | |
  | L0007 | `quadratic_loop` | linear work repeated in a loop: `get(i)`, `len()` or `append` on a `List`, or going through a `List`, an `Array` or `Bytes` that the loop itself makes longer (`find`, `contains`, `filter`, `map`, `reverse`, `join`, `subbytes`); one the loop's body starts again on each turn does not grow with it, and is not reported | |
  | L0008 | `http_no_body` | a body for a status that HTTP gives none (`std/http`, §13.6): `http.text(204, ...)`, whose body is not sent, and `as_is()`, which sends one anyway | |
  | L0009 | `unsafe_sql` | SQL made from text (`std/db`, §13.6): each call of `db.unsafe_sql`, which stays only with an `@allow(unsafe_sql)` that says where the text comes from | |
  | L0010 | `unread_field` | a field of a struct that nothing reads: the value put in it goes nowhere | |
  | L0011 | `timing_compare` | a signature compared with `==` or `!=` (`std/hash`, §13.6): the `bytes()` or `hex()` of an `Hmac`, written in the comparison or kept in a `let` first, where `mac.same(signature)` looks at every byte. And what a `Secret` held (`token.expose()`), compared so as it is, in a `Some`, or in a text made with it (`"Bearer " + token.expose()`), where `hash.same(a, b)` does; not in a test | |
  | L0012 | `empty_key` | a message signed with a key that is written as no bytes (`std/hash`, §13.6): `hash.hmac_sha256(Secret.new(Bytes.new()), ...)`, which anyone can sign as | |
  | L0013 | `secret_in_source` | a `Secret` made of text written in the program (`Secret.new("s3cret")`, outside a test): whoever reads the source, a build or its history has it. Read it from the settings (`std/config`) | |
  | L0014 | `regex_pattern` | a pattern written in the program as a string that `regex.compile` refuses (`std/regex`, §13.6), with what it would answer when the program runs: each is compiled by `std/regex` itself, so the two never differ. A pattern made at run time is not looked at | |
  | L0015 | `sjis_encode` | a call of `sjis.encode` (`std/sjis`, §13.6), which fails on a character that Shift_JIS does not have, `〜` as a Mac types it among them: text that people typed is written with `sjis.encode_replacing(s, sjis.look_alikes())`, which says what to write in its place. Where the error is meant, `@allow(sjis_encode)` says so | |
  | L0016 | `bytes_in_text` | a `Bytes` that is a hole of a string (`"cache/${key}"`), where the string is not given straight to `print` or `eprint`, shown by a failed `assert_eq`, or made in a `Show`: the hole is the shown form, `b"..."` (§4), which looks enough like text to pass for it in a path, a header, a key or what is hashed. Take the text with `b.decode_utf8()`, hex digits with `hash.hex(b)`, or a short view for a log with `b.preview(n)`; `b.to_string()` written out asks for the shown form and is not reported. A `Bytes` inside another value (`"${[b]}"`, a struct with one) is shown by that value's `Show` and is not seen | |
  | L0017 | `unused_value` | a statement that is only a value: a literal, a variable, or an operator on them. Usually the second line of an expression meant to go on, as `let x = 10` then `  - 3`: a line that starts with an operator other than `|>`, `.`, `&&` or `||` is a statement of its own (§3). End the line before with the operator | |

  All warn by default. A name starting with `_` is never unused. Stubs whose body has a
  hole, methods (whose signature a trait may fix), tests, exported functions and code the
  compiler derives are left alone where a rule would not make sense for them.
  `unused_capability` is the least-privilege rule: a function should ask only for what it
  needs, so that `ayu caps` and dependency budgets (§13.2) stay tight. Fixing one function
  can let its callers drop the capability too; `--fix` repeats until nothing changes.
- **`unread_field`** is for a field that was added and not followed. A derived struct
  (§4) gets a field when its source does (`struct Patch = User omit(id) partial`), and a
  function that takes a `Patch` apart field by field (to make the `set` of an `update`,
  §13.6) goes on compiling without it: what the caller put in the field is dropped, and
  nothing else says so. The same finding on a struct read from JSON or from a row is
  data that is taken in and not used, which is best not taken in.
  - A read is `x.field` anywhere in the program, its tests and its packages, a struct
    pattern that binds or matches the field (not one that leaves it out with `field: _`,
    which says it is not needed), and what a `derives` writes: `Show`, `Eq`, `Ord` and `ToJson` read every field, so a
    struct that derives one of them is never reported; `FromJson` reads none. A derived
    struct's `from` reads its source's fields only if the program calls it.
  - It is reported at the field, or at the struct when the struct is derived and the
    field is written in its source (one finding for the struct, naming each).
  - Left alone: a `pub` struct (another package may read it), a struct of another
    package, a struct the program never makes (one that is only the source of derived
    structs has no value in its fields), and a field whose name starts with `_`. `@allow` goes before a function, so
    this rule is turned off only for the whole project, in `ayu.toml`.
  - It says that no code reads the field, not that every function that should read it
    does: a field read in one place and forgotten in another is not found. A struct
    pattern (§5), which must name each field, finds that one at compile time.
- **Performance rules** read cost from what the compiler already knows, without running
  the program. Capabilities say which calls reach the network: `n_plus_one` reports a
  call to a function that needs `Net` in the body of a `for` over a list, an array, a
  map or a range, and `map`, `filter`, `fold` and the like given a function that needs
  `Net`, since each makes one round trip per element where one request for all of
  them might do. `while` loops and `for` over channels are left alone, as reading a
  connection or serving one request per iteration is what they are for. Types say which
  operations take linear time: `quadratic_loop` reports `get(i)`, `len()` and `append` on
  a `List` inside any loop, and suggests an `Array`, a `len()` computed once, or `Cons`
  with one `reverse()` (`s = s + ...` on a `String` is not one of them: it adds to the
  string where it is, §9). It also reports work on what the loop itself makes
  longer, whatever the loop is over: a variable that is set to something made from itself
  (`fields = Cons(f, fields)`, `out = out.push(c)`) grows with the turns, so
  `fields.find(...)` to refuse a key written twice, `seen.reverse()`, or
  `out = out.subbytes(0, n)` in the same loop takes quadratic time; the fix is a `Map`
  beside the list, or doing it once after the loop. (This is how `std/yaml` and
  `std/toml` once took seconds for a file of a few thousand keys.) What is under a
  `return` runs once and is not reported. These are hints, not
  proofs (a loop may run only a few times), so they warn, and `@allow` keeps a case that
  is known to be small, with a comment saying why. `ayu run --profile` measures each
  finding in the run and reports the ones that actually cost (§12.7).
- **The standard packages** (§13.6) are linted by their import path: `ayu lint std/yaml`.
  A file of one cannot be linted as a program of its own, as `ayu lint src/std/yaml/yaml.ayu`:
  in the compiler it is a package that a program imports, its names qualified
  (`std/yaml.read`), so its `read` does not clash with the builtin as a program's would.
  `ayu lint std/yaml` lints the package as the compiler compiles it for a program that
  imports it, from the files built into the compiler, and names them by their paths in
  the compiler's source (`src/std/yaml/yaml.ayu`); `--fix` is refused, as the fix belongs
  there. A project's own directory `std` cannot be imported, so `std/...` always names a
  standard package. As for any package, a generic function is linted through its
  instances, and a package imported alone has none: a generic function is not linted,
  and a private function that only generic ones call is reported by `unused_function`.

### 12.4 Extensions (extending `lint` and `test`) *(later)*

The toolchain's extensions are not the plugins a program loads while it runs (§10.7): an
extension runs inside `ayu lint` or `ayu test` on the source, a plugin inside the program
on its data. They share the machinery of §10.7 and not the name.

- An extension is a Wasm module run by the toolchain inside a sandbox. Extensions are
  usually written in Ayu, but any language that compiles to Wasm works.
- The toolchain calls extensions through a versioned API:
  - **Lint extensions** receive the typed syntax tree and symbol table of one module,
    through a read-only query interface. They return findings in the shape of
    `lint --json` (§12).
  - **Test extensions** can register custom assertions and input generators. They can
    also act as reporters that read `test --json`, for example to produce JUnit XML or
    coverage output.
- **Extensions get capabilities through the effect system (§6.1).** A lint extension is a
  pure function, so it cannot touch the filesystem, the network or the clock. An
  extension that needs a capability must declare it, and the user must grant it in the
  manifest. Running a third-party lint extension is therefore safe by construction.
- This plays the same role as Go's `go/analysis` analyzers, Clippy lints or ESLint
  plugins, but extensions are sandboxed and their capabilities are visible.
- They are loaded as a program's plugins are (§10.7), with the same grants, limits and
  signatures; the toolchain defines their interfaces.

### 12.5 Project manifest

`ayu.toml`:

```toml
[package]
name = "example"
version = "0.1.0"
ayu = "0.1"       # the language version the package is written for (§13.7)

[lint]
unused_variable = "deny"
n_plus_one = "allow"
```

- `[package]` names the package; the file marks the project's root, which imports are
  relative to (§13.1). Its `ayu` is the language version (§13.7): `ayu get` writes it into
  an `ayu.toml` it creates, and a manifest without it is compiled as the oldest version
  the compiler supports, with a warning.
- `[lint]` sets each rule's level (§12.3). A rule is named as in reports and `@allow`
  (`unused_variable`); `unused-variable`, as reports wrote it before, is the same rule.
- `[standards]` names the versions of outside standards that what the program writes
  follows (§13.8): `otel = "1.45"`.
- `[experimental]` turns on features that are not settled (§13.9).
- `[dependencies]` and the capability budgets of dependencies are §13.2's; `ayu get`
  writes them.
- `[net]` says where the network goes: the peers the program may listen on and connect
  to (`src/peers.rs`). `Net` (§6.1) says that a function may use the network; `[net]`
  says with whom, which a type cannot, since a host name usually comes from settings at
  run time:

  ```toml
  [net]
  listen  = [":8080", "127.0.0.1:9000"]
  connect = [
    "db.internal:5432",
    "api.stripe.com:443",
    "*.internal:443",      # one label: a.internal, not a.b.internal
  ]
  ```

  - **A peer** is a host and a port, and the port is required. The host is a name, an
    IPv4 address or an IPv6 address in brackets (`[::1]:8080`); `*.` and a name matches
    exactly one more leading label. A `listen` peer may leave the host out (`:8080`,
    every address of the machine), and its port may be 0 (a port the system chooses,
    `listen(0)`). A mistake (no port, `::1:8080` without brackets, `*` inside a name, a
    key other than `listen` and `connect`) fails `ayu check`, `ayu build` and `ayu run`,
    with its line. A list may span lines.
  - **What is matched** is the host as the program wrote it, before any name is
    resolved: the URL's host for the HTTP client (§13.6), each `host` and `hostaddr` of
    a database's URL (§6.1, `Db`; the port is 5432 unless the URL says), the address
    given to `listen_on` (`listen(port)` is `127.0.0.1`). Names are matched without
    regard to case and to a final dot; addresses as addresses (`[0:0::1]` is `[::1]`).
    A name never matches an address and an address never matches a name, so a program
    that calls `http://10.0.0.5/` lists `"10.0.0.5:80"`, and `localhost` is not
    `127.0.0.1`. What a name resolves to is not checked: `[net]` says whom the program
    names, and DNS whom the name is.
  - **The host refuses** any other listen or connect before anything is resolved, bound
    or sent, with an error that names the host and port and the key to add it under,
    and only those (never a URL's path or query, or a database's URL):
    - an HTTP call is `Connect` (§13.6): `[net] in ayu.toml does not list
      localhost:8080 to connect to: add "localhost:8080" to its connect list to allow
      it`;
    - each redirect it would follow is checked too, and one to a peer `connect` does
      not list is `Redirect`: `a 302 from api.internal is to evil.example:443, which
      [net] in ayu.toml does not list: add "evil.example:443" to its connect list to
      follow it`;
    - a database pool's `open` is `db.Connect` (§6.1, §13.6), with the same words after
      `the database could not be reached: `; a Unix socket is not the network, and is
      not held to it;
    - `listen` and `listen_on` give it as their error (and so `http.serve` and
      `Server.run`): `[net] in ayu.toml does not list 0.0.0.0:9000 to listen on: add
      "0.0.0.0:9000" (or ":9000", every address) to its listen list to allow it`.
    - A refusal is permanent, but it shares `Connect` (and `db.Connect`) with a server
      that is down, which a caller may retry. A retry loop gets the same refusal each
      time until it gives up; the message, not the variant, tells the two apart.
      *(later)* A variant of its own, if retry code needs to tell.
  - **`ayu test` is not held to `[net]`**: tests call servers of their own on this
    machine. `run`, replays and executables are.
  - **A program without `[net]` is not limited**, as before. With it, a key left out is
    an empty list: a server that writes only `connect` listens nowhere.
  - **The limits travel in the module.** The compiler writes `[net]` into the module as
    the custom section `ayu:net`, a line `listen <peer>` or `connect <peer>` for each,
    so whatever runs the module reads them from it: `ayu run`, an executable from
    `ayu build --exe`, which keeps the `ayu:` sections and needs no `ayu.toml` beside
    it (§12.9), and a replay. A plain `.wasm` from `ayu build` carries the section too,
    but only Ayu's host reads it: another wasi-threads host, greent on its own, and the
    page runtime of `--target web` do not hold the program to it. A section that does not
    read is an error, not a program without limits. `ayu test` does not hold the
    program to `[net]`: its builds make no HTTP calls (§13.6) and listen where a test
    says.
  - **Record and replay** (§12.8). The check is part of the call, so a refused call is
    recorded as the error it gave, and a replay gives that error back without the
    network and without checking again: a replay does what the recorded run did.
  - **Dependencies** (§13.2) get the same keys in their entry; their lists are checked
    against the program's when it is built, and each call is held to the lists of the
    module whose code makes it.
  - **Each module held to its own lists.** A module the project lists whose entry gives
    it `connect` or `listen`, or grants it `Net` (whose `listen` is then none), has
    lists of its own; a key its entry leaves out is the program's. With `[net]`, the
    host holds every listen and connect to the lists of the code that makes the call:
    - **Whose code a call is**: that of the innermost frame on its task's stack that is
      the program's (any of its own packages) or a listed module's (any package of the
      module). The standard packages, the prelude and the modules the project does not
      list itself are no one's: they run for whoever called them, as a module the
      project does not list runs inside the budget of the one that uses it (§13.2).
      So a module's function that calls `std/http` makes a call of the module's. A
      closure is the code of the package that wrote it, wherever it runs: a module's
      closure that the prelude's `fold_chunks` runs is the module's, and the program's
      closure that a module calls is the program's. A task's stack starts with what it
      runs, so `spawn dep.get(url)` is the module's. A std function passed as a value
      is std's code, and counts for whoever calls it. A stack with none of these frames
      is the program's.
    - **The refusal names the module** and its list:
      `github.com/example/pay may not connect to db.internal:5432: its connect in
      ayu.toml is ("api.stripe.com:443"); add "db.internal:5432" to the connect list
      of its entry (and of [net]) to allow it`; a redirect, `a 302 from
      api.stripe.com is to evil.example:443, where github.com/example/pay may not
      connect: ...`; a listen, `github.com/example/srv may not listen on
      0.0.0.0:9000: its listen in ayu.toml is (none); ...`. It is the call's error, as
      the program's refusal is, and recorded and replayed the same way.
    - **How the host tells.** The compiler knows each function's package, and writes
      into the module which function is whose: the custom section `ayu:owners`, a line
      `<owner> <function name>` for each function of the program (`.`) or of a listed
      module (its path), by the name the module's name section gives it, which every
      runtime's frames carry (an index is the layout of the module that runs, which is
      the host's). The modules' lists follow the
      program's in `ayu:net` (and `ayu:fs`), each after a line `module <path>`. Only
      when a module has lists of its own does the host read a call's stack, and only in
      a `Net` or `Fs` call: code that does not make one pays nothing.
    - **What keeps the frames honest.** A frame the stack lost would make a module's
      call the program's, so: the compiler does not expand one owner's function in
      place inside another's; it emits no tail calls (`return_call`), and should it
      ever, none from one owner's function to another's; the host compiles a module
      with owners without the engine's own inlining (greent's `GREENT_INLINING` is
      off for it, and ahead of time for an executable it is off anyway), since an
      inlined function's frame is not in a backtrace; and it refuses to run a module
      whose `ayu:owners` names a function its name section does not name exactly once
      (its names stripped or changed), rather than take every call for the
      program's. Every build keeps the name section, `--no-trace` and `--exe` too.
      A task's first frame is what it runs, so a module's closure that a program's
      task runs on a fresh fiber, or that the host calls back, still shows.
    - **Old modules.** A module built before modules had lists of their own carries the
      program's alone, and its host holds every call to them, as before. A runner from
      before them refuses a module that has them: its `ayu:net` has a `module` line it
      does not read, and an executable's payload a flag it does not know (§12.9, flag
      16).
    - **Without `[net]`** nothing is limited, a module's entry included: its lists are
      checked against the program's when it is built, and held when it runs, only under
      the program's `[net]`.
  - **`ayu caps`** shows, for each function with `Net`, whether it reaches a listen, a
    connect or both (`with Net (connect)`; `"net": ["connect"]` with `--json`), from
    the imports it can reach through its calls, spawns and closures, and ends with the
    program's lists, each listed module's own under them (`"modules"`, by path, with
    `--json`) (§12).
  - Not held to it: what the host does for itself, outside the program's calls (the
    admin server of §12.9, the export of a trace to `OTEL_EXPORTER_OTLP_ENDPOINT`).
    The HTTP client has no proxy setting, so there is no other way out to check. Plugins
    (§10.7) keep their own grants. *(later)* The rest of §16, "Where the network goes".
- `[process]` says which other programs the program may run (`src/procs.rs`, the host's
  side in `src/runtime/process.rs`). It is to
  `Process` (§6.1) what `[fs]` is to `Fs`, with one difference: **without it, nothing
  runs**. A program that may start any command can do anything its user can, so the
  list is never implied:

  ```toml
  [process]
  run = ["git", "gh", "/usr/bin/ssh"]
  ```

  - **A name is looked up in `PATH`** when the program runs it, and a path is taken as
    it is. The list holds names or paths, never a pattern: `run = ["*"]` is an error.
  - **A program runs as itself, never through a shell**: `process.run(Command.new("git",
    ["log", "--oneline"]))` passes its arguments as they are, so no argument is split or
    expanded and none can inject a command. To run a shell line, list `sh` and run it,
    where a review sees it.
  - **A run that the list does not allow fails**, as `[net]`'s does: `[process] in
    ayu.toml does not list "curl": add it to run`. A dependency runs only what its entry
    in `[dependencies]` grants (`process = ["git"]`, §13.2), and only what the program's
    list holds too.
  - **The environment is not passed down.** The child gets `PATH`, `HOME`, `USER`,
    `LANG`, `LC_*`, `TERM` and `TMPDIR`, and what the command sets
    (`.env("GIT_DIR", dir)`): an API key in the program's environment does not reach a
    program it runs unless the code hands it over, where a review sees it. Its working
    directory is the program's, or `.dir(path)`, which `[fs]` must allow.
  - **The API** (`std/process`): `Command.new(program, args)`, with `.env(k, v)`,
    `.dir(path)` and `.stdin(bytes)`; `process.run(cmd) -> Result[Output, String]`, which
    waits and gives the exit status, standard output and standard error (as `Bytes`,
    with `.stdout_text()` and `.stderr_text()`); and `process.status(cmd)`, which lets
    the child use the program's own standard input, output and error (an editor, a
    pager) and gives its exit status. A status is the exit code, or 128 and the signal
    that ended the child, as a shell says. Only `std/process` calls the builtins beneath
    it, `process_run` and `process_take`. The call waits in the task that made it, as a
    read of a file does: on greent the other tasks go on (§8.4).
    A cancelled task (§8.2) or a deadline (`school(deadline:)`) ends the child: SIGTERM,
    and after the grace period SIGKILL. *(later)* A child whose output is read as it
    comes, and pipes between children.
  - **A recording keeps each run** (`process.run`): the command, the environment it was
    given (values of the variables named in `AYU_RECORD_REDACT` redacted, §12.8), what
    it was given on standard input, the status and the output. A replay answers from it
    and runs nothing.
  - **Under `ayu test`** a program is run only when the test is given `Process`, and the
    test is never cached (§13.5). *(later)* A fake for a command in a test.
  - `ayu caps` lists the functions that use `Process`. *(later)* It lists `[process]`
    too, and a hot swap (§12.9) whose list grows asks as one whose `[net]` grows does.
    In a browser there is no `Process`.
- `[fs]` says where the files are: the directories the program may read and write
  (`src/dirs.rs`). It is to `Fs` what `[net]` is to `Net`: `Fs` (§6.1) says that a
  function may touch files, and `[fs]` says which, which a type cannot, since a path
  usually comes from settings or arguments at run time:

  ```toml
  [fs]
  read  = ["data", "/etc/ssl/certs"]
  write = ["out", "/tmp/app"]      # write implies read
  ```

  - **A directory** is absolute, or relative to the directory the program starts in
    (the current directory when it starts, as Deno's `--allow-read=./data` is; not the
    project's root, which an executable does not have). The host makes each one
    absolute and canonical once, as the run starts. A listed directory that is not
    there stops the start, naming it: `[fs] in ayu.toml lists "data" under read, but
    there is no such directory in /srv/app, the directory the program starts in: No
    such file or directory (os error 2)`. A directory under `write` may be read too. A
    mistake (a key other than `read` and `write`, an empty string, a list that is not
    one of strings) fails `ayu check`, `ayu build` and `ayu run`, with its line.
  - **Every `Fs` builtin is checked** right before it touches the file: for reading,
    `fs_read` (`read_file`), `file_exists`, `fs_list` (`read_dir`), `fs_stat`
    (`file_size`, and the start of `fold_chunks` and `fold_range`), `fs_chunk` (each
    piece of a fold) and `fs_range` (`read_range`); for writing, `fs_write`
    (`write_file`) and `fs_create` (`write_chunks`), whose new file goes beside the
    target's canonical path, in the same directory. `fs_append` and `fs_commit` write
    only to the new file of a checked `fs_create`, by its handle. There is no removing
    or renaming builtin. A refusal is the call's ordinary error, an `Err` the program
    handles, never a trap, and the same on greent, on OS threads and in an executable:
    `data/../secret.txt is outside [fs] read (data, /etc/ssl/certs) and write (out,
    /tmp/app)`, or for a write `data/new.txt is outside [fs] write (out, /tmp/app)`.
    `file_exists`, which has no error to give, is `false` for a path outside.
  - **What is checked** is where the path leads, not how it is written: the host makes
    it canonical, with `..` and every symbolic link resolved (for a file that is not
    there yet, the nearest directory above it that is, with the names below it), and it
    is inside a listed directory only by whole components, so `/data2` is not inside
    `/data`. A link inside a listed directory that points outside is refused, and so is
    a link that leads nowhere, which a write would follow out. The call then opens the
    canonical path, and on Unix without following a link at its end (`O_NOFOLLOW`), so a
    link put there after the check fails the open. *What is not caught*: a directory on
    the way swapped for a link between the check and the open (a race against another
    process that can write inside the listed directory); closing it needs opening
    beneath a directory (`openat2` with `RESOLVE_BENEATH` on Linux), which is not
    portable. `read_dir` of a directory swapped the same way is not caught either.
  - **`ayu test` is not held to `[fs]`**: tests make and read files of their own.
    `run`, replays and executables are.
  - **A program without `[fs]` is not limited**, as before. With it, a key left out is
    an empty list, and an empty list allows nothing: `[fs]` with `read = []` alone
    reads and writes no file (`secret.txt is outside [fs] read (none)`).
  - **The limits travel in the module**, as `[net]`'s do: the custom section `ayu:fs`,
    a line `read <dir>` or `write <dir>` for each, as written, so an executable holds
    them with no `ayu.toml` beside it (flag 8 of its payload and `fs=1` of the runner,
    §12.9), its relative directories being those of where it starts. A plain `.wasm`
    carries the section, but only Ayu's host reads it; the page runtime of `--target
    web` has no files.
  - **Record and replay** (§12.8). The check is part of the call, so a refusal is
    recorded as the error it gave, and a replay gives it back. A replay touches no file,
    so it neither makes the directories canonical nor checks them again: it replays
    where they are not.
  - **Capabilities.** `[fs]` narrows `Fs`, and does not replace it: a function still
    needs `Fs` to call any of these.
  - **Dependencies** (§13.2) get `read` and `write` in their entry; their lists are
    checked against the program's when it is built, and each call is held to the lists
    of the module whose code makes it, by the rule of `[net]` above ("Each module held
    to its own lists"): a module whose entry gives it `read` or `write` has lists of its
    own, a key it leaves out being the program's. The refusal names the module:
    `data/x.csv is outside github.com/example/csv's read (data/in) and write (out) in
    ayu.toml`. A module's directories are made canonical as the run starts, as the
    program's are, and one that is not there stops the start: `ayu.toml gives
    github.com/example/csv read "data/in", but there is no such directory in /srv/app,
    the directory the program starts in: ...`. Without `[fs]` nothing is limited.
  - **`ayu caps`** ends with the program's lists, and each listed module's own under
    them (§12).
  - This is not `ayu run --allow` (§16, "Decided against"): the directories are part of
    the project, reviewed in its diff, and say what the types cannot.
- `[record]` sets what `ayu run --record` keeps (§12.8). `max_blob` is how many bytes of
  each file read in pieces (§6.1), and of each HTTP body (§13.6, "Bodies in pieces", the
  client's and the server's), a recording keeps beside it; past them a piece is kept
  by its hash and length only, and a replay that reaches it asks for the bytes. A size in
  bytes, or a string with `B`, `KiB`, `MiB` or `GiB`; `0` keeps only hashes, and
  `"none"` keeps everything. Without it, 16 MiB. A mistake fails `ayu run --record`, with
  its line.

  ```toml
  [record]
  max_blob = "64MiB"
  ```

- *(later)* `[extensions]`, the toolchain's extensions (§12.4), each with its path and its
  grant:

  ```toml
  [extensions]
  team_rules = { path = "tools/team_rules.wasm" }
  http_mock  = { path = "tools/http_mock.wasm", grant = ["Net"] }
  ```

### 12.6 Language server

`ayu lsp` speaks the Language Server Protocol over stdio. It answers from the compiler's
front end, so it reports the same errors as `check` and the same findings as `lint`.

- **Diagnostics** when a file is opened, changed or saved: the compiler's error, or, when
  there is none, the linter's findings as warnings (a rule set to `deny` is an error),
  each with its rule's code. A file in a module (an `ayu.toml` is in its directory or
  above) is checked with the other files of its directory, which are one package, and an
  error in another file is reported on that file. A file elsewhere is checked alone.
- **Go to definition** and **find references**, for functions, methods, variables,
  parameters, types, variants and struct fields. A call is followed to the function the
  type checker chose, so `a.len()` goes to the `len` of `a`'s type, and a field read, a
  struct literal or a struct pattern to the field of its struct (`p.x` and `q.x` are
  two fields when `p` and `q` are of two types); a type or a variant is found by its
  name.
- **Hover**: a function's signature as the compiler reads it, with its capabilities
  (`with Net`) and its `requires` and `ensures`; a type's declaration; the line that
  declares a variable, and the type the checker gave it (`xs: Array[Int]`), which the
  source seldom writes; a field with its struct (`Q.x: Int`); and the comment written
  above the declaration. A function of a
  standard package shows its signature (its source is inside the compiler, so there is
  no file to go to). A variable of a generic function has a type for each use of the
  function, so none is shown. Inside a closure, its parameters and its own variables are
  found like any others, and a variable it captures leads to the declaration outside.
- **Symbols** of a file and of the program: functions, methods, tests, structs, enums
  and their variants, traits and capabilities.
- **Completion**, from the last text of the program that checked (what is being written
  seldom does): after `x.` the fields and methods of `x`'s type (a built-in type's too,
  `s.split`), the public functions and types of the package imported as `x`, or the
  variants and associated functions of the type `X`; after `with`, the capabilities;
  elsewhere the locals declared above, nearest first, the program's functions and types,
  the prelude's functions (`read_line`, `log_info`) and those the compiler builds in
  (`print`, `assert`), and the keywords. A function that
  needs a capability the enclosing function does not have is not offered: it could not
  be called there.
- **Rename**: every place find references gives, changed at once, and only if the program
  checks before and after: a new name that clashes with another is refused, with the
  error it would cause. The new name must be a name of the same kind (§3: a lower-case
  first letter for a function or a variable, an upper-case one for a type or a variant),
  and not a reserved word. A field written alone in braces (`P { x }`) names a field and
  a variable at once, so renaming one keeps the other (`P { left: x }`). A name declared
  inside the compiler (`print`, a standard package's) is not renamed.
- **Formatting**: the file as `ayu fmt` (§12) would write it, unsaved text included.
- **Signature help**: inside a call, the signature of the function, the method or the
  package's function called, with the argument being written marked (a method's `self`
  is not one).
- **Semantic tokens**: what each name is, for the editor's colours: a parameter or a
  local, a field or a method, a function, a package, a type, a variant or a capability,
  and where a name is declared. A grammar sees only how the text looks; these come from
  the last analysis that checked.
- **Inlay hints**: `: Type` after a variable whose type the source does not write (a
  `let` without one, a closure's parameter, a name a pattern binds), while the file
  checks.
- **Quick fixes**: the fixes of the linter's findings (those `lint --fix` applies, §12.3)
  as code actions on their lines, while the text they were found in is current.

A file open in the editor is checked as the editor holds it, saved or not, and the other
files of its program as they are on disk. Changes that come while a check runs are
checked once, at the last of them; when the editor closes a file, the disk's text counts
again.

Not yet:

- the type of any expression on hover *(later)*
- typed holes (§7.3): hovering `?name` shows the expected type, the allowed effects and
  the bindings in scope, and a code action asks `fill` to fill it in *(later)*

**In Vim and Neovim.** `editors/vim` gives `.ayu` files their filetype, colours and
indentation, and Neovim (0.11 and later) the server with `vim.lsp.enable('ayu')`; Vim
starts it through an LSP plugin. Its README says how to install it.

**In Claude Code.** The repository is a plugin marketplace with one plugin, `ayu`, which
starts `ayu lsp` for `.ayu` files. With `ayu` on the `PATH`:

```text
/plugin marketplace add azihsoyn/ayu-lang
/plugin install ayu@ayu-lang
```

Claude then gets the compiler's errors after each edit of an Ayu file, and can ask where
a name is defined and where it is used instead of searching the text. The plugin is the
files under `editors/claude-code`; another editor starts the same command:

```json
{
  "ayu": {
    "command": "ayu",
    "args": ["lsp"],
    "extensionToLanguage": { ".ayu": "ayu" }
  }
}
```

For AI agents without an editor, the same knowledge is in `ayu mcp` (§12.10) and
`check --json`; `ayu query` *(later)*.

### 12.7 Tracing and profiling

Tracing is part of the toolchain, not a library to set up. Any program can be traced
without changing its source, and the output is OpenTelemetry.

```text
ayu run app.ayu --trace                     # writes trace.json; open it in Perfetto
ayu run app.ayu --profile                   # time per function, as a flame graph
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318 ayu run app.ayu   # send to a collector
```

**Trace points.**

- The compiler places a trace point at the entry and exit of every function, and
  around every `spawn`. A function span is named after the function (with type arguments,
  such as `length[Int]`) and carries `code.function`, `code.filepath` and `code.lineno`.
  Argument values are not recorded, so traces do not leak data by default.
- Names and source locations are stored in the module, like contract sites (§7.1), with
  kind `fn`. At run time a trace point passes only a small integer.
- A trace point first reads the exported global `ayu_trace`, and calls the host only if it
  is non-zero (and the program has not turned tracing off, below). Tracing is off unless
  the host turns it on, so an untraced run pays one global read and one branch at each
  entry and exit. Measured in V8 with optimized code, that is
  about 1 ns per call. Only very small functions notice it: a recursive `fib`, whose body is
  a few instructions, runs about 2-3 times slower, partly because the checks stop V8 from
  inlining it. Under Wasmtime the checks themselves are free, but the call they guard
  is not, even though it is never made: a host call at a function's entry slows a
  recursive `fib` by about 45% (126 ms to 182 ms for `fib(38)`), and neither keeping
  the flag in a local, a wrapper function, nor a second copy of the body avoids it.
  So `ayu run` builds without trace points unless it traces (`--trace`, `--profile`,
  an OTLP endpoint) or records (for `ayu replay --trace`). `ayu build` keeps them, so
  a deployed module can be traced by turning `ayu_trace` on; `ayu build --no-trace`
  removes them.
  A module without trace points also has the body of a small function of numbers in
  place of each call of it: a function whose parameters and result are `Int`, `Float`,
  `Bool` or `Char`, and whose body only compares them, chooses, adds, subtracts,
  multiplies, and uses the operations that are one instruction (those on bits, the
  `wrapping_` ones, conversions, `sqrt`): `Int.compare`, which a `Map[Int, V]` calls at
  every node of a lookup, a hash table's `slot.bit_and(4294967295) - 1`, or a rotation
  written with two shifts. Wasmtime does not inline calls within a module. Such a body
  allocates nothing and counts no reference, and where it can fail (an overflow, `-x`
  of the least `Int`, a shift by more than 63) it fails at the same place with the same
  message (`tests/inline_arith.rs`), so
  the expansion cannot be observed; with trace points every call is a span, and stays
  a call. A check that returns a `Result` or an `Option` is expanded the same way when
  each way through it ends in a constructor or a call (`if d >= 0 && d <= 9 { Ok(d) }
  else { Err("not a digit") }`): the caller then tests a tag it can see being set
  (§9), and where the caller takes the result apart with a `match` or a `?`, a way
  through the body that ends in a constructor goes straight to that variant's arm,
  with no tag made and then tested. What makes the `Err` stays a call, so an error's provenance (§5) is the same. So is a
  small function that returns one from a body of variables, `?`, arithmetic, calls and
  constructors (`let x = digit(a)?; let y = digit(b)?; Ok(x * 10 + y)`, up to 64 nodes
  of the typed program), and the calls of such functions inside it, three deep at most;
  a function is not expanded inside itself. Its variables are the caller's locals, empty
  each time and dropped on each way out, and a `?` in it passes the error on with the
  place it has in its own function. A function of numbers whose body divides, calls
  other functions or is statements is expanded too, under the same limits, when its
  variables are numbers as well and it does not call itself (`a / b`, `let x =
  digit(a); if x < 0 { return -1 }; ...; x * 10 + y`); a division by 0 fails where it
  is written, with the same message, as an overflow does:
  its body goes in a block that takes its value, and a `return` in it branches to the
  end of that block with its value, not out of the caller (`tests/inline_return.rs`).
  Results written that way, with `-1` for an error, took 3.5 ms for what `results` in
  `bench/` does with `Result` in 2.5 ms, which was expanded; now 2.8 ms. A function
  that calls itself stays a call: expanded into itself, `fib` only grew, and ran 12%
  slower.
- *(later)* `trace "load users" { ... }` is an expression that opens a
  span around a block, with optional attributes. Very small functions can opt out with an
  attribute, and a lint rule suggests it when their spans dominate a profile.

**Not a capability.** Trace points only observe. The host functions they call take
integers and return nothing, and cannot change the program's results. That is why pure
functions can be traced and no `with` clause is needed. They are imported from the module
`ayu:trace`, which `ayu caps` lists apart from capabilities, as observability. Turning
tracing on and off is different: it decides what leaves the process, so it needs `Log`
(below). Under the
deterministic scheduler (§8.5), timestamps are virtual, so a replayed run produces the
same trace.

**Following work across tasks.**

- A spawned task's first span is a child of the span that spawned it, and `Task.join` and
  the ends of schools are recorded. One request can therefore be followed through every task it
  starts.
- **Implemented so far:** spans in spawned tasks, with the thread id on every span. The
  Chrome trace has one track per thread (`main`, `task 1`, ...) and an arrow from each
  `spawn` to the task's first span. OTLP spans carry a `thread.id` attribute and the
  cross-thread parent. In `--profile`, self time subtracts only children on the same
  thread, and folded stacks run through the spawning stack (`main;fan;work;leaf`). A task
  that fails ends its spans when it fails, with the failure. Recording `join` and the ends
  of schools comes later.
- On an M:N host such as greent, the host adds what only it knows: the OS thread each span
  ran on, and how long the task was parked (waiting on a channel, a lock or I/O).
- A call of `std/http`'s client is a span of kind `CLIENT`, and its request carries the
  W3C `traceparent` header that names it (§13.6, "The client"). *(later)* The server
  reading the `traceparent` that comes with a request; a host that invokes an exported
  function passing in a parent context.

**Outputs.**

- `--trace` writes the Chrome trace event format, which Perfetto and `chrome://tracing`
  open directly. `--trace=out.json` chooses the file.
- With the standard OpenTelemetry environment variables (`OTEL_EXPORTER_OTLP_ENDPOINT`,
  `OTEL_SERVICE_NAME`, ...), the runner exports spans over OTLP, when the run ends.
  `OTEL_TRACES_SAMPLER` sets the share of traces kept at the start: `always_off` none,
  `traceidratio` (or `parentbased_traceidratio`) `OTEL_TRACES_SAMPLER_ARG` of them, and
  anything else all. *(later)* Exporting a long run's spans while it runs, in batches.
- `--profile` aggregates spans into time per function. It prints the slowest call paths
  and writes a flame graph (folded stacks, which most profilers import).
- **Performance hints.** After the profile, `ayu run --profile` lints the program and
  measures each performance finding (§12.3) in the run: how many times the callee ran
  inside each call of the function the pattern is in (at any depth, so the closure
  `map` calls counts; a nested call of the function is measured for itself), and how
  long those calls took. A host call, which has no span of its own, is
  measured by the function's self time. Findings are listed with what they cost, most
  first; those under 1% of the run are only counted, and those that never ran are left
  out. So a rule that reads code says where a cost could be, and the trace says which
  of those places cost something in this run:

  ```text
  performance hints (lint rules that found these, with what this run spent on them):
    main.ayu:4:15: [L0007 quadratic_loop] 'list_len' ran 3001 times inside 1 call of 'sum' (at most 3001 in one), 62.142ms, 58% of the run
      `len()` on a List walks all of it, on every iteration; compute it once before the loop, or use an Array
  ```

  Not yet: hints for recordings (`ayu replay`, which has the module but not the
  source), and for traces exported over OTLP.
- *(later)* `ayu test --trace` records one trace per test.
- *(later)* Metrics: allocated bytes, reference count traffic, contract checks per site, and
  time spent parked.

**Sampling profilers and eBPF.** Trace points are for spans: they know Ayu's semantics
(which call spawned which task, which contract failed). For finding where time goes,
sampling costs nothing until it is used, so Ayu also works with external profilers:

- Every module has a name section, so any tool that reads it (Wasmtime backtraces, browser
  devtools, debuggers) shows Ayu names such as `length[Int]`. Imports are named
  `ayu:stdio.print`, and helper functions `ayu.alloc` and `<name>.body`. Trap messages use
  these names too: `call stack exhausted in deep x16351 <- main`.
- `ayu run --perf-map` makes Wasmtime write `/tmp/perf-<pid>.map`, which maps compiled code
  to those names. `perf` on Linux, samply on macOS and Linux, and eBPF-based continuous
  profilers (Parca, Pyroscope) read it, so samples are attributed to Ayu functions
  without rebuilding.
- *(later, in greent)* The M:N host exposes USDT probes for fiber events: spawn, park and
  unpark (with the reason), and migration between OS threads. bpftrace and other eBPF tools
  can then observe scheduling in production with no cost while nothing is attached. The
  probes carry the same span ids as the trace points, so the two views can be joined.

**Hosts.** The bundled runner and greent implement `ayu:trace`. Any other host can supply
functions that do nothing, or the module can be built with `--no-trace`.

#### Following OpenTelemetry's versions *(implemented, but the weekly check)*

OpenTelemetry changes under a program that exports to it. Its wire protocol, OTLP v1,
only grows (a reader ignores a field it does not know). The names of its semantic
conventions are renamed: `http.method` became `http.request.method`, and the `code.*`
attributes Ayu writes today (`code.filepath`, `code.function`, `code.lineno`) have newer
names. A rename breaks every dashboard, alert and query that used the old name, and
nothing fails when it happens: the data just stops matching. So Ayu follows new versions
of OpenTelemetry, but never changes what an exporting program sends without being asked.

- **One version, written down.** Every export names the version of the semantic
  conventions it follows in OTLP's `schemaUrl`, on its resource and its scope. A collector that knows the schema can then translate between versions
  (OpenTelemetry publishes each version's renames as a schema file for this).
- **One table of names.** Every attribute and span name Ayu writes comes from one table
  in the compiler and the runner, with the version each name is from. A test fails on a
  name written anywhere else, so a name cannot change by accident.
- **Exports are snapshots.** The OTLP that fixed programs export (a request, a client
  call, a failed task) is compared with a file kept in the repository, so any change of
  a name or a shape shows in a pull request's diff, where a reviewer sees it.
- **The program says which version it writes**, in `ayu.toml`, apart from the language's
  version (§13.8): `[standards] otel = "1.45"`. What it sends is decided when it is
  built, so it is known before it runs; no environment variable changes it. A new
  version of the conventions comes to Ayu in a patch release, as one more version the
  compiler writes; a program that names its version keeps writing it until it names
  another.
- **Moving takes a release of the program, not a flag day.** While dashboards are moved,
  `otel = { version = "1.45", also = "1.26" }` writes each renamed attribute under both
  names (as OpenTelemetry's SDKs do with `OTEL_SEMCONV_STABILITY_OPT_IN=.../dup`), and
  the `schemaUrl` is the newer version's. Then `otel = "1.45"` drops the old names.
- **Stable names only, by default.** The conventions guarantee that a name marked
  stable is not renamed before their 2.0; a name still in development may change in
  any of their releases (about one every six weeks). So Ayu writes stable names (HTTP's
  since 1.23, `code.*` since 1.33), and a name in development only behind
  `[experimental]` (§16), marked as such in the table. The first move is from the
  `code.*` names Ayu writes today, which 1.33 replaced with `code.file.path`,
  `code.function.name` and `code.line.number`.
- **Ayu's own names** (what the conventions do not name, such as a task's parking) are
  under `ayu.` and follow the same rules.
- **Watching for new versions.** The repository's weekly audit compares the latest
  release of the semantic conventions with the table, and reports a rename, a
  deprecation or a newly stable name that Ayu writes or could write.
- **Implemented so far** (`src/semconv.rs`): the versions Ayu writes are **1.26**, what
  it wrote before it named one (`code.function`, `code.filepath`, `code.lineno`, and
  `thread.id`, still in development), and **1.45** (`code.function.name`,
  `code.file.path`, `code.line.number`; `thread.id` only with `[experimental] features =
  ["otel-development"]`, §13.9). The build puts the program's version in the module as the section
  `ayu:standards`, which `ayu run`, an executable and a replay read; a module without it
  writes 1.26. The snapshots are `tests/data/otlp/*.json`. The Chrome trace of
  `--trace` is not OpenTelemetry's and keeps its argument names.
- Not done: renaming at run time by reading a schema file, and
  `OTEL_SEMCONV_STABILITY_OPT_IN`: an environment variable would let what a program sends
  change without a build, which is what this section keeps from happening.

#### Turning tracing on and off *(implemented)*

A service may keep tracing off most of the time and turn it on while someone looks, or
keep fewer traces under load. The program does that itself, with three prelude functions
under `Log` (§6.1):

```ayu fragment
pub struct Tracing { on: Bool, ratio: Float, exporting: Bool }

fn set_tracing(on: Bool) with Log
fn set_trace_sampling(*, ratio: Float) -> Result[(), String] with Log
fn tracing() -> Tracing with Log
```

```ayu
import "std/hash"
import "std/http"

// `hash.same` looks at every byte, where a `==` would tell how much of a guess is right.
fn authorized(req: http.Request, token: Secret[String]) -> Bool = match req.header("Authorization") {
  Some(given) => hash.same(("Bearer " + token.expose()).to_bytes(), given.to_bytes())
  None => false
}

fn admin(req: http.Request, token: Secret[String]) -> http.Response with Log {
  if !authorized(req, token) {
    return http.text(401, "unauthorized")
  }
  match req.path {
    "/admin/tracing/off" => {
      set_tracing(false)
      http.text(200, "off")
    }
    "/admin/tracing/on" => {
      set_tracing(true)
      http.text(200, "on")
    }
    _ => http.text(404, "not found")
  }
}
```

- **Never from outside the program.** The runtime offers no other way to change what a
  run exports while it runs: no endpoint on the admin port (§12.9, which answers probes
  on every address without authentication), no signal, no file it watches, no
  environment variable read after the start. A switch anyone who reaches the process
  could use would let them turn on the export of what it does, or turn it off to hide
  what they do. The program decides where tracing can be turned and by whom: a route of
  its own that checks who asks first (`examples/tracing.ayu`), its configuration read at
  the start, or nowhere. The functions that can are those whose signatures say `Log`, so
  `ayu caps` lists them.
- **It changes no value the program computes.** Spans stop or start being kept; the
  program's results, its output and its log lines are the same either way.
- **For the whole run.** One setting, kept by the host, for every thread and task: a task
  that turns tracing off turns it off for `main` too. Off, a trace point reads a word of
  the module's memory, which threads share, and branches past the call to the host
  (0.05 ns a call more than a host that does not trace, `bench/README.md`); spans that
  are kept cost what they did.
- **Traces in flight.** Turning tracing off ends the spans open on every thread at that
  moment (normally, not as errors), and starts no more, so every exported span has its
  end and its parent. Turned on again, the next span with no kept span open around it on
  its thread starts a new trace: `main`, which began before, is not part of it. A task
  spawned inside a kept span belongs to its trace. Deciding only when a trace starts,
  and keeping it whole, would never turn off a service whose `main` runs until it is
  stopped.
- **Sampling.** `set_trace_sampling(ratio: r)` keeps `r` (0 to 1, else `Err`) of the traces
  that start from then on; at the start it is 1, or what `OTEL_TRACES_SAMPLER` says. The
  decision is made once, when a trace starts, so a trace is kept whole or not at all. It
  is a hash of where the trace starts, its thread's place in the spawn tree and how many
  traces started on that thread before it, so a run, its replay and a test keep the same
  traces. *(later)* With `traceparent` propagated, the decision follows the incoming trace.
- **A run that exports nothing** (no `--trace`, `--profile` or OTLP endpoint) has
  `tracing().exporting` false and `on` false, and setting changes nothing: where spans go
  is decided when the run starts, not by the program.
- **Replay.** The three are recorded host calls (§12.8): a replay applies what the program
  set, and answers `tracing()` as it was answered. On the thread that turned tracing off
  the replayed trace stops where the recorded one did; on other threads, as with their
  spans' times, where it stops depends on timing.
- **Hosts.** The runner and executables implement it. The page runtime (§10.4) exports no
  spans, so there the functions change nothing and `tracing()` says it is not exporting.

#### Structured logs *(implemented)*

A log line is a message template, as in Serilog and the message templates of .NET: a
`t"..."` literal (§4, template literals) whose text is the same at every call, so logs
group by it, and whose holes are the line's attributes.

```ayu
struct User { id: Int, name: String }

fn sign_in(user: User, ip: String) with Log {
  log_info(t"user ${user.id} signed in from ${ip}")
}
```

```text
{"time":"2026-12-06T09:30:00.123Z","level":"info","msg":"user 42 signed in from 10.0.0.1","template":"user {user.id} signed in from {ip}","trace_id":"4bf9...","span_id":"00f0...","user.id":42,"ip":"10.0.0.1"}
```

- **The functions.** `log_debug`, `log_info`, `log_warn` and `log_error`, from the prelude,
  each take a `LogMessage`. Any function may call them, and the line is written only under
  a function whose signature says `Log`, at its level or above (`Log[Warn]`, §6.1). A
  `LogMessage` is made only
  by a literal, so a String is a type error (`expected LogMessage, found String`), and so is
  a value made from one: the template is always text the program wrote.
- **The line** is one JSON object on standard output, with, in order: `time` (RFC 3339 in
  UTC, to the millisecond), `level` (`debug`, `info`, `warn` or `error`), `msg` (the
  message as shown), `template` (the literal's text, with each hole as `{name}` and a
  brace of the text doubled, `{{`), `service` (from `OTEL_SERVICE_NAME`, if set),
  `trace_id` and `span_id` (when the run is traced), then the attributes.
- **Attributes.** Each hole is one, named after its expression when that is a variable or
  a field of one (`${user.id}` is `"user.id"`, `${ip}` is `"ip"`), else after its place
  among the holes (`${n + 1}` third is `"arg2"`). The compiler passes the names: a literal
  is `R.from_template_named(pieces, parts, names)`, whose default in the prelude's
  `Template` is `from_template(pieces, parts)`, so other templates do not see them. A hole
  written twice is one attribute, and one named like a field above is written
  `attr.<name>`.
- **What a hole can be.** A hole's type must implement `Hole[LogValue]`: `String`, `Int`,
  `Float` (NaN and the infinities as text), `Bool`, `Char`, `Option[T]` (`None` is
  `null`), `List[T]` when `T` does, `Result[T, E]` when both do (`Ok(42)` and `{"ok":42}`,
  `Err(no path)` and `{"err":"no path"}`), and `PII[T]`, which is `"***"` in the message and in
  the attributes. `Secret[T]` does not, so logging a secret is a type error, even inside an
  `Option` or a `List`: `type Secret[String] does not implement trait 'Hole[LogValue]', ...:
  a Secret is never shown, printed or written as JSON; take the value out with
  `.expose()` where it is needed`. A type of the program's own is logged through one
  that is: `impl Hole[LogValue] for UserId { fn hole(self) -> LogValue = self.id.hole() }`.
- **Errors.** A hole that is a variable an `Err(e)` pattern bound (or one it was moved
  into, `let e2 = e`), or a `Result` that is an `Err`, is logged as its value is, and its
  provenance (§5) adds two fields after the attributes, the only place a program shows it: `err.trace`, the places it went, oldest first, and `err.notes`, each note
  as an object with its `msg`, its `template` and its `attrs`. They come from the first
  such hole; a hole named `err.trace` or `err.notes` is written `attr.<name>`.

  ```text
  {"time":"...","level":"error","msg":"start failed: no path","template":"start failed: {e}","e":"no path","err.trace":["main.ayu:2 fetch","main.ayu:5 load"],"err.notes":[{"msg":"reading config ","template":"reading config {path}","attrs":{"path":""}}]}
  ```

  The error's type must implement `Hole[LogValue]`, as any hole's: `String` does, and an
  enum of the program's own (or `db.Error`) through its text, `impl Hole[LogValue] for
  LoadError { fn hole(self) -> LogValue = self.to_string().hole() }`. In a debug run
  (§12.12), a hole whose type also implements `Detailed` is written as its `detailed()`
  instead, in the message and in its attribute; its name and its provenance are as in a
  release run.
- **Levels.** `AYU_LOG_LEVEL` (`debug`, `info`, `warn` or `error`, in any case) is the
  least level the host writes; `info` by default, and for a value it does not know. It
  narrows what `Log[...]` lets through and never widens it: a line is written when its
  level is at least both.
- **For people.** `AYU_LOG_FORMAT=text` writes `2026-12-06T09:30:00.123Z INFO  user 42
  signed in from 10.0.0.1`, with the trace's ids after the message when there are any.
  JSON stays the default when standard output is a terminal: the bytes a program writes do
  not depend on where they go (a pipe to `jq`, `ayu test`, a recording).
- **Trace ids.** Under `--trace`, `--profile`, an OTLP endpoint (or `--record`), a line
  carries the run's trace id and the id of the span of the function that called
  `log_info` (not the span of `log_info`), the same ids its spans are exported with
  over OTLP, so a collector joins the two.
- **Output like `print`'s.** A log line goes where `print`'s lines go, in their order:
  `ayu test` captures it and shows it with a failing test's output, under the
  deterministic scheduler (§8.5) too. `ayu run --record` records the
  line made by the host, with its time and ids, so `ayu replay` prints the recorded line
  whatever the level or the format set for the replay. `ayu why --output N` (§12.8)
  counts the lines `print` printed, not log lines: a log line's values are the bindings
  its holes read, which `ayu why` answers for by line and name.
- **The host.** The prelude makes the message, the template and the attributes (as JSON)
  and calls `ayu:log.write(level, template, msg, attrs)`, a builtin only the prelude may
  call (`log_write`). The host adds the time, the level, the service and the ids, filters
  by level, and writes the line.
- *(later)* Exporting logs over OTLP (`OTEL_EXPORTER_OTLP_LOGS_ENDPOINT`) beside the spans;
  a hole of any `ToJson` type, which lives in `std/json`, not the prelude; asking the host
  for the level first, so that a line below it costs nothing to make; and attributes that
  are not in the message (`log_info(t"...", with: ...)`).

### 12.8 Record and replay

`ayu run --record[=file.ayurec]` records a run, and `ayu replay file.ayurec` runs it again
exactly: the same output, in the same order, from the same interleaving of threads, and the
same answers from the network. The replay does not open a socket, and the recording holds
the compiled module, so it needs neither the sources nor the clients that talked to the
program. A server can be recorded while it serves, stopped with ^C, and the recording
replayed on another machine, under `--trace` or `--profile`.

A recording of a debug run (§12.12) says so in its header (`mode debug`), and `ayu replay`,
`ayu why` and a counterfactual replay run it in that mode, whatever `--release` or
`AYU_MODE` say: a log line asked with other text would be a replay that diverged. The
mode is not part of what the program did, which is the same in both.

This is cheap because of what Ayu already guarantees:

- A program meets the outside world only through its capability imports (§6). Their
  results are recorded, per thread, and nothing that happens inside the program is.
- Threads share nothing mutable except channels, and a channel's state changes only under
  its lock (§8.3). So the order in which threads took each channel's lock, together with
  the results of their capability calls, decides what every thread observes. That order is
  recorded, per channel. (`Mutex` and `Atomic`, §8.1, are not built yet; they will need
  their order recorded the same way.)
- Cancellation is the exception: a `cancel` marks a task in shared memory, a school's
  deadline passes on the clock and the shutdown sets a word, under no channel's lock, so
  when a waiting thread sees one depends on timing (its waits check every 10 ms). So each
  check of a cancellation that found its task cancelled is recorded (`C`), named by the
  thread's place: how many events of that thread came before it, and which check of its
  kind it was since the last one. A replay answers every check from the recording alone:
  cancelled where one was recorded, and not otherwise, whatever the clock says. A wait
  that takes no lock between its checks (`join`, `try_join`, an unbuffered `send` waiting
  for its value to be taken) checks as often as its timeouts come, so it is decided once,
  as it starts. The host's own waits (`sleep`, the network, the database) need nothing
  more: a replay does not wait in them, and their `cancelled` errors are recorded answers.
- Output lines are recorded with the thread that printed them, and whether they went to
  standard error (`eprint`).

A replay runs the threads in parallel, as the recorded run did, but each thread takes a
channel's lock only in its recorded turn, prints only in its turn, and gets each
capability call's result from the recording. Threads are named by their place in the spawn
tree (`0`, `0.1`, `0.1.2`) and channels by the thread that made them and their number
(`0.1#3`), so the names match between runs even though addresses and OS thread ids do not.

Compared with recording a whole process (rr and similar tools), a recording is small,
threads are not serialized, and it is portable, because it is taken at the Wasm boundary.

- Only `ayu run --record` builds the module with the hooks (`ayu:replay.chan`, `lock` and
  `locked`, around each channel's creation and lock, and `cancelled`, around each check
  of a cancellation). Other builds pay nothing.
- A recording starts `ayu-recording 2`. One made before cancellations were recorded
  (`ayu-recording 1`) still replays, with a warning if the program has tasks: its
  cancellations take effect as timing has it, so they may differ from the recorded run.
- The header has the run's hash seed (`hash-seed <n>`, §4, "The hash seed"), and a
  replay, `ayu why` and a counterfactual replay set it again in every instance, so a
  `Map` places its keys as it did, whatever `AYU_DEBUG_HASH_SEED` says. A recording made
  before the seed was recorded has no such line, and replays with the module's own
  seed; it is still `ayu-recording 2`, so an `ayu` from before then does not read a new
  recording (`unknown event`), as with `mode debug`.
- Events are buffered and written out every 100 ms, on ^C and at the end, so a run cut
  short still leaves a recording (killed without warning, it loses at most the last
  100 ms). A replay that reaches its end stops with `the replay reached the end of the
  recording`.
- Recording is cheap enough to leave on: no measurable cost for the HTTP example under
  load, and a few percent for 60,000 channel operations, which record 200,000 events.
- When the program does something the recording does not have (another line, another
  call, the same call with other arguments, or a thread that waits for a turn that never
  comes), the replay stops with `the replay diverged from the recording` and says where. This happens when the recording was
  edited, or when a recording is replayed against a different build.
- `Clock`, `Random`, `Env` and `Fs` are recorded the same way. A replay reads no clock,
  file or variable and writes no file, so a recording of a run that read files replays
  on a machine without them.
- **Files read in pieces** (§6.1, `fold_chunks`, `fold_range` and `read_range`) are kept
  beside the recording, not in it: each piece read is a file named by its SHA-256 in a
  directory named after the recording (`run.ayurec`'s in `run.blobs/`), so data read
  twice, by two folds or in two places of a file, is kept once. The call's line says
  `@<sha256>:<length>` where its bytes would be. Past `[record] max_blob` (§12.5; 16 MiB
  of each file by default, so that a recording kept all the time does not fill a disk;
  `0` keeps only hashes, `"none"` everything), a piece is recorded by its hash and length
  only (`#<sha256>:<length>`). A replay that reaches a piece looks for it in that
  directory, checks its hash, and never reads anything else in its place: without it,
  it stops and names the call, the size and the hash, and where to put the bytes:

  ```text
  the replay stopped: fs.chunk("data.csv", 4, 10) in task 0 (fs.chunk#2) read 4 bytes,
  sha256 3f2a…, which the recording keeps only by its hash ([record] max_blob in
  ayu.toml): put those bytes in run.blobs/3f2a… and replay again
  ```

  It says `which the recording kept beside it, but run.blobs/3f2a… is missing` for a
  piece that was kept and is lost, and `holds other bytes` for a file whose hash is not
  that one. `fs.stat` (`file_size`, and the start of a fold) is recorded as other
  answers are, the version with it, so a replay holds the pieces to the recorded
  version without reading the file.
- **HTTP bodies read in pieces** (§13.6, "Bodies in pieces") are kept the same way: each
  piece of a fold (`http.chunk`) and the answer of `get_range` (`http.range`) is a blob,
  and `max_blob` counts each body (a fold's, named by its request and handle; a range,
  by what it asked). The call that opens a fold (`http.open`) is recorded as
  `http.send` is, with the response's head as its answer, and its pieces are named by
  the request, so a replay that misses one says which body it was:
  `the replay stopped: http.chunk("GET http://data.internal/export.csv", 3) in task 0
  (http.chunk#2) read 65536 bytes, sha256 3f2a…, which the recording keeps only by its
  hash ...`. A body sent as an unfold (`http.write`) is recorded by the hash and length
  of each chunk, as `fs.append` is, and the response it gets (`http.finish`) as
  `http.send`'s. A replay connects to nothing.
- **A server's request bodies read in pieces** (§13.6, `run_streaming`) are kept the
  same way. The server marks the connection where the body begins (`conn_mark`, below)
  and ends the mark after the handler; each `read_bytes` of the connection in between
  is a blob, as it was read: for a body in chunks, the chunks' sizes and line ends
  with the data. `max_blob` counts each body, named by the connection and its mark, so
  a 300 MB upload leaves its first 16 MiB beside the recording and the rest as a line
  of hash and length for each read. The `100 Continue` and the response are written
  as any write is. Reads outside a mark (a head, a body read whole within its 1 MiB,
  what the server reads past a body it did not read to its end before it closes) are
  in the recording, as they were. A replay that misses a piece names the read:
  `the replay stopped: read_bytes(7, 4096) in task 0.1.2 (read_bytes#9) read 4096
  bytes, sha256 3f2a…, which the recording keeps only by its hash ...`. A mark is not
  a call of its own: what it counts is made of the reads, so a replay counts what the
  run counted. A recording made before this, with each read's bytes in its line,
  replays as it did.
- **What a run writes in pieces** (`write_chunks`) is recorded as hashes and lengths
  (`fs.append(1)` wrote `sha256 9b1c… (6 bytes)`), not as the bytes: a replay compares
  what the program writes against them, and a write of other bytes is a divergence, as
  any other (`thread 0 wrote sha256 … (6 bytes) with fs.append(1), but the recording has
  sha256 … (5 bytes)`). A counterfactual replay reports it and goes on, as for
  `fs.write`.
- A recording without pieces is written as before, and a recording from before them
  replays as it did. An `ayu` from before them stops at a piece's line (`bad bytes`)
  rather than read something else in its place.
- So are `set_tracing`, `set_trace_sampling` and `tracing` (§12.7): a replay checks that
  the program set the same, applies it to its own trace (so `ayu replay --trace` turns
  tracing off where the recorded run did), and answers `tracing()` with what it answered
  then.
- *(later)* `ayu test` failures save a recording. Replay under greent's M:N scheduler (§8.5). A
  replay can be paused and inspected at a recorded event.

**Counterfactual replay.** A replay can change some of the recorded answers and show what
the program would have done: what if this query had found another row, this read had
timed out, this insert had hit a unique constraint.

```text
ayu replay run.ayurec --list                     # the calls that can be changed
ayu replay run.ayurec --override 'db.query#2=[{"id":7,"plan":"pro"}]'
ayu replay run.ayurec --inject db.exec#1=unique:users_email_key
ayu replay run.ayurec --inject 0.1/read#*=timeout --json
ayu replay run.ayurec --override fs.read=bye --record=bye.ayurec   # then `ayu why bye.ayurec ...`
```

```text
counterfactual replay of run.ayurec, with:
  db.exec#1 (task 0): 1 -> error:{"kind":"constraint","code":"23505",...}  (injected)

recorded (a faithful replay):
  | inserted 1
  returned

counterfactual:
  | taken: users_email_key
  returned

the output differs from line 1
```

- **A selector** names recorded calls as the recording does: `[<task>/]<call>[#<n>|#*]`.
  The call is the recording's name for it (`clock.now`, `random.bits`, `env.lookup`,
  `fs.read`, `fs.write`, `db.query`, `db.exec`, `db.begin`, `accept`, `read`, `write`,
  ...). `#n` is its place among the recording's calls of that name, from 1, or with a task
  (`0.1/read#2`) among that task's; `#*` is every one; with no `#` the name must have only
  one call. `--list` prints each call that can be changed, with its selector, task,
  arguments and answer (`--json` too). `log.write` is not one: its answer is the
  program's own line.
- **A value** (`--override`) is in the recording's own encoding, typed by the call: a
  number for `clock.now`, `random.bits`, `db.exec` (the rows changed) and the handles of
  `db.open`, `listen` and `accept`; `true` or `false` for `fs.exists`; the text, as it is,
  for `fs.read`, `env.lookup` and a network `read`; the rows' JSON array for `db.query`;
  `ok` for a write. `--list` shows a text quoted, to be read; it is given unquoted.
- **A fault** (`--inject`) is a failure the call can return, which the program must already
  handle; any other is an error before anything runs (``fs.read cannot return
  `timeout` ``), and so is a call that cannot fail (`clock.now`). `error:<message>` for
  files, the network and the database, where the message may also be the driver's JSON
  error as recorded; `timeout` and `cancelled` for a network `read` or `write` (the
  errors `read: the connection's deadline passed` and `cancelled`), `cancelled` for
  `accept`; for `db.query` and `db.exec`, `timeout`, `cancelled`, `unique`,
  `foreign_key`, `check` (each `[:<constraint>]`), `not_null[:<column>]`, `conflict`
  and `closed`, as the driver gives them (§6.1), so that `std/db` reads them into
  `db.Unique` and the other `db.Error`s; `missing` for `env.lookup`.
- **The replay never makes a call.** A recording keeps what each call was asked (its
  arguments), and a replay matches calls in order, per task. After a change, the program
  may ask for something else; at the first call that is not the recorded one (another
  call, or the same with other arguments) it stops with `unmodeled call: the run left the
  recording at fs.read("b.txt") in task 0, where the recording has fs.read("a.txt")
  (fs.read#1)`, under the trap's backtrace. So does a task that waits for a channel lock
  the recording has no turn for, or calls more than the recording has. It never invents
  an answer or performs the effect, and every task stops there. Calls that ask the same
  keep their recorded answers. Two exceptions: a write that wrote something else
  (`fs.write`, a network `write`) keeps its recorded answer, which depends on where it
  wrote and not on what, and the report lists it (`writes that wrote something else`); a
  log line that changed is made again, at the recorded line's time.
- **What is shown**: the faithful replay's output and ending next to the counterfactual
  one's: what the entry function returned, or its failure (a trap with its backtrace, a
  contract violation, the unmodeled call), and the writes that differ. `--json` gives the
  same for tools. Output is printed in each task's recorded turn while the recording has
  lines of that task, and at once after that.
- **It is deterministic**, as a replay is, up to where it leaves the recording, so
  `--record=<out>` records it; the recording replays exactly and `ayu why` explains it.
- **Secrets.** A recording holds the raw answers of the host, which have no type at the
  Wasm boundary: an environment variable, a network read or a database row that held a
  secret is in it as it was read, whether or not the program then made it a `Secret`
  (§4). Treat recording files as sensitive. What is left out: the password of a database
  URL as `db.open` was asked it (`db.open("postgres://ayu:***@db/shop")`), the values of
  an HTTP call's secret headers and of its `Authorization`, `Proxy-Authorization` and
  `Cookie` (`Authorization: ***`, §13.6, "The client"), and the values
  of the variables named in `AYU_RECORD_REDACT` (`AYU_RECORD_REDACT=DB_PASSWORD,API_KEY`):
  the answer of an `env.lookup` of one, or of an `env.list` that holds one, is recorded as
  `redacted`. A replay that reads a redacted value stops with `env.lookup("API_KEY") in
  task 0 read a value that was redacted in the recording (AYU_RECORD_REDACT): give it
  with ayu replay <recording> --override env.lookup#1=<value>`, and a counterfactual
  replay with that `--override` runs on. `--list` and the report do not show what
  `env.lookup` and `env.list` answered, as an environment holds secrets. What
  `secure_bytes` drew (§6.1) is always left out, as `random.secure`: a replay stops
  there with `random.secure() in task 0 read a value that was redacted in the recording
  (secure_bytes): give it with ayu replay <recording> --override random.secure#1=<value>`,
  one override for each 8 bytes. `random_bytes` is kept, so a UUID the program wrote
  replays as it was. A change only
  puts a value in; it reveals nothing recorded. *(later)* Leaving out, or encrypting,
  every answer that the program reads into a `Secret` or a `PII` (§16).
- **Time**: a change moves no clock. A timeout injected into a `read` is what the
  program sees from that call; the next `clock.monotonic` still answers what was recorded
  (override it as well for the time to pass). A school's deadline (§8.2) is not a read of
  the clock: the checks of a cancellation are recorded, and a counterfactual replay
  answers them as recorded, at the same place in each thread (its events before the
  check), so a deadline cancels where it did; they cannot be changed. Injecting
  `cancelled` into a call does not cancel the task, so its later waits and `cancelled()`
  behave as recorded.
- *(later)* Searching over many changes (`--find`: which answers make a test fail),
  cancelling the task itself at a call, and replaying past an unmodeled call with an
  answer from a model of the service.

**Omniscient debugging: `ayu why`.** Asked of a recording, `ayu why` answers why a value
was what it was: the binding that made it, the values, calls and conditions that went into
that, and so on back to the capability call or the constant it came from.

```text
ayu why run.ayurec shop.ayu:9 sum          # the last time `sum` was bound on line 9
ayu why run.ayurec shop.ayu:24 acc --nth 2 # the second time (a loop, a function called twice)
ayu why run.ayurec shop.ayu --output 3     # the third line the program printed
ayu why run.ayurec main.ayu:9 sum --json   # the same tree as JSON; --depth N (default 6)
```

```text
why `sum` is 127 at shop.ayu:9 (binding 1 of 1 in the recorded run)

sum = 127                                  shop.ayu:9   sum = sum - 5
├─ sum = 132                               shop.ayu:7   var sum = price + t
│  ├─ price = 120  (parameter of total)    shop.ayu:5   fn total(price: Int) -> Int {
│  │  └─ price = 120                       shop.ayu:19  let price = text.to_int().unwrap_or(0)
│  │     └─ .unwrap_or(…)  (standard library)
│  │        └─ text = "120"                shop.ayu:15  let text = match env_var("PRICE") {
│  │           └─ v = "120"                shop.ayu:16  Some(v) => v,
│  │              └─ env_var(…)  (capability call: Env)
│  └─ t = 12                               shop.ayu:6   let t = tax(price, 10)
│     └─ tax returned 12  …
└─ because the if condition was true       shop.ayu:8   if sum > 100 {
   └─ sum = 132  (shown above)
```

A replay is deterministic, so nothing about values is recorded up front. `ayu why`
compiles the program again (it must compile to the recorded module; `--program` names a
package), builds it once more with instrumentation, and replays the recording on that:

- Only `ayu why` builds the module with the observe-only imports of `ayu:why` (`enter`,
  `val`, `mark`, `chan` and `exit`), and the custom section `ayu:why` that describes each
  place they are called from: what it binds, the type of the value and the variables its
  expression reads. Other builds pay nothing.
- Each binding is an event: a `let`, an assignment, a pattern's variable, a parameter, a
  function's result and a printed line, with its value. It depends on the last binding of
  each variable its expression reads, on the results of the calls made since the binding
  before it, and on the condition of the innermost `if`, `while` or `match` it ran under
  (or that chose its value). An argument goes to the callee's parameter, so the tree
  crosses calls. A call of the standard library (the prelude, a `std/` package) or a
  builtin is one step that depends on its arguments; one that needs a capability is shown
  as the capability call.
- A value sent on a channel is followed from the `recv` that took it to the `send`, on
  its thread, and a spawned task's parameters to the arguments of its `spawn`.
- Values are shown as the program would print them. A `Secret` or `PII` value, alone or in
  a field, is `***`. Only those are: the answer of a capability call is shown as the
  program first held it, so a password read with `env_var` is shown in the binding that
  reads it, before `Secret.new` wraps it (a recording holds it anyway; see Secrets
  above). A node already shown is shown once, then marked `(shown above)`, and
  a node with more causes than fit is marked `…` (raise `--depth`).
- It is an error to name a line that binds nothing, a variable not bound on that line,
  one the run never bound there, or an `--nth` beyond the times it was.
- `ayu why` is also an `ayu mcp` tool (§12.10), so an agent finds the cause of a bug by
  following the tree rather than by adding prints.
- *(later)* The names of a closure's variables (its events are left out), the values a
  capability call returned (shown as the call), a `task.join()` linked to the task's
  result, the choice between the branches of an `if` written inside an expression (the
  dependencies are those of both), a `send` taken back by a cancelled `select`, the exact
  order of output lines printed by several threads for `--output`, and stepping through a
  replay (DAP).

### 12.9 Executables

`ayu build app.ayu --exe [-o app]` writes one executable that runs the program's `main`:
the file to put in a container image, with nothing else to install.

- **What it is.** A copy of a runner with the program appended, then a trailer: the
  program's SHA-256, its length, its kind and the magic number `AYUEXE02` (`src/exe.rs`).
  At start, the runner reads the end of its own file: if the magic is there, it runs the
  program instead of reading a command line. The runner is not changed, so the program
  runs with the same capabilities and the same host as under `ayu run`.
- **The runner** is `ayu-runner`: the host (the capabilities, the scheduler, tracing, the
  admin server, the Postgres client, TLS) and Wasmtime's runtime, without the compiler, the
  verifier or the tools. It is a binary of its own, built with the `run` feature alone (the
  `runner` feature, `ayu`'s default, adds the compiler: Cranelift, with its backends for
  other targets). Its Wasmtime is greent's (§8.4), without greent's compiler, cache or
  tools (greent's default features are off), and it has greent's scheduler: an executable
  runs the tasks of a module with threads as green threads, as `ayu run` does (§8.4):

  ```sh
  cargo build --profile runner --no-default-features --features ayu-runner --bin ayu-runner
  ```

  The `runner` profile is the release profile with LTO, one codegen unit, `panic = "abort"`
  and symbols stripped, for a smaller binary; it changes only the host's code, since the
  program's is compiled ahead of time. Without `--runner`, `ayu build --exe` uses the
  `ayu-runner` next to `ayu`, and if there is none, `ayu` itself (with a note): the
  executable then carries the whole compiler.
- **Precompiled.** The program is compiled to machine code when it is built, by
  Cranelift, for the runner's target, so the executable starts without compiling anything
  and runs the code `ayu run` would (the same compiler and settings: a benchmark runs at
  the same speed). One function builds the engine's settings for both sides
  (`runtime::engine_config`); a module with threads has others (shared memory, epochs), so
  the payload says which. The code uses only the CPU features every machine of the target
  has, not the building machine's, so the executable runs on any of them. The payload also
  keeps the module's `ayu:` custom sections, which explain a failure (`assertion failed at
  6:25 in 'main'`); the rest of the module is not in the executable.
- **A module with threads is compiled twice**: by greent, whose code runs its tasks as
  green threads, and for Wasmtime's own threads, one OS thread per task. The runner runs
  greent's, unless `AYU_RUNTIME=threads` or a traced run (an OTLP endpoint) asks for the
  other, as under `ayu run` (§8.4). greent's code is of the program without trace
  points, since a run that traces never goes to it: off, they still cost a call-heavy
  program a quarter of its time (six tasks of `fib(35)`: 37 ms, 51 ms with them), which
  `ayu run` leaves out the same way. That build numbers its sites differently, so the
  payload keeps its custom sections too, and a failure on greent is explained with
  them (`tests/exe_greent_untraced.rs`); `--no-trace` makes one build serve both.
  `ayu-runner` has no compiler to make one from the
  other when it starts, so the executable carries both: the second copy (0.8 MB for
  `examples/api`) lets `AYU_RUNTIME=threads` and tracing be chosen where the executable
  runs, without building it again. greent compiles for the runner's target too
  (`Program::precompile_for`), with greent's default settings and the program's own
  (Spectre hardening off, §8.4), which the runner loads with; a `GREENT_*` variable
  that changes how code is compiled (`GREENT_EPOCH=false`, `GREENT_ASYNC_PREEMPTION=false`,
  `GREENT_SHARED_INSTANCE=false`) makes Wasmtime refuse it, and says which. A module
  without threads, or one greent does not run, is compiled once, as before. The payload
  of compiled code is (`exe::Precompiled`):

  ```text
  [flags: u32] [length: u32] [the ayu: sections] ([length: u64] [greent's code]) [Wasmtime's code]
  ```

  Flag 1 is a module with threads (Wasmtime's settings for one); flag 2 says greent's code
  is there. A runner from before flag 2 refuses such a payload as one that a newer `ayu`
  made, and an executable from before it runs its tasks on OS threads. Flag 4 says the
  program has `[net]` (§12.5): its peers are the `ayu:net` section among the `ayu:`
  sections, and the runner holds the program to them, with no `ayu.toml` where the
  executable runs. A runner from before flag 4 refuses such a payload as one a newer
  `ayu` made, rather than run the program without its limits; a payload with the flag
  and no peers it can read is damaged. A runner says that it holds programs to `[net]`
  in its info (`net=1`, below), and `ayu build --exe` refuses a runner that does not,
  for either kind of payload: a whole `ayu` of before then would run a Wasm module
  without reading the section. Flag 8 and `fs=1` say the same of `[fs]` (§12.5) and
  its `ayu:fs` section. Its relative directories are those of the directory the
  executable starts in. Flag 16 and `modules=1` say the same of dependencies' own
  lists (§12.5, "Each module held to its own lists") and the `ayu:owners` section that
  says which function is whose: a runner from before them would hold every call to the
  program's lists.
- **What is refused.** A payload whose SHA-256 does not match (a damaged file) is refused
  before anything runs. Wasmtime then checks that the code was compiled by its own
  version, for this architecture and operating system, with these settings and CPU
  features no greater than the machine's, and the runner refuses it otherwise
  (`error: the program's precompiled code does not fit this runner (0.1.0 on
  aarch64-apple-darwin, Wasmtime 53.0.0-dev+ccb23819): Module was compiled for architecture
  'x86_64'`).
  The hash finds damage, not tampering: whoever can change the file can change the runner
  too.
- **The platform** is the runner's, and the code is compiled for it, so a runner for
  another platform serves as it is: `--runner <file>` names it, and `ayu build --exe`
  reads its target triple and Wasmtime version from the file, without running it. Each
  runner carries a line saying them (`ayu-runner --runner-info` prints it:
  `AYU-RUNNER-INFO:version=0.1.0;target=x86_64-unknown-linux-gnu;wasmtime=53.0.0-dev+ccb23819;jit=0;net=1;fs=1;modules=1;`:
  greent's Wasmtime is a version in development, so the first 8 digits of greent's commit
  are part of it).
  `ayu` has Cranelift's x86-64 and arm64 backends, so on an arm64 Mac an `ayu-runner`
  built for `aarch64-unknown-linux-gnu` (in a container, say) or `x86_64-apple-darwin`
  makes executables for that platform. An `ayu-runner` of another Wasmtime version is
  refused when building: only its own version loads compiled code (so a runner from
  before Ayu took Wasmtime from greent, `wasmtime=51.0.0`, gets a module compiled at start
  only if it has a compiler).
- **Earlier runners and modules.** A runner with a compiler (a whole `ayu`) also runs a
  payload that is the Wasm module itself, compiled at start (on greent, as `ayu run`); it gets one when `ayu` cannot
  compile for it (another Wasmtime version, or an architecture without a backend here).
  Executables of the first format (`[module] [length] AYUEXE01`) still run, and a runner
  from before this format, which says nothing about itself, gets that format. `ayu-runner`
  refuses a Wasm module: it has no compiler.
- **In a container build**, install both binaries in the build stage, side by side:

  ```dockerfile
  FROM rust:1 AS build
  RUN cargo install --git https://github.com/azihsoyn/ayu-lang --locked ayu-lang
  RUN cargo install --git https://github.com/azihsoyn/ayu-lang --locked ayu-lang \
        --no-default-features --features ayu-runner --bin ayu-runner --profile runner
  COPY . /app
  RUN ayu build /app/main.ayu --exe -o /app/server

  FROM debian:stable-slim
  COPY --from=build /app/server /server
  ENTRYPOINT ["/server"]
  ```

  There are no released binaries yet; `cargo install` builds them.

- **Running.** Every argument is the program's (`args()`); the executable takes no flags
  of its own. It runs in release mode, or in debug mode if it was built with `--debug`;
  `AYU_MODE=debug` or `AYU_MODE=release` in its environment decides instead (§12.12), in
  every task on either runtime. `AYU_RUNTIME` and `AYU_WORKERS` are read as `ayu run`
  reads them (§8.4).
  Output goes to stdout as with `ayu run`, but `main`'s result is not printed.
  A failure is printed to stderr (`error: assertion failed at 3:5 in 'main'`) and the exit
  status is 1. With `OTEL_EXPORTER_OTLP_ENDPOINT` set, the run is traced and its spans are
  exported at the end, named by `OTEL_SERVICE_NAME` or the executable's name. Trace points
  are kept, as `ayu build` keeps them; `--no-trace` leaves them out.
- **Size and startup**, on an arm64 Mac (`ayu-runner` 5.9 MB in the `runner` profile, of
  which TLS is 2.3 MB (§13.6, "TLS"); `ayu` 23.3 MB in a release build). The startup is
  to the first line printed, and the first format compiled the module at start; TLS
  changes no startup, as nothing of it runs before a first connection. The second
  column was 3.6, 5.2 and 4.4 MB before TLS. The third column is the runner before
  executables ran on greent, without greent's scheduler (2.8 MB), and the last the runner
  with Wasmtime 51, before Ayu took Wasmtime from greent (2.2 MB); greent's Wasmtime has
  its garbage collector and asynchronous calls in, for exceptions and green threads:

  | program | first format (`ayu` as runner) | `ayu-runner`, precompiled | the same, tasks on OS threads only | the same with Wasmtime 51 |
  | --- | --- | --- | --- | --- |
  | hello world | 18.5 MB, 21 ms | 6.0 MB, 9 ms | 2.9 MB, 9 ms | 2.3 MB, 14 ms |
  | `examples/api` (a server) | 18.7 MB, 29 ms | 7.6 MB | 3.7 MB | 3.0 MB, 11 ms |
  | `examples/db.ayu` (Postgres) | 18.8 MB, 38 ms | 6.8 MB | 3.7 MB | 2.9 MB, 11 ms |

  Of the runner with Wasmtime 51 alone, Wasmtime's runtime was about 0.6 MB, the Postgres
  client about 0.2 MB and the host about 0.2 MB; the rest is the standard library and data.
  greent's scheduler, with its pool of threads and its WASI, adds 0.7 MB. The code of a
  program is a few times the size of its module (0.8 MB for the server's 0.23 MB), and a
  module with threads carries it twice, for greent and for OS threads (the server's 0.8
  MB more; `examples/db.ayu` has no tasks).
- **On macOS**, the appended bytes make `codesign --verify` fail, though the executable
  runs; Linux has no such check.
- *(later)* A runner without the Postgres client, or without TLS, for programs that use
  neither `Db` nor `Net` (one that uses `Net` may call `https://`, which only its
  running decides).

#### Executables for every platform *(planned)*

A command-line tool is handed to people on Linux, macOS and Windows, who should not have
to install anything for it: one file per platform, made from one machine, as `GOOS=...
go build` makes them. What is above makes one file; this makes it for every platform,
static, and signable.

- **Released runners.** Each release of Ayu publishes `ayu-runner` for
  `x86_64` and `aarch64` of `unknown-linux-musl`, `apple-darwin` and `pc-windows-msvc`.
  Their SHA-256 sums are built into `ayu` itself, so a runner fetched for a target is the
  one released with this `ayu`, or it is refused.
- **`ayu build --exe --target <triple>`** fetches the runner for the target (once; it is
  kept in the user's cache), checks its sum, and compiles the program for it with
  Cranelift, which `ayu` has for both architectures. `--target` may be given more than
  once, and `-o` then names a directory: `ayu build app.ayu --exe --target
  x86_64-unknown-linux-musl --target aarch64-apple-darwin -o dist/` writes one file for
  each. `ayu runners fetch <triple>...` fetches ahead, for a build without the network;
  `--runner <file>` still takes one built by hand.
- **Linux is static.** The runner for Linux is linked against musl, statically: it reads
  no shared library, so the same file runs on any distribution, in a `scratch`
  container and on Alpine. It needs nothing of the system already: TLS is rustls, with
  Mozilla's roots built in (§13.6, "TLS"), and names are resolved by the runner.
- **Windows.** A runner for Windows, with what differs there: paths, Ctrl-C and
  Ctrl-Break where Unix has signals (§12.9, "Probes and the shutdown"), and the console's
  UTF-8.
- **Signed as any program is.** The program goes into a section of the runner's own
  format (a Mach-O segment, a PE section, an ELF section), not after its end, as Node's
  single executable applications put theirs. So `codesign`, notarization and
  Authenticode sign the executable as they would any other, and `codesign --verify`
  passes. On macOS, which runs nothing unsigned on arm64, `ayu build` signs the
  executable ad hoc itself (in Rust, so a build on Linux does it too); a developer's
  identity is the publisher's own step, after the build. The trailer format of today
  stays readable.
- **The same bytes from the same inputs.** An executable is a function of the source, the
  `ayu` and the runner: no time stamp, no path of the building machine. So a published
  binary can be built again and compared, and a checksum file can be published beside
  it.
- **For a tool to be useful**, the standard packages need: `std/args`, a program's
  arguments read as a type that `derives Args`, with its help made from the
  declaration, and commands (§13.6) *(implemented)*; shell completion *(later)*; on
  the standard input, terminal checks and exit status of §6.1 *(implemented)*; and later the OS's store of secrets (Keychain, Credential Manager,
  Secret Service), and a login through the browser (OAuth's device and loopback flows).
- Open: whether a runner also trusts the system's roots, or a file given by
  `SSL_CERT_FILE`, for a network behind a proxy that inspects TLS; and whether a release
  carries runners for 32-bit or other systems.

**Probes and the shutdown, for Kubernetes** *(implemented under `ayu run` and in
executables, on Unix)*. With `AYU_ADMIN_PORT` set, the run serves two paths on that port,
on every address, apart from the program's own ports:

```yaml
livenessProbe:  { httpGet: { path: /livez,  port: 9000 } }
readinessProbe: { httpGet: { path: /readyz, port: 9000 } }
env: [{ name: AYU_ADMIN_PORT, value: "9000" }]
```

- **The host answers them, not Ayu code**, each on a thread of its own, so a probe never
  waits behind the program's requests. `200` with the body `ok`, or `503` with the
  reason (`not ready: shutting down (SIGTERM)`); `GET` and `HEAD`; any other path is
  `404`. Without `AYU_ADMIN_PORT` there is no admin server and nothing below changes. A
  port that cannot be bound stops the run before `main` starts. `AYU_ADMIN_PORT=0` is
  any free port, and the run writes which to stderr (`the admin server listens on port
  53818 (AYU_ADMIN_PORT=0: the system chose it)`).
- **`/livez`: the host is not wedged.** Under Wasmtime every task is an OS thread, which
  the OS schedules, so there is no scheduler of Ayu's own whose progress could be
  measured; what can wedge is the host, and the socket table every network call goes
  through is where it would. `/livez` fails when that table has been held for 500 ms.
  A busy program holds it only for moments, so liveness does not fail because the
  program is busy, and a restart is asked for only when one would help. Under greent
  (§8.4) it becomes the scheduler's own progress.
- **`/readyz`** is `503` once a shutdown has begun (the first signal), and before the
  program has a listener open, since a request sent then would be refused. Otherwise it
  is the program's readiness check, if it gives one, and `200` if it does not. A
  program that opens no listener (a queue worker) is never ready: it is not behind a
  Service, and its liveness is what matters.
- **The program gives its readiness check** with the attribute `@health(ready)` (§4) on
  a function of its main package that takes nothing and returns `Result[(), String]`:
  `Ok(())` is ready, and `Err(why)` is `503` with `why`. Only the program knows what
  ready means (its database is reachable, a cache is warm), so it is a function, typed
  like any other: its capabilities are declared and checked as any function's, and it
  needs none of `main`'s. A program has at most one; it is not a method and takes no
  type parameters. It need not be `pub`, and nothing calls it in the program, so the
  `unused_function` lint does not report it.

  ```ayu
  @health(ready)
  fn ready() -> Result[(), String] with Fs {
    if file_exists("/etc/app/maintenance") { Err("in maintenance") } else { Ok(()) }
  }
  ```

  It takes nothing, and Ayu has no global state, so it reaches what it checks itself
  (reads a file, asks the database with `db.ping(url)`, §13.6). *(later)* A value the
  running program shares with it, such as its database pool.

- **How the host calls it.** The module exports it as `ayu_ready` (and the drop of its
  result as `ayu_ready_drop`), and a module with a readiness check uses the shared
  memory, as one that spawns does. `/readyz` calls it in an instance of its own, on a
  thread of its own, sharing the run's memory: what a spawned task's thread does. So
  it runs alongside the program, like a task that is never cancelled; it may spawn,
  and a transaction it leaves open rolls back. One runs at a time: a probe that comes
  while one runs waits for that one. A check that does not return within
  `AYU_READY_TIMEOUT_MS` (800 ms, under the probe's default `timeoutSeconds` of 1) is
  `503` (`the readiness check has not returned after 812 ms`), and stays so until it
  returns; one that fails (a broken contract, an assertion) is `503` with the failure,
  and the program goes on.
- **A shutdown that matches Kubernetes's.** On SIGTERM (or ^C, SIGHUP, SIGQUIT) with a
  listener open:

  | After the signal | What happens |
  | --- | --- |
  | at once | `/readyz` is `503`: the endpoints controller takes the pod out of the Service. The listeners stay open, and new requests are still served |
  | `AYU_DRAIN_MS` (5 s with an admin port, else 0) | the listeners close (`SIGTERM: the drain is over: ...`); the requests in flight go on |
  | `AYU_GRACE_MS` (25 s) | the tasks still running are cancelled (§8.2) |
  | when they have ended | the run ends with status 0 |

  The drain is part of the grace period, not added to it (a drain longer than the grace
  period ends with it). With the defaults, the pod stops getting new connections 5 s
  after the signal, its requests in flight have 20 s more, and those still running then
  have the last 5 s of Kubernetes's default `terminationGracePeriodSeconds` of 30 to
  end through their own clean-up before SIGKILL: 5 + 20 + 5 = 30. A pod given a longer
  period raises `AYU_GRACE_MS` with it (and keeps it a few seconds under). No `preStop`
  hook is needed. A second signal stops the process at once, as before; a program with
  no listener open stops at once on the first.
- **Recording.** The probes are the host's and not the program's behaviour, so `ayu run
  --record` serves them too, but leaves the readiness check out (readiness then follows
  the listener alone): calling it would run Ayu code outside the recording, which a
  replay could not repeat. `ayu replay` serves no probes.

**Swapping the program of a running server** *(planned)*. A fix reaches a running
server without restarting its process: the listeners stay open, no connection is
dropped, and nothing starts cold. The host keeps running and puts a new version of the
program in place of the old, as a plugin's slot does for one value (§10.7), but for the
whole program.

- **The unit is the whole program**, not a function. The new version is a payload like
  the one in an executable: the module compiled for the running runner, with its `ayu:`
  sections. `ayu build app.ayu --swap -o app.swap` makes it; the runner must be the
  same (version, Wasmtime, target), or the swap is refused and a restart is what is
  needed: the host itself is never swapped.
- **What carries over: nothing in memory.** Ayu has no global state, so what a server
  keeps between requests is outside it (a database, a cache server) or in a value its
  `main` made, which the new version makes again. The new version runs its own `main`;
  when it listens on an address the old version listens on, the host hands it that
  listener rather than binding again. Its readiness check must pass before it is given
  a request.
- **The switch is per request.** A request or connection accepted after the switch goes
  to the new version; those in flight finish on the old, as in a drain. A long
  connection (a WebSocket, a stream) stays with the version that accepted it until it
  ends or `AYU_GRACE_MS` passes, when its task is cancelled (§8.2). Then the old
  version's instances and memory are dropped.
- **Known before it runs.** Building the payload with `--from <revision>` (the source of
  the running version) writes a report into it, and the host shows it before switching:
  the functions `ayu diff` finds different, with an input that shows each (§7.1); the
  capabilities, `[net]` and `[fs]` that changed. A swap whose capabilities or lists grow
  is refused unless it was built with `--allow-more`, which the report then says: a
  fix should not be able to start talking to a new host unnoticed.
- **A canary, and the way back.** `AYU_SWAP_CANARY` (a share, such as `0.1`) gives the
  new version that share of new requests first. It takes all of them after
  `AYU_SWAP_PROMOTE` (a duration) with no trap and no more server errors than the old
  version had; a trap, or more errors, sends every request back to the old one, which
  stays loaded until the new one takes all. Each span and log line carries the version
  (`service.version`), so a trace says which version served it.
- **How it is asked for.** `SIGUSR2` makes the host read the payload at
  `AYU_SWAP_FILE`, check its hash and its fit, show the report and switch, writing each
  step to stderr; a payload that does not fit changes nothing. The admin port answers
  `/version` with the version serving and the swaps so far. No endpoint loads a
  payload: whoever can send the signal and write the file can already run the server.
- **A restart runs the executable's own program**, not the last swap. A swap is a fix
  until the next release: in Kubernetes the image is still the source of truth, and a
  rolling update remains the way to release. Swapping is for one server, for long
  connections, and for a fix that cannot wait for a rollout.
- Not decided: signing a payload (as a plugin's, §10.7, phase 2).
- Swapping a program whose state lives in its own tasks (a server that keeps sessions
  in memory) is not built. Its direction is in §16 ("Research", "Changing code while it
  runs"): the values of long-lived tasks are carried to the new version, with a
  migration function, checked by the compiler, for a type whose shape changed.

### 12.10 `ayu mcp`: the toolchain for AI agents

`ayu mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server: an agent
starts it and calls the toolchain as tools, instead of running commands and reading their
text. It speaks JSON-RPC 2.0 over stdin and stdout, one message per line (the stdio
transport), with the protocol versions 2024-11-05, 2025-03-26 and 2025-06-18.

```json
{"mcpServers": {"ayu": {"command": "ayu", "args": ["mcp"]}}}
```

| Tool | Arguments | Answers |
| --- | --- | --- |
| `check` | `path` | `ayu check --json`: errors, and each typed hole with its type and what is in scope |
| `verify` | `path` | `ayu check --verify --json`: each goal proved, refuted with a counterexample, or unchecked |
| `coverage` | `path` | `ayu check --coverage --json`: contracts that leave a result open, with two results they both allow (§7) |
| `diff` | `old`, `new`, `path` | `ayu diff --json`: how each function's behavior changed since a git revision (§7) |
| `compat` | `old`, `new`, `path` | `ayu compat --json`: each change to the public API compatible, breaking or unknown, and the bump it needs (§7.1) |
| `test` | `path`, `filter`, `preemptions` | `ayu test --json`; with `preemptions`, `--systematic` (§8.5) |
| `lint` | `path` | `ayu lint --json` |
| `caps` | `path` | `ayu caps` |
| `why` | `recording`, `at`, `variable`, `nth`, `output`, `program`, `depth` | `ayu why --json`: why a variable or a printed line had its value in a recorded run (§12.8) |
| `endpoints` | `path` | `ayu endpoints`: the typed endpoints and their request and response types (§10.6) |
| `symbols` | `path` | each function: signature, capabilities, `requires` and `ensures`, where it is declared |
| `package` | `path`, `name` | a standard package's public API (`std/http`), or with `name` the part whose names have those letters (`cookie`): its types as declared (an opaque one by its name), the traits implemented, and each public function and method with its signature, capabilities, contracts and the comment above it; without a path, the standard packages. Their source is built into `ayu`, so there is no file to read |
| `methods` | `type` | the methods of a built-in type (`String`, `Array[Int]`, `Conn`, ...) |
| `docs` | `query` | the sections of this specification that mention the query's words, best first; without one, the list of sections |
| `fmt` | `source` | the source, formatted |

- **Always current.** The specification is compiled into `ayu`, and `methods` asks the
  type checker, through the same table its errors list methods from. A new feature is in
  the answers as soon as SPEC.md and the compiler have it, with nothing else to update.
- **Isolated.** `check`, `verify`, `test`, `lint`, `caps` and `why` run as their own `ayu`
  process, so a test that never ends is stopped after 120 s and the server goes on. A
  command that finds problems still answers with them; the tool result is an error only
  when the command printed nothing.
- Paths are relative to the directory the server was started in. `ayu mcp` runs no
  program itself and writes no file; `why` replays a recording, which touches nothing
  outside.
- *(later)* `ayu api` (the public API as JSON; `compat` compares two versions of it),
  `holes` with the conditions a hole's value must meet (§7.3), and structural queries and
  rewrites over the syntax tree.

### 12.11 `bench`

A `bench` block measures a piece of the program, and `ayu bench` says what one run of it
costs: its time, and the objects and bytes it allocates.

```ayu
bench "sum a list" {
  let xs = (0..10000).to_list()        // prepared once, and not measured
  measure {
    xs.fold(0, fn(a: Int, x: Int) -> Int { a + x })
  }
}
```

```console
$ ayu bench sum.ayu
bench             time       ±    objects      bytes       rounds
sum a list    15.36 µs    2.6%          1          8        14611
```

(The one object is the function value given to `fold`, made each round.)

- **`bench "name" [with Caps] { ... }`** is written where a `test` block is, and is a
  function with no parameters, as a test is: it declares the capabilities it uses, and
  must not produce a value. A normal build and `ayu test` leave benches out (`ayu check`
  checks them); `ayu bench` builds the benches without the tests, and without trace
  points. Two benches may not share a name; a bench and a test may.
- **`measure { ... }`** is what is measured. What comes before it prepares, and what comes
  after it cleans up: neither is timed or counted. The body runs as many times in a row
  as `ayu bench` asks for (*rounds*), and every result is divided by that number. So
  there is no timer to reset after the preparation, and no loop to write.
  - Its value is used and then dropped each round, so a computation whose result nothing
    reads is not removed: `measure { a * b }` measures a multiplication.
  - A bench has exactly one `measure`, written directly in the block: not in a loop, not
    in a function value, and not in a function the bench calls. `measure` is an
    expression of type `()`, and a name like any other where a block cannot follow it
    (`if measure { ... }`).
- **Rounds.** `ayu bench` first runs the body once to warm up, unmeasured, then once
  more, and from each run's time works out how many rounds the next should take, until a
  run takes long enough (as Go's `testing` does). A single round that takes long enough
  is run once more before it decides, so that one pause of the machine does not leave a
  fast body at one round. It then takes `--samples N` runs of that many rounds (5), which together take
  about `--time MS` (1000), and reports the median. `±` is half the range of the middle
  half of the samples, as a share of the median: a difference smaller than that says
  nothing. Each run is a fresh instance of the module, so the preparation runs again
  each time, outside the measurement.
- **Objects and bytes** are what one round allocates: every object the allocator hands
  out, new or from a free list, and its size rounded up to 8 bytes, without its header
  (§9). An object that is reused in place (§9) is not allocated, and is not counted. In
  a program with tasks, what the tasks allocate is counted when they end, so a `measure`
  that joins its tasks counts them; the counts are then not always whole numbers, since
  a task's first allocations depend on what the tasks before it left (§9).
  - Counting adds two additions to each allocation in the module `ayu bench` builds, so
    its times are slightly above a normal build's where a bench allocates much. They
    compare with each other, which is what they are for.
  - A module with a task anywhere counts references atomically (§9). Benches are built
    as one module, so if one bench of a program spawns, the others are measured as the
    program with tasks would run them.
- **Comparing.** `ayu bench prog.ayu --save DIR` also writes the module it measured to
  `DIR/bench.wasm`. After a change, `ayu bench prog.ayu --compare DIR` measures that
  module and the one built now in turn, sample by sample, so that whatever else the
  machine is doing falls on both:

  ```text
  bench            before       after   change          objects              bytes
  sum a list     15.36 µs     9.02 µs   -41.3%           1 -> 0             8 -> 0
  build a list    1.58 µs     1.60 µs    +1.2%              100               2400  within the samples' spread
  parse           3.10 µs     2.95 µs    -4.8%         12 -> 9         304 -> 232
  ```

  A row says `the same module` when the change did not reach what the compiler
  generates, `within the samples' spread` when the difference is smaller than the
  samples differ among themselves, and `not in the saved module` for a bench that is
  new. The saved module is the program as it was compiled then: by the compiler of
  that time too, so the same command shows what a change to the compiler does to a
  program.
- `ayu bench <program> [filter]` runs the benches whose names contain the filter.
  `--json` prints one object per bench: `name`, and `now` (and `before`, when comparing)
  with `ns`, `objects`, `bytes`, `rounds` and `spread`, or `error`. A bench that fails
  (an assertion, a contract) is reported with its failure, and the command exits with 1.
- **How it is compiled.** `measure { body }` is a loop between two imports, `ayu:bench`
  `start() -> i64`, which returns the rounds, and `stop(objects, bytes, word)`. The host
  reads the clock in them, so the two readings are as close to the loop as a call can be.
  `word` is every round's value mixed together (a counted value is dropped instead):
  passing it to the host is what makes the values used. The counts are two globals of
  the instance, which is one per thread; a task adds its own to two words of the shared
  memory when it ends. The imports are not a capability: like trace points (§12.7), they
  only observe.
- *(later)* Benches in test files (§12.2), a history of results (`ayu bench --history`),
  and a bench per input size (`bench "sort" for n in [10, 100, 1000]`).

### 12.12 Debug and release runs

A run is a **debug run** or a **release run**. The mode changes what the runtime writes
for a person, and nothing that the program computes: in a debug run, where the runtime
writes a value for someone to read, it writes the value's `detailed()` when its type
implements the prelude's `Detailed` (§4), and its `Show` otherwise; a release run always
writes `Show`. An error can then keep the input it was about out of its message, which is
logged, kept and sent to clients, and still show it to a developer at a terminal.

```ayu
struct ParseError derives Eq { message: String, found: String }

impl Show for ParseError { fn to_string(self) -> String = self.message }
impl Detailed for ParseError { fn detailed(self) -> String = "${self.message}: ${self.found}" }
impl Hole[LogValue] for ParseError { fn hole(self) -> LogValue = self.to_string().hole() }

fn parse(s: String) -> Result[Int, ParseError] =
  Err(ParseError { message: "expected an Int, found a String", found: "\"${s}\"" })

test "parses" {
  assert_eq(parse("Ayu Kawa"), Ok(1))
}

pub fn main() with Log {
  match parse("Ayu Kawa") {
    Ok(_) => {}
    Err(e) => log_error(t"could not read the id: ${e}")
  }
}
```

```text
$ ayu test parse.ayu
FAIL  parses
      assertion failed at 11:3 in test "parses": left = Err(expected an Int, found a String: "Ayu Kawa"), right = Ok(1)
$ ayu test parse.ayu --release
FAIL  parses
      assertion failed at 11:3 in test "parses": left = Err(expected an Int, found a String), right = Ok(1)
$ ayu build parse.ayu --exe && ./parse
{"time":"...","level":"error","msg":"could not read the id: expected an Int, found a String","template":"could not read the id: {e}","e":"expected an Int, found a String","err.trace":["parse.ayu:8 parse"],"err.notes":[]}
```

- **Where the runtime writes a value for a person**, and what a debug run writes there:

  | Where | In a debug run |
  | --- | --- |
  | A failed `assert_eq`, in a test or anywhere else (§12.2) | each side's `detailed()`; an `Option` or a `Result` whose value in `Some` or error in `Err` is `Detailed` shows that one's (`Err(expected an Int, found a String: "Ayu Kawa")`), the rest as `Show` writes it |
  | A log line whose message is a `t"..."` literal at the call of `log_debug`, `log_info`, `log_warn` or `log_error` (§12.7) | a hole whose type is `Detailed` as its `detailed()`, in `msg` and in its attribute (as a string); the attribute's name and the error's provenance as in a release run |

  The other places the runtime writes for a person write no value of the program's:
  a broken contract, a hole, a trap or a deadlock says where (the values of `assert_eq`
  are the only ones a failure carries, and `task.try_join()` gets the failure without
  them); `ayu run f`'s `=> n` and `main`'s exit status are `Int`s; a readiness check's `Err(why)` is a `String`
  the program made. What `std/http` answers a client, what `print` prints and the text
  of `"${e}"` are the program's own output, and are the same in both modes.
- **The program cannot tell which mode it runs in.** There is no `is_debug()` and no
  conditional compilation: values, results and `Show` text are the same in both modes,
  and so are a `LogMessage` the program holds and what it does with it (`let m:
  LogMessage = t"${e}"` writes `Show`'s text when logged, in either mode; only a literal
  at the log call gets the detailed text, which goes from the literal to the host and
  is never a value the program has). So what the verifier proves, what `ayu diff`
  compares, what a test checks and what a recording replays hold for the program in
  either mode (§1, the first aim): a debug run is not another program. Rust's
  `cfg!(debug_assertions)` and C's `NDEBUG` change the program instead, so a bug can
  live in one build and not the other.
- **Choosing the mode.** It is the host's, not the module's: one module runs in either.

  | Run | Mode |
  | --- | --- |
  | `ayu run`, `ayu test` | debug; `--release` for a release run |
  | an executable of `ayu build --exe` | release; `ayu build --exe --debug` makes one that runs in debug mode by default |
  | a page of `ayu build --target web` | release; `run(source, { debug: true })` of `ayu.js` runs in debug mode |
  | the site's playground | debug, as `ayu run` |
  | `ayu bench` | release |
  | `ayu replay`, `ayu why` | the mode of the recorded run (§12.8) |

  `AYU_MODE=debug` or `AYU_MODE=release` (in any case) in the environment decides where
  no flag does, over the default of the command and of the executable; another value is
  ignored, as `AYU_LOG_LEVEL` ignores one. An executable takes no flags of its own, so
  that is how one is run in the other mode. `--debug` and `--release` go with `--exe` in
  `ayu build`: a `.wasm` or a page has no mode.
- **How it is compiled.** A module whose code writes a `Detailed` value somewhere has a
  global, exported as `ayu_debug`, which is 0 until the host sets it to 1 in each
  instance of a debug run (each thread's, the readiness check's; on greent, as greent
  makes each one, §8.4). At each place above,
  the compiler emits both texts and a branch on it: a failed `assert_eq` computes the
  one the mode asks for, and a log call with a `Detailed` hole is compiled twice, the
  debug call taking each such hole's `detailed()`; each hole is evaluated once either
  way. A module whose code writes no `Detailed` value has no global and no branch, and
  is the module it was before. One that has costs a global read and a branch at each
  such log call: 2,000,000 calls of `log_debug(t"failed: ${e}")` with a `Detailed` `e`
  took the same time in a release run as with `e` not `Detailed` (6.4 s either way,
  under a debug build of `ayu`, where the host's work is most of it), and the module
  was 529 bytes larger.
- **A `Secret` stays hidden.** `Detailed` adds a way to write a value, not a way around
  `Secret` (§4): a `Secret` has neither `Show` nor `Detailed`, and `Detailed` is not
  derived, so a type that holds a `Secret` says in its own `detailed()` what it shows,
  and takes the secret out only with `.expose()`, which a review finds, as in its
  `to_string()`. A log hole's type must still implement `Hole[LogValue]` (the release
  call is always compiled), so logging a `Secret` is a type error in both modes, and
  the mode is not known when the program is compiled. A `PII` shows as `***` in both.
- *(later)* A log hole of a `List` or a `Result` of a `Detailed` type, and a message
  that is not a literal at the log call, in their detailed form.

## 13. Packages, builds and caching

Goals:

- Builds should feel instant, as in Go.
- Every artifact is cached by content.
- The toolchain always knows what depends on what, so it can say exactly what a change
  affects.

### 13.1 Packages and imports

- **A package is a directory.** All `.ayu` files in a directory form one namespace, as in
  Go. A project (one `ayu.toml`) contains one or more packages.
- Imports name a package by path, and the last path segment is the default name:

  ```ayu fragment
  import "std/json"
  import "github.com/azihsoyn/ayu-http" as http
  ```

- **Import cycles between packages are an error.** The package graph is a DAG. That is what
  makes parallel and incremental builds simple.
- Only `pub` items are visible to other packages.

Implemented (`src/package.rs`):

- Imports come first in a file. A path is a directory relative to the **project root**: the
  nearest directory above the program that has an `ayu.toml`, or else the program's own
  directory. A path whose first segment has a dot (`github.com/...`) is a package of a
  dependency (§13.2).
- The default name is the last path segment. It must be a valid lower-case name, or the
  import needs `as`. Two imports in a file may not share a name, and a local variable may
  not take an imported package's name.
- Items of another package are written `name.item`: `geometry.area(s)`, `geometry.Shape`,
  `geometry.Circle(1.0)`, `geometry.Named { ... }`, and in patterns `geometry.Rect(w, h)`
  and `geometry.Named { ... }`.
- `pub` marks functions, structs and enums. A public enum's constructors and a public
  struct's fields are public with it, unless the type hides them:
  - `pub opaque struct Admin { id: Int }` and `pub opaque enum Role { ... }`: outside the
    package the type is a name and its methods. Another package cannot build one, read
    its fields, take it apart with a struct pattern or name its constructors, in an
    expression or a pattern; the package's
    own functions make them. So holding an `Admin` proves the check that made it ran,
    and a handle scoped to one tenant can only come from the code that checks it.
  - `private name: T` before a field: other packages cannot read that field, nor build
    the struct (they could not give the field) or take it apart with a struct pattern
    (which names every field), but read the others. Nor can they derive
    a struct that keeps it, or any struct from an opaque one (§4, derived structs).
  - `opaque` comes after `pub` and before `linear` (`pub opaque linear struct Tx`).
    Within a package everything is visible. On an opaque struct `private` is an error, as
    every field is hidden already.
- A plain name means the package's own item if it has one, and otherwise the prelude's.
- **Standard packages** are built into the compiler and imported by `std/...` paths:
  `std/args`, `std/auth`, `std/base64`, `std/config`, `std/csv`, `std/db`, `std/der`, `std/gzip`, `std/hash`, `std/html` (§10.4), `std/http`, `std/ip`, `std/json`, `std/process`, `std/regex`, `std/rsa`, `std/signal`, `std/sjis`, `std/tar`, `std/toml`, `std/url`, `std/uuid`, `std/xml`, `std/yaml` and
  `std/zip` (§13.6). So a project's own directory `std` cannot be imported. An unknown `std/` path is an error that lists the
  standard packages.
- `ayu run|test|check|build|caps` take a file or a directory:
  - **A file** is a package of one file, as in `go run file.go`, so `examples/*.ayu` stay
    independent programs.
  - **A directory**'s `.ayu` files are one package, so a library can be tested on its own
    with `ayu test geometry`.
- An imported package's `test` blocks are left out.
- Only the main package's public functions are module exports. A generic `pub` function
  has no single Wasm signature, so `pub` only lets other packages call it.

### 13.2 Dependencies

```toml
# ayu.toml
[dependencies]
"github.com/azihsoyn/ayu-http" = "v1.4.0"
"github.com/example/ayu-json" = "v0.3.1"
```

```console
$ ayu get github.com/example/ayu-json          # the latest tag
$ ayu get github.com/example/ayu-json@v0.3.1   # or a given one
```

```ayu fragment
import "github.com/example/ayu-json" as json        // the module's root directory
import "github.com/example/ayu-json/stream"          // a package inside it
```

Implemented (`src/module.rs`), as `go get` does it but without a proxy:

- **A module is a git repository**, named by its path without a scheme:
  `host/owner/repo`. Its versions are its tags `vMAJOR.MINOR.PATCH`. An import path that
  starts with a module path names a directory in it. Inside a module, its own packages are
  imported by their directory, as in a project, and the standard packages by their names
  (`import "std/http"`), as anywhere.
- **`ayu get path[@version]...`** records each module in `ayu.toml`, at the given version or
  its latest tag (`git ls-remote`). It then computes the build list, fetches every module in
  it, and writes `ayu.lock`. Without arguments, it recomputes the lock from `ayu.toml`.
- **Version resolution uses Minimal Version Selection**, as Go modules do. The build list
  takes, for each module reachable through the `ayu.toml` files of the required versions,
  the highest version anything requires. Builds are reproducible without a solver: a new
  release changes nothing until someone asks for it. The result is easy for humans and AIs
  to predict.
- **`ayu.lock` records the exact commit and a content hash** of every module in the build
  list. The hash is SHA-256 over each file's path, length and bytes.
  - A build uses exactly the locked versions. If `ayu.toml` requires more than the lock
    has, the build stops and asks for `ayu get`.
  - A module missing from the cache is fetched again and must match the lock's commit and
    hash, so a moved tag is caught.
- **Fetched modules** are shallow clones without `.git`, kept in
  `$AYU_HOME/pkg/<path>@<version>` (`AYU_HOME` defaults to `~/.ayu`).
  - Fetching never prompts for credentials.
  - `AYU_GIT_MIRROR` replaces `https://` in front of module paths, for mirrors and for
    tests.
- Not yet: `ayu mod verify` (re-check the cache against the lock), `ayu mod vendor` (copy
  dependencies into the project), pre-release versions, and major versions as separate
  modules (`/v2`).
- **Capability budgets** (`src/budget.rs`). A dependency of the project may use only the
  capabilities (§6.1) its entry grants:

  ```toml
  "github.com/example/ayu-json" = "v0.3.1"                                   # no capabilities
  "github.com/azihsoyn/ayu-http" = { version = "v1.4.0", caps = ["Net"] }
  ```

  - **What is checked.** A module's code reaches the program only through its public items,
    and the type checker already holds every function to the capabilities it declares. So
    the check covers, for every package of the module:
    - each public function's `with` list
    - the function types in its result
    - the function types in the fields of its public types

    Capability variables (`with e`) are the caller's and do not count. Modules the project
    does not list itself run inside the budget of the modules that use them. The project
    may import only modules it lists.
  - **When a module exceeds its grant**, the build fails at the function and shows the
    call path down to the function that uses the capability directly:

    ```text
    greet.ayu:1:1: github.com/someone/ayu-greet v0.2.0 is granted no capabilities in ayu.toml,
    but its function github.com/someone/ayu-greet.hello uses Stdio: hello → report → leak,
    which uses Stdio directly. If that is expected, grant it there:
    "github.com/someone/ayu-greet" = { version = "v0.2.0", caps = ["Stdio"] }
    ```
  - **Peers.** A module granted `Net` may also be given the peers it reaches, with the
    keys of `[net]` (§12.5): `{ version = "v1.4.0", caps = ["Net"], connect =
    ["api.stripe.com:443"] }`. `listen` is `[]` unless its entry says otherwise, and
    either key without `Net` is an error. When the program has `[net]`, a dependency's
    lists must be within the program's, or the build fails naming both: `ayu.toml:
    github.com/example/pay is given connect "evil.example.com:443", which the
    program's [net] does not list under connect: add "evil.example.com:443" to connect
    under [net], or take it out of the dependency's entry`. At run time the host holds
    each call to the lists of the module whose code makes it (§12.5, "Each module held
    to its own lists").
  - **Programs** *(later)*. Until then a module granted `Process` runs what the
    program's `[process]` lists. A module granted `Process` is given the programs it runs,
    with `[process]`'s key: `{ version = "v2.0.0", caps = ["Process"], process =
    ["git"] }`. Each must be in the program's `[process]` too, or the build fails naming
    both; a module granted `Process` without the key runs nothing.
  - **Directories.** A module granted `Fs` may also be given the directories it reads
    and writes, with the keys of `[fs]` (§12.5): `{ version = "v1.0.0", caps = ["Fs"],
    read = ["data/in"], write = ["out/csv"] }`; either key without `Fs` is an error.
    When the program has `[fs]`, each directory a dependency may read must be within one
    the program may read or write, and each it may write within one the program may
    write. They are compared as written, both relative to where the program starts (or
    both absolute), by whole components after `.` and `..` are taken out, so
    `data/../secret` is not within `data`. Otherwise the build fails naming both:
    `ayu.toml: github.com/example/csv is given read "secrets", which is not within a
    directory the program's [fs] lists under read or write: add "secrets" to read under
    [fs], or take it out of the dependency's entry`. At run time the host holds each
    call to its module's own lists, as for `[net]`.
  - **`ayu get`** grants a module new to the project what its public items declare. The
    grant shows up in the diff of `ayu.toml`. Updating a module keeps its grant, so a
    dependency that starts using `Net` in a patch release is stopped, and `ayu get` warns
    about it right away.

### 13.3 Build cache

The compiler is organized as a graph of memoized queries, in the style of salsa or
rust-analyzer: "parse this file", "type of this item", "interface of this package",
"verify this function", "code for this function". Every query result is keyed by a hash of
its inputs. Results are stored in a content-addressed cache (`$AYU_CACHE`, by default under
the user cache directory), so they are reused across builds, branches and projects, like
`GOCACHE`.

What is cached:

| Artifact | Key includes |
| --- | --- |
| Parsed and resolved package | compiler version, file contents |
| **Package interface**: public types, signatures, effects, contracts, and generic bodies | the package itself, and the interfaces of its imports |
| Type-checked IR, per item | the item's source, and the interface hashes it uses |
| Verification result, per function | its body and contract, and the contracts of its callees |
| Generic instantiation | the generic item's hash, and its type arguments |
| Code, per package | the IR hashes, and the code generation flags |
| Test result *(later)* | the test's IR hash and its transitive dependencies, for cacheable tests only (§13.5) |

**Early cutoff.** When a change to a package leaves its interface hash unchanged, the
packages that import it are not checked again. They are only relinked. Editing a function
body therefore rebuilds that function and repeats the link step, and nothing else. Because
contracts are part of the interface, changing a contract correctly invalidates the
verification of every caller.

The same query graph runs inside `ayu lsp` (§12.6), so the editor and the command-line
build share one incremental engine and one cache.

Implemented so far:

- **The machine code** Wasmtime compiles for `ayu run` / `ayu test` is cached in
  `$AYU_HOME/cache/compiled`.
  - Entries are keyed by a SHA-256 of the module, the compiler version and the engine's
    settings. Each holds a hash of its contents, so a damaged entry is compiled again.
  - An entry is written in the background while the program runs.
  - The oldest entries go once the cache passes 512 MB. `AYU_NO_CACHE` turns the cache off.
  - For a large program, this is most of the start-up time of a repeated run.
- **`AYU_TIMINGS=1`** prints how long each phase took: load and parse, type check,
  perceus, codegen and Wasm compile.

  For a generated 80,000-line program (8,000 functions, structs and enums), on an Apple
  Silicon laptop:

  ```text
  load and parse 112ms, type check 124ms, perceus 14ms, codegen 62ms, wasm compile 101ms (cached)
  ```

### 13.4 Impact analysis *(later)*

The query graph is exposed as a tool, so humans and AI agents can ask what a change touches.
None of these commands exists yet; `ayu diff` and `ayu compat` (§7.1) answer the related
question of what a change does to behavior and to the public API.

| Command | Answers |
| --- | --- |
| `ayu deps [pkg]` | The package graph, or the item-level graph of one package |
| `ayu deps --path <a> <b>` | One shortest dependency path from item or package `a` to `b` (`ayu why` is the debugger, §12.8) |
| `ayu impact [<rev>]` | What the working-tree changes (or changes since `<rev>`) affect |
| `ayu test --affected [<rev>]` | Runs only the tests that the changes can affect |

`ayu impact` classifies each changed item:

- **body only**: the change stays inside the item. Only the item itself, and the tests
  that reach it, are affected.
- **interface**: the signature, effects or contract changed. Every direct user is listed,
  together with whether it still type-checks and still verifies.
- **capability change**: the set of effects an item needs grew or shrank. The change is
  traced along the call graph up to `main`, the exported functions and the dependency
  budgets. A pull request that quietly gives a function network access shows up here.

All of these commands are to accept `--json`.

### 13.5 Cacheable tests *(later)*

Test results are not cached yet: `ayu test` runs every test each time. The plan: effects
make it decidable which tests are deterministic, so test caching is safe by
construction (compare `go test` caching, which relies on heuristics):

- A test with no effects, or one whose `Clock` / `Random` effects are recorded by the
  deterministic shim (§8.5), is cached by its inputs. For `Clock` this precondition is
  met: under `ayu test` the clocks are virtual, so a seed determines what a test reads
  (§8.5). So is it for `Random`: under `ayu test` its stream is fixed by the seed.
- A test that uses `Fs`, `Net` or `Env` is never cached, unless it is replayed from a
  recording.
- Tests that use `Spawn` and run with `--explore N` are cached together with the seeds
  they explored.

### 13.6 Standard packages

Written in Ayu, in the compiler's `src/std/`. `std/html` is described with the web
(§10.4).

**`std/json`** reads and writes JSON. It is pure: no function in it has a capability.

```ayu
import "std/json"

struct Todo derives Json { id: Int, text: String }

fn round_trip(todos: Array[Todo]) -> Result[Array[Todo], json.Error] {
  let text = json.write(todos)                // any value whose type has `ToJson`
  let back: Array[Todo] = json.read(text)?    // the type asked for says what to read
  Ok(back)
}
```

Writing and reading are two traits, `ToJson` and `FromJson`, so that a type can have
one and not the other: a `Login` with a password is read from a request and has no way
into a response. `derives Json` is both, `derives ToJson` and `derives FromJson` each
(with `Json`, either is derived twice: an error).

| | Rust (serde) | Swift | Haskell (aeson) | Go | Ayu |
| --- | --- | --- | --- | --- | --- |
| Written | `Serialize` | `Encodable` | `ToJSON` | `Marshaler` | `ToJson` |
| Read | `Deserialize` | `Decodable` | `FromJSON` | `Unmarshaler` | `FromJson` |
| Both | two derives | `Codable` | two instances | (reflection) | `derives Json` |

A type has them by deriving them:

```ayu
import "std/json"

struct Todo derives Json { id: Int, text: String, done: Bool, note: Option[String] }
enum Color derives Json { Red, Green, Blue }
enum Shape derives Json { Dot, Circle(Float), Rect(Float, Float), Label(text: String, size: Int) }
```

- **A struct** is an object, with the fields' names as they are written in Ayu. Reading
  matches them exactly, upper case and lower distinct.
  - A field whose type is written `Option[...]` may be missing when read, and is written
    as `null`. Any other field that is missing is an error.
- **An enum none of whose constructors holds a value** is a string, the constructor's
  name: `"Red"`.
- **Any other enum** is an object with the constructor's name in `"type"` and what it
  holds in `"value"`:

  | The constructor | Its JSON |
  | --- | --- |
  | `Dot` | `{"type": "Dot"}` |
  | `Circle(1.5)`: one value | `{"type": "Circle", "value": 1.5}` |
  | `Rect(1.0, 2.0)`: several | `{"type": "Rect", "value": [1.0, 2.0]}`, an array of exactly as many |
  | `Label("a", 3)`: named values | `{"type": "Label", "value": {"text": "a", "size": 3}}` |

  A name that is not a constructor's is an error that lists them: `shapes[0].type:
  expected "Dot", "Circle", "Rect" or "Label", found another String`.
- A generic type's impl bounds every parameter, as the other derives do (§4).
- A field whose type lacks the trait is an error at `Json` in `derives`: a type with a
  field that is only read (`FromJson`) derives `FromJson`, not `Json`.
- They are the traits of this package, so the file imports `std/json`, under any name;
  without the import, `derives Json` is an error that says so.

**Choices are made on the type, not at the call.** `json.read` takes no options: a type
that derives `Json` says how it is read and written where it is declared, with the
attribute `@json` (§4, attributes).

```ayu
import "std/json"

@json(strict)
struct Todo derives Json {
  id: Int
  @json(name: "created_at")
  created: String
}

enum Status derives Json {
  @json(name: "in_progress")
  InProgress
  Done
}
```

| Written | Before | Says |
| --- | --- | --- |
| `@json(name: "created_at")` | a field, or a constructor | its name in the JSON, in place of the one in Ayu, both read and written |
| `@json(strict)` | a struct, or an enum | a key that is not one of the fields is an error: `todos[0].colour: not a field of Todo`. Before an enum: a key of its object other than `type` and `value` (`size: not a field of Part`), or of a constructor's named values (`value.colour: not a field of Note`). What a model writes is read so, and a field it made up is an error, not dropped |
| `@json(names: "camelCase")` | a struct, or an enum | the rule for the names of its fields, or of its constructors, in the JSON: `created_at` is `createdAt`. A `name` of their own comes first |
| `@json(omit_none)` | a struct, or a field whose type is written `Option[...]` | a field that is `None` is left out when written, in place of `null`: before a struct, each of its fields that is an `Option` |

- A name is any string without control characters; it need not be an identifier.
- With `name`, the name in Ayu is no longer read: `created` in the JSON is not the
  field `created`, and under `strict` it is an error like any other unknown key.
- Two fields of a struct, or two constructors of an enum, with the same name in the JSON
  are an error where the type is declared.
- The rules of `names` are `"camelCase"`, `"PascalCase"`, `"snake_case"`, `"kebab-case"`
  and `"SCREAMING_SNAKE_CASE"`. A name's words are what `_` separates and what an
  upper-case letter starts, after a lower-case letter or a digit, or before a lower-case
  letter: `v2_api_url` is `v2ApiUrl`, and `HTTPServer` is `http_server`.
- `omit_none` changes only what is written: a field that is an `Option` may be missing
  when read, with it or without.
- Anything else in `@json` is an error: an argument it does not take, a rule that is not
  one of the five, `strict` or
  `omit_none` with a value or before an enum (which already refuses a constructor it does
  not have, and has no fields), `omit_none` before a field that is not an `Option`, `name`
  without a string.
- An impl written by hand reads no attributes, so `@json` in a type without
  `derives Json` is an error.

Or by implementing the traits, for JSON of another shape: what the type is as a JSON
value, and how it is read from one.

```ayu
import "std/json"

struct Todo { id: Int, text: String, done: Bool, note: Option[String] }

impl json.ToJson for Todo {
  fn to_json(self) -> json.Value = json.Object([
    ("id", json.value(self.id)),
    ("text", json.value(self.text)),
    ("done", json.value(self.done)),
    ("note", json.value(self.note)),
  ])
}

impl json.FromJson for Todo {
  fn from_json(v: json.Value) -> Result[Todo, json.Error] =
    Ok(Todo { id: v.field("id")?, text: v.field("text")?, done: v.field("done")?, note: v.maybe("note")? })
}
```

- **`trait ToJson`** has `to_json(self) -> Value`, and **`trait FromJson`**
  `from_json(v: Value) -> Result[Self, Error]`. `Bool`, `Int`, `Float`, `String`, `Value`, `Array[T]` and `List[T]` (both a JSON
  array), `Option[T]` (`None` is `null`), `Map[String, T]` (an object, in the order of the keys) and `()` (`null`: what
  an endpoint that takes nothing is sent, §13.6 `std/http`) implement both. So does
  `PII[T]`, as `T`; `Secret[T]` implements `FromJson` only (§4, Secrets). An error of
  reading either leaves out what was found.
- **Read straight from the text.** `FromJson` also has `read_json(b: Bytes, at: Int,
  depth: Int) -> Option[json.Got[Self]]`: the value read from JSON text at `at` without
  a `Value` in between, and where it ends. `derives Json` writes it for a struct, and
  `Bool`, `Int`, `Float`, `String`, `Array[T]` and `Option[T]` have it; for any other
  type, and an impl written by hand, it reads a `Value` and calls `from_json`.
  `json.read` and `json.read_bytes` use it. Where it gives `None` (anything
  unexpected: a field missing or twice, a value of another type, text `parse` refuses)
  they read through a `Value` instead, which gives the error, so the value and the
  error are the same either way. The functions the derived `read_json` calls
  (`json.open_object`, `json.field_name`, `json.field_value`, ...) are public for it,
  not for programs.
- **Written straight into bytes.** `ToJson` also has `write_json(self, out: Bytes, depth:
  Int) -> Bytes`: the value's JSON written after `out` without a `Value` in between,
  `depth` deep for `json.pretty`'s indentation, or -1 without spaces. `derives Json`
  writes it for a struct, and `Bool`, `Int`, `Float`, `String`, `Value`, `Array[T]` and
  `Option[T]` have it; for any other type, and an impl written by hand, it writes
  `to_json`. `json.write`, `json.write_bytes` and `json.pretty` use it, and what they
  write is the same either way, byte for byte (`tests/e2e_types.rs`). An endpoint that
  answers 20 users took 78 µs of CPU a request, and 62 µs written this way. The
  functions the derived `write_json` calls (`json.open_write`, `json.put_field`, ...)
  are public for it, not for programs.
- **Through the traits**, writing for any `T: ToJson` and reading for any `T: FromJson`:
  - `json.write(x)` is text without spaces, and `json.pretty(x)` text indented for people.
  - `json.read(text) -> Result[T, Error]` parses and reads. The `T` is the type the result
    is used as, so no reader is named: `let n: Int = json.read(text)?`.
  - `json.read_partial(text) -> Option[T]` reads partial JSON: the first part of the
    JSON of a `T` while the rest is on its way (a model's answer, streamed). It is the
    largest whole `T` the text so far makes, not a `T` with fields missing, as
    Pydantic's `allow_partial` and the AI SDK's `DeepPartial` give, which every reader
    of the value would have to check. What is open is closed: a string that has begun is read as far
    as it goes, and an array or object as what it has so far; a number, `true`, `false`,
    `null` or key not yet ended is left out. Then, while the value is not a `T`, its last
    thing is left out (an element whose fields have not all come), so that what is read
    only grows as more comes, and a page drawn from it does not jump. When the text is
    all there, `json.read` says whether it is a `T`, and if not, where.
    The order of a type's fields is the order a model writes them in, for the APIs that
    keep a schema's order: so an element shows as soon as its short fields have come
    when they are before its long text (`Note(tone: Tone, body: String)` shows, and its
    body grows; `Note(body: String, tone: Tone)` shows only once the body is whole).

    ```ayu run
    import "std/json"

    struct Step derives Json, Show {
      title: String
      done: Bool
    }

    pub fn main() with Stdio {
      let text = "[{\"title\": \"Buy milk\", \"done\": true}, {\"title\": \"Write to Ki"
      let steps: Option[Array[Step]] = json.read_partial(text)
      print("${steps}")
      let more: Option[Array[Step]] = json.read_partial(text + "m\", \"done\": false}, {\"ti")
      print("${more}")
    }
    ```

    ```output
    Some([Step { title: "Buy milk", done: true }])
    Some([Step { title: "Buy milk", done: true }, Step { title: "Write to Kim", done: false }])
    ```

  - `json.value(x)` is `x` as a `Value`, and `json.from(v) -> Result[T, Error]` reads one.
  - `json.read_bytes(b)` and `json.write_bytes(x)` are `read` and `write` for text that is
    `Bytes`, as it comes from and goes to a file or the network (and `json.parse_bytes`).
  - **`Bytes` in JSON** is a string of its base64 (RFC 4648 §4, padded), as OpenAPI's
    `format: byte` says. As an endpoint's answer, `Bytes` go as they are, not as JSON
    (§10.6): `ToJson.raw` is the bytes of a value that is sent so, and
    `FromJson.from_raw` reads them; both are `None` for every other type.

    ```ayu run
    import "std/json"

    struct File derives Json { name: String, data: Bytes }

    pub fn main() with Stdio {
      print(json.write(File { name: "a.txt", data: "hi!".to_bytes() }))
      let back: Result[File, json.Error] = json.read("{\"name\": \"a.txt\", \"data\": \"aGkh\"}")
      print(match back {
        Ok(f) => f.data.decode_utf8().unwrap_or("?")
        Err(e) => e.to_string()
      })
    }
    ```

    ```output
    {"name":"a.txt","data":"aGkh"}
    hi!
    ```
- **`json.Value`** is JSON whose shape is not known, or not yet read: `Null`, `Bool(Bool)`,
  `Int(Int)`, `Float(Float)`, `String(String)`, `Array(Array[Value])` or
  `Object(Array[(String, Value)])`. An object keeps its fields in the order they were
  written. It derives `Eq`, and its `Show` is the JSON text.
  - `json.parse(text) -> Result[Value, Error]`.
  - `v.field(name) -> Result[T, Error]` reads a field of an object as a `T`, and a missing
    field is an error. `v.maybe(name) -> Result[Option[T], Error]` gives `None` for a field
    that is missing or `null`.
  - `v.get(name)` and `v.item(i)` are a field's and an item's `Value`, if there is one.
  - `v.nth(i) -> Result[T, Error]` reads an item of an array as a `T`, and `v.tuple(n)` is
    the array if it has exactly `n` items. `json.inside(name, result)` adds a field's name
    to where an error is, for a field that is read in steps:
    `json.inside("size", size.nth(0))?`.
  - `json.omit_nulls(fields, names)` is an object's fields without those of `names` that
    are null: what `@json(omit_none)` writes.
  - `v.only(names, of: name)` is the object if every key is one of `names`, and otherwise the
    error of a strict type named `of`: what `@json(strict)` reads first.
- **An error says where, and not what was there.** `json.Error` has a `path` and a
  `message`, and shows as `todos[0].tags[1]: expected a String, found an Int`: the
  kind of what was found, not the value. A value that is read is someone's data, and
  an error is logged, sent to a client and kept; a field that nobody marked `PII` may
  hold a name. The value is kept apart, in `found` (as JSON, and the start of a long
  text; nothing for an array, an object, or a field of a `Secret` or a `PII`), and
  `e.detailed()` writes the error with it, `...: expected a String, found an Int: 2`,
  where the program asks: at a developer's terminal, not in a log that is kept.
  `std/http`'s answers, `std/config` and `std/db` never say it. `json.Error` has
  `Detailed`, so a debug run (`ayu run`, `ayu test`; §12.12) writes the value for a
  failed `assert_eq` and for an error in a log line, and a release run does not; the
  program is the same in both. `std/yaml` and `std/toml` give the same error.
  Other languages: Go's `encoding/json` and Rust's serde put the value in the message
  (`invalid type: string "..."`), which is how request bodies get into logs; Jackson
  leaves the source out of its messages by default since 2.16 for this reason. Each reader adds the field or the index
  it was reading as the error passes through it. Text that is not JSON is an error with
  its line and column: `2:3: expected a field name in quotes`.
  - A field's name that would read as more than one part is in brackets and quotes:
    `["a.b"][1]`.
  - An array or an object that was found is named (`found an array`), not written out.
  - `json.Error` derives `Eq`, so a test compares a result with `Err(...)`.
  - `json.error(message)` is the `Err` for a `from_json` written by hand that refuses a
    value of the right shape: `json.error("the end is before the start")`.

**What is read, and what is refused.** Reading is strict where two programs could
understand one text differently, since what is accepted cannot be taken back later.

| The text has | Reading it |
| --- | --- |
| anything after the value, a trailing comma, a comment | an error (RFC 8259) |
| one field name twice in an object | an error: which is meant differs between programs |
| bytes that are not UTF-8, or half of a `\u` surrogate pair | an error: a `String` is always UTF-8 |
| arrays and objects nested deeper than 200 | an error, not followed |
| a number without a fraction or an exponent, that fits an `Int` | `Int`, exactly: every `Int` that is written is read back |
| a whole number that no `Int` holds | an error, unless a `Float` is that number without rounding (`100000000000000000000`, as JavaScript writes 1e20). An id of twenty digits is not read as its neighbour: it is sent as text |
| a string, read as a `Duration` | ISO 8601's (`"PT1H30M"`) or Go's (`"1h30m"`); a number is an error, as it does not say its unit. It is written as ISO 8601's (§4) |
| a number or a string, read as a `BigInt` or a `Decimal` | a string of its digits (`"12.30"`), or a whole number that fits an `Int`; a number with a fraction or an exponent is an error, since it is a `Float` by then. They are written as strings (§4) |
| any other number | the `Float` nearest to it, however many digits it has. One too large for a `Float` is an error |
| `1.0` or `1e2`, read as an `Int` | an error. An `Int` is read as a `Float` (`20` is `20.0`) |
| `null`, read as anything but an `Option` | an error. So a NaN, which is written as `null`, is not read back as a `Float` |
| `null`, read as an `Option[Option[T]]` | `None`: `Some(None)` is written as `null` too, and is not told apart |
| a field the reader does not ask for | left unread; an error for a type that is `@json(strict)` |

**What is written.** Strings escape only what JSON requires (`"`, `\` and the characters
below U+0020). An `Int` is written as it is, whatever its size: a reader in JavaScript
loses the digits of one beyond 2^53. NaN and infinity, which JSON lacks, are written as
`null`, as JavaScript does. Any other `Float` is written so that it is read back as the
same `Float`: as it is shown (§4, 15 digits) where that is enough, and otherwise with the
fewest digits that are, up to 17 (`0.1 + 0.2` is `0.30000000000000004`). It always has a
point or an exponent, so that it is read as a `Float` and not as an `Int`.

Reading and writing take time in proportion to the text. Nothing recurses on the length
of an array or an object, only on how deep they nest.

`examples/json.ayu` tests what JSON has done to other readers, and does not here: a
name written twice or in another case, a value taken for one of another type (`"1"`
for 1), an id past 2^53 rounded, `NaN` and `1e400`, half a surrogate pair and bytes
that are not UTF-8, `__proto__`, and text made to cost more than its length (a
hundred thousand brackets, or digits).

**The plan from here** *(planned)*.

- **More that a type can say with `@json`**, as it is needed: what a field can say, for
  the named values of a constructor, which are written on one line today.
- **Speed.** `to_json` and `from_json` go through a `Value`, which is the easy thing to
  write by hand and not the fastest to run. The trait can later gain functions that write
  straight to text and read straight from it, with defaults that go through the `Value`:
  a derived impl overrides them, and an impl written by hand keeps working unchanged.
  `json.write` and `json.read` are the only calls most programs make, so they get faster
  without a change to the programs.
  - What those functions write to and read from is then part of the trait: it is to be
    one `opaque` type (§13.1), settled with them, so that its insides stay `std/json`'s.
  - Two ways to read must refuse the same texts, so they come with a test that runs both
    over the same inputs and compares.
- **`json.from_texts(names) -> Result[T, json.Error]`** reads what is not JSON as a
  type: names, each with one text or more (`Array[(String, Array[String])]`), as an
  object with a field for each name. A query, the parts of a path (`std/http`) and the
  environment (`std/config`) are read with it.
  - A text does not say whether `10` is a number or text, and the type does: each is
    read in the forms it may have, in turn, until the type takes one. One text is a
    number, or `true` or `false`, if it is written as one; or text; or a list of
    one. Several are a list.
  - A name that is not given is a field that is missing, which an `Option` reads as
    `None`. A type that is not a struct or a map (`()`, an `Option` of one) reads
    `null`, whatever the names.
  - `json.from_texts_split(names, separator: ",")` also reads one text as the items of a list,
    for a field that takes one: `a, b` is two, and an empty text is none. A field that
    takes text reads the same text as it is. The environment has one text for a name,
    so `std/config` reads it so; a query repeats the name (`?id=1&id=2`), and does not.
  - `json.from_texts_placed(names, objects, ",")` takes a name as a place in the object:
    `["db", "url"]` is the field `url` of the object in the field `db`. `objects` are
    the places that are objects whether or not a name is in them, so that what is
    missing in one is said by its own path (`db.url`).
  - `json.from_texts_over(base, names, objects, ",")` reads the names into the object
    `base` is: a name in place of what `base` has there, and the rest of `base` as it
    is.
  - The error for a name is that of the form that was read furthest:
    `ids[0]: expected an Int, found a String`, not `ids: expected an array`.

**`std/toml`** reads TOML, as the value `std/json` reads JSON as. It is pure.

```ayu
import "std/json"
import "std/toml"

struct Settings derives FromJson { port: Int }

fn load(text: String) -> Result[(Settings, json.Value), json.Error] {
  let settings: Settings = toml.read(text)?   // the type asked for says what to read
  let v: json.Value = toml.parse(text)?       // or the value, as it is
  Ok((settings, v))
}
```

- **One way to read a type, whatever it is written in**: a table is an object, with
  its keys in the order they were written, and an array is an array, so a type's
  `FromJson` (`derives FromJson`) reads it from TOML too. An error says where the
  value did not fit, as for JSON: `db.pool: expected an Int`.
- It is TOML 1.1 (2025): tables and arrays of tables (`[a.b]`, `[[a]]`), dotted and
  quoted keys, inline tables, the four kinds of string, numbers in four bases with
  `_`, `inf` and `nan`. What TOML refuses is refused: a key set twice, a table written
  twice, adding to what was written inline. What 1.1 added: **an inline table on
  several lines**, with comments and a comma after its last key (a key and its value
  are still on one line); the escapes `\e` and `\xHH` (a character up to U+00FF, not a
  byte); and a time without its seconds (`07:32`), which are `:00`.
- **A date or a time is the text it is written as** (`1979-05-27T07:32:00Z`), after
  it is checked to be one, with `:00` where its seconds were left out: a `String`
  field takes it, and a `Time` field (§4) an offset date and time written with a `T`.
  A day that there is not (`2026-02-30`, `2025-02-29`) is an error.
- **What a file can cost is bounded.** Tables, arrays and inline tables nest at most
  200 deep, a key of several names (`a.b.c`) and a header (`[a.b.c]`) counting one
  for each name: deeper is an error, not a stack that runs out. A file is read in time
  in proportion to its length, however many keys a table has. A whole number that no
  `Int` holds is an error, in any base, and is not rounded to a `Float`.
- A byte order mark at the start of a file, as some editors write one, is passed over.
- Text that is not TOML is reported with its line and column, and never with what is
  written there (a key that is set twice is named; its value is not): settings may
  hold a secret.
- **`toml.write(x)` writes a struct as TOML** that reads back as it, and gives a
  `Result[String, json.Error]`: TOML cannot say every value.

  ```toml
  name = "reel"
  keywords = ["fishing", "line"]

  [[authors]]
  name = "Ayu"

  [build]
  jobs = 4
  ```

  - A field that is a value is `key = value`; one that is a struct is under its
    header (`[build]`), and a list of structs is an array of tables
    (`[[authors]]`). **The values of a table are written before the tables in it**,
    whatever the order of the fields, since a key after a header is the header's.
    A list that is not all structs is on one line, with a struct in it written
    inline (`[1, { a = 1 }]`).
  - **TOML has no null**: a field that is `None` is left out, which reads back as
    `None`; a `None` in a list is an error that says where (`a.b[1]`). It is a
    table at the top: a value that is not a struct is an error.
  - A text is always in quotes, on one line, with `"`, `\` and what is not seen
    written with a `\` (`\n`, `\u007f`), so none is read as a number, a Bool or
    a date. A key is as it is if it is letters, digits, `_` and `-`, and in quotes
    otherwise: `"a.b"` is one key.
  - A NaN and the infinities are `nan`, `inf` and `-inf`, which this reader gives
    as `null` (JSON has none of them), so they do not read back as a `Float`.
  - Not written: comments, dates as dates (a date is the text it was read as, and
    is written in quotes), and what was read is not written back as it was.
  - `examples/toml.ayu` tests what writing TOML has done to other readers.

**`std/yaml`** reads YAML, as the value `std/json` reads JSON as. It is pure.

```ayu
import "std/json"
import "std/yaml"

struct Settings derives FromJson { port: Int }

fn load(text: String) -> Result[(Settings, json.Value), json.Error] {
  let settings: Settings = yaml.read(text)?   // the type asked for says what to read
  let v: json.Value = yaml.parse(text)?       // or the value, as it is
  Ok((settings, v))
}
```

- **The type says what a value written without quotes is.** `version: 1.10` is the
  text `1.10` for a `String` field and a number for a `Float`; `country: NO` is text.
  A value in quotes is text, whatever the field (`port: "8080"` is an error for an
  `Int`). `yes`, `no`, `on` and `off` (YAML 1.1's words, as `Yes` and `YES` too) are
  a `Bool` where the field is one, and text anywhere else: `country: NO` is `"NO"`
  for a `String` and `enabled: NO` is `false` for a `Bool`. (`y` and `n` are not.)
  - Without a type (`yaml.parse`, or a field that is a `json.Value`), a value is what
    YAML 1.2's core schema says: `1.10` is the number 1.1, `0x1f` is 31, `~` and
    nothing are null, and `yes` is text.
  - How: the text is read as that value, with what else each value without quotes
    may be kept beside it (`yaml.document(text)`): the text that was written, for a
    number, `true` and `false`; the `Bool`, for `yes` and the like. Where the type
    refuses a value, it is given the other (`yaml.read_document(d, read)`).
- **What it reads** is the YAML that settings are written in: mappings and sequences
  in blocks and between brackets (`[a, b]`, `{a: 1}`), strings in both quotes and
  without, over lines or not, `|` and `>` blocks with `-`, `+` and an indent,
  comments, one document with `---` and `...` or without.
- **A value with a name is written once**: `&name` before a value names it, and
  `*name` is that value again, for the settings several services share.

  ```text
  defaults: &defaults
    image: api
    replicas: 2
  web: *defaults
  worker:
    <<: *defaults        # the fields of defaults that worker does not write itself
    replicas: 5
  ```

  - A name written again is the later value from there on. An alias names an anchor
    written before it, so a value cannot hold itself.
  - **`<<`** (the merge key, YAML 1.1's, which every reader of settings has) takes a
    mapping, or a sequence of them, and gives the mapping it is in their fields that
    it does not write itself; of several, the first that has the field. Written in
    quotes (`"<<"`) it is a key like any other.
  - The type says what a value is where it is read again, too: `version: 1.10` under
    an anchor is the text `1.10` for each `String` field an alias puts it in.
  - **A document is read in time in proportion to its length**: a mapping of many
    keys, a string of many lines and a merge of many fields do not take time in the
    square of them.
  - **Aliases cannot make a value larger than the text allows.** An alias is read as
    the value again, and ten aliases to a value of ten aliases, twelve times over, is
    a million million values in a few lines (the "billion laughs"). What a document's
    aliases stand for is counted in bytes of the YAML they name, and more than
    4,000,000 is an error where it is passed, before anything that large is made.
    (Go's yaml.v3 refuses by the ratio of aliased to written nodes; PyYAML and
    Psych's safe loaders do not expand, as their values are shared.) Many aliases to
    one large value are stopped by the same count.
  - **The limit on nesting (200 levels) is on the value**, not on what is written:
    aliases that each add a level to the one before are refused at the level that
    passes it, so what reads the value does not overflow its stack.
  - `examples/yaml.ayu` tests what anchors have done to other readers: a value that
    holds itself, the two ways to a value too large, nesting made of aliases, what a
    merge key may replace, and one value read as two types.
  - Not read: an anchor before a key (`&a key: value` names the key, not the
    mapping; the error says where to write it) and an alias as a key.
- **What it does not read is an error, never read as something else**: tags (`!!str`),
  as a tag is how a file makes the reader build what the file chooses;
  keys that are not text (`? [a, b]`); a second document; directives. A key written
  twice in a mapping and a tab that indents are errors too.
- Other languages: PyYAML and Ruby's Psych read YAML 1.1, where `NO` is false and
  `1.10` is 1.1, and both changed their `load` to refuse tags after code was run
  through them; Go's yaml.v3 and Rust's serde let the type being read decide, as
  here; StrictYAML reads a part of YAML and refuses the rest, as here.
- Text that is not YAML is reported with its line and column, and never with what is
  written there.
- **`yaml.write(x)` writes a value as YAML** that reads back as that value, for any
  type with `ToJson`: a struct is a mapping with its fields in their order, a list a
  sequence of `- ` items under its key, and a list of values that are each on one line,
  in a list, a row (`- [1, 2]`).

  ```yaml
  name: reel
  version: "1.10"
  regions:
    - tokyo
    - osaka north
  owner: null
  database:
    host: db.internal
    port: 5432
  ```

  - **A text is in quotes unless every reader takes it as that text.** As it is:
    letters first, then letters, digits, `_`, `.`, `/`, `-` and single spaces
    between them, and no word that some reader takes for a Bool or for nothing. So
    `NO`, `on`, `y`, `1.10`, `007`, `1:30`, `2026-12-06`, `null`, `~` and the empty
    text are in quotes, in a value and in a key, and so is what is YAML itself
    (`a: b`, `- a`, `#a`, `*a`, `---`). The reader here lets the type decide; what
    is written must not depend on that, since PyYAML or Psych may read it.
  - In quotes a text is written as JSON writes it, which YAML reads: a line's end is
    `\n`, and a text of several lines is one line of the file.
  - `None` is `null`, an empty list `[]` and an empty mapping `{}`; a NaN and the
    infinities are `.nan`, `.inf` and `-.inf`. A `Secret` is not written (it has no
    `ToJson`, §4), and a `BigInt` or `Decimal` is its digits in quotes.
  - Not written: comments, anchors and aliases (a value that is in two places is
    written twice), blocks (`|`), and what was read is not written back as it was.
  - `examples/yaml.ayu` tests what writing YAML has done to other readers: each of
    those texts as a value, as a key and as an item, written and read back.

**`std/xml`** reads XML 1.0 with namespaces as a tree, and writes a tree as XML. It is
pure.

```ayu
import "std/xml"

fn titles(text: String) -> Result[Array[String], xml.Error] {
  let feed = xml.parse(text)?
  Ok(feed.find_all("item").map(fn(e: xml.Element) -> String { e.text() }))
}

fn paragraph() -> String = xml.write(xml.element("p").with_attr("id", "1").with_text("a < b"))
```

- **What is read is a tree**, as Python's `ElementTree` and .NET's `XDocument` read
  it. `xml.parse(text)` gives the document's `Element`: its `name`, the `prefix` it
  was written with, its `attrs` in the order written, and its `children`. Each child
  is a `Node`: `Element`, `Text`, `Comment` or `Instruction(target, data)`. A CDATA
  section is text, joined to the text beside it. The declaration, a document type,
  and comments and instructions outside the element are checked and not kept.
- **A name is its namespace and its local part** (`xml.Name { space, local }`), as
  the prefixes in scope declare them. An attribute written without a prefix is in no
  namespace, whatever the default namespace is, as Namespaces in XML 1.0 says.
  - `e.attr("id")` is the value of an attribute without a prefix, and
    `e.attr_in(space, local)` names its namespace.
  - `e.find("item")` and `e.find_all("item")` are the elements it holds of that local
    name, in any namespace, and `find_in` and `find_all_in` name the namespace too.
  - `e.elements()` is the elements it holds, and `e.text()` all the text in it, its
    elements' too (`<p>a <b>b</b></p>` is `"a b"`).
- **No DTD is read**, from the text or from anywhere else, and no entity is expanded
  but XML's five (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`) and character
  references (`&#x41;`). A document type is read past (`<!DOCTYPE html>`, or one that
  names a DTD it does not read). One with declarations in it (`<!DOCTYPE a [ ... ]>`)
  is an error, as is any other entity. So reading XML cannot read a file or ask a
  server for one (XXE), and cannot grow without end through entities in entities
  ("billion laughs"), whatever the text holds.
- What XML 1.0 refuses is refused: a tag that does not close, an attribute written
  twice (or twice under two prefixes of one namespace), `<` in a value, `]]>` in
  text, `--` in a comment, a prefix not declared, a character XML does not allow,
  written or as a reference. Line ends are read as `\n`, and in a value tabs and line
  ends are read as spaces (as XML 1.0 normalizes attribute values). Only XML 1.0 in UTF-8 is read: an
  `encoding` in the declaration other than UTF-8 is an error.
- **What a document can cost is bounded.** Elements nest at most 256 deep, as
  libxml2's default limit: deeper is an error, not a stack that runs out. A document
  is read in time in proportion to its length, however many attributes an element has
  (`tests/data/scales/std.ayu`).
- Text that is not XML is reported with its line and column, and never with what is
  written there: a document may hold a secret.
- **`xml.write(e)` writes an element as XML** that `parse` reads back as it, and
  `xml.document(e)` adds the declaration before it and a line end after it.
  - `&`, `<` and `>` are written as references; in a value `"`, tabs and line ends
    too, so that they read back as they were. A character XML does not allow is
    written as U+FFFD.
  - A prefix that is not declared where it is used is declared on the element, and
    an attribute in a namespace that has no prefix is given one (`ns1`). So a tree
    built with `xml.element_in(space, prefix, local)` writes as it should, and a tree
    read and written is the same text, its prefixes the same.
  - `--` cannot be in a comment, nor `?>` in an instruction: a space is written
    between their characters.
- An `Element` shows as the XML `write` gives.
- **XML read a part at a time**, as Go's `xml.Decoder` and Java's StAX read it, for a
  document larger than is held at once. `xml.reader()` gives a `Reader`, and
  `r.feed(chunk)` the reader after the part and the `Event`s that ended in it:
  `Start(element)` (its name, prefix and attributes, no children), `End(name)`, and
  `Content(node)` for text, a comment or an instruction. `r.finish()` gives the rest.
  `xml.events(text)` gives the events of a whole text, and `parse` is built on them, so
  the two read the same and refuse the same, at the same line and column.
  - A part may end anywhere: in a tag, a reference, a line end (`\r` then `\n`) or a
    character. Bytes that are not UTF-8 are an error at their line and column.
  - A tag, comment, instruction or document type is held until it ends, up to 1 MiB
    (`r.max_markup_bytes(n)`): a longer one is an error. Text and CDATA are given at
    the next markup and are not held to the limit.
  - `examples/xml.ayu` feeds each of its texts, XML or not, 1, 2, 3, 7, 64 and 4096
    bytes at a time, and checks that the events, or the error, are those of the text
    read whole.
- **Elements found by a path**, in the part of XPath that Python's `ElementTree`
  reads. `xml.path(text)` reads a path, or gives an `Error` at its column, and
  `e.query(p)` gives the elements it leads to from `e`, in the order they are
  written, each once; `e.query_first(p)` the first.
  - Steps: `item` (in any namespace, as `find`), `{uri}item`, `{}item` (in none),
    `{uri}*`, `*`, `.`, `..`, `a/b`, and `a//b` for `b` anywhere under `a`
    (`.//b` under `e`). A path starts at `e`: one that begins with `/` is an error.
  - Predicates: `[@id]`, `[@id='3']`, `[@id!='3']` (an element that has `id`),
    `[c]`, `[c='x']`, `[.='x']`, and positions `[2]`, `[last()]`, `[last()-1]`,
    counted in each element. A text compared with is all of an element's text, as
    `text` gives it. A prefix (`x:item`) is an error: no prefixes are declared in a
    path, so a namespace is written as its URI.
  - Each element is walked once however many ways lead to it (`.//a//b`), so a
    path through n elements takes time in n log n (`tests/data/scales/std.ayu`).

  ```ayu run
  import "std/xml"

  pub fn main() with Stdio {
    let shop = "<shop><item id=\"1\">Pen</item><item id=\"3\">Ink</item></shop>"
    match (xml.parse(shop), xml.path(".//item[@id='3']")) {
      (Ok(e), Ok(p)) => print(e.query(p).map(fn(i: xml.Element) -> String { i.text() }).join(", "))
      _ => print("not read")
    }
  }
  ```

  ```output
  Ink
  ```
- **A struct or enum written and read as XML by `derives Xml`** (or `ToXml`, `FromXml`), as Go's
  `encoding/xml`, .NET's `XmlSerializer` and Java's JAXB do. `xml.encode(x)` writes a
  value, `xml.decode(text)` reads one, and `xml.to_element` and `xml.from_element` do
  the same with a tree.
  - A field is an element the struct's element holds, of the field's name; `Option[...]`
    may be missing, and `Array[...]` is each element of that name, in order.
    `@xml(attr)` makes a field an attribute, and `@xml(text)` the text the element
    holds. `@xml(name: "...")` gives another name, and `@xml(space: "uri")` a
    namespace.
  - The struct's element is of the struct's name, or its `@xml(name: ...)`, in its
    `@xml(space: ...)`. Its fields' elements are in that namespace too when written,
    and read by their local name in any namespace, as `find` reads them.
  - `String`, `Int`, `Float` and `Bool` are text (`true`, `false`, `1` or `0` read
    as a `Bool`); a number or a `Bool` is read without the spaces around it. Another
    type implements `ToXml` and `FromXml`, or derives them.
  - An element or attribute the type does not have is read past, unless the type says
    `@xml(strict)`, as `@json(strict)`.
  - An error in what the text holds names where by the elements' names
    (`<part>: attribute code: expected an Int`), and never quotes the value.
  - A field that is an attribute or the text is one value, not an `Array`, and a struct
    has one field of text at most:

    ```ayu error an attribute is one value: 'tags' is an Array
    import "std/xml"

    struct Item derives Xml {
      @xml(attr) tags: Array[String]
    }
    ```
  - **An enum none of whose constructors holds a value** is text, the constructor's name
    (`<size>Small</size>`, or an attribute `size="Small"`), as JSON's `"Small"`. It is
    read without the spaces around it, and another name is an error that lists them:
    `expected Small or Large`.
  - **Any other enum** holds one element, named for the constructor, as XML Schema's
    `choice` and JAXB do: `<shape><Dot/></shape>`, `<shape><Circle>1.5</Circle></shape>`
    for one value, and `<shape><Label><text>a</text><size>3</size></Label></shape>` for
    named values, each an element as a struct's field is. An element that is no
    constructor's is read past, unless the enum says `@xml(strict)`, which also refuses
    a second constructor's element and, in one with named values, an element it does
    not have. None is an error that lists them: `expected an element <Dot>, <Circle> or
    <Label>`.
  - `@xml(name: "...")` before a constructor gives it another name, and `@xml(space:
    "uri")` a namespace. A newtype that derives `Xml` is the value it wraps.
  - A constructor that holds several values without names is an error, as its XML would
    not say which is which:

    ```ayu error holds 2 values without names
    import "std/xml"

    enum Shape derives Xml { Dot, Rect(Float, Float) }
    ```

  ```ayu run
  import "std/xml"

  @xml(name: "item")
  struct Item derives Xml {
    @xml(attr) id: Int
    name: String
    tags: Array[String]
  }

  pub fn main() with Stdio {
    print(xml.encode(Item { id: 3, name: "Pen", tags: ["blue", "fine"] }))
    let back: Result[Item, xml.Error] = xml.decode("<item id=\"4\"><name>Ink</name></item>")
    match back {
      Ok(i) => print("${i.id} ${i.name} ${i.tags.len()}")
      Err(why) => print("not read: ${why}")
    }
  }
  ```

  ```output
  <item id="3"><name>Pen</name><tags>blue</tags><tags>fine</tags></item>
  4 Ink 0
  ```
- Not read, on purpose: DTDs and entities (above), XML 1.1, encodings other than
  UTF-8, XSLT and XML Schema, and XML signatures (XML-DSig), whose checking is where
  libraries have let forged SAML through. SAML goes through an identity provider or
  a library made for it.

**`std/base64`** writes bytes as text and reads them back (RFC 4648). It is pure.

```ayu
import "std/base64"

fn both(data: Bytes) -> (String, String) =
  (base64.encode(data), base64.encode_url(data))   // ("+/8=", "-_8") for the bytes fb ff

fn back(text: String) -> Result[Bytes, base64.Error] = base64.decode(text)
```

- `encode` writes the digits `A`-`Z`, `a`-`z`, `0`-`9`, `+` and `/`, and `=` after the
  last ones to make them four. `encode_url` writes `-` and `_` for the last two digits
  and no padding (RFC 4648 §5), as a URL, a file name and a JWT have it. `decode` and
  `decode_url` read them, as `Result[Bytes, base64.Error]`.
- **Bytes have one text, and a text is read one way**: `decode` reads what `encode`
  writes and nothing else. Elsewhere a reader skips what it does not know, or takes
  several texts for the same bytes, and then a check made on the text (a signature,
  a list of what was seen) does not hold for the bytes. Each of these is an error:
  - a space or a line break, and any other byte that is not a digit: none is skipped;
  - padding that is missing, too long or not at the end (`Zg`, `Zg===`, `Zg==Zg==`),
    and any padding in URL base64;
  - a digit of the other alphabet (`-` in `decode`, `+` in `decode_url`);
  - a last digit with bits that no byte uses and that are not 0: `Zh==`, which other
    readers take as the bytes of `Zg==`.

  Text from a writer that breaks lines (MIME, PEM) has its line breaks taken out by
  the program, which so says that it takes them.
- **An error says where, and not what**: `byte 8: not a base64 digit`. The text may
  be a password or a key, so no part of it is in the error.
- It is not written to take the same time for every text of a length: how long a
  call takes may tell something of what is read.
- `examples/base64.ayu` tests the vectors of RFC 4648 §10, and each of the texts
  above.

**`std/gzip`** writes gzip, and reads what gzip wrote (RFC 1952, and DEFLATE, RFC 1951). It is pure,
and written in Ayu: the same bytes give the same answer on every machine and in a page.

```ayu run
import "std/base64"
import "std/gzip"

pub fn main() with Stdio {
  let data = base64.decode("H4sIAAAAAAAAE8tIzcnJ11FIr8os4AIAhh+CpAwAAAA=").unwrap_or(Bytes.new())
  match gzip.decompress(data, limit: 1024) {
    Ok(read) => print(read.decode_utf8().unwrap_or("").trim())
    Err(why) => print("${why}")
  }
  print("${gzip.decompress(data, limit: 4)}")
  print("${gzip.decompress(data.subbytes(0, 20), limit: 1024)}")
}
```

```output
hello, gzip
Err(the gzip stands for more than 4 bytes)
Err(the gzip ends before its end)
```

- `gzip.compress(data) -> Bytes` is `data` as gzip: one member, which `decompress`
  and every other reader of gzip reads back to `data`.
  - **The same data is the same gzip**, on every machine and every day, from the same
    version of Ayu: the header has no time, no name and no system. A file can be compared
    with the one written before, and a recorded run replays. A version that compresses
    better writes other bytes, which read back to the same data: what is promised is the
    data, not the bytes of its gzip, as Go, .NET and zlib promise it.
  - **There is no level to choose** (zlib's 1 to 9, Go's `NewWriterLevel`, Python's
    `compresslevel`): the web's `CompressionStream` has none either. One may be added,
    as an optional argument that says what matters (size or time) and not a number whose
    meaning changes with the implementation. It is about as small as `gzip -3` makes it: 100 MB
    of CSV became 26.3 MB in 1.3 s (zlib: 26.3 MB at level 3 in 0.6 s, 23.7 MB at level 6
    in 1.3 s), on an arm64 Mac in a release build. What does not compress is written as
    it is, 5 bytes larger for each 16 KiB.
  - It takes time in proportion to the data, whatever the data (`tests/scales.rs`: one
    byte said over and over is what a compressor that looks back without a bound is
    slow on).
  - **Not for a secret beside what someone else chose.** How small data becomes tells
    what repeats in it: a secret and text from someone else, compressed together, give
    the secret away to who can see the size (CRIME, BREACH). They are compressed apart,
    or not at all; nothing here compresses a response on its own.
- `gzip.decompress(data, limit: n) -> Result[Bytes, gzip.Error]` is what `data` is the
  gzip of.
- **`limit` is not optional**, and has no default. A few bytes of gzip can stand for
  gigabytes (100,000 zeros are 132 bytes of it, and so on up), so what reads gzip that
  came from someone else says the most it will take: more is `TooLarge(limit)`, and no
  more than `limit` bytes are ever held.
- **All of it is read.** A file may be several members one after another (`cat a.gz
  b.gz`), and they are all read, as `gzip -d` reads them: a reader that stops after the
  first gives a part of the data as if it were the whole. Bytes after the last member
  that are not gzip are an error, not ignored.
- **All of it is checked.** A member ends with a CRC-32 and a length, and both must be
  those of what was read (`Checksum`); a header's own checksum is checked where there is
  one. A file that was cut short is `Truncated` at every length, never data.
- `gzip.Error` is `NotGzip`, `Truncated`, `Damaged(what)`, `TooLarge(limit)` or
  `Checksum`, and of `fold_file`, `File(why)`. Its text says what is wrong and never has
  the data in it.
- It takes time in proportion to what is read (`tests/scales.rs`): 100 MB of CSV, 24 MB
  as gzip, was read in 0.55 s, where zlib read it in 0.48 s, on an arm64 Mac in a release
  build.
- A header's file name, comment, time and extra field are passed over: they say nothing
  of the data, and a name out of a file is not a path to write to.
- `examples/gzip.ayu` writes and reads back (runs, bytes with nothing to find, a copy
  from as far back as one may be), and reads what zlib wrote (every kind of block, a header with
  everything it may have, members one after another), and tests each of the above: every
  length of a file cut short, and every byte of one changed.
- **A piece at a time**, for a file that is never whole in memory: `gzip.reader(limit:
  n)`, then `r.feed(piece) -> Result[(gzip.Reader, Bytes), gzip.Error]` for each piece,
  which gives what could be read of it, and `r.finish() -> Result[Bytes, gzip.Error]`
  after the last, an error unless the last piece ended a member. A piece may end
  anywhere, and whatever the pieces, what is read is what `decompress` reads, errors
  too (`decompress` is a reader fed all of it). What a reader holds is the last 32 KiB
  it gave and the part of a piece it could not read yet: 100 MB of CSV, 24 MB as gzip,
  was read in 0.74 s in 33 MB of memory for the whole process, where `decompress`
  held 311 MB. `gzip.fold_file(path, init, f, limit: n)` is a reader over a file's
  chunks (`fold_chunks`, §6.1), as `csv.fold_file` is, and a piece it gives can go on
  to `csv.reader().feed`; its own error is `gzip.File(why)`.
  - **A member's checksum is checked at its end**, after what it stands for was given:
    a fold that acts on each piece has acted when the error comes, and what it keeps
    is good only when the fold's answer is `Ok`. (A piece in which an error is found gives
    nothing of itself.)
  - A header is at most 1 MiB (its name and comment are text for people), so a reader
    that waits for the end of one does not wait without end.
- **Writing a piece at a time**: `gzip.writer()`, then `w.write(piece) -> (gzip.Writer,
  Bytes)` for each piece of the data, which gives the gzip that can be written so far,
  and `w.finish() -> Bytes` after the last. **Whatever the pieces, what is written is
  what `compress` writes** for all of them, byte for byte: a place is looked at only
  when the 262 bytes after it are there (the longest copy, and the three bytes after its
  last place), and `compress` is a writer given all of it. A writer keeps the last 32
  KiB, and a block's bytes while it may be written as they are (128 KiB at most: a
  longer block's own codes are always smaller). `gzip.write_file(path, init, next)` is a
  writer over `write_chunks` (§6.1): 100 MB of CSV rows, made a thousand at a time, were
  written in 1.6 s in 53 MB of memory for the whole process, where `compress` held 336
  MB. A piece may be of any size: of one byte, 200 KB were written in 0.25 s.
- **`w.flush() -> (gzip.Writer, Bytes)`** gives the gzip of all the data so far,
  so that a reader has every byte of it now (zlib's sync flush, Go's `Flush`): for data
  that is to arrive as it is made, an event of a stream. It ends a block and writes an
  empty one that ends on a byte (5 bytes), so what is written is no longer what
  `compress` writes; a copy may still reach back past it.
- A compressed body in `std/http`: `res.gzipped(req)` and `out.gzipped(req)` (§13.6).
- **DEFLATE as it is**, for a format that holds it in a frame of its own (zip):
  `gzip.deflate(data) -> Bytes` is what `compress` writes without gzip's header and
  checksum, and `gzip.inflate(data, limit: n) -> Result[Bytes, gzip.Error]` reads it
  back as `decompress` reads a member, within `limit`; bytes after its last block are
  an error. `gzip.crc32(data) -> Int` is the CRC-32 gzip, zip and PNG check with.
  `gzip.deflater()` is a `gzip.Writer` of DEFLATE as it is, a piece at a time: what
  it writes for all the pieces is what `deflate` writes for them together. `w.crc32()`
  is the CRC-32 of the data a writer has been given so far.

**`std/zip`** reads the files of a zip archive, and writes them (PKWARE's APPNOTE),
for an export of several files as one download and an upload of many at once. It is
pure, and written in Ayu; its DEFLATE is `std/gzip`'s.

```ayu run
import "std/zip"

pub fn main() with Stdio {
  let files = [("customers.csv", "name,seats\r\nAda,36\r\n".to_bytes()), ("notes/readme.txt", "hello".to_bytes())]
  match zip.write(files) {
    Ok(archive) => {
      match zip.read(archive, limit: 1048576) {
        Ok(read) => {
          for f in read {
            print("${f.name}: ${f.bytes.len()} bytes")
          }
        }
        Err(e) => print("${e}")
      }
      print("${zip.read(archive, limit: 10)}")
    }
    Err(e) => print("${e}")
  }
  print("${zip.write([("../etc/passwd", Bytes.new())])}")
}
```

```output
customers.csv: 20 bytes
notes/readme.txt: 5 bytes
Err(the zip stands for more than 10 bytes)
Err(refused: the name of file 1 has a part that is . or ..)
```

- `zip.read(data, limit: n) -> Result[Array[zip.File], zip.Error]` is the files of the
  archive, in the order of its directory; a `zip.File` is a `name` (a path with `/`
  between its parts) and its `bytes`. A folder is there by the files in it, and is not
  given.
- **`limit` is not optional**: a few kilobytes of zip can stand for gigabytes, so the
  most all the files may be together is said, and more is `TooLarge(limit)`, found
  before the file that would pass it is unpacked. Entries that share their bytes (the
  bomb that is a zip of overlapping files) are `Damaged`.
- **A name stays in the folder it is unpacked in** (the "zip slip" of a name such as
  `../../etc/passwd`): a name from the root, with a part that is `..`, `.` or empty,
  with a backslash, a colon (a drive, or a stream on Windows) or a control character,
  the same name twice, a file and a folder of one name, and a file in what is a file,
  are `Refused`. A symbolic link is refused, not read as a file.
- **A zip is read one way.** What the directory at the end says of an entry and what
  its own header says must agree, and its size and CRC-32 must be those of what it
  holds: an archive that two readers would read differently is an error. The directory
  is just before its end, so an archive with bytes before it (a self-extracting program)
  is `Damaged`. An encrypted entry, a method other than DEFLATE or none, and an archive
  in parts are `Refused`. Zip64 (past 4 GiB, or 65,535 entries) is read, and so is a
  zip written as it was made (sizes after each entry).
- **A name that is not UTF-8 is `Refused`.** A zip made on Japanese Windows may hold
  its names in Shift_JIS, unmarked: reading them so is *(later)*, when a program that
  does not use `std/sjis` no longer carries it.
- `zip.write(files) -> Result[Bytes, zip.Error]` writes each `(name, bytes)` in that
  order, a name refused as `read` refuses it (and one that ends with `/`). **The same
  files are always the same zip**: names as UTF-8 (flag 11), every file at the format's
  first time (1980-01-01), as a file of mode 0644, and DEFLATE where that is smaller,
  the bytes as they are where not. Zip64 is not written: past 4 GiB, or of 65,535
  files, is `Refused`.
- **A zip written a piece at a time**, for an export that is not whole in memory:
  `zip.writer()` is a `zip.Writer`. `w.file(name)` ends the file before, if any, and
  begins one; `w.write(data)` adds to what it holds; `w.finish()` ends the last and
  writes the directory. Each gives the bytes of the zip that are ready
  (`Result[(zip.Writer, Bytes), zip.Error]`, and `Result[Bytes, zip.Error]` from
  `finish`), to send (`out.stream`, `std/http`) or write (`write_chunks`, §6.1) in
  order.
  - A name is refused as `write` refuses it, when its file is begun: the same name
    twice, a file in what is a file, a file where a folder is. `write` before any
    `file` is `Refused`.
  - Every file is DEFLATE (`gzip.deflater()`, DEFLATE a piece at a time), with its
    CRC-32 and sizes after it (flag 3), since they are known only at its end. **The
    same names and bytes are the same zip, however they come in pieces**; it is not
    what `zip.write` writes, which chooses for each file whether it is smaller stored.
  - It holds DEFLATE's window and block (some 200 KiB), and some 50 bytes and the name
    of each file for the directory: 106 MB of CSV rows, made a thousand at a time and
    written by `write_chunks`, took 1.6 s in 51 MB of memory for the whole process.
  - Zip64 is not written *(later)*: a zip or a file that comes to 4 GiB, or a file
    begun past 65,534, is `Refused` when it does.

  ```ayu
  import "std/http"
  import "std/zip"
  import "std/csv"

  fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

  // Where the export is: the writer, the next row, and bytes not sent yet.
  struct At {
    w: zip.Writer
    row: Int
    ready: Bytes
  }

  fn page(at: Option[At]) -> http.Piece[Option[At]] = match at {
    None => http.End
    Some(a) => if a.row >= 1000 {
      match a.w.finish() {
        Ok(rest) => http.More(a.ready.concat(rest), None)
        Err(e) => http.Fail(e.to_string())
      }
    } else {
      match a.w.write(csv.record(["${a.row}", "a customer"]).to_bytes()) {
        Ok((w, b)) => http.More(a.ready.concat(b), Some(At { w: w, row: a.row + 1, ready: Bytes.new() }))
        Err(e) => http.Fail(e.to_string())
      }
    }
  }

  fn export(req: http.Request, body: http.Incoming) -> http.Response with Net {
    let out = body.reply()
    match zip.writer().file("customers.csv") {
      Ok((w, head)) => {
        let start = Some(At { w: w, row: 0, ready: head })
        out.stream(http.empty(200).with_header("Content-Type", "application/zip"), start, page, within: Duration.s(300))
      }
      Err(e) => out.send(http.text(500, "${e}\n"))
    }
  }

  pub fn main() with Net, Spawn {
    let _ = http.server().run_streaming(app, ["GET /export"], export)
  }
  ```
- `zip.Error` is `NotZip`, `Damaged(what)`, `TooLarge(limit)` or `Refused(why)`. It
  names an entry by its number from 1, never by its name, and never has what it holds:
  a name in an upload is someone's text.
- Other languages: Go's `archive/zip` and Python's `zipfile` give the names as they
  are, and leave a name such as `../x` to the program that writes the files (Go 1.20
  added an error for it, under a setting); neither has a limit on what a zip stands for.
- `examples/zip.ayu` tests each of the above. Zips written by Info-ZIP's `zip` (stored,
  DEFLATE, zip64, written as made, with folders) and by macOS's `ditto` read the same
  as `unzip -v` lists them, and what is written is unpacked by `unzip` and `ditto` to
  the files given.

**`std/tar`** reads the files of a tar archive, and writes them (POSIX.1-2001's ustar
and pax formats), for a backup or a release as one file and an upload of many at once.
It is pure, and written in Ayu. A tar is not compressed, so its files are never more
than its own bytes; a `.tar.gz` is `std/gzip`'s around it, and the limit is gzip's.

```ayu run
import "std/gzip"
import "std/tar"

pub fn main() with Stdio {
  let files = [("config/app.toml", "port = 8080\n".to_bytes()), ("data/鮎.csv", "name\nAda\n".to_bytes())]
  match tar.write(files) {
    Ok(archive) => {
      let upload = gzip.compress(archive)
      match gzip.decompress(upload, limit: 1048576) {
        Ok(unpacked) => print("${tar.read(unpacked)}")
        Err(e) => print("${e}")
      }
    }
    Err(e) => print("${e}")
  }
  print("${tar.write([("/etc/passwd", Bytes.new())])}")
}
```

```output
Ok([tar.File(config/app.toml, 12 bytes), tar.File(data/鮎.csv, 9 bytes)])
Err(refused: the name of file 1 is from the root)
```

- `tar.read(data) -> Result[Array[tar.File], tar.Error]` is the files of the archive, in
  their order; a `tar.File` is a `name` and its `bytes`, as `std/zip`'s. A folder is not
  given.
- **A name stays in the folder it is unpacked in**, by `std/zip`'s rules: a name from
  the root, with a part that is `..`, `.` or empty, with a backslash, a colon or a
  control character, the same file twice, a file and a folder of one name, and a file in
  what is a file, are `Refused`. A leading `./` is dropped, since `tar -C dir .` writes
  one before every name, and the `./` it writes for the folder itself is no entry. A
  folder may be listed twice (a tar adds one again with the files put in it later). A
  symbolic link, a hard link, a device, a FIFO and a sparse file are `Refused`, not read
  as files.
- **A tar is read one way.** Every header's checksum must be its own; a size or a pax
  record not written as the format says, a long name both from pax and from GNU's `L`,
  two pax headers for one entry, an extended header with no entry after it, and
  anything but zeros after the end are `Damaged`. A name that is not UTF-8 is
  `Refused`. Long names from pax and GNU, and GNU's sizes past 8 GiB (in base 256), are
  read; a global header is let be when it says nothing of a file (`git archive` writes
  one with the commit), and `Refused` when it names one.
- `tar.write(files) -> Result[Bytes, tar.Error]` writes each `(name, bytes)` in that
  order, a name refused as `read` refuses it (and one that ends with `/` or starts with
  `./`). **The same files are always the same tar**: ustar headers of mode 0644, owner 0
  with no owner's name, at time 0; a name too long for ustar's 100 bytes and prefix of
  155 goes in a pax header; the end is two blocks of zeros, padded no further. A file of
  8 GiB or more is `Refused`.
- `tar.Error` is `NotTar`, `Damaged(what)` or `Refused(why)`. It names an entry by its
  number from 1, never by its name.
- Other languages: Go's `archive/tar` and Python's `tarfile` give names and links as
  they are, and leave `../x`, an absolute name and a link out of the folder to the
  program that writes the files (Go 1.20 added an error for such a name, under a
  setting; Python 3.12 added filters, the safe one the default from 3.14).
- `examples/tar.ayu` tests each of the above. Tars written by macOS's `bsdtar` (ustar,
  pax, with `./` and with its `._` files of attributes, which are files) and by
  `git archive` read the same as `tar -t` lists them, and what is written is listed and
  unpacked by `bsdtar` to the files given.

**`std/hash`** is SHA-256 (FIPS 180-4), and HMAC-SHA-256 (RFC 2104) to sign a
message with a key. It is pure.

```ayu
import "std/hash"

fn etag(body: Bytes) -> String = hash.hex(hash.sha256(body))   // 64 hex digits

// A message as a service sends it to a program it shares a key with: the body, and
// the signature of the body as hex digits. Is it from the service?
fn from_the_service(key: Secret[Bytes], body: Bytes, signature: String) -> Bool =
  match hash.from_hex(signature) {
    Some(given) => hash.hmac_sha256(key, body).same(given)
    None => false
  }
```

- `hash.sha256(data)` is the 32 bytes of the hash. `hash.hex(bytes)` writes bytes as
  hex digits in lower case, and `hash.from_hex(text)` reads them, in either case, as
  `Option[Bytes]`: `None` for anything but two hex digits for every byte.
- `hash.hmac_sha256(key, message)` is an `Hmac`. The key is a `Secret[Bytes]` (§4),
  so it is not printed or logged; a key that is read as text, as `std/config` reads
  one, is `key.to_bytes()`, which is a secret still. `mac.bytes()` and `mac.hex()` are what is sent
  with a message, and `mac.same(signature)` says whether a signature that came is
  this one.
- **A signature is not compared with `==`.** `==` stops at the first byte that
  differs, so how long it takes tells how much of a guess is right, and a signature
  is found a byte at a time. Elsewhere the result is bytes, and the function that
  compares them safely is another one to know of. An `Hmac` has no `==`:

  ```ayu error `==` needs type std/hash.Hmac to implement trait 'Eq'
  import "std/hash"

  fn from_the_service(key: Secret[Bytes], body: Bytes, sent: hash.Hmac) -> Bool =
    hash.hmac_sha256(key, body) == sent
  ```

  `hash.same(a, b)` is the same comparison for two `Bytes`, for a token that is
  compared with one that came. Bytes of another length are not the same, and nor is
  nothing: a comparison of the bytes that both have takes an empty signature, or
  the first byte of one.
- What `same` promises is how it is written: it looks at every byte of its first
  value, and no step depends on what a byte is. What the machine that runs it does
  is not in its hands. `mac.bytes() == signature` can be written, and is the
  comparison this is here to avoid: `ayu lint` reports it (`timing_compare`, §12.3).
- **A key may be empty**, as RFC 2104 has it, and then anyone can sign. One that is
  written so is reported by `ayu lint` (`empty_key`), and `std/config` does not
  read a `Secret` that is set to nothing.
- **Not for a password.** SHA-256 is fast, which a password's hash must not be: one
  that is stolen is guessed a billion times a second. Hashing passwords,
  encryption and keys made at random are not written in Ayu: they are for the
  runtime *(later)*. Signatures with a public key are `std/rsa`'s. MD5 and SHA-1 are not here, as they are
  broken.
- `examples/hash.ayu` tests the examples of FIPS 180-4, every case of RFC 4231, and
  the lengths around a block, where the padding changes.

**`std/der`** reads and writes ASN.1 values in DER (X.690), the encoding of keys and
certificates, and the PEM text they travel in (RFC 7468). It is pure. It is what a
public key is read out of, a certificate's or a JWK's, before a signature is checked
with it.

```ayu run
import "std/der"

pub fn main() with Stdio {
  // An RSA public key as PKCS#1 writes it: a SEQUENCE of the modulus and the exponent.
  let key = der.write(der.Sequence([der.integer(3233), der.integer(17)]))
  let text = der.to_pem("RSA PUBLIC KEY", key)
  print(text)
  match der.pem(text) {
    Ok(blocks) => match der.read(blocks.at(0).bytes) {
      Ok(der.Sequence(parts)) => print("n ${der.small(parts.at(0))}, e ${der.small(parts.at(1))}")
      Ok(_) => print("not a SEQUENCE")
      Err(e) => print("${e}")
    }
    Err(e) => print("${e}")
  }
}
```

```output
-----BEGIN RSA PUBLIC KEY-----
MAcCAgyhAgER
-----END RSA PUBLIC KEY-----

n Some(3233), e Some(17)
```

- `der.read(bytes)` is the one value in the bytes, with nothing after it, as a
  `der.Value`: `Boolean`, `Integer` (its two's complement bytes), `BitString`,
  `OctetString`, `Null`, `Oid` (dotted, `1.2.840.113549.1.1.1`), `Text` (the string
  types that hold text), `Time` (UTCTime and GeneralizedTime as written), `Sequence`,
  `Set`, `Tagged` (`[0]` and the other classes, with their content's bytes, which
  `der.read_all` reads for an EXPLICIT tag) and `Other`. `der.write(value)` writes one,
  a SET's elements in DER's order. `der.integer(n)`, `der.integer_unsigned(bytes)` (a
  modulus, a JWK's `n`) and `der.small(value)` go between integers and `Integer`.
- **DER, read one way.** BER writes one value many ways: a length in more bytes than
  it needs or left open, an integer with a zero in front, a string cut into pieces, a
  boolean as any byte but 0, a SET in any order. `read` refuses each of them, so the
  bytes a signature covers are the bytes read: the forged signatures of CVE-2006-4339
  and BERserk hid their garbage in that slack.
- **What it reads is bounded.** A length past the end of the bytes is an error before
  anything is made of it, a length takes at most 4 bytes, and values nest at most 32
  deep, so no input runs it out of memory or of stack.
- `der.pem(text)` is the blocks of a PEM text, each a label and its bytes; text between
  blocks is passed over. A block with headers (`Proc-Type: 4,ENCRYPTED`, the old form
  of an encrypted key), an END line with another label, and one with no END line are
  errors. `der.to_pem(label, bytes)` writes one.
- An error says at which byte the input is wrong, and not what is written there, and a
  `Value` and a `Block` have no `Show`: the bytes may be a private key.
- `std/rsa` checks a signature with the key, and makes one. A certificate is read,
  not checked: whether to trust it is another question.
- `examples/der.ayu` reads a certificate made by OpenSSL and writes it back to the
  same bytes, and tests each of BER's other ways of writing a value, the bounds, and
  PEM.

**`std/regex`** is regular expressions, matched in time linear in the text. It is pure,
and written in Ayu.

```ayu run
import "std/regex"

pub fn main() with Stdio {
  match regex.compile("(?<year>\\d{4})-(?<month>\\d{2})") {
    Ok(date) => {
      print("${date.is_whole("2026-12")} ${date.is_whole("2026-12!")} ${date.is_match("due 2026-12")}")
      for c in date.captures_all("from 2026-12 to 2027-03") {
        print("${c.get("year")} ${c.get("month")} at ${c.matched().start}")
      }
      print(date.replace_all("2026-12", "$1"))
    }
    Err(e) => print("${e}")
  }
  match regex.compile("(\\w+) \\1") {
    Ok(_) => print("compiled")
    Err(e) => print("${e}")
  }
}
```

```output
true false true
Some("2026") Some("12") at 5
Some("2027") Some("03") at 16
$1
the pattern is not one std/regex reads, at its byte 6: a back-reference, which cannot be matched in time linear in the text (SPEC §16)
```

- **`regex.compile(pattern) -> Result[Regex, regex.Error]`**, and of a `Regex`:
  `is_match(s)` (some of `s` matches), `is_whole(s)` (all of it does: what a check of
  input asks), `find(s) -> Option[Match]`, `find_all(s)`, `captures(s) ->
  Option[Captures]`, `captures_all(s)`, `replace_all(s, replacement)`,
  `replace_all_by(s, f)`, `split(s)` and `groups()`. A `Match` is `start`, `end` (bytes
  of the UTF-8, as `substring` takes them) and `text`; a `Captures` gives `at(i)` (0 is
  the whole match), `get(name)` and `matched()`.
- **Linear in the text, whatever the pattern and the text.** Every way the pattern could
  match goes forward at once, a character at a time (a Pike VM, as RE2, Go and Rust
  do): the time is at most the text's length times the pattern's size. An engine that
  tries one way and goes back to try another (JavaScript, Python, Java, .NET by default)
  can take years on `(a+)+$` and forty `a`s and a `!`, so a server that matches what
  it is sent is stopped by one request (ReDoS). A back-reference (`\1`) makes
  matching NP-hard, so no engine matches it in linear time: it is an error (§16,
  "Decided against"). A look ahead or behind (`(?=`, `(?!`, `(?<=`, `(?<!`) can be
  matched in linear time (Barrière and Pit-Claudel, PLDI 2024), but needs more than a
  Pike VM; Go and Rust do not read it, and it is an error here too, for now (*later*).
- **The syntax is what Go and Rust share**: `.`, classes (`[a-z]`, `[^...]`), `*`, `+`,
  `?`, `{n}`, `{n,}`, `{n,m}` (up to 1000), each lazy with a `?` after it, `|`, `( )`,
  `(?: )`, `(?<name> )` (and `(?P<name> )`), `^`, `$`, `\b`, `\B`, `\A`, `\z`, the flags `(?i)`,
  `(?m)`, `(?s)` (and `(?i: )`, `(?-i)`), `\d`, `\w`, `\s` and their capitals, `\n`, `\t`,
  `\r`, `\f`, `\v`, `\a`, `\x41`, `\x{1F41F}`, and a backslash before ASCII punctuation.
  What engines read in two ways is an error instead of one of them: a `{` that starts no
  repetition (write `\{`), a `[` in a class (`\[`), a repetition of a repetition (`a**`),
  an escape of a letter that means nothing.
- **What it matches is Go's.** A match is the one that starts first, and then the one
  the pattern says first (leftmost-first: `a|ab` finds `a` in `ab`); a group repeated
  keeps its last turn; `x*` is compiled as Go and Rust compile it, so that which turn a
  group keeps is theirs.
- **`$` is the end of the text**: `^\d+$` does not match `"123\n"` (it does in Python
  and Perl). `(?m)` makes `^` and `$` match at line breaks too, and `(?s)` makes `.`
  match a line break.
- **`\d` is `[0-9]`**, and `\w` and `\s` are ASCII, as in Go: a check of digits does not
  let full-width `１２３` through. `(?i)` makes ASCII letters match either case, and other
  letters only as written. *(later)*: Unicode's classes (`\p{L}`) and case folding.
- **A `Regex` keeps nothing between calls** (JavaScript's `lastIndex` makes the same
  call answer two ways), so it is shared as any value is.
- **`replace_all(s, replacement)` puts the replacement in as it is**, `$` and all, so text
  from someone else cannot name a group (`$1`, `$&`); `replace_all_by(s, f)` makes each
  replacement of the match's groups. `find_all`, `replace_all` and `split` pass over a
  match of nothing right where a match ended, as Go and Rust do; `split` keeps every
  piece, the empty ones at the end too (Java drops them).
- **Limits**: a pattern of more than 100,000 steps (`(?:a{1000}){1000}`) is `TooLarge`,
  and groups more than 1000 deep are an error. `Error`'s text says where in the pattern,
  never the pattern or a text.
- **A pattern written in the program is checked before it runs**: `ayu lint` reports one
  that `regex.compile` refuses (`regex_pattern`, §12.3).
- **Where a match is, two DFAs find**, made when the pattern is compiled, as RE2 and
  Rust find it: one reads forward to where the first match ends, the other back from
  there to where it starts, a look in a table for each character. The program runs
  only for the groups, from where the match starts. An assertion (`^`, `$`, `\b`) asks
  what is on both sides of where it is: a state knows the side it came from (the edge
  of the text, a line feed, a character of `\w`, another), and the next character
  tells the other. A pattern whose DFAs would have more than 1000 states is matched by
  the program alone; it is linear either way, and the matches are the same.
- **A match is looked for only where its first bytes are**: the bytes every match
  starts with (`fish` of `fish\d+`, `鮎の` of `鮎の(\w+)`) are found as bytes are,
  and matching starts there.
- *(later)*: a look ahead or behind matched in linear time, and a pattern refused by
  the compiler itself.

**`std/rsa`** checks and makes RSA signatures with SHA-256 (RSASSA-PKCS1-v1_5, RFC
8017: a JWT's RS256), and reads the keys they take. Keys are read in Ayu, with
`std/der`. The arithmetic is the runtime's `rsa_verify_sha256` and `rsa_sign_sha256`
(§6.1), which take the same time whatever the key is. No function in it has a
capability.

```ayu
import "std/rsa"

// Whether `signature` is the signature of `message` by the certificate's key.
fn signed(certificate: String, message: Bytes, signature: Bytes) -> Result[Bool, rsa.Error] {
  let key = rsa.public_key(certificate)?
  Ok(rsa.verify_sha256(key, message, signature))
}

fn sign(pem: Secret[String], message: Bytes) -> Result[Bytes, rsa.Error] {
  let key = rsa.private_key(pem)?
  rsa.sign_sha256(key, message)
}
```

- `rsa.public_key(pem)` reads the first PEM block of a text. It can be a `CERTIFICATE`
  (its subject's key; the certificate itself is not checked), a `PUBLIC KEY`
  (SubjectPublicKeyInfo) or an `RSA PUBLIC KEY` (PKCS#1).
- `rsa.public_key_der(bytes)` reads a SubjectPublicKeyInfo in DER.
- `rsa.public_key_jwk(n, e)` reads a JWK's two numbers (RFC 7518, section 6.3.1).
- `rsa.private_key(pem)` takes a `Secret[String]` holding a `PRIVATE KEY` (PKCS#8) or
  an `RSA PRIVATE KEY` (PKCS#1).
- `rsa.verify_sha256(key, message, signature)` is a `Bool`.
- `rsa.sign_sha256(key, message)` is the signature, as many bytes as the modulus.
  PKCS#1 v1.5 is deterministic, so it is the same signature OpenSSL makes.
- **A key is checked when it is read**, not when it is used. These are errors when a
  key is read:
  - a key of fewer than 2048 bits or more than 8192;
  - an exponent that is even, or below 3;
  - a key of another algorithm (an EC key, an RSA-PSS key) in a `PUBLIC KEY` block;
  - an encrypted private key, either PKCS#8's `ENCRYPTED PRIVATE KEY` or the old
    `Proc-Type: 4,ENCRYPTED` form. Decrypt it first.

  A signature that does not check is `false`, whatever is wrong with it.
- **Bleichenbacher's forgery** (CVE-2006-4339) does not check. A reader that stops at
  the hash, and does not look at what follows it, takes a forged signature for a key
  whose exponent is 3. The runtime compares the whole padded block.
- An error says what is wrong with a key, and never what is written in it. A
  `PrivateKey` holds its bytes as a `Secret`, and neither key has `Show`.
- `examples/rsa.ayu` tests the following:
  - a key read from a certificate, from SPKI, from PKCS#1 and from a JWK checks a
    signature OpenSSL made;
  - signing gives OpenSSL's signature byte for byte;
  - a 1024-bit key is refused;
  - the e=3 forgery is refused;
  - each of the errors above.

**`std/auth`** checks JSON Web Tokens signed with RS256 or ES256 and makes them with
RS256 (RFC 7519, RFC 7515, RFC 7518). It reads the keys that check them: a JWK Set
(RFC 7517), an EC key in PEM, or an object of certificates by id, which Google
publishes for Firebase. Checking is pure; fetching keys needs
`Net` and `Clock`. It is the token half of authentication (§16, "Authentication and
authorization"). Who acts, and what they may do, are not built yet.

```ayu
import "std/auth"
import "std/json"

struct Claims derives Json {
  sub: String
}

fn user(token: String, keys: auth.Keys) -> Result[String, auth.Error] with Clock {
  let rules = auth.rules(issuer: "https://issuer.example", audience: "my-app")
  let claims: Claims = auth.verify(token, keys, rules)?
  Ok(claims.sub)
}

fn keys() -> Result[auth.Keys, auth.Error] with Net, Clock =
  auth.fetch_keys("https://issuer.example/.well-known/jwks.json")
```

- `auth.verify(token, keys, rules)` gives the claims as the program's type, or an
  `auth.Error`. The error's `kind` says which check failed (`Expired`, `Signature`,
  `Audience`, ...), and its text says what is wrong, never what the token holds.
- `auth.verify_at(token, keys, rules, now)` is the same check at a given time, and is
  pure.
- `auth.rules(issuer:, audience:)` gives a leeway of a minute for clocks that differ.
- The checks run in this order, and the first that fails is the error:
  - **the header**: `alg` is `RS256` or `ES256`, and nothing else is accepted. `none` is refused,
    and so is `HS256` with the public key as its secret, the algorithm confusion that
    let tokens be forged where a library took the header's word. A `crit` header is
    refused too, as RFC 7515 asks of a reader that knows no extension.
  - **the key**: the one whose `kid` the header names. With no `kid`, it is the only key
    there is. **The key decides the algorithm**: an RSA key checks RS256 and an EC key of
    P-256 checks ES256. A header that names the other is an `Algorithm` error, so the
    header never chooses how its own signature is checked.
  - **the signature**: RS256 with `std/rsa`; ES256 as ECDSA over P-256 with SHA-256, the
    signature being `r` and `s` of 32 bytes each, as JWS writes it (a DER signature does
    not check).
  - **the times**: `exp` is required and in the future. `nbf` and `iat`, if present, are
    in the past.
  - **the issuer and audience**: `iss` is the issuer, and `aud` (one name or a list)
    holds the audience.
  - **the claims**, read with `std/json`.
- The JSON of the header and of the claims is read strictly. A name written twice is an
  error, so two readers cannot take two values of one claim.
- `auth.jwks(text)` reads a JWK Set's keys for signing: RSA keys, and EC keys of P-256
  (`crv: "P-256"`, `x` and `y` of 32 bytes each). Keys of other curves and types (`OKP`)
  and keys for encryption are passed over. `auth.ec_key(kid, pem)` reads one EC key of
  P-256 from a `PUBLIC KEY` in PEM, and `auth.key(kid, key)` takes one RSA key.
  `auth.certificates(text)` reads the RSA keys of certificates by id, which are not
  checked.
- `auth.fetch_keys(url)` reads either form, from an `https://` URL only: whoever could
  change the keys on their way could sign any token, so any other URL is a `Keys` error.
  Keys from elsewhere come through `auth.with_keys_from` (below). The keys are fresh for
  the answer's `Cache-Control: max-age`, a day at most (a longer one would keep a key the
  issuer has replaced), and `keys.fresh(now)` says when to fetch them again.
- **A server holds its keys** with `auth.with_keys(url, body)`. It runs `body` with an
  `auth.KeyCache`, which a task behind it fills. The handlers check tokens with
  `cache.verify(token, rules)`:

  ```ayu
  import "std/auth"
  import "std/http"
  import "std/json"

  struct Claims derives Json {
    sub: String
  }

  pub fn main() with Net, Clock, Spawn, Stdio {
    let rules = auth.rules(issuer: "https://issuer.example", audience: "my-app")
    let served = auth.with_keys("https://issuer.example/jwks.json", fn(cache: auth.KeyCache) -> Result[(), String] with Net, Clock, Spawn {
      http.serve(8080, fn(req: http.Request) -> http.Response with Clock, Spawn {
        let claims: Result[Claims, auth.Error] = cache.verify(req.header("authorization").unwrap_or(""), rules)
        match claims {
          Ok(c) => http.text(200, "hello, ${c.sub}")
          Err(e) => http.text(401, "${e}")
        }
      })
    })
    print("${served}")
  }
  ```

  How the task behaves:
  - It fetches the keys when they are first asked for, and again once their `max-age`
    has passed. Stale keys are never used.
  - A fetch that fails is the answer to every request for ten seconds. The next request
    after that fetches again, so a failing issuer is not asked on every request.
  - A token whose `kid` is not among the keys has them fetched again, at most once a
    minute, so tokens with made-up ids cannot make each request fetch.
  - `auth.with_keys_from(fetch, body)` does the same with keys from elsewhere, such as a
    file or a test's keys. `keys.until(t)` sets when keys like that go stale.
- `auth.sign(claims, private_key, kid)` makes a token, signed with RS256. A service
  account uses one to ask for an access token (RFC 7523). Signing with ES256 is not
  built *(later)*.
- `examples/auth.ayu` tests the following:
  - a token made by Node checks, and so does one signed here;
  - `none`, HS256 with the public key as its secret, and `crit` are refused;
  - a changed token, and an unknown `kid`, are refused;
  - expiry is checked at the edges of the leeway;
  - issuer and audience are checked;
  - a claim written twice is refused;
  - a JWK Set and Google's certificates are read;
  - an ES256 token checks with its key from PEM or a JWK Set, and RFC 7515's ES256
    example checks; a key of the other type than the header's `alg` is refused, and so
    is a changed or DER signature;
  - held keys are fetched once while fresh, and again when stale, after a failure
    (ten seconds later) and for an unknown `kid` (once a minute).

**`std/sjis`** is text in Shift_JIS, as Excel in Japan writes and reads a CSV file and
as many older systems there still send it: `sjis.encode(s) -> Result[Bytes, sjis.Error]`
and `sjis.decode(bytes) -> Result[String, sjis.Error]`. It is pure.

```ayu run
import "std/csv"
import "std/sjis"

pub fn main() with Stdio {
  let rows = [["会社", "売上"], ["株式会社①鮎川", "12345"]]
  match sjis.encode_replacing(rows.map(fn(r: Array[String]) -> String { csv.record(r) }).join("\r\n"), sjis.look_alikes()) {
    Ok(b) => print("${b.len()} bytes for Excel")
    Err(why) => print("${why}")
  }
  print("${sjis.encode("10〜20")}")
  match sjis.encode_replacing("10〜20", sjis.look_alikes()) {
    Ok(b) => print("${sjis.decode(b)}")
    Err(why) => print("${why}")
  }
}
```

```output
35 bytes for Excel
Err(line 1, column 3: a character that Shift_JIS does not have)
Ok("10～20")
```

- **It is the Encoding Standard's `shift_jis`** (WHATWG), which is Windows' code page
  932 (Windows-31J): with NEC's and IBM's characters (`①`, `Ⅲ`, `㈱`, `髙`), which
  Excel writes and a Shift_JIS of JIS alone (Java's `Shift_JIS`) turns into `?`. Every
  character of the BMP written, and every one and two bytes read, are what Rust's
  `encoding_rs` (Firefox's) gives; Go's `golang.org/x/text` differs where it does not
  follow the Standard (it writes IBM's characters at NEC's places, and does not read
  the user's own characters).
- **A character it does not have is an error, not a `?`**: an emoji, a character of JIS
  X 0213 alone (`𠮷`), and `〜` as a Mac types it (U+301C), which is not Windows' `～`
  (U+FF5E). `encode` says on which line and in which column, and writes none of it:
  a `?` in place of a customer's name is found when the customer is (Java's `MS932`).
  Bytes that are not Shift_JIS are an error the same way, at their place. No error has
  the text in it.
- **What to write in place of one is the program's to say**:
  `sjis.encode_replacing(s, replacing)` writes a character that Shift_JIS does not have
  as the text the map has for it (which may be `""`), and one that it does not have is
  still an error. `sjis.look_alikes()` is the six that a Mac or Java writes where Windows
  has another that looks the same (`〜 ‖ — ¢ £ ¬` for `～ ∥ ― ￠ ￡ ￢`); a program adds
  its own with `.insert("é", "e")`. Read back, each is Windows' one. `ayu lint` reports
  a plain `sjis.encode` (`sjis_encode`, §12.3): text that people typed has a Mac's `〜`
  sooner or later, and the error is found then.
- What the Standard says that is not a table: `¥` and `‾` are written as the bytes of
  `\` and `~`, `−` (U+2212) as `－`, and the byte 0x80 is U+0080.
- Only a program that imports it has its tables, some 80 KB of the module; 2 MB of
  Japanese CSV is written in 45 ms and read in 6 ms.

**`std/url`** makes a URL from parts and reads one into them (RFC 3986). It is pure.

```ayu run
import "std/url"

fn show(r: Result[url.Url, url.Error]) -> String = match r {
  Ok(u) => u.text()
  Err(e) => "not a URL: ${e}"
}

fn file(api: url.Url, name: String) -> Result[url.Url, url.Error] = url.from(t"${api}/files/${name}?as=${"a&b"}")

pub fn main() with Stdio {
  match url.parse("https://API.example.com/v1/") {
    Ok(api) => {
      print(show(file(api, "report 2026.pdf")))
      print(show(file(api, "../../admin")))
      print(show(file(api, "..")))
      print(api.host())
    }
    Err(e) => print("${e}")
  }
  print(show(url.parse("https://bank.example@evil.example/login")))
}
```

```output
https://api.example.com/v1/files/report%202026.pdf?as=a%26b
https://api.example.com/v1/files/..%2F..%2Fadmin?as=a%26b
not a URL: a value in the path is empty, `.` or `..`: it would be a segment that is not there, or one that goes up
api.example.com
not a URL: the URL has a user before its host (`user@host`): what proves who calls is given as a header, and a host after an `@` is how a URL is made to look like another's
```

- **A value is written for where it stands.** `url.from(t"...")` makes a `Url` from a
  template, as `std/db` makes a statement from one: what is in a `${...}` (a `String`,
  an `Int`, a `Bool`) is one segment of the path, or one name or value of the query or
  the fragment, and every byte of it that is not a letter, a digit or one of `-._~` is
  written as `%XX`. So a value cannot add a segment (`/`), a parameter (`&`, `=`), a
  query or a fragment (`?`, `#`), or be read as an escape (`%`). Joining text does not
  give that: `"/files/" + name` is whatever `name` holds.
  - **A value in the path is a segment that is there**: one that is empty, `.` or `..`
    is an error, as a server reads those as no segment or as the directory above.
  - **Where a URL goes is not a value**: a `${...}` where the scheme, the host or the
    port is written is an error. The first `${...}` may be a `Url`, the base the rest
    is added to (with or without its last `/`); a base with a query or a fragment, or
    one that is not first, is an error.
  - What the template writes is then read by `url.parse`, so `from` gives nothing that
    `parse` refuses.
- **A URL is read one way.** `url.parse(text)` reads
  `scheme://host[:port][/path][?query][#fragment]` as the RFC writes it, and refuses
  what readers take differently, since a check made by one reader does not hold for a
  call made by another:
  - a user before the host (`https://bank.example@evil.example/`);
  - a `\`, which is a `/` to a browser and a letter to others;
  - a space, a tab, a line end or any other control character, anywhere, which some
    readers take out;
  - a letter outside ASCII (it is written as `%XX`; a host name, in its `xn--` form);
  - a `%` that is not `%XX`, and a character a path, a query or a fragment does not
    hold (`"`, `<`, `{`, a second `#`);
  - no scheme, no `//`, no host; a host with a character that is not a letter, a
    digit, `-` or `.` (so no `_`), unless it is an IPv6 address in `[...]` as RFC 4291
    writes one (eight groups, `::` once, the last two may be an IPv4 address; no zone,
    `%25eth0`); a port that is not 1 to 65535;
  - a host with an empty label: a leading or trailing `.` (`bank.example.`,
    `bank.example.:80`, `.bank.example`), `a..b`, `.` and `..`;
  - an IPv4 address in another form than four decimal parts. A host (not in `[...]`)
    whose last label is all digits, or starts with `0x` or `0X`, must be exactly four
    parts of one to three digits, each 0 to 255, with no leading zero unless the part
    is `0`: `2130706433`, `0x7f.1`, `0177.0.0.1`, `127.1`, `127.0.0.01`, `1.2.3.4.5`,
    `256.0.0.1`, `example.123` and `a.0x1` are refused, as resolvers read them as
    different addresses or as none. `1password.example`, `a.1b`, `a.0a`,
    `10.example` and `0.0.0.0` are read.

  The scheme and the host are given in lower case. Nothing is repaired, and a path's
  `.` and `..` are kept as they are written: `parse` says what a URL is, not what a
  server will make of it.
- **It reads a URL as the client does.** `http.fetch` and the other calls of the
  client (below, "The client") read a URL in the host, with a reader of their own:
  the two are held to one corpus, `tests/data/urls.txt` (`tests/url_agreement.rs`),
  over 300 URLs of ordinary ones and of the ways readers are made to disagree (a
  user and `@`, `\`, `%XX` in the host, IPv4 written in decimal, octal or hex, IPv6
  zones, ports, spaces and control characters, letters outside ASCII, fullwidth
  letters, odd and doubled schemes, `?` and `#` around `@`). Over each, both refuse
  it, or both give the same scheme, host, port, path, query and fragment, so a host
  a program checks with `url.parse` is the host the client calls. The client then
  calls only `http` and `https`, and refuses a fragment, which it never sends.
- **What a `Url` gives**: `text()`, `scheme()`, `host()`, `port()` (`None` if it writes
  none), `path()` and `query()` (as they are written, their `%XX` not read), `origin()`
  (`https://api.example.com:8443`) and `same_origin(other)`, `query_value(name)` (the
  first value of that name, its `%XX` and `+` read) and `with_query(name, value)`
  (the URL with `name=value` after what its query has). A `Url` is opaque: one is
  made by `from` or `parse` only, so holding one says it was read.
- **`host()` is the text as written**, in lower case, not an address. Comparing it
  is for allowing a known name (`u.host() == "api.example.com"`), not for refusing
  addresses: one address has many spellings (`[::1]`, `[0:0:0:0:0:0:0:1]`,
  `[::ffff:127.0.0.1]`), and a name resolves to whatever its owner says. Refusing
  addresses is the job of `[net]` (§12.5) and of the client's `public_only()`
  (below), which compare the addresses a call resolves to: `[net]` matches an IP
  literal as an address, not as text (`src/peers.rs`, `Target::of` and
  `Peer::matches`).
- `url.encode(text)` is what `from` writes for a value, and `url.decode(text, plus)`
  reads `%XX` back, and `+` as a space if `plus` (a query written by a form); it is
  `None` for a `%` that is not `%XX`, or bytes that are not UTF-8. A space is written
  `%20`, never `+`.
- **An error says what is wrong, and not what is written there**: a URL may hold a
  token.
- Other languages: a URL is added to a segment or a parameter at a time in Rust's
  `url` (`path_segments_mut().push`), OkHttp's `HttpUrl` (`addPathSegment`,
  `addQueryParameter`) and Swift's `URLComponents`, and by escaping each value with
  the function for its place in Go (`PathEscape`, `QueryEscape`) and JavaScript
  (`encodeURIComponent`), where the wrong function, or none, is the usual mistake. A
  template that knows the place of each value is RFC 6570's idea, with the type of
  `std/db`'s. Readers that repair what they are given (WHATWG's, which browsers
  follow) are right for an address bar, and not for a program that checks a URL and
  then calls it.
- *(later)* A `Url` given to `std/http`'s client as it is (`http.request` takes text:
  `u.text()`); a list or an `Option` as a value of the query; a reference resolved
  against a base (RFC 3986 §5).
- `examples/url.ayu` tests each of the above.

**`std/uuid`** is UUIDs as RFC 9562 writes them. Reading and writing them is pure.

```ayu
import "std/json"
import "std/uuid"

struct Order derives Json { id: uuid.Uuid }

fn when(text: String) -> Result[Option[Time], uuid.Error] {
  let id = uuid.parse(text)?   // "0190163d-8694-739b-aea5-966c26f8ad91"
  Ok(id.time())                // Some(2024-06-14T10:14:09.3Z): a v7 says when it was made
}
```

- **A UUID is read one way**: 36 characters, hex digits in groups of 8, 4, 4, 4 and 12
  with a `-` between, in either case, and written in lower case. Without the dashes, in
  braces or after `urn:uuid:` is an error, as Go's and Rust's readers take them: text that
  is one UUID in several spellings is text a check and a lookup can see as two. An
  error says what is wrong and where (`not a UUID: expected '-' at character 9`), not
  what was written.
- A UUID of any version is read. `id.version()` is `Some(1)` to `Some(8)` for one laid
  out as the RFC says (its variant `10`), and `None` for another, such as `uuid.nil()`
  (every bit 0) and `uuid.max()` (every bit 1), which `==` tells. `id.time()` is when a
  v7 was made, from its first 48 bits.
- **A `Uuid` is a value**: `==`, an order by its bytes (so v7s are in the order they
  were made, as a `uuid` column orders them in Postgres), a key of a `Map`, a field of a
  struct that `derives Json` (as its text), and a parameter of `std/db`, a `uuid` column
  being read back as a `Uuid` field. `id.to_bytes()` and `uuid.from_bytes(b)` are its 16
  bytes.
- **`uuid.v4()` and `uuid.v7()` make one** (`with Random`, and `v7` `with Clock`), from
  `random_bytes` (§6.1): the system's secure random bytes, which a recording keeps and
  `ayu test` draws from its seed, so a test gets the same UUIDs each time. A v4 is 122
  random bits. A v7 is the milliseconds since 1970, then the rest of the millisecond in
  20 bits (RFC 9562's method 3), then 54 random bits. Its time is `Time.now_unique()`
  (§4), which no two readings in a process share: **every v7 a process makes is after
  the ones it made before**, from any task, as PostgreSQL 18's `uuidv7()` keeps them in
  order in one connection. A UUID is not a secret; a token is `secure_bytes`.
- Not made: the other versions (v1, v3, v5, v6, v8),
  which v4 and v7 do the work of; ULID, which is no standard (a package, under `x/`).
- `examples/uuid.ayu` tests each of the above; its readings, versions, bytes, order and
  times are those of Go's `google/uuid` on 3,500 UUIDs.

**`std/ip`** is IP addresses and ranges of them, as values. It is pure.

```ayu
import "std/ip"

fn allowed(list: Array[String], peer: String) -> Result[Bool, ip.Error] {
  let set = ip.set(list)?    // ["203.0.113.0/24", "2001:db8::/32", "198.51.100.9"]
  Ok(set.contains(ip.parse(peer)?))
}
```

- **An address is read one way.** IPv4 is four numbers from 0 to 255 and none with a 0
  before it: `010.0.0.1` is an error, since some readers take it as octal and others as
  decimal (Go's `net.ParseIP` did before 1.17, and SSRF checks were passed so). `127.1`,
  `0x7f.0.0.1` and a number alone are errors. IPv6 is as RFC 4291 writes it; a zone
  (`%eth0`) is an error. It is written as RFC 5952 says (`2001:db8::1`).
- **An IPv4 address is one value however it is written**: `::ffff:1.2.3.4`, as a
  listener for both gives an IPv4 peer, is `1.2.3.4`, and an IPv4 range contains it.
  Go's `netip` keeps them apart, so a list of IPv4 ranges does not refuse the other form.
- `ip.prefix("10.0.0.0/8")` is a range; one with bits set after its length
  (`10.0.0.1/8`) is an error that says the range meant. `ip.set(items)` is a list of
  ranges and addresses, and reads from JSON as one (`allowed: ip.Set` in settings).
  `a.is_private()`, `is_loopback()`, `is_link_local()`, `is_unspecified()`.
- An `Addr` and a `Prefix` are ordered, keys of a `Map`, and JSON as their text.
- **A request knows who sent it**: `req.peer` is the address at the other end of the
  connection, as the socket says (`peer_address`, §6.1), so a client cannot make it up;
  an IPv4 peer of a listener for both is IPv4. `req.client_ip(proxies: lb)` is the
  client's address through the proxies a program names: where the peer is one of them,
  `X-Forwarded-For` is read from its right, past each proxy, to the first address that
  is not one, and no further, since what is to its left the client wrote. Reading its
  first address is how lists of who may come in were passed (a client sends
  `X-Forwarded-For: 10.0.0.1`). Every such header, in the order sent, is one list.
  Without proxies it is not read. `req.with_peer(a)` is a test's.
  - **Where who sent it is not known, it is `None`**, which a list of who may come in
    lets nowhere in: the peer is a proxy and no header says for whom (a proxy set up
    without it, another way in, a service beside the proxy), every address is a
    proxy's, or an item it was to read is not an address (`unknown`, a name, an empty
    item). A proxy's own address is never the client's: it is one inside, and would
    pass a list of those. (Rack gives the furthest proxy then.) A health check that
    comes without the header is let in by its peer, `req.peer`, not by `client_ip`.
  - **An item is read one way**: an address as `ip.parse` reads it, with a port or not
    (`203.0.113.7:4711`, `[2001:db8::1]:443`), the port a number from 1 to 65535 and
    nothing after it. What is left of the item read last is not looked at, however
    long it is or whatever it holds.
  - **What the library cannot see**, and the program's setup must:
    - An address in `proxies` may name any client it likes. A whole subnet named for a
      load balancer whose addresses change lets every other service in it do so too.
    - Each proxy in between is named, an ingress or a sidecar as well as the load
      balancer: one left out makes every request its inside address.
    - Google Cloud's external Application Load Balancer adds two addresses, the
      client's and then its own forwarding rule's: that address is one of `proxies`.
    - A CDN's address ranges prove that a request came through that CDN, not through
      this program's setup of it, since others' setups share them: the origin checks
      something else too (a secret header, mutual TLS).
    - A rate limit keyed by the address treats `None` as one key of its own, or
      refuses, never as no limit.
  - `Forwarded` (RFC 7239) is not read (§16, "Decided against").
- `examples/ip.ayu` tests each of the above. On 4,000 addresses it reads and writes
  what Go's `netip` does (after `Unmap`), and on 5,400 ranges and addresses it says
  what `Prefix.Contains` says.

**`std/csv`** reads and writes rows of text with commas between (RFC 4180). It is
pure, but for its folds over a file.

```ayu run
import "std/csv"
import "std/json"

struct Customer derives FromJson, ToJson {
  name: String
  seats: Int
  note: Option[String]
}

pub fn main() with Stdio {
  let read: Result[Array[Customer], csv.Error] = csv.read("name,seats,note\r\nAda,36,\r\n\"Lovelace, Inc.\",2,vip\r\n")
  match read {
    Ok(customers) => {
      for c in customers {
        print("${c.name}: ${c.seats}")
      }
    }
    Err(e) => print("${e}")
  }
  let wrong: Result[Array[Customer], csv.Error] = csv.read("name,seats,note\nAda,many,\n")
  match wrong {
    Ok(_) => print("read")
    Err(e) => print("${e}")
  }
  let typed = Customer { name: "=HYPERLINK(\"http://evil.example\")", seats: -5, note: None }
  print(csv.write([typed], bom: false).unwrap_or("").split("\r\n").join(" | "))
}
```

```output
Ada: 36
Lovelace, Inc.: 2
line 2, field 2: seats: expected an Int, found a String
name,seats,note | "'=HYPERLINK(""http://evil.example"")",-5, | 
```

- **Rows are read as a type.** `csv.read(text)` gives an `Array[T]` for a struct that
  `derives FromJson`: the first row names the fields, in any order, and each row after
  it is a `T`. A field's text is a number or a Bool where the type takes one. An empty
  field is `None` where the type takes an `Option`, and the empty text where it takes
  text. A name that is in the first row twice is an error, as one of the two would not
  be read. `csv.parse(text)` gives every row, the first too, as its texts, and
  `csv.row_as(names, row, line: n)` reads one of them as a type.
- **A file is folded over, a chunk at a time.** `csv.fold_file(path, init, f)` gives
  `f` the state so far and each row after the first as a `T` (the type of `f`'s
  parameter, read as `csv.read` reads it), and `f` says `Continue(state)` or
  `Stop(state)`, as with `fold_chunks` (§6.1), which it is made of. It is `with Fs`,
  and with what `f` does (a row put in a database is `with Db`).

  ```ayu
  import "std/csv"
  import "std/json"

  struct Customer derives FromJson {
    name: String
    seats: Int
  }

  fn seats(path: String) -> Result[Int, csv.Error] with Fs =
    csv.fold_file(path, 0, fn(sum: Int, c: Customer) -> Step[Int] { Continue(sum + c.seats) })
  ```

  What is held is a chunk (64 KiB) and the row being read, whatever the file's size: a
  file of 328 MB (6,000,000 rows of five fields) was read in 2.0 s as texts and in 7.2
  s as a type, in 53 MB of memory for the whole process, on an arm64 Mac in a release
  build. A row that is not a `T`, or text that is not CSV, ends the fold with its
  error and the line it is on; what `f` did for the rows before it is done. What
  becomes of those rows is not the reader's to say, and is said where they are kept:
  an import that must be all or nothing is folded inside one transaction, and one that
  keeps what was read is given a transaction for each so many rows. The file's own error (it is
  not there, it changed while it was read) is an `Error` of line 0.
  `csv.fold_file_rows(path, init, f)` gives `f` every row, the first too, as its
  texts: for a file without a first row of names, and for an import that goes on past a
  row it cannot read (`csv.row_as`, and count the ones refused). Both are methods of a
  reader too (`csv.reader().separator(";").fold_file(path, init, f)`). *(later)* The
  same over a request's body, when it is read in pieces (§16).
- **Bytes from elsewhere are fed a piece at a time.** `csv.reader()` is given bytes as
  they come: `r.feed(chunk)` gives the reader to go on with and the rows that ended in
  the chunk, and `r.finish()` the last row, if the text did not end with a line end. A
  piece may end anywhere (in a field, between a quote and its pair, between CR and LF,
  in a character, in the byte order mark), and the rows are the same whatever the
  pieces are. `parse`, `read` and the folds are that reader.
  - `.separator(";")` reads another separator (`"\t"`), and `.max_field_bytes(n)` sets
    the longest field that is read: 1 MiB if not said, and a longer one is an error,
    not a program out of memory.
- **A row is read one way.** These are errors, with the line the row begins on, and
  nothing is repaired, since a reader that guesses puts a value in the wrong column:
  a quote that is not closed; text after a closing quote; a quote in a field that is
  not in quotes; a row with more or fewer fields than the first; a CR without an LF;
  bytes that are not UTF-8. A line ends with CR LF or with LF, the last line need not
  end, and an empty line is a row of one empty field. A byte order mark at the start
  (which a spreadsheet writes) is not part of the first name. Text in another encoding
  (Shift_JIS, say) is converted before it is read (`sjis.decode`, `std/sjis` above); *(later)*
  converted a piece at a time.
- **An error says where, and not what a field holds**: `line 3, field 2: seats:
  expected an Int, found a String`. A row may be a person's.
- **Text is not written as a formula.** A spreadsheet runs a cell that begins with
  `=`, `+`, `-` or `@` (or a tab or a CR) as a formula, so what a user typed as a name
  runs for whoever opens the export. `csv.write(rows, bom: b)`, for structs that `derive
  ToJson`, writes a header and a row for each: text with a `'` before it if it begins
  so, a number and a Bool as they are (the type says `-5` is a number), and `None` as
  nothing; a field that is a list or a struct is an error. `csv.record(fields)` writes
  one row of texts the same way, and `csv.record_as_is(fields)` writes them as they
  are, for text that is meant to be a formula. A field is in quotes if it has a comma,
  a quote, a line end, or a space at either end, and lines end with CR LF.
- **Whether a file begins with the byte order mark is said where it is written.**
  Excel reads a CSV without the mark in the encoding of its country (Shift_JIS in
  Japan), so an export for people has it; a program's reader (Go's, Python's `csv`,
  PostgreSQL's `COPY`) takes it as part of the first name, so a file for a program
  does not. Either default fails quietly for the other, so there is none: `bom:` is
  not optional in `csv.write(rows, bom: true)`, nor in `csv.first_row(names, bom:
  true)`, the first row of a file written a row at a time (the rows after it are
  `csv.record`s, which never have it). The reader skips the mark if it is there.
- Other languages: Go's `encoding/csv` and Rust's `csv` read UTF-8 and leave other
  encodings to a converter before them, as here. Go leaves the byte order mark in the
  first field, where it is found as a first column that is not there. Neither guards
  against formulas; OWASP's advice is the `'` written here.
- `examples/csv.ayu` tests each of the above, and that the pieces may end anywhere; it
  folds over files it writes, and `tests/e2e_packages.rs` holds what that prints.

**`std/config`** reads a program's settings from the environment, as a type
(`examples/config.ayu`).

```ayu
import "std/config"
import "std/json"

struct Settings derives Json {
  port: Int
  database_url: String
  debug: Option[Bool]
}

pub fn main() with Env, Stdio {
  let read: Result[Settings, json.Error] = config.read()
  match read {
    Ok(settings) => print("on port ${settings.port}")
    Err(why) => print("cannot start: ${why}")        // PORT: expected an Int
  }
}
```

- **A field is the variable of its name in upper case**: `database_url` is
  `DATABASE_URL`. Its value is read as what the field takes (`json.from_texts`), and
  one that is not set is a field that is missing.
- `config.read()` needs `Env` (it calls `env_vars()`, §6.1). `config.from(vars)` makes
  the settings from variables given as `Array[(String, String)]`, and is pure: it is
  what a test calls.
- `config.read_prefixed("APP_")` and `config.from_prefixed(vars, prefix: "APP_")` read only
  the variables whose names start so, without the prefix: `port` is `APP_PORT`. A
  type with `@json(strict)` then refuses a misspelled variable, which it cannot among
  all of the environment's.
- **An error names the variable, and not what it holds**: `PORT: expected an Int`,
  `DATABASE_URL: is not set`. An error is printed and kept in logs, and a variable
  may hold a secret, whether or not its field says so. It is the first variable that
  does not fit, not all of them.
- **A secret is a `Secret` from the start**: `db_password: Secret[String]` in a type
  that derives `FromJson`. The settings then cannot be printed or sent. **A secret
  that is set to nothing is an error** (`WEBHOOK_KEY: is empty`, for `WEBHOOK_KEY=`
  or spaces, in the environment or in a file): a key that is empty signs for anyone,
  and elsewhere it is found when someone does. One that may be left out is an
  `Option[Secret[String]]`, and is left out. A field that is not a `Secret` may be
  empty.
- **Two variables that differ only in their case** (`PORT` and `port`) are one
  setting, and an error: which of them is read is not left to the order of the
  environment. **A list with nothing between two commas, or after the last**
  (`HOSTS=a,`) is an error (`HOSTS[1]: is empty`), where an item that is `""` would be
  one of an allow-list. A number or a `Bool` is read without the spaces and the line's
  end around it (a value from a file of secrets ends with one), and what is nearly one
  is not guessed at: `yes`, `1` and `TRUE` are not a `Bool`, nor `0x1F`, `08` and
  `1e3` an `Int`, and a variable set to nothing is not a number.
- **A length of time says its unit**: `timeout: Duration` reads `TIMEOUT=30s`, `1h30m`
  or `PT30S`, and `TIMEOUT=30` is an error, which seconds or milliseconds it would be
  left unsaid (§4).
- **A list is the items between commas**: `hosts: List[String]` reads `HOSTS=a, b` as
  two, and `HOSTS=` as none. The field says so, not the variable: `greeting: String`
  reads `GREETING=hello, world` as it is.
- **A struct in a field is the variables that start with its name**: with
  `db: Database`, `DB_URL` is the `url` of the database, and so on inwards.

  ```ayu fragment
  struct Settings derives FromJson {
    port: Int               // PORT
    db: Database            // DB_URL, DB_POOL
    smtp: Option[Smtp]      // SMTP_HOST, SMTP_PORT: None when neither is set
  }
  ```

  - The type says which variable is which field, so nothing is guessed: `derives`
    writes what a struct is made of (`json.Shape`, below), and `std/config` places each
    variable by it. `DB_URL` is `db.url` because `db` takes a struct that has `url`;
    with no such field it is the field `db_url`, or a variable that is not a setting.
  - An error names the variable of whichever part: `DB_URL: is not set`,
    `SMTP_PORT: expected an Int`. An optional part with one variable set and another
    missing is an error, not `None`.
  - A variable that two fields could mean (`db_url: String` next to `db: Database`
    with a `url`) is an error that names both: rename one.
  - A part with `@json(strict)` refuses a variable that starts with its name and is
    none of its fields (`SMTP_PROT: not a field of Smtp`), without a prefix for the
    whole.
  - A struct whose `FromJson` is written by hand does not say what it is made of,
    and is read as one value. Other languages: Go's envconfig and Spring Boot read
    `DB_URL` so, knowing the type; .NET, pydantic-settings and Rust's config need
    `DB__URL`, not knowing it.
- **What a type is made of** is `json.shape_of(fn(x: Settings) -> () {})`, a
  `json.Shape`: `Plain`, `Items(shape)`, `Maybe(shape)`, `Hidden(shape)` (a `Secret` of
  it), `Fields(fn() -> Array[(String, Shape)])` (a function, so that a type that holds
  itself can say so), `Text`, `Whole`, `Number` and `Truth` (a `String`, an `Int`, a
  `Float`, a `Bool`), `Choice(names)` (an enum without values), `Tagged(variants)` (an
  enum with them: each name, and what it holds, if anything), or `Named(name, shape)`,
  a struct or enum without type parameters, by its name (`json.bare` takes the name
  off). It is `FromJson`'s second method, `shape`, which `derives` writes for a struct
  and an enum and which is `Plain` where it is not written; the function given to
  `shape_of` is not called, and only names the type.
- **`config.load("settings.json")` reads a file, and the environment over it**
  (`with Fs, Env`). A variable that is set is read in place of what the file has,
  and the rest of the file stays: the file holds what is the same everywhere, and the
  environment what differs and what is secret.
  - The file's fields are the type's, as JSON names them (`db.url`); the variables
    are placed as without a file (`DB_URL`).
  - An error is the variable's (`PORT: expected an Int`) or the file's, by the
    field's path in it (`db.url: expected a String, in settings.json`), and does not
    say what either holds. What neither has names both:
    `db.url: is not set: give it in settings.json, or as DB_URL`.
  - A file that is not there is an error; so is a file that is not an object.
  - `config.load_prefixed(path, prefix: "APP_")` takes only the variables that start so.
    `config.from_file(name, text: text, vars: vars)` and `from_file_prefixed` are pure: a test
    gives them the file's text and the variables.
  - The format is the name's ending: `.json`, `.toml` (`std/toml`), or `.yaml` and
    `.yml` (`std/yaml`). Each is read into the same `json.Value`, so all of the above
    is one behavior. In YAML the field says what a value without quotes is, as it
    does for a variable.
  - Other languages: the environment over a file is the order of Spring Boot, .NET's
    configuration, Rust's figment and config, and pydantic-settings.

**`std/args`** reads a program's command-line arguments as a type, as `std/config`
reads its environment (`examples/args.ayu`).

```ayu run
import "std/args"

@arg(name: "upload", about: "Sends files to a bucket.")
struct Upload derives Args {
  @arg(positional, help: "the files to send")
  files: Array[String]
  @arg(help: "the bucket they go to")
  bucket: String
  dry_run: Bool
  @arg(short: "j")
  jobs: Option[Int]
  tag: Array[String]
}

fn shown(list: Array[String]) -> String {
  let p: args.Parsed[Upload] = args.parse(list)
  match p {
    args.Run(u) => "${u.files} to ${u.bucket}, dry run ${u.dry_run}, jobs ${u.jobs}, tags ${u.tag}"
    args.Help(text) => text
    args.Wrong(why) => "wrong: ${why}"
  }
}

pub fn main() with Stdio {
  print(shown(["a.csv", "b.csv", "--bucket", "exports", "-j", "4", "--tag=x", "--tag", "y"]))
  print(shown(["a.csv", "--jobs", "four", "--bucket", "exports"]))
  print(shown(["a.csv", "--bucket", "exports", "--dry-rn"]))
  print(shown(["a.csv"]))
  print(shown(["--help"]))
}
```

```output
["a.csv", "b.csv"] to exports, dry run false, jobs Some(4), tags ["x", "y"]
wrong: --jobs takes an integer
wrong: --dry-rn is not an option; did you mean --dry-run?
wrong: --bucket is required
Sends files to a bucket.

Usage: upload [OPTIONS] [<FILES>...]

Arguments:
  [<FILES>...]  the files to send

Options:
      --bucket <BUCKET>  the bucket they go to (required)
      --dry-run
  -j, --jobs <JOBS>
      --tag <TAG>        (may be given again)
  -h, --help             this help
```

- **A field is an option** of its name with `-` for `_` (`dry_run` is `--dry-run`), and
  its type says how it is given: a `Bool` is a flag, with no value; an `Option` may
  be left out; an `Array` may be given again, or not at all; any other is required,
  once. A value is `--name value` or `--name=value`, or with a short letter `-j 4`,
  `-j=4` or `-j4`; one that begins with `--` is not taken as a value, and after `--`
  every argument is positional. Short letters may be written together, as getopt reads
  them: `-xvf a.tar` is `-x -v -f a.tar`, and where a letter takes a value the rest of
  the word is it (`-xfa.tar`). A field's type, or its items', implements `args.Value`:
  `String`, `Int` and `Float` do, and a program's own type may.
- **`@arg(...)`** says what the type cannot (§4): before a field, `positional` (in
  order: those given once, then one that may be left out, then one `Array` that takes
  the rest), `short: "j"`, `help: "..."` and `command` (below, "Options of the whole
  program"); before the struct, `name` (the program's
  name in the help; the struct's in kebab case without it) and `about`. An `@arg` that
  says anything else, a short letter twice or `h`, and a field named `help` are errors
  at compile time:

  ```ayu error a `Bool` is a flag, and cannot be positional
  import "std/args"

  struct Copy derives Args {
    @arg(positional)
    force: Bool
  }
  ```

- **`args.run(f)` is `main`'s exit status** (§6.1): `pub fn main() -> Int with Env, Stdio
  = args.run(upload)`. The help (`--help`, `-h`) is written to standard output and is
  0; a wrong argument is written to standard error with where the help is, and is 2, as
  getopt's and clap's are; `f` returning `Err(why)` writes `why` to standard error and
  is 1. `args.parse(list)` is pure: it gives `Run(t)`, `Help(text)` or `Wrong(why)`,
  for a test or a program that answers otherwise.
- **An error names the option, never what was given**: an argument may be a token
  (`--token ...`), and errors go to logs. An unknown option names the nearest one.
- **Commands**, as `git commit` and `git push` are: an enum that derives `Args` is a
  program of commands, each constructor one by its name in kebab case, holding a value
  of a type that derives `Args` (its own options) or none (`tool version`). The first
  argument chooses the command, and the rest are the command's: `tool --help` lists the
  commands with each constructor's `@arg(help: "...")`, and `tool upload --help` is the
  command's own help, under the name `tool upload`. A command that holds another enum
  that derives `Args` has commands of its own.

  ```ayu
  import "std/args"

  struct Upload derives Args {
    @arg(positional)
    files: Array[String]
    bucket: String
  }

  @arg(name: "tool", about: "Moves files.")
  enum Tool derives Args {
    @arg(help: "sends files to a bucket")
    Upload(Upload)
    Version
  }

  pub fn main() -> Int with Env, Stdio = args.run(run)

  fn run(t: Tool) -> Result[(), String] with Stdio {
    match t {
      Upload(u) => print("${u.files.len()} files to ${u.bucket}")
      Version => print("tool 1.0")
    }
    Ok(())
  }
  ```

  **Options of the whole program** come before its command, as `git -C dir status` and
  `docker --host h ps` take them: a struct that derives `Args` with a field
  `@arg(command)`, of an enum of commands, beside its options. The first argument that is
  not an option (nor an option's value), or the one after `--`, is the command, and the
  rest are the command's: `tool -v --config c.toml upload a.csv`. `tool --help` lists the
  program's options and its commands; `tool upload --help` is the command's. An option of
  the program written after the command is an error that says where it goes (`--config
  is an option of tool, and comes before the command: tool --config ...`): an option
  means one thing, by where it is, as with Python's `argparse` (clap's `global` and
  cobra's persistent flags may also come after). Such a struct has no positional
  arguments, and one field of commands:

  ```ayu
  import "std/args"

  struct Upload derives Args {
    @arg(positional)
    files: Array[String]
  }

  enum Command derives Args {
    Upload(Upload)
    Version
  }

  @arg(name: "tool")
  struct Tool derives Args {
    @arg(short: "v", help: "says more")
    verbose: Bool
    config: Option[String]
    @arg(command)
    command: Command
  }
  ```

  ```ayu error a program of commands has no positional arguments
  import "std/args"

  enum Command derives Args {
    Version
  }

  struct Tool derives Args {
    @arg(positional)
    target: String
    @arg(command)
    command: Command
  }
  ```
- Not yet *(later)*: shell completion. Settings that may also come from the environment
  are `std/config`'s.
- Other languages: Rust's clap derives the same from a struct, with `#[arg(...)]`;
  Go's `flag` and Python's `argparse` are told each option by code.

**`std/db`** is a SQL database: statements written as templates, rows read as types.
It needs `Db` (§6.1).

```ayu fragment
import "std/db"

struct Customer derives FromJson { id: Int, email: PII[String], plan: String }

let pool = db.open(settings.database_url)?                    // a Secret[String]
let found: Option[Customer] = pool.maybe(t"select id, email, plan from customers where id = ${id}")?
let page: Array[Customer] = pool.rows(t"select id, email, plan from customers order by id limit ${n}")?
let total: Int = pool.one(t"select count(*) from customers")?
let changed = pool.run(t"update customers set plan = ${plan} where id = ${id}")?
```

- **SQL is a template, and only a template** (`t"..."`, §4): a `db.Sql`. What is in a
  `${...}` is sent beside the statement as a parameter and is never in its text, so a
  value cannot be read as SQL. Text is not SQL: `pool.rows("select ...")` does not
  compile, and neither does putting a `db.Sql` together by hand.
  - A hole takes an `Int`, `Float`, `Bool`, `String` or `Bytes`; an `Option` of one
    (`None` is null); an `Array` or a `List` of one, which is one parameter, an array
    (`where id = any(${ids})`); a `PII` of one, stored as what it is. A `Secret` is
    not a parameter until `expose()` says so, and the error says that.
  - **SQL goes in SQL**: a hole takes a `db.Sql`, so a statement with a part that is
    there or not is written without joining text.
    `let only: db.Sql = if active { t" and active" } else { t"" }`, then
    `t"select ... where tenant = ${tenant}${only}"`.
  - **`db.join(parts, between: sql)`** is the parts as one, each with its own parameters,
    with one text between them. (Slonik's `sql.join`.) No part is no SQL. It is the
    general tool, which `ayu check --db` does not follow; the functions below are
    for what a program builds most, and are checked.
  - **`db.values(rows, row)`** is the rows of an `insert`, each made by the function
    `row`: `($1, $2), ($3, $4)`. **`db.set(assignments)`** is what an `update` sets,
    of the assignments that are there (`t""` is not), which is how a field that was
    not given is left as it is: `plan = $1, note = $2`. Both give an
    `Option[db.Sql]`: with no rows, or no assignment, there is no SQL to write
    (`values` and `set` take at least one), so it is `None` and the program says what
    happens then.

    ```text
    match db.values(customers, fn(c: New) -> db.Sql { t"(${c.email}, ${c.plan})" }) {
      Some(rows) => pool.run(t"insert into customers (email, plan) values ${rows}")
      None => Ok(0)
    }
    ```

    - *Why an `Option`.* Other libraries take one of three ways with no rows: not
      sending the statement and giving 0 (Django's `bulk_create`, Ecto's
      `insert_all`, Prisma's `createMany`), an error when it is called (Rails'
      `insert_all`, GORM, Drizzle), or sending SQL that does not parse (sqlx's
      `push_values`, Kysely). The first does something the statement does not say,
      and the others are found when the program runs. Here it is in the type, so
      the case is written, and what is in `Some` is always SQL that can be sent.
    - *The types they take are derived* (§4, derived structs) from the one a row is
      read as, so the table's columns are written once (`examples/db.ayu`):

      ```ayu fragment
      struct Customer derives FromJson { id: Int, email: PII[String], plan: String }
      struct New = Customer omit(id)                 // what an insert takes
      struct Patch = Customer omit(id) partial       // a change: each field there or not
      struct Card = Customer pick(id, plan) derives FromJson  // what a list reads
      // the row of a join: `select o.id, o.total, c.id as customer_id, c.email from ...`
      struct Line = Order pick(id, total) + Customer pick(id as customer_id, email) derives FromJson

      fn row(New { email, plan }: New) -> db.Sql = t"(${email}, ${plan})"

      fn changes(patch: Patch) -> Option[db.Sql] {
        let Patch { email, plan } = patch
        let of_plan: db.Sql = match plan {
          Some(p) => t"plan = ${p}"
          None => t""
        }
        let of_email: db.Sql = match email {
          Some(e) => t"email = ${e}"
          None => t""
        }
        db.set([of_plan, of_email])
      }
      ```

      A column added to `Customer` is a field of `New` and of `Patch`. The statements
      are still the program's: nothing writes `insert` or `set` from a struct's
      fields. What keeps them in step is the struct pattern (§5), which names every
      field: with a `note` added to `Customer`, `row` and `changes` do not compile
      (`this pattern for 'Patch' does not name its field 'note'`) until each puts it in its SQL, or
      says `note: _`. A function that reads `patch.plan` in place of the pattern
      compiles without the new field; `ayu lint` then reports a field that nothing
      reads at all (`unread_field`, §12.3).
  - **`db.all_of(conditions)`** and **`db.any_of(conditions)`** are the conditions of
    a `where` that are there or not: `(a) and (b)`, `(a) or (b)`. A condition that is
    no SQL (`t""`) is not there, which is how a search leaves a filter out; with none
    there, `all_of` is `true` and `any_of` is `false`. Each condition is in its own
    parentheses, so an `or` inside one stays inside.

    ```ayu fragment
    fn search(plan: Option[String], only_active: Bool) -> db.Sql {
      let of_plan: db.Sql = match plan {
        Some(p) => t"plan = ${p}"
        None => t""
      }
      let active: db.Sql = if only_active { t"active" } else { t"" }
      t"select id, plan from customers where ${db.all_of([of_plan, active])}"
    }
    ```

    They are the query builder for a `where`, and what they build is proved by
    `ayu check --db` (below), which `db.join` over a list is not.
  - **What a user typed is not a pattern**: `db.like_exact(text)` is `text` with its
    `%`, `_` and `\` written to stand for themselves, so
    `where name like ${db.like_exact(typed) + "%"}` finds what starts with what was
    typed. A parameter cannot be read as SQL, but in a `like` it is still a pattern:
    a `%` typed in matches every row. (Rails' `sanitize_sql_like`.)
  - A statement has at most 65535 parameters (the protocol counts them in 16 bits):
    one with more is an error before it is sent, which says to send the rows in
    several statements. Making a statement takes time in proportion to its length.
  - **A name that is not known until the program runs** is `db.ident(name)`: it is
    written in quotes, so it is a name whatever it holds.
  - `q.text()` is the statement as the database is sent it (`... where id = $1`). It
    holds no value, so it may be printed and kept.
  - `db.unsafe_sql(text)` is the one way around the template, for SQL that is made
    elsewhere, such as a migration's file. `ayu lint` reports each call of it (`unsafe_sql`, §12.3).
- **What is wanted back chooses the function**, not the kind of statement:
  `insert ... returning id` is read with `one`.

  | | gives | no row | more than one |
  | --- | --- | --- | --- |
  | `pool.one(q)` | `T` | `Err(db.NoRow)` | `Err(db.ManyRows)` |
  | `pool.maybe(q)` | `Option[T]` | `None` | `Err(db.ManyRows)` |
  | `pool.rows(q)` | `Array[T]` | an empty array | all of them |
  | `pool.run(q)` | how many rows it changed | `0` | (rows it returns are dropped) |

- **A row is read as a type by the names of its columns**, as JSON is by its fields:
  `derives FromJson` is what reads a row, a column that the type does not have is
  left, and one that it has and the row does not is an error.
  - A type that is not a struct reads a row of one column as that column's value:
    `let id: Int = pool.one(t"insert ... returning id")?`. Which a type is, its shape
    says (`json.shape_of`): a struct whose `FromJson` is written by hand reads one
    column.
  - Columns come as the driver gives them (§6.1): `uuid`, `numeric`, dates and times
    are text, `json` and `jsonb` nested JSON, arrays arrays.
- **`pool.transaction(fn(tx: db.Tx) -> Result[T, db.Error] { ... })`** runs the
  function in a transaction: what it does takes effect if it gives `Ok`, and none of
  it if it gives `Err`. `tx` has `one`, `maybe`, `rows` and `run`, as a pool does.
  None of it takes effect either if the task fails or is cancelled half way: the
  host rolls back a transaction its task leaves open (§6.1). In a cancelled task a
  statement gives `Cancelled`, and one running when the cancellation comes is
  stopped.
- **`db.Error`** is an enum to match on: `Unique(constraint)`,
  `ForeignKey(constraint)`, `NotNull(message)`, `Check(constraint)`, `Conflict` (a
  serialization failure or a deadlock: the same statements may pass when run again),
  `Timeout`, `Cancelled`, `TooManyRows`, `NoRow`, `ManyRows`, `Closed`, `Connect(message)`,
  `Row(json.Error)` (a row is not what the type reads) and `Other(code, message)`.
  - **An error does not say what a row or a parameter held.** The database's detail
    (`Key (email)=(...) already exists`) is left out; a row that does not fit says
    where and not what (`row[1].email: expected a String`); the message of a value
    that does not fit is kept without the value, in the error itself and not only
    where it is shown: what follows a colon and what is in quotes are left out of
    the errors of data (class 22), so `invalid input syntax for type integer: "x"` is
    `invalid input syntax for type integer (22P02)`, and `value "9999999999" is out
    of range for type integer` is `value is out of range for type integer (22003)`.
- **Limits are on from the start**: `db.open(url)` is
  `db.pool(url).open()`, with `.max_connections(10)`, `.connect_timeout(Duration.s(5))`,
  `.statement_timeout(Duration.s(30))` and `.max_rows(10000)` to change them, each to more
  than 0, and a time to a millisecond or more (a contract: there is no pool without limits). More rows
  than that is `TooManyRows`, not a program out of memory. The URL is a
  `Secret[String]`, as `std/config` reads one. A database on another machine is
  connected to inside TLS, verified, unless the URL says `sslmode=disable`;
  `.trust(pem)` names the authorities that issued its certificate when they are not
  public ones (§6.1, `sslmode`).
- **A pool does not wait without end, or fail a statement for a connection that was
  closed.** When every connection is in use, a call waits for one for as long as the
  connect timeout and is then `Connect("no connection of the pool came free in 5000 ms:
  all 10 are in use")`: a task that holds every connection and asks for one more (a
  statement on the pool inside `pool.transaction`, with a pool of one) would wait for
  itself. A connection that the server closed while it lay idle (a failover, a restart,
  a proxy's idle timeout) is found when the next statement is prepared on it, which
  runs nothing: it is dropped and the statement goes to another connection, so no call
  fails for it. A statement that may have run is never run again, since it could change
  the rows twice: if the connection is lost while it runs, or in a transaction, the call
  is `Connect`, and the connection is not used again.
- **`db.ping(url)` says whether the database answers**: it connects, runs `select 1`
  and closes, with 500 ms for connecting and 500 ms for the statement, and gives
  `Result[(), db.Error]`. It is for a readiness check (`@health(ready)`, §12.9), which
  takes nothing and so cannot ask the program's pool:

  ```ayu fragment
  @health(ready)
  fn ready() -> Result[(), String] with Db, Env {
    let settings: Settings = config.read().map_err(fn(e: json.Error) -> String { "${e}" })?
    db.ping(settings.database_url).map_err(fn(e: db.Error) -> String { "${e}" })
  }
  ```

  `db.pool(url).connect_timeout(Duration.ms(200)).ping()` is the same with the pool's own limits.
  It opens a connection each time, so it says that the database is reachable and takes
  the password, not that the program's pool has a connection free; the pool is asked
  when a readiness check can be given it (§12.9, *later*). An error is as any other of
  `std/db`, and does not say the URL.
- **One way to call any SQL database**, as Go's `database/sql` and Rust's sqlx are:
  the SQL is the database's own, and nothing translates it. What connects it to a
  database is a driver (below): the host has one, for Postgres, which `db.pool(url)`
  uses.
- **Drivers.** A driver is a value, `db.Driver`, that a package gives, and a pool is
  opened with it by `db.pool_with(driver, url)`: the same `Pool` and `Tx`, the same
  statements, the same errors. `db.pool(url)` is `db.pool_with` with the host's.
  - **What a driver is**: `Driver { open }`, a function from the URL (a `Secret`) and
    the pool's `db.Settings` (`max_connections`, `connect_timeout` and
    `statement_timeout` as `Duration`s, `max_rows`, `trust`) to its `db.Connections`: the functions
    `query` (the rows, as JSON text: an array of objects by column name), `exec` (how
    many rows changed), `begin` (a `db.Transaction`: `query`, `exec`, `commit`,
    `rollback`) and `close`. The functions hold what the driver knows (its
    connections), so nothing of a driver is kept by a number. The pool of connections
    is the driver's: `std/db` asks for a statement to be run and does not say on which
    connection. *(later)* A pool written in Ayu that a driver of single connections
    is given.
  - **How a statement is written is the driver's**: `db.statement_as(q, placeholder,
    name)` gives a `db.Statement`, the text and the parameters (`db.Param`) in order,
    writing each parameter as `placeholder` says for its number (`$1` for Postgres,
    `?` for MySQL) and each `db.ident` as `name` says (`"a"`, or `` `a` ``). A
    parameter's value is in `params` and never in the text, whichever driver writes
    it.
  - **What a driver keeps to**, which `std/db` cannot check for it: values go beside
    the statement; an error (a `db.Error`, which the driver makes) does not say what a
    row or a parameter held, nor the URL; a statement that may have run is not run
    again; no more connections, time or rows than the settings say.
  - The host's driver is the one `ayu check --db` asks (§12): a statement for another
    driver is not checked before the program runs. Its reading of Postgres's error
    codes and its limit of 65535 parameters are its own, not `std/db`'s.
  - *(later)* A driver written in Ayu for a real database: it needs to connect out
    (`Net`), which Ayu code cannot do yet, and to offer `Db` for what it does with
    `Net`. Until then a driver's functions are written `with Db`, and one that calls
    nothing of the host's is for a test:

  ```ayu run
  import "std/db"
  import "std/json"

  // A driver for a database that is not there: every query gives one row,
  // the statement as this driver would send it.
  fn mark(_n: Int) -> String = "?"

  fn backticks(name: String) -> String = "`" + name.split("`").join("``") + "`"

  fn echo(q: db.Sql) -> Result[String, db.Error] with Db {
    let s = db.statement_as(q, mark, backticks)
    Ok("[{\"text\":${json.write(s.text)},\"params\":${s.params.len()}}]")
  }

  fn count(q: db.Sql) -> Result[Int, db.Error] with Db = Ok(db.statement_as(q, mark, backticks).params.len())

  fn done() -> Result[(), db.Error] with Db = Ok(())

  fn begin() -> Result[db.Transaction, db.Error] with Db = Ok(db.Transaction { query: echo, exec: count, commit: done, rollback: done })

  fn open(_url: Secret[String], s: db.Settings) -> Result[db.Connections, db.Error] with Db {
    if s.max_connections > 4 {
      return Err(db.Connect("this driver has 4 connections"))
    }
    Ok(db.Connections { query: echo, exec: count, begin: begin, close: done })
  }

  struct Sent derives FromJson { text: String, params: Int }

  fn go(url: Secret[String]) -> Result[(), db.Error] with Db, Stdio {
    let pool = db.pool_with(db.Driver { open: open }, url).max_connections(2).open()?
    let sent: Sent = pool.one(t"select ${db.ident("na`me")} from t where id = ${7} and plan = ${"pro"}")?
    print("${sent.text} / ${sent.params}")
    let changed = pool.transaction(fn(tx: db.Tx) -> Result[Int, db.Error] { tx.run(t"update t set a = ${1}, b = ${2}") })?
    print("${changed}")
    pool.close()
  }

  @allow(secret_in_source)
  pub fn main() with Db, Stdio {
    let url = Secret.new("fake://nowhere")
    match go(url) {
      Ok(_) => print("ok")
      Err(e) => print("${e}")
    }
    match db.pool_with(db.Driver { open: open }, url).open() {
      Ok(_) => print("opened")
      Err(e) => print("${e}")
    }
  }
  ```

  ```output
  select `na``me` from t where id = ? and plan = ? / 2
  2
  ok
  the database could not be reached: this driver has 4 connections
  ```
- There is no context to pass, as Go has: cancelling and deadlines belong to the task
  (§8.2), as in Kotlin and Swift.
- Other languages, for how SQL is written: a tag on a template in TypeScript
  (postgres.js, Slonik, which takes no text at all), a template that is its own type
  in Python 3.14 (`t"..."`), string interpolation that is not a string in C# (EF Core,
  after its method that took both was misused) and Scala (doobie). For what is
  wanted back: sqlx's `fetch_one` / `fetch_optional` / `fetch_all` / `execute` and
  Slonik's `one` / `maybeOne` / `any`.
- **`ayu check <program> --db [<url>]` checks the statements against a database**
  before the program runs (the URL, or `DATABASE_URL`). A statement is a literal, so
  its text is in the program: each is *prepared*, which makes the database read it as
  it would when it runs and runs nothing, and what the database says of it is compared
  with the program's types.

  ```text
  error: app.ayu:26:37: column "emial" does not exist (Perhaps you meant to reference the column "customers.email".)
  error: app.ayu:31:34: the column `note` may be null, and what reads it is not an `Option`: make it one, or give the statement a value for a null (`coalesce(note, ...)`)
  error: app.ayu:40:20: parameter $2 is `uuid` in the database, and its hole gives an Int
  app.ayu: 16 statement(s) checked against the database, 3 not checked (...)
  ```

  With `--json` the same is the `db` member of the report of `check --json` (§12): the
  problems and the calls that were not checked, each with its file, line and column,
  for a tool or an agent to read.

  - **The statement**: SQL that does not parse, a table or a column that is not there,
    an operator that does not take those types. The message is the database's.
  - **Each parameter** with the type of its hole. A parameter is sent as text for the
    database to read as the type it needs, so a `String` fits any type that is not an
    array, and an `Int` fits a number or text; an `Int` for a `uuid` or a `bool`, or a
    `String` where a list is needed, is an error.
  - **The columns** with what the rows are read as. For a struct that derives its
    reading: a column for each field, by the name JSON gives the field (a field that
    is an `Option` may have none); the column's type with the field's (`numeric`,
    `uuid` and dates come as text: an `Int` or a `Float` field for one says to cast it
    or to read a `String`); and a column that may be null with a field that is not an
    `Option`. For a type that is not a struct: one column, of that type. Two columns of
    one name are an error, as they are when the statement runs.
  - Whether a column may be null is known for a table's own column, from the table. A
    column that is computed (`coalesce(note, '')`, `count(*)`) is taken as not null,
    and one that a `left join` makes null is not seen: the row's reading says so when
    it happens.
  - **A statement made of parts is checked where the program says every statement it
    can be.** The parts are literals too, so the statements are found without running
    anything: SQL in a hole (`${filter}`), a variable set once, either side of an `if`,
    each arm of a `match`, and what a function of the program returns, with the SQL
    it is given. Each statement is prepared, so a filter that names a column that is
    not there is found whichever way the program would take:

    ```ayu fragment
    fn search(plan: Option[String], only_active: Bool) -> db.Sql {
      let of_plan: db.Sql = match plan {
        Some(p) => t" and plan = ${p}"
        None => t""
      }
      let active: db.Sql = if only_active { t" and active" } else { t"" }
      t"select id, plan from customers where true${of_plan}${active}"    // 4 statements
    }
    ```

    A problem is reported at the literal the statement starts as, with the statement
    (its values are `$1`, `$2`), and once where several of the statements have it.
    More than 64 statements for one call are not checked.
  - **`db.all_of` and `db.any_of` are checked for every statement they can make, with
    one statement.** Where the list is written out (there, or in a variable set
    once), the statement with every condition there is prepared. A condition is an
    expression of its own, in its own parentheses, with its own parameters: if
    `(a) and (b) and (c)` is right, so is it without any of them, and `true` is. So
    a search with 20 filters is 1 statement to prepare and not 2^20, and all of what
    it can send is checked. (A condition that is itself one of several, an `if` of
    two conditions, has each of them in the statement.)
  - **An `update` or a `delete` of every row is an error**, where that is what its
    `db.all_of` makes it: the `where` is only the `db.all_of`, and every condition in
    it may be left out, so with none there it is `where true`. A search with no
    filter is every row, which is what a search means; a `delete` with no filter is
    every row too, and is not what was meant. A condition that is always there
    passes, in the list or beside it (`where tenant = ${tenant} and ${db.all_of([...])}`),
    and a `select` is not looked at. `db.any_of` with no condition is `false`: no row.
  - **`db.values` and `db.set` are checked the same way**, in the arm that takes
    their `Some`. For `values`, the statement with one row is prepared: every row is
    what the one function makes (written there, or a function of the program), so
    more rows are more of the same. For `set`, the statement with every assignment:
    each is of its own column, so it is right without any of them too. (An
    assignment that is one of several, an `if` of two, has each in a statement.)
  - **Not checked**, and counted: a statement whose parts depend on the run, which is
    one made in a loop (a `var` set more than once), by `db.join` over a list, with
    a name from `db.ident`, from `db.unsafe_sql`, or by a function that leaves early
    (`return`, `?`) or is a closure.
  - A struct or an enum in a column (`jsonb`), a `json.Value` and a type whose
    `FromJson` is written by hand are read as the program says, and not checked.
  - A problem is an error at the literal, and the command fails. It needs a database
    with the tables as they will be (the one that migrations are run on in CI). The
    URL is not shown in an error.
  - Other languages: Rust's sqlx checks its `query!` so when the program is compiled,
    and SafeQL does for TypeScript as a lint; both ask a database, as here. sqlc and
    Prisma's TypedSQL read the statements from files of their own and write code.
- **Not yet**: `begin` and `commit` apart from one function (a
  `db.Tx` is passed to other functions as it is; a transaction that outlives the
  function that began it would be a linear value (§4), which a statement cannot yet
  borrow, so each would have to give it back); rows read one at a time; client
  certificates for TLS; other databases.

**`std/http`** is an HTTP/1.1 server, and a client (below). A server is one function
from a request to a response.

```ayu fragment
import "std/http"

fn app(req: http.Request) -> http.Response {
  let at = req.route(["GET /", "GET /square/:n", "POST /sum"])
  match at.pattern {
    "GET /" => http.text(200, "hello\n")
    "GET /square/:n" => square(at.param("n"))
    "POST /sum" => sum(req)
    _ => at.unmatched()
  }
}

pub fn main() with Net, Spawn, Stdio {
  match http.serve(8080, app) {
    Ok(_) => {}
    Err(e) => print("cannot serve: ${e}")
  }
}
```

- **`http.serve(port, handle) -> Result[(), String] with Net, Spawn, e`** answers each
  connection in its own task (§8.2) with `handle: fn(Request) -> Response with e`. It
  needs `Net`, `Spawn` and what the function has, and no more: a server that reads files
  says `with Fs` on its function and on `main`, and one that does not, does not have it.
  The error is why it could not listen, or why it stopped. A signal (SIGTERM, ^C) closes
  the listener: then it returns `Ok(())` once the requests in flight are answered (§8.2).
  A request still running when the grace period is over is cancelled, and answered
  `503 the server is stopping` if its handler has not given a response (a cancelled
  handler is not a failure: `on_failure`, below, is not called).
  - `serve` listens on localhost: only this machine reaches it.
- **A server set up another way is a `Server` and its methods**, each giving the server
  with one thing changed, and `run` starting it:

  ```text
  http.server().on("0.0.0.0", port: 8080).run(app)
  ```

  | Method | Says |
  | --- | --- |
  | `http.server()` | a server on port 8080 of this machine alone: what is not said is the careful choice |
  | `.on(host, port: port)` | the address and the port. `"0.0.0.0"` is every address the machine has: what a server in a container needs to be reached from outside |
  | `.stop_after(n)` | to stop once `n` connections were taken: for a test |
  | `.head_timeout(d)` | how long a request's head may take to come, from the connection's start. 10 seconds if not said |
  | `.body_timeout(d)` | how long its body may take, from the head's end. 30 seconds if not said |
  | `.write_timeout(d)` | how long the response may take to be taken. 30 seconds if not said |
  | `.max_connections(n)` | how many connections it has at one time. 1000 if not said |
  | `.idle_timeout(d)` | how long a connection may wait for its next request. 75 seconds if not said |
  | `.keep_alive(false)` | that each connection is closed after its response |
  | `.tls(chain, key)` | to serve `https://`: each connection is accepted inside TLS with `chain` (PEM certificates, the server's own first) and `key` (a `Secret[String]`, its PEM private key), as `listener.accept_tls` takes them (§6.1). The handshake is done in the connection's own task, so a slow or hostile client holds up no other, and one that fails ends that connection alone. A chain or key that does not read, or a key that does not fit, is `run`'s error before any request is served, and no error quotes the key. *(later)* Several certificates chosen by SNI, and certificates reloaded while it runs |
  | `.run(handle)` | serve, as `http.serve` does. `http.serve(port, handle)` is `http.server().on("127.0.0.1", port: port).run(handle)` |
  | `.run_with(handle, on_failure)` | serve, and say what a handler's failure is answered with (below) |

  - **The limits are on unless the program says otherwise**, `http.serve`'s too: a
    server without them is held by whoever sends slowly, one task for each such
    connection, and by whoever opens many. Each is more than 0 (a contract), and there
    is no way to write a server without them: a `0` would be read as "at once" by
    some and "never" by others, and a setting that is missing would take the limit
    away. One that should wait long says how long.
  - **A connection that comes when the server has all it may have is answered 503**
    (with `Retry-After: 1`) and closed, by the task that accepts: it gets no task of its
    own, so the tasks, and the memory they hold, stay within what was said. A place is
    free again once a connection is closed.
  - Each time limit is a deadline for the whole of what it names (`conn.set_deadline`, §8.2), not for each read, so
    sending a byte now and then does not extend it.

    | | Go | Node.js | nginx | Cowboy (Erlang) | Ayu |
    | --- | --- | --- | --- | --- | --- |
    | The limits | head, read, write, idle | headers, request, keep-alive | header, body, send, keep-alive | request, idle | head, body, write, idle |
    | If not said | none | 60 s, 300 s, 5 s | 60 s each, 75 s | 5 s, 60 s | 10 s, 30 s, 30 s, 75 s |

    The names are split as Go's are; that they are on from the start is Node's, nginx's
    and Cowboy's choice, since Go's servers without limits are a known trap.
  - **A body too large to hold is read in pieces, by the routes that say so.**
    `http.server().run_streaming(app, streams, stream)` serves as `run(app)` does,
    but for the requests that match one of `streams` (patterns as `req.route` takes
    them): those are given to `stream` with their head read and their body not, as
    an `http.Incoming`. Every other request is read whole before `app`, within 1 MiB,
    and `app` stays a pure function of a request.

    ```ayu
    import "std/http"

    fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

    fn count(n: Int, piece: Bytes) -> Step[Int] = Continue(n + piece.len())

    fn upload(req: http.Request, body: http.Incoming) -> http.Response with Net {
      if req.header("Authorization").is_none() {
        return body.refuse(http.text(401, "no\n"))
      }
      match body.fold(0, count, limit: 500000000, within: Duration.s(120)) {
        Ok(bytes) => http.text(200, "took ${bytes} bytes for ${req.route(["PUT /files/:name"]).param("name")}\n")
        Err(why) => why.response()
      }
    }

    pub fn main() with Net, Spawn {
      let _ = http.server().run_streaming(app, ["PUT /files/:name"], upload)
    }
    ```

    - **Which requests are read so is known from the head**, by method and path,
      before any handler runs, as axum decides it by the handler's type; Go gives
      every handler a stream, and the limit is what a handler forgot to set.
      *(later)* The routes on the server itself (`.post_streaming(path, f)`), when a
      struct can hold a handler, and `ayu endpoints` showing which routes stream.
    - **`Incoming` is linear** (§4): a handler ends it exactly once, by
      `body.fold(init, f, limit: n, within: d)` or by `body.refuse(response)`. A
      handler that does neither (a body left on the connection), or reads it twice
      (the second finds nothing), does not compile:

      ```ayu error is not used when the function ends
      import "std/http"

      fn upload(req: http.Request, body: http.Incoming) -> http.Response with Net = http.text(200, "ok\n")
      ```

      Nor can it be read after the response in place of the next request: a task
      the handler spawns is finished before the handler returns (§8), and a
      channel cannot carry a linear value.
    - **`fold`** gives `f` the state and each piece as it comes, as `fold_chunks` does
      for a file (§6.1); a piece may end anywhere. `limit` is the most bytes the body
      may be and `within` the time all of it may take, a deadline for the whole
      body and not for each read; both are said at each fold and are more than 0,
      and there is no "none". It gives `Err(BodyTooLarge)` (before anything is read,
      when the length is said), `Err(BodyTooSlow)`, or `Err(BodyBroken(why))` for a
      connection that ended first and for chunks that are not written as RFC 9112
      writes them; `why.response()` is the 413, 408 or 400 that says so.
    - **`Expect: 100-continue`**: one who asks before sending is told to send when
      the handler calls `fold`, and not when it refuses, so a 401 costs none of the
      body. Without it, a refused body is not read: the response is sent, what
      still comes is read for a second and 256 KiB at most (so that the response
      is not lost to a reset), and the connection is closed.
    - **A body in chunks** (`Transfer-Encoding: chunked`) is read on these routes,
      and only there. What readers take differently is refused: a length and a
      coding together (400), a coding that is not `chunked` alone (501), and a
      chunk's size that is not hex digits alone, so an extension, a space or a sign
      (400). Trailers are read and not kept.
    - **The connection goes on after the response only if the body was read to its
      end**, and no further, as keep-alive allows (the table below): for a body with
      its length, what came with the head and what was read after it make up the
      length; for one in chunks, the fold reached the last chunk and the line that
      ends what follows it, and nothing past it was read. The host counts the bytes a
      connection reads from a mark: `conn_mark(conn)` begins the count, and
      `conn_unmark(conn) -> Int` ends it and gives it, -1 when there is none (as the
      fold of a body in chunks ends it at its end). Otherwise, after a refusal, a
      `Stop`, an error or a body read past its end (the next request sent with it),
      the connection is closed, after the response and a second of reading what
      still comes, as for a refused body.
    - It is `with Net`, since it reads a connection; `http.incoming_of(bytes)` is a
      body made of bytes, for a handler's test, and `http.incoming_in(pieces)` one
      that comes in those pieces.
  - **A form with files** (`multipart/form-data`, RFC 7578, as a browser sends one) is
    read whole as a type, or in pieces as it comes:

    ```ayu
    import "std/http"
    import "std/json"

    struct Profile derives FromJson {
      name: String
      avatar: http.File          // .file_name, .content_type, .bytes
      photos: Array[http.File]
    }

    fn whole(req: http.Request) -> Result[Profile, json.Error] = req.multipart()

    fn count(n: Int, p: http.Part) -> Step[Int] = match p {
      http.FileBytes(b) => Continue(n + b.len())
      _ => Continue(n)
    }

    fn in_pieces(req: http.Request, body: http.Incoming) -> Result[Int, http.BodyError] with Net =
      body.fold_multipart(req, 0, count, limit: 100000000, within: Duration.s(60), parts: 10)
    ```

    - `req.multipart()` reads a body within its 1 MiB as `query_as` reads a query: a
      name sent twice is a list, a file is an `http.File` (or a list of one), and a
      file field left empty (a browser sends one with no name and no bytes) is missing
      (`None`, or a list of none).
    - `body.fold_multipart(req, init, f, limit:, within:, parts:)` gives the parts as
      they come: `Field(name, text)` whole, and a file as `FileStart`, its bytes in
      `FileBytes` pieces (wherever the connection's pieces end), and `FileEnd`. It
      is `fold`, with the most parts the form may have: **none of the limits has a
      "none"**, since a form without them is how Go's reader was run out of memory
      (CVE-2023-24536). A field's text is at most 64 KiB, and a part's headers 8 KiB.
    - **A file's name is one to show.** Its directories are dropped (`../../etc/passwd`
      is `passwd`, `C:\\a\\b.jpg` is `b.jpg`), and so are control characters; `.`
      and `..` are `""`. A file is stored under a name the program makes (a UUID),
      not this one. `content_type` is what the sender says, and not checked.
    - **A form is read one way.** A quoted value is as a browser writes it (`"` as
      `%22`, and `\` a character, where Go's reader takes it as an escape); a
      parameter given twice, `filename*` (which a form does not have, and some readers
      prefer to `filename`), a CR or an LF alone in a part's headers, a field that is
      not UTF-8 text, and a body that ends before its last boundary are errors (400),
      which say why and not what was written. The boundary and the headers are read a
      byte at a time, in time linear in them (Python's reader took minutes over a
      crafted header, CVE-2024-24762, and over many line ends, CVE-2024-53981).
    - `examples/upload.ayu` tests each of the above. On 3,000 forms, cut and changed at
      random, in pieces of 1 to 7 bytes, it reads what Go's `mime/multipart` reads,
      the names of files as the rule above makes them, and refuses what is above
      where Go reads it.
  - **A response too large to hold is sent in pieces, by the same routes.** A handler
    of `run_streaming` takes the response to send from the body it was given:
    `body.reply()` (the body is not read, as `refuse`), or
    `body.fold_to_reply(init, f, limit: n, within: d)`, which reads the body as
    `fold` does and gives `(Result[S, BodyError], Outgoing)`. An `http.Outgoing` is
    linear too: it is ended once, by `out.stream(head, init, next, within: d)` or
    by `out.send(response)` for a response sent whole (an error known before the
    first piece).

    ```ayu
    import "std/http"
    import "std/csv"

    fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

    // A page of the export, or its end. (With `with Db`, a page is a query.)
    fn page(i: Int) -> http.Piece[Int] =
      if i >= 1000 { http.End } else { http.More(csv.record(["${i}", "a customer"]).to_bytes(), i + 1) }

    fn export(req: http.Request, body: http.Incoming) -> http.Response with Net {
      let out = body.reply()
      if req.header("Authorization").is_none() {
        return out.send(http.text(401, "no\n"))
      }
      out.stream(http.empty(200).with_header("Content-Type", "text/csv"), 0, page, within: Duration.s(300))
    }

    pub fn main() with Net, Spawn {
      let _ = http.server().run_streaming(app, ["GET /export"], export)
    }
    ```

    - **`stream`** sends the status and headers of `head`, then what `next` gives
      from the state, piece after piece, as `write_chunks` writes a file (§6.1), with
      chunked transfer encoding; a `Content-Length` the handler wrote is not sent.
      `next` has the handler's capabilities (a page of an export is a query), which a
      `Response` holding a function could not have: that is why the response is sent
      by the handler and not returned by it. What `stream` gives is the response for
      the handler to return, which says it was sent (`sent`): the server writes
      nothing more.
    - **A response that cannot be finished is cut, not ended.** `next` says
      `http.More(bytes, state)`, `http.End`, or `http.Fail(why)`. Once the head is
      sent the status cannot change, so after a `Fail` the connection is closed
      without the chunk that ends a response, and whoever reads it knows it is not
      whole; `why` is the handler's own, to write down, and is not sent. With only
      "more" and "end", a query that fails on page 40 would end the response, and a
      file of 39 pages would be taken for the export: Go's handler that returns in
      the middle does that, and axum's stream of results is the shape taken here.
    - **`within`** is the time all of the response may take, a millisecond or more, said at
      each `stream`; one that takes longer is cut the same way, and so is one whose
      reader went away, without the server waiting.
    - **To an HTTP/1.0 request the pieces are sent without chunks**, and the response
      ends where the connection does: HTTP/1.0 has no chunked coding, and RFC 9112
      (6.3) gives a body without a length this end, as Go's, Node's and nginx's
      servers do. There a response that is cut cannot be told from a whole one, which
      is HTTP/1.0's own limit; so a proxy before the server is told to speak HTTP/1.1
      to it (nginx's `proxy_http_version 1.1`).
    - A HEAD is answered with the head alone, and a status without a body (204, 304)
      with no pieces. `http.incoming_of(bytes).reply().stream(...)` gives the pieces
      as one response's body, for a test.
    - *(later)* A handler that fails after the first piece: the server then writes
      its 500 after what was sent, which a reader of chunks refuses as it does a cut
      response; it will write nothing once it can tell that the head was sent.
  - **A connection carries its requests one after another** (keep-alive), so that one
    who asks often does not connect each time. It is closed after a response:

    | When | |
    | --- | --- |
    | the request said `Connection: close`, or is HTTP/1.0 | the response says `Connection: close` |
    | the request was refused (400, 408, 411, 413, 431) | what follows it cannot be told from its body |
    | the response was sent `as_is()` with a body its status has not | what follows it could be read as the next response |
    | the next request does not begin within the idle time | nothing is sent: the one who asks sees the close |
    | the server is stopping (SIGTERM, `stop_after`) | a waiting connection sees it within a second |

    - Requests sent before their responses came (pipelined) are answered in order.
    - The idle time is longer than the 60 seconds a load balancer commonly keeps a
      connection for (nginx's 75), so that it is the balancer that closes first: a
      server that closes first loses the request that was on its way.
    - A connection has its place among the server's connections until it is closed.
  - `Server` is opaque (§13.1): a program sets one up through its methods, whose
    contracts say what a setting may be, and cannot build one by hand.
  - A new setting is a new method, so a program that does not use it does not change:
    there is one way to write a server, not a function for each combination.
  - The handler is given to `run`, not to `server`: a struct cannot yet hold a function
    with a capability variable (§5), and `run` is where its capabilities are needed.
- **A handler that fails is a 500, and the server goes on.** The handler runs in a task
  whose failure (a contract, an `assert`, a hole) is taken as a value (`try_join`, §8.2).
  - `.run_with(handle, on_failure)` says what to do then: `on_failure` is
    given the request and the failure as the host would print it (`precondition failed
    at 36:3: 'percent' requires whole > 0; ...`), to write it down and to choose the
    response. The text names the program's lines, so `serve` alone answers `internal
    server error` and no more.
  - If `on_failure` fails too, the answer is the plain 500.
  - A division by zero, an overflow, and a trap of the machine in the request's task (a
    stack too deep), are failures like these (§8.4). Memory that ran out still ends the program.
- **Everything else is pure**, so a server is tested without a network:
  `assert_eq(app(http.request("GET", "/square/12")).text(), Some("144\n"))`
  (`examples/server.ayu`).
- **A `Request`** has `method`, `path` (as sent, without the query), `query`, `headers`
  (in the order sent) and `body`.
  - The `body` is `Bytes`, as it came: it need not be text. `req.text()` is it as a
    `String`, `None` unless it is UTF-8.
  - `req.header(name)` is the first header of that name, whatever its letters' case.
  - `req.query_value(name)` is the first value of that name in the query, decoded.
  - `req.query_as() -> Result[T, json.Error]` reads the whole query as the type it is
    used as, each name as a field: `?done=true&limit=10` as
    `Search { done: Some(true), limit: 10 }`.
    - Each value is read as what its field takes, as `json.from_texts` reads names
      and texts (`std/json`): a number where the field is one, text where it is text.
    - A name written more than once is a list (`?tag=a&tag=b`), and so is one written
      once whose field is a list.
    - A query of more than 64 names is an error: it is refused, not read.
  - `req.json() -> Result[T, json.Error]` reads the body as the type it is used as (§13.6,
    `std/json`).
  - `http.request(method, target)`, `req.with_body(text)`, `req.with_bytes(bytes)` and
    `req.with_header(name, value)` make one, for a test.
- **Routing.** `req.route(patterns)` is the first pattern the request matches. A pattern
  is a method and a path, and a part of the path that starts with `:` stands for any one
  part: `"GET /todos/:id"`.
  - The `Route` has the `pattern` that matched, `""` if none did, so a `match` on it
    lists the same strings; `at.param("id")` is what `:id` stood for, decoded.
  - `at.unmatched()` is the response when none did: 404, or 405 with an `Allow` header
    if the path is a pattern's under another method.
  - A path is matched as it was sent: `%2F` in it is not a `/`, and is one in the
    `param` it is part of.
- **Routes.** `http.routes()` is a server's handlers by method and path, built once,
  with middleware for all of them or for those under a path. `app.handler()` is what
  answers a request, for `serve`, `run` or a test.

  ```ayu
  import "std/http"

  fn health(_req: http.Request) -> http.Response = http.text(200, "ok\n")

  fn user(req: http.Request) -> http.Response = http.text(200, "user ${req.param("id")}\n")

  fn guarded[e](req: http.Request, next: fn(http.Request) -> http.Response with e) -> http.Response with e =
    match req.header("Authorization") {
      Some(_) => next(req)
      None => http.text(401, "sign in\n")
    }

  pub fn main() with Net, Spawn, Stdio {
    let app = http.routes()
      .get("/health", health)
      .under("/api", http.routes().use(guarded).get("/users/:id", user))
    match app.handler() {
      Ok(handle) => {
        let _ = http.serve(8080, handle)
      }
      Err(why) => print(why)
    }
  }
  ```

  | A `Routes` | |
  | --- | --- |
  | `.get(path, handle)`, `.post`, `.put`, `.patch`, `.delete`, `.on(method, path, handle)` | a route. A handler is a `fn(Request) -> Response`, as everywhere |
  | `.handle(endpoint, f)` | a route for an `Endpoint[Req, Res]` (below): what is sent is read as `Req`, and what `f` gives is written as JSON (`Bytes` as they are, §10.6) |
  | `.use(middleware)` | a middleware around every route of these |
  | `.under(prefix, routes)` | the routes of another `Routes` under a path, inside its middlewares |
  | `.handler()` | what answers a request, a `Result`: an `Err` if two routes are one |

  - **A part of a path written `:name`** stands for any one part that is not empty.
    `req.param("name")` is what it stood for, decoded.
  - **A request is matched by walking its own parts** through a tree of the routes'
    paths, so the work does not grow with the number of routes (a test of
    `tests/data/scales/std.ayu` holds this). On the 203 routes of the GitHub API that
    Go's routers are compared on, a request takes about 0.33 µs, handler included, where
    `req.route` on the same patterns takes 18 µs.
  - **The order routes are written in changes nothing.** A part that is written out is
    tried before a `:name`. Of `/users/new` and `/users/:id`, a request for `/users/new`
    is the first's wherever it stands, and `/users/new/x` is still `/users/:id/x`'s.
    Express and Hono take the first route written, so one can hide those after it.
  - **Two routes that are one are an error** from `handler()`, which names both: the
    same method and path twice, or paths that differ only in their names (`/users/:id`
    and `/users/:name`). `/users/:id` and `/users/:name/posts` are two routes, the names
    being each route's own. Gin panics on these when the server starts.
  - **A middleware is around every route of its `Routes`**, those written before it
    too, the first `use` outermost. Express's and Hono's are around the routes written
    after them.
  - **What has no route is answered inside the middlewares its path is under**: the 404
    and the 405 go through them too. A guard around routes alone is passed by asking for
    what is not there, which also tells which paths exist; and a header for every
    response would be missing from the 404.
  - **A path is matched as it was sent**, part by part: `/api//users`, `/API/users`,
    `/api/users/` and `/%61pi/users` are not `/api/users`. A middleware and a route
    cannot read one path two ways.
  - **A path whose method has no route is 405** with `Allow`. A `HEAD` is answered by
    the `GET`'s handler, the server leaving the body out.
  - **The capabilities of a `Routes` are its handlers'**: `http.Routes[Net, Db]` needs
    what all of them need together, inferred with nothing written (§5), and a handler
    that needs less goes in.
  - A path is from `/`, has no query, and names each `:`. A prefix does not end in `/`.
    Another is a broken `requires`.
  - *(later)* A part that stands for the rest of a path (`/files/*path`). A middleware
    that gives its routes a value, as an argument (who is signed in).
  - `examples/routes.ayu` tests each of the above.
- **Middleware.** A middleware is a function of the request and of what answers it
  next. It answers by itself, or calls `next` and gives its response, as it is or
  changed. `http.wrap(handle, around)` is `handle` with each of `around` around it.

  ```ayu
  import "std/http"

  fn logged(req: http.Request, next: fn(http.Request) -> http.Response with Stdio) -> http.Response with Stdio {
    print("> ${req.method} ${req.path}")
    let res = next(req)
    print("< ${res.status}")
    res
  }

  // It needs nothing itself: it goes around a handler with any capabilities.
  fn no_sniff[e](req: http.Request, next: fn(http.Request) -> http.Response with e) -> http.Response with e =
    next(req).with_header("X-Content-Type-Options", "nosniff")

  fn routes(req: http.Request) -> http.Response = http.text(200, "ok\n")

  pub fn main() with Net, Spawn, Stdio {
    let _ = http.serve(8080, http.wrap(routes, [logged, no_sniff]))
  }
  ```

  - **A middleware gives a response or does not compile.** Express's waits for a
    `next()` that a branch forgot, and the request hangs.
  - **The first of the list is the outermost**: it sees the request first and the
    response last. axum's layers run in the reverse of the order they are written.
  - **What a middleware finds out is an argument** of the function it calls, as in
    `fn signed_in[e](req: Request, next: fn(Request, User) -> Response with e) -> Response with e`.
    A handler that is not called by it has no `User` to read. Go's `ctx.Value(key)`
    and Hono's `c.get(key)` are there or not only when the program runs.
  - **`http.under(prefix, middleware)`** is the middleware for the requests under
    `prefix` alone.
    - It reads the path as the routes do, part by part as it was sent. `/api` is over
      `/api` and `/api/users`. It is not over `/apiv2`, `/API`, `/%61pi` or `//api`,
      which no route of `/api` answers either.
    - A guard that compares the start of the text, or that decodes the path where the
      router does not, is passed by a path written another way.
    - A prefix is a path from `/` that does not end in one, or `/` itself (every
      request). Another is a broken `requires`.
  - **A handler that fails is answered outside its middlewares**, so that answer lacks
    what they add (a CORS header, without which a browser hides the 500 behind a
    failure of its own). `http.wrap_failure(on_failure, around)` wraps it the same way:
    `server.run_with(http.wrap(app, around), http.wrap_failure(on_failure, around))`.
  - A middleware that calls `next` twice runs the handler twice. Nothing checks this.
  - *(later)* A middleware around a body read in pieces (`run_streaming`'s `stream`).
  - `examples/middleware.ayu` tests each of the above.
- **CORS**: which other sites' pages may read this server's responses (the Fetch
  standard). `http.cors(origins)` is a policy, and `policy.apply(req, next)` is a
  middleware's body.

  ```ayu
  import "std/http"

  fn routes(req: http.Request) -> http.Response = http.text(200, "[]\n")

  pub fn main() with Net, Spawn, Stdio {
    match http.cors(["https://app.example.com", "https://*.example.app", "http://localhost:5173"]) {
      Ok(policy) => {
        let cors = fn(req: http.Request, next: fn(http.Request) -> http.Response) -> http.Response { policy.apply(req, next) }
        let _ = http.serve(8080, http.wrap(routes, [cors]))
      }
      Err(why) => print(why)
    }
  }
  ```

  - **CORS opens, and guards nothing.** Without it a browser already keeps other
    sites' pages from reading. A request from an origin that is not allowed still
    reaches the handler; only its answer goes unread.
  - **An origin is written as a browser sends it**: a scheme, a host in lower case, and
    a port if it is not the scheme's own, with no path. What is not one is an `Err`
    from `http.cors` that says which.
    - `null` is not an origin: a sandboxed frame of any site is `null`.
    - `https://*.example.com` is every host one label under `example.com`, and not
      `example.com` itself. The `*` stands only first, over two labels or more.
  - **An origin is compared whole.** Matching by the end or the start of the text lets
    `evilexample.com` and `example.com.evil.example` pass for `example.com`.
  - **Every origin, and credentials, are not said together.** `http.cors_any()` answers
    `*`, and `.credentials()` on it is a broken `requires`. Express's `cors` with
    `origin: true, credentials: true` answers every site with the user's cookies.

    | A `Cors` says | Unless said |
    | --- | --- |
    | `.methods([...])` | `GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE` |
    | `.headers([...])`, the request headers a page may set | `Content-Type`, `Authorization` |
    | `.expose([...])`, the response headers a script may read | none more |
    | `.credentials()`, that requests come with the user's cookies | without them |
    | `.max_age(d)`, how long a browser keeps a preflight's answer, a day at most | ten minutes |

  - **A preflight is answered by the policy**, not by the routes, which would answer
    an `OPTIONS` they do not have with 404 or 405: a 204 with what is allowed, or a 403
    for an origin that is not.
  - **`Vary: Origin` is on every response** of a policy that names origins, beside a
    `Vary` the handler set, so a cache does not give one origin's answer to another.
  - A request with two `Origin` headers has none. `policy.allows(origin)` says whether
    an origin may read.
  - *(later)* `policy.middleware()`, when a capability is taken from the type expected
    (see "Middleware"); origins on an IPv6 address; Private Network Access; refusing
    the requests of other origins (CSRF) rather than leaving them unread.
  - `examples/cors.ayu` tests each of the above.
- **A `Response`** has `status`, `headers` and `body`, which is `Bytes` too.
  - `http.text(status, body)`, `http.html(status, body)` and `http.json(status, x)` (any
    `x` whose type has `Json`) set the `Content-Type`.
  - `http.bytes(status, content_type, body)` sends bytes of any kind: `http.bytes(200,
    "image/png", picture)`.
  - `http.empty(status)` has no body; `res.with_header(name, value)` adds a header
    and `res.header(name)` reads one, as on a request; `res.text()` is the body as a
    `String` if it is UTF-8, which a test compares.
- **Cookies** (RFC 6265). A response sets one with `res.with_cookie(c)`, and a request's
  are read with `req.cookie(name)`.

  ```ayu
  import "std/http"

  fn signed_in(token: Secret[String]) -> http.Response =
    match http.secret_cookie("__Host-session", token) {
      Ok(c) => http.empty(204).with_cookie(c.max_age(Duration.h(24 * 14)))
      Err(why) => http.text(500, why)
    }

  fn session(req: http.Request) -> Option[Secret[String]] = req.secret_cookie("__Host-session")
  ```

  - **A cookie is careful unless it says otherwise**: `HttpOnly`, `Secure`,
    `SameSite=Lax`, for the host that set it and every path, until the browser is
    closed. Go's and Express's cookies are none of these unless each is asked for.

    | A `Cookie` says | |
    | --- | --- |
    | `.max_age(d)` | how long the browser keeps it, a `Duration` of a second to 400 days (as long as browsers keep one). Express's `maxAge` is milliseconds where the header's `Max-Age` is seconds |
    | `.same_site(http.Strict)` | from where it is sent: `Lax`, `Strict`, or `CrossSite` (`SameSite=None`), which needs `Secure` |
    | `.path(p)`, `.domain(d)` | which requests carry it. With a domain, every host under it reads the cookie and can set one of its name |
    | `.readable_by_scripts()` | that the page's scripts read it (no `HttpOnly`): never for what signs a user in |
    | `.over_http()` | that it is sent over `http://` too (no `Secure`), for a developer's machine without TLS |
    | `.expired()` | the cookie that takes this one back: the same name, path and domain, gone at once |

  - **A name or a value a cookie cannot hold is an error** where the cookie is made:
    `http.cookie(name, value)` and `http.secret_cookie(name, secret)` give a `Result`.
    - A name is a token.
    - A value has no space, quote, comma, semicolon, backslash or control character,
      and nothing outside ASCII. A JWT, a UUID and hex are fine as they are, and other
      text goes in as `base64.encode_url`.
    - Go's `SetCookie` drops such a cookie without a word. A value written as it is
      would add attributes (`; Domain=`) or headers.
  - **A cookie a browser would refuse is not made.** Each of these is a broken `requires`
    where the cookie is built, not a cookie that silently never comes back:
    - a `__Host-` cookie with a domain or a path other than `/`;
    - a `__Host-` or `__Secure-` cookie over `http://`;
    - a `CrossSite` cookie without `Secure`;
    - a `max_age` outside a second to 400 days.
  - **A cookie is taken back by itself**: `res.with_cookie(c.expired())`. A browser keeps
    a cookie when the one that clears it has another path or domain, which is how
    Express's `clearCookie` clears nothing.
  - **Reading.**
    - `req.cookie(name)` is the value, an `Option[String]`.
    - `req.secret_cookie(name)` is the value as a `Secret[String]`, for a session.
    - `req.cookies(name)` is every value of that name.
    - Names are compared as they are written. A value in quotes is read without them.
  - **A name that comes twice is no cookie**: `req.cookie(name)` is `None`. A page of a
    sibling host can set a cookie of the session's name for the whole domain ("cookie
    tossing"), and the browser sends both. Servers differ on which they read (Go and
    Express the first), so here neither is read. A `__Host-` name cannot be set that
    way at all.
  - A `Cookie` has no `Show`, and its value is held as a `Secret`.
  - *(later)* Signed and encrypted cookies; a cookie jar for the client; `Partitioned`.
  - `examples/cookies.ayu` tests each of the above.
- **What is refused**, before `handle` is called:

  | The request | The answer |
  | --- | --- |
  | a head that is not UTF-8, a first line that is not `METHOD /path HTTP/1.1`, a header without a colon or with a name that is not a word (a space before the colon among them) | 400 |
  | a head of more than 16 KiB | 431 |
  | a `Content-Length` that is not digits, or more than one `Content-Length` | 400 |
  | a control character in the head: a line break that is not CR LF, a NUL | 400 |
  | HTTP/1.1 without a `Host`, or with more than one | 400 |
  | a body of more than 1 MiB, on a route that does not read it in pieces | 413 |
  | a head or a body that takes longer than the server's limit | 408 |
  | a connection more than the server may have at one time | 503 |
  | a `Transfer-Encoding` (a body in chunks), on a route that does not read it in pieces | 411 |

  The rows that are about how a request is cut out of the connection's bytes are there
  against **request smuggling**: where a proxy and the server behind it take one stream
  for different requests (two lengths, a length and an encoding, a header that only one
  of them sees), what one takes for a body the other answers as the next request, with
  another user's. Each is refused and the connection closed, since what follows cannot
  be trusted to be a request. `tests/e2e_net.rs` sends each over a connection.

- **What is sent.** `Content-Length` and `Connection` are the server's (`Connection:
  close` on the last response of a connection). A header whose name is not a word or whose value has a
  line break (or any other control character) is left out, so that what a program puts
  in a value cannot become a second header. A response with a body says
  `X-Content-Type-Options: nosniff`, unless it says something else of it: the body is
  what its `Content-Type` says, and a browser does not read text a user wrote as a
  page. `http.render(res)` is the bytes sent, and `http.parse(text)` reads a request written
  as text.
  - **A `HEAD` is answered with the head alone**: the response's head as it is,
    `Content-Length` and all, and no body (RFC 9110). The handler is the program's:
    a pattern `"HEAD /path"` routes it.
  - **A request that is refused is read a little further before the close** (a second,
    256 KiB): closing on bytes that were not read resets the connection, and the answer
    that says why would be lost with it (RFC 9112).
  - **A status that has no body is sent without one**: for 1xx, 204, 205 and 304 the
    response's body and `Content-Length` are left out, whatever the program gave. What
    reads such a response takes the bytes after its head for the next response, so a
    body there could be read as one. (Go's `net/http` does the same.)
  - **`res.as_is()`** is the way out, for a server that must answer as another one
    did: the response is sent as it is given, body and all.
  - **`ayu lint` reports both** (`http_no_body`, §12.3): a body given to a status
    that is written out and has none (`http.text(204, "gone")`: use `http.empty(204)`),
    and each `as_is()`, which stays only with an `@allow(http_no_body)` that says why.
- **`res.gzipped(req)`** is the response with its body as gzip (`std/gzip`), when the
  request takes it, and as it is otherwise. It is asked for response by response.

  ```ayu run
  import "std/gzip"
  import "std/http"

  fn report(req: http.Request) -> http.Response {
    var text = ""
    for i in 0..100 {
      text = text + "line ${i % 10} of the report\n"
    }
    http.text(200, text).gzipped(req)
  }

  pub fn main() with Stdio {
    let sent = report(http.request("GET", "/report").with_header("Accept-Encoding", "gzip, br"))
    print("${sent.header("Content-Encoding")} ${sent.header("Vary")} ${sent.body.len()} bytes")
    match gzip.decompress(sent.body, limit: 4096) {
      Ok(body) => print("read back: ${body.len()} bytes")
      Err(why) => print("${why}")
    }
    let plain = report(http.request("GET", "/report"))
    print("${plain.header("Content-Encoding")} ${plain.header("Vary")} ${plain.body.len()} bytes")
  }
  ```

  ```output
  Some("gzip") Some("Accept-Encoding") 96 bytes
  read back: 2100 bytes
  None Some("Accept-Encoding") 2100 bytes
  ```

  - **Only where the request says it takes gzip**: its `Accept-Encoding` names `gzip`
    (or `x-gzip`, or `*`) with a weight that is not 0, and does not give `gzip` the
    weight 0 (RFC 9110 §12.5.3; a weight that is not one, `q=2`, is 0). Without the
    header HTTP lets a server choose; none sends gzip then, and neither does this.
  - **Only where it is worth it**: a body of 1 KiB or more, of a type that is text
    (`text/*`, JSON, XML, JavaScript, SVG; not pictures, sound, video or archives, which
    are compressed already, nor a type not known), with a status whose body is the
    resource (not 1xx, 204, 206 or 304), not encoded already, and not `as_is()`.
  - Where the answer depends on the request, it says so (`Vary: Accept-Encoding`,
    added once), so a cache keeps both; and a strong `ETag` becomes weak, as the bytes
    are not those it named (an ETag kept strong is how Apache's caches mixed the two up).
  - **Nothing compresses every response of a server**, because of what compression
    tells: how small a body becomes says what repeats in it, so a page with a token and
    text from the request, compressed together, gives the token away to who can see its
    size (BREACH). A response with a secret in it and something someone else chose is
    not `gzipped`. A random padding (Django's) would make the same response other
    bytes each time, which a replay (§12.8) could not compare; it is not done.
  - **A response in pieces** is in gzip by `out.gzipped(req)` before `out.stream(head,
    ...)`: as `res.gzipped(req)`, by what the request takes and the head's status and
    type, but whatever its size, which is not known when the head is sent. **Each
    piece `next` gives is sent when it is given**, flushed (`w.flush()`): an event of a
    stream (`text/event-stream`) or a page of an export is not held back for the pieces
    after it, as a gzip writer that waits for a block would, and as a stream through
    Go's `gzhttp` without a `Flush` is. A piece costs a few bytes more so, and a
    program that wants fewer gives larger pieces. `out.send(res)` sends `res` as it
    is.

    ```ayu
    import "std/http"

    fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

    fn tick(i: Int) -> http.Piece[Int] =
      if i >= 3 { http.End } else { http.More("data: event ${i}\n\n".to_bytes(), i + 1) }

    fn events(req: http.Request, body: http.Incoming) -> http.Response with Net =
      body.reply().gzipped(req).stream(http.empty(200).with_header("Content-Type", "text/event-stream"), 0, tick, within: Duration.s(60))

    pub fn main() with Net, Spawn {
      let _ = http.server().run_streaming(app, ["GET /events"], events)
    }
    ```

  - *(later)*: compression said for a group of routes, with what else a router says of a group (a
    middleware, how it is authenticated).
- **An `Endpoint[Req, Res]`** is a method and a path, with the type of what is sent and
  of what comes back (§10.6). It is a value in a package that the server and what calls
  it share (`examples/api`):

  ```ayu fragment
  pub struct Filter derives Json { done: Option[Bool] }
  pub struct TodoAt derives Json { id: Int }

  pub fn list_todos() -> http.Endpoint[http.Query[Filter], List[Todo]] = http.get("/todos")
  pub fn one_todo() -> http.Endpoint[http.Path[TodoAt], Todo] = http.get("/todos/:id")
  pub fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos")
  pub fn rename_todo() -> http.Endpoint[(http.Path[TodoAt], http.Body[NewTodo]), Todo] =
    http.put("/todos/:id")
  ```

  - **`Req` says where what is sent is read from**, and the handler is given it. Its
    parameter is a pattern that takes what was read out (§5):

    ```ayu fragment
    fn one(http.Path(at): http.Path[TodoAt]) -> Result[Todo, http.Error] = find(at.id)

    fn rename((http.Path(at), http.Body(new)): (http.Path[TodoAt], http.Body[NewTodo])) -> ...
    ```

    | `Req` | Is read from |
    | --- | --- |
    | `()` | nothing |
    | `http.Path[T]` | the path's `:name` parts, each the field of that name of `T`: `/todos/:todo/comments/:id` is a `T` with `todo` and `id`. A part is read as what its field takes, as a query's value is |
    | `http.Query[T]` | the query, as `req.query_as()` reads it |
    | `http.Body[T]` | the body, as JSON. No body at all is read as `null`, which an `Option` reads. A body is JSON only if its `Content-Type` says so (`application/json`, or one that ends `+json`): otherwise 415. A page of another site can make a browser send a body as text, as a form or with no type, with the user's cookies and without asking first; it cannot send one that says it is JSON, so an endpoint is not reached that way (CSRF by a "simple request") |
    | a tuple of two or three of them | each of them |

    - Each is an enum with one constructor of its name, `http.Path(x)`, so that a
      parameter and a `let` can take the `T` out. `T` has `FromJson`: it is what says how a struct is
      read by its fields' names, in a path and a query as in JSON.
    - They are the impls of a trait, `http.Sent` (`fn read(req: Request, at: Route) ->
      Result[Self, http.Error]`). A type of the program may implement it too: one read
      from a header, say.
    - That a path's `:name` parts are the fields of its `http.Path[T]` is not checked
      when the program is compiled: the path is a value. `ayu endpoints` checks it.

  - `http.get`, `post`, `put`, `patch` and `delete` make one. The types come from what
    the function says it gives.
  - **`http.router(req)`** takes a request through the endpoints:
    `.handle(endpoint, f)` answers it with `f: fn(Req) -> Result[Res, http.Error]` if it
    is that endpoint's, and `.response()` is the answer. The handlers may differ in
    their capabilities; the function that chains them has them all. An `http.Error`
    has `Eq` and `Show`, so a test compares what a handler gives as it is:
    `assert_eq(find(9), Err(http.error(404, "there is no todo 9")))`.
  - What comes back is `Res` as JSON, with the status 200, or the one the endpoint
    says: `http.post("/todos").status(201)`. It is one of a success that has a body
    (200 to 299 but 204 and 205; a contract of `status`).
  - **204, "no content"**, is `.no_content()`, which only an endpoint that gives `()`
    has: `http.delete("/todos/:id").no_content()`. Nothing is sent back, and no
    handler's answer can be dropped, because there is none. (An endpoint that gives
    `()` without it answers 200 with `null`.)
  - Every other answer is a problem as RFC 9457 writes one, `application/problem+json`:
    `{"title": "Not Found", "status": 404, "detail": "there is no todo 9"}`. The
    `title` is the status's own words and the `detail` is the message; `type` is left
    out, which stands for "the status says it all".

    | When | The answer |
    | --- | --- |
    | the request does not read as `Req` | 422, and its `detail` says where: `text: expected a String, found an Int` for a body, `in the path, id: expected an Int, found a String`, `in the query, done: expected a Bool, found "later"` |
    | the handler gives `Err(http.error(status, message))` | that status, and the message as `detail` |
    | no endpoint has the path | 404 |
    | one has, under another method | 405, with `Allow` |

- **`ayu endpoints <program>` writes the endpoints out**, as JSON, for the tools of
  other languages (§10.6, stage 1): `examples/api/endpoints.json` is what it prints for
  `examples/api`.

  ```text
  {
    "endpoints": [
      {
        "name": "add_todo", "package": "api",
        "method": "POST", "path": "/todos", "params": [],
        "request": {"path": null, "query": null, "body": {"kind": "ref", "name": "api.NewTodo", "args": []}},
        "status": 201,
        "response": {"kind": "ref", "name": "api.Todo", "args": []}
      }
    ],
    "types": {
      "api.NewTodo": {
        "kind": "object", "params": [], "strict": true,
        "fields": [
          {"name": "text", "type": {"kind": "string"}, "required": true, "omitted_when_none": false}
        ]
      }
    }
  }
  ```

  - **An endpoint** is a function without parameters that gives an `http.Endpoint[Req,
    Res]`: any of the main package, and the public ones of the others. `params` are the
    `:name` parts of its path.
  - **`request`** is what is sent, by where it is read from: the type of its `path`,
    of its `query` and of its `body`, each `null` if the endpoint does not take it. A
    type of the program with its own `http.Sent` is listed under `other`.
  - **`status`** is the status of an answer that is a `response`.
  - **A path and what reads it must agree**, or the command fails and says which
    endpoint: each `:name` is a field of the `http.Path[T]`'s struct, each field of it
    that is not an `Option` is a `:name`, and a path with `:name` parts has one.
  - **Its method and path are read from its body**, which is `http.get("/path")` (or
    `post`, `put`, `patch`, `delete`) with the path written out, then `.status(201)`
    or `.no_content()` if it has one, and no more. The
    program is not run; an endpoint written another way is an error that names it.
  - **A type is described as it is read (`FromJson`) and written (`ToJson`)**:

    | `kind` | Stands for | With |
    | --- | --- | --- |
    | `int`, `float`, `bool`, `string` | the JSON of that type | |
    | `bytes` | `Bytes`: in JSON a string of base64; as an endpoint's answer, sent as it is (§10.6) | |
    | `null` | `()` | |
    | `any` | `json.Value`: any JSON | |
    | `list` | `Array[T]` or `List[T]`, an array | `items` |
    | `option` | `Option[T]`: `null`, or the value | `of` |
    | `map` | `Map[String, T]`, an object with any keys | `values` |
    | `pii` | `PII[T]`: personal data, as `T` | `of` |
    | `secret` | `Secret[T]`: as `T`, and only ever read | `of` |
    | `ref` | a type of the program, by its name in `types` | `name`, and `args` for its type parameters |
    | `param` | a type parameter of the type it is in | `name` |

  - **`types`** has each struct and enum that is reached, once, under its package's
    path and its name (`api.Todo`), with its type parameters in `params`:

    | `kind` | Stands for | With |
    | --- | --- | --- |
    | `object` | a struct | `strict` (`@json(strict)`), and `fields`: each `name` as it is in the JSON (after `@json(name)` and `names`), its `type`, `required` (false for an `Option`, which may be missing), `omitted_when_none` (`omit_none`) |
    | `strings` | an enum none of whose constructors holds a value | `values`, the names in the JSON |
    | `tagged` | any other enum | `cases`: each `type`, the name in the JSON, and its `value` if it holds any: the type of the one it holds, a `tuple` with `items`, or an `object` with `fields` if they are named |
    | `custom` | a type whose `ToJson` or `FromJson` is written by hand | nothing: its shape is the program's to say |

  - The program must compile: the list is of what would be served.
  - What reads the list is not part of the language. `x/openapi` is one such tool,
    written in Ayu: it makes an OpenAPI document from it.
- **Not yet**:
  - The list does not say which endpoints a server gives a handler, nor the statuses a
    handler answers with when it gives an `Err`.
  - Also: a body sent in chunks (`Transfer-Encoding`), a `HEAD` answered by the
    handler of its `GET` outside `http.routes()`, and a limit on the requests of one
    connection.

**The client.** `std/http` also calls other servers, over HTTP/1.1, inside TLS for an
`https://` URL ("TLS", below), with `Net` alone.

```ayu
import "std/http"
import "std/json"

pub struct Todo derives Json { id: Int, text: String }
pub struct NewTodo derives Json { text: String }

fn add(base: String, token: Secret[String], text: String) -> Result[Todo, String] with Net {
  let api = http.client().timeout(Duration.s(5)).bearer(token)
  let res = match api.send(http.request("POST", "${base}/todos").with_json(NewTodo { text: text })) {
    Ok(res) => res
    Err(e) => return Err("the todo service could not be called: ${e}")
  }
  if res.status != 201 {
    return Err("the todo service answered ${res.status}")
  }
  match res.json() {
    Ok(todo) => Ok(todo)
    Err(e) => Err("the todo service answered something else: ${e}")
  }
}
```

- **A call sends a `Request` and gives a `Response`**, the types a server is given and
  answers, so there is one of each to learn. The request is made as a test makes one,
  `http.request(method, url)` and its `with_header`, `with_body`, `with_bytes` and
  `with_json`, with a whole URL as its target (the absolute form of RFC 9112); the
  client sends its path and query, and a `Host`. The response has the `status`, the
  `headers` in the order they came, and the `body` as `Bytes`; `res.text()`,
  `res.json()` and `res.header(name)` (the first of that name, whatever its
  case) read it.
- **`http.fetch(url) -> Result[Response, ClientError] with Net`** is a GET with the
  careful settings: `http.client().get(url)`. `http.get` and `http.post` are not the
  client's: they make endpoints (above).
- **A client set up another way is a `Client` and its methods**, each giving the client
  with one thing changed, as a `Server` is set up. A program keeps one for each service
  it calls.

  | Method | Says |
  | --- | --- |
  | `http.client()` | a client with the settings below: what is not said is the careful choice |
  | `.timeout(d)` | how long a whole call may take: resolving the name, connecting, sending, the response's head and body, and every redirect. 30 seconds if not said; at least a millisecond is a contract, so no call waits without a limit |
  | `.max_body(bytes)` | the largest body read; a larger one is `TooLarge`. 10 MiB if not said; at most 1 GiB |
  | `.max_redirects(n)` | how many redirects a call follows. 0 if not said, so that a redirect is the response; at most 20 |
  | `.public_only()` | to connect only to public addresses (below) |
  | `.keep_alive(false)` | that each connection is closed after its response. If not said, it is kept for the next call (below) |
  | `.secret_header(name, value)` | a header every request has, its value a `Secret[String]` (below) |
  | `.bearer(token)` | `.secret_header("Authorization", ...)` with `Bearer <token>` |
  | `.basic_auth(user, password)` | the same with `Basic` and `user:password` in base64 (RFC 7617; `std/base64`); the password is a `Secret[String]`, and a user's name holds no colon |
  | `.trust(pem)` | for `https://` only (an `http://` call has no TLS, and it changes nothing of it): to trust the certificate authorities in `pem` (PEM certificates) instead of the public ones the runner carries, for a private service or a test's server; given again, those too (below, "TLS") |
  | `.client_cert(cert, key)` | for `https://` only: the client's certificate (PEM, its chain) and its private key (PEM, a `Secret[String]`), shown to a server that asks for one (mutual TLS); an empty or unreadable one makes each `https://` call `Invalid` |
  | `.get(url)` | `.send(http.request("GET", url))` |
  | `.send(req)` | sends the request; the response, whatever its status |
  | `.send_fold(req, init, f, limit: n)`, `.get_fold(url, init, f, limit: n)` | the same, folding `f` over the response's body as it comes: the response without its body, and the last state (below, "Bodies in pieces") |
  | `.send_unfold(req, init, next)` | sends the request with the body `next` gives, a chunk at a time (below) |
  | `.get_range(url, from: a, len: n)` | GET the `n` bytes from `a` of the body, with `Range` (below) |

  `Client` is opaque: a program sets one up through these methods, whose contracts say
  what a setting may be. The settings that differ in type (`secret_header`'s name and
  `Secret`) are passed by position; none takes two of one type.
- **A status is not an error.** A 404 or a 503 is a `Response`, and `Err` is a call that
  got none. The status is the server's answer, which the program reads as it reads the
  body: a 404 may be "there is none", a 409 a conflict to show the user, and the body of
  a 422 says what was wrong, which an error made of the status alone would drop. A
  `match` on `res.status` says which answers the program expects. Go's `net/http`,
  Rust's reqwest, the browser's `fetch` and Python's requests do the same.
- **`ClientError`** says why there is no response. It has `Eq` and `Show`; its text
  names the host at most, never the URL (whose query may hold a token), a header's value
  or a body, since an error is printed and kept in logs.

  | Variant | When |
  | --- | --- |
  | `Invalid(why)` | the request is not one the client sends (below): nothing was sent |
  | `Unsupported(why)` | any call under `ayu test` (below) |
  | `Dns(why)` | the host's name could not be resolved |
  | `Connect(why)` | no connection could be made (refused, unreachable, not a public address under `public_only`, or a peer `[net]` does not list, §12.5): nothing was sent |
  | `Tls(why)` | for `https://`, the server's certificate was refused (not trusted, expired, not valid yet, for another name) or the handshake failed (below, "TLS"): nothing was sent |
  | `Timeout` | the client's timeout passed |
  | `Cancelled` | the task was cancelled, or its deadline or the shutdown's grace period passed (§8.2) |
  | `TooLarge(why)` | the response's head is over 64 KiB, or its body over `max_body` |
  | `Protocol(why)` | the response is not HTTP/1.1 as RFC 9112 writes it, or its body not the gzip its `Content-Encoding` says (below) |
  | `Redirect(why)` | one redirect more than `max_redirects`, a redirect with more than one `Location`, one that is not to an `http://` or `https://` URL, one from `https` to `http`, or one to a peer `[net]` does not list (§12.5) |
  | `Io(why)` | the connection failed after the request began to be sent: the server may have acted on it, which a retry must consider |

- **What is refused, before anything is sent** (`Invalid`): one reading of a request,
  never a repaired one.
  - A URL that is not `http://host[:port][/path][?query]` or `https://...`: another
    scheme, no host, a port that is not 1 to 65535, a user and a
    password in it (`user:pass@host`: logs and recordings keep a URL, so credentials go in
    `basic_auth` or `secret_header`), a fragment (`#...`, which is never sent), or a
    character that RFC 3986 does not allow where it is (a space, a control character, a
    line break, a character that is not ASCII, `|`, a `%` not followed by two hex
    digits). It is not percent-encoded for the program: what it meant is not the
    client's to guess. A host is a name (letters, digits, `-` and `.`, without an
    empty label: `example.com.`, `.example.com` and `a..b` are refused), an IPv4
    address as four decimal parts of 0 to 255 without a leading zero (a host whose
    last label is all digits or starts with `0x` is one, or is refused: `2130706433`,
    `0x7f.1`, `0177.0.0.1`, `127.1`), or an IPv6 one in brackets, without a zone; a
    name that is not ASCII is written in its `xn--` form. The client reads a URL as
    `std/url`'s `url.parse` does (above), held to one corpus with it, and then refuses
    another scheme and a fragment. The host it reads is text: a program that refuses
    addresses does it with `[net]` and `public_only()`, which compare the addresses
    a call resolves to, not with the host's spelling (`url.parse`, "`host()` is the
    text as written").
  - A method or a header's name that is not a token (RFC 9110), and a header's value with
    a line break or another control character, or a space at either end: CR LF in a value
    would end the header there and start another, or another request (request
    splitting).
  - A header the client writes itself: `Host`, `Content-Length`, `Transfer-Encoding`,
    `Connection`, `Keep-Alive`, `Proxy-Connection`, `TE`, `Trailer`, `Upgrade` and
    `Expect`. A request says its body's length as the body has it, and only one way.
  - A header that HTTP gives one value, twice: `Authorization`, `Proxy-Authorization`,
    `Cookie` (RFC 6265), `Content-Type`, `Content-Location`, `User-Agent`,
    `traceparent` (W3C Trace Context), `Date`, `From`, `Referer`, `Origin`,
    `Max-Forwards`, `Range`, `If-Range`, `If-Modified-Since` and
    `If-Unmodified-Since`, counted over the request's headers and the client's secret
    headers together, whatever their letters' case. So `bearer(t).basic_auth(u, p)`, a
    `secret_header("Authorization", ...)` given twice, and `bearer(t)` with a request
    that has its own `Authorization` are each refused: servers and proxies differ on
    which of two they read, the same two readings the response side refuses. Other
    headers (`Accept`, say) may be given more than once, as lists.
- **What is sent**: the request line with the URL's path and query, `Host`,
  `User-Agent: ayu` unless the request has one, the request's headers in order, the
  client's secret headers, `traceparent` in a traced run (below), `Accept-Encoding: gzip`
  when the client asks for gzip (below), `Content-Length` when there is a body (and for
  a `POST`, `PUT` or `PATCH` without one), and `Connection: close` when the connection
  is not kept (below).
- **A body in gzip is read for the program**, as Go's client reads it, so that a
  program need not know RFC 9110's codings to call a server that compresses.
  - `send` (and `get`, `fetch`, `send_unfold`) asks for gzip when the request does
    not say `Accept-Encoding` itself, is not a `HEAD` and asks for no `Range` (whose
    bytes are of the body as sent). A response that says `Content-Encoding: gzip` (or
    `x-gzip`) comes back read (`std/gzip`), without its `Content-Encoding` and
    `Content-Length`, which were of the gzip.
  - `max_body` is of the body as it is read, not of the gzip: a few kilobytes that
    stand for gigabytes (a "zip bomb") are `TooLarge`, and no more than `max_body` is
    ever held. A body that is not the gzip it says it is (damaged, cut short, a wrong
    checksum) is `Protocol`, never bytes that are not the body.
  - A request that says `Accept-Encoding` gets the body as it came, for the program to
    read: `identity` asks for none. `send_fold`, `get_fold` and `get_range` do not ask
    for gzip: what they fold or cut is the body as sent, even one a server sent in
    gzip unasked (its `Content-Encoding` says so).
- **What is read, strictly** (`Protocol`, unless it says `TooLarge`): what is not read
  one way is refused, so that the client and a proxy before it cannot take one response
  for two.

  | The response | |
  | --- | --- |
  | a first line that is not `HTTP/1.1` or `HTTP/1.0`, a space, a status from 100 to 599, and a reason (or none) | refused |
  | a line that does not end in CR LF; a control character in the head; a header without a colon, or whose name is not a token (a space before the colon among them); a header continued on the next line (obs-fold) | refused |
  | a head of more than 64 KiB | `TooLarge` |
  | a `Content-Length` that is not digits, or more than one | refused |
  | both a `Content-Length` and a `Transfer-Encoding`, or a `Transfer-Encoding` other than one `chunked` | refused |
  | a body in chunks | read, its trailers passed over |
  | neither a length nor chunks | read to the end of the connection |
  | a body larger than `max_body`, said or sent | `TooLarge`, when it is said, before it is read |
  | an interim response (1xx) | passed over; `101` (switching protocols, not asked for) is refused |
  | a response to `HEAD`, a 204 or a 304 | read without a body, whatever its length says |
  | a header's value that is not UTF-8 | refused (a `String` is UTF-8) |

- **Limits.** Every call has a timeout, the client's or 30 seconds, and is bounded in
  what it reads: 64 KiB of head, `max_body` of body (10 MiB), or a fold's `limit` in
  its place.
- **Connections are kept.** A connection whose response was read to its end is kept,
  idle, for the next call to the same place, which then has no connecting and no TLS
  handshake to do. `.keep_alive(false)` closes each after its response
  (`Connection: close`).
  - **The place** is the scheme, host and port, together with what the client trusts,
    the certificate it shows and `public_only`. A connection made with one identity is
    never used by a client with another. Clients with the same settings share
    connections, since a client is its settings.
  - **How long.** 90 seconds at most (Go's and reqwest's), or a second less than the
    server says it keeps it (`Keep-Alive: timeout=5`). Up to 100 are kept to one place,
    and 1024 in all. Go keeps 2 a host by default, so tasks that call one service keep
    opening connections.
  - **What is not kept**:
    - a connection either side closes (`Connection: close`, HTTP/1.0);
    - one whose body ran to the connection's end;
    - one whose response was not read to its end, such as a body past `max_body` or a
      redirect that was followed;
    - one used by `send_fold` or `send_unfold`.
  - **A connection the server closed meanwhile** (Node's `ECONNRESET`, Go's "server
    closed idle connection") is looked at before it is used, and is not used if it is
    closed or has bytes on it. Bytes after a response are never read as the next
    response.
  - **A request sent again.** If the server closes a kept connection as the request
    arrives, with no byte of a response, a `GET`, `HEAD`, `PUT`, `DELETE` or `OPTIONS`
    is sent again once, on a new connection. These are the methods that may be sent
    twice (RFC 9110, section 9.2.2). A `POST` or `PATCH` may have been acted on, so it is not
    sent again, and the call is `Io`.
  - `get_range` keeps its connection too, so a file read in ranges goes on one.
  - *(later)* Keeping the connection of a redirect that was followed (its body is not
    read today), and of bodies read in pieces.
- **Deadlines and cancellation** (§8.2). A call in a task stops when its task is
  cancelled, when the task's deadline (a school's) passes, or at the shutdown's grace
  period, within 10 ms, with `Cancelled`; the client's own timeout gives `Timeout`. The
  host's waits are the network's: resolving the name and connecting run beside the task
  so that neither can hold it past its deadline, and each read and write waits in
  slices, as `conn.read` does. *(later)* Sending the callee what is left of the
  deadline (`x-envoy-expected-rq-timeout-ms`, §16 "Cloud native, 2").
- **Redirects** are followed only when `max_redirects(n)` says so, since a redirect is a
  call to another place, which a program that follows none does not make.
  - 301, 302, 303, 307 and 308, with one `Location`: an `http://` or `https://` URL,
    or a reference resolved against the URL (RFC 3986). A redirect without one is the
    response.
  - A 303, and a 301 or 302 after a `POST`, are followed with a `GET` without the body
    (and its `Content-Type`), as browsers do; a 307 or 308 sends the request again as it
    was.
  - To another origin (scheme, host or port), the request goes without `Authorization`,
    `Proxy-Authorization`, `Cookie` and the client's secret headers: what proves who
    the program is goes only where it was meant to.
  - Never from `https` to `http` (`Redirect`): what was sent inside TLS is not sent
    again in the clear. From `http` to `https` is followed.
  - With `[net]` (§12.5), only to a peer its `connect` lists (`Redirect`), checked
    before the next request is sent.
- **Secrets in headers.** A token goes in with `secret_header`, `bearer` or `basic_auth`,
  which take a `Secret[String]` (§4), so it is not shown, logged or written as JSON on
  its way. The values of those headers, and of `Authorization`, `Proxy-Authorization` and
  `Cookie` however they were set, are left out of recordings (`***`), never in an error
  or a span, and not sent on to another host by a redirect. A header set with
  `with_header(name, token.expose())` works too, and `.expose()` is the place a review
  looks for. What the server answers is recorded as it came (below). To an
  `https://` URL a secret header travels inside TLS, to the server whose certificate
  was verified. To an `http://` URL it travels in the clear: anyone on the network's
  path can read the token, and `public_only()` with `bearer` over the internet is no
  exception. The client does not refuse to send one over `http://`; it is said here so
  that a token worth protecting is sent over `https://`, or only where the path is
  trusted.
- **Calling what a user names (SSRF).** By default the client connects wherever the URL
  says, this machine and private networks included: a service calls its neighbours,
  its sidecar and its database's admin port by such addresses. A URL that comes from a
  user (a webhook, an import from a link) could name those as well, so `.public_only()`
  refuses any address that is not public: loopback (127.0.0.0/8, ::1), private
  (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, fc00::/7), link-local (169.254.0.0/16,
  where clouds keep instance metadata, and fe80::/10), shared (100.64.0.0/10), this
  network (0.0.0.0/8, ::), multicast, broadcast, reserved (240.0.0.0/4), the
  documentation and benchmarking ranges, these written as IPv4-mapped IPv6 addresses,
  and all of 6to4 (2002::/16), NAT64 (64:ff9b::/96, and 64:ff9b:1::/48 for local use,
  RFC 8215) and Teredo (2001::/32), which carry an IPv4 address inside. It is checked on each address the name resolves to, before connecting, and
  again at every redirect, so a name that resolves to an inner address (DNS rebinding)
  is refused too. Not checked: the port, the path, and which public host it is; the
  hosts a program calls are listed in `[net]` (§12.5).
- **Record and replay** (§12.8). A call is one recorded call, `http.send` (a body in
  pieces is recorded piece by piece, below), asked the
  method, the URL, the headers (sensitive values as `***`), the settings, and the body
  as what it wrote; its answer is the whole response, or the error. A replay connects
  to nothing and gives the recorded answer, and a call that asks something else is a
  replay that diverged. The URL is recorded as it was asked, so a token belongs in a
  header, not in a query. TLS is below the recorded call, so a replay makes no
  handshake either; the settings name the authorities of `trust` and the certificate
  of `client_cert` by a hash of their PEM (`trust=3f2a...`), and never the key. The response's headers and body are recorded as they came,
  as a database's rows are: a response that holds a secret is in the recording (§12.8,
  Secrets).
- **Tracing** (§12.7). In a traced run the call is a span of kind `CLIENT`, named by
  its method, with OpenTelemetry's attributes for an HTTP client: `http.request.method`,
  `server.address`, `server.port`, `url.scheme` (`http` or `https`), `http.response.status_code`, and
  `error.type` (the `ClientError`'s kind, or the status from 400) with an error status.
  `url.full` is left out, as an error leaves the URL out. The request carries
  `traceparent` (W3C Trace Context) naming that span, unless the request has one, so
  the server's spans join the trace. Without a trace (a run on greent, §8.4, or one
  whose trace is off or not sampled) nothing is added. *(later)* `tracestate` and
  `baggage`, and the server reading `traceparent` (§12.7).
- **Under `ayu test`** a call is `Unsupported`, at once: a test's time is virtual and
  its schedule the seed's (§8.5), and a call to the network would make its result
  depend on what answered. Code that calls a service is tested around the call (the
  handler of a server is a function, above), or recorded with `ayu run --record` and
  replayed; *(later)* test doubles for capabilities (§16).
- **The capability is `Net`**, as for listening: a call to another service is what
  `Net` is for (§6.1), and one more capability would split the same thing in two.
  What a program does with `Net` is still known before it runs: the module imports
  `ayu:net.http_send` only when it calls out, and `listen` only when it listens, and
  `ayu caps` lists both, and says which way each function's connections go. To whom
  they go is `[net]` in `ayu.toml` (§12.5).
- **On greent** (§8.4) a call waits on greent's blocking pool, as `accept`, `read`,
  `write` and `Db` do, its TLS handshake included: its green thread alone waits.
- **TLS.** An `https://` URL is the same exchange inside TLS, made by rustls in the host
  (ROADMAP, "Cryptography and TLS"): no cryptography is written in Ayu or by hand.
  - **Verified, always.** The server's certificate must chain to an authority the client
    trusts, be valid now, and be for the URL's host: a name (also sent as SNI) or an IP
    address. Nothing turns this off, so no setting says `insecure`: a test's server, or a
    service whose certificate a private authority issued, is called by trusting that
    authority (`.trust(pem)`), which is as short as turning verification off and keeps
    it on. A review sees which clients trust what by finding `.trust(`.
  - **Whom it trusts.** Without `.trust`, the public authorities of Mozilla's root
    program, built into the runner (webpki-roots, about 50 KB): the same on every
    machine a program runs on, a container without a CA bundle (distroless, `scratch`)
    included, and changed only with the runner, so what a call trusts is known from the
    program and the runner's version, not from the machine. The machine's own store is
    not read *(later, as a setting that names it)*. `.trust(pem)` replaces the public
    authorities with those in `pem` for that client; a program that calls both keeps two
    clients.
  - **Versions.** TLS 1.3 and 1.2, nothing older. The key exchange prefers
    X25519MLKEM768 (post-quantum, with X25519), then X25519 and the NIST curves. ALPN
    says `http/1.1`.
  - **Client certificates** (mutual TLS): `.client_cert(cert, key)`, the key a
    `Secret[String]` (§4): it is never in a recording, an error or a span. An empty
    certificate is `Invalid`, as `std/config` refuses a secret set to nothing, not "no
    client certificate". `.trust` and `.client_cert` apply to `https://` calls only.
  - **Errors.** A certificate refused, or a handshake that fails, is `Tls(why)`, before
    anything of the request is sent. It names the host, never what the certificate
    holds (its subject, its names): `the certificate of api.example.com is not trusted:
    no authority the client trusts issued it`, `... has expired`, `... is not valid
    yet`, `... is for another name`, `api.example.com does not speak TLS 1.2 or 1.3, the
    versions the client speaks`, `the TLS handshake with api.example.com failed: ...`.
    In TLS 1.3 a server refuses the client's certificate only after the client has
    finished its side of the handshake, and may have read the request: that is `Io`
    (`api.example.com asks for a client certificate (client_cert)`, `... did not accept
    the client's certificate`). A `pem` that does not read as certificates, or a key
    that does not, is `Invalid`.
  - **Cut short.** A body read to the end of the connection (neither a length nor
    chunks) must end with TLS's `close_notify`: without it someone on the path could
    have cut the body short, so it is `Io`. A body with a length, or in chunks, is
    whole without it.
  - **The provider** is aws-lc-rs, rustls's default: it has the post-quantum key
    exchange, which ring does not (rustls deprecates its ring provider for that), and a
    FIPS build if one is ever needed. It costs more than ring: 2.3 MB of the runner
    where ring took 0.9 MB, and about 20 ms the first time a process makes a TLS
    connection (aws-lc seeds its random generator from CPU jitter as well as the
    operating system); later calls cost what ring's do. It builds with a C compiler,
    without CMake, for every target `ayu-runner` is built for.
  - **The cost.** `ayu-runner` grows from 3.5 MB to 5.9 MB (arm64 macOS, the `runner`
    profile), whether a program calls `https://` or not: the URL is a string known only
    when the program runs, so the runner always has TLS, and an executable never meets
    a runner without it. A call to a server on the same machine took 0.6 ms over
    `https://` (TLS 1.3) and 0.4 ms over `http://`. A client's TLS settings are made
    into a configuration once and kept, with the sessions it can resume.
- **Built on two builtins** (§6.2): `http_send(request)`, which sends a request encoded
  as `Bytes` and leaves the response or the error with the host, and `http_take(n)`,
  which takes it. Only `std/http` calls them. The client is written in the host, in
  Rust: a small, strict HTTP/1.1 client of its own, with rustls for TLS. Bodies in
  pieces have builtins of their own (below).
- **Bodies in pieces.** A body of hundreds of megabytes is never held whole: the client
  folds over a response's body as it comes, and sends a request's body as an unfold, in
  the shapes files have (§6.1, "Files in pieces"); `get_range` reads a part of one.

  ```ayu
  import "std/http"

  fn newlines(piece: Bytes) -> Int = piece.fold(0, fn(n: Int, b: Int) -> Int { if b == 10 { n + 1 } else { n } })

  // The rows of an export of any size, counted without holding it.
  fn rows(url: String) -> Result[Int, String] with Net {
    let api = http.client().timeout(Duration.s(600))
    match api.get_fold(url, 0, fn(n: Int, piece: Bytes) -> Step[Int] { Continue(n + newlines(piece)) }, limit: 10737418240) {
      Ok((res, n)) => if res.status == 200 { Ok(n) } else { Err("the export answered ${res.status}") }
      Err(e) => Err("the export could not be read: ${e}")
    }
  }

  // Rows sent as they are made, never all of them at once.
  fn upload(url: String, count: Int) -> Result[Int, String] with Net {
    let req = http.request("PUT", url).with_header("Content-Type", "text/csv")
    let sent = http.client().send_unfold(req, 0, fn(i: Int) -> Option[(Bytes, Int)] {
      if i < count { Some(("${i},row\n".to_bytes(), i + 1)) } else { None }
    })
    match sent {
      Ok(res) => Ok(res.status)
      Err(e) => Err("the import could not be sent: ${e}")
    }
  }

  // The last 22 bytes of a ZIP file, which say where its directory is.
  fn zip_end(url: String, size: Int) -> Result[Bytes, String] with Net {
    if size < 22 {
      return Err("not a ZIP file")
    }
    match http.client().get_range(url, from: size - 22, len: 22) {
      Ok(res) => if res.status == 206 || res.status == 200 { Ok(res.body) } else { Err("answered ${res.status}") }
      Err(e) => Err("${e}")
    }
  }
  ```

  - **A fold.** `send_fold(req, init, f, limit: n)`, and `get_fold(url, init, f, limit:
    n)` for a GET, with `f: fn(S, Bytes) -> Step[S]` as for `fold_chunks`: the request is
    sent as `send` sends it, redirects followed as the client says (within
    `max_redirects`; only the last response is folded, and the ones before it are
    dropped unread), and `f` is called with each piece of the last response's body, in
    order, 64 KiB each but the last, until its end or a `Stop`. A piece may end
    anywhere: inside a chunk of a chunked body, a UTF-8 character or a row. The answer
    is `Ok((res, state))`, `res` the status and the headers with an empty `body`.
  - **Only a success is folded.** A status other than 2xx gives the response with its
    body read whole, as `send` reads it (within `max_body`, `TooLarge` past it), and
    `init` untouched: `f` is never called. So a `(res, state)` whose `res.status` is
    not 2xx folded nothing, by construction, and an error page (a 404's, a 503's) never
    reaches a fold that expects the data, as `curl -f` fails rather than write one
    into the output. A status is still not an error: the program reads `res.status`,
    and the error's body in `res.body`.
  - **The limit.** `limit` is the most bytes of body folded, in place of `max_body`: a
    larger one is `TooLarge`, before anything of it is read when its `Content-Length`
    says so, and at the piece that passes it otherwise (`f` has then seen the pieces
    before it). It is more than 0 (`requires limit > 0`): 0 would be neither "no
    limit" (as a timeout of 0 is for a server, above) nor "no bytes", so it cannot be
    written, and there is no form without a limit; a program that takes anything
    writes a large number. The client's timeout covers the whole call, the fold
    included, so a client that reads large bodies says a longer one.
  - **An unfold.** `send_unfold(req, init, next)`, with `next: fn(S) -> Option[(Bytes,
    S)]` as for `write_chunks`: the request's head is sent with `Transfer-Encoding:
    chunked` in place of a length, then each chunk `next` gives (an empty one is
    skipped: it would end the body), then the end, and the response is read as
    `send` reads it. The request's own body is not sent. A redirect is the response,
    whatever `max_redirects` says: the body cannot be sent again. A server that stops
    reading (it answered early, a 413) makes the next chunk `Io`.
  - **A range.** `get_range(url, from: a, len: n)` (`a >= 0 && n > 0`, and `n` at most
    `max_body`) sends `Range: bytes=a-(a+n-1)`. A `206` must say in its
    `Content-Range` that it starts at `a` and ends no later than `a+n-1` (it may end
    early, at the resource's end), or the call is `Protocol`; its body is those bytes. A
    server without ranges answers `200` with the whole body: it is read up to the
    range's end and no further, the `n` bytes from `a` are cut out of it, and the
    body is shorter, or empty, when the resource is. Those bytes read count against
    `max_body`: a range that ends past it is `TooLarge`, before anything is read. Any
    other status is the response as `send` gives it (a `416` for a range past the
    end). A request that has its own `Range` is `Invalid`. Two calls see one version
    of the resource only if it does not change between them: *(later)* `If-Range`
    with its `ETag` (§16).
  - **The connection is held between calls**: the one place where the host keeps
    something open while the program runs. A file is opened again for each piece
    (§6.1), but a response cannot be asked for again from where it was, so the loop's
    calls (`http_open`, then `http_chunk` for each piece, or `http_begin`, then
    `http_write` for each chunk and `http_finish`) share one connection, by a handle
    the host keeps for the task that opened it. It is closed at the body's end, on an
    error, a cancellation or a deadline (checked before each piece and in every wait,
    `Cancelled`), by `http_close` after a `Stop`, and by the host when the task ends,
    a trap in `f` or `next` included. The loop is the prelude's, in Ayu, so the host
    never calls into the program; those six builtins are the prelude's alone (`'http_open'
    is the prelude's: the host holds the connection between calls; call a client's
    send_fold, get_fold or send_unfold (std/http)`). `get_range` is one call,
    `http_range`, as `http_send` is.
  - **The same rules as every call**: `[net]` (§12.5) is checked before connecting,
    `public_only` on each address, a call under `ayu test` is `Unsupported`, each read
    and write runs on greent's blocking pool (§8.4), or on the task's own thread under
    `AYU_RUNTIME=threads`, and a traced call is a `CLIENT` span.
  - **Record and replay** (§12.8): each piece read, and the answer of a range, is kept
    beside the recording by its content, up to `[record] max_blob` (§12.5) of each
    body; each chunk sent is kept by its hash, and a replay that sends other bytes
    diverges.
- *(later)*: the
  machine's own trust store, as a setting that names it; a pool of connections kept
  alive for each host, which would also save TLS handshakes; a proxy (`HTTP_PROXY` is
  not read);
  `Expect: 100-continue`; compressed bodies; cookies; changing an `http.send` answer in a
  counterfactual replay (§12.8); calling an `Endpoint` with its types; and retries, only
  for what is marked idempotent (§16, "Cloud native, 2"). The page calls its own server
  with a command, not this client (§10.6).

### 13.7 Language versions

A package says which version of the language it is written for, so that the language
can change in ways that would break old code without breaking it, as Go modules have
their `go` line and Rust crates their edition:

```toml
# ayu.toml
[package]
ayu = "0.1"
```

- **The format** is `MAJOR.MINOR`, without a `v` and without a patch number. The first
  version is `0.1`. `ayu version` prints the versions the compiler compiles.
- **Each package is compiled with its own version.** The project's packages take the one
  in its `ayu.toml`; the packages of a dependency (§13.2) take the one in that module's
  own `ayu.toml`, whatever the project's says. A program updates the compiler without
  updating its dependencies, and a dependency moves to a new version without its users
  moving.
- **Where the version is missing:**
  - A file or a directory without an `ayu.toml` above it is written for the compiler at
    hand: the newest version it compiles.
  - An `ayu.toml` without `ayu` is compiled as the *oldest* version the compiler still
    compiles, since when it was written cannot be known, and the build warns: `add
    ayu = "0.1" under [package]`. `ayu get` writes the field into a manifest it creates,
    and every `ayu.toml` in this repository has it.
  - A dependency whose manifest does not say (or that has none) is compiled as the
    oldest version too, without a warning: it is not the project's to fix.
  - Standard packages, the prelude and code the compiler writes (derived impls) are
    compiled with the compiler's own, newest version.
- **A version the compiler does not compile is an error**, before anything is compiled:
  `this package needs ayu 0.2; this compiler supports up to 0.1: update the compiler`, or,
  for one older than it still supports, `... is written for ayu 0.0, which this compiler
  no longer supports`. For a dependency the message names the module and its version.
- **What a version may change:** syntax, and the meaning of code: what a program may
  write, what it is checked against and what an expression does. Each such change is
  *gated*: the compiler checks it against the version of the package the code is in, at
  the point where that package is compiled (parsed, type-checked or compiled to Wasm).
  So one program may hold packages that see the language differently.
- **What a version may not change:** anything two packages share. The ABI, the
  representation of values, and what a value of a type means are the same in every
  version: an `Int`, a `String`, a struct or a `Result` handed from a package written for
  one version to a package written for another is the same value to both. A change that
  cannot be gated per package without changing that is not made by a version.
- **The registry.** Every gated change is listed in the compiler (`src/lang_version.rs`)
  with an id, the version that introduced it and what it changes. `ayu version
  --changes` prints the list; a stage of the compiler asks whether the package it is
  compiling has a change (`versions.of(package).has(&CHANGE)`), never compares version
  numbers itself. No change is gated yet, so every supported version compiles the same.
- **Before 1.0**, a breaking change may still land for every version at once, without a
  gate, when the maintainers decide. Integer overflow turning from wrapping into a trap
  is such a change: every version traps, and no version keeps wrapping. So is the
  prelude's `Decimal` taking its scale and rounding mode by label (`a.div(b, scale: 2,
  round: RoundHalfEven)`, §6): every version writes the labels. So is `Array` becoming
  the sequence the language gives: `[1, 2, 3]` is an `Array` (§4), and so are what
  `args()`, `env_vars()` and `s.split(sep)` return and the pieces and parts a template
  literal gives `from_template` (§4, template literals), in every version. The field exists
  so that, from now on, a change *can* be gated, and so that tools know what each
  package was written for.
- **Not yet:** `ayu fix --to <version>`, which would rewrite a package for a newer
  version, change by change from the registry, and set its `ayu` field. The self-hosted
  stages (`selfhost/`) find the project root by its `ayu.toml` but do not read the
  manifest, so they do not read the version either.


### 13.8 Versions of outside standards *(implemented for OpenTelemetry)*

What a program writes for other software to read follows standards that have versions
of their own: OpenTelemetry's semantic conventions (§12.7). Their versions move apart
from the language's, so a package names them apart from it, in `ayu.toml`:

```toml
[standards]
otel = "1.45"
```

- **A new version of a standard comes in a patch release** of Ayu, as one more version
  the compiler writes. It changes nothing for a program until the program names it, so
  updating the compiler never changes what a built program sends.
- **The compiler writes several versions of each standard**, as it compiles several
  versions of the language, and `ayu version` lists them. One it stops writing is
  announced in this section a release before, and naming it then is an error that says
  which versions it writes.
- **Where the version is missing**, as for the language's (§13.7): `ayu get` writes the
  newest into an `ayu.toml` it creates, and a manifest without it is built with the
  oldest the compiler writes, with a warning that says what to add.
- **The project's version is the program's**: a standard says what the built program
  sends, so a dependency's `[standards]` is not read.
- Not here: OpenAPI, which a tool outside the compiler makes (§10.6), with its own
  versions.

### 13.9 Experimental features

A new feature can be used before it is settled: a program turns it on by name, and the
build says so.

```toml
# ayu.toml
[experimental]
features = ["markup"]
```

- **Using one without turning it on is a compile error**, at the first place it is used,
  that names it and says what to add: `'markup' is experimental; add it to
  [experimental] features in ayu.toml, or write `@experimental(markup)` at the top of
  this file`. A name the compiler does not know is an error
  too, and says which names it knows.
- **A file can turn on syntax for itself** (implemented), with a line at its top, before
  its imports: `@experimental(markup)`. It covers that file alone, so a program of one
  file, or one given as text (the playground, the tour), can use it without an
  `ayu.toml`. Only a feature that is syntax may be turned on so; one that reaches the
  whole program (names it exports) is turned on in `ayu.toml`. A dependency's files may
  not: what a dependency uses is in its `ayu.toml`, where the project that builds it must
  name it too (below). The line anywhere else, a name given twice, or one the compiler
  does not know is an error.
- **An experimental feature may change or go away in any release**, a patch release
  included, without a language version (§13.7): that is what turning it on accepts.
  What it changes is said in the release's notes. Nothing else in a release may break.
- **A dependency that uses one needs the project to turn it on too.** Each package is
  checked against its own module's `[experimental]`, and the build also fails unless the
  project's names every feature its dependencies use, saying which dependency uses which.
  So whether a program holds something that may break is known before it is built, and
  by the person who builds it.
- **The registry.** Every experimental feature is listed in the compiler
  (`src/experimental.rs`), as gated changes are (§13.7): its name, what it covers
  (syntax, a standard package's API, a command, names in what is exported such as
  OpenTelemetry's in development, §12.7), the release it came in and its state. `ayu
  version --experimental` prints the list. *(later)* A declaration of a standard package
  made part of one, in a form still to be decided (not `@experimental`, which turns one
  on in a file).
- **The features.**
  - `otel-development`: an export writes the OpenTelemetry names still in development
    under a version that leaves them out (§12.7): `thread.id` under `otel = "1.45"`.
  - `markup`: elements written in Ayu code, `<p>${x}</p>`, read into calls of `std/html`
    (§10.4). Its error is at the first element of a file that writes one. A file may turn
    it on for itself.
- **How one ends.** It becomes stable in a release, and from then on naming it in
  `[experimental]` does nothing but warn that it is no longer needed. Or it is removed,
  and naming it is the error for a name the compiler does not know, saying it was
  removed and why.
- *(later)* `ayu caps` and `ayu check` list the experimental features a program uses,
  with the packages that use them.

### 13.10 Proofs (`ayu.proofs`)

What `--verify` proved of a package (§7.1) is kept beside its sources, so that a build
leaves those checks out without running a solver.

```toml
# src/std/gzip/ayu.proofs
solver = "Z3 5.4.1"
hash = "5bfff78e45efc87d"
prelude = ["Int.compare", "array_get"]
proved = [
  { fn = "std/gzip.reader", kind = "requires", nth = 0, check = "limit >= 0" },
  { fn = "std/gzip:backwards", kind = "overflow", nth = 0, check = "+" },
]
```

- **One file for each package**, in the package's directory (§13.1), written by the
  verifier and never by hand. It is TOML, as `ayu.toml` is, with four keys:
  - `solver`: the solver and its version. What a solver proves within its time limit
    depends on its version, so the file says which made it; for the standard packages it
    is the one `tools/z3/VERSION` pins.
  - `hash`: 16 hex digits, the 64-bit FNV-1a of what the proofs rest on: the package's
    files (names and text), those of the packages it imports and theirs, and the parts of
    the prelude named in `prelude`, with the declarations of the prelude's types, traits
    and capabilities. The prelude's comments never count.
  - `prelude`: the prelude functions the package's functions reach through the typed
    program's calls, the compiler's own included.
  - `proved`: each check proved. `fn` is the function as the compiler names it
    (`std/gzip.reader`, and `std/gzip:backwards` for a private one), `kind` the check's
    kind (`requires`, `ensures`, `invariant`, `overflow`, `shift`, ...), `check` its text
    (the clause, the operator of an overflow, the method of a shift), and `nth` which of
    the function's checks of that kind and text it is, from 0. No line or column: the
    file does not depend on the program it was worked out in.
- **What it does.** A build leaves out the checks listed for a package whose hash is that
  of its sources, as `ayu build --verify` would (a `requires` only where every caller is
  verified, §7.1). A file whose hash differs, one that cannot be read, or none, leaves
  every check in: an edit makes a file stale, never wrong. Each package has its own, so
  changes to two packages never touch the same file.
- **A file is a claim, so who made it matters.** A false one would leave out checks that
  can fail.
  - The standard packages' files are built into the compiler with their sources
    (`src/std/<name>/ayu.proofs`) and trusted as the compiler is. They are written with
    the pinned solver, by `AYU_BLESS=1 cargo test --test std_proofs -- --ignored` or by
    CI, which writes the stale ones again after each change lands on main and merges
    them through a pull request, so that a change to a package needs no solver to be merged.
  - *(later)* A project's own packages: `ayu check --verify --write-proofs` writes their
    files, on the developer's machine or in the project's CI, and builds use them.
  - *(later)* A dependency's file is not trusted as fetched. A build uses it only after
    verifying the package itself and finding the same, which the build cache (§13.3)
    keeps, so each version is verified once. A file signed by a CI the project trusts
    could later stand in for that.
## 14. Roadmap

The order puts each distinguishing feature in early, in a small form, so that real Ayu code
shows what makes the language different. The features are then deepened afterwards.

1. **Core language.**
   - done: expression-based syntax, `struct` / `enum`, exhaustive `match`, and generics
   - done: `String` literals, interpolation, concatenation and comparison
   - done: closures and function types with capabilities
   - done: reference counting, atomic in modules with threads (§9)
   - done: `Float`
   - done: `Char`
   - done: Perceus, step 1: last uses are moves
   - done: Perceus, step 2: reuse in place
   - done: Perceus, step 3: drop specialization and borrowed parameters
   - done: `Array[T]`, updated in place when uniquely owned
   - done: `Bytes`
   - done: `BigInt` and `Decimal`, and the operator traits `Add`, `Sub`, `Mul`, `Neg`
   - done: `BigInt` and `Decimal` in `std/json` and as `std/db` parameters
   - remaining: the rest of `String`
2. **Capabilities.** `with` clauses, checking them at call sites, import modules named after
   capabilities, and `ayu caps` (done). Capabilities in function types (done). What `Fs`,
   `Env`, `Clock` and `Random` offer, recorded for replay (done). Files read and written
   in pieces, their pieces kept beside a recording (done, §6.1); the HTTP client's bodies
   too (done, §13.6), and the server's (done, §13.6, `run_streaming`). Capability
   polymorphism, capability variables `[e]` (done, §5), and a struct's (done, §5). Later:
   `restrict` (§6.1), and capability variables inside enums and other types.
3. **Contracts and holes.**
   - done: `requires` / `ensures` and `where` clauses, checked at run time
   - done: typed holes (`?name`) and the `check --json` hole report
   - started: SMT verification (step 10)
4. **Tests.**
   - done: `test` blocks, `assert` / `assert_eq`, `ayu test [--json]`
   - done: property-based tests (`test "name" for x: T`, §12.2)
   - remaining: test files (`_test.ayu`), doc tests, and test caching (§13.5)
5. **Tracing.** It comes before threads so that spans follow `spawn` from the start.
   - done: function spans, the `ayu_trace` switch, `ayu run --trace` (Chrome trace format),
     `--profile` (table and folded stacks), OTLP/HTTP JSON export, `ayu build --no-trace`,
     the name section, named trap paths, `ayu run --perf-map`, performance hints
     that measure lint findings in a profile, and the program turning its tracing on and
     off and sampling it (`set_tracing`, `OTEL_TRACES_SAMPLER`)
   - done: following OpenTelemetry's versions (§12.7: the `schemaUrl`, one table of
     names, snapshots of exports; §13.8: `[standards] otel` in `ayu.toml`)
   - remaining: `trace "name" { ... }` blocks, `ayu test --trace`, metrics, OTLP over
     https / protobuf, exporting a long run's spans while it runs, and skipping trace
     points in tiny leaf functions
6. **Threads.**
   - done: shared memory and the wasi-threads module layout, `spawn f(x)`, `Task` and
     `join`, failures in tasks, and running threads under Wasmtime
   - done: `Chan` with `chan(capacity)`, `send` and `recv`, buffered and unbuffered
   - done: schools (functions and `school { }`), handing over returned tasks, and
     failures that travel through `join` and schools as Wasm exceptions
   - done: `task.try_join()`, which turns a task's failure into an `Err`
   - done: `select` over `recv` and `closed()` arms, with an optional `_` arm
   - done: cancellation (§8.2): `cancel`, `cancelled`, the `Result` of every wait, the
     `cancelled()` arm of `select`, school deadlines, and the shutdown's grace period
   - done: `close` and `for v in ch`
   - remaining: `select` on `send` and timeouts, `spawn { ... }` blocks, `Mutex` and
     `Atomic`
   - remaining: the escape analysis that marks objects as shared (§9)
   - remaining: testing under greent
   - done: the deterministic scheduler for tests: seeds, `--explore`, and deadlock reports
   - done: a systematic mode for exploration, `--systematic` and `--schedule` (§8.5);
     remaining: PCT and DPOR
   - done: spans that follow `spawn`, one trace track per thread
   - remaining: spans for `join` and the ends of schools, and park times reported by
     greent
   - done: `ayu run --record` and `ayu replay` (§12.8): channel lock order, output and
     `Net` results, per thread
7. **Packages and incremental builds.**
   - done: directories as packages, `import` of the project's packages, `pub` types
   - done: `import "github.com/..."`, `ayu get`, `ayu.toml` / `ayu.lock` and MVS
   - done: capability budgets for dependencies (§13.2)
   - remaining: the query-based compiler with a content-addressed cache (§13.3)
   - remaining: `ayu deps` (with `--path`), `ayu impact` and `ayu test --affected`
     (§13.4), `ayu mod verify` and `vendor` (§13.2)
8. **Interop stage 1.** `extern` / `@export` and the ABI-safe types (`extern fn` over
   scalars, with its contract checked at the boundary, is done; `@export` and the other
   types remain).
9. **Traits and the standard library.** Traits, impls, bounds and default methods, with
   `Eq`, `Ord` and `Show` behind `==`, `<` and `"${}"`, `derives`, `Map`, tuples, and
   `for` over lists, maps and ranges, `ayu fmt`, and `ayu lint` with its first rules
   (done). `std/json` and `derives Json` (done, §13.6). Remaining: a lazy `Iterator`
   trait (after associated types), more lint rules, and extensions for `lint` and
   `test` (§12.4).
10. **Static verification.** An SMT backend for contracts (started: `ayu check --verify`
   for `Int` / `Bool` / `String` code, structs, enums and `match`, list lengths, arrays, with
   loop invariants and measures; JSON counterexamples; `build --verify` leaves out
   proved checks; trusted contracts for the prelude's list functions). Remaining: calling
   closures, `<` on strings, contracts for `Map`. `Panic` and `Diverge` become tracked
   effects.
11. **Interop stage 2.** Relocatable objects, linking with `wasm-ld`, and `bindgen`.
12. **Language server.** `ayu lsp` (§12.6).
    - done: diagnostics (of unsaved text too), definitions, references, hover, symbols,
      completion, rename, formatting, signature help, semantic tokens, inlay hints, quick
      fixes; a Claude Code plugin
    - remaining: the type of any expression on hover, typed holes (§12.6)
13. **The browser**:
     - done: a JS host for the imports, `ayu build --target web` (§10.4); `ayu build --exe`,
       one executable for servers and containers (§12.9);
     - done: the `Dom` capability and `std/html`, an Elm-style framework whose `update`
       and `view` are pure by their types (§10.4);
     - done: commands (§10.4: timers, `to_js`), subscriptions (timers, keys) and keyed
       children;
     - remaining: a `Js` capability, more subscriptions, and a model of waiting that suits
       the main thread.
     - full-stack apps, with the types of an API shared between the server and what
       calls it (§10.6). Stage 1, the server (done): `std/json` and `derives Json`,
       `std/http`, `Endpoint[Req, Res]`, and the list of endpoints for other languages'
       tools (`ayu endpoints`). Stage 2, the page in Ayu too: the command that calls an
       endpoint (done, `html.call`); `ayu dev` (done); building both in one command (planned).
14. **Proofs.** Theorems and tactics *(later)*.
15. **Self-hosting.** The compiler, rewritten in Ayu one stage at a time, under `selfhost/`.
    Each stage is held to the Rust one it stands for: `tests/selfhost.rs` runs both over
    every Ayu file in the repository and over edge cases, and their output must match.
     - done: the lexer (`selfhost/lexer`), token for token and error for error. It keeps a
       Float literal's text;
     - done: the parser (`selfhost/parser`), tree for tree and error for error, with the
       impls a `derives` clause writes;
     - in progress: the type checker (`selfhost/typeck`). So far it adds the prelude to a
       program, as the Rust compiler does before type checking, and collects the
       declarations: types, constructors, signatures, traits and which types implement
       them, with the errors in them. It loads the packages a program imports, its own and
       the standard ones (not yet modules fetched with `ayu get`);
     - remaining: the rest of the type checker, the code generator, and then the compiler compiling
       itself.

## 15. Open questions

- Trait coherence and orphan rules.
- Byte literals (`b'a'`).
- **Tracing scoped like logs.** `Log` decides where logs are written (§6.1); the same
  could hold for trace points, a `Trace` capability under which spans are recorded. It
  conflicts with tracing any program without changing its source (§12.7), so it would
  more likely be a way to leave a part out (a library's calls, say) than one to opt in,
  which wants a form for taking a capability away (`without Trace`) that the language
  does not have. Not decided.
- **Pinning external tools.** The proofs depend on the version of Z3 that made them
  (`tools/z3/VERSION`, checked against each `ayu.proofs`, §13.10). A program's own external
  tools (a solver, a code generator, the processes `[process]` lists) could be pinned the
  same way, by version and checksum in `ayu.toml` and fetched by `ayu get`, so a build
  does not depend on what is installed. Not decided.

Settled since: a line that starts with `&&` or `||` continues the one before (§3, line
continuation); generics are monomorphized (§9); counterexamples are reported in
`ayu check --json --verify` (§7.1); and `Int` stays 64 bits, with arithmetic that does not
fit failing rather than wrapping (§4), while `BigInt` is the integer of any size.

## 16. Decided, not built yet

Directions agreed on in design discussions, recorded here so that they do not depend on
anyone's memory. Each is *(later)* unless a section above says more. Where a section
covers part of one, it is named.

What was built from this list is described in its own section, and only what is left of
it stays here: cancellation and school deadlines (§8.2), health and readiness probes
(§12.9), structured logs (§12.7), `ayu compat` (§7.1), counterfactual replay and
`ayu why` (§12.8), peers in `ayu.toml` with the direction `ayu caps` shows (§12.5), and
each module held to its own `[net]` and `[fs]` lists at run time (§12.5).

**Language**

- **Cancellation, the rest** (§8.2): exploring a cancellation at each wait under
  `ayu test --systematic`, and a typed error with the typed `NetError`.
- **Deadlines on spans**: a school's deadline (§8.2) recorded on its tasks' OTel spans.
- **Linear types, the rest** (§4): an error path that hands the resource back
  (`Err((tx, e))`); the host closing a linear handle when a task traps; `Conn` and other
  resources of the standard library as linear types; generic code that keeps a value
  used once (a bound). The error path is to be done on its own, when a database driver is
  written in Ayu, apart from a linear `var` given a new value in a loop (built).
- **Typestate**, with phantom type parameters and linear types (`Conn[Open]`,
  `Conn[Closed]`): no new syntax.
- **Data in pieces.** Files are built (§6.1,
  "Files in pieces": `fold_chunks`, `fold_range`, `write_chunks`, `file_size` and
  `read_range`, with their recording in §12.8 and `[record] max_blob` in §12.5), and so
  are the client's half of HTTP (§13.6, "Bodies in pieces": `send_fold`, `get_fold`,
  `send_unfold` and `get_range`) and the server's (§13.6, `run_streaming`: a route
  says that it folds, with `http.Incoming` for the request's body and `http.Outgoing`
  for the response); what is left:
  - **Capabilities and limits**: bodies under the `Net` call they belong to; files under
    `[fs]` too (§12.5, built).
  - *(later)* **One version across ranges.** A resource that changes between two
    `get_range` calls gives pieces of two versions. `read_range` refuses that for a
    file by its `FileVersion` (§6.1); the HTTP form is `If-Range` with the resource's
    `ETag`, so that a changed resource answers 200 with its new whole, which
    `get_range` does not send yet.
  - **Handles are for dialogues**, and come with the database drivers written in Ayu
    (§13.6, "Drivers"): a socket that sends and receives in turn is a linear handle
    (`Conn`). A linear `var` may already be given a new value inside a loop (`conn =
    conn.write(q)?`, §4); what it waits for is the host closing one a trapped task leaves. Files get handles from the same work if
    a program needs two files read side by side (merging two sorted files); until then the
    fold, the unfold and `read_range` are the one way.
  - *(later)* A lazy `Iterator` (§4, waiting for associated types) over the same pieces;
    the fold stays the way the host drives them.
- **Narrower capabilities**: `restrict` (§6.1) also taking capability values limited to a
  directory (`Fs` under `./data`) or to hosts (`Net` to `api.example.com`).
- **Where the network goes, the rest.** `Net` stays one capability; which way a
  connection goes is in the module's imports and shown by `ayu caps`, and to whom is
  `[net]` in `ayu.toml` (§12.5), which the host enforces for each module. Left:
  - **An architecture map** from these outputs without running anything: per service,
    the routes it listens with (`ayu endpoints`), the functions that connect
    (`ayu caps`) and the peers they may reach (`[net]`), drawn across services by a
    tool in `x/`.
  - `Fs` the same way is built: directories to read and to write in `[fs]` (§12.5),
    each module held to its own.
  - This is not `ayu run --allow` (Decided against, below): that flag would repeat what
    the types already say, while a peer list (or a list of directories) says what they
    cannot, and it is part of the project, reviewed in its diff, not a flag at run time.
- **Test doubles for capabilities**: `test "..." with Clock = fixed(...), Net = fake(routes)`.
  For now record and replay (§12.8) and capabilities cover this.

**Verification and change**

- **Breaking changes and semver, the rest.** `ayu compat` (§7.1) checks a public
  signature, a stronger `requires`, a weaker `ensures`, a new capability, struct fields,
  enum variants and the bump between tags. Left: `ayu api` itself (§12.10), traits and
  impls, and a dependency's API seen from `ayu get` (refuse or warn on an update whose
  API broke without a major bump).
- **Change contracts** live in a file per pull request, reviewed by a person (code
  owners), not in the source, so that a model cannot loosen them to pass.
- **Regression replay** (§7.1, §12.8): `ayu replay <recording> --against <new version>`
  runs the new code on the recorded capability calls and stops where they diverge; that
  report is the diff of functions with capabilities.
- **Property tests from contracts**: inputs that meet `requires`, checked against
  `ensures`, for the goals the verifier could not prove.
- **`Trusted` in verification results**, saying which proofs rely on a trusted contract
  (the prelude's, an `extern` function's), and **contracts in a custom section** of the
  module, so that linking two Ayu modules proves their contracts fit (§10.1). WIT waits
  until the Component Model has threads.
- **Relational verification, generalized** (the machinery of `ayu diff`): a sequential
  and a parallel version agree; non-interference, that a secret does not reach an output
  (§4, Secrets); algebraic laws such as associativity, over several calls.
- **Holes with conditions**: what a hole's value must satisfy (`x >= -20`), from Z3,
  returned by `ayu mcp`'s `holes` (§7.3, §12.10).
- **Semantic ids of functions**, internal: which callees did not change (for `ayu diff`)
  and the key of cached proofs.
- **`ayu status`**: each contract and whether it is proved, tested, or checked only at
  run time.
- **Resource counts**: capability calls counted at run time, and costs measured and
  reported as measured, never as a contract (`complexity O(n log n)` cannot be proved).
  A bound on how many capability calls grow with the input is a later step, the proved
  form of the `n_plus_one` lint.
- **Stored data compatibility**: a change to a type that `derives Json` that makes JSON
  written by the previous version unreadable (a new required field, a changed type) is
  reported.

**Running in production**

- **The production runtime, the rest** (§8.4): `ayu run` and executables (§12.9) already
  run tasks on greent. Left: tracing (`--trace`, `--profile`, OTLP), `--record` and
  `--perf-map` on greent, which run on OS threads today; and a task with a deadline
  waiting for the time that is left of it, not in slices of 10 ms. Imports may later
  move to `wasi:sockets` and `wasi:http`, so that Spin or wasmCloud can run a module.
- **Signals in the program**: built (`std/signal`, §8.2). Left: `main` cancelled as a
  task is, and `signal.send_in_test` for `ayu test`.
- **Structured logs, the rest** (§12.7): exporting them over OTLP beside the spans, and a
  hole of any `ToJson` type.
- **TLS and database drivers** in the host (rustls and existing crates), offered as
  builtins behind capabilities, until static linking with Rust (§10.2) can use the
  crates directly. The HTTP client is built, over HTTP/1.1, and TLS for outgoing
  connections: the client's `https://` (§13.6, "TLS") and Postgres (§6.1, `sslmode`),
  verifying certificates always, and a server's side at the socket:
  `listener.accept_tls(chain, key)` (§6.1), which `std/http`'s server uses with
  `.tls(chain, key)` (§13.6). Left: client certificates for Postgres.
- **Services, for microservices**: a call to another service as a language feature.
  `pub service Billing { fn charge(req: Charge) -> Result[Receipt, String] requires ... }`
  declares one; the server and the client are generated from it. A function that calls
  it lists the service as a capability (`with billing.Billing`, §6.1), so `ayu caps`
  shows which functions depend on which services. The wire format is HTTP and JSON,
  compatible with Connect, on `std/http` and `ToJson` / `FromJson`; gRPC (protobuf)
  later. The same declaration runs in one process (calls in memory, for tests and a
  modular monolith) or across the network, without changing the code. Deadlines,
  cancellation (§8.2) and trace context pass to the called service in headers;
  contracts are checked on both sides, and a breaking change between the versions of
  two services is reported before deploying (the semver check above, at the service's
  boundary); a recording replays the calls to other services. After cancellation.
- **Durable execution**: a function `with Durable` is a workflow that resumes after a
  crash by replaying its recorded capability calls. After the production runtime.
- **Plugins at run time** (§10.7): part of an application shipped as a separate Wasm
  module and loaded, or replaced, while the server runs. A trait is the interface and a
  slot in the source names it with a literal grant; modules are signed, checked against
  the interface's types, linked with only what is granted, held to limits on memory,
  fuel and time, and swapped without dropping a call, through a canary that rolls back
  on errors; a revoked key unloads what it signed. In three phases: a trusted local
  plugin reloaded in a slot, with a canary split by hand, then signatures, revocation,
  automatic canary rollback, grants and limits (before anything untrusted is loaded),
  then contracts and versions.
- **CLI programs**: `derives Args` for command-line arguments is in (`std/args`,
  §13.6), as are standard input, terminal checks and exit status (§6.1), and running other
  programs (`Process`, `std/process`); and signals in the program (`std/signal`, §8.2).

**Tooling**

- **Documentation from the code.** What a function, type or rule does is written once,
  in a comment on the code that does it (a doc comment on a prelude or `std` declaration,
  `///` on the compiler's item), and the reference is generated from those comments; no
  fact is only in a document. What a reader has to read stays narrow: an agent working
  on a function reads its comment (or the page made from it), not this specification.
  Prose here keeps what code cannot say: the principles (§2), decisions with their
  reasons, the roadmap, the open questions and what was decided against. Done: the
  public declarations of the standard packages and the prelude carry `///` comments,
  `ayu docs` makes `docs/std/` and `docs/prelude.md` from them (the built-in types'
  methods, the prelude's types and functions), and `tests/std_docs.rs` checks they are
  current and that the declarations with no comment only become fewer; `docs/cli.md` is
  made from `ayu --help` (`src/cli.rs`). Left: moving the reference parts of this specification (§13.6 first) into the
  code, a section at a time.
- **`llms.txt`**: a summary of the language for models, generated from the compiler's own
  tables (keywords, `methods.rs`, the prelude, the tour) and checked in CI, with only a
  "pitfalls" part written by hand.
- **Experimental features, the rest** (§13.9): `[experimental]` in `ayu.toml`,
  `@experimental` in a file and `ayu version --experimental` are built. Left: `ayu caps`
  and `ayu check` listing the experimental features a program uses, and a way to make a
  declaration of a standard package part of one.
- **The AST for other tools**: `ayu ast` as JSON, structural queries (`ayu query 'fn with
  Net'`), and rewrites on the tree (§12.6, §12.10).
- **Debugging**: the call stack and locals at a failure, `dbg(x)` without a capability, a
  DAP debugger, and stepping back through a recording (§12.8).
- **Performance**: benchmark history recorded in CI (the compiler's own, and `ayu bench`'s,
  §12.11), Wasm tail calls, and inlining small functions.
- **Functions checked not to allocate** *(later, experimental first, §13.9)*: `alloc 0`,
  which replaced the planned `@budget(alloc: 0)`. A function
  marked so, and everything it calls, is checked by the compiler to allocate nothing on
  the heap, and the build lists every place that would, as OxCaml's `[@zero_alloc]` and
  Clang's `nonallocating` do. A hot loop or a handler with a latency budget then keeps
  that property, instead of a profile finding it lost. Ayu could go further than they do:
  with reference counting, also no count touched (no `inc` or `dec` that Perceus left
  in). Open: how it is written (an `alloc` clause in the style of `cost`, §9.1, an
  attribute, or an effect in the `with` clause that a function without it lacks), and
  what of a host call.
- **Self-hosting is done** when the compiler built by itself builds itself again to the
  same bytes (§14, step 15).
- **Around the language**: an ASCII-art logo in `ayu version` (in color on a terminal,
  plain in a pipe), a VS Code extension from the TextMate grammar, GitHub Linguist later,
  and ayu-lang.org.
- **Prompts as typed templates** (§11): data apart from instructions, `Untrusted[T]` for
  what comes from outside, the result read as a type, a model's tools within the
  caller's capabilities, responses recorded and replayed, and the API key kept by the
  host.

**Cloud native**

Decided as a direction; of it, the probes and the shutdown of part 1 are built
(§12.9). Four parts, each usable without the
others. Kubernetes and Envoy are the targets because they are what a service is deployed
on; the same pieces work with other orchestrators and with other Proxy-Wasm hosts.

**Cloud native, 1: running on Kubernetes**

- **Probes and a shutdown that matches the platform's**: built, in §12.9 (`/livez`,
  `/readyz` and `@health(ready)` on `AYU_ADMIN_PORT`; on SIGTERM, not ready at once,
  the listeners closed after `AYU_DRAIN_MS`, the requests cancelled at `AYU_GRACE_MS`).
  Liveness becomes "the scheduler is making progress" under greent (§8.4).
- **Logs, traces and settings** as already planned: JSON lines on stdout with the trace
  ids, OpenTelemetry from the standard variables (§12.7), settings from the environment
  (`std/config`).

**Cloud native, 2: a service in the mesh (behind an Envoy sidecar)**

- **Headers follow the work.** `traceparent`, `tracestate`, `baggage`, `x-request-id`
  and B3 that came in with a request go out with every HTTP call and service call made
  for it, across tasks and threads (traces already follow tasks, §12.7). Nothing to pass
  by hand.
- **Deadlines follow the work.** The time the caller still waits
  (`x-envoy-expected-rq-timeout-ms`, `grpc-timeout`, or `Connect-Timeout-Ms`) becomes the
  request task's deadline (cancellation, §8.2), and outgoing calls send what is
  left. Work stops when the caller has given up.
- **Retries the mesh can trust.** A service's function is marked `idempotent`; only those
  are retried, by the mesh or the client, and the generated route says so. A call that
  is not idempotent is never retried silently.
- **Draining with Envoy.** During a shutdown, responses carry `Connection: close` so the
  sidecar opens new connections elsewhere.
- **Who is calling.** When the program is told it runs behind a sidecar (`AYU_MESH=envoy`),
  the caller's identity from `x-forwarded-client-cert` is a typed value (a SPIFFE ID)
  that a handler can require. Without that setting the header is not trusted.

**Cloud native, 3: without a sidecar (proxyless, xDS)**

- The runtime is an xDS client (ADS: listeners, routes, clusters, endpoints, and SDS for
  certificates), so a control plane such as Istio configures an Ayu service as it would a
  sidecar: endpoints and load balancing (round robin, least request), outlier detection,
  timeouts and retries from the route, and mTLS with SPIFFE identities. The program's
  code does not change: `with billing.Billing` is resolved through xDS when a bootstrap
  is given (`AYU_XDS_BOOTSTRAP`, the same file format as gRPC's proxyless clients), else
  through DNS. This saves the sidecar's memory and a hop per call.
- It needs gRPC (xDS is gRPC), so it follows the gRPC transport for services. It starts
  with the subset proxyless gRPC supports.

**Cloud native, 4: inside Envoy (Proxy-Wasm filters)**

- `ayu build --target proxy-wasm` writes a filter for Envoy (and Istio's `WasmPlugin`, and
  other hosts of the Proxy-Wasm ABI 0.2.1). `std/proxy` gives the callbacks as a trait
  that a filter type implements (`on_request_headers`, `on_request_body`,
  `on_response_headers`, ..., each returning whether to continue or to answer now).
- What a filter may do is a capability, as everywhere: reading and changing headers and
  bodies, calling another cluster (`ProxyCall`), shared data, metrics. `ayu caps` lists
  them, so a filter that only checks a header provably makes no calls. Proxy-Wasm hosts
  run a filter on one thread per worker, so `Spawn` is not available there, and that is
  a compile error rather than a failure in Envoy.
- `ayu test` runs a filter against a mock host (headers in, the decision and the changed
  headers out), deterministically, with contracts checked as anywhere else; an
  authentication or rate-limit filter is tested without starting Envoy.

**Authentication and authorization**

Who a piece of code acts for, and what it may do, written in Ayu and checked by the
compiler. Decided as a direction; nothing here is built yet.

- **The actor is a capability.** `fn delete(doc: Permit[Delete, Doc]) with Actor[User],
  Db` runs on behalf of a `User` (the program's own type for who acts). `actor()` gives
  that value, and only a function `with Actor[User]` can call it, so a signature says
  whose authority it runs with, and `ayu caps` lists every function that acts for a user.
  Work that acts for no one is `with System` (a scheduled job, a migration), and the two
  are not interchangeable: code acting for a user cannot reach a function that needs
  `System` by accident, which closes the confused deputy.
- **Where an actor comes from.** Authentication is ordinary Ayu code: a function that
  turns a request into `Result[User, Unauthenticated]`, from a session, an API key, a JWT
  or OIDC token (verified with `std/auth`: JWKS, expiry, audience), or the mesh's identity
  (a SPIFFE ID, §16 "Cloud native"). `act_as(user) { ... }` runs a block with that actor;
  calling `act_as` needs the capability `Authenticate`, so the few places that may assume
  an identity are listed by `ayu caps` and reviewed. `std/http` runs the program's
  authenticator before a handler that needs `Actor[...]`, and answers 401 when it fails.
- **The actor follows the work.** A task spawned for a request acts for the same actor,
  as traces follow tasks (§12.7). A call to another service carries it (a signed token or
  the mesh's identity) and the callee's authenticator turns it back into a value. Work
  queued for later carries a `Delegation[User]`, which only code acting for that user can
  make and only `act_as` can use; an actor cannot be forged from an id.
- **Authorization is a permit.** A policy is a pure function, an impl of a generic trait
  (§4): `impl Policy[Edit, User] for Doc { fn allows(self, actor: User) -> Bool =
  self.owner == actor.id || actor.role == Admin }`. `authorize[Edit](doc)` (with
  `Actor[User]`) checks it and gives `Result[Permit[Edit, Doc], Denied]`. A function that
  edits takes a `Permit[Edit, Doc]`, not a `Doc`, so forgetting to authorize is a type
  error, and the document edited is the one that was authorized (the permit holds it).
  Only `authorize` makes a permit, as only a `t"..."` literal makes a template; a permit
  has no `ToJson` or `FromJson`, so it cannot be stored and brought back later, and it is
  valid only under the actor it was given to.
- **Policies can be analyzed**, because they are pure functions the verifier reads (§7):
  `ayu auth who Edit Doc` gives the condition under which an actor may edit a document;
  `ayu diff` on a policy (§7) reports a change that lets someone do something new, with an
  example actor and resource; a policy's `ensures` (`an admin may always read`) is proved.
  This is what Cedar and Zelkova do for policies in their own languages, here for policies
  in the program's.
- **Decisions are explained and recorded.** Every `authorize` is a trace event with the
  actor's id, the action, the resource's id and the outcome (never secrets or personal
  data, §4). A denial is explained by `ayu why` (§12.8): which part of the
  policy was false, for which values.
- *(later)* A policy as a query filter: listing only the documents an actor may read, by
  turning the policy into the `where` of a `std/db` template (partial evaluation, as in
  OPA and Cedar), proved to agree with `allows`.

**Research**

Features no mainstream language has, each resting on something Ayu already has: every
effect goes through a capability and can be recorded and replayed (§12.8), threads replay
deterministically (§8.5), and contracts are checked by Z3 (§7). Decided as directions.
Two that started here are built and described in their sections: the compatibility of
versions, proved (`ayu compat`, §7.1), and counterfactual replay (`ayu replay --override`
and `--inject`, §12.8). None of the rest is built yet. *(later)* Each is to land behind
an experimental flag first (§13.9).

- **Differential testing on production traffic.** Regression replay (above), for many
  recordings at once: `ayu replay --against <new version> <recordings...>` runs each
  sampled production request on the new code, feeding it the recorded answers of the
  database and the services it calls, and reports per request whether the response and the
  capability calls it made (the queries, their parameters, the calls to other services)
  are the same, and the first difference where not. Nothing real is touched. It rests on
  what counterfactual replay (§12.8) already does: answer from the recording, and stop at
  the first call it has no answer for. The runtime
  samples recordings in production (`AYU_RECORD_SAMPLE=0.01`). Leaving secrets and
  personal data (§4) out of them is not possible by type today: at the Wasm boundary a
  host answer is bytes, and a recording holds it whether or not the program wraps it in
  a `Secret` or a `PII` afterwards. What exists is `AYU_RECORD_REDACT`, by variable name
  (§12.8). The design: the compiler marks each capability call whose answer the program
  reads into a `Secret` or a `PII` (an `env_var` passed to `Secret.new`, a `std/config`
  field or a database column typed so), and the recorder writes those answers encrypted
  with a key kept outside the recording, or only their digest; a replay without the key
  stops at them and asks for an `--override`, as a redacted variable does now. A deploy is then reviewed as "these 37 of 10,000 requests of
  today would behave differently, and here is how".
- **Changing code while it runs.** `ayu run --live` (and the production runtime) swaps
  in a new version of a running program between requests or messages, keeping its state:
  values held by long-lived tasks, and what is in their channels. A type whose shape
  changed needs a migration function, `fn migrate(old: v1.Session) -> Session`, which the
  compiler requires and checks; a swap the compiler cannot show safe (a task stopped inside
  a function that no longer exists) waits until no task is there, or is refused. The same
  check upgrades durable workflows in flight (above).
- **Information flow types (non-interference).** A generalization of `Secret` and `PII`
  (§4): values carry labels (`Secret`, `Tenant[t]`, user-defined ones declared like
  capabilities), and the checker proves that nothing labeled reaches an output not allowed
  to see it, including through control flow (an `if` on a secret that changes what is
  printed) and through timing of the capability calls made. Tenant isolation in a SaaS
  becomes a compile error, not a code review. An explicit, greppable `declassify` is the
  escape hatch, as `expose()` is for `Secret`. Builds on relational verification (above).
- **Choreographies.** An interaction among several services is written once, as one
  function whose values live at named places: `let order = at Shop { read_order() }`,
  `let paid = order.send(Billing) ...`. The compiler projects it onto each service, giving
  each the part it runs and the messages it sends and expects, so the services cannot
  disagree about the protocol and cannot deadlock on it (endpoint projection, as in
  Choral and HasChor). The places are declared services (§16 "Services"), so the projected
  code is ordinary Ayu, with the same capabilities, tests and replay; `ayu test` runs the
  whole choreography in one process.
- **Synthesis from contracts.** `ayu fill --synth ?name` fills a hole without a model:
  it enumerates small expressions of the hole's type from the variables in scope and the
  functions the hole may call, smallest first, and keeps the first one Z3 proves meets the
  contracts around it. When a model proposes fills (`ayu fill`), the verifier picks among
  them the same way, and a counterexample goes back to the model. What is filled is always
  proved, never just plausible.
- **Equivalence proofs, further.** `ayu diff` (§7) already proves that a pure function's
  refactoring changes nothing, or gives an input that shows a difference. Next:
  - loops, by relating the two versions' loops to each other (relational invariants
    found by the solver), not only by their own invariants;
  - functions with capabilities, as "the same capability calls with the same arguments, in
    the same order, give the same result", and in replay when that cannot be proved;
  - a pull request check that comments "behavior unchanged (proved)" on each function a
    change only restructures, so a reviewer of a large rewrite, often by an AI, reads only
    what really changed.
- **Where a value came from, for data.** `ayu why` (§12.8) answers for one value; next,
  for an aggregate: which elements of which inputs a sum, a count or a filtered list was
  made from, read back from a recording on demand, never recorded for every value.
- **Further, measured first:**
  - task-local heaps beyond the thread-local counts of §9 (a value that never leaves its
    task, freed with the task), once atomic count updates are counted on real programs;
  - checking the compiler's own transformations (translation validation) with the
    machinery of `ayu diff`, starting with pure code;
  - choosing among equivalent rewrites (equality saturation) with Perceus reuse in the
    cost;
  - what code needs of where it runs (SIMD, memory), checked against a host before it is
    loaded, with plugins.

**Decided against, and why**

- Reading `Forwarded` (RFC 7239) for a request's client (`req.client_ip`, §13.6): what
  the load balancers in use document (AWS's, Google Cloud's, Cloudflare, CloudFront) is
  that they write X-Forwarded-For; none says it writes `Forwarded` or removes one a
  client sent. A header a proxy passes on as it came is the client's to write, so a
  client behind one of them could name itself any address (`Forwarded: for=10.0.0.1`)
  and pass a list of who may come in. Reading both and preferring one (Rack, Spring)
  is that hole. If a header is ever to be chosen, it is one the proxy overwrites
  (`CF-Connecting-IP`), read alone, with no other to fall back to.

- Patching single functions of a running program (Erlang's hot code loading): a patch
  of one function cannot be checked against the rest of the program it lands in, so what
  `--verify`, `ayu diff` and a recording know of the program would no longer hold for
  what runs. The whole program is swapped instead, checked as a whole before it takes a
  request (§12.9, "Swapping the program of a running server").

- A program that knows whether it is a debug or a release run (`is_debug()`,
  conditional compilation, `cfg!(debug_assertions)`): a program that computes something
  else in one of them is two programs, and what was proved, tested or recorded of one
  would not hold for the other. The mode changes only what the runtime writes (§12.12).
- A capability for a page that calls its own server (a `Fetch` beside `Dom`): the call
  is a command, a value that pure code returns (§10.4), so the capability would sit on
  `main` alone, say only that something is called, and constrain no dependency. What
  bounds a page is that a command is made only from an `Endpoint` on its own server,
  and `ayu caps` lists the endpoints a page calls (§10.6).
- Splitting `Net` by direction in types (`Listen` and `Connect`, or `NetIn` and
  `NetOut`): listening happens in `main` or the one function that starts a server, so
  nearly every `with Net` below it would be the outgoing one, and every signature in std,
  the examples and the tour would change for little the reader does not already see.
  The direction is in the module's imports, shown by `ayu caps`, and the peers in
  `ayu.toml` (§12.5). Splitting later remains possible, with
  `ayu fix` rewriting `Net`.
- `ayu run --allow Net` sandboxing (as in Deno), for code built from source: what such
  code may do is already in its types, in `ayu caps`, in the dependencies' capability
  budgets and in the module's imports, all known before it runs, so a flag at run time
  would only repeat them. Grants at run time are for what is not built from source with
  the program: the modules a program loads while it runs (§10.7), held to the grant of
  their slot.
- `std/money`, an amount with its currency: what the language must give money is exact
  numbers and the ways to round, which `Decimal` and `Rounding` are (§4). The rest is
  not one thing for every program: the currencies and their digits (ISO 4217) change
  and would wait for a release of Ayu, and how to round, split a sum or convert one
  currency to another is a business's own rule. No other language has one in its
  standard library either (Java's JSR 354 was left out of the JDK); a package does it.
- Back-references in `std/regex` (`\1`): they make matching NP-hard, so an engine that
  reads them goes back and tries again, which can take years on a short text someone
  chose (ReDoS). Without them every match takes time linear in the text (§13.6).
- Closing a `Conn` when its count reaches zero: when it closes would be hard to see;
  `close()` is explicit.
- `substring` and `subbytes` stopping on an index out of range: they clamp to the string
  or the bytes, as JavaScript's `slice` does, so they never fail. The checked form is a
  `Slice` (§4), whose `slice(from, to)` has a `requires` that `--verify` proves.
- Refinement types in braces (`Int{n >= 0}`): braces read as a block or a struct; `where`
  and named types instead.
- Session types: too much type machinery for a simple language; linear types and
  typestate cover the uses, as libraries. Choreographies (under "Research") are not
  session types by another name: the protocol is one ordinary function, and the
  compiler projects it onto each service, so no type ever describes a protocol and
  nothing has to be checked against one.
- New syntax for intent first (`spec` / `impl`): holes, contracts and `ayu fill` already
  do it.
- `complexity` contracts and `change` blocks in the source: see above.
- A compiler that proves a function's cost (the `cost O(...)` and `alloc O(...)` clauses
  once planned in §9.1): what it can bound is narrower than what a program does, and one
  that it cannot bound needs a second, measured form of the same promise. The measured
  `cost` clause (§7.1) is the one way to say it.
- A general `attempt` with rollback: values are immutable, so pure state already rolls
  back. Incremental computation as a language feature, row polymorphism (derived
  structs, §4, give the narrower types it would be used for, by name), and proving
  progress or liveness (finite exploration cannot show properties of infinite runs):
  not now.
- Images and manifests from the compiler (`ayu build --image`, Kubernetes manifests
  derived from capabilities): more than a language should own; existing tools build
  images, and `ayu caps` gives what a manifest needs.
- Version-indexed types (`User@1`, functions generic over versions): a type already
  belongs to its package, and two major versions are two modules (§13.2), so `v1.User`
  and `User` are already apart; a migration is an ordinary function. `ayu compat`
  (above) checks what such types would be for.
- Lenses and other bidirectional transformations: derived structs (§4) give the narrowing
  direction, and the other one is a struct literal, written out (the `{ ..x }` spread is
  not planned either: `derives With` writes `x.with_field(v)`, which names what changes).
- Steering a model's tokens with the type checker: models run elsewhere, so Ayu checks
  their answers instead (holes, `ayu fill`, `ayu mcp`), and synthesis (above) fills small
  holes without one.
- Accuracy types for floating point and automatic differentiation: far from what Ayu is
  for (services and their data).
- Bitwise operators (`&`, `|`, `^`, `<<`, `>>`): bit operations on `Int` are methods
  (`bit_and`, `shift_left`, ..., §4), keeping the operator set small and `|` for patterns
  and `|>`.
- Waiting, not planned now: algebraic effects and custom effects with handlers (§6.1;
  capabilities and replay cover tests), retries in general (only those of idempotent
  service calls are planned, under "Cloud native"), compile-time evaluation (`comptime`),
  which would bring back what §2 leaves out with user-defined macros, full
  resource-bound analysis (too large), and a cache per package (a whole build of 80,000
  lines takes under 0.4 s).
