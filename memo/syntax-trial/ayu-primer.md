# Ayu in one page

Ayu is a statically typed language that compiles to WebAssembly. What you need here:

```ayu
struct Item { id: Int, text: String, done: Bool }

enum Status {
  Idle
  Saving
  Failed(String)
}

fn count_done(items: Array[Item]) -> Int = items.filter(fn(t) { t.done }).len()

fn label(s: Status) -> String = match s {
  Idle => "Ready"
  Saving => "Saving..."
  Failed(why) => "Failed: ${why}"
}

fn greeting(name: Option[String]) -> String {
  let who = match name {
    Some(n) => n
    None => "stranger"
  }
  if who == "" { "Hello!" } else { "Hello, ${who}!" }
}
```

- A function is `fn name(param: Type) -> Result = expression`, or with a `{ block }` whose
  last expression is the result. `let` binds a name.
- Types are written with square brackets: `Array[Item]`, `Option[String]`, `Html[Msg]`.
- `if` and `match` are expressions and give a value. There is no `c ? a : b`.
- `match` must cover every case. Arms are `Pattern => expression`, one per line.
- A closure is `fn(x) { ... }`. There is no `x => ...` arrow syntax.
- Strings interpolate with `${...}`: `"Hello, ${who}!"`.
- `Option[T]` is `Some(value)` or `None`. Arrays: `[a, b]`, `.len()`, `.map(fn(x) {...})`,
  `.filter(fn(x) {...})`, `.get(i)` gives an `Option`, `.is_empty()`.
- `&&`, `||`, `!` work on `Bool` only.
- Names: `snake_case` for values and functions, `UpperCamel` for types and constructors.
- An enum's constructors are used by name: `Saving`, `Failed("network")`. A constructor
  that takes one value can be passed as a function: `Typed` is `fn(s) { Typed(s) }`.

Web pages are written as markup inside Ayu code. A markup expression has type `Html[M]`,
where `M` is the message type its events send. A page with no events is `Html[Never]`.
How markup is written is explained in the syntax guide you were given.
