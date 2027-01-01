<!-- Made by `ayu docs` from src/std/json; edit the `///` comments there. -->

# std/json

std/json: reading and writing JSON (SPEC §13.6). It is pure: no function
in it has a capability.

```ayu
import "std/json"

struct Todo derives Json { id: Int, text: String }

fn round_trip(todos: Array[Todo]) -> Result[Array[Todo], json.Error] {
  let text = json.write(todos)                // any value whose type has `ToJson`
  let back: Array[Todo] = json.read(text)?    // the type asked for says what to read
  Ok(back)
}
```

Writing and reading are two traits, `ToJson` and `FromJson`, so that a
type can have one and not the other: a `Login` with a password is read
from a request and has no way into a response. `derives Json` is both,
`derives ToJson` and `derives FromJson` each (with `Json`, either is
derived twice: an error).

A type has them by deriving them:

```ayu
import "std/json"

struct Todo derives Json { id: Int, text: String, done: Bool, note: Option[String] }
enum Color derives Json { Red, Green, Blue }
enum Shape derives Json { Dot, Circle(Float), Rect(Float, Float), Label(text: String, size: Int) }
```

**A struct** is an object, with the fields' names as they are written in Ayu. Reading
matches them exactly, upper case and lower distinct.

- A field whose type is written `Option[...]` may be missing when read, and is written
as `null`. Any other field that is missing is an error.

**An enum none of whose constructors holds a value** is a string, the constructor's
name: `"Red"`.

**Any other enum** is an object with the constructor's name in `"type"` and what it
holds in `"value"`:

| The constructor | Its JSON |
| --- | --- |
| `Dot` | `{"type": "Dot"}` |
| `Circle(1.5)`: one value | `{"type": "Circle", "value": 1.5}` |
| `Rect(1.0, 2.0)`: several | `{"type": "Rect", "value": [1.0, 2.0]}`, an array of exactly as many |
| `Label("a", 3)`: named values | `{"type": "Label", "value": {"text": "a", "size": 3}}` |

A name that is not a constructor's is an error that lists them: `shapes[0].type:
expected "Dot", "Circle", "Rect" or "Label", found another String`.

A generic type's impl bounds every parameter, as the other derives do (§4).

A field whose type lacks the trait is an error at `Json` in `derives`: a type with a
field that is only read (`FromJson`) derives `FromJson`, not `Json`.

They are the traits of this package, so the file imports `std/json`, under any name;
without the import, `derives Json` is an error that says so.

**Choices are made on the type, not at the call.** `json.read` takes no options: a type
that derives `Json` says how it is read and written where it is declared, with the
attribute `@json` (§4, attributes).

```ayu
import "std/json"

@json(strict)
struct Todo derives Json {
  id: Int
  @json(name: "created_at")
  created: String
}

enum Status derives Json {
  @json(name: "in_progress")
  InProgress
  Done
}
```

| Written | Before | Says |
| --- | --- | --- |
| `@json(name: "created_at")` | a field, or a constructor | its name in the JSON, in place of the one in Ayu, both read and written |
| `@json(strict)` | a struct, or an enum | a key that is not one of the fields is an error: `todos[0].colour: not a field of Todo`. Before an enum: a key of its object other than `type` and `value` (`size: not a field of Part`), or of a constructor's named values (`value.colour: not a field of Note`). What a model writes is read so, and a field it made up is an error, not dropped |
| `@json(names: "camelCase")` | a struct, or an enum | the rule for the names of its fields, or of its constructors, in the JSON: `created_at` is `createdAt`. A `name` of their own comes first |
| `@json(omit_none)` | a struct, or a field whose type is written `Option[...]` | a field that is `None` is left out when written, in place of `null`: before a struct, each of its fields that is an `Option` |

A name is any string without control characters; it need not be an identifier.

With `name`, the name in Ayu is no longer read: `created` in the JSON is not the
field `created`, and under `strict` it is an error like any other unknown key.

Two fields of a struct, or two constructors of an enum, with the same name in the JSON
are an error where the type is declared.

The rules of `names` are `"camelCase"`, `"PascalCase"`, `"snake_case"`, `"kebab-case"`
and `"SCREAMING_SNAKE_CASE"`. A name's words are what `_` separates and what an
upper-case letter starts, after a lower-case letter or a digit, or before a lower-case
letter: `v2_api_url` is `v2ApiUrl`, and `HTTPServer` is `http_server`.

`omit_none` changes only what is written: a field that is an `Option` may be missing
when read, with it or without.

Anything else in `@json` is an error: an argument it does not take, a rule that is not
one of the five, `strict` or
`omit_none` with a value or before an enum (which already refuses a constructor it does
not have, and has no fields), `omit_none` before a field that is not an `Option`, `name`
without a string.

An impl written by hand reads no attributes, so `@json` in a type without
`derives Json` is an error.

Or by implementing the traits, for JSON of another shape: what the type is as a JSON
value, and how it is read from one.

```ayu
import "std/json"

struct Todo { id: Int, text: String, done: Bool, note: Option[String] }

impl json.ToJson for Todo {
  fn to_json(self) -> json.Value = json.Object([
    ("id", json.value(self.id)),
    ("text", json.value(self.text)),
    ("done", json.value(self.done)),
    ("note", json.value(self.note)),
  ])
}

