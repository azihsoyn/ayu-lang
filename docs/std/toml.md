<!-- Made by `ayu docs` from src/std/toml; edit the `///` comments there. -->

# std/toml

std/toml: reading TOML (SPEC §13.6).

```ayu fragment
import "std/toml"

let settings: Settings = toml.read(text)?      // the type says what to read
let v: json.Value = toml.parse(text)?          // or the value, as it is
```

TOML is read as the value `std/json` reads JSON as: a table is an object,
with its keys in the order they were written, and an array is an array. A
type is read from it as from JSON, so `derives FromJson` is what reads a
type from TOML too, and an error says where the value did not fit
(`db.pool: expected an Int`).

It is TOML 1.1: an inline table may be written on several lines, with
comments and a comma after its last key; `\e` and `\xHH` are escapes; and
a time may leave out its seconds. A date or a time is read as the text it
is written as (`1979-05-27T07:32:00Z`), with `:00` where the seconds
were left out: a `String` field takes it, and a `Time` one an offset
date and time written with a `T`.

Text that is not TOML is reported with its line and column, and not with
what is written there: settings may hold a secret.

## Functions

### read

```ayu fragment
fn toml.read[T: json.FromJson](source: String) -> Result[T, json.Error]
```

Reads TOML text as a `T`.

### write

```ayu fragment
fn toml.write[T: json.ToJson](x: T) -> Result[String, json.Error]
```

`x` as TOML, which `read` reads back as `x`. A struct is a table: its
fields that are values first (`key = value`), then each field that is a
struct under its header (`[database]`), and each list of structs as an
array of tables (`[[authors]]`). TOML is a table at the top and has no
null, so it is an error for a value that is not a struct, and for a
`None` in a list; a field that is `None` is left out, which reads back as
`None`.

### parse

```ayu fragment
fn toml.parse(source: String) -> Result[json.Value, json.Error]
```

Reads TOML text as a `json.Value`: the object its top table is.
