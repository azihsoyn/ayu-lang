<!-- Made by `ayu docs` from src/std/uuid; edit the `///` comments there. -->

# std/uuid

std/uuid: UUIDs, as RFC 9562 writes them (SPEC §13.6).

```ayu
import "std/json"
import "std/uuid"

struct Order derives Json { id: uuid.Uuid }

fn when(text: String) -> Result[Option[Time], uuid.Error] {
  let id = uuid.parse(text)?   // "0190163d-8694-739b-aea5-966c26f8ad91"
  Ok(id.time())                // Some(2024-06-14T10:14:09.3Z): a v7 says when it was made
}
```

```ayu fragment
"${id}"           // "0190163d-8694-739b-aea5-966c26f8ad91"
id.version()      // Some(7)
uuid.nil()        // 00000000-0000-0000-0000-000000000000
uuid.max()        // ffffffff-ffff-ffff-ffff-ffffffffffff
uuid.v4()         // random: says nothing of when or where it was made
uuid.v7()         // the time, then random: in the order they were made
```

Reading and writing are pure.

**A UUID is read one way**: 36 characters, hex digits in groups of 8, 4,
4, 4 and 12 with a `-` between them, in either case, and it is written in
lower case. Without the dashes, in braces (`{...}`) or after `urn:uuid:`
is an error. An error says what is wrong and where (`not a UUID: expected
'-' at character 9`), and does not hold the text it was about.

A UUID of any version is read. `id.version()` is `Some(1)` to `Some(8)`
for one laid out as the RFC says (its variant `10`), and `None` for
another, such as `uuid.nil()` (every bit 0) and `uuid.max()` (every bit
1), which `==` tells. `id.time()` is when a v7 was made, from its first
48 bits.

A `Uuid` is a value: `==`, an order by its bytes (so v7s are in the order
they were made, as a `uuid` column orders them in Postgres), a key of a
`Map`, a field of a struct that `derives Json` (as its text), and a
parameter of `std/db`, a `uuid` column being read back as a `Uuid` field.
`id.to_bytes()` and `uuid.from_bytes(b)` are its 16 bytes.

`uuid.v4()` and `uuid.v7()` make one (`with Random`, and `v7` `with
Clock`), from `random_bytes` (SPEC §6.1): the system's secure random
bytes, which a recording keeps and `ayu test` draws from its seed, so a
test gets the same UUIDs each time. A v4 is 122 random bits. A v7 is the
milliseconds since 1970, then the rest of the millisecond in 20 bits (RFC
9562's method 3), then 54 random bits. Its time is `Time.now_unique()`,
which no two readings in a process share: every v7 a process makes is
after the ones it made before, from any task. A UUID is not a secret: one
that must not be guessed and must not be in a recording, a token, is
`secure_bytes`.

The other versions (v1, v3, v5, v6, v8) are not made, nor ULIDs.

`examples/uuid.ayu` tests each of the above; its readings, versions,
bytes, order and times are those of Go's `google/uuid` on 3,500 UUIDs.

## Types

### Uuid

```ayu fragment
pub opaque struct Uuid derives Eq, Hash
```

The 128 bits, the first 64 in `hi`.

### Error

```ayu fragment
pub struct Error derives Eq {
  message: String
}
```

Why text is not a UUID.

## Traits implemented

- `impl Show for Error`
- `impl Show for Uuid`
- `impl Ord for Uuid`
- `impl json.ToJson for Uuid`
- `impl json.FromJson for Uuid`

## Functions

### parse

```ayu fragment
fn uuid.parse(text: String) -> Result[uuid.Uuid, uuid.Error]
```

The UUID that `text` is, or why it is not one.

### nil

```ayu fragment
fn uuid.nil() -> uuid.Uuid
```

The nil UUID: every bit 0. A value that is not there is `None`, not
this: it is for a system that writes it.

### max

```ayu fragment
fn uuid.max() -> uuid.Uuid
```

The max UUID: every bit 1, after every other in order.

### v4

```ayu fragment
fn uuid.v4() -> uuid.Uuid with Random
```

Needs `Random`.

A version 4 UUID: 122 random bits.

### v7

```ayu fragment
fn uuid.v7() -> uuid.Uuid with Clock, Random
```

Needs `Clock` and `Random`.

A version 7 UUID: the milliseconds since 1970 in its first 48 bits,
then the rest of the millisecond in 20 (in 12, and the first 8 after the
variant: RFC 9562's method 3), then 54 random bits. The time is
`Time.now_unique()`, which no two readings in a process share, so every
v7 that a process makes is after the ones it made before, from any task.

### from_bytes

```ayu fragment
fn uuid.from_bytes(b: Bytes) -> Option[uuid.Uuid]
```

The UUID of 16 bytes, in order. `None` for another length.

### Uuid.version

```ayu fragment
fn uuid.Uuid.version(self: uuid.Uuid) -> Option[Int]
```

Its version, 1 to 8, if it is laid out as the RFC says: the variant
`10` (the first bits of the ninth byte) and a version it numbers.
`None` for another, such as the nil and the max UUIDs, which are
told by `==`.

### Uuid.time

```ayu fragment
fn uuid.Uuid.time(self: uuid.Uuid) -> Option[Time]
```

When a v7 was made: its first 48 bits, in milliseconds since 1970.
`None` for another version, and for a time a `Time` does not hold
(after 2262).

### Uuid.to_bytes

```ayu fragment
fn uuid.Uuid.to_bytes(self: uuid.Uuid) -> Bytes
```

Its 16 bytes, in order.