impl json.FromJson for Todo {
  fn from_json(v: json.Value) -> Result[Todo, json.Error] =
    Ok(Todo { id: v.field("id")?, text: v.field("text")?, done: v.field("done")?, note: v.maybe("note")? })
}
```

**`trait ToJson`** has `to_json(self) -> Value`, and **`trait FromJson`**
`from_json(v: Value) -> Result[Self, Error]`. `Bool`, `Int`, `Float`, `String`, `Value`, `Array[T]` and `List[T]` (both a JSON
array), `Option[T]` (`None` is `null`), `Map[String, T]` (an object, in the order of the keys) and `()` (`null`: what
an endpoint that takes nothing is sent, §13.6 `std/http`) implement both. So does
`PII[T]`, as `T`; `Secret[T]` implements `FromJson` only (§4, Secrets). An error of
reading either leaves out what was found.

**Read straight from the text.** `FromJson` also has `read_json(b: Bytes, at: Int,
depth: Int) -> Option[json.Got[Self]]`: the value read from JSON text at `at` without
a `Value` in between, and where it ends. `derives Json` writes it for a struct, and
`Bool`, `Int`, `Float`, `String`, `Array[T]` and `Option[T]` have it; for any other
type, and an impl written by hand, it reads a `Value` and calls `from_json`.
`json.read` and `json.read_bytes` use it. Where it gives `None` (anything
unexpected: a field missing or twice, a value of another type, text `parse` refuses)
they read through a `Value` instead, which gives the error, so the value and the
error are the same either way. The functions the derived `read_json` calls
(`json.open_object`, `json.field_name`, `json.field_value`, ...) are public for it,
not for programs.

**Written straight into bytes.** `ToJson` also has `write_json(self, out: Bytes, depth:
Int) -> Bytes`: the value's JSON written after `out` without a `Value` in between,
`depth` deep for `json.pretty`'s indentation, or -1 without spaces. `derives Json`
writes it for a struct, and `Bool`, `Int`, `Float`, `String`, `Value`, `Array[T]` and
`Option[T]` have it; for any other type, and an impl written by hand, it writes
`to_json`. `json.write`, `json.write_bytes` and `json.pretty` use it, and what they
write is the same either way, byte for byte (`tests/e2e_types.rs`). An endpoint that
answers 20 users took 78 µs of CPU a request, and 62 µs written this way. The
functions the derived `write_json` calls (`json.open_write`, `json.put_field`, ...)
are public for it, not for programs.

**Through the traits**, writing for any `T: ToJson` and reading for any `T: FromJson`:

- `json.write(x)` is text without spaces, and `json.pretty(x)` text indented for people.
- `json.read(text) -> Result[T, Error]` parses and reads. The `T` is the type the result
is used as, so no reader is named: `let n: Int = json.read(text)?`.
- `json.read_partial(text) -> Option[T]` reads partial JSON: the first part of the
JSON of a `T` while the rest is on its way (a model's answer, streamed). It is the
largest whole `T` the text so far makes, not a `T` with fields missing, as
Pydantic's `allow_partial` and the AI SDK's `DeepPartial` give, which every reader
of the value would have to check. What is open is closed: a string that has begun is read as far
as it goes, and an array or object as what it has so far; a number, `true`, `false`,
`null` or key not yet ended is left out. Then, while the value is not a `T`, its last
thing is left out (an element whose fields have not all come), so that what is read
only grows as more comes, and a page drawn from it does not jump. When the text is
all there, `json.read` says whether it is a `T`, and if not, where.
The order of a type's fields is the order a model writes them in, for the APIs that
keep a schema's order: so an element shows as soon as its short fields have come
when they are before its long text (`Note(tone: Tone, body: String)` shows, and its
body grows; `Note(body: String, tone: Tone)` shows only once the body is whole).

```ayu run
import "std/json"

struct Step derives Json, Show {
  title: String
  done: Bool
}

pub fn main() with Stdio {
  let text = "[{\"title\": \"Buy milk\", \"done\": true}, {\"title\": \"Write to Ki"
  let steps: Option[Array[Step]] = json.read_partial(text)
  print("${steps}")
  let more: Option[Array[Step]] = json.read_partial(text + "m\", \"done\": false}, {\"ti")
  print("${more}")
}
```
```output
Some([Step { title: "Buy milk", done: true }])
Some([Step { title: "Buy milk", done: true }, Step { title: "Write to Kim", done: false }])
```

- `json.value(x)` is `x` as a `Value`, and `json.from(v) -> Result[T, Error]` reads one.
- `json.read_bytes(b)` and `json.write_bytes(x)` are `read` and `write` for text that is
`Bytes`, as it comes from and goes to a file or the network (and `json.parse_bytes`).
- **`Bytes` in JSON** is a string of its base64 (RFC 4648 §4, padded), as OpenAPI's
`format: byte` says. As an endpoint's answer, `Bytes` go as they are, not as JSON
(§10.6): `ToJson.raw` is the bytes of a value that is sent so, and
`FromJson.from_raw` reads them; both are `None` for every other type.

```ayu run
import "std/json"

struct File derives Json { name: String, data: Bytes }

pub fn main() with Stdio {
  print(json.write(File { name: "a.txt", data: "hi!".to_bytes() }))
  let back: Result[File, json.Error] = json.read("{\"name\": \"a.txt\", \"data\": \"aGkh\"}")
  print(match back {
    Ok(f) => f.data.decode_utf8().unwrap_or("?")
    Err(e) => e.to_string()
  })
}
```
```output
{"name":"a.txt","data":"aGkh"}
hi!
```

**`json.Value`** is JSON whose shape is not known, or not yet read: `Null`, `Bool(Bool)`,
`Int(Int)`, `Float(Float)`, `String(String)`, `Array(Array[Value])` or
`Object(Array[(String, Value)])`. An object keeps its fields in the order they were
written. It derives `Eq`, and its `Show` is the JSON text.

- `json.parse(text) -> Result[Value, Error]`.
- `v.field(name) -> Result[T, Error]` reads a field of an object as a `T`, and a missing
field is an error. `v.maybe(name) -> Result[Option[T], Error]` gives `None` for a field
that is missing or `null`.
- `v.get(name)` and `v.item(i)` are a field's and an item's `Value`, if there is one.
- `v.nth(i) -> Result[T, Error]` reads an item of an array as a `T`, and `v.tuple(n)` is
the array if it has exactly `n` items. `json.inside(name, result)` adds a field's name
to where an error is, for a field that is read in steps:
`json.inside("size", size.nth(0))?`.
- `json.omit_nulls(fields, names)` is an object's fields without those of `names` that
are null: what `@json(omit_none)` writes.
- `v.only(names, of: name)` is the object if every key is one of `names`, and otherwise the
error of a strict type named `of`: what `@json(strict)` reads first.

**An error says where, and not what was there.** `json.Error` has a `path` and a
`message`, and shows as `todos[0].tags[1]: expected a String, found an Int`: the
kind of what was found, not the value. A value that is read is someone's data, and
an error is logged, sent to a client and kept; a field that nobody marked `PII` may
hold a name. The value is kept apart, in `found` (a `Value`, with the start of a
long text; nothing for an array, an object, or a field of a `Secret` or a `PII`),
and `e.detailed()` writes the error with it as JSON, `...: expected a String, found an Int: 2`,
where the program asks: at a developer's terminal, not in a log that is kept.
`std/http`'s answers, `std/config` and `std/db` never say it. `json.Error` has
`Detailed`, so a debug run (`ayu run`, `ayu test`; §12.12) writes the value for a
failed `assert_eq` and for an error in a log line, and a release run does not; the
program is the same in both. `std/yaml` and `std/toml` give the same error.
Each reader adds the field or the index
it was reading as the error passes through it. Text that is not JSON is an error with
its line and column: `2:3: expected a field name in quotes`.

- A field's name that would read as more than one part is in brackets and quotes:
`["a.b"][1]`.
- An array or an object that was found is named (`found an array`), not written out.
- `json.Error` derives `Eq`, so a test compares a result with `Err(...)`.
- `json.error(message)` is the `Err` for a `from_json` written by hand that refuses a
value of the right shape: `json.error("the end is before the start")`.

**What is read, and what is refused.** Reading is strict where two programs could
understand one text differently, since what is accepted cannot be taken back later.

| The text has | Reading it |
| --- | --- |
| anything after the value, a trailing comma, a comment | an error (RFC 8259) |
| one field name twice in an object | an error: which is meant differs between programs |
| bytes that are not UTF-8, or half of a `\u` surrogate pair | an error: a `String` is always UTF-8 |
| arrays and objects nested deeper than 200 | an error, not followed |
| a number without a fraction or an exponent, that fits an `Int` | `Int`, exactly: every `Int` that is written is read back |
| a whole number that no `Int` holds | an error, unless a `Float` is that number without rounding (`100000000000000000000`, as JavaScript writes 1e20). An id of twenty digits is not read as its neighbour: it is sent as text |
| a string, read as a `Duration` | ISO 8601's (`"PT1H30M"`) or Go's (`"1h30m"`); a number is an error, as it does not say its unit. It is written as ISO 8601's (§4) |
| a number or a string, read as a `BigInt` or a `Decimal` | a string of its digits (`"12.30"`), or a whole number that fits an `Int`; a number with a fraction or an exponent is an error, since it is a `Float` by then. They are written as strings (§4) |
| any other number | the `Float` nearest to it, however many digits it has. One too large for a `Float` is an error |
| `1.0` or `1e2`, read as an `Int` | an error. An `Int` is read as a `Float` (`20` is `20.0`) |
| `null`, read as anything but an `Option` | an error. So a NaN, which is written as `null`, is not read back as a `Float` |
| `null`, read as an `Option[Option[T]]` | `None`: `Some(None)` is written as `null` too, and is not told apart |
| a field the reader does not ask for | left unread; an error for a type that is `@json(strict)` |

**What is written.** Strings escape only what JSON requires (`"`, `\` and the characters
below U+0020). An `Int` is written as it is, whatever its size: a reader in JavaScript
loses the digits of one beyond 2^53. NaN and infinity, which JSON lacks, are written as
`null`, as JavaScript does. Any other `Float` is written so that it is read back as the
same `Float`: as it is shown (§4, 15 digits) where that is enough, and otherwise with the
fewest digits that are, up to 17 (`0.1 + 0.2` is `0.30000000000000004`). It always has a
point or an exponent, so that it is read as a `Float` and not as an `Int`.

