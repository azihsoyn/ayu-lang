// `all(f)` and `any(f)` on arrays, lists and slices: whether a predicate is
// true of every element, or of some.
mod common;
use common::*;

#[test]
fn all_and_any_on_arrays_lists_and_slices() {
    let src = r#"
fn small(x: Int) -> Bool = 0 <= x && x <= 15

fn bit(b: Bool) -> Int = if b { 1 } else { 0 }

pub fn f() -> Int {
  let a = [1, 15, 0]
  let b = [1, 16, 0]
  let empty: Array[Int] = []
  let xs = [3, 4].to_list()
  let s = b.slice(0, 1)
  let arrays = bit(a.all(small)) * 1 + bit(b.all(small)) * 2 + bit(b.any(fn(x: Int) -> Bool { x > 15 })) * 4
  let empties = bit(empty.all(small)) * 8 + bit(empty.any(small)) * 16
  let lists = bit(xs.all(fn(x: Int) -> Bool { x > 2 })) * 32 + bit(xs.any(fn(x: Int) -> Bool { x == 9 })) * 64
  let slices = bit(s.all(small)) * 128 + bit(s.any(fn(x: Int) -> Bool { x == 16 })) * 256
  arrays + empties + lists + slices
}
"#;
    assert_eq!(call(src, "f", &[]), Some(1 + 4 + 8 + 32 + 128));
}

/// `all` stops at the first element it is false of, and `any` at the first
/// it is true of: the element after it would divide by zero.
#[test]
fn all_and_any_stop_early() {
    let src = r#"
pub fn f() -> Int {
  let all = [4, 2, 3].all(fn(x: Int) -> Bool { 10 / (x - 3) > 0 })
  let any = [1, 0].any(fn(x: Int) -> Bool { 10 / x > 4 })
  if !all && any { 1 } else { 0 }
}
"#;
    assert_eq!(call(src, "f", &[]), Some(1));
}
