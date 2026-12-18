//! `der.write` takes the values that DER has: one it does not have stops the
//! program at `write`, also inside a SEQUENCE. A BitString of 8 to 255 unused
//! bits was written as bytes that `der.read` refuses.

mod common;
use common::*;

const PROGRAM: &str = r#"
import "std/der"

pub fn bits(unused: Int) -> Int =
  der.write(der.BitString(Bytes.new().push(0), unused)).len()

pub fn within(unused: Int) -> Int =
  der.write(der.Sequence([der.Null, der.BitString(Bytes.new().push(0), unused)])).len()

pub fn tagged(class: Int, number: Int) -> Int =
  der.write(der.Tagged(der.Tag { class: class, number: number, constructed: false }, Bytes.new())).len()

pub fn text(number: Int) -> Int = der.write(der.Text(number, "")).len()
"#;

#[test]
fn a_value_that_der_has_is_written() {
    for unused in [0, 7] {
        assert_eq!(call(PROGRAM, "bits", &[unused]), Some(4));
        assert_eq!(call(PROGRAM, "within", &[unused]), Some(8));
    }
    assert_eq!(call(PROGRAM, "tagged", &[0, 0]), Some(2));
    assert_eq!(call(PROGRAM, "tagged", &[3, 30]), Some(2));
    assert_eq!(call(PROGRAM, "tagged", &[3, 31]), Some(3));
    assert_eq!(call(PROGRAM, "text", &[12]), Some(2));
}

#[test]
fn a_value_that_der_does_not_have_stops_at_write() {
    for (name, args) in [
        ("bits", &[8][..]),
        ("bits", &[-1]),
        ("bits", &[256]),
        ("within", &[8]),
        ("tagged", &[4, 0]),
        ("tagged", &[-1, 0]),
        ("tagged", &[2, -1]),
        ("text", &[-1]),
    ] {
        let err = run_err(PROGRAM, name, args);
        assert!(err.contains("has_der(value)"), "{name} {args:?}: {err}");
    }
}