Reading and writing take time in proportion to the text. Nothing recurses on the length
of an array or an object, only on how deep they nest.

**Reading what is not JSON.** `json.from_texts(names) -> Result[T, json.Error]` reads
names, each with one text or more (`Array[(String, Array[String])]`), as a `T`: an
object with a field for each name. A query and the parts of a path (`std/http`), the
environment (`std/config`) and the rows of a CSV file (`std/csv`) are read with it.

```ayu
import "std/json"

struct Search derives Json { q: String, page: Option[Int], tags: Array[String] }

// `?q=fish&tags=ayu,river` is `[("q", ["fish"]), ("tags", ["ayu,river"])]`.
fn search(query: Array[(String, Array[String])]) -> Result[Search, json.Error] =
  json.from_texts_split(query, separator: ",")
```

- A text does not say whether `10` is a number or text, and the type does: each is
read in the forms it may have, in turn, until the type takes one. One text is a
number, or `true` or `false`, if it is written as one; or text; or a list of one.
Several are a list.
- A name that is not given is a field that is missing, which an `Option` reads as
`None`. A type that is not a struct or a map (`()`, an `Option` of one) reads `null`,
whatever the names.
- `json.from_texts_split(names, separator: ",")` also reads one text as the items of
a list, for a field that takes one: `a, b` is two, and an empty text is none. A field
that takes text reads the same text as it is. The environment has one text for a
name, so `std/config` reads it so; a query repeats the name (`?id=1&id=2`), and does
not.
- `json.from_texts_placed(names, objects, ",")` takes a name as a place in the
object: `["db", "url"]` is the field `url` of the object in the field `db`. `objects`
are the places that are objects whether or not a name is in them, so that what is
missing in one is said by its own path (`db.url`).
- `json.from_texts_over(base, names, objects, ",")` reads the names into the object
`base` is: a name in place of what `base` has there, and the rest of `base` as it is.
- The error for a name is that of the form that was read furthest:
`ids[0]: expected an Int, found a String`, not `ids: expected an array`.

**What a type is made of**, for what reads it from something that is not JSON, is
`json.shape_of(fn(x: Settings) -> () {})`, a `json.Shape`: `Plain`, `Items(shape)`,
`Maybe(shape)`, `Hidden(shape)` (a `Secret` of it), `Fields(fn() -> Array[(String,
Shape)])` (a function, so that a type that holds itself can say so), `Text`, `Whole`,
`Number` and `Truth` (a `String`, an `Int`, a `Float`, a `Bool`), `Choice(names)` (an
enum without values), `Tagged(variants)` (an enum with them: each name, and what it
holds, if anything), or `Named(name, shape)`, a struct or enum without type
parameters, by its name (`json.bare` takes the name off). It is `FromJson`'s second
method, `shape`, which `derives` writes for a struct and an enum and which is `Plain`
where it is not written; the function given to `shape_of` is not called, and only
names the type. `std/config` tells by it which variable is which field: `DB_URL` is
the field `db_url`, or the field `url` of the struct in `db`.

```ayu
import "std/json"

struct Settings derives Json { port: Int, hosts: Array[String] }

fn settings_shape() -> json.Shape = json.bare(json.shape_of(fn(x: Settings) -> () {}))
```

`examples/json.ayu` tests what JSON has done to other readers, and does not here: a
name written twice or in another case, a value taken for one of another type (`"1"`
for 1), an id past 2^53 rounded, `NaN` and `1e400`, half a surrogate pair and bytes
that are not UTF-8, `__proto__`, and text made to cost more than its length (a
hundred thousand brackets, or digits).

## Types

### Value

```ayu fragment
pub enum Value derives Eq {
  Null
  Bool(Bool)
  Int(Int)
  Float(Float)
  String(String)
  Array(Array[Value])
  Object(Array[(String, Value)])
}
```

A JSON value. An object keeps its fields in the order they were written.

### Error

```ayu fragment
pub struct Error derives Eq {
  path: String
  message: String
  // The value that did not fit, where it is one value and not a field of a
  // `Secret` or a `PII`: not an array or an object, and a String cut to 40
  // characters. It is not in what the error shows. It is kept as a value and
  // written only by `detailed`, so a program that never asks for that has no
  // writer of JSON for it.
  found: Option[Value]
}
```

Why text or a value could not be read. `path` says where in the value
(`todos[2].done`), and is empty for the value itself.

### ToJson

```ayu fragment
pub trait ToJson {
  fn to_json(self) -> Value

  /// The value's JSON written after `out`, as `to_json` then written would
  /// be, without a `Value` in between. `depth` is how far in it is, for the
  /// indentation, or -1 to write without spaces. `derives` writes it for a
  /// struct, and the numbers, strings, arrays and `Option`s of `std/json`
  /// have their own; other types write `to_json`.
  fn write_json(self, out: Bytes, depth: Int) -> Bytes = emit(out, self.to_json(), depth)

  /// The value as bytes sent as they are, not as JSON, where a type is that:
  /// `Bytes` is, as an endpoint's answer (std/http, SPEC §10.6). Every other
  /// type is `None`, and goes as JSON.
  fn raw(self) -> Option[Bytes] = None
}
```

What can be written as JSON: `to_json` is the value as JSON. Call it
through `json.write` and `json.value`.

### FromJson

