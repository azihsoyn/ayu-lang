# x-cli

Command-line programs written in Ayu, each like one a system already has. They are not
part of the language, as [x](../x) is not: `ayu` knows nothing of them, and they are not
in `SPEC.md`.

- Each is a program of its own directory: `ayu run x-cli/wc/main.ayu -- SPEC.md`, or one
  executable with `ayu build x-cli/wc/main.ayu --exe -o wc`.
- Each is compared with the program it is like, on the same input, and a time is given
  only where both wrote the same answer.
- CI formats, lints and tests them.

| Program | What it does | Like |
| --- | --- | --- |
| [wc](wc) | The lines, words, bytes and characters of files, or of standard input | `wc` |

## wc

```sh
ayu run x-cli/wc/main.ayu -- SPEC.md README.md
ayu run x-cli/wc/main.ayu -- -l SPEC.md
```

`-l` the newlines, `-w` the words, `-c` the bytes, `-m` the characters (of UTF-8); with
none of them, lines, words and bytes. A word is a run of bytes that are not a space, a tab
or the end of a line (the white space of ASCII: a no-break space is part of a word). One
number alone is written as it is; several are in columns as wide as the largest of them.

On a 47 MB log of 500,000 lines (an Apple M-series laptop, the best of 9 runs each, the
executable of `ayu build --exe --release`; the counts are equal):

| | this | BSD `wc` (macOS) | GNU `wc` 9.12 |
| --- | --- | --- | --- |
| lines, words and bytes | 65 ms | 58 ms | 65 ms |
| `-l` | 27 ms | 38 ms | 14 ms |
| `-w` | 63 ms | 60 ms | 63 ms |
| `-c` | 14 ms | 7 ms | 8 ms |
| `-m` | 61 ms | 137 ms | 64 ms |

An executable that does nothing takes about 4 ms more to start than one written in C,
which is in each of these. `-l` counts the newlines eight bytes at a time
(`Bytes.count`), where GNU's reads more at a time than that.
