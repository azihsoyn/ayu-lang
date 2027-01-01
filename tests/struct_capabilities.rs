//! A struct's capability variable (SPEC §5): `struct Routes[e]` holds
//! functions that need `e`, and its methods need what they call.
mod common;

use common::{compile_err, printed};

const ROUTES: &str = r#"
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
  print(p * 100)
  p + 2
}
"#;

fn with_routes(rest: &str) -> String {
    format!("{ROUTES}\n{rest}")
}

#[test]
fn a_router_needs_what_its_handlers_need() {
    let src = with_routes(
        r#"
pub fn main() with Stdio {
  // Neither handler fixes the router's capabilities: both are added.
  let app = routes().get(1, health).get(2, loud)
  print(app.serve(1))
  print(app.serve(2))
  print(app.serve(3))
}
"#,
    );
    assert_eq!(printed(&src), vec![2, 200, 4, 404]);
}

#[test]
fn a_router_of_pure_handlers_is_pure() {
    let src = with_routes(
        r#"
fn quiet(r: Routes) -> Int = r.serve(1)

pub fn main() with Stdio {
  print(quiet(routes().get(1, health)))
}
"#,
    );
    assert_eq!(printed(&src), vec![2]);
}

#[test]
fn a_handler_that_needs_less_goes_in_a_wider_router() {
    let src = with_routes(
        r#"
pub fn main() with Stdio, Net {
  let app: Routes[Stdio, Net] = routes()
  print(app.get(1, health).get(2, loud).serve(1))
  let built = Routes { handlers: [(1, loud)] }
  print(built.serve(1))
}
"#,
    );
    assert_eq!(printed(&src), vec![2, 100, 3]);
}

#[test]
fn calling_the_handlers_needs_their_capabilities() {
    let err = compile_err(&with_routes(
        "fn quiet() -> Int = routes().get(2, loud).serve(2)",
    ));
    assert!(
        err.contains("calling 'serve' needs the capability Stdio, which 'quiet' does not declare"),
        "{err}"
    );
}

#[test]
fn a_written_type_bounds_the_handlers() {
    let err = compile_err(&with_routes(
        "pub fn main() with Stdio { let app: Routes[Net] = routes().get(2, loud); print(1) }",
    ));
    assert!(
        err.contains("needs the capability Stdio, which the type it is given allows only Net"),
        "{err}"
    );
    let err = compile_err(&with_routes(
        "fn quiet(r: Routes) -> Int = r.serve(1)\npub fn main() with Stdio { print(quiet(routes().get(2, loud))) }",
    ));
    assert!(
        err.contains("needs the capability Stdio, which the type it is given allows no capability"),
        "{err}"
    );
}

const TIMED: &str = "fn timed[e](r: Routes[Clock, e]) -> Routes[Clock, e] = r.get(9, fn(p: Int) -> Int with Clock, e { let _ = Instant.now()\n p })\n";

#[test]
fn a_function_that_adds_a_capability_takes_a_router_nothing_has_fixed() {
    // `e` is what the handlers need beside `Clock`, whether they need it too.
    let src = with_routes(&format!(
        "{TIMED}pub fn main() with Stdio, Clock {{\n  let app = timed(routes().get(1, health).get(2, loud))\n  print(app.serve(1) + app.serve(9))\n  print(app.serve(2))\n  print(timed(app).serve(9))\n  print(timed(routes()).serve(9))\n}}"
    ));
    assert_eq!(printed(&src), vec![11, 200, 4, 9, 9]);
}

#[test]
fn what_it_adds_and_what_the_handlers_need_are_both_needed() {
    for (with, missing) in [("Stdio", "Clock"), ("Clock", "Stdio")] {
        let err = compile_err(&with_routes(&format!(
            "{TIMED}fn quiet() -> Int with {with} = timed(routes().get(2, loud)).serve(2)"
        )));
        assert!(
            err.contains(&format!("calling 'serve' needs the capability {missing}")),
            "{err}"
        );
    }
    // A type written down is what it says.
    let err = compile_err(&with_routes(&format!(
        "{TIMED}fn given(r: Routes[Stdio]) -> Int with Stdio, Clock = timed(r).serve(2)"
    )));
    assert!(
        err.contains("expected Routes[Stdio, Clock], found Routes[Stdio]"),
        "{err}"
    );
}

