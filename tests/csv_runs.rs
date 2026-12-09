//! `std/csv` adds a run of plain bytes to a field at once, found 16 bytes at
//! a time: fields of every length around 16 and its multiples, with tabs,
//! line ends, quotes and separators inside them, read whole or in pieces of
//! any size, are the fields that were written; and the limit on a field's
//! length is where it was.
mod common;
use common::wasm_no_trace;

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

const SRC: &str = r#"
import "std/csv"

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// A field of `len` characters from an alphabet with what a reader must
// look at twice: a tab, a separator, a quote, CR LF, LF, and a character of
// two bytes, among letters.
fn field(seed: Int, len: Int) -> String {
  var state = seed
  var b = Bytes.new()
  var k = 0
  while k < len {
    state = draw(state)
    let r = (state / 65536) % 40
    if r == 0 {
      b = b.push(9)
    } else if r == 1 {
      b = b.push(44)
    } else if r == 2 {
      b = b.push(34)
    } else if r == 3 {
      b = b.push(13).push(10)
    } else if r == 4 {
      b = b.push(10)
    } else if r == 5 {
      b = b.push(195).push(169)
    } else {
      b = b.push(97 + r % 26)
    }
    k = k + 1
  }
  b.decode_utf8().unwrap_or("")
}

// `f` as it is written in a row: in quotes, with each quote twice, if it
// has a separator, a quote or a line end (or if `always`).
fn written(f: String, always: Bool) -> Bytes {
  let b = f.to_bytes()
  var special = always
  var i = 0
  while i < b.len() {
    let c = b.at(i)
    if c == 44 || c == 34 || c == 10 || c == 13 {
      special = true
    }
    i = i + 1
  }
  if !special {
    return b
  }
  var out = Bytes.new().push(34)
  i = 0
  while i < b.len() {
    if b.at(i) == 34 {
      out = out.push(34)
    }
    out = out.push(b.at(i))
    i = i + 1
  }
  out.push(34)
}

fn rows_of(seed: Int, rows: Int) -> Array[Array[String]] {
  var state = seed
  var out: Array[Array[String]] = []
  var r = 0
  while r < rows {
    var row: Array[String] = []
    var c = 0
    while c < 3 {
      state = draw(state)
      let len = (state / 65536) % 70
      state = draw(state)
      row = row.push(field(state, len))
      c = c + 1
    }
    out = out.push(row)
    r = r + 1
  }
  out
}

fn text_of(rows: Array[Array[String]], seed: Int) -> Bytes {
  var state = seed
  var out = Bytes.new()
  for row in rows {
    var c = 0
    while c < row.len() {
      if c > 0 {
        out = out.push(44)
      }
      state = draw(state)
      out = out.concat(written(row.at(c), (state / 65536) % 4 == 0))
      c = c + 1
    }
    state = draw(state)
    if (state / 65536) % 2 == 0 {
      out = out.push(13)
    }
    out = out.push(10)
  }
  out
}

fn differ(a: Array[Array[String]], b: Array[Array[String]]) -> Int {
  if a.len() != b.len() {
    return 1000
  }
  var n = 0
  var r = 0
  while r < a.len() {
    if a.at(r).len() != b.at(r).len() {
      n = n + 100
    } else {
      var c = 0
      while c < a.at(r).len() {
        if a.at(r).at(c) != b.at(r).at(c) {
          n = n + 1
        }
        c = c + 1
      }
    }
    r = r + 1
  }
  n
}

// The rows read from the text in pieces of `piece` bytes.
fn in_pieces(text: Bytes, piece: Int) -> Result[Array[Array[String]], csv.Error] {
  var reader = csv.reader()
  var rows: Array[Array[String]] = []
  var at = 0
  while at < text.len() {
    let (next, got) = reader.feed(text.subbytes(at, at + piece))?
    reader = next
    for row in got {
      rows = rows.push(row)
    }
    at = at + piece
  }
  for row in reader.finish()? {
    rows = rows.push(row)
  }
  Ok(rows)
}

// How many fields come back other than they were written, over `rounds`
// texts, each read whole and in pieces of 1, 7, 16, 17 and 64 bytes.
pub fn round_trips(seed: Int, rounds: Int) -> Int {
  var state = seed
  var wrong = 0
  var round = 0
  while round < rounds {
    state = draw(state)
    let rows = rows_of(state, 1 + (state / 65536) % 6)
    state = draw(state)
    let text = text_of(rows, state)
    for piece in [1, 7, 16, 17, 64, 100000] {
      wrong = wrong + match in_pieces(text, piece) {
        Ok(got) => differ(rows, got)
        Err(e) => 5000
      }
    }
    round = round + 1
  }
  wrong
}

// A field of `len` bytes with a limit of `limit`, plain or in quotes: 1 if
// it is read, 0 if it is refused for its length, -1 for anything else.
pub fn limited(len: Int, limit: Int, quoted: Int) -> Int {
  var b = Bytes.new()
  if quoted == 1 {
    b = b.push(34)
  }
  var k = 0
  while k < len {
    b = b.push(97 + k % 26)
    k = k + 1
  }
  if quoted == 1 {
    b = b.push(34)
  }
  b = b.push(44).push(120).push(10)
  let fed = csv.reader().max_field_bytes(limit).feed(b)
  match fed {
    Ok((_, rows)) => if rows.len() == 1 && rows.at(0).at(0).len() == len { 1 } else { -1 }
    Err(e) => if e.message == "a field is longer than ${limit} bytes" && e.line == 1 && e.field == 1 { 0 } else { -1 }
  }
}

// The line an error names after a field in quotes with `breaks` line ends
// in it, each after `gap` letters: the row after it has a field too few.
pub fn line_after(breaks: Int, gap: Int) -> Int {
  var b = Bytes.new().push(34)
  var k = 0
  while k < breaks {
    var g = 0
    while g < gap {
      b = b.push(97 + g % 26)
      g = g + 1
    }
    b = b.push(10)
    k = k + 1
  }
  b = b.push(34).push(44).push(120).push(10).push(121).push(10)
  match csv.reader().feed(b) {
    Ok(_) => -1
    Err(e) => e.line
  }
}
"#;

/// Line ends inside quotes are counted, however far apart they are.
#[test]
fn lines_are_counted_inside_quotes() {
    let wasm = wasm_no_trace(SRC);
    for breaks in 0..5 {
        for gap in [0, 1, 15, 16, 17, 40] {
            assert_eq!(
                call(&wasm, "line_after", &[breaks, gap]),
                breaks + 2,
                "{breaks} line ends, {gap} letters before each"
            );
        }
    }
}

#[test]
fn fields_come_back_as_they_were_written() {
    let wasm = wasm_no_trace(SRC);
    for seed in [2, 4711, 900001] {
        assert_eq!(call(&wasm, "round_trips", &[seed, 60]), 0, "seed {seed}");
    }
}

#[test]
fn the_limit_on_a_field_is_where_it_was() {
    let wasm = wasm_no_trace(SRC);
    for quoted in [0, 1] {
        for len in 1..=70 {
            for limit in [len - 1, len, len + 1] {
                if limit < 1 {
                    continue;
                }
                assert_eq!(
                    call(&wasm, "limited", &[len, limit, quoted]),
                    i64::from(len <= limit),
                    "{len} bytes, a limit of {limit}, quoted {quoted}"
                );
            }
        }
    }
}
