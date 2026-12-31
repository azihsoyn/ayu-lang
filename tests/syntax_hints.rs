// Mistakes that other languages make natural get a hint of what Ayu writes.
mod common;
use common::*;

#[test]
fn common_mistakes_are_named() {
    for (src, want) in [
        (
            "pub fn main() with Stdio {\n  let xs = [1, 2, 3]\n  print(xs[0])\n}",
            "Ayu has no `[]` indexing: write `xs.at(i)` (its index checked) or `xs.get(i)` (an `Option`)",
        ),
        (
            "pub fn main() with Stdio {\n  var x = 0\n  let y = x += 1\n}",
            "`x += ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`",
        ),
        (
            "struct P { x: Int }\npub fn main() with Stdio {\n  var p = P { x: 1 }\n  p.x += 2\n}",
            "a field is not assigned on its own",
        ),
        (
            "struct P { x: Int }\npub fn main() with Stdio {\n  var p = P { x: 1 }\n  p.x = 2\n}",
            "a field is not assigned on its own",
        ),
        (
            "fn g(*, x: Int) -> Int = x\npub fn main() {\n  var x = 0\n  let y = g(x = 5)\n}",
            "`x = ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`; to give a labelled argument, write `x: ...`",
        ),
        (
            "pub fn main() with Stdio {\n  var x = 0\n  if x = 5 { print(x) }\n}",
            "`x = ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`; to compare, write `x == ...`",
        ),
        (
            "pub fn main() {\n  var x = 0\n  let y = x = 5\n}",
            "`x = ...` is a statement, not a value: it goes on a line of a block or after an arm's `=>`",
        ),
        (
            "pub fn main() with Spawn {\n  let ch: Chan[Int] = chan(1)\n  let v = select { x = ch.recv() => x }\n}",
            "a select arm names what it receives with `let`: `let x = ch.recv() => ...`",
        ),
        (
            "pub fn main() with Spawn {\n  let ch: Chan[Int] = chan(1)\n  let v = select { ch.recv() => 1, else => 0 }\n}",
            "the arm a select runs when no other is ready is `_ => ...`, as in `match`",
        ),
        (
            "fn countItems() -> Int = 0\npub fn main() {}",
            "`countItems` is not a name: one that starts with a lower-case letter is written in snake_case: `count_items`",
        ),
        (
            "struct Http_Server { port: Int }\npub fn main() {}",
            "`Http_Server` is not a name: one that starts with an upper-case letter is written in UpperCamelCase, without `_`: `HttpServer`",
        ),
        (
            "const PER_PAGE: Int = 50\npub fn main() {}",
            "`PER_PAGE` is not a name: a constant is written in snake_case, `per_page`, and a type or a variant in UpperCamelCase, `PerPage`",
        ),
        (
            "pub fn main() {\n  let test = 1\n}",
            "expected a variable name, found 'test', a reserved word: it starts an item (SPEC §3)",
        ),
        (
            "pub fn main() {\n  let x = libm_high(1.0)\n}",
            "unknown function 'libm_high': the prelude has one, but only for its own code",
        ),
        (
            "pub fn main() {\n  let xs = [1,, 2]\n}",
            "`,,` leaves an element out: one `,` goes between two elements",
        ),
        (
            "pub fn main() with Stdio { print(0xff) }",
            "Ayu has no hexadecimal, binary or octal literals yet",
        ),
        (
            "fn f(x: Int) -> Int requires x > 0 with Stdio { x }",
            "expected '{', found 'with'; `with` comes before `requires` and `ensures`",
        ),
        (
            "struct P { x: Int }\npub fn main() with Stdio {\n  let p = P { x: 1 }\n  if p == P { x: 1 } { print(1) }\n}",
            "a struct literal in the head of an `if`, `while`, `for` or `match` goes in parentheses: `(P { x: 1 })`",
        ),
        (
            "struct lower_struct { x: Int }",
            "this name starts with an upper-case letter, and is written in UpperCamelCase: `LowerStruct`",
        ),
        (
            "struct S { MyField: Int }",
            "this name starts with a lower-case letter, and is written in snake_case: `my_field`",
        ),
        ("struct S { HTTPServer: Int }", "`http_server`"),
        ("fn f(x: int) -> Int = x", "`Int`"),
    ] {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}: {err}");
    }
}

#[test]
fn a_list_literal_after_a_space_is_not_indexing() {
    // `f [1]` is not `f[1]`: no hint about indexing.
    let err = compile_err("pub fn main() with Stdio {\n  let xs = [1]\n  print(xs [0])\n}");
    assert!(!err.contains("indexing"), "{err}");
}
