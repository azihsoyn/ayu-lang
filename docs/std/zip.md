<!-- Made by `ayu docs` from src/std/zip; edit the `///` comments there. -->

# std/zip

std/zip: the files of a zip archive, read and written (PKWARE's
APPNOTE; SPEC §13.6).

```ayu fragment
import "std/zip"

zip.read(data, limit: 104857600)                  // Result[Array[zip.File], zip.Error]
zip.write([("users.csv", a), ("orders.csv", b)])  // Result[Bytes, zip.Error]
```

It is pure, and written in Ayu; its DEFLATE is std/gzip's.

**`limit` is not optional.** A few kilobytes of zip can stand for
gigabytes (a "zip bomb"), so a program that reads a zip from someone else
says the most all its files may be together: more is `TooLarge`, found
before the file that would pass it is unpacked. Files that share their
bytes (the bomb that is a zip of overlapping files) are `Damaged`.

**A file's name stays in the folder it is unpacked in.** A name from the
root (`/etc/passwd`), with a part that is `..` or `.`, with a backslash,
a colon (a drive or a stream on Windows) or a control character, and a
file whose name is that of another file or of a folder, are refused: a
program that writes each file under a folder by its name writes it there
and nowhere else. A folder is not given as a file, and a symbolic link is
refused, not read as a file.

**A zip is read one way.** What its directory (at the end) says of a file
and what the file's own header says must agree, as must its size and
checksum: an archive two readers would read differently is an error. An
encrypted file, a method other than DEFLATE or none, an archive in parts,
and a name that is not UTF-8 (a zip of Japanese Windows may hold names in
Shift_JIS) are refused. Zip64, for an archive past 4 GiB or of 65,535
files, is read.

**The same files are always the same zip.** Names are written as UTF-8,
every file has the same time (the format's first day, 1980-01-01), and
each is DEFLATE where that is smaller and as it is where not. Zip64 is not
written: past 4 GiB, or of 65,535 files, is an error.

An error says which file by its number (from 1), never its name or what
it holds: a name in an upload is someone's text.

## Types

### File

```ayu fragment
pub struct File derives Eq {
  name: String
  bytes: Bytes
}
```

A file of an archive: its name, a path with `/` between its parts, and
what it holds.

### Error

```ayu fragment
pub enum Error derives Eq {
  // It is not a zip: there is no end of a zip's directory at its end.
  NotZip
  // It is a zip that is not written as the format says; the text says where.
  Damaged(String)
  // What its files stand for is more than the limit, which this is.
  TooLarge(Int)
  // It is a zip, or files, that are not read or written here; the text
  // says why.
  Refused(String)
}
```

Why bytes are not read as a zip, or files are not written as one.

### Writer

```ayu fragment
pub opaque struct Writer
```

A writer of a zip a piece at a time, for an export that is not whole in
memory: `file(name)` begins a file (ending the one before), `write(data)`
adds to what it holds, and `finish()` ends the last and writes the
directory. Each gives the bytes of the zip that are ready, to be sent or
written in order. It holds DEFLATE's window and block (`gzip.deflater`,
some 200 KiB) and some 50 bytes and the name of each file for the
directory, whatever the files hold.

Every file is DEFLATE, with its CRC-32 and sizes after it (flag 3), since
they are known only at its end. Names are refused as `write` refuses
them, when the file is begun. The same names and the same bytes in them
are the same zip, however they come in pieces; it is not what `write`
writes, which stores a file as it is where that is smaller. Zip64 is not
written: past 4 GiB, or of 65,535 files, is `Refused`.

## Traits implemented

- `impl Show for File`
- `impl Show for Error`

## Functions

### read

```ayu fragment
fn zip.read(data: Bytes, *, limit: Int) -> Result[Array[zip.File], zip.Error] requires limit >= 0
```

Requires `limit >= 0`.

The files of the zip `data`, in the order of its directory: at most
`limit` bytes together, or the error is `TooLarge`.

### write

```ayu fragment
fn zip.write(files: Array[(String, Bytes)]) -> Result[Bytes, zip.Error]
```

A zip of `files`, each a name and what it holds, in that order. A name is
refused as `read` refuses it, and so is one that ends with `/`: a folder
is there by the files in it.

### writer

```ayu fragment
fn zip.writer() -> zip.Writer
```

### Writer.file

```ayu fragment
fn zip.Writer.file(self: zip.Writer, name: String) -> Result[(zip.Writer, Bytes), zip.Error]
```

Ends the file before, if there is one, and begins one of `name`, a path
with `/` between its parts.

### Writer.write

```ayu fragment
fn zip.Writer.write(self: zip.Writer, data: Bytes) -> Result[(zip.Writer, Bytes), zip.Error]
```

Adds `data` to what the file begun holds.

### Writer.finish

```ayu fragment
fn zip.Writer.finish(self: zip.Writer) -> Result[Bytes, zip.Error]
```

Ends the last file, and writes the directory and its end.

### Writer.within

```ayu fragment
fn zip.Writer.within(self: zip.Writer) -> Result[(), zip.Error]
```

An error if the zip has come to 4 GiB, or the file to as much.

### Writer.end_file

```ayu fragment
fn zip.Writer.end_file(self: zip.Writer) -> Result[(zip.Writer, Bytes), zip.Error]
```

The writer with no file begun, and the bytes that end the one that was:
the rest of its DEFLATE, then its CRC-32 and sizes. Its entry goes into
the directory.
