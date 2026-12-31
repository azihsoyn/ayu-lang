<!-- Made by `ayu docs` from src/std/csv; edit the `///` comments there. -->

# std/csv

**Not in a browser:** the functions that need `Fs`, which a page does not have.

std/csv: rows of text with commas between, read and written (RFC 4180;
SPEC §13.6). It is pure, but for its folds over a file, which are `with
Fs`.

```ayu run
import "std/csv"
import "std/json"

struct Customer derives FromJson, ToJson {
  name: String
  seats: Int
  note: Option[String]
}

pub fn main() with Stdio {
  let read: Result[Array[Customer], csv.Error] = csv.read("name,seats,note\r\nAda,36,\r\n\"Lovelace, Inc.\",2,vip\r\n")
  match read {
    Ok(customers) => {
      for c in customers {
        print("${c.name}: ${c.seats}")
      }
    }
    Err(e) => print("${e}")
  }
  let wrong: Result[Array[Customer], csv.Error] = csv.read("name,seats,note\nAda,many,\n")
  match wrong {
    Ok(_) => print("read")
    Err(e) => print("${e}")
  }
  let typed = Customer { name: "=HYPERLINK(\"http://evil.example\")", seats: -5, note: None }
  print(csv.write([typed], bom: false).unwrap_or("").replace("\r\n", "\n"))
}
```
```output
Ada: 36
Lovelace, Inc.: 2
line 2, field 2: seats: expected an Int, found a String
name,seats,note
"'=HYPERLINK(""http://evil.example"")",-5,
```

### Reading

**Rows are read as a type.** `csv.read(text)` gives an `Array[T]` for a
struct that `derives FromJson`: the first row names the fields, in any
order, and each row after it is a `T`. A field's text is a number or a Bool
where the type takes one. An empty field is `None` where the type takes an
`Option`, and the empty text where it takes text. A name that is in the
first row twice is an error, as one of the two would not be read.
`csv.parse(text)` gives every row, the first too, as its texts, and
`csv.row_as(names, row, line: n)` reads one of them as a type.

**A file is folded over, a chunk at a time.** `csv.fold_file(path, init,
f)` gives `f` the state so far and each row after the first as a `T` (the
type of `f`'s parameter, read as `csv.read` reads it), and `f` says
`Continue(state)` or `Stop(state)`, as with `fold_chunks` (SPEC §6.1),
which it is made of. It is `with Fs`, and with what `f` does (a row put in
a database is `with Db`).

```ayu
import "std/csv"
import "std/json"

struct Customer derives FromJson {
  name: String
  seats: Int
}

fn seats(path: String) -> Result[Int, csv.Error] with Fs =
  csv.fold_file(path, 0, fn(sum: Int, c: Customer) -> Step[Int] { Continue(sum + c.seats) })
```

What is held is a chunk (256 KiB) and the row being read, whatever the
file's size: a file of 328 MB (6,000,000 rows of five fields) was read in
2.0 s as texts and in 7.2 s as a type, in 53 MB of memory for the whole
process, on an arm64 Mac in a release build. A row that is not a `T`, or
text that is not CSV, ends the fold with its error and the line it is on;
what `f` did for the rows before it is done. An import that must be all or
nothing is folded inside one transaction, and one that keeps what was read
is given a transaction for each so many rows. The file's own error (it is
not there, it changed while it was read) is an `Error` of line 0.

`csv.fold_file_rows(path, init, f)` gives `f` every row, the first too, as
its texts: for a file without a first row of names, and for an import that
goes on past a row it cannot read (`csv.row_as`, and count the ones
refused). Both are methods of a reader too
(`csv.reader().separator(";").fold_file(path, init, f)`).

**Bytes from elsewhere are fed a piece at a time.** `csv.reader()` is given
bytes as they come: `r.feed(chunk)` gives the reader to go on with and the
rows that ended in the chunk, and `r.finish()` the last row, if the text
did not end with a line end. A piece may end anywhere (in a field, between
a quote and its pair, between CR and LF, in a character, in the byte order
mark), and the rows are the same whatever the pieces are. `parse`, `read`
and the folds are that reader. `.separator(";")` reads another separator
(`"\t"`), and `.max_field_bytes(n)` sets the longest field that is read: 1
MiB if not said, and a longer one is an error, not a program out of
memory.

