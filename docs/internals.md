# How the compiler works

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
          tokens    AST       typed IR   wasm-encoder
```

- `src/lexer.rs` — hand-written lexer with line/column positions; `selfhost/lexer` is the same lexer written in Ayu, the first step to self-hosting (`ayu run selfhost/lexer -- file.ayu` prints the tokens, and `tests/selfhost.rs` checks that both agree)
- `src/parser.rs` — recursive descent parser with precedence climbing for binary operators; `selfhost/parser` is the parser written in Ayu (`ayu run selfhost/parser -- file.ayu` prints the syntax tree)
- `src/typeck.rs` — type checking and name resolution into a typed IR with resolved local indices; `selfhost/typeck` is its rewrite in Ayu, begun with the steps before function bodies: loading the packages a program imports, adding the prelude, and collecting the declarations
- `src/pii_mark.rs` — `data-pii` on the elements of markup that show a `PII`: the checked program says which they are, they get the attribute in the syntax tree, and the program is checked again (only if there are any)
- `src/codegen.rs` — Wasm emission via [`wasm-encoder`](https://crates.io/crates/wasm-encoder)
- `src/prune.rs` — after codegen, the functions nothing reaches (from an export, the start function, the table or a call) are left out, and the rest renumbered: most are the bodies of `unreachable` that keep the place of a function the program never calls. A page built without `--debug` also has one function in place of those that are the same, after `page_code_shortened` (`src/coalesce.rs`) has worked out what its constants make known
- `src/coalesce.rs` — then, the locals of each function that are never live at once become one, so that a module compresses smaller (a page's, about a sixth), after the tests before drops of locals that hold zero there for certain are left out, and with them code that cannot run, writes nothing reads, and instructions that a shorter sequence does the work of; `src/web.rs` ships the page runtime `web/ayu.js` without its comments and indentation
- `src/effects.rs` — capability sets; `src/caps.rs` — the `ayu caps` report
- `src/endpoints.rs` — the `ayu endpoints` list: typed endpoints and the shape of their types, as JSON
- `src/holes.rs` — typed hole reports for `ayu check`; `src/json.rs` — JSON output helpers
- `src/prelude/` — the part of the standard library written in Ayu, one file per topic, read as one text (`List`, `Map`, methods of built-in types, the standard traits)
- `src/runtime/` — runs modules with [Wasmtime](https://wasmtime.dev) for `run` and `test`: greent's patched Wasmtime, and greent itself for the tasks of `ayu run` (`greent.rs`)
- `src/exe.rs` — executables (`ayu build --exe`): the payload format, what a runner says about itself, and running the program an executable carries; `src/runner.rs` — `ayu-runner`, that and nothing else
- `src/trace.rs` — spans from trace points, the profile, and Chrome trace / OTLP output
