<!-- Made by `ayu docs` from src/std/sjis; edit the `///` comments there. -->

# std/sjis

std/sjis: text in Shift_JIS, as Excel in Japan writes and reads a CSV
file, and as many older systems there still send it (SPEC §13.6).

```ayu fragment
import "std/sjis"

sjis.encode("売上,①")       // Ok(the bytes), to be opened by Excel
sjis.decode(bytes)          // Ok("売上,①"), or where it is not Shift_JIS
```

It is the Encoding Standard's `shift_jis` (WHATWG), which is Windows'
code page 932 (Windows-31J) as browsers, Go's `japanese.ShiftJIS` and
Rust's `encoding_rs` read and write it: with NEC's and IBM's characters
(`①`, `Ⅲ`, `㈱`), which Excel writes and a "Shift_JIS" of JIS alone (Java's
`Shift_JIS`) turns into `?`.

**A character it does not have is an error, not a `?`.** An emoji, or a
character of JIS X 0213 alone (`𠮷`), has no Shift_JIS: `encode` says on
which line and in which column, and writes none of it, where a `?` in
place of a customer's name is found when the customer is. Bytes that are
not Shift_JIS are an error the same way. No error has the text in it.

What to write in place of such a character is the program's to say, with
`encode_replacing`: `look_alikes()` has the six that a Mac or Java writes
where Windows has another that looks the same (`〜` for `～`), and a
program adds its own (`.insert("é", "e")`).

Only a program that imports it has its tables: some 80 KB of its module.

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
