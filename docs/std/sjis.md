<!-- Made by `ayu docs` from src/std/sjis; edit the `///` comments there. -->

# std/sjis

std/sjis: text in Shift_JIS, as Excel in Japan writes and reads a CSV
file, and as many older systems there still send it (SPEC §13.6):
`sjis.encode(s) -> Result[Bytes, sjis.Error]` and
`sjis.decode(bytes) -> Result[String, sjis.Error]`. It is pure.

```ayu run
import "std/csv"
import "std/sjis"

pub fn main() with Stdio {
  let rows = [["会社", "売上"], ["株式会社①鮎川", "12345"]]
  match sjis.encode_replacing(rows.map(fn(r: Array[String]) -> String { csv.record(r) }).join("\r\n"), sjis.look_alikes()) {
    Ok(b) => print("${b.len()} bytes for Excel")
    Err(why) => print("${why}")
  }
  print("${sjis.encode("10〜20")}")
  match sjis.encode_replacing("10〜20", sjis.look_alikes()) {
    Ok(b) => print("${sjis.decode(b)}")
    Err(why) => print("${why}")
  }
}
```
```output
35 bytes for Excel
Err(line 1, column 3: a character that Shift_JIS does not have)
Ok("10～20")
```

It is the Encoding Standard's `shift_jis` (WHATWG), which is Windows' code
page 932 (Windows-31J): with NEC's and IBM's characters (`①`, `Ⅲ`, `㈱`,
`髙`), which Excel writes and a Shift_JIS of JIS alone (Java's `Shift_JIS`)
turns into `?`. Every character of the BMP written, and every one and two
bytes read, are what Rust's `encoding_rs` (Firefox's) gives.

**A character it does not have is an error, not a `?`**: an emoji, a
character of JIS X 0213 alone (`𠮷`), and `〜` as a Mac types it (U+301C),
which is not Windows' `～` (U+FF5E). `encode` says on which line and in
which column, and writes none of it. Bytes that are not Shift_JIS are an
error the same way, at their place. No error has the text in it.

`sjis.encode_replacing(s, replacing)` writes a character that Shift_JIS
does not have as the text the map has for it (which may be `""`), and one
that it does not have is still an error. `sjis.look_alikes()` is the six
that a Mac or Java writes where Windows has another that looks the same
(`〜 ‖ — ¢ £ ¬` for `～ ∥ ― ￠ ￡ ￢`); a program adds its own with
`.insert("é", "e")`. Read back, each is Windows' one. `ayu lint` reports a
plain `sjis.encode` (`sjis_encode`, SPEC §12.3).

What the Standard says that is not a table: `¥` and `‾` are written as the
bytes of `\` and `~`, `−` (U+2212) as `－`, and the byte 0x80 is U+0080.

Only a program that imports it has its tables, some 80 KB of the module;
2 MB of Japanese CSV is written in 45 ms and read in 6 ms.

## Types

### Error

```ayu fragment
pub enum Error derives Eq {
  // The bytes at this place (from 0) are not Shift_JIS.
  Undecodable(Int)
  // The character on this line, in this column (from 1, a column a
  // character), has no Shift_JIS.
  Unencodable(Int, Int)
}
```

Why a text is not Shift_JIS, or has no Shift_JIS.

## Traits implemented

- `impl Show for Error`

## Functions

### encode

```ayu fragment
fn sjis.encode(s: String) -> Result[Bytes, sjis.Error]
```

The text `s` in Shift_JIS.

### encode_replacing

```ayu fragment
fn sjis.encode_replacing(s: String, replacing: Map[String, String]) -> Result[Bytes, sjis.Error]
```

The text `s` in Shift_JIS, a character that Shift_JIS does not have
written as the text `replacing` has for it (which may be `""`). One that
it does not have, or whose text Shift_JIS does not have either, is an
error as in `encode`.

### look_alikes

```ayu fragment
fn sjis.look_alikes() -> Map[String, String]
```

The characters that a Shift_JIS of JIS alone (a Mac's, Java's
`Shift_JIS`) reads its bytes as, and Windows' code page 932 does not have,
each with the one it has in their place, which looks the same: `〜`
(U+301C, as a Mac types it) for `～` (U+FF5E), `‖` for `∥`, `—` (U+2014)
for `―` (U+2015), `¢` `£` `¬` for `￠` `￡` `￢`. (`−`, U+2212, is written
as `－` by `encode` itself, as the Standard says.) Read back, each is the
one Windows has.

### decode

```ayu fragment
fn sjis.decode(b: Bytes) -> Result[String, sjis.Error]
```

The text that the bytes `b` in Shift_JIS are.