#[test]
fn a_router_used_is_fixed() {
    // `serve` fixes `a` to what it has then, so a handler that needs more
    // goes in a router of its own type only.
    let err = compile_err(&with_routes(
        "pub fn main() with Stdio { let a = routes().get(1, health); print(a.serve(1)); print(a.get(2, loud).serve(2)) }",
    ));
    assert!(
        err.contains("type mismatch: expected Routes[Stdio], found Routes"),
        "{err}"
    );
}

#[test]
fn the_declaration_is_checked() {
    for (src, want) in [
        (
            "struct A[e, f] { x: Int }",
            "a struct takes one capability variable, for now",
        ),
        (
            "struct A[T: Show] { x: T }",
            "a struct's type parameters take no traits",
        ),
        (
            "struct B { x: Int }\nstruct A[e] = B omit(x)",
            "a derived struct takes no capability variable",
        ),
        (
            "struct A[e] { x: Int }\nfn f(a: A[Int]) = 1",
            "unknown capability 'Int'",
        ),
        (
            "struct A[e] { x: Int }\nfn f(a: A[Nope]) = 1",
            "unknown capability 'Nope'",
        ),
        (
            "struct A[e] { x: Int }\nfn f(a: A[Array[Int]]) = 1",
            "'A' takes 0 type argument(s), then capabilities",
        ),
    ] {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}: {err}");
    }
}

/// A call whose type parameter stands for a type with the caller's own
/// capability variable: that variable has the same number as the callee's, and
/// is not it. `CALLER` is before each; both compilers check them (and
/// `bodies_agree_on_edge_cases` in tests/selfhost.rs).
const CALLER: &str = r#"
struct N[S, e] { key: Int, does: fn(S) -> S with e }
fn save(n: Int) -> Int with Fs = n
fn plain(n: Int) -> Int = n
fn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)
fn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)
  x }
fn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)
  if f(2) == 2 { a } else { b } }
struct Box[T, q] { it: T, f: fn(Int) -> Int with q }
"#;

#[test]
fn the_callers_capability_variable_is_not_the_callees() {
    for src in [
        "fn each[S, e](xs: Array[Int], row: fn(Int) -> N[S, e]) -> Array[N[S, e]] = xs.map(fn(t: Int) -> N[S, e] { row(t) })",
        "fn f[e](n: N[Int, e]) -> N[Int, e] = pick(n, plain)",
        "fn f[e](n: N[Int, e]) -> N[Int, e] with Fs = pick(n, save)",
        "fn f[e](n: N[Int, e]) -> Box[N[Int, e]] = Box { it: n, f: plain }",
        "fn f[e](n: N[Int, e]) -> Int with e = apply(n, fn(m: N[Int, e]) -> Int { (m.does)(1) })",
        "fn f[e](a: N[Int, e], b: N[Int, e]) -> Array[N[Int, e]] = [same(a, b, plain)].map(fn(m: N[Int, e]) -> N[Int, e] { m })",
    ] {
        let src = format!("{CALLER}{src}");
        ayu::check(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
    }
}

/// The known failure of reading less: a capability that a call needs, or a
/// function that needs more than the type it is given for, goes unseen.
#[test]
fn what_a_call_needs_is_still_seen_beside_the_callers_variable() {
    for (src, want) in [
        (
            "fn f[e](n: N[Int, e]) -> Int with e = apply(n, fn(m: N[Int, e]) -> Int { save(m.key) })",
            "needs the capability Fs",
        ),
        (
            "fn f[e](n: N[Int, e]) -> Int = apply(n, fn(m: N[Int, e]) -> Int { (m.does)(1) })",
            "needs the capability e",
        ),
        (
            "fn f[e](n: N[Int, e]) -> N[Int, e] with e = pick(n, save)",
            "needs the capability Fs",
        ),
        (
            "fn f[e](n: N[Int, e]) -> Box[N[Int, e]] = Box { it: n, f: save }",
            "this needs the capability Fs",
        ),
        (
            "fn f[e](a: fn(Int) -> Int, b: fn(Int) -> Int with e) -> fn(Int) -> Int = same(a, b, plain)",
            "type mismatch: expected",
        ),
        (
            "fn f[e](a: fn(Int) -> Int with e, b: fn(Int) -> Int with Fs) -> fn(Int) -> Int with e = same(a, b, plain)",
            "type mismatch: expected",
        ),
        (
            "fn f[e](a: N[Int, e], b: N[Int, Fs]) -> N[Int, e] = same(a, b, plain)",
            "type mismatch: expected",
        ),
        (
            "fn f[e](a: N[Int, e]) -> N[Int] = pick(a, plain)",
            "type mismatch: expected",
        ),
    ] {
        let err = compile_err(&format!("{CALLER}{src}"));
        assert!(err.contains(want), "{src}: {err}");
    }
}

/// A function's own capability variable is no other set of capabilities: it
/// cannot be left out of a type, or be taken for another, by any way a value
/// goes. (It once could: a function that said it was pure ran one that
/// prints.) `HOLDER` is before each.
const HOLDER: &str = r#"
struct N[S, e] { key: Int, does: fn(S) -> S with e }
fn save(n: Int) -> Int with Fs = n
fn plain(n: Int) -> Int = n
fn apply[T, U, q](x: T, f: fn(T) -> U with q) -> U with q = f(x)
fn pick[T, q](x: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)
  x }
