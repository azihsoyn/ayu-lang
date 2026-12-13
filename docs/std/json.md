<!-- Made by `ayu docs` from src/std/json; edit the `///` comments there. -->

# std/json

std/json: reading and writing JSON (SPEC §13.6).

```ayu fragment
import "std/json"

let text = json.write(todos)                   // any value whose type has ToJson
let todos: Array[Todo] = json.read(text)?      // the type says what to read
```

A type is written by implementing `ToJson`, what it is as a JSON value,
and read by implementing `FromJson`, how it is read from one. `derives
Json` writes both from the type's fields; by hand they are:

```ayu fragment
struct Todo { id: Int, text: String, done: Bool }

impl json.ToJson for Todo {
  fn to_json(self) -> json.Value = json.Object([
    ("id", json.value(self.id)),
    ("text", json.value(self.text)),
    ("done", json.value(self.done)),
  ])
}

impl json.FromJson for Todo {
  fn from_json(v: json.Value) -> Result[Todo, json.Error] =
    Ok(Todo { id: v.field("id")?, text: v.field("text")?, done: v.field("done")? })
}
```

An error says where the value did not fit, and what kind of value was
there: `[2].done: expected a Bool, found a String`. The value itself is
not in the message (it may be a person's, and an error is logged): it is
kept apart, and `e.detailed()` says it where the program asks. Text that is not JSON is reported with its line and column.

JSON whose shape is not known is read as a `json.Value` (`json.parse`).

Numbers: one written without a fraction or an exponent that fits an `Int`
is an `Int`, and any other a `Float`. A `Float` reads both.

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
  // The value that did not fit, as JSON, where it is one value and not a
  // field of a `Secret` or a `PII`. It is not in what the error shows.
  found: Option[String]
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
  fn read_json(b: Bytes, at: Int, depth: Int) -> Option[Got[Self]] = match element(b, at, depth) {
    Ok(p) => match Self.from_json(p.value) {
      Ok(x) => Some(Got { value: x, next: p.next })
      Err(_) => None
    }
    Err(_) => None
  }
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

## Traits implemented

- `impl Detailed for Error`
- `impl Show for Error`
- `impl Show for Value`
- `impl[T: FromJson] FromJson for Secret[T]`
- `impl[T: ToJson] ToJson for PII[T]`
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
fn json.write[T: json.ToJson](x: T) -> String
```

`x` as JSON text, without spaces.

### write_bytes

```ayu fragment
fn json.write_bytes[T: json.ToJson](x: T) -> Bytes
```

As `write`, as bytes, to send or to store.

### pretty

```ayu fragment
fn json.pretty[T: json.ToJson](x: T) -> String
```

`x` as JSON text for people: one item per line, indented by two spaces.

### open_write

```ayu fragment
fn json.open_write(out: Bytes) -> Bytes
```

What the `write_json` that `derives` writes for a struct is made of: an
object is opened, each field is written with its key, and it is closed,
as `emit` writes an `Object`. Public for it, not for programs.

### put_field

```ayu fragment
fn json.put_field[T: json.ToJson](out: Bytes, key: String, x: T, depth: Int) -> Bytes
```

A field of the object `open_write` began, and its key.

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
fn json.open_object(b: Bytes, at: Int, depth: Int) -> Option[Int]
```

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

### field_value

```ayu fragment
fn json.field_value[T: json.FromJson](now: Option[T], b: Bytes, i: Int, depth: Int) -> Option[json.Got[T]]
```

A field's value as a `T`, given what it is now: `None` if it was read
before (a name twice) or cannot be.

### other_field

```ayu fragment
fn json.other_field(others: Array[String], name: String, b: Bytes, i: Int, depth: Int) -> Option[Int]
```

A value of a field that is not the type's, read to check it and left: the
index after it. `None` if the name was among `others` (twice).

### after_field

```ayu fragment
fn json.after_field(b: Bytes, i: Int) -> Option[Int]
```

After a field's value at `i`: the index of the next field's name, or, if
the object ends, minus the index after its `}` and one.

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
fn json.value[T: json.ToJson](x: T) -> json.Value
```

`x` as a JSON value.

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
