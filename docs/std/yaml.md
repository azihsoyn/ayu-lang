<!-- Made by `ayu docs` from src/std/yaml; edit the `///` comments there. -->

# std/yaml

std/yaml: reading and writing YAML, as the value std/json reads JSON as
(SPEC §13.6). It is pure.

```ayu
import "std/json"
import "std/yaml"

struct Settings derives FromJson { port: Int }

fn load(text: String) -> Result[(Settings, json.Value), json.Error] {
  let settings: Settings = yaml.read(text)?   // the type asked for says what to read
  let v: json.Value = yaml.parse(text)?       // or the value, as it is
  Ok((settings, v))
}
```

### Reading

**The type says what a value written without quotes is.** `version: 1.10`
is the text `1.10` for a `String` field and a number for a `Float`;
`country: NO` is text. A value in quotes is text, whatever the field
(`port: "8080"` is an error for an `Int`). `yes`, `no`, `on` and `off`
(YAML 1.1's words, as `Yes` and `YES` too) are a `Bool` where the field is
one, and text anywhere else: `country: NO` is `"NO"` for a `String` and
`enabled: NO` is `false` for a `Bool`. (`y` and `n` are not.)

- Without a type (`yaml.parse`, or a field that is a `json.Value`), a value
is what YAML 1.2's core schema says: `1.10` is the number 1.1, `0x1f` is
31, `~` and nothing are null, and `yes` is text.
- How: the text is read as that value, with what else each value without
quotes may be kept beside it (`yaml.document(text)`): the text that was
written, for a number, `true` and `false`; the `Bool`, for `yes` and the
like. Where the type refuses a value, it is given the other
(`yaml.read_document(d, read)`).

**What it reads** is the YAML that settings are written in: mappings and
sequences in blocks and between brackets (`[a, b]`, `{a: 1}`), strings in
both quotes and without, over lines or not, `|` and `>` blocks with `-`,
`+` and an indent, comments, one document with `---` and `...` or without.

**A value with a name is written once**: `&name` before a value names it,
and `*name` is that value again, for the settings several services share.

```text
defaults: &defaults
  image: api
  replicas: 2
web: *defaults
worker:
  <<: *defaults        # the fields of defaults that worker does not write itself
  replicas: 5
```

- A name written again is the later value from there on. An alias names an
anchor written before it, so a value cannot hold itself.
- `<<` (the merge key, YAML 1.1's) takes a mapping, or a sequence of them,
and gives the mapping it is in their fields that it does not write itself;
of several, the first that has the field. Written in quotes (`"<<"`) it is
a key like any other.
- The type says what a value is where it is read again, too: `version:
1.10` under an anchor is the text `1.10` for each `String` field an alias
puts it in.
- A document is read in time in proportion to its length: a mapping of
many keys, a string of many lines and a merge of many fields do not take
time in the square of them.
- What a document's aliases stand for is counted in bytes of the YAML they
name, and more than 4,000,000 is an error where it is passed, before
anything that large is made. Many aliases to one large value are stopped by
the same count.
- Nesting is at most 200 levels in the value, not in what is written:
aliases that each add a level to the one before are refused at the level
that passes it.
- Not read: an anchor before a key (`&a key: value` names the key, not the
mapping; the error says where to write it) and an alias as a key.

**What it does not read is an error, never read as something else**: tags
(`!!str`); keys that are not text (`? [a, b]`); a second document;
directives. A key written twice in a mapping and a tab that indents are
errors too. Text that is not YAML is reported with its line and column, and
never with what is written there.

### Writing

**`yaml.write(x)` writes a value as YAML** that reads back as that value,
for any type with `ToJson`: a struct is a mapping with its fields in their
order, a list a sequence of `- ` items under its key, and a list of values
that are each on one line, in a list, a row (`- [1, 2]`).

```yaml
name: reel
version: "1.10"
regions:
  - tokyo
  - osaka north
owner: null
database:
  host: db.internal
  port: 5432
```

- **A text is in quotes unless every reader takes it as that text.** As it
is: letters first, then letters, digits, `_`, `.`, `/`, `-` and single
spaces between them, and no word that some reader takes for a Bool or for
nothing. So `NO`, `on`, `y`, `1.10`, `007`, `1:30`, `2026-12-06`, `null`,
`~` and the empty text are in quotes, in a value and in a key, and so is
what is YAML itself (`a: b`, `- a`, `#a`, `*a`, `---`).
- In quotes a text is written as JSON writes it, which YAML reads: a line's
end is `\n`, and a text of several lines is one line of the file.
- `None` is `null`, an empty list `[]` and an empty mapping `{}`; a NaN and
the infinities are `.nan`, `.inf` and `-.inf`. A `Secret` is not written
(it has no `ToJson`), and a `BigInt` or `Decimal` is its digits in quotes.
- Not written: comments, anchors and aliases (a value that is in two places
is written twice), blocks (`|`), and what was read is not written back as
it was.

`examples/yaml.ayu` tests what anchors have done to other readers (a value
that holds itself, the two ways to a value too large, nesting made of
aliases, what a merge key may replace, one value read as two types) and
what writing YAML has done to them: each of the texts above as a value, as
a key and as an item, written and read back.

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
fn yaml.write[T: json.ToJson + PIIFree](x: T) -> String
```

`x` as YAML: what `read` reads back as `x`, whatever reads it. A struct
is a mapping with its fields in their order, a list is a sequence under
its key, and a text that a reader could take for something else (`no`,
`1.10`, `2026-12-06`, `a: b`, ``) is in quotes. A type that
holds a `PII` is a type error without `json.exposed`.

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
