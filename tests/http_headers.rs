//! How std/http compares the names of headers (SPEC §13.6): whatever their
//! letters' case, of ASCII only, and the whole name.

use std::process::Command;

const PROGRAM: &str = r#"import "std/http"

fn req() -> http.Request =
  http.request("GET", "/").with_header("Accept", "a").with_header("X-ID", "1").with_header("x-id", "2").with_header("\u{212A}ey", "kelvin").with_header("Caf\u{e9}", "low")

test "whatever the letters' case, and the first of two" {
  assert_eq(req().header("ACCEPT"), Some("a"))
  assert_eq(req().header("Accept"), Some("a"))
  assert_eq(req().header("x-Id"), Some("1"))
  assert_eq(http.empty(200).with_header("ETag", "e").header("etag"), Some("e"))
}

test "the whole name, and not one letter off" {
  assert_eq(req().header("Accepts"), None)
  assert_eq(req().header("Accep"), None)
  assert_eq(req().header("Accepx"), None)
  assert_eq(req().header("Bccept"), None)
  assert_eq(req().header(""), None)
}

// `[` is `{` and `@` is a backtick with the bit that makes a letter small.
test "only letters have a case" {
  let r = http.request("GET", "/").with_header("x-@", "at").with_header("y-[", "open")
  assert_eq(r.header("x-`"), None)
  assert_eq(r.header("y-{"), None)
  assert_eq(r.header("X-@"), Some("at"))
}

// Elsewhere the Kelvin sign was a `k`, and so one name passed for another.
test "a character that is not ASCII is only itself" {
  assert_eq(req().header("key"), None)
  assert_eq(req().header("\u{212A}EY"), Some("kelvin"))
  assert_eq(req().header("caf\u{e9}"), Some("low"))
  assert_eq(req().header("caf\u{c9}"), None)
}

test "cookies are read from every Cookie header" {
  let r = http.request("GET", "/").with_header("COOKIE", "a=1").with_header("cookie", "a=2").with_header("Cookies", "a=3")
  assert_eq(r.cookies("a"), ["1", "2"])
}
"#;

#[test]
fn header_names_are_compared_whatever_their_case() {
    let file = std::env::temp_dir().join(format!("ayu-http-headers-{}.ayu", std::process::id()));
    std::fs::write(&file, PROGRAM).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("test")
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(said.contains("5 passed"), "{said}");
}