```ayu fragment
pub trait FromJson {
  fn from_json(v: Value) -> Result[Self, Error]

  /// What the JSON of the type is made of, for what reads it from something
  /// that is not JSON (`std/config`). `derives` writes it for a struct; a type
  /// that does not say is `Plain`. (`of` only names the type: `json.shape_of`
  /// is how it is asked.)
  fn shape(of: Option[Self]) -> Shape = Plain

  /// The value read from bytes that came as they are, not as JSON (the
  /// other side of `ToJson.raw`): `Bytes` reads them, every other type is
  /// `None`.
  fn from_raw(b: Bytes) -> Option[Self] = None

  /// The value read straight from the JSON text `b` at `at` (where a value
  /// begins), without a `Value` in between, and where it ends; `None` where
  /// that would not be what `from_json` reads, which `read` then asks instead,
  /// for its error. So it may give up on anything it does not expect, and it
  /// must not read what `from_json` refuses. `depth` is how deep `at` is.
  /// `derives` writes it for a struct; for other types it reads a `Value`.
  fn read_json(b: Bytes, at: Int, depth: Int) -> Option[Got[Self]] = match element(b, at, depth, false) {
    Ok(Parsed { value: v, next: end }) => match Self.from_json(v) {
      Ok(x) => Some(Got { value: x, next: end })
      Err(_) => None
    }
    Err(_) => None
  }

  /// `read_json`, given also how to pass over what the type does not have
  /// (`p`, see `other_field`); with places, `at` and the index after are
  /// places. `derives` writes it for a struct, and `Array` and `Option` hand
  /// `p` on; for other types it is `read_json`.
  fn read_json_in(b: Bytes, p: Bytes, at: Int, depth: Int) -> Option[Got[Self]] =
    if has_places(p) { read_at_place(b, p, at, depth) } else { Self.read_json(b, at, depth) }
}
```

What can be read from JSON: `from_json` reads the value, or says why the
JSON does not fit. Call it through `json.read` and `json.from`.

The two are apart so that a type can have one and not the other: what is
only ever sent to a server is read and never written. `derives Json` is
both; `derives ToJson` and `derives FromJson` are each.

### Got

```ayu fragment
pub struct Got[T] {
  value: T
  next: Int
}
```

What `read_json` read, and the index after it.

### Shape

```ayu fragment
pub enum Shape {
  // One value, or what the type does not say.
  Plain
  // An array of these.
  Items(Shape)
  // This, or null.
  Maybe(Shape)
  // This in a `Secret`: what is read is not to be shown, and `std/config`
  // does not take one that is empty.
  Hidden(Shape)
  // An object with these fields, by their names in the JSON. (It is a
  // function so that a type that holds itself can say so.)
  Fields(fn() -> Array[(String, Shape)])
  // A String, an Int, any number, a Bool.
  Text
  Whole
  Number
  Truth
  // A type of the program, by its name: what is made of it can say where
  // a type holds itself (a tree of them), as a JSON Schema does.
  Named(String, Shape)
  // An enum without values: one of these strings.
  Choice(Array[String])
  // An enum with values: `{"type": name}`, with `"value"` for a variant
  // that holds one.
  Tagged(Array[(String, Option[Shape])])
}
```

What the JSON of a type is made of, as far as its type says.

### Exposed

```ayu fragment
pub opaque struct Exposed[T] { value: T }
```

A value whose personal data is meant to be written: what `exposed` gives.
It writes as the value does, and does not show.

### UnixSeconds

```ayu fragment
pub newtype UnixSeconds = Time derives Eq, Ord, Hash, Show
```

A Time whose JSON is whole seconds since 1970-01-01T00:00:00Z
(`1767225600`), as Unix and JWT's `exp` count them: a field of this type
says so where `Time` would be RFC 3339. `t.0` is the Time; what is
written is rounded down to the second.

### UnixMillis

```ayu fragment
pub newtype UnixMillis = Time derives Eq, Ord, Hash, Show
```

A Time whose JSON is whole milliseconds since 1970-01-01T00:00:00Z
(`1767225600000`), as JavaScript's `Date.now()` and Java's
`currentTimeMillis` count them. `t.0` is the Time; what is written is
rounded down to the millisecond.

### Doc

```ayu fragment
pub struct Doc {
  text: Bytes
  // An entry is a kind in its low 4 bits and a number above them: 0 null,
  // 1 true, 2 false, 3 an Int (the next entry is it), 4 a Float (the next
  // is where in `floats`), 5 a string as it is in the text (the number is
  // where; the next entry its length), 10 one with escapes (the number is
  // where in `texts`), 6 and 11 a name the same ways, 8 an array and 9 an
  // object (the number is the entry after them and all they hold).
  tape: Array[Int]
  texts: Array[String]
  floats: Array[Float]
}
```

A JSON text read into a tape: what `index` gives. Reading it makes no
tree: its values are read at places (`root`, `first`, `next`, `get`)
where a program asks, and a string is made only where one is asked for.

Experimental (SPEC §13.9): a file that calls `index` or `index_bytes`
turns on `json_doc`, with `@experimental(json_doc)` at its top or in
`ayu.toml`'s `[experimental] features`. It may change or go away in any
release.

### Node

```ayu fragment
pub struct Node {
  doc: Doc
  at: Int
}
```

A value in a `Doc`: the document and the place of the value in it, so
a walk reads `v.get("id").as_int()` where the places read
`doc.as_int(doc.get(p, "id"))`. A `Node` for no value (`get` of a name
the object does not have, `next` of the last item) reads as nothing:
`exists` is false, every `is_` is false, every `as_` is `None`.

```ayu run experimental=json_doc
import "std/json"

pub fn main() with Stdio {
  match json.index("{\"id\": 7, \"tags\": [\"a\", \"b\"]}") {
    Ok(doc) => {
      let root = doc.node()
      print("${root.get("id").as_int()}")
      var tag = root.get("tags").first()
      while tag.exists() {
        print("${tag.as_string()}")
        tag = tag.next()
      }
    }
    Err(e) => print("${e}")
  }
}
```
```output
Some(7)
Some("a")
Some("b")
```

## Traits implemented

- `impl Detailed for Error`
- `impl Show for Error`
- `impl Show for Value`
- `impl[T: FromJson] FromJson for Secret[T]`
- `impl[T: ToJson] ToJson for PII[T]`
- `impl[T: ToJson] ToJson for Exposed[T]`
- `impl[T: FromJson] FromJson for PII[T]`
- `impl ToJson for Value`
- `impl FromJson for Value`
- `impl ToJson for ()`
- `impl FromJson for ()`
- `impl ToJson for Bool`
- `impl FromJson for Bool`
- `impl ToJson for Int`
- `impl FromJson for Int`
- `impl ToJson for Float`
- `impl FromJson for Float`
- `impl ToJson for Float32`
- `impl FromJson for Float32`
- `impl ToJson for String`
- `impl ToJson for Bytes`
- `impl FromJson for Bytes`
- `impl FromJson for String`
- `impl ToJson for BigInt`
- `impl FromJson for BigInt`
- `impl ToJson for Decimal`
- `impl FromJson for Decimal`
- `impl ToJson for Duration`
- `impl FromJson for Duration`
- `impl ToJson for Time`
- `impl FromJson for Time`
- `impl ToJson for Date`
- `impl FromJson for Date`
- `impl ToJson for DateTime`
- `impl FromJson for DateTime`
- `impl ToJson for Zone`
- `impl FromJson for Zone`
- `impl ToJson for Zoned`
- `impl FromJson for Zoned`
- `impl ToJson for UnixSeconds`
- `impl FromJson for UnixSeconds`
- `impl ToJson for UnixMillis`
- `impl FromJson for UnixMillis`
- `impl[T: ToJson] ToJson for Array[T]`
- `impl[T: FromJson] FromJson for Array[T]`
- `impl[T: ToJson] ToJson for List[T]`
- `impl[T: FromJson] FromJson for List[T]`
- `impl[T: ToJson] ToJson for Option[T]`
- `impl[T: FromJson] FromJson for Option[T]`
- `impl[T: ToJson] ToJson for Map[String, T]`
- `impl[T: FromJson] FromJson for Map[String, T]`