fn same[T, q](a: T, b: T, f: fn(Int) -> Int with q) -> T with q { let _ = f(1)
  if f(2) == 2 { a } else { b } }
struct Box[T, q] { it: T, f: fn(Int) -> Int with q }
impl[S, e] N[S, e] {
  fn me(self) -> N[S, e] = self
  fn run(self, s: S) -> S with e = (self.does)(s)
}
struct Keep { n: N[Int] }
fn id[T](x: T) -> T = x
"#;

#[test]
fn a_functions_own_variable_is_not_hidden() {
    for src in [
        "fn f[S, e](a: N[S, e]) -> N[S] = a",
        "fn f[e](a: N[Int, e]) -> N[Int] = id(a)",
        "fn f[e](a: N[Int, e]) -> N[Int] = a.me()",
        "fn f[e](a: N[Int, e]) -> N[Int, Fs] = a",
        "fn f[e](a: N[Int, Fs]) -> N[Int, e] = a",
        "fn f[d, e](a: N[Int, d]) -> N[Int, e] = a",
        "fn f[e](a: N[Int, e]) -> Keep = Keep { n: a }",
        "fn f[e](a: N[Int, e], b: N[Int]) -> N[Int] { var x = b\n  x = a\n  x }",
        "fn f[e](a: N[Int, e], b: N[Int]) -> N[Int] = if a.key > 0 { b } else { a }",
        "fn f[e](a: N[Int, e], b: N[Int]) -> N[Int] = match a.key { 0 => b, _ => a }",
        "fn f[e](a: N[Int, e], b: N[Int]) -> Array[N[Int]] = [b, a]",
        "fn f[e](a: N[Int, e], b: Array[N[Int]]) -> Array[N[Int]] = b.push(a)",
        "fn f[e](a: N[Int, e]) -> Option[N[Int]] = Some(a)",
        "fn f[e](a: N[Int, e]) -> fn() -> N[Int] = fn() -> N[Int] { a }",
        "fn f[e](a: fn(N[Int]) -> Int, b: N[Int, e]) -> Int = a(b)",
        "fn f[e](a: fn() -> N[Int, e]) -> fn() -> N[Int] = a",
        "fn f[e](a: N[Int, e]) -> Int = a.run(1)",
    ] {
        let err = compile_err(&format!("{HOLDER}{src}"));
        let seen = [
            "type mismatch: expected",
            "different types",
            "needs the capability e",
        ];
        assert!(seen.iter().any(|s| err.contains(s)), "{src}: {err}");
    }
}

#[test]
fn a_functions_own_variable_goes_where_it_is_written() {
    for src in [
        "fn f[e](a: N[Int, e]) -> N[Int, e] = id(a).me()",
        "fn f[e](a: N[Int, e]) -> Int with e = a.me().run(1)",
        "fn f[e](a: N[Int, e], b: N[Int, e]) -> Array[N[Int, e]] = [a, b].push(if a.key > 0 { a } else { b })",
        "fn f[S, e](a: N[S, e], s: S) -> S with e = a.run(s)",
        "fn g[e](a: N[Int, e]) -> N[Int, e] = a\nfn f[e](a: N[Int, e]) -> N[Int, e] = g(g(a))",
        "fn g[d, e](a: N[Int, d], b: N[Int, e]) -> N[Int, e] = b\nfn f[d, e](a: N[Int, d], b: N[Int, e]) -> N[Int, d] = g(b, a)",
        "fn f() -> Int with Fs = N { key: 1, does: save }.me().run(1)",
    ] {
        let src = format!("{HOLDER}{src}");
        ayu::check(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
    }
}
