<!-- Made by `ayu docs` from src/std/gzip; edit the `///` comments there. -->

# std/gzip

**Not in a browser:** the functions that need `Fs`, which a page does not have.

std/gzip: writing gzip, and reading what gzip wrote (RFC 1952, and
DEFLATE, RFC 1951; SPEC §13.6). It is pure, and written in Ayu: the same
bytes give the same answer on every machine and in a page.

```ayu run
import "std/base64"
import "std/gzip"

pub fn main() with Stdio {
  let data = base64.decode("H4sIAAAAAAAAE8tIzcnJ11FIr8os4AIAhh+CpAwAAAA=").unwrap_or(Bytes.new())
  match gzip.decompress(data, limit: 1024) {
    Ok(read) => print(read.decode_utf8().unwrap_or("").trim())
    Err(why) => print("${why}")
  }
  print("${gzip.decompress(data, limit: 4)}")
  print("${gzip.decompress(data.subbytes(0, 20), limit: 1024)}")
}
```
```output
hello, gzip
Err(the gzip stands for more than 4 bytes)
Err(the gzip ends before its end)
```

### Whole

`gzip.compress(data) -> Bytes` is `data` as gzip: one member, which
`decompress` and every other reader of gzip reads back to `data`.

- The same data is the same gzip, on every machine and every day, from the
same version of Ayu: the header has no time, no name and no system. A
version that compresses better writes other bytes, which read back to the
same data.
- There is no level to choose. It is about as small as `gzip -3` makes it:
100 MB of CSV became 26.3 MB in 1.3 s (zlib: 26.3 MB at level 3 in 0.6 s,
23.7 MB at level 6 in 1.3 s), on an arm64 Mac in a release build. What
does not compress is written as it is, 5 bytes larger for each 16 KiB.
- It takes time in proportion to the data, whatever the data
(`tests/scales.rs`).
- **Not for a secret beside what someone else chose**: compressed
together, they give the secret away to who can see the size (CRIME,
BREACH). Compress them apart, or not at all.

`gzip.decompress(data, limit: n) -> Result[Bytes, gzip.Error]` is what
`data` is the gzip of.

- **`limit` is not optional**, and has no default: more than `limit` bytes
is `TooLarge(limit)`, and no more than `limit` bytes are ever held.
- **All of it is read**: a file may be several members one after another
(`cat a.gz b.gz`), and they are all read, as `gzip -d` reads them. Bytes
after the last member that are not gzip are an error, not ignored.
- **All of it is checked**: a member ends with a CRC-32 and a length, and
both must be those of what was read (`Checksum`); a header's own checksum
is checked where there is one. A file that was cut short is `Truncated` at
every length, never data.
- It takes time in proportion to what is read (`tests/scales.rs`): 100 MB
of CSV, 24 MB as gzip, was read in 0.55 s, where zlib read it in 0.48 s,
on an arm64 Mac in a release build.
- A header's file name, comment, time and extra field are passed over:
they say nothing of the data, and a name out of a file is not a path to
write to.

`gzip.Error` is `NotGzip`, `Truncated`, `Damaged(what)`, `TooLarge(limit)`
or `Checksum`, and of `fold_file`, `File(why)`. Its text says what is wrong
and never has the data in it.

### A piece at a time

For a file that is never whole in memory: `gzip.reader(limit: n)`, then
`r.feed(piece) -> Result[(gzip.Reader, Bytes), gzip.Error]` for each
piece, which gives what could be read of it, and
`r.finish() -> Result[Bytes, gzip.Error]` after the last, an error unless
the last piece ended a member. A piece may end anywhere, and whatever the
pieces, what is read is what `decompress` reads, errors too (`decompress`
is a reader fed all of it). What a reader holds is the last 32 KiB it gave
and the part of a piece it could not read yet: 100 MB of CSV, 24 MB as
gzip, was read in 0.74 s in 33 MB of memory for the whole process, where
`decompress` held 311 MB. `gzip.fold_file(path, init, f, limit: n)` is a
reader over a file's chunks (`fold_chunks`, SPEC §6.1), as `csv.fold_file`
is, and a piece it gives can go on to `csv.reader().feed`; its own error is
`gzip.File(why)`.

- **A member's checksum is checked at its end**, after what it stands for
was given: a fold that acts on each piece has acted when the error comes,
and what it keeps is good only when the fold's answer is `Ok`. (A piece in
which an error is found gives nothing of itself.)
- A header is at most 1 MiB (its name and comment are text for people), so
a reader that waits for the end of one does not wait without end.

