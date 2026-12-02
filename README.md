# Ayu

A functional, verification-oriented programming language that compiles to WebAssembly, with
Go-style concurrency on Wasm threads.

**About the name.** *Ayu* (鮎) is the sweetfish, a favorite of Japanese river anglers. Its
kanji combines 魚 ("fish") and 占 ("divination"). Legend says Empress Jingū cast a line and
read the outcome of a coming campaign from whether an ayu took the hook. Ayu aims to do the
same for programs: tell you how they will behave before you run them, by proving contracts,
checking capabilities and exploring thread interleavings. Ayu are also fiercely territorial,
like code that may only touch what its declared capabilities allow.

The compiler is written in Rust and emits Wasm binaries directly (no LLVM, no WAT step).
The syntax is provisional.

## Example

```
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
cargo run -- caps examples/generics.ayu     # what each function may touch
cargo run -- build examples/fib.ayu -o fib.wasm
```

Every function declares the capabilities it needs, and `ayu caps` shows them along with the
host imports of the compiled module:

```
$ cargo run -q -- caps examples/generics.ayu
main             with Stdio  (exported)
length[Int]      pure
length[Bool]     pure
...

imports:
  ayu:stdio.print  (Stdio)
```

The output is a plain Wasm module, so it runs anywhere. For example, in Node.js:

```js
const bytes = require("fs").readFileSync("fib.wasm");
const { instance } = await WebAssembly.instantiate(bytes, {
  "ayu:stdio": { print: (v) => console.log(v) },
});
instance.exports.fib(20n); // 6765n (Int is i64, which maps to BigInt in JS)
```

## Language (current state)

| Feature | Syntax |
| --- | --- |
| Types | `Int` (64-bit signed), `Bool`, `()`, user-defined `struct` and `enum` |
| Generics | `enum Option[T] { None, Some(T) }`, `fn map_or[T](o: Option[T], d: T) -> T`. Type arguments are inferred inside function bodies, and generics are monomorphized |
| Functions | `fn name(a: Int, b: Bool) -> Int { ... }` or `fn name(a: Int) -> Int = expr`. The return type defaults to `()` |
| Exports | `pub fn` functions are exported from the Wasm module |
| Statements | One per line. `;` is optional. `else` must follow `}` on the same line |
| Bindings | `let x = 1` (immutable), `var n = 0` (mutable), `n = n + 1`, block scoping and shadowing |
| Expressions | Everything is an expression: blocks evaluate to their last expression, plus `if` / `else`, `match`, `while` and `return` |
| Structs | `struct Point { x: Int, y: Int }`, `Point { x: 1, y }`, `p.x` |
| Enums | `enum List { Nil, Cons(Int, List) }`, `Cons(1, Nil)` |
| Patterns | `_`, bindings, integer and boolean literals, nested constructors, guards (`if cond`). Matches must be exhaustive |
| Operators | `+ - * / %`, `== != < <= > >=`, `&& \|\| !` (short-circuit), unary `-` |
| Capabilities | `fn main() with Stdio { ... }`. A function may only call functions whose capabilities it declares. One without `with` is pure |
| Builtins | `print(Int)` (needs `Stdio`), imported from the host as `ayu:stdio.print` only when used |
| Comments | `// ...` |

Current limitations:

- Heap objects are bump-allocated and never freed. Reference counting is next.
- The exhaustiveness check is conservative. A variant counts as covered only by an arm whose
  field patterns are all wildcards or bindings, so nested refutable patterns need a fallback arm.
- There are no closures, strings or floats yet. `==` works only on `Int` and `Bool`.
- `pub` (exported) functions cannot be generic.

## How it works

```
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
          tokens    AST       typed IR   wasm-encoder
```

- `src/lexer.rs` — hand-written lexer with line/column positions
- `src/parser.rs` — recursive descent parser with precedence climbing for binary operators
- `src/typeck.rs` — type checking and name resolution into a typed IR with resolved local indices
- `src/codegen.rs` — Wasm emission via [`wasm-encoder`](https://crates.io/crates/wasm-encoder)
- `src/runtime.rs` — runs modules with [`wasmi`](https://crates.io/crates/wasmi) for the `run` command and tests

## Development

```sh
cargo test
```

## Design

The target design lives in [SPEC.md](SPEC.md): an expression-based, functional language with ADTs and
pattern matching, Go-style `spawn`/channels compiled to wasi-threads (M:N scheduling is left to the host),
reference-counted shared memory, SMT-checked contracts, and C/Rust interop. The code in `src/` implements the
first part of roadmap step 1 and grows toward it.
