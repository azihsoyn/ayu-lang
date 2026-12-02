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
// examples/fib.ayu
pub fn fib(n: int) -> int {
    if n < 2 {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

pub fn main() {
    let i = 0;
    while i <= 10 {
        print(fib(i));
        i = i + 1;
    }
}
```

```sh
cargo run -- run examples/fib.ayu           # runs `main`, prints 0 1 1 2 3 ... 55
cargo run -- run examples/fib.ayu fib 30    # => 832040
cargo run -- build examples/fib.ayu -o fib.wasm
```

The output is a plain Wasm module, so it runs anywhere. For example, in Node.js:

```js
const bytes = require("fs").readFileSync("fib.wasm");
const { instance } = await WebAssembly.instantiate(bytes, {
  env: { print: (v) => console.log(v) },
});
instance.exports.fib(20n); // 6765n (int is i64, which maps to BigInt in JS)
```

## Language (current state)

| Feature | Syntax |
| --- | --- |
| Types | `int` (64-bit signed), `bool`, `()` |
| Functions | `fn name(a: int, b: bool) -> int { ... }`, return type defaults to `()` |
| Exports | `pub fn` functions are exported from the Wasm module |
| Variables | `let x = 1;`, `let x: int = 1;`, `x = x + 1;`, block scoping and shadowing |
| Control flow | `if` / `else if` / `else`, `while`, `return` |
| Operators | `+ - * / %`, `== != < <= > >=`, `&& \|\| !` (short-circuit), unary `-` |
| Builtins | `print(int)`, imported from the host as `env.print` (only when used) |
| Comments | `// ...` |

Functions with a non-`()` return type must return on every path; the compiler rejects ones that might not.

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
reference-counted shared memory, SMT-checked contracts, and C/Rust interop. The code in `src/` is the
first vertical slice and will be reworked toward it.