**A row is read one way.** These are errors, with the line the row begins
on, and nothing is repaired:

- a quote that is not closed; text after a closing quote; a quote in a
field that is not in quotes;
- a row with more or fewer fields than the first;
- a CR without an LF; bytes that are not UTF-8.

A line ends with CR LF or with LF, the last line need not end, and an empty
line is a row of one empty field. A byte order mark at the start (which a
spreadsheet writes) is not part of the first name. Text in another encoding
(Shift_JIS, say) is converted before it is read (`sjis.decode`, std/sjis).

An error says where, and not what a field holds: `line 3, field 2: seats:
expected an Int, found a String`. A row may be a person's.

### Writing

`csv.write(rows, bom: b)`, for structs that `derive ToJson`, writes a
header and a row for each: text with a `'` before it if it begins with
`=`, `+`, `-` or `@` (or a tab or a CR), which a spreadsheet would run as a
formula; a number and a Bool as they are (the type says `-5` is a number);
and `None` as nothing. A field that is a list or a struct is an error.
`csv.record(fields)` writes one row of texts the same way, and
`csv.record_as_is(fields)` writes them as they are, for text that is meant
to be a formula. A field is in quotes if it has a comma, a quote, a line
end, or a space at either end, and lines end with CR LF.

`bom:` is not optional in `csv.write(rows, bom: true)`, nor in
`csv.first_row(names, bom: true)`, the first row of a file written a row at
a time (the rows after it are `csv.record`s, which never have it): an
export for Excel has the byte order mark, and a file for a program does
not. The reader skips the mark if it is there.