Writing: `gzip.writer()`, then `w.write(piece) -> (gzip.Writer, Bytes)`
for each piece of the data, which gives the gzip that can be written so
far, and `w.finish() -> Bytes` after the last. Whatever the pieces, what is
written is what `compress` writes for all of them, byte for byte: a place
is looked at only when the 262 bytes after it are there, and `compress` is
a writer given all of it. A writer keeps the last 32 KiB, and a block's
bytes while it may be written as they are (128 KiB at most).
`gzip.write_file(path, init, next)` is a writer over `write_chunks` (SPEC
§6.1): 100 MB of CSV rows, made a thousand at a time, were written in 1.6 s
in 53 MB of memory for the whole process, where `compress` held 336 MB. A
piece may be of any size: of one byte, 200 KB were written in 0.25 s.

`w.flush() -> (gzip.Writer, Bytes)` gives the gzip of all the data so far,
so that a reader has every byte of it now (zlib's sync flush, Go's
`Flush`): for data that is to arrive as it is made, an event of a stream.
It ends a block and writes an empty one that ends on a byte (5 bytes), so
what is written is no longer what `compress` writes; a copy may still
reach back past it.

A compressed body in std/http: `res.gzipped(req)` and `out.gzipped(req)`.

### DEFLATE as it is

For a format that holds it in a frame of its own (zip):
`gzip.deflate(data) -> Bytes` is what `compress` writes without gzip's
header and checksum, and `gzip.inflate(data, limit: n) -> Result[Bytes,
gzip.Error]` reads it back as `decompress` reads a member, within `limit`;
bytes after its last block are an error. `gzip.crc32(data) -> Int` is the
CRC-32 gzip, zip and PNG check with. `gzip.deflater()` is a `gzip.Writer`
of DEFLATE as it is, a piece at a time: what it writes for all the pieces
is what `deflate` writes for them together. `w.crc32()` is the CRC-32 of
the data a writer has been given so far.

`examples/gzip.ayu` writes and reads back (runs, bytes with nothing to
find, a copy from as far back as one may be), reads what zlib wrote (every
kind of block, a header with everything it may have, members one after
another), and tests each of the above: every length of a file cut short,
and every byte of one changed.

## Types

### Error

```ayu fragment
pub enum Error derives Eq {
  // It does not start as gzip does.
  NotGzip
  // It ends before its end: a file that was cut short.
  Truncated
  // It is gzip that is not written as the format says; the text says where.
  Damaged(String)
  // What it stands for is more than the limit, which this is.
  TooLarge(Int)
  // A checksum or a length is not that of what was read.
  Checksum
  // The file is not read (`fold_file`): it is not there, or it changed
  // while it was read.
  File(String)
}
```

Why bytes are not read as gzip. Its text never has the data in it.

### Reader

```ayu fragment
pub opaque struct Reader
```

