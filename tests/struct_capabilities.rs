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