## Functions

### write

```ayu fragment
fn json.write[T: json.ToJson + PIIFree](x: T) -> String
```

`x` as JSON text, without spaces. The text is a `String`, which may go
anywhere, so a type that holds a `PII` is a type error: `json.exposed(x)`
says that its real values are meant to be written (to a cache, a file).

### write_bytes

```ayu fragment
fn json.write_bytes[T: json.ToJson + PIIFree](x: T) -> Bytes
```

As `write`, as bytes, to send or to store.

### pretty

```ayu fragment
fn json.pretty[T: json.ToJson + PIIFree](x: T) -> String
```

`x` as JSON text for people: one item per line, indented by two spaces.

### open_write

```ayu fragment
fn json.open_write(out: Bytes) -> Bytes
```

What the `write_json` that `derives` writes for a struct is made of: an
object is opened, each field is written with its key, and it is closed,
as `emit` writes an `Object`. Public for it, not for programs.

### put_text

```ayu fragment
fn json.put_text(out: Bytes, text: String) -> Bytes
```

`text` after `out` as it is: what `derives` writes between the values of
an object whose keys it knows. Public for it, not for programs.

### put_field

```ayu fragment
fn json.put_field[T: json.ToJson](out: Bytes, key: String, x: T, depth: Int) -> Bytes
```

A field of the object `open_write` began, and its key.

### put_named

```ayu fragment
fn json.put_named[T: json.ToJson](out: Bytes, quoted: String, x: T, depth: Int) -> Bytes
```

A field of the object `open_write` began, after its key written as JSON
with its quotes and colon (`"id":`), which `derives` gives for a key that
needs no escape.

### put_unless_null

```ayu fragment
fn json.put_unless_null(out: Bytes, key: String, v: json.Value, depth: Int) -> Bytes
```

A field left out when it is null.

### close_write

```ayu fragment
fn json.close_write(out: Bytes, depth: Int) -> Bytes
```

The end of the object `open_write` began.

### parse

```ayu fragment
fn json.parse(source: String) -> Result[json.Value, json.Error]
```

Reads JSON text as a `Value`. The whole text must be one value.

### parse_bytes

```ayu fragment
fn json.parse_bytes(b: Bytes) -> Result[json.Value, json.Error]
```

As `parse`, for text that is still bytes, as it comes from a file or the
network. Bytes that are not UTF-8 are an error.

### unread

```ayu fragment
fn json.unread[S, T](get: fn(S) -> T) -> Option[T]
```

A field not read yet, of the type `get` gives.

### open_object

```ayu fragment
fn json.open_object(b: Bytes, at: Int, depth: Int) -> Option[Int] ensures is_opened(b, depth, result)
```

Ensures `is_opened(b, depth, result)`.

The index after the `{` of an object at `at`, and its spaces.

### empty_object

```ayu fragment
fn json.empty_object(b: Bytes, i: Int) -> Bool
```

Whether the object ends at `i`, at once after its `{`.

### field_name

```ayu fragment
fn json.field_name(b: Bytes, i: Int) -> Option[json.Got[String]]
```

A field's name at `i`, and the index of its value.

### field_key

```ayu fragment
fn json.field_key(b: Bytes, i: Int) -> Option[json.Got[Int]]
```

A field's name at `i`, without making it into text: how far it goes (the
index of its closing quote; -1 if it has an escape) and the index of its
value. `key_is` says which it is.

### key_is

```ayu fragment
fn json.key_is(b: Bytes, i: Int, end: Int, name: String) -> Bool
```

Whether the name `field_key` found at `i`, ending at `end`, is `name`: its
bytes compared as they are, or, with an escape, its text.

### field_value

```ayu fragment
fn json.field_value[T: json.FromJson](now: Option[T], b: Bytes, p: Bytes, i: Int, depth: Int) -> Option[json.Got[T]]
```

A field's value as a `T`, given what it is now: `None` if it was read
before (a name twice) or cannot be.

### other_field

```ayu fragment
fn json.other_field(seen: Array[Int], maybe: Bool, b: Bytes, p: Bytes, i: Int, end: Int, at: Int, depth: Int) -> Option[Int]
```

A field that is not the type's, read to check it and left: the index
after its value, which is at `at`. Its name is at `i` and ends at `end`,
as `field_key` found it. `seen` holds each name of this object passed
over before it, as `seen_name` makes it, and `maybe` says whether one of
them has its bit (`key_hash`). `None` if the name is one of those (it is
there twice, which `parse` refuses), has an escape, or comes after 64
such names: the name is never made into text, and is compared with those
before it only where the bits say it may be one of them, so then
`parse` and `from_json` read the text, and `parse` finds a name in a
table, not among all the others.

`p` says how `read` reads: by the bytes when it is empty, and when it is
`first_try()` by the bytes too, but `None` after a value longer than
`near()` bytes that starts in the first eighth of `b`, where `read` reads
again by stage 1's places (with places,
the derived code calls `other_place` instead).

### read_by_bytes

```ayu fragment
fn json.read_by_bytes[T: json.FromJson](b: Bytes, at: Int, depth: Int) -> Option[json.Got[T]]
```

`read_json` of a type that has `read_json_in` (what `derives` writes):
the same, by the bytes.

### has_places

```ayu fragment
fn json.has_places(p: Bytes) -> Bool
```

(Places.) Whether there are places in `p` to read by.

### place_object

```ayu fragment
fn json.place_object(b: Bytes, p: Bytes, k: Int, depth: Int) -> Option[Int]
```

(Places.) The place after the `{` of the object at place `k`.

### place_empty

```ayu fragment
fn json.place_empty(b: Bytes, p: Bytes, j: Int) -> Bool
```

(Places.) Whether the object ends at place `j`, at once after its `{`.

### place_key

```ayu fragment
fn json.place_key(b: Bytes, p: Bytes, j: Int) -> Option[Int]
```

(Places.) Where the name at place `j` starts (its opening quote), where a
colon follows it and it has no escape; its closing quote is place `j + 1`.

### place_offset

```ayu fragment
fn json.place_offset(p: Bytes, k: Int) -> Int
```

(Places.) Where place `k` is in the text.

### place_after_field

```ayu fragment
fn json.place_after_field(b: Bytes, p: Bytes, v: Int) -> Option[Int]
```

(Places.) After a field's value, which ends before place `v`: the place
of the next name, or, where the object ends, minus the place after it
minus one.

### place_key_at

