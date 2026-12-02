# wasm-lang specification (draft)

Status: **draft v0.1**. The language name and surface syntax are provisional.
Sections marked *(later)* are planned but not part of the first implementation milestones.

## 1. Goals

1. **Compiles to WebAssembly with real multithreading.** Output is a standard
   [wasi-threads](https://github.com/WebAssembly/wasi-threads) module, so it runs 1:1 on any
   wasi-threads host and M:N on a host that schedules guest threads as fibers (e.g. greent).
2. **Go-like simple concurrency.** `spawn`, channels and `select`, without `async`/`await` or
   function coloring.
3. **Expressive types.** Algebraic data types, generics, traits, exhaustive pattern matching.
   Everything is an expression.
4. **Functional feel.** Immutable values by default, first-class functions, pipelines.
5. **Verification.** Contracts (`requires` / `ensures` / `invariant` / `decreases`) checked
   statically by an SMT solver. Lean-style theorems and tactics later.
6. **Expressiveness over raw speed.** Performance is delegated to the runtime and host.
7. **AI-native.** Easy for both humans and language models to read, write and repair (see §2).
8. **Interop.** Call into and be called from C, Rust and other Wasm code (see §10).

## 2. Design principles ("AI-native")

- **One obvious way.** No implicit conversions, no user-defined macros, and only a small,
  fixed set of operators that can be overloaded through traits.
- **Signatures are documentation.** Top-level items need full type annotations. Inference
  is local only, inside function bodies.
- **Small, regular grammar.** It can be parsed by recursive descent with a single token of
  lookahead in nearly every case. Generics use `[T]`, not `<T>`, so `a < b` is never ambiguous.
- **One canonical formatter.** `wasm-lang fmt` has no options.
- **Machine-readable diagnostics.** `--json` emits errors with spans, an error code and
  suggested fixes.
- **Single-file spec.** This document is meant to fit in a model's context window.

## 3. Lexical structure

- Comments: `// line` and `/// doc comment`.
- Statements end at a newline. The rule follows Go: a newline ends a statement when the
  line's last token could end an expression. `;` is allowed but `fmt` removes it.
- Identifiers: `snake_case` for values and functions, `UpperCamel` for types, traits and
  constructors. The compiler enforces this, so a name always shows its namespace.
- Literals:
  - integers: `42`, `1_000`, `0xff`, `0b1010`
  - floats: `3.14`, `1e9`
  - characters: `'a'`
  - strings: `"text \(expr)"`, with interpolation
  - unit: `()`

## 4. Types

| Type | Meaning | Wasm representation |
| --- | --- | --- |
| `Int` | 64-bit signed integer; overflow traps | `i64` |
| `Float` | IEEE 754 double | `f64` |
| `Bool` | `true` / `false` | `i32` |
| `Char` | Unicode scalar value | `i32` |
| `String` | Immutable UTF-8 text | pointer to an RC heap object |
| `Unit` / `()` | No information | (no value) |
| `(A, B, ...)` | Tuple | RC heap object (small tuples may be unboxed later) |
| `Array[T]` | Persistent array; updated in place when uniquely owned | RC heap object |
| `List[T]`, `Map[K, V]`, `Option[T]`, `Result[T, E]` | Standard library | RC heap object |
| `fn(A, B) -> R` | Function value (closure) | RC heap object (table index + environment) |
| `Chan[T]`, `Mutex[T]`, `Atomic[T]`, `Task[T]` | Concurrency primitives (§8) | RC heap object in shared memory |

User-defined types:

```
struct Point { x: Float, y: Float }

enum Shape {
  Circle(radius: Float)
  Rect(w: Float, h: Float)
}

enum Option[T] { None, Some(T) }

type Celsius = Float              // alias, no new type
newtype UserId = Int              // distinct type, zero cost
```

Generics are written `[T]`. A bound is written `[T: Show + Eq]`. Traits:

```
trait Show {
  fn show(self) -> String
}

impl Show for Point {
  fn show(self) -> String = "(\(self.x), \(self.y))"
}
```

Methods go in inherent `impl Point { ... }` blocks and are called as `p.norm()`.

*(later)* Refinement types (`{ x: Int | x > 0 }`) built on the contract machinery.

## 5. Expressions

Everything is an expression. A block `{ ... }` evaluates to its last expression.

```
let x = 1                         // immutable binding
var count = 0                     // mutable local (cannot be captured by `spawn`, see §8.3)
count += 1

let kind = if n < 0 { "neg" } else if n == 0 { "zero" } else { "pos" }

let area = match shape {
  Circle(r) => 3.14159 * r * r
  Rect(w, h) if w == h => w * w
  Rect(w, h) => w * h
}

let evens = xs |> filter(fn(x) { x % 2 == 0 }) |> map(fn(x) { x * x })

for item in items { print(item) }
while cond { ... }
loop { ... break value ... }      // `loop` evaluates to the value given to `break`
```

- `match` must be exhaustive. Patterns: literals, `_`, bindings, constructors, tuples,
  struct fields `Point { x, y: 0.0 }`, alternatives `A | B`, ranges `1..=9`, and guards
  `if cond`.
- `if` without `else` has type `()`.
- `x |> f(a)` means `f(x, a)`.
- Lambdas use `fn(params) { body }`. Their parameter types are inferred.
- Errors use `Result[T, E]` and `?`. `?` on an `Option` is allowed inside functions that
  return an `Option`.
- `panic("msg")` aborts the whole program. There is no exception handling.

## 6. Functions and effects

```
fn name[T: Bound](a: A, b: B) -> R {
  body
}

fn short(x: Int) -> Int = x * 2   // expression-bodied form
```

There are two kinds of function:

- **`fn`** may perform effects: I/O, `spawn`, channel operations, mutation of `Mutex` or
  `Atomic`, `panic`, and non-terminating loops.
- **`pure fn`** is checked to be free of effects and to terminate. Recursion must be
  structural, or come with a `decreases` clause. Only `pure fn` can be used inside
  contracts and theorems.

`pub` makes an item visible outside its module. A `pub` function in the root module is also
exported from the Wasm module (§9).

## 7. Contracts and proofs

```
pure fn div(a: Int, b: Int) -> Int
  requires b != 0
= a / b

fn binary_search(xs: Array[Int], target: Int) -> Option[Int]
  requires is_sorted(xs)
  ensures match result { Some(i) => xs[i] == target, None => !contains(xs, target) }
{
  var lo = 0
  var hi = xs.len()
  while lo < hi
    invariant 0 <= lo && lo <= hi && hi <= xs.len()
    decreases hi - lo
  { ... }
}
```

- `requires`, `ensures`, `invariant` and `decreases` take `Bool` expressions built only from
  `pure fn` calls. Inside `ensures`, `result` names the return value.
- The compiler turns each contract into verification conditions and discharges them with
  an SMT solver (Z3 or cvc5). It checks each one locally, assuming the contracts of the
  functions it calls.
- `wasm-lang check --verify` runs the verifier. A plain build skips it. Contracts are erased
  from the generated Wasm. *(later)* `--runtime-checks` keeps them as assertions instead.
- *(later)* Lean-style theorems:

  ```
  theorem rev_rev[T](xs: List[T]) : xs.rev().rev() == xs := by induction xs <;> simp
  ```

## 8. Concurrency

### 8.1 Primitives

```
let t: Task[Int] = spawn compute(42)  // starts a new guest thread
let v = t.join()                      // blocks until it finishes

let (tx, rx) = chan[Int](capacity: 16)
spawn { for i in 0..10 { tx.send(i) }; tx.close() }
for v in rx { print(v) }              // iterating ends when the channel is closed

select {
  v = rx1.recv() => handle(v)
  rx2.closed() => break
  timeout(100.ms) => retry()
}
```

### 8.2 Structured concurrency

```
let total = scope {
  let a = spawn sum(left)
  let b = spawn sum(right)
  a.join() + b.join()
}
```

A `scope` block does not return until every task spawned inside it has finished, so tasks
started there cannot outlive the block. A `spawn` outside any `scope` creates a detached
task.

### 8.3 Sharing rules (no data races by construction)

- Values are immutable, so they can always be shared between threads.
- A `var` cannot be captured by a closure passed to `spawn`. The compiler rejects such code.
- The only shared mutable state is `Mutex[T]` and `Atomic[T]`, plus communication through
  `Chan[T]`.

### 8.4 Execution model

- `spawn` becomes a call to `wasi.thread-spawn`. Each guest thread is a separate Wasm
  instance sharing one linear memory.
- `Chan`, `Mutex`, `Task.join` and `scope` are implemented in the guest standard library
  with atomics and `memory.atomic.wait32` / `memory.atomic.notify`.
- Blocking WASI calls are written as ordinary synchronous calls.
- **The language runtime contains no scheduler.** On a plain wasi-threads host every task
  is an OS thread. On an M:N host such as greent, tasks are fibers: waiting or blocking I/O
  parks the fiber, not the OS thread.
- Thread creation goes through a single internal interface, so the backend can move to the
  shared-everything-threads `thread.spawn` once it is standardized.

## 9. Memory model and compilation target

- **Linear memory with reference counting.** Wasm GC is not used, because GC references
  cannot be shared between threads today.
  - The compiler inserts reference count increments and decrements, and elides redundant
    pairs in the style of Perceus (Koka).
  - Objects start out thread-local and use non-atomic counts. When an object escapes to
    another thread (through `spawn` capture, `Chan.send`, `Mutex` or `Atomic`), it and
    everything reachable from it are marked shared. From then on its counts are updated
    atomically. Lean 4 uses the same scheme.
  - When a value is uniquely owned (count = 1), functional updates reuse it in place
    (functional but in-place, FBIP).
  - Reference cycles are not collected. Immutable data cannot form a cycle, and cycles made
    through `Mutex` or `Atomic` are the programmer's responsibility. *(later)* A cycle
    detector or weak references.
- **Module layout** (wasi-threads conventions):
  - memory is imported, `shared`, with a declared maximum
  - exports: `_start` for programs or `_initialize` for libraries, plus `wasi_thread_start`
  - each instance keeps its shadow stack pointer and thread-local data in its own globals
- **Allocation** goes through the libc `malloc` (see §10.2), so the language, C and Rust all
  share one thread-safe allocator.

## 10. Interop

### 10.1 Imports and exports (stage 1)

```
extern "env" fn host_log(level: Int, msg: String)    // becomes a Wasm import
extern "greent" fn now_ns() -> Int

@export("add")
pub fn add(a: Int, b: Int) -> Int = a + b
```

Only *ABI-safe* types may cross the boundary:

- `Int`, `Float`, `Bool` and `Char` are passed as Wasm scalars.
- `String` and `Array[Byte]` are passed as a `(ptr: i32, len: i32)` pair. A borrowed view
  is valid only for the duration of the call.
- `Ptr[T]` is a raw pointer into the shared memory. It is only usable inside `unsafe { }`.

This stage works with any host (greent's Rust code, wasmtime, a browser) and with any other
Wasm module that is linked at instantiation time.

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
- `wasm-lang bindgen` *(later)* generates a C header and a Rust `extern "C"` block from a
  module's exports.

### 10.3 Go

- Go's own `wasip1` port has its own scheduler and GC and does not support threads, so it
  cannot be linked into the same module. Go code can be used as a separate module (§10.1),
  or through the host.
- TinyGo can produce objects that link more easily. Whether that works is *to be evaluated*.

### 10.4 Component model *(later)*

Generating WIT bindings is a natural fit for AI-friendly interop, but components do not
support threads yet. This is revisited once shared-everything-threads lands in the
component model.

## 11. Tooling

| Command | Purpose |
| --- | --- |
| `wasm-lang build` | Compile to `.wasm` (`--obj` emits a relocatable object, stage 2) |
| `wasm-lang run` | Build and run with the bundled runner |
| `wasm-lang check [--verify] [--json]` | Type check, and optionally run the contract verifier |
| `wasm-lang fmt` | Canonical formatter |
| `wasm-lang test` | Run `test "name" { ... }` blocks |

## 12. Roadmap

1. **Core language.**
   - expression-based syntax with newline-terminated statements
   - `struct`, `enum`, generics (monomorphized) and exhaustive `match`
   - closures
   - `Int`, `Float`, `Bool`, `Char` and `String`
   - all of this on linear memory with reference counting (single thread)
2. **Threads.**
   - shared memory and the wasi-threads module layout
   - `spawn`, `Task`, `scope`, `Chan`, `select`, `Mutex` and `Atomic`
   - the escape analysis that marks objects as shared
   - test under wasmtime with wasi-threads and under greent
3. **Interop stage 1.** `extern` / `@export` and the ABI-safe types.
4. **Traits.** Traits, `impl`, and the standard library (`List`, `Map`, `Option`, `Result`,
   iterators).
5. **Contracts.** `pure fn`, `requires` / `ensures` / `invariant` / `decreases`, and an SMT
   backend.
6. **Interop stage 2.** Relocatable objects, linking with `wasm-ld`, and `bindgen`.
7. **Proofs.** Theorems and tactics *(later)*.

## 13. Open questions

- Integer overflow: trap (current choice) or wrap?
- Should `Int` be arbitrary precision, like Lean's `Nat` and `Int`, for easier proofs, with
  a separate `I64`?
- Generics: monomorphization (current choice) or uniform representation?
- Trait coherence and orphan rules.
- How SMT counterexamples are reported in `--json` diagnostics.
