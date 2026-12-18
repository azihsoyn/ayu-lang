<!-- Made by `ayu docs` from src/std/toml; edit the `///` comments there. -->

# std/toml

std/toml: reading and writing TOML, as the value std/json reads JSON as
(SPEC §13.6). It is pure.

```ayu
import "std/json"
import "std/toml"

struct Settings derives FromJson { port: Int }

fn load(text: String) -> Result[(Settings, json.Value), json.Error] {
  let settings: Settings = toml.read(text)?   // the type asked for says what to read
  let v: json.Value = toml.parse(text)?       // or the value, as it is
  Ok((settings, v))
}
```

A table is an object, with its keys in the order they were written, and an
array is an array, so a type's `FromJson` (`derives FromJson`) reads it
from TOML too. An error says where the value did not fit, as for JSON:
`db.pool: expected an Int`.

It is TOML 1.1 (2025): tables and arrays of tables (`[a.b]`, `[[a]]`),
dotted and quoted keys, inline tables, the four kinds of string, numbers in
four bases with `_`, `inf` and `nan`. What TOML refuses is refused: a key
set twice, a table written twice, adding to what was written inline. What
1.1 added: an inline table on several lines, with comments and a comma
after its last key (a key and its value are still on one line); the
escapes `\e` and `\xHH` (a character up to U+00FF, not a byte); and a time
without its seconds (`07:32`), which are `:00`.

**A date or a time is the text it is written as** (`1979-05-27T07:32:00Z`),
after it is checked to be one, with `:00` where its seconds were left out:
a `String` field takes it, and a `Time` field an offset date and time
written with a `T`. A day that there is not (`2026-02-30`, `2025-02-29`)
is an error.

Tables, arrays and inline tables nest at most 200 deep, a key of several
names (`a.b.c`) and a header (`[a.b.c]`) counting one for each name: deeper
is an error. A file is read in time in proportion to its length, however
many keys a table has. A whole number that no `Int` holds is an error, in
any base, and is not rounded to a `Float`. A byte order mark at the start
of a file is passed over.

Text that is not TOML is reported with its line and column, and never with
what is written there (a key that is set twice is named; its value is
not): settings may hold a secret.

**`toml.write(x)` writes a struct as TOML** that reads back as it, and
gives a `Result[String, json.Error]`: TOML cannot say every value.

```toml
name = "reel"
keywords = ["fishing", "line"]

[[authors]]
name = "Ayu"

[build]
jobs = 4
```

- A field that is a value is `key = value`; one that is a struct is under
its header (`[build]`), and a list of structs is an array of tables
(`[[authors]]`). The values of a table are written before the tables in
it, whatever the order of the fields, since a key after a header is the
header's. A list that is not all structs is on one line, with a struct in
it written inline (`[1, { a = 1 }]`).
- TOML has no null: a field that is `None` is left out, which reads back as
`None`; a `None` in a list is an error that says where (`a.b[1]`). It is a
table at the top: a value that is not a struct is an error.
- A text is always in quotes, on one line, with `"`, `\` and what is not
seen written with a `\` (`\n`, `\u007f`), so none is read as a number, a
Bool or a date. A key is as it is if it is letters, digits, `_` and `-`,
and in quotes otherwise: `"a.b"` is one key.
- A NaN and the infinities are `nan`, `inf` and `-inf`, which this reader
gives as `null` (JSON has none of them), so they do not read back as a
`Float`.
- Not written: comments, dates as dates (a date is the text it was read
as, and is written in quotes), and what was read is not written back as it
was.

`examples/toml.ayu` tests what writing TOML has done to other readers.

## Functions

### read

```ayu fragment
fn toml.read[T: json.FromJson](source: String) -> Result[T, json.Error]
```

Reads TOML text as a `T`.

### write

```ayu fragment
fn toml.write[T: json.ToJson + PIIFree](x: T) -> Result[String, json.Error]
```

`x` as TOML, which `read` reads back as `x`. A struct is a table: its
fields that are values first (`key = value`), then each field that is a
struct under its header (`[database]`), and each list of structs as an
array of tables (`[[authors]]`). TOML is a table at the top and has no
null, so it is an error for a value that is not a struct, and for a
`None` in a list; a field that is `None` is left out, which reads back as
`None`. A type that holds a `PII` is a type error without `json.exposed`.

### parse

```ayu fragment
fn toml.parse(source: String) -> Result[json.Value, json.Error]
```

Reads TOML text as a `json.Value`: the object its top table is.