```ayu fragment
fn json.place_key_at(b: Bytes, p: Bytes, j: Int, name: String) -> Int
```

(Places.) `key_at` by the places: the place of the value of the field
at place `j` if its name is `name`, as it is written there without an
escape, and -1 otherwise.

### place_next_key_at

```ayu fragment
fn json.place_next_key_at(b: Bytes, p: Bytes, v: Int, name: String) -> Int
```

(Places.) `next_key_at` by the places: after a field's value, which ends
before place `v`, the place of the next field's value, if a `,` and the
name `name` follow, and -1 otherwise.

### place_object_end

```ayu fragment
fn json.place_object_end(b: Bytes, p: Bytes, v: Int) -> Int
```

(Places.) `object_end` by the places: after the last field's value, which
ends before place `v`, the place after the object's `}`, and -1 if it does
not end there.

### other_place

```ayu fragment
fn json.other_place(seen: Array[Int], maybe: Bool, b: Bytes, p: Bytes, i: Int, end: Int, k: Int, depth: Int) -> Option[Int]
```

(Places.) `other_field` for a value at place `k`: the place after it.

### first_try

```ayu fragment
fn json.first_try() -> Bytes
```

The places `read` first reads with (see `other_field`).

### key_hash

```ayu fragment
fn json.key_hash(b: Bytes, i: Int, end: Int) -> Int
```

Which of 128 bits is the name at `i` ending at `end`, as `field_key`
found it, chosen by its length and bytes: a derived reader keeps two
words of them (`other_field`).

### seen_name

```ayu fragment
fn json.seen_name(i: Int, end: Int) -> Int
```

The name at `i` ending at `end` as `seen` in `other_field` holds it.

### after_field

```ayu fragment
fn json.after_field(b: Bytes, i: Int) -> Option[Int] ensures is_next(b, result)
```

Ensures `is_next(b, result)`.

After a field's value at `i`: the index of the next field's name, or, if
the object ends, minus the index after its `}` and one.

### key_at

```ayu fragment
fn json.key_at(b: Bytes, i: Int, name: String) -> Int
```

For the fields `derives` reads in order: the index of the value of the
field at `i` if its name is `name`, as it is written there without an
escape, and -1 otherwise.

### next_key_at

```ayu fragment
fn json.next_key_at(b: Bytes, i: Int, name: String) -> Int
```

After a field's value at `i`: the index of the next field's value, if a
`,` and the name `name` follow (as `key_at` reads it), and -1 otherwise.

### object_end

```ayu fragment
fn json.object_end(b: Bytes, i: Int) -> Int
```

After the last field's value at `i`: the index after the object's `}`,
and -1 if it does not end there.

### none_if_unread

```ayu fragment
fn json.none_if_unread[T](x: Option[Option[T]]) -> Option[T]
```

A field of an `Option` type that was not there: `None`.

### bare

```ayu fragment
fn json.bare(shape: json.Shape) -> json.Shape
```

The shape inside a type's name, a `Secret` or an `Option`: what the value
is made of.

### shape_of

```ayu fragment
fn json.shape_of[T: json.FromJson](witness: fn(T)) -> json.Shape
```

The shape of `T`: `json.shape_of(fn(x: Settings) -> () {})`. The function
is not called; its parameter says which type is meant.

### field_shape

```ayu fragment
fn json.field_shape[S, T: json.FromJson](get: fn(S) -> T) -> json.Shape
```

The shape of what `get` gives, which is not called: a derived impl names
the type of a field so, `json.field_shape(fn(x: Todo) { x.id })`.

### held_shape

```ayu fragment
fn json.held_shape[S, T: json.FromJson](get: fn(S) -> Option[T]) -> json.Shape
```

