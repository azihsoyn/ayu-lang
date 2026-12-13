<!-- Made by `ayu docs` from src/std/gzip; edit the `///` comments there. -->

# std/gzip

std/gzip: writing gzip, and reading what gzip wrote (RFC 1952, and
DEFLATE, RFC 1951; SPEC §13.6).

```ayu fragment
import "std/gzip"

gzip.compress(data)                      // Bytes
gzip.decompress(data, limit: 10485760)   // Result[Bytes, gzip.Error]
```

and a piece at a time, for a file that is never whole in memory:
`gzip.reader`, `gzip.fold_file`, `gzip.writer`, `gzip.write_file`.

It is pure, and written in Ayu: the same bytes give the same answer on
every machine and in a page.

**`limit` is not optional.** A few bytes of gzip can stand for gigabytes
(a kilobyte of zeros a thousand times over is still a kilobyte), so what
reads gzip from someone else says the most it will take: more is
`TooLarge`, and no more than `limit` bytes are ever held.

**All of it is read, and checked.** A file may be several gzip members one
after another (`cat a.gz b.gz`), and they are all read, as `gzip -d` does:
a reader that stops after the first gives a part of the data as if it were
the whole. Each member ends with a checksum and a length, and both must be
those of what was read: a file that was cut short, or changed, is an
error and never data. Bytes after the last member that are not gzip are
an error too.

**What is written is the same every time.** The header has no time, no
name and no system, so the same data is the same gzip, from the same
version of Ayu: a file can be compared with the one written before, and a
recording of a run replays. (A version that compresses better writes other
bytes, which read back to the same data.)
There is one way of compressing and no level to choose: about as small as
`gzip -3` makes it.

**Not for a secret beside what someone else chose.** How small data
becomes tells what repeats in it: a response that holds a secret and text
its reader sent, compressed together, gives the secret away a byte at a
time to who can see its size (CRIME, BREACH). Compress them apart, or not
at all.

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
