<!-- Made by `ayu docs` from src/std/tar; edit the `///` comments there. -->

# std/tar

std/tar: the files of a tar archive, read and written (POSIX.1-2001's
ustar and pax formats; SPEC §13.6).

```ayu fragment
import "std/tar"

tar.read(data)                                    // Result[Array[tar.File], tar.Error]
tar.write([("users.csv", a), ("orders.csv", b)])  // Result[Bytes, tar.Error]
```

It is pure, and written in Ayu. A tar is not compressed, so its files are
never more than its own bytes; a `.tar.gz` is std/gzip's around it,
`tar.read(gzip.decompress(data, limit: n)?)`, and the limit is gzip's.

**A file's name stays in the folder it is unpacked in.** A name from the
root (`/etc/passwd`), with a part that is `..`, `.` or empty, with a
backslash, a colon (a drive or a stream on Windows) or a control
character, and a file whose name is that of another file or of a folder,
are refused, as std/zip refuses them. A leading `./` is dropped, since
`tar -C dir .` writes one before every name, and the `./` it writes for
the folder itself is no entry. A symbolic link, a hard link, a device and
a FIFO are refused, not read as files; a folder is not given as a file.

**A tar is read one way.** Every header's checksum must be its own; a
size or a pax record not written as the format says is an error, and so
is an entry with a long name both from pax and from GNU's `L`, an
extended header with no entry after it, and anything but zeros after the
end. A sparse file, and a global header that names a file, are refused.
A name that is not UTF-8 is refused.

**The same files are always the same tar.** Each file is a ustar header
of mode 0644, owner 0 with no owner's name, at time 0, then its bytes; a
name too long for ustar's 100 bytes and prefix of 155 goes in a pax
header. The end is two blocks of zeros, and nothing pads it further.

An error says which entry by its number (from 1), never its name or what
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
