//! `s.repeat(n)` (SPEC §4, `String`): `s` written `n` times.
mod common;

use ayu::runtime::Value;
use common::printed;

#[test]
fn repeat_writes_the_text_n_times() {
    let src = r#"
pub fn main() with Stdio {
  print("ab".repeat(3))
  print("ab".repeat(1))
  print("-".repeat(13).len())
  print("ab".repeat(0).len())
  print("ab".repeat(-2).len())
  print("".repeat(5).len())
  print("鮎".repeat(2))
}
"#;
    let s = |t: &str| Value::Str(t.into());
    assert_eq!(
        printed(src),
        vec![
            s("ababab"),
            s("ab"),
            Value::Int(13),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            s("鮎鮎")
        ]
    );
}
