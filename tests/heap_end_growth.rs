//! An array held alone that must grow, and is the last object of the heap,
//! grows where it is (`grow_at_heap_end` in `src/codegen.rs`); and a large
//! object that is the last of the heap gives its memory back to the heap
//! when it is freed (`free_object`). Neither may change what a program
//! computes: an array another variable holds is copied, an array with an
//! object after it is copied, and the memory of a freed object is used
//! again. What they change is the memory: building an array by pushes needs
//! about as much as the array, where copying it at each doubling needed
//! about twice that, and doing it again and again needs no more.
mod common;
use ayu::runtime::{RunOptions, Runner};
use common::{run_and_measure, wasm, wasm_no_trace};

const SRC: &str = r#"
// Pushes, with now and then another large object allocated after the array
// (so that it is not the last of the heap) and kept, or let go.
pub fn interleaved(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var keep: List[Array[Int]] = Nil
  var i = 0
  while i < n {
    xs = xs.push(i * 3)
    if i % 997 == 0 {
      keep = Cons(Array.filled(40 + i % 300, i), keep)
    }
    if i % 1999 == 0 {
      keep = Nil
    }
    i = i + 1
  }
  var total = 0
  for x in xs {
    total = total + x
  }
  for a in keep {
    total = total + a.len() * 1000000
  }
  total
}

// Strings in the array: their references move with it, and are dropped once.
pub fn strings(n: Int) -> Int {
  var xs: Array[String] = Array.new()
  var i = 0
  while i < n {
    xs = xs.push("s${i}")
    i = i + 1
  }
  var total = 0
  for s in xs {
    total = total + s.len()
  }
  total + xs.at(n - 1).len() * 1000000
}

// Bytes and floats: other slot sizes.
pub fn bytes_and_floats(n: Int) -> Int {
  var b = Bytes.new()
  var f: Array[Float] = Array.new()
  var i = 0
  while i < n {
    b = b.push(i % 256)
    f = f.push(i.to_float() / 2.0)
    i = i + 1
  }
  var total = 0
  for x in b {
    total = total + x
  }
  var sum = 0.0
  for y in f {
    sum = sum + y
  }
  total + (sum * 2.0).to_int() * 1000
}

// An array another variable holds is not grown where it is: every other
// round, the array before the push is kept, and must stay as it was.
pub fn shared(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var before: Array[Int] = Array.new()
  var total = 0
  var i = 0
  while i < n {
    if i % 2 == 0 {
      before = xs
      xs = xs.push(i)
      total = total + before.len()
    } else {
      xs = xs.push(i)
    }
    i = i + 1
  }
  total * 1000000 + before.len() * 1000 + xs.len()
}

// Builds an array of n numbers `rounds` times.
pub fn rounds(rounds: Int) -> Int {
  var total = 0
  var r = 0
  while r < rounds {
    var xs: Array[Int] = Array.new()
    var i = 0
    while i < 200000 {
      xs = xs.push(i + r)
      i = i + 1
    }
    total = total + xs.at(199999)
    r = r + 1
  }
  total
}

// One array of n numbers.
pub fn built(n: Int) -> Int {
  var xs: Array[Int] = Array.new()
  var i = 0
  while i < n {
    xs = xs.push(i)
    i = i + 1
  }
  xs.len()
}
"#;

fn interleaved(n: i64) -> i64 {
    let mut keep: Vec<i64> = Vec::new();
    for i in 0..n {
        if i % 997 == 0 {
            keep.push(40 + i % 300);
        }
        if i % 1999 == 0 {
            keep.clear();
        }
    }
    (0..n).map(|i| i * 3).sum::<i64>() + keep.iter().map(|l| l * 1000000).sum::<i64>()
}

fn strings(n: i64) -> i64 {
    let len = |i: i64| 1 + i.to_string().len() as i64;
    (0..n).map(len).sum::<i64>() + len(n - 1) * 1000000
}

fn bytes_and_floats(n: i64) -> i64 {
    (0..n).map(|i| i % 256).sum::<i64>() + (0..n).sum::<i64>() * 1000
}

fn shared(n: i64) -> i64 {
    let (mut total, mut before) = (0, 0);
    for i in 0..n {
        if i % 2 == 0 {
            before = i;
            total += before;
        }
    }
    total * 1000000 + before * 1000 + n
}

#[test]
fn growing_where_it_is_computes_the_same() {
    for w in [wasm(SRC), wasm_no_trace(SRC)] {
        let r = Runner::new(&w).unwrap();
        let call = |name: &str, n: i64| {
            r.call(name, &[n], RunOptions::default())
                .unwrap_or_else(|e| panic!("{name}({n}): {e}"))
                .0
                .unwrap()
        };
        for n in [1, 2, 5, 17, 100, 1000, 5000, 50000] {
            assert_eq!(call("interleaved", n), interleaved(n), "interleaved({n})");
            assert_eq!(call("strings", n), strings(n), "strings({n})");
            assert_eq!(
                call("bytes_and_floats", n),
                bytes_and_floats(n),
                "bytes_and_floats({n})"
            );
            assert_eq!(call("shared", n), shared(n), "shared({n})");
        }
    }
}

#[test]
fn building_again_needs_no_more_memory() {
    let w = wasm_no_trace(SRC);
    let (a, few) = run_and_measure(&w, "rounds", 3);
    let (b, many) = run_and_measure(&w, "rounds", 30);
    assert_eq!((a, b), (3 * 199999 + 3, 30 * 199999 + 435));
    assert_eq!(few, many, "memory grew with the rounds");
}

#[test]
fn an_array_built_by_pushes_needs_about_its_size() {
    let w = wasm_no_trace(SRC);
    // 2^20 numbers: 8 MiB, 128 pages of 64 KiB. Copied at each doubling,
    // the halves before it stayed (on a list a larger request cannot use),
    // and it took about twice that.
    let (n, pages) = run_and_measure(&w, "built", 1 << 20);
    assert_eq!(n, 1 << 20);
    assert!(pages < 160, "{pages} pages");
}
