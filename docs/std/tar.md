<!-- Made by `ayu docs` from src/std/tar; edit the `///` comments there. -->

# std/tar

std/tar: the files of a tar archive, read and written (POSIX.1-2001's
ustar and pax formats; SPEC §13.6), for a backup or a release as one file
and an upload of many at once. It is pure, and written in Ayu. A tar is
not compressed, so its files are never more than its own bytes; a
`.tar.gz` is std/gzip's around it, and the limit is gzip's.

```ayu run
import "std/gzip"
import "std/tar"

pub fn main() with Stdio {
  let files = [("config/app.toml", "port = 8080\n".to_bytes()), ("data/鮎.csv", "name\nAda\n".to_bytes())]
  match tar.write(files) {
    Ok(archive) => {
      let upload = gzip.compress(archive)
      match gzip.decompress(upload, limit: 1048576) {
        Ok(unpacked) => print("${tar.read(unpacked)}")
        Err(e) => print("${e}")
      }
    }
    Err(e) => print("${e}")
  }
  print("${tar.write([("/etc/passwd", Bytes.new())])}")
}
```
```output
Ok([tar.File(config/app.toml, 12 bytes), tar.File(data/鮎.csv, 9 bytes)])
Err(refused: the name of file 1 is from the root)
```

`tar.read(data) -> Result[Array[tar.File], tar.Error]` is the files of the
archive, in their order; a `tar.File` is a `name` and its `bytes`, as
std/zip's. A folder is not given.

**A name stays in the folder it is unpacked in**, by std/zip's rules: a
name from the root, with a part that is `..`, `.` or empty, with a
backslash, a colon or a control character, the same file twice, a file
and a folder of one name, and a file in what is a file, are `Refused`. A
leading `./` is dropped, since `tar -C dir .` writes one before every
name, and the `./` it writes for the folder itself is no entry. A folder
may be listed twice (a tar adds one again with the files put in it
later). A symbolic link, a hard link, a device, a FIFO and a sparse file
are `Refused`, not read as files.

**A tar is read one way.** Every header's checksum must be its own; a
size or a pax record not written as the format says, a long name both
from pax and from GNU's `L`, two pax headers for one entry, an extended
header with no entry after it, and anything but zeros after the end are
`Damaged`. A name that is not UTF-8 is `Refused`. Long names from pax and
GNU, and GNU's sizes past 8 GiB (in base 256), are read; a global header
is let be when it says nothing of a file (`git archive` writes one with
the commit), and `Refused` when it names one.

`tar.write(files) -> Result[Bytes, tar.Error]` writes each `(name, bytes)`
in that order, a name refused as `read` refuses it (and one that ends with
`/` or starts with `./`). **The same files are always the same tar**:
ustar headers of mode 0644, owner 0 with no owner's name, at time 0; a
name too long for ustar's 100 bytes and prefix of 155 goes in a pax
header; the end is two blocks of zeros, padded no further. A file of 8 GiB
or more is `Refused`.

`tar.Error` is `NotTar`, `Damaged(what)` or `Refused(why)`. It names an
entry by its number from 1, never by its name: a name in an upload is
someone's text.

`examples/tar.ayu` tests each of the above. Tars written by macOS's
`bsdtar` (ustar, pax, with `./` and with its `._` files of attributes,
which are files) and by `git archive` read the same as `tar -t` lists
them, and what is written is listed and unpacked by `bsdtar` to the files
given.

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
  // It is not a tar: its first block is not a header.
  NotTar
  // It is a tar that is not written as the format says; the text says where.
  Damaged(String)
  // It is a tar, or files, that are not read or written here; the text
  // says why.
  Refused(String)
}
```

Why bytes are not read as a tar, or files are not written as one.

## Traits implemented

- `impl Show for File`
- `impl Show for Error`

## Functions

### read

```ayu fragment
fn tar.read(data: Bytes) -> Result[Array[tar.File], tar.Error]
```

The files of the tar `data`, in their order.

### write

```ayu fragment
fn tar.write(files: Array[(String, Bytes)]) -> Result[Bytes, tar.Error]
```

A tar of `files`, each a name and what it holds, in that order. A name is
refused as `read` refuses it, and so is one that ends with `/`: a folder
is there by the files in it. A file of 8 GiB or more is refused.
