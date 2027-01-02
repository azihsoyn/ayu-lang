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
| [jq](jq) | A part of jq: each JSON value of the input through a filter of paths, `select` and objects | `jq` |

## wc

```sh
ayu run x-cli/wc/main.ayu -- SPEC.md README.md
ayu run x-cli/wc/main.ayu -- -l SPEC.md
```

`-l` the newlines, `-w` the words, `-c` the bytes, `-m` the characters (of UTF-8); with
none of them, lines, words and bytes. A word is a run of bytes that are not a space, a tab
or the end of a line (the white space of ASCII: a no-break space is part of a word). One
number alone is written as it is; several are in columns as wide as the largest of them.

On a 47 MB log of 500,000 lines (an Apple M-series laptop, the best of 21 runs each, the
executable of `ayu build --exe --release` with an `ayu-runner` beside `ayu`, SPEC §12.9;
the counts are equal):

| | this | BSD `wc` (macOS) | GNU `wc` 9.12 |
| --- | --- | --- | --- |
| lines, words and bytes | 22 ms | 59 ms | 61 ms |
| `-l` | 14 ms | 34 ms | 13 ms |
| `-w` | 19 ms | 59 ms | 61 ms |
| `-c` | 11 ms | 7 ms | 7 ms |
| `-m` | 17 ms | 133 ms | 60 ms |

An executable that does nothing takes about 3 ms more to start than one written in C
(9 ms against 6.5 here),
which is in each of these. It looks at 64 bytes at a time (`Bytes.mask_at` and
`Bytes.count`).

## jq

```sh
ayu run x-cli/jq/main.ayu -- -r .level events.ndjson
ayu run x-cli/jq/main.ayu -- -c 'select(.status >= 400) | {id, level, ms}' events.ndjson
ayu run x-cli/jq/main.ayu -- '.[] | select(.level == "ERROR") | .user' array.json
```

A filter is stages joined by `|`:

| Stage | What comes out |
| --- | --- |
| `.` | the value |
| `.a.b` | a field of an object, and a field of that; `null` where there is none |
| `.[]`, `.a[]` | each item of an array, or each value of an object |
| `select(.a >= 1)` | the value, if the comparison holds: `==`, `!=`, `<`, `<=`, `>`, `>=` of a path and a number, a string, `true`, `false` or `null`, in jq's order of kinds |
| `{a, b: .c.d}` | an object of those fields |

`-r` writes a string as its text, `-c` each value on one line; else a value is indented
as jq writes it. The input is a value a line, read as the file is read, or one value in
the whole file. The rest of jq is not here: no `,`, no arithmetic, no functions, no
`.[0]`. A number written with an exponent, or an integer of more than 64 bits, is
written as std/json writes it (`1000.0` where jq 1.7 keeps `1E+3`).

On 100,000 records (22 MB), a value a line (`events.ndjson`) and as one array
(`array.json`), against jq 1.7.1 (an Apple M-series laptop, the best of 9 runs, the
executable of `ayu build --exe --release`; the outputs are equal byte for byte):

| | this | jq |
| --- | --- | --- |
| `-r .level` | 46 ms | 235 ms |
| `-c 'select(.status >= 400) \| {id, level, ms}'` | 52 ms | 265 ms |
| `-r '.[] \| select(.status >= 500) \| .id'` (the array) | 71 ms | 294 ms |
| `-c .` | 61 ms | 571 ms |
| `.` | 91 ms | 638 ms |

A line is read with `json.index_bytes` (`json.Doc`), which makes no tree of it: a path is followed in the text, and only what is
written out becomes a `json.Value`. So a filter that takes a field or two does less than
one that writes the whole value (`.`). With `-c`, a value that is already written as
it would be is copied from the input (`Doc.write`).
