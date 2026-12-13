<!-- Made by `ayu docs` from src/std/csv; edit the `///` comments there. -->

# std/csv

std/csv: rows of text with commas between, read and written (RFC 4180;
SPEC §13.6).

```ayu fragment
import "std/csv"

let people: Array[Person] = csv.read(text)?     // by the names of the first row
let rows = csv.parse(text)?                    // or every row, as texts
csv.write(people, bom: true)?                  // a header and a row for each
csv.fold_file(path, 0, fn(n: Int, p: Person) -> Step[Int] { Continue(n + 1) })?
```

It is pure, but for the folds over a file, which are `with Fs`.

**A file is read a piece at a time.** A `Reader` is given bytes as they
come (`feed`), in pieces that end anywhere, and gives the rows that are
whole; what it keeps is the row it is in, not the file. `fold_file` gives
it a file's chunks, and `parse` and `read` the whole text.

**A row is read one way.** A quote that is not closed, text after a
closing quote, a quote in a field that is not in quotes, a row with more
or fewer fields than the first, and bytes that are not UTF-8 are errors
with the line they are on, and are not repaired: a reader that guesses
puts a value in the wrong column. An error does not say what a field
holds: a row may be a person's.

**Text is not a formula.** A spreadsheet runs a cell that begins with
`=`, `+`, `-` or `@` as a formula, so a name such as `=HYPERLINK(...)`
that a user typed runs for whoever opens the export. `write` and `record`
put a `'` before such text; a number is written as it is.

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
fn csv.write[T: json.ToJson](rows: Array[T], *, bom: Bool) -> Result[String, csv.Error]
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

### first_row

```ayu fragment
fn csv.first_row(names: Array[String], *, bom: Bool) -> Result[String, csv.Error]
```

The first row of a file written a row at a time: `names` as `record`
writes them, and before them the byte order mark if `bom` (as `write`
says). The rows after it are `record`s. A name there twice is an error,
since one of the two fields would not be read.
