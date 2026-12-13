<!-- Made by `ayu docs` from src/std/yaml; edit the `///` comments there. -->

# std/yaml

std/yaml: reading YAML (SPEC §13.6).

```ayu fragment
import "std/yaml"

let settings: Settings = yaml.read(text)?      // the type says what to read
let v: json.Value = yaml.parse(text)?          // or the value, as it is
```

YAML is read as the value `std/json` reads JSON as, and a type is read
from it as from JSON: `derives FromJson` reads a type from YAML too.

The type says what a value written without quotes is. `version: 1.10` is
the text `1.10` for a `String` field and a number for a `Float`, and
`country: NO` is text for a `String` field and `false` for a `Bool`: `yes`,
`no`, `on` and `off` are a `Bool` where the field is one, and text
anywhere else. Without a type (`yaml.parse`), a value is what YAML 1.2
says: `1.10` is a number, and `NO` is text.

It reads the YAML that settings are written in: mappings and sequences in
blocks and between brackets, the three kinds of string, `|` and `>`
blocks, comments, and a value with a name that is written once and read
again: anchors and aliases (`&a`, `*a`) and merge keys (`<<: *a`). What
it does not read is an error, never read as something else: tags
(`!!str`), keys that are not text (`? [a, b]`), and a second document.

Text that is not YAML is reported with its line and column, and not with
what is written there: settings may hold a secret.

## Types

### Document

```ayu fragment
pub opaque struct Document
```

YAML that has been read, and not yet as a type: its value, and what else
each value written without quotes may be.

## Functions

### read

```ayu fragment
fn yaml.read[T: json.FromJson](source: String) -> Result[T, json.Error]
```

Reads YAML text as a `T`.

### write

```ayu fragment
fn yaml.write[T: json.ToJson](x: T) -> String
```

`x` as YAML: what `read` reads back as `x`, whatever reads it. A struct
is a mapping with its fields in their order, a list is a sequence under
its key, and a text that a reader could take for something else (`no`,
`1.10`, `2026-12-06`, `a: b`, ``) is in quotes.

### parse

```ayu fragment
fn yaml.parse(source: String) -> Result[json.Value, json.Error]
```

Reads YAML text as a `json.Value`, each value written without quotes as
what YAML 1.2 says it is.

### read_document

```ayu fragment
fn yaml.read_document[T](d: yaml.Document, read: fn(json.Value) -> Result[T, json.Error]) -> Result[T, json.Error]
```

Reads `d` with `read`, which reads a value as a type: where it refuses a
number, `true` or `false` that was written without quotes, it is given
the text that was written instead, and where it refuses the text `yes`,
`no`, `on` or `off`, the `Bool`. `yaml.read` is this with `json.from`;
`std/config` reads a file's settings so, the environment over them.

### document

```ayu fragment
fn yaml.document(source: String) -> Result[yaml.Document, json.Error]
```

Reads YAML text as a `Document`.
