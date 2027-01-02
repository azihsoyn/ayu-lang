# How the compiler works

```text
source ─▶ lexer ─▶ parser ─▶ typeck ─▶ codegen ─▶ .wasm
          tokens    AST       typed IR   wasm-encoder
```

- `src/lexer.rs` — hand-written lexer with line/column positions; `selfhost/lexer` is the same lexer written in Ayu, the first step to self-hosting (`ayu run selfhost/lexer -- file.ayu` prints the tokens, and `tests/selfhost.rs` checks that both agree)
- `src/parser.rs` — recursive descent parser with precedence climbing for binary operators; `selfhost/parser` is the parser written in Ayu (`ayu run selfhost/parser -- file.ayu` prints the syntax tree)
- `src/typeck.rs` — type checking and name resolution into a typed IR with resolved local indices; `selfhost/typeck` is its rewrite in Ayu, up to the whole program with each function at the types it is called with, and the same errors
- `src/pii_mark.rs` — `data-pii` on the elements of markup that show a `PII`: the checked program says which they are, they get the attribute in the syntax tree, and the program is checked again (only if there are any)
- `src/small_structs.rs` — run before the Perceus pass where `ayu build` and `ayu run` compile: a struct of one or two fields kept as its fields (small functions written in place of their calls, parameters passed as fields, variables split); not written in Ayu yet
- `src/perceus.rs` — reference counting: what is borrowed, where a variable's last use moves its value, and memory reused in place; `selfhost/perceus` is the same in Ayu
- `src/region.rs` — regions the compiler chooses: a statement that makes a tree (a call returning a recursive type, such as `json.parse(text)`), reads it and lets it go runs in a region, whose memory is given back at once at its end instead of object by object. Nothing a program can see changes: only where nothing made in it is used after it, and nothing made before it is let go of or kept in it, and not in programs with a `Secret` (which is wiped as each object is freed). In a program with threads a region is its thread's: the thread's cache of freed objects is kept aside, what the region takes from the memory all threads share (its chunks and large objects) is listed and goes back at its end, and a region spawns no task and uses no channel (a page with tasks has none: its tasks share one cache). A loop inside a region gets one of its own, so the trees it makes go back each round. A site whose last region made little goes without one for a while. `AYU_NO_REGIONS=1` leaves them out, `AYU_REGION_POISON=1` fills what a region gives back with 0xEE (`tests/regions.rs`), and `AYU_REGION_DEBUG=1` says where they go and why not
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
