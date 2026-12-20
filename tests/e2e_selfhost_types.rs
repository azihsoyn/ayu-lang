// Types whose values are laid out another way than they are written, in the
// modules that the compiler written in Ayu makes.
mod common;
use common::*;

/// A newtype is what it wraps, in a field too: an object that holds one drops
/// an Int as an Int, and a list as a list.
const NEWTYPES: &str = r#"
newtype Moment = Int
newtype Names = Array[String]
newtype Kept[T] = Option[T]
struct Entry { at: Moment, names: Names, kept: Kept[Moment] }
enum Event {
  Started(Moment, Names)
  Ended(Kept[String])
}

fn entry(n: Int) -> Entry = Entry { at: Moment(n * 1000000007), names: Names(["a${n}", "b"]), kept: Kept(Some(Moment(n))) }
fn event(n: Int) -> Event = if n % 2 == 0 { Started(Moment(n * 1000000007), Names(["c${n}"])) } else { Ended(Kept(Some("d${n}"))) }

pub fn structs(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    let e = entry(i)
    sum = sum + e.at.0 + e.names.0.len() + e.kept.0.map(fn(m: Moment) -> Int { m.0 }).unwrap_or(0)
  }
  sum
}

pub fn enums(n: Int) -> Int {
  var sum = 0
  for i in 0..n {
    sum = sum + match event(i) {
      Started(at, names) => at.0 + names.0.len(),
      Ended(kept) => kept.0.unwrap_or("").len(),
    }
  }
  sum
}

pub fn lists(n: Int) -> Int {
  var all: Array[Entry] = []
  for i in 0..n {
    all = all.push(entry(i))
  }
  all.fold(0, fn(sum: Int, e: Entry) -> Int { sum + e.at.0 })
}
"#;

#[test]
fn newtypes_in_fields_agree() {
    let made = by_selfhost("newtypes", NEWTYPES);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(NEWTYPES);
    for name in ["structs", "enums", "lists"] {
        for n in [0, 1, 1000] {
            let of = |m: &[u8]| run(m, name, &[n], false).unwrap().0;
            assert_eq!(of(&made), of(&rust), "{name}({n})");
        }
    }
}