`examples/csv.ayu` tests each of the above, and that the pieces may end
anywhere; it folds over files it writes, and `tests/e2e_packages.rs` holds
what that prints.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  // The line the row begins on, from 1; 0 for the file itself (it is not
  // there, it changed while it was read).
  line: Int
  // The field of the row, from 1; 0 for the row itself.
  field: Int
  message: String
}
```

Why text is not CSV, or a row is not what a type reads.

### Reader

```ayu fragment
pub opaque struct Reader
```

What reads CSV a piece at a time: `csv.reader()`, then `feed` for each
piece and `finish` after the last.

## Traits implemented

- `impl Show for Error`

## Functions

### reader

```ayu fragment
fn csv.reader() -> csv.Reader
```

A reader of fields with commas between, each of 1 MiB at most.

### Reader.separator

```ayu fragment
fn csv.Reader.separator(self: csv.Reader, sep: String) -> csv.Reader requires sep.len() == 1 && sep != "\"" && sep != "\r" && sep != "\n"
```

Requires `sep.len() == 1 && sep != "\"" && sep != "\r" && sep != "\n"`.

With another separator: `";"`, or `"\t"`. It is one ASCII character
that is not a quote or a line end.

### Reader.max_field_bytes

```ayu fragment
fn csv.Reader.max_field_bytes(self: csv.Reader, n: Int) -> csv.Reader requires n > 0
```

Requires `n > 0`.

The longest field that is read, in bytes: a longer one is an error, not
a program out of memory. 1 MiB if not said.

### Reader.feed

```ayu fragment
fn csv.Reader.feed(self: csv.Reader, chunk: Bytes) -> Result[(csv.Reader, Array[Array[String]]), csv.Error]
```

The reader after `chunk`, and the rows that ended in it. A piece may
end anywhere: in a field, between a quote and its pair, in a character.

### Reader.finish

```ayu fragment
fn csv.Reader.finish(self: csv.Reader) -> Result[Array[Array[String]], csv.Error]
```

The last row, if the text did not end with a line end. A quote that is
still open is an error.

### parse

```ayu fragment
fn csv.parse(text: String) -> Result[Array[Array[String]], csv.Error]
```

Every row of `text`, the first one too, as its fields.

### Reader.finish_with

```ayu fragment
fn csv.Reader.finish_with(self: csv.Reader, data: Bytes) -> Result[Array[Array[String]], csv.Error]
```

The rows of `data`, which is all there is.

### read

```ayu fragment
fn csv.read[T: json.FromJson](text: String) -> Result[Array[T], csv.Error]
```

The rows of `text` after the first, each read as a `T` by the names the
first row gives its fields (`derives FromJson`): a field's text is a
number if the type takes one, and an empty field is `None` where the type
takes an `Option` (and the empty text where it takes text).

### header

```ayu fragment
fn csv.header(names: Array[String]) -> Result[(), csv.Error]
```

`names` as a first row: it is an error if a name is there twice, since
one of the two fields would not be read.

### row_as

```ayu fragment
fn csv.row_as[T: json.FromJson](names: Array[String], row: Array[String], *, line: Int) -> Result[T, csv.Error]
```

A row as a `T`, by the names of the first row. `line` is where the row is,
for an error.

### Reader.fold_file_rows

```ayu fragment
fn csv.Reader.fold_file_rows[S](self: csv.Reader, path: String, init: S, f: fn(S, Array[String]) -> Step[S] with e) -> Result[S, csv.Error] with Fs, e
```

Needs `Fs` and `e`.

Folds `f` over the rows of the file at `path`, the first row too, as
their texts: `f` is given the state so far and a row, and says
`Continue(state)` or `Stop(state)`. The file is read a chunk at a time
(`fold_chunks`, SPEC §6.1), so what is held is a chunk and the row being
read, whatever the file's size.

### Reader.fold_file

```ayu fragment
fn csv.Reader.fold_file[T: json.FromJson, S](self: csv.Reader, path: String, init: S, f: fn(S, T) -> Step[S] with e) -> Result[S, csv.Error] with Fs, e
```

Needs `Fs` and `e`.

As `fold_file_rows`, over the rows after the first, each read as a `T`
by the names the first row gives (as `csv.read`). A row that is not a
`T` ends the fold with its error; what `f` did for the rows before it
is done.

### fold_file

```ayu fragment
fn csv.fold_file[T: json.FromJson, S](path: String, init: S, f: fn(S, T) -> Step[S] with e) -> Result[S, csv.Error] with Fs, e
```

Needs `Fs` and `e`.

`csv.reader().fold_file(path, init, f)`.

### fold_file_rows

```ayu fragment
fn csv.fold_file_rows[S](path: String, init: S, f: fn(S, Array[String]) -> Step[S] with e) -> Result[S, csv.Error] with Fs, e
```

Needs `Fs` and `e`.

`csv.reader().fold_file_rows(path, init, f)`.

### record

```ayu fragment
fn csv.record(fields: Array[String]) -> String
```

One row, with its line end (CR LF): each field in quotes if it has a
comma, a quote, a line end, or a space at either end. Text that a
spreadsheet would run as a formula (it begins with `=`, `+`, `-`, `@`, a
tab or a CR) has a `'` put before it.

### record_as_is

```ayu fragment
fn csv.record_as_is(fields: Array[String]) -> String
```

As `record`, with every field as it is: for text that is meant to be a
formula, and for one that is known to be a number.

### write

```ayu fragment
fn csv.write[T: json.ToJson + PIIFree](rows: Array[T], *, bom: Bool) -> Result[String, csv.Error]
```

A header and a row for each of `rows`, by the fields of `T` (`derives
ToJson`): text is written as `record` writes it, a number and a Bool as
they are, and `None` as nothing. No rows are no text: the names are not
known. A field that is a list or a struct is an error.

`bom` is said each time: with it, the text begins with the byte order
mark, by which a spreadsheet (Excel) reads it as UTF-8 and not in the
encoding of its country; a program that reads CSV may take the mark as
part of the first name. `true` for a file people open, `false` for one a
program reads.

Rows that hold a `PII` are a type error: `rows.map(json.exposed)` says
that their real values are meant to be in the file.

### first_row

```ayu fragment
fn csv.first_row(names: Array[String], *, bom: Bool) -> Result[String, csv.Error]
```

The first row of a file written a row at a time: `names` as `record`
writes them, and before them the byte order mark if `bom` (as `write`
says). The rows after it are `record`s. A name there twice is an error,
since one of the two fields would not be read.