What reads gzip a piece at a time: `gzip.reader(limit: n)`, then `feed`
for each piece and `finish` after the last. What it holds is the last 32
KiB it gave (a copy reaches that far back at most) and the part of a
piece it could not read yet (of a symbol, a block's codes or a header),
whatever the size of the whole.

### Writer

```ayu fragment
pub opaque struct Writer
```

`data` as DEFLATE, a piece at a time.

What was read is kept by the three bytes it begins with: `head` is the
last place that began with them (and 1, so that 0 is none), and `prev`,
for each place of the last 32768, the one before it that began so. A
literal is kept as its byte, a copy as `back * 512 + length`. Places are
counted from the start of the data; `data` holds the bytes from `base`.

A place is looked at only when the 262 bytes after it are known, or all of
them are (the longest copy, and the three bytes after its last place): so
what is written does not depend on where the pieces end.

## Traits implemented

- `impl Show for Error`

## Functions

### decompress

```ayu fragment
fn gzip.decompress(data: Bytes, *, limit: Int) -> Result[Bytes, gzip.Error] requires limit >= 0
```

Requires `limit >= 0`.

What `data` is the gzip of: every member of it, one after another. It is
at most `limit` bytes, or the error is `TooLarge`. (It is a reader fed
all of it at once.)

### inflate

```ayu fragment
fn gzip.inflate(data: Bytes, *, limit: Int) -> Result[Bytes, gzip.Error] requires limit >= 0
```

Requires `limit >= 0`.

DEFLATE as it is (RFC 1951): what `data` stands for, read as
`decompress` reads a member's, without gzip's header before it and
checksum after it. It is for a format that holds DEFLATE in its own
frame, zip's: that format says how long `data` is and checks what it
stands for. Bytes after the last block are an error.

### deflate

```ayu fragment
fn gzip.deflate(data: Bytes) -> Bytes
```

`data` as DEFLATE as it is: what `compress` writes, without the header
and the checksum, for `inflate` and every reader of RFC 1951.

### deflater

```ayu fragment
fn gzip.deflater() -> gzip.Writer
```

A writer of DEFLATE as it is (`deflate`), a piece at a time: for a
format that frames it itself, as zip does. Whatever the pieces, what it
writes is what `deflate` writes for all of them together.

### crc32

```ayu fragment
fn gzip.crc32(data: Bytes) -> Int
```

The CRC-32 of `data`, as gzip, zip and PNG check what they hold with.

### reader

```ayu fragment
fn gzip.reader(*, limit: Int) -> gzip.Reader requires limit >= 0
```

Requires `limit >= 0`.

A reader of gzip that gives at most `limit` bytes, all its pieces
together: more is `TooLarge`.

### Reader.feed

```ayu fragment
fn gzip.Reader.feed(self: gzip.Reader, chunk: Bytes) -> Result[(gzip.Reader, Bytes), gzip.Error]
```

The reader after `chunk`, and the bytes it stands for that could be
read. A piece may end anywhere: in a header, in a code, in a checksum.
A member's checksum is checked at its end, so what was given before is
given whatever it says: a fold that keeps what it is given keeps it
only when all of it has been read.

### Reader.finish

```ayu fragment
fn gzip.Reader.finish(self: gzip.Reader) -> Result[Bytes, gzip.Error]
```

The end: an error unless the last piece ended a member, and what is
left to give (nothing, when every piece was fed).

### fold_file

```ayu fragment
fn gzip.fold_file[S](path: String, init: S, f: fn(S, Bytes) -> Step[S] with e, *, limit: Int) -> Result[S, gzip.Error] with Fs, e requires limit >= 0
```

Needs `Fs` and `e`.

Requires `limit >= 0`.

Folds `f` over what the gzip file at `path` stands for, a piece at a time
as it is read (`fold_chunks`, SPEC §6.1): `f` is given the state so far
and a piece, and says `Continue(state)` or `Stop(state)`. What is held is
a chunk of the file, what it stands for, and the last 32 KiB, whatever the
file's size. As `feed`, a member's checksum is checked at its end, after
`f` was given what it stands for; an error then is the fold's.

### compress

```ayu fragment
fn gzip.compress(data: Bytes) -> Bytes
```

`data` as gzip: one member, which `decompress` and every other reader of
gzip reads back to `data`. The same bytes are always written for the same
data: the header has no time, name or system in it.

### writer

```ayu fragment
fn gzip.writer() -> gzip.Writer
```

A writer of gzip: `write` for each piece of the data, and `finish` after
the last. Whatever the pieces, what it writes is what `compress` writes
for all of them together.

### Writer.write

```ayu fragment
fn gzip.Writer.write(self: gzip.Writer, data: Bytes) -> (gzip.Writer, Bytes)
```

The writer after `data`, and the bytes of gzip that can be written so
far: a few hundred bytes of the data at least are held until more
comes, and a block is written when it is whole.

### Writer.flush

```ayu fragment
fn gzip.Writer.flush(self: gzip.Writer) -> (gzip.Writer, Bytes)
```

The writer, and the gzip of all the data so far that it held: what a
reader needs to read every byte written until now, as zlib's sync flush
and Go's `Flush` give, for data that is to arrive as it is made (a
response in pieces). Each costs some bytes (5, and a block's codes),
and a copy goes on reaching back past it.

### Writer.finish

```ayu fragment
fn gzip.Writer.finish(self: gzip.Writer) -> Bytes
```

The rest of the gzip: the last block, its checksum and its length.

### Writer.crc32

```ayu fragment
fn gzip.Writer.crc32(self: gzip.Writer) -> Int
```

The CRC-32 of all the data written so far, as `crc32` gives it.

### write_file

```ayu fragment
fn gzip.write_file[S](path: String, init: S, next: fn(S) -> Option[(Bytes, S)] with e) -> Result[(), String] with Fs, e
```

Needs `Fs` and `e`.

Writes the gzip of the data `next` gives, a piece at a time until `None`,
to the file at `path` (`write_chunks`, SPEC §6.1): what is held is a
piece, what the writer keeps (some 200 KiB), and what it writes of it,
whatever the size of the whole. The file is what `compress` writes for
all the pieces together.