The shape of what `get` finds, which is not called: a derived impl names
what an enum's variant holds so, `json.held_shape(fn(x: Shape) { match x
{ Circle(a) => Some(a) _ => None } })`.

### read

```ayu fragment
fn json.read[T: json.FromJson](source: String) -> Result[T, json.Error]
```

Reads text as a `T`: `let todos: Array[Todo] = json.read(text)?`.

A field the type does not have is passed over by its grammar (values,
names, `:` and `,` where they must be, brackets that close), as
simdjson's On-Demand does, with its numbers, literals and strings' escapes
checked. Its objects' names are not compared, as there, so `read` takes a
text that `parse` refuses for a name twice inside such a value.
It never refuses a text that `parse` reads. `read_bytes` checks such a
value as `parse` does.

### read_partial

```ayu fragment
fn json.read_partial[T: json.FromJson](source: String) -> Option[T]
```

Partial JSON: what of a `T` the first part of its JSON says, as the rest
is still on its way (a model's answer, streamed). Not a `T` with fields
missing, as other languages' libraries give: the largest whole `T` that
the text so far makes, or `None`. What is open is closed: a string that has
begun is read as far as it goes, and an array or object as what it has so
far; a number, `true`, `false`, `null` or key not yet ended is left out.
Then, while the value is not a `T`, the last thing in it is left out (a
part whose fields have not all come), so that what is read only grows as
more comes. When the text is all there, `read` says whether it is a `T`.

### read_bytes

```ayu fragment
fn json.read_bytes[T: json.FromJson](b: Bytes) -> Result[T, json.Error]
```

As `read`, for text that is still bytes.

### error

```ayu fragment
fn json.error[T](message: String) -> Result[T, json.Error]
```

An error of a `from_json` written by hand, for a value that is JSON of the
right shape and still not a `T`: `return json.error("the end is before the
start")`. Where the value is, `field` and the readers of lists and maps add.

### other_name

```ayu fragment
fn json.other_name[T](names: String, *, name: String) -> Result[T, json.Error]
```

The error of a name that is none of those a type has (an enum's case):
`expected "Red", "Green" or "Blue", found another String`. The name is
kept apart, as a value that does not fit is.

### inside

```ayu fragment
fn json.inside[T](name: String, r: Result[T, json.Error]) -> Result[T, json.Error]
```

What was read from the field `name` of a value, with the name added to
where an error is: for a field that is read in steps, as
`json.inside("size", size.nth(0))` after `let size: json.Value = v.field("size")?`.

### value

```ayu fragment
fn json.value[T: json.ToJson + PIIFree](x: T) -> json.Value
```

`x` as a JSON value, which does not say what in it is personal: as with
`write`, a type that holds a `PII` is a type error without `exposed`.

### held_value

```ayu fragment
fn json.held_value[T: json.ToJson](x: T) -> json.Value
```

The value of a field, for the `to_json` that `derives` writes: a type
that holds a `PII` has one, and what writes it is checked. Public for
it, not for programs.

### omit_nulls

```ayu fragment
fn json.omit_nulls(fields: Array[(String, json.Value)], names: Array[String]) -> Array[(String, json.Value)]
```

The fields of an object without those of `names` that are null: what a
type that leaves a `None` out (`@json(omit_none)`) writes.

### from

```ayu fragment
fn json.from[T: json.FromJson](v: json.Value) -> Result[T, json.Error]
```

Reads a JSON value as a `T`.

### exposed

```ayu fragment
fn json.exposed[T: json.ToJson](x: T) -> json.Exposed[T]
```

`x`, to be written with the personal data it holds, where that is meant:
`json.write(json.exposed(customer))` for a cache or a file. `json.pretty`,
`yaml.write` and the others that refuse a `PII` take it too, and a review
finds it as it finds `expose()`. A response (`http.json`) needs none.

### Value.get

```ayu fragment
fn json.Value.get(self: json.Value, name: String) -> Option[json.Value]
```

The field `name` of an object, if it has one.

### Value.item

```ayu fragment
fn json.Value.item(self: json.Value, i: Int) -> Option[json.Value]
```

The item at `i` of an array, if it has one.

### Value.field

```ayu fragment
fn json.Value.field[T: json.FromJson](self: json.Value, name: String) -> Result[T, json.Error]
```

The field `name` of an object, read as a `T`. A missing field is an error.

### Value.maybe

```ayu fragment
fn json.Value.maybe[T: json.FromJson](self: json.Value, name: String) -> Result[Option[T], json.Error]
```

As `field`, for a field that may be missing or null: `None`.

### Value.nth

```ayu fragment
fn json.Value.nth[T: json.FromJson](self: json.Value, i: Int) -> Result[T, json.Error]
```

The item at `i` of an array, read as a `T`. A missing item is an error.

### Value.tuple

```ayu fragment
fn json.Value.tuple(self: json.Value, n: Int) -> Result[json.Value, json.Error]
```

The array itself, if it has `n` items, no fewer and no more: what is read
item by item with `nth` is checked for its length first.

### Value.only

```ayu fragment
fn json.Value.only(self: json.Value, names: Array[String], *, of: String) -> Result[json.Value, json.Error]
```

The object itself, if each of its keys is one of `names`: what a type
that refuses the fields it does not know (`@json(strict)`) checks before
it reads its own. `of` is the type's name, for the error.

### from_texts

```ayu fragment
fn json.from_texts[T: json.FromJson](names: Array[(String, Array[String])]) -> Result[T, json.Error]
```

Reads names, each with one text or more, as a `T`: an object with a field
for each name. It is how what is not JSON is read as a type: a query
(`?done=true&limit=10`), the parts of a path, the environment.

A text does not say whether `10` is a number or text, and the type does:
each is read in the forms it may have, in turn, until the type takes one.
One text is a number or a Bool if it is written as one, or text, or a list
of one; several are a list. A type that is not an object's (`()`, or an
`Option`) reads `null` whatever the names are.

### from_texts_split

```ayu fragment
fn json.from_texts_split[T: json.FromJson](names: Array[(String, Array[String])], *, separator: String) -> Result[T, json.Error]
```

As `from_texts`, where one text may hold the items of a list with
`separator` between them: with `","`, `a, b` is read as a list of two by a
field that takes a list, and as the text it is by one that takes text. An
empty text is then a list of none. (The environment has one text for each
name, so `std/config` reads it so.)

### from_texts_placed

```ayu fragment
fn json.from_texts_placed[T: json.FromJson](names: Array[(Array[String], Array[String])], objects: Array[Array[String]], separator: String) -> Result[T, json.Error]
```

As `from_texts_split`, where a name is a place in the object: `["db",
"url"]` is the field `url` of the object in the field `db`. `objects` are
the places that are objects whether or not a name is in them, so that what
is missing there is said by its own name (`db.url`). An error's path is a
place's, as in JSON.

### from_texts_over

```ayu fragment
fn json.from_texts_over[T: json.FromJson](base: json.Value, names: Array[(Array[String], Array[String])], objects: Array[Array[String]], separator: String) -> Result[T, json.Error]
```

As `from_texts_placed`, over `base`: the names are read into the object
`base` is, a name in place of what `base` has there, and the rest of
`base` as it is. Settings from a file, and the environment over them, are
read so (`std/config`).

### path_field

```ayu fragment
fn json.path_field(path: String, name: String) -> String
```

The path of the field `name` of what is at `path`, as an `Error` writes
it: `db.url`. What reads another format into a `Value` says where a value
is with it.

### path_item

```ayu fragment
fn json.path_item(path: String, index: Int) -> String
```

The path of the item `index` of what is at `path`: `ids[2]`.

### index

```ayu fragment
fn json.index(source: String) -> Result[json.Doc, json.Error]
```

The JSON text read into a `Doc`, checked as `parse` checks it, with the
same errors: nested up to 200 deep, numbers, escapes, UTF-8, and no name
twice in an object. It is found 64 bytes at a time (simdjson's first
pass), and no tree is made. Experimental: `json_doc` (see `Doc`).

```ayu run experimental=json_doc
import "std/json"

pub fn main() with Stdio {
  match json.index("{\"id\": 7, \"tags\": [\"a\", \"b\"]}") {
    Ok(doc) => {
      print("${doc.as_int(doc.get(doc.root(), "id"))}")
    }
    Err(e) => print("${e}")
  }
}
```
```output
Some(7)
```

### index_bytes

```ayu fragment
fn json.index_bytes(b: Bytes) -> Result[json.Doc, json.Error]
```

The same, of the bytes of a JSON text. Experimental: `json_doc`.

### Doc.root

```ayu fragment
fn json.Doc.root(self: json.Doc) -> Int
```

The place of the whole text's value. A place is an `Int` that
`root`, `first`, `next` and `get` give, and -1 is none; the other
methods read the value at one. One that none of them gave reads as
some value of the text or as none, never outside it.

```ayu run experimental=json_doc
import "std/json"

pub fn main() with Stdio {
  match json.index("{\"id\": 7, \"tags\": [\"a\", \"b\"]}") {
    Ok(doc) => {
      let root = doc.root()
      print("${doc.as_int(doc.get(root, "id"))}")
      var tag = doc.first(doc.get(root, "tags"))
      while tag >= 0 {
        print("${doc.as_string(tag)}")
        tag = doc.next(tag)
      }
    }
    Err(e) => print("${e}")
  }
}
```
```output
Some(7)
Some("a")
Some("b")
```

### Doc.first

```ayu fragment
fn json.Doc.first(self: json.Doc, p: Int) -> Int
```

The place of the first item, if `p` is an array's, or of the first
field's value, if it is an object's; -1 if it is neither or it is
empty.

### Doc.next

```ayu fragment
fn json.Doc.next(self: json.Doc, p: Int) -> Int
```

The place after `p` in the array or object it is in; -1 if it is the
last, or the whole text's.

```ayu run experimental=json_doc
import "std/json"

pub fn main() with Stdio {
  match json.index("{\"a\": 1, \"b\": [2, 3]}") {
    Ok(doc) => {
      var field = doc.first(doc.root())
      while field >= 0 {
        print("${doc.name(field)}")
        field = doc.next(field)
      }
    }
    Err(e) => print("${e}")
  }
}
```
```output
Some("a")
Some("b")
```

### Doc.get

```ayu fragment
fn json.Doc.get(self: json.Doc, p: Int, name: String) -> Int
```

The place of the value of the field `name`, if `p` is an object's
that has one; -1 if not.

### Doc.name

```ayu fragment
fn json.Doc.name(self: json.Doc, p: Int) -> Option[String]
```

The name of the field whose value is at `p`, if it is one.

### Doc.name_is

```ayu fragment
fn json.Doc.name_is(self: json.Doc, p: Int, name: String) -> Bool
```

Whether the field whose value is at `p` has this name, without
making a string. Returns false for a place outside an object field.

### Doc.name_len

```ayu fragment
fn json.Doc.name_len(self: json.Doc, p: Int) -> Int
```

The length in bytes of the name of the field whose value is at `p`,
without making it; 0 if it is not a field's value.

### Doc.is_null

```ayu fragment
fn json.Doc.is_null(self: json.Doc, p: Int) -> Bool
```

Whether the value at `p` is `null`.

### Doc.is_bool

```ayu fragment
fn json.Doc.is_bool(self: json.Doc, p: Int) -> Bool
```

Whether it is `true` or `false`.

### Doc.is_number

```ayu fragment
fn json.Doc.is_number(self: json.Doc, p: Int) -> Bool
```

Whether it is a number.

### Doc.is_string

```ayu fragment
fn json.Doc.is_string(self: json.Doc, p: Int) -> Bool
```

Whether it is a string.

### Doc.is_array

```ayu fragment
fn json.Doc.is_array(self: json.Doc, p: Int) -> Bool
```

Whether it is an array.

### Doc.is_object

```ayu fragment
fn json.Doc.is_object(self: json.Doc, p: Int) -> Bool
```

Whether it is an object.

### Doc.as_bool

```ayu fragment
fn json.Doc.as_bool(self: json.Doc, p: Int) -> Option[Bool]
```

It, if it is `true` or `false`.

### Doc.as_int

```ayu fragment
fn json.Doc.as_int(self: json.Doc, p: Int) -> Option[Int]
```

It, if it is a whole number that fits in an `Int`.

### Doc.as_float

```ayu fragment
fn json.Doc.as_float(self: json.Doc, p: Int) -> Option[Float]
```

It, if it is a number: a whole one as the nearest `Float`.

### Doc.as_string

```ayu fragment
fn json.Doc.as_string(self: json.Doc, p: Int) -> Option[String]
```

It, if it is a string.

### Doc.string_is

```ayu fragment
fn json.Doc.string_is(self: json.Doc, p: Int, text: String) -> Bool
```

Whether the value at `p` is a string equal to `text`, without
making a string. Escapes compare by their decoded text.

### Doc.text_len

```ayu fragment
fn json.Doc.text_len(self: json.Doc, p: Int) -> Int
```

The length in bytes of the string at `p`, without making it; 0 if it
is not a string.

### Doc.to_value

```ayu fragment
fn json.Doc.to_value(self: json.Doc, p: Int) -> json.Value
```

The value at `p` as a `Value`, a tree of it and all it holds; `Null`
if `p` is none.

### Doc.write

```ayu fragment
fn json.Doc.write(self: json.Doc, p: Int) -> String
```

The value at `p` as JSON text without spaces, as `write` writes
`to_value(p)`, without making that tree; `null` if `p` is none.

### Doc.pretty

```ayu fragment
fn json.Doc.pretty(self: json.Doc, p: Int) -> String
```

As `write`, for people: one item per line, indented by two spaces, as
`pretty` writes `to_value(p)`.

### Doc.node

```ayu fragment
fn json.Doc.node(self: json.Doc) -> json.Node
```

The whole text's value as a `Node`: the document with a place, which
is walked by its own methods (`v.get("id").as_int()`).

### Node.exists

```ayu fragment
fn json.Node.exists(self: json.Node) -> Bool
```

Whether it is a value of the text, and not the `Node` for none.

### Node.place

```ayu fragment
fn json.Node.place(self: json.Node) -> Int
```

Its place in the document, for the `Doc`'s own methods; -1 for none.

### Node.document

```ayu fragment
fn json.Node.document(self: json.Node) -> json.Doc
```

The document it is a value of.

### Node.first

```ayu fragment
fn json.Node.first(self: json.Node) -> json.Node
```

The first item, if it is an array, or the first field's value, if it
is an object; the `Node` for none if it is neither or it is empty.

### Node.next

```ayu fragment
fn json.Node.next(self: json.Node) -> json.Node
```

The value after it in the array or object it is in; the `Node` for
none if it is the last, or the whole text's.

### Node.get

```ayu fragment
fn json.Node.get(self: json.Node, name: String) -> json.Node
```

The value of the field `name`, if it is an object that has one; the
`Node` for none if not.

### Node.name

```ayu fragment
fn json.Node.name(self: json.Node) -> Option[String]
```

The name of the field it is the value of, if it is one.

### Node.name_is

```ayu fragment
fn json.Node.name_is(self: json.Node, name: String) -> Bool
```

Whether the field it is the value of has this name, without making a
string.

### Node.name_len

```ayu fragment
fn json.Node.name_len(self: json.Node) -> Int
```

The length in bytes of the name of the field it is the value of,
without making it; 0 if it is not a field's value.

### Node.is_null

```ayu fragment
fn json.Node.is_null(self: json.Node) -> Bool
```

Whether it is `null`.

### Node.is_bool

```ayu fragment
fn json.Node.is_bool(self: json.Node) -> Bool
```

Whether it is `true` or `false`.

### Node.is_number

```ayu fragment
fn json.Node.is_number(self: json.Node) -> Bool
```

Whether it is a number.

### Node.is_string

```ayu fragment
fn json.Node.is_string(self: json.Node) -> Bool
```

Whether it is a string.

### Node.is_array

```ayu fragment
fn json.Node.is_array(self: json.Node) -> Bool
```

Whether it is an array.

### Node.is_object

```ayu fragment
fn json.Node.is_object(self: json.Node) -> Bool
```

Whether it is an object.

### Node.as_bool

```ayu fragment
fn json.Node.as_bool(self: json.Node) -> Option[Bool]
```

It, if it is `true` or `false`.

### Node.as_int

```ayu fragment
fn json.Node.as_int(self: json.Node) -> Option[Int]
```

It, if it is a whole number that fits in an `Int`.

### Node.as_float

```ayu fragment
fn json.Node.as_float(self: json.Node) -> Option[Float]
```

It, if it is a number: a whole one as the nearest `Float`.

### Node.as_string

```ayu fragment
fn json.Node.as_string(self: json.Node) -> Option[String]
```

It, if it is a string.

### Node.string_is

```ayu fragment
fn json.Node.string_is(self: json.Node, text: String) -> Bool
```

Whether it is a string equal to `text`, without making a string.

### Node.text_len

```ayu fragment
fn json.Node.text_len(self: json.Node) -> Int
```

The length in bytes of the string it is, without making it; 0 if it
is not a string.

### Node.to_value

```ayu fragment
fn json.Node.to_value(self: json.Node) -> json.Value
```

It as a `Value`, a tree of it and all it holds; `Null` for none.

### Node.write

```ayu fragment
fn json.Node.write(self: json.Node) -> String
```

It as JSON text without spaces; `null` for none.

### Node.pretty

```ayu fragment
fn json.Node.pretty(self: json.Node) -> String
```

As `write`, for people: one item per line, indented by two spaces.
