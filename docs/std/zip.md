<!-- Made by `ayu docs` from src/std/zip; edit the `///` comments there. -->

# std/zip

std/zip: the files of a zip archive, read and written (PKWARE's APPNOTE;
SPEC §13.6), for an export of several files as one download and an upload
of many at once. It is pure, and written in Ayu; its DEFLATE is std/gzip's.

```ayu run
import "std/zip"

pub fn main() with Stdio {
  let files = [("customers.csv", "name,seats\r\nAda,36\r\n".to_bytes()), ("notes/readme.txt", "hello".to_bytes())]
  match zip.write(files) {
    Ok(archive) => {
      match zip.read(archive, limit: 1048576) {
        Ok(read) => {
          for f in read {
            print("${f.name}: ${f.bytes.len()} bytes")
          }
        }
        Err(e) => print("${e}")
      }
      print("${zip.read(archive, limit: 10)}")
    }
    Err(e) => print("${e}")
  }
  print("${zip.write([("../etc/passwd", Bytes.new())])}")
}
```
```output
customers.csv: 20 bytes
notes/readme.txt: 5 bytes
Err(the zip stands for more than 10 bytes)
Err(refused: the name of file 1 has a part that is . or ..)
```

### Reading

`zip.read(data, limit: n) -> Result[Array[zip.File], zip.Error]` is the
files of the archive, in the order of its directory; a `zip.File` is a
`name` (a path with `/` between its parts) and its `bytes`. A folder is
there by the files in it, and is not given.

- **`limit` is not optional**: the most all the files may be together is
said, and more is `TooLarge(limit)`, found before the file that would pass
it is unpacked. Entries that share their bytes (the bomb that is a zip of
overlapping files) are `Damaged`.
- **A name stays in the folder it is unpacked in**: a name from the root,
with a part that is `..`, `.` or empty, with a backslash, a colon (a drive,
or a stream on Windows) or a control character, the same name twice, a
file and a folder of one name, and a file in what is a file, are
`Refused`. A symbolic link is refused, not read as a file.
- **A zip is read one way.** What the directory at the end says of an entry
and what its own header says must agree, and its size and CRC-32 must be
those of what it holds. The directory is just before its end, so an
archive with bytes before it (a self-extracting program) is `Damaged`. An
encrypted entry, a method other than DEFLATE or none, and an archive in
parts are `Refused`. Zip64 (past 4 GiB, or 65,535 entries) is read, and so
is a zip written as it was made (sizes after each entry).
- A name that is not UTF-8 is `Refused` (a zip made on Japanese Windows may
hold its names in Shift_JIS, unmarked).

### Writing

`zip.write(files) -> Result[Bytes, zip.Error]` writes each `(name, bytes)`
in that order, a name refused as `read` refuses it (and one that ends with
`/`). **The same files are always the same zip**: names as UTF-8 (flag 11),
every file at the format's first time (1980-01-01), as a file of mode 0644,
and DEFLATE where that is smaller, the bytes as they are where not. Zip64
is not written: past 4 GiB, or of 65,535 files, is `Refused`.

**A piece at a time**, for an export that is not whole in memory:
`zip.writer()` is a `zip.Writer`. `w.file(name)` ends the file before, if
any, and begins one; `w.write(data)` adds to what it holds; `w.finish()`
ends the last and writes the directory. Each gives the bytes of the zip
that are ready (`Result[(zip.Writer, Bytes), zip.Error]`, and
`Result[Bytes, zip.Error]` from `finish`), to send (`out.stream`, std/http)
or write (`write_chunks`, SPEC §6.1) in order.

- A name is refused as `write` refuses it, when its file is begun. `write`
before any `file` is `Refused`.
- Every file is DEFLATE (`gzip.deflater()`), with its CRC-32 and sizes after
it (flag 3), since they are known only at its end. The same names and bytes
are the same zip, however they come in pieces; it is not what `zip.write`
writes, which chooses for each file whether it is smaller stored.
- It holds DEFLATE's window and block (some 200 KiB), and some 50 bytes and
the name of each file for the directory: 106 MB of CSV rows, made a
thousand at a time and written by `write_chunks`, took 1.6 s in 51 MB of
memory for the whole process.
- A zip or a file that comes to 4 GiB, or a file begun past 65,534, is
`Refused` when it does.

An export streamed from a server:

```ayu
import "std/http"
import "std/zip"
import "std/csv"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

// Where the export is: the writer, the next row, and bytes not sent yet.
struct At {
  w: zip.Writer
  row: Int
  ready: Bytes
}

fn page(at: Option[At]) -> http.Piece[Option[At]] = match at {
  None => http.End
  Some(a) => if a.row >= 1000 {
    match a.w.finish() {
      Ok(rest) => http.More(a.ready.concat(rest), None)
      Err(e) => http.Fail(e.to_string())
    }
  } else {
    match a.w.write(csv.record(["${a.row}", "a customer"]).to_bytes()) {
      Ok((w, b)) => http.More(a.ready.concat(b), Some(At { w: w, row: a.row + 1, ready: Bytes.new() }))
      Err(e) => http.Fail(e.to_string())
    }
  }
}

fn export(req: http.Request, body: http.Incoming) -> http.Response with Net {
  let out = body.reply()
  match zip.writer().file("customers.csv") {
    Ok((w, head)) => {
      let start = Some(At { w: w, row: 0, ready: head })
      out.stream(http.empty(200).with_header("Content-Type", "application/zip"), start, page, within: Duration.s(300))
    }
    Err(e) => out.send(http.text(500, "${e}\n"))
  }
}

pub fn main() with Net, Spawn {
  let _ = http.server().run_streaming(app, ["GET /export"], export)
}
```

`zip.Error` is `NotZip`, `Damaged(what)`, `TooLarge(limit)` or
`Refused(why)`. It names an entry by its number from 1, never by its name,
and never has what it holds: a name in an upload is someone's text.

`examples/zip.ayu` tests each of the above. Zips written by Info-ZIP's
`zip` (stored, DEFLATE, zip64, written as made, with folders) and by
macOS's `ditto` read the same as `unzip -v` lists them, and what is written
is unpacked by `unzip` and `ditto` to the files given.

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

A `Writer` with nothing written yet: begin its first file with `file(name)`.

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
