<!-- Made by `ayu docs` from src/std/js; edit the `///` comments there. -->

# std/js

**Runs only in a browser:** what starts an app needs `Dom`, which only a page has.

## Types

### Value

```ayu fragment
pub opaque struct Value { id: String }
```

A value of JavaScript's, held by the page for as long as the program has it.

### Arg

```ayu fragment
pub opaque struct Arg { json: String }
```

What is given to JavaScript.

## Functions

### module

```ayu fragment
fn js.module(path: String) -> js.Value with Dom
```

Needs `Dom`.

The module `path` that the page has loaded, as `import * as` gives it.

### of

```ayu fragment
fn js.of(v: js.Arg) -> js.Value with Dom
```

Needs `Dom`.

`v` as a value of JavaScript's: `js.of({ index: 1 })`, `js.of([1, 2])`. A
test calls with it the function that JavaScript calls in a browser.

### value

```ayu fragment
fn js.value(v: js.Value) -> js.Arg
```

`v` as it is.

### data

```ayu fragment
fn js.data[T: json.ToJson + PIIFree](v: T) -> js.Arg
```

A value of Ayu's, as JSON has it.

### floats

```ayu fragment
fn js.floats(xs: Array[Float]) -> js.Arg with Dom
```

Needs `Dom`.

Many numbers: an array of them, copied once out of the program's memory.
(A list of numbers is given to JavaScript so.)

### ints

```ayu fragment
fn js.ints(xs: Array[Int]) -> js.Arg with Dom
```

Needs `Dom`.

`floats`, of whole numbers.

### bytes

```ayu fragment
fn js.bytes(b: Bytes) -> js.Arg with Dom
```

Needs `Dom`.

Bytes: a `Uint8Array` of its own, copied once.

### object

```ayu fragment
fn js.object(fields: Array[(String, js.Arg)]) -> js.Arg
```

An object, `{ name: value }`.

### array

```ayu fragment
fn js.array(xs: Array[js.Arg]) -> js.Arg
```

An array.

### callback

```ayu fragment
fn js.callback[S](f: fn(S, Array[js.Value]) -> S with Dom) -> js.Arg with Dom
```

Needs `Dom`.

A function that JavaScript may call: `f` makes the next value from the one
the page has then, and what it was called with.

### member

```ayu fragment
fn js.member(v: js.Value, name: String, at: String) -> js.Value with Dom
```

Needs `Dom`.

`v.name`; of `undefined` or `null`, `undefined`, as JavaScript's `v?.name`.
(It is written `v.name`; `at` is where, which an error says.)

### invoked

```ayu fragment
fn js.invoked(v: js.Value, name: String, args: Array[js.Arg], at: String) -> js.Value with Dom
```

Needs `Dom`.

`v.name(args)`. (It is written so; `at` is where, which an error says.)

### made

```ayu fragment
fn js.made(v: js.Value, args: Array[js.Arg], at: String) -> js.Value with Dom
```

Needs `Dom`.

JavaScript's `new v(args)`. (It is written `v.new(args)`; `at` is where,
which an error says.)

### argument

```ayu fragment
fn js.argument(args: Array[js.Value], i: Int) -> js.Value
```

What JavaScript called a function with, the `i`th; `undefined` if it gave
fewer.

### Value.to_int

```ayu fragment
fn js.Value.to_int(self: js.Value) -> Option[Int] with Dom
```

Needs `Dom`.

The number it is, if it is a whole one.

### Value.to_float

```ayu fragment
fn js.Value.to_float(self: js.Value) -> Option[Float] with Dom
```

Needs `Dom`.

The number it is, if it is one.

### Value.to_bool

```ayu fragment
fn js.Value.to_bool(self: js.Value) -> Option[Bool] with Dom
```

Needs `Dom`.

Whether it is `true`, if it is `true` or `false`.

### Value.to_text

```ayu fragment
fn js.Value.to_text(self: js.Value) -> Option[String] with Dom
```

Needs `Dom`.

The text it is, if it is one.

### read_data

```ayu fragment
fn js.read_data[T: json.ToJson + PIIFree](v: T) -> String
```

A value that `ayu:mount`'s function reads, to see whether it has changed.

### read_floats

```ayu fragment
fn js.read_floats(xs: Array[Float]) -> String
```

`read_data`, of what `floats` gives: how many there are, and a hash of them.

### read_ints

```ayu fragment
fn js.read_ints(xs: Array[Int]) -> String
```

`read_data`, of what `ints` gives.

### read_bytes

```ayu fragment
fn js.read_bytes(b: Bytes) -> String
```

`read_data`, of what `bytes` gives.

### reads

```ayu fragment
fn js.reads(updates: Bool, main: Array[String], undo: Array[String]) -> String
```

What says when the functions of `ayu:mount`, `ayu:update` and
`ayu:unmount` run again: whether there is one to update with; the values
that it (or else `ayu:mount`'s) reads; and those `ayu:unmount`'s does.
(Written by the compiler.)

### drawn

```ayu fragment
fn js.drawn[S, M](now: S, mount: fn(S, js.Value) -> M with Dom, update: Option[fn(S, M) -> M with Dom], unmount: Option[fn(S, M) with Dom]) -> html.Attr[S]
```

`ayu:mount=${mount} ayu:update=${update} ayu:unmount=${unmount}`: `mount`
runs when the element is shown, and what it gives is kept for the others.
`update` runs when a value that it reads has changed, and what it gives is
kept from then on (see `same`); without one, `unmount`
and `mount` run again when a value that `mount` reads has. `unmount` runs when
the element goes. (Written by the compiler.)

### same

```ayu fragment
fn js.same[S, M](update: fn(S, M) with Dom) -> fn(S, M) -> M with Dom
```

An `update` that gives nothing: what is kept stays the same. (Written by the
compiler.)
