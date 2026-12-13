<!-- Made by `ayu docs` from src/prelude; edit the `///` comments there. -->

# The prelude

The prelude: part of every program, unless the program defines one of its
names itself (then the program's definitions are used, and the prelude is
left out). A function here is compiled only if the program uses it.

## Built-in types

### Int

#### to_float

`to_float()`, built into the compiler.

#### to_float32

`to_float32()`, built into the compiler.

#### wrapping_add

`wrapping_add(b)`, built into the compiler.

#### wrapping_sub

`wrapping_sub(b)`, built into the compiler.

#### wrapping_mul

`wrapping_mul(b)`, built into the compiler.

#### wrapping_neg

`wrapping_neg()`, built into the compiler.

#### bit_and

`bit_and(b)`, built into the compiler.

#### bit_or

`bit_or(b)`, built into the compiler.

#### bit_xor

`bit_xor(b)`, built into the compiler.

#### bit_not

`bit_not()`, built into the compiler.

#### shift_left

`shift_left(n)`, built into the compiler.

#### shift_right

`shift_right(n)`, built into the compiler.

#### shift_right_unsigned

`shift_right_unsigned(n)`, built into the compiler.

#### rotate_right32

`rotate_right32(n)`, built into the compiler.

#### rotate_left32

`rotate_left32(n)`, built into the compiler.

#### count_ones

`count_ones()`, built into the compiler.

#### leading_zeros

`leading_zeros()`, built into the compiler.

#### trailing_zeros

`trailing_zeros()`, built into the compiler.

#### abs

```ayu
fn abs(self) -> Int
```

The distance from zero. Fails for the smallest Int, as `-n` does: its
distance does not fit.

#### checked_add

```ayu
fn checked_add(self, b: Int) -> Option[Int]
```

`+`, `-` and `*` fail when the result does not fit in an Int. These give
`None` instead (and `wrapping_add` and the like wrap around on purpose).

#### checked_sub

```ayu
fn checked_sub(self, b: Int) -> Option[Int]
```

#### checked_mul

```ayu
fn checked_mul(self, b: Int) -> Option[Int]
```

#### to_char

```ayu
fn to_char(self) -> Option[Char]
```

`n.to_char()`: the character with code point `n`, if it is a Unicode scalar
value (0 to 0x10FFFF, outside the surrogates 0xD800 to 0xDFFF).

#### to_string

```ayu
fn to_string(self) -> String
```

### Float

#### to_int

`to_int()`, built into the compiler.

#### floor

`floor()`, built into the compiler.

#### ceil

`ceil()`, built into the compiler.

#### trunc

`trunc()`, built into the compiler.

#### sqrt

`sqrt()`, built into the compiler.

#### abs

`abs()`, built into the compiler.

#### to_float32

`to_float32()`, built into the compiler.

#### to_radians

```ayu
fn to_radians(self) -> Float
```

#### to_degrees

```ayu
fn to_degrees(self) -> Float
```

#### round

```ayu
fn round(self) -> Float
```

Rounds half away from zero: 2.5 -> 3.0, -2.5 -> -3.0.

#### sin

```ayu
fn sin(self) -> Float
```

The sine of `x` radians.

#### cos

```ayu
fn cos(self) -> Float
```

The cosine of `x` radians.

#### tan

```ayu
fn tan(self) -> Float
```

The tangent of `x` radians.

#### asin

```ayu
fn asin(self) -> Float
```

The arcsine of `x`, in radians: NaN outside [-1, 1].

#### acos

```ayu
fn acos(self) -> Float
```

The arccosine of `x`, in radians: NaN outside [-1, 1].

#### atan

```ayu
fn atan(self) -> Float
```

The arctangent of `x`, in radians.

#### atan2

```ayu
fn atan2(self, x: Float) -> Float
```

The angle of the point (x, y) from the x axis, in radians in [-pi, pi]:
`y.atan2(x)`, as C's atan2(y, x) and Go's math.Atan2(y, x).

#### exp

```ayu
fn exp(self) -> Float
```

e to the power `x`.

#### ln

```ayu
fn ln(self) -> Float
```

The natural logarithm of `x`: -inf at 0, NaN below.

#### log10

```ayu
fn log10(self) -> Float
```

The base-10 logarithm of `x`: -inf at 0, NaN below.

#### log2

```ayu
fn log2(self) -> Float
```

The base-2 logarithm of `x`: -inf at 0, NaN below.

#### pow

```ayu
fn pow(self, y: Float) -> Float
```

`x` to the power `y`, as C's pow: `(-8.0).pow(1.0 / 3.0)` is NaN, and
`x.pow(0.0)` is 1.0 even for NaN.

#### rem

```ayu
fn rem(self, y: Float) -> Float
```

The remainder of `x / y` that has the sign of `x`, as C's fmod and Go's
math.Mod: `(-7.0).rem(2.0)` is -1.0, and `x.rem(0.0)` is NaN.

#### to_string

```ayu
fn to_string(self) -> String
```

Text for a Float: 15 significant digits with trailing zeros dropped, as
Lua's `%.14g` does, so `0.1 + 0.2` shows as `0.3`. Always has a point or an
exponent (`2.0`, `1.5e20`), so it reads back as a Float.

### Float32

#### to_float

`to_float()`, built into the compiler.

#### to_int

`to_int()`, built into the compiler.

#### floor

`floor()`, built into the compiler.

#### ceil

`ceil()`, built into the compiler.

#### trunc

`trunc()`, built into the compiler.

#### sqrt

`sqrt()`, built into the compiler.

#### abs

`abs()`, built into the compiler.

#### round

```ayu
fn round(self) -> Float32
```

Half away from zero, as `Float`'s: what it gives for a Float32 is one.

#### halves

```ayu
fn halves(self) -> Float32Sides
```

#### to_string

```ayu
fn to_string(self) -> String
```

Text for a Float32: the fewest digits that read back as the same Float32
(nine always do), so `0.1` shows as `0.1` and not as the Float it is
carried as, `0.10000000149011612`.

### Char

#### to_int

`to_int()`, built into the compiler.

#### is_digit

```ayu
fn is_digit(self) -> Bool
```

ASCII classification; other characters answer false.

#### is_alpha

```ayu
fn is_alpha(self) -> Bool
```

#### is_whitespace

```ayu
fn is_whitespace(self) -> Bool
```

#### to_upper

```ayu
fn to_upper(self) -> Char
```

ASCII case mapping; other characters are unchanged.

#### to_lower

```ayu
fn to_lower(self) -> Char
```

#### to_string

```ayu
fn to_string(self) -> String
```

### Bool

#### to_string

```ayu
fn to_string(self) -> String
```

### String

#### len

`len()`, built into the compiler.

#### find

`find(s)`, built into the compiler.

#### contains

`contains(s)`, built into the compiler.

#### starts_with

`starts_with(s)`, built into the compiler.

#### ends_with

`ends_with(s)`, built into the compiler.

#### substring

`substring(from, to)`, built into the compiler.

#### trim

`trim()`, built into the compiler.

#### to_int

`to_int()`, built into the compiler.

#### to_bytes

`to_bytes()`, built into the compiler.

#### split

```ayu
fn split(self, sep: String) -> Array[String]
```

The parts of `s` between occurrences of `sep`: "a,b,,c" gives "a", "b",
"" and "c". An empty `sep` gives `s` alone.

#### replace

```ayu
fn replace(self, from: String, to: String) -> String
```

`s` with every occurrence of `from` replaced by `to`, left to right and
not overlapping: "a.b.c" with "." and "/" gives "a/b/c". An empty `from`
occurs nowhere, as with `split`.

#### split_once

```ayu
fn split_once(self, sep: String) -> Option[(String, String)]
```

`s` at the first `sep`: what is before it and what is after, or `None`
where `sep` is not in `s`. "k=v=w" at "=" gives "k" and "v=w".

#### repeat

```ayu
fn repeat(self, n: Int) -> String
```

`s` written `n` times, one after another: "ab" 3 times is "ababab".
None of it for `n` of 0 or less. The text is built by doubling, in
as many steps as `n` has bits.

#### to_upper

```ayu
fn to_upper(self) -> String
```

ASCII case mapping, as `Char`'s `to_upper()` and `to_lower()`: other
characters stay as they are. Only bytes below 128 change, so the text
stays UTF-8.

#### to_lower

```ayu
fn to_lower(self) -> String
```

#### lines

```ayu
fn lines(self) -> Array[String]
```

The lines of `s`, without their line breaks (`\n` or `\r\n`). A line
break ends a line rather than starting one: "a\nb\n" gives "a" and "b",
"a\n\nb" gives "a", "" and "b", and "" gives none.

#### chars

```ayu
fn chars(self) -> Array[Char]
```

The characters of `s`, decoded from UTF-8.

#### to_float

```ayu
fn to_float(self) -> Option[Float]
```

The number the text is, as Rust's `f64::from_str` reads it: a sign, digits
with a point among them or after or before them (`1.5`, `5.`, `.5`), and an
exponent (`e-3`, `E+5`); or `inf`, `infinity` or `nan` in any case, after a
sign. Nothing else: no spaces, no `_`, no hexadecimal. Past the largest
Float it is infinity, below the least above zero, zero.

#### to_float32

```ayu
fn to_float32(self) -> Option[Float32]
```

The number the text is, as `s.to_float()` reads it, as the Float32 nearest
to it: what Rust's `f32::from_str` gives. Past the largest Float32 it is
infinity.

The Float nearest to the number, rounded to a Float32, is that Float32
but for one case: where the Float is exactly halfway between two
Float32s and the number is not, the number's own side decides, and it is
compared with the Float on its digits written out in full.

#### to_string

```ayu
fn to_string(self) -> String
```

### Array

#### len

`len()`, built into the compiler.

#### at

`at(i)`, built into the compiler.

#### set

`set(i, x)`, built into the compiler.

#### push

`push(x)`, built into the compiler.

#### pop

`pop()`, built into the compiler.

#### get

```ayu
fn get[T](self, i: Int) -> Option[T]
```

The element at `i`, or `None` outside the array.

#### last

```ayu
fn last[T](self) -> Option[T]
```

#### is_empty

```ayu
fn is_empty[T](self) -> Bool
```

#### map

```ayu
fn map[T, U](self, f: fn(T) -> U with e) -> Array[U] with e
```

#### fold

```ayu
fn fold[T, A](self, init: A, f: fn(A, T) -> A with e) -> A with e
```

#### filter

```ayu
fn filter[T](self, keep: fn(T) -> Bool with e) -> Array[T] with e
```

The elements `keep` is true of, in order.

#### take

```ayu
fn take[T](self, n: Int) -> Array[T]
```

The first `n` elements, in order: all of them when there are fewer, none
when `n` is 0 or less.

#### sum_by

```ayu
fn sum_by[T](self, groups: Int, key: fn(T) -> Int with e, value: fn(T) -> Int with e) -> Array[Int] with e
```

For each group `0..groups`, the sum of `value` over the elements `key`
puts in it, in one pass: `key` and `value` are called once for each
element. An element whose key is outside `0..groups` counts in none.

#### reverse

```ayu
fn reverse[T](self) -> Array[T]
```

The elements from the last to the first.

#### sort

```ayu
fn sort[T: Ord](self) -> Array[T]
```

The elements in order, by `compare` (the `Ord` trait). Stable: equal
elements keep their order.

#### sort_by

```ayu
fn sort_by[T](self, cmp: fn(T, T) -> Int with e) -> Array[T] with e
```

The elements in the order `cmp` gives: negative when its first argument
goes first, 0 when either may, positive when the second goes first, as
`compare` does. Stable, by merging runs of 1, 2, 4, ... elements: `cmp`
is called O(n log n) times.

#### zip

```ayu
fn zip[T, U](self, b: Array[U]) -> Array[(T, U)]
```

Pairs of the elements at the same place, as many as the shorter has.

#### enumerate

```ayu
fn enumerate[T](self) -> Array[(Int, T)]
```

Each element with its index, from 0.

#### find

```ayu
fn find[T](self, f: fn(T) -> Bool with e) -> Option[T] with e
```

The first element `f` is true of.

#### all

```ayu
fn all[T](self, f: fn(T) -> Bool with e) -> Bool with e
```

Whether `f` is true of every element (true of an empty array). In a
contract, `a.all(fn(x) { lo <= x && x <= hi })` gives the verifier a
range for every element.

#### any

```ayu
fn any[T](self, f: fn(T) -> Bool with e) -> Bool with e
```

Whether `f` is true of some element (false of an empty array).

#### contains

```ayu
fn contains[T: Eq](self, x: T) -> Bool
```

#### join

```ayu
fn join(self, sep: String) -> String
```

The strings of `a`, with `sep` between them, in time in proportion to
the result (see `list_join`).

#### to_list

```ayu
fn to_list[T](self) -> List[T]
```

### Bytes

#### len

`len()`, built into the compiler.

#### at

`at(i)`, built into the compiler.

#### set

`set(i, b)`, built into the compiler.

#### push

`push(b)`, built into the compiler.

#### pop

`pop()`, built into the compiler.

#### get

```ayu
fn get(self, i: Int) -> Option[Int]
```

The byte at `i`, or `None` outside.

#### is_empty

```ayu
fn is_empty(self) -> Bool
```

#### subbytes

```ayu
fn subbytes(self, from: Int, to: Int) -> Bytes
```

The bytes from `from` up to `to`, clamped to the bytes, as `substring` on
a string is.

#### concat

```ayu
fn concat(self, other: Bytes) -> Bytes
```

These bytes, then `other`'s.

#### fold

```ayu
fn fold[A](self, init: A, f: fn(A, Int) -> A with e) -> A with e
```

#### to_list

```ayu
fn to_list(self) -> List[Int]
```

#### preview

```ayu
fn preview(self, n: Int) -> String
```

The first `n` bytes as they are shown, then, if there are more, how many
there are in all: `b"GET /" ... (1500 bytes)`. The count is outside the
quotes, where no byte's escape can write it.

#### decode_utf8

```ayu
fn decode_utf8(self) -> Option[String]
```

The text these bytes encode, or `None` if they are not UTF-8: a byte that
cannot start a character, a character cut short, one encoded longer than
it needs, a surrogate, or a code point beyond U+10FFFF.

### List

#### len

```ayu
fn len[T](self) -> Int
```

#### reverse

```ayu
fn reverse[T](self) -> List[T]
```

#### get

```ayu
fn get[T](self, i: Int) -> Option[T]
```

The element at index `i` (from 0), if there is one.

#### map

```ayu
fn map[T, U](self, f: fn(T) -> U with e) -> List[U] with e
```

`with e`: `map` needs what `f` needs, so `f` may print, spawn, ...

#### append

```ayu
fn append[T](self, x: T) -> List[T]
```

`xs` with `x` added at the end.

#### filter

```ayu
fn filter[T](self, keep: fn(T) -> Bool with e) -> List[T] with e
```

#### zip

```ayu
fn zip[T, U](self, ys: List[U]) -> List[(T, U)]
```

Pairs of the elements of `xs` and `ys` at the same index, as many as the
shorter list has.

#### enumerate

```ayu
fn enumerate[T](self) -> List[(Int, T)]
```

Each element with its index: `["a", "b"]` gives `[(0, a), (1, b)]`.

#### fold

```ayu
fn fold[T, A](self, init: A, f: fn(A, T) -> A with e) -> A with e
```

#### to_array

```ayu
fn to_array[T](self) -> Array[T]
```

`xs` as an `Array`, which reads any element in constant time.

#### all

```ayu
fn all[T](self, f: fn(T) -> Bool with e) -> Bool with e
```

The first element for which `f` is true, or `None`.
Whether `f` is true of every element (true of an empty list).

#### any

```ayu
fn any[T](self, f: fn(T) -> Bool with e) -> Bool with e
```

Whether `f` is true of some element (false of an empty list).

#### find

```ayu
fn find[T](self, f: fn(T) -> Bool with e) -> Option[T] with e
```

#### contains

```ayu
fn contains[T: Eq](self, x: T) -> Bool
```

Whether some element equals `x`.

#### join

```ayu
fn join(self, sep: String) -> String
```

The strings of `xs`, with `sep` between them. Each is added to the
result where it is (SPEC §9: a string nothing else holds grows in place,
with room to spare), so joining takes time in proportion to the result.

### Option

#### is_some

```ayu
fn is_some[T](self) -> Bool
```

#### is_none

```ayu
fn is_none[T](self) -> Bool
```

#### unwrap_or

```ayu
fn unwrap_or[T](self, default: T) -> T
```

The value, or `default` for `None`.

#### map

```ayu
fn map[T, U](self, f: fn(T) -> U with e) -> Option[U] with e
```

#### and_then

```ayu
fn and_then[T, U](self, f: fn(T) -> Option[U] with e) -> Option[U] with e
```

What `f` gives for the value, which may be `None` itself; `None` stays.

#### or

```ayu
fn or[T](self, other: Option[T]) -> Option[T]
```

This Option if it is `Some`, else `other`.

#### unwrap_or_else

```ayu
fn unwrap_or_else[T](self, f: fn() -> T with e) -> T with e
```

The value, or what `f` gives for `None`: `f` runs only then.

#### ok_or

```ayu
fn ok_or[T, E](self, e: E) -> Result[T, E]
```

`Ok` with the value, or `Err(e)` for `None`.

### Result

#### note

`note(t"...")`, built into the compiler.

#### is_ok

```ayu
fn is_ok[T, E](self) -> Bool
```

#### is_err

```ayu
fn is_err[T, E](self) -> Bool
```

#### ok

```ayu
fn ok[T, E](self) -> Option[T]
```

The value of `Ok`, as an Option.

#### err

```ayu
fn err[T, E](self) -> Option[E]
```

The error of `Err`, as an Option.

#### unwrap_or

```ayu
fn unwrap_or[T, E](self, default: T) -> T
```

The value, or `default` for an error.

#### map

```ayu
fn map[T, U, E](self, f: fn(T) -> U with e) -> Result[U, E] with e
```

#### and_then

```ayu
fn and_then[T, U, E](self, f: fn(T) -> Result[U, E] with e) -> Result[U, E] with e
```

What `f` gives for the value, which may be an error itself; an error
stays, with its provenance (SPEC §5).

#### unwrap_or_else

```ayu
fn unwrap_or_else[T, E](self, f: fn(E) -> T with e) -> T with e
```

The value, or what `f` gives for the error: `f` runs only then.

#### map_err

```ayu
fn map_err[T, E, F](self, f: fn(E) -> F with e) -> Result[T, F] with e
```

The error changes, its provenance (SPEC §5) stays: where it was made,
the `?`s it passed and its notes are those of the error it came from.

### Listener

#### accept

`accept()`, built into the compiler.

#### port

`port()`, built into the compiler.

#### is_open

`is_open()`, built into the compiler.

#### close

`close()`, built into the compiler.

### Conn

#### read

`read()`, built into the compiler.

#### write

`write(text)`, built into the compiler.

#### read_bytes

`read_bytes()`, built into the compiler.

#### write_bytes

`write_bytes(bytes)`, built into the compiler.

#### set_deadline

`set_deadline(d)`, built into the compiler.

#### close

`close()`, built into the compiler.

### Task

#### join

`join()`, built into the compiler.

#### try_join

`try_join()`, built into the compiler.

#### cancel

`cancel()`, built into the compiler.

### Chan

#### send

`send(value)`, built into the compiler.

#### recv

`recv()`, built into the compiler.

#### close

`close()`, built into the compiler.

## Types

### Step

```ayu
pub enum Step[S]
```

What the function of a fold says after each piece: go on with the state,
or stop with it.

### FileVersion

```ayu
pub opaque struct FileVersion derives Eq { stamp: String }
```

Which contents of a file: its size, its modification time and its
identity (device and inode), as `file_size` saw them. A fold and
`read_range` refuse a file that is no longer that version.

### Range

```ayu
pub struct Range derives Eq { start: Int, end: Int }
```

#### x.len

```ayu
fn len(self) -> Int
```

#### x.is_empty

```ayu
fn is_empty(self) -> Bool
```

#### x.contains

```ayu
fn contains(self, n: Int) -> Bool
```

#### x.to_list

```ayu
fn to_list(self) -> List[Int]
```

### Secret

```ayu
pub struct Secret[T] { hidden: T }
```

#### Secret.new

```ayu
fn new(value: T) -> Secret[T]
```

#### x.expose

```ayu
fn expose(self) -> T
```

#### x.to_bytes

```ayu
fn to_bytes(self) -> Secret[Bytes]
```

### PII

```ayu
pub struct PII[T] { hidden: T }
```

#### PII.new

```ayu
fn new(value: T) -> PII[T]
```

#### x.expose

```ayu
fn expose(self) -> T
```

### LogValue

```ayu
pub struct LogValue { text: String, json: String }
```

### LogMessage

```ayu
pub struct LogMessage { template: String, text: String, attrs: String }
```

A log message: its template (`user {user.id} signed in`), the message as
shown, and the attributes as the members of a JSON object.

### Tracing

```ayu
pub struct Tracing { on: Bool, ratio: Float, exporting: Bool }
```

What `tracing()` gives: whether spans are kept now (the run exports them
and tracing was not turned off), the share of traces kept, and whether the
run exports spans at all (`--trace`, `--profile`, an OTLP endpoint).

### ErrorStep

```ayu
pub enum ErrorStep
```

### Map

```ayu
pub struct Map[K, V]
```

#### Map.new

```ayu
fn new() -> Map[K, V] =
```

#### x.len

```ayu
fn len(self) -> Int
```

#### x.is_empty

```ayu
fn is_empty(self) -> Bool
```

#### x.get

```ayu
fn get(self, key: K) -> Option[V]
```

The value for `key`, if it has one.

#### x.get_or

```ayu
fn get_or(self, key: K, default: V) -> V
```

#### x.contains

```ayu
fn contains(self, key: K) -> Bool =
```

#### x.insert

```ayu
fn insert(self, key: K, value: V) -> Map[K, V]
```

The map with `key` set to `value`, in place of any value it had.

#### x.remove

```ayu
fn remove(self, key: K) -> Map[K, V]
```

The map without `key`.

#### x.keys

```ayu
fn keys(self) -> Array[K]
```

The keys, in order.

#### x.values

```ayu
fn values(self) -> Array[V]
```

The values, in the order of their keys.

#### x.entries

```ayu
fn entries(self) -> Array[(K, V)]
```

The keys with their values, in key order.

#### x.update

```ayu
fn update[e](self, key: K, f: fn(Option[V]) -> V with e) -> Map[K, V] with e
```

The map with `key` set to `f` of the value it had, if any: one hash
and one search, as an `insert`. The value is taken out of the map
first, so `f` is given one that nothing else holds, and what it does to
it (an `insert` into a map in this map, a `push`) happens in place. Its
place holds another of the map's values meanwhile (an array has no
empty slot), or the map is one entry shorter when it has no other.

#### Map.from_list

```ayu
fn from_list(pairs: List[(K, V)]) -> Map[K, V] =
```

The map of the pairs; a later pair's value wins over an earlier one's.

#### x.fold

```ayu
fn fold[A, e](self, init: A, f: fn(A, K, V) -> A with e) -> A with e
```

`f(...f(f(init, k1, v1), k2, v2)..., kn, vn)`, in key order.

### Slice

```ayu
pub struct Slice[T]
```

#### x.len

```ayu
fn len(self) -> Int
```

#### x.is_empty

```ayu
fn is_empty(self) -> Bool
```

#### x.at

```ayu
fn at(self, index: Int) -> T
```

#### x.get

```ayu
fn get(self, i: Int) -> Option[T] =
```

#### x.last

```ayu
fn last(self) -> Option[T]
```

#### x.slice

```ayu
fn slice(self, from: Int, to: Int) -> Slice[T]
```

The elements from `from` up to `to` of this slice: no copy either.

#### x.to_array

```ayu
fn to_array(self) -> Array[T]
```

#### x.map

```ayu
fn map[U, e](self, f: fn(T) -> U with e) -> Array[U] with e
```

#### x.filter

```ayu
fn filter[e](self, keep: fn(T) -> Bool with e) -> Array[T] with e
```

#### x.reverse

```ayu
fn reverse(self) -> Array[T]
```

#### x.fold

```ayu
fn fold[A, e](self, init: A, f: fn(A, T) -> A with e) -> A with e
```

#### x.all

```ayu
fn all[e](self, f: fn(T) -> Bool with e) -> Bool with e
```

#### x.any

```ayu
fn any[e](self, f: fn(T) -> Bool with e) -> Bool with e
```

#### x.find

```ayu
fn find[e](self, f: fn(T) -> Bool with e) -> Option[T] with e
```

#### x.contains

```ayu
fn contains(self, x: T) -> Bool
```

### SortedMap

```ayu
pub struct SortedMap[K, V] { tree: SortedTree[K, V], size: Int }
```

#### SortedMap.new

```ayu
fn new() -> SortedMap[K, V]
```

#### x.len

```ayu
fn len(self) -> Int
```

#### x.is_empty

```ayu
fn is_empty(self) -> Bool
```

#### x.get

```ayu
fn get(self, key: K) -> Option[V]
```

The value for `key`, if it has one.

#### x.get_or

```ayu
fn get_or(self, key: K, default: V) -> V
```

The value for `key`, or `default` if it has none.

#### x.contains

```ayu
fn contains(self, key: K) -> Bool
```

#### x.insert

```ayu
fn insert(self, key: K, value: V) -> SortedMap[K, V]
```

The map with `key` set to `value`, in place of any value it had.

#### x.remove

```ayu
fn remove(self, key: K) -> SortedMap[K, V] =
```

The map without `key`.

#### x.keys

```ayu
fn keys(self) -> Array[K]
```

The keys, in order.

#### x.values

```ayu
fn values(self) -> Array[V]
```

The values, in the order of their keys.

#### x.entries

```ayu
fn entries(self) -> Array[(K, V)]
```

The keys with their values, in key order.

#### x.update

```ayu
fn update[e](self, key: K, f: fn(Option[V]) -> V with e) -> SortedMap[K, V] with e =
```

The map with `key` set to `f` of the value it had, if any.

#### SortedMap.from_list

```ayu
fn from_list(pairs: List[(K, V)]) -> SortedMap[K, V] =
```

The map of the pairs; a later pair's value wins over an earlier one's.

#### x.fold

```ayu
fn fold[A, e](self, init: A, f: fn(A, K, V) -> A with e) -> A with e
```

`f(...f(f(init, k1, v1), k2, v2)..., kn, vn)`, in key order.

### BigInt

```ayu
pub struct BigInt { negative: Bool, limbs: Array[Int] }
```

#### BigInt.from

```ayu
fn from(n: Int) -> BigInt
```

`n` as a BigInt. (The `ensures` lets `ayu check --verify` prove that
`x.div(BigInt.from(2))` divides by something other than zero.)

#### BigInt.parse

```ayu
fn parse(s: String) -> Option[BigInt]
```

Decimal digits with an optional sign: `-123`, `+7`, `007`. Nothing else,
not even spaces: `None` otherwise.

#### x.is_zero

```ayu
fn is_zero(self) -> Bool
```

#### x.sign

```ayu
fn sign(self) -> Int
```

-1, 0 or 1.

#### x.abs

```ayu
fn abs(self) -> BigInt
```

#### x.div

```ayu
fn div(self, other: BigInt where !other.is_zero()) -> BigInt
```

The quotient, rounded toward zero, as `Int`'s `/` is. Dividing by zero
fails.

#### x.rem

```ayu
fn rem(self, other: BigInt where !other.is_zero()) -> BigInt
```

The remainder of `div`: it has the sign of `self`, as `Int`'s `%` has.

#### x.div_rem

```ayu
fn div_rem(self, other: BigInt where !other.is_zero()) -> (BigInt, BigInt)
```

Both at once: `(self.div(other), self.rem(other))`.

#### x.div_euclid

```ayu
fn div_euclid(self, other: BigInt where !other.is_zero()) -> BigInt
```

The quotient whose remainder is never negative: -7 by 2 is -4, and
-7 `rem_euclid` 2 is 1.

#### x.rem_euclid

```ayu
fn rem_euclid(self, other: BigInt where !other.is_zero()) -> BigInt
```

The remainder of `div_euclid`: from 0 to `|other| - 1`.

#### x.pow

```ayu
fn pow(self, e: Int where e >= 0) -> BigInt
```

`self` to the power `e`, by squaring: `BigInt.from(2).pow(100)`.

#### x.to_int

```ayu
fn to_int(self) -> Option[Int]
```

The value as an Int, or `None` outside Int's range.

### Decimal

```ayu
pub struct Decimal { coefficient: BigInt, scale: Int }
```

#### Decimal.from

```ayu
fn from(n: Int) -> Decimal
```

`n`, with scale 0.

#### Decimal.new

```ayu
fn new(coefficient: BigInt, *, scale: Int where scale >= 0) -> Decimal
```

`coefficient * 10^-scale`: `Decimal.new(BigInt.from(1230), scale: 2)` is 12.30.

#### Decimal.parse

```ayu
fn parse(s: String) -> Option[Decimal]
```

Decimal text: an optional sign, digits, and a point with digits after it
(`-12.30`), then an exponent if any (`1.5e3`, from -100000 to 100000).
The scale is the number of digits after the point less the exponent,
and at least 0: `12.30` has scale 2, `1.5e3` is 1500. `None` for
anything else (`.5`, `5.`, ` 5`, `NaN`).

#### x.scale

```ayu
fn scale(self) -> Int
```

The number of digits after the point.

#### x.coefficient

```ayu
fn coefficient(self) -> BigInt
```

The value without its point: 1230 for 12.30.

#### x.is_zero

```ayu
fn is_zero(self) -> Bool
```

#### x.sign

```ayu
fn sign(self) -> Int
```

-1, 0 or 1.

#### x.abs

```ayu
fn abs(self) -> Decimal
```

#### x.round

```ayu
fn round(self, *, scale: Int where scale >= 0, round: Rounding) -> Decimal
```

The same value with `scale` digits after the point, rounded by
`round` where digits are dropped: `d.round(scale: 2, round: RoundHalfEven)`
is 2.34 for 2.345.

#### x.rescale

```ayu
fn rescale(self, *, scale: Int where scale >= 0) -> Option[Decimal]
```

The same value with `scale` digits after the point, or `None` if that
would drop a digit that is not 0: 1.50 to scale 1 is 1.5, to scale 0 is
`None`. To drop digits, say how: `round`.

#### x.normalized

```ayu
fn normalized(self) -> Decimal
```

The same value with no zero at the end of its fraction: 1.500 -> 1.5,
2.00 -> 2.

#### x.div

```ayu
fn div(self, other: Decimal, *, scale: Int, round: Rounding) -> Decimal
```

`self / other` with `scale` digits after the point, rounded by `round`:
`Decimal.from(1).div(Decimal.from(3), scale: 4, round: RoundHalfEven)` is
0.3333.
There is no `/`: a quotient of decimals is not one in general (1 / 3),
so the scale and the rounding are always said. Dividing by zero fails.

#### x.same_representation

```ayu
fn same_representation(self, other: Decimal) -> Bool =
```

The same coefficient and scale, so that the two also show the same:
`1.0 == 1.00`, but they are not the same representation.

### Rounding

```ayu
pub enum Rounding
```

How a digit that is dropped rounds what is kept: Java's `RoundingMode`.
Each name starts with `Round` so that it does not take a name a program
wants for itself (`Up`, `Floor`).

### Growth

```ayu
pub enum Growth
```

How the work of a call may grow with the size of its input, for
`assert_scales`. Each name starts with `Grows` so that it does not take a
name a program wants for itself (`Linear`, `Constant`).

### Duration

```ayu
pub opaque newtype Duration
```

#### Duration.ns

```ayu
fn ns(n: Int) -> Duration
```

#### Duration.us

```ayu
fn us(n: Int) -> Duration
```

#### Duration.ms

```ayu
fn ms(n: Int) -> Duration
```

#### Duration.s

```ayu
fn s(n: Int) -> Duration
```

#### Duration.min

```ayu
fn min(n: Int) -> Duration
```

#### Duration.h

```ayu
fn h(n: Int) -> Duration
```

#### Duration.zero

```ayu
fn zero() -> Duration
```

#### x.as_ns

```ayu
fn as_ns(self) -> Int
```

How many whole units, rounded toward zero.

#### x.as_us

```ayu
fn as_us(self) -> Int
```

#### x.as_ms

```ayu
fn as_ms(self) -> Int
```

#### x.as_s

```ayu
fn as_s(self) -> Int
```

#### x.as_s_float

```ayu
fn as_s_float(self) -> Float
```

#### x.times

```ayu
fn times(self, n: Int) -> Duration
```

#### x.div

```ayu
fn div(self, n: Int where n != 0) -> Duration
```

#### x.abs

```ayu
fn abs(self) -> Duration
```

#### x.truncate

```ayu
fn truncate(self, m: Duration) -> Duration =
```

Rounded toward zero, or to the nearest (halves away from zero), to a
multiple of `m`; as it is when `m` is not positive.

#### x.round

```ayu
fn round(self, m: Duration) -> Duration
```

#### Duration.parse

```ayu
fn parse(text: String) -> Result[Duration, String]
```

As Go's `time.ParseDuration` reads one: `300ms`, `-1.5h`, `2h45m`, a
sign, then numbers each with a unit (`ns`, `us` or `µs`, `ms`, `s`, `m`,
`h`), or `0`. Fractions are exact to the nanosecond.

### Instant

```ayu
pub opaque newtype Instant
```

#### Instant.now

```ayu
fn now() -> Instant with Clock
```

#### x.since

```ayu
fn since(self, earlier: Instant) -> Duration
```

#### x.elapsed

```ayu
fn elapsed(self) -> Duration with Clock
```

#### x.add

```ayu
fn add(self, d: Duration) -> Instant
```

#### x.sub

```ayu
fn sub(self, d: Duration) -> Instant
```

### Time

```ayu
pub opaque newtype Time
```

#### Time.now

```ayu
fn now() -> Time with Clock
```

#### Time.now_unique

```ayu
fn now_unique() -> Time with Clock
```

The time, but after every Time this gave before in the process, from
any task: a nanosecond later than the last when the clock has not
moved on or went back. For what must come out in the order it was
made, such as a UUID v7; not for timing.

#### Time.unix

```ayu
fn unix(s: Int where s >= -9223372036 && s <= 9223372035) -> Time
```

A Time is from 1677-09-21 to 2262-04-11.

#### Time.unix_ms

```ayu
fn unix_ms(ms: Int where ms >= -9223372036854 && ms <= 9223372036854) -> Time
```

#### Time.unix_ns

```ayu
fn unix_ns(ns: Int) -> Time
```

#### x.as_unix

```ayu
fn as_unix(self) -> Int
```

Seconds since 1970-01-01T00:00:00Z, rounded down.

#### x.as_unix_ms

```ayu
fn as_unix_ms(self) -> Int
```

#### x.as_unix_ns

```ayu
fn as_unix_ns(self) -> Int
```

#### x.since

```ayu
fn since(self, earlier: Time) -> Duration
```

#### x.add

```ayu
fn add(self, d: Duration) -> Time
```

#### x.sub

```ayu
fn sub(self, d: Duration) -> Time
```

#### x.to_rfc3339

```ayu
fn to_rfc3339(self) -> String
```

RFC 3339 in UTC, with as many digits of the second as it needs:
`2026-01-01T00:00:00Z`, `2026-01-01T00:00:00.5Z`.

#### Time.parse_rfc3339

```ayu
fn parse_rfc3339(text: String) -> Result[Time, String]
```

An RFC 3339 time: `2026-01-01T09:00:00+09:00`, `2026-01-01T00:00:00.25Z`.

#### Time.date

```ayu
fn date(year: Int where year >= 1678 && year <= 2261, month: Int, day: Int) -> Time
```

Midnight UTC at the start of a day of the Gregorian calendar. A day that
does not exist (`Time.date(2026, 2, 30)`) fails the contract rather than
becoming another, as Go's `time.Date` would make it March 2.

#### x.year

```ayu
fn year(self) -> Int
```

The parts of the time in UTC: `t.year()`, `t.month()` (1 to 12),
`t.day()` (1 to 31), `t.hour()`, `t.minute()`, `t.second()`,
`t.nanosecond()`, `t.year_day()` (1 to 366) and `t.weekday()`.

#### x.month

```ayu
fn month(self) -> Int
```

#### x.day

```ayu
fn day(self) -> Int
```

#### x.hour

```ayu
fn hour(self) -> Int
```

#### x.minute

```ayu
fn minute(self) -> Int
```

#### x.second

```ayu
fn second(self) -> Int
```

#### x.nanosecond

```ayu
fn nanosecond(self) -> Int
```

#### x.year_day

```ayu
fn year_day(self) -> Int
```

#### x.weekday

```ayu
fn weekday(self) -> Weekday
```

1970-01-01 was a Thursday.

#### x.add_months

```ayu
fn add_months(self, n: Int) -> Time
```

The same time of day, `n` months on (or back). A day the month does not
have becomes its last: 2026-01-31 plus a month is 2026-02-28, as
PostgreSQL, Temporal and java.time have it.

#### x.add_years

```ayu
fn add_years(self, n: Int) -> Time
```

#### x.truncate

```ayu
fn truncate(self, d: Duration) -> Time =
```

Rounded down, or to the nearest (halves up), to a multiple of `d` since
1970-01-01T00:00:00Z: `t.truncate(Duration.h(24))` is the start of its
day. As it is when `d` is not positive.

#### x.round

```ayu
fn round(self, d: Duration) -> Time
```

#### x.utc_date

```ayu
fn utc_date(self) -> Date
```

The day it is in UTC.

#### x.utc_date_time

```ayu
fn utc_date_time(self) -> DateTime
```

What a clock in UTC reads.

### Weekday

```ayu
pub enum Weekday derives Eq, Hash, Show
```

A day of the week, from Monday as ISO 8601 has it. It has no order:
the week goes round, so a Friday is neither before nor after a Monday;
sort by `iso_number()`.

#### x.iso_number

```ayu
fn iso_number(self) -> Int
```

Monday is 1 and Sunday 7, as ISO 8601, java.time and PostgreSQL's
`isodow` number them.

### Arbitrary

```ayu
pub trait Arbitrary
```

A type whose values a `for` test can be given.

### Date

```ayu
pub opaque newtype Date
```

#### Date.of

```ayu
fn of(year: Int where year >= 1 && year <= 9999, month: Int, day: Int) -> Date
```

A day that does not exist (`Date.of(2026, 2, 30)`) fails the contract
rather than becoming another, as `Time.date` does.

#### Date.parse

```ayu
fn parse(text: String) -> Result[Date, String]
```

`2026-12-31`: four digits of the year, two of the month and the day.

#### x.year

```ayu
fn year(self) -> Int
```

#### x.month

```ayu
fn month(self) -> Int
```

#### x.day

```ayu
fn day(self) -> Int
```

#### x.year_day

```ayu
fn year_day(self) -> Int
```

1 to 366.

#### x.weekday

```ayu
fn weekday(self) -> Weekday
```

#### x.add_days

```ayu
fn add_days(self, n: Int) -> Date
```

`n` days on (or back), within years 1 to 9999.

#### x.add_months

```ayu
fn add_months(self, n: Int) -> Date
```

A day the month does not have becomes its last: 2026-01-31 plus a month
is 2026-02-28, as `Time.add_months` has it.

#### x.add_years

```ayu
fn add_years(self, n: Int) -> Date
```

#### x.days_until

```ayu
fn days_until(self, other: Date) -> Int
```

How many days on `other` is: negative when it is before.

#### x.at

```ayu
fn at(self, hour: Int, minute: Int) -> DateTime
```

The time of day on this date: `d.at(9, 30)`.

#### x.start_utc

```ayu
fn start_utc(self) -> Time
```

Midnight UTC at its start.

### DateTime

```ayu
pub opaque newtype DateTime
```

#### DateTime.parse

```ayu
fn parse(text: String) -> Result[DateTime, String]
```

`2026-12-31T09:00:00`, with any digits of the second. An offset or a
`Z` is refused: with one, it is a `Time` (`Time.parse_rfc3339`).

#### x.date

```ayu
fn date(self) -> Date
```

#### x.year

```ayu
fn year(self) -> Int
```

#### x.month

```ayu
fn month(self) -> Int
```

#### x.day

```ayu
fn day(self) -> Int
```

#### x.hour

```ayu
fn hour(self) -> Int
```

#### x.minute

```ayu
fn minute(self) -> Int
```

#### x.second

```ayu
fn second(self) -> Int
```

#### x.nanosecond

```ayu
fn nanosecond(self) -> Int
```

#### x.weekday

```ayu
fn weekday(self) -> Weekday
```

#### x.add

```ayu
fn add(self, d: Duration) -> DateTime
```

On the wall clock, in no zone: a day is always 24 hours.

#### x.sub

```ayu
fn sub(self, d: Duration) -> DateTime
```

#### x.since

```ayu
fn since(self, earlier: DateTime) -> Duration
```

#### x.add_months

```ayu
fn add_months(self, n: Int) -> DateTime
```

The time of day kept; a day the month does not have becomes its last.

#### x.add_years

```ayu
fn add_years(self, n: Int) -> DateTime
```

#### x.in_utc

```ayu
fn in_utc(self) -> Time
```

The moment a clock in UTC reads this.

### Zone

```ayu
pub opaque struct Zone
```

#### Zone.named

```ayu
fn named(name: String) -> Zone
```

The zone the database has under `name`, which must be written as a
literal (the compiler checks it, and carries that zone alone):
`Zone.named("Asia/Tokyo")`.

#### Zone.find

```ayu
fn find(name: String) -> Option[Zone] =
```

The zone named `name` when the program runs: an IANA name
(`"Europe/Paris"`), `"UTC"`, or an offset (`"+05:30"`). A program that
calls it carries every zone, about 100 kB.

#### Zone.utc

```ayu
fn utc() -> Zone
```

#### Zone.local

```ayu
fn local() -> Result[Zone, String] with Env, Fs
```

The host's zone: the environment variable `TZ` (`Asia/Tokyo`,
`:Asia/Tokyo`, a path into a `zoneinfo` directory, or empty for UTC),
else the zone `/etc/localtime` links to. Where it came from is logged
(`time zone Asia/Tokyo from /etc/localtime -> ...`), so that a time a
program shows can be traced to its source; the line is written in a
call of a function that says `Log` (SPEC §6.1). A program that calls it
carries every zone (`Zone.find`).

#### Zone.offset

```ayu
fn offset(d: Duration) -> Zone
```

One offset all year: `Zone.offset(Duration.h(9))`, named `+09:00`.

#### x.name

```ayu
fn name(self) -> String
```

`Asia/Tokyo`, `UTC` or `+09:00`.

#### x.offset_at

```ayu
fn offset_at(self, t: Time) -> Duration
```

How far its clocks are ahead of UTC at `t`.

#### x.at

```ayu
fn at(self, t: Time) -> Zoned
```

`t` on its clocks.

#### x.time_of

```ayu
fn time_of(self, dt: DateTime) -> Time
```

The moment its clocks read `dt`. A reading the clocks skip (02:30 when
they go from 02:00 to 03:00) is read with the offset before the change,
so it is an hour later (03:30); one they show twice (01:30 when they go
back from 02:00 to 01:00) is the earlier. As Temporal's "compatible";
`resolve` tells the cases apart.

#### x.resolve

```ayu
fn resolve(self, dt: DateTime) -> Local
```

Whether its clocks read `dt` once, never or twice.

#### x.start_of

```ayu
fn start_of(self, d: Date) -> Time
```

The first moment of `d` there: midnight, or the end of a change that
skips it (some zones' days have started at 01:00).

### Local

```ayu
pub enum Local derives Eq, Show
```

A reading of a zone's clocks (`z.resolve(dt)`): the one moment it is, a
reading the clocks skip, with the moment it would be read with the offset
after the change and with the one before, or a reading they show twice,
with both moments, earlier first.

### Zoned

```ayu
pub opaque struct Zoned
```

A moment with the zone it is seen in: what `2026-12-11T18:00:00+09:00
[Asia/Tokyo]` says (RFC 9557). Two are equal when both the moment and the
zone are. It has no order, so that a sort does not sort by accident by
one of them: sort by `time()`.

#### x.time

```ayu
fn time(self) -> Time
```

#### x.zone

```ayu
fn zone(self) -> Zone
```

#### x.offset

```ayu
fn offset(self) -> Duration
```

#### x.date_time

```ayu
fn date_time(self) -> DateTime
```

What its clocks read.

#### x.date

```ayu
fn date(self) -> Date
```

#### x.year

```ayu
fn year(self) -> Int
```

#### x.month

```ayu
fn month(self) -> Int
```

#### x.day

```ayu
fn day(self) -> Int
```

#### x.hour

```ayu
fn hour(self) -> Int
```

#### x.minute

```ayu
fn minute(self) -> Int
```

#### x.second

```ayu
fn second(self) -> Int
```

#### x.nanosecond

```ayu
fn nanosecond(self) -> Int
```

#### x.weekday

```ayu
fn weekday(self) -> Weekday
```

#### x.add

```ayu
fn add(self, d: Duration) -> Zoned
```

A length of time later: the clocks may say more or less.

#### x.add_days

```ayu
fn add_days(self, n: Int) -> Zoned
```

The same reading of the clocks `n` days (months) on, read as
`time_of` reads it: a day of 23 or 25 hours keeps the time of day.

#### x.add_months

```ayu
fn add_months(self, n: Int) -> Zoned
```

#### Zoned.parse

```ayu
fn parse(text: String) -> Result[Zoned, String]
```

RFC 9557: `2026-12-11T18:00:00+09:00[Asia/Tokyo]`. An offset that
disagrees with the zone at that moment is refused, as Temporal does. A
program that calls it carries every zone (`Zone.find`).

## Functions

### filled_array

```ayu
fn filled_array[T](n: Int, x: T) -> Array[T] ensures result.len() == if n > 0 { n } else { 0 }
```

`Array.filled(n, x)`: `n` copies of `x`.

### filled_bytes

```ayu
fn filled_bytes(n: Int, x: Int) -> Bytes requires 0 <= x && x <= 255 ensures result.len() == if n > 0 { n } else { 0 }
```

`Bytes.filled(n, x)`: `n` copies of the byte `x` (which must be one).

### read_file

```ayu
fn read_file(path: String) -> Result[String, String] with Fs
```

The contents of the file at `path`, which must be UTF-8 text.

### write_file

```ayu
fn write_file(path: String, text: String) -> Result[(), String] with Fs
```

Writes `text` to the file at `path`, replacing what it held.

### read_dir

```ayu
fn read_dir(path: String) -> Result[Array[String], String] with Fs
```

The names in the directory at `path`, files and directories alike, sorted
by their bytes.

### file_size

```ayu
fn file_size(path: String) -> Result[(Int, FileVersion), String] with Fs
```

The size of the file at `path`, in bytes, and its version.

### fold_chunks

```ayu
fn fold_chunks[S](path: String, init: S, f: fn(S, Bytes) -> Step[S] with e) -> Result[S, String] with Fs, e
```

Folds `f` over the file at `path`: the host reads it in chunks of 64 KiB
and calls `f` with the state so far and each chunk, until the end or a
`Stop`, and gives the last state. A chunk may end anywhere, inside a
UTF-8 character too. The file changing under the fold, and the task
being cancelled or past its deadline (both checked between chunks), are
errors.

### fold_range

```ayu
fn fold_range[S](path: String, init: S, f: fn(S, Bytes) -> Step[S] with e, *, from: Int, len: Int) -> Result[S, String] with Fs, e requires 0 <= from && 0 <= len
```

`fold_chunks` over the `len` bytes from `from`, which must be in the file.

### read_range

```ayu
fn read_range(path: String, from: Int, len: Int, *, version: FileVersion) -> Result[Bytes, String] with Fs requires 0 <= from && 0 <= len
```

The `len` bytes from `from` of the file at `path`, if it is still
`version`. A range past the end is an error.

### write_chunks

```ayu
fn write_chunks[S](path: String, init: S, next: fn(S) -> Option[(Bytes, S)] with e) -> Result[(), String] with Fs, e
```

Writes the file at `path` from `init`: `next` gives each chunk and the
state after it, until `None`. The host writes a new file beside it and
renames it into place at the end, so the file appears whole or not at
all: an error, a trap or a cancellation (checked between chunks) leaves
the old file, and no new one.

### http_fold_body

```ayu
fn http_fold_body[S](request: Bytes, limit: Int, init: S, f: fn(S, Bytes) -> Step[S] with e) -> Result[(Bytes, S), Bytes] with Net, e
```

Sends `request`, and folds `f` over the response's body, at most `limit`
bytes of it: the response's head as the host leaves it (the status and
the headers), and the last state; or the host's error. The host folds
only a success (2xx): another status comes with its body whole after the
head, and the handle 0, and `f` is not called.

### http_send_unfold

```ayu
fn http_send_unfold[S](request: Bytes, init: S, next: fn(S) -> Option[(Bytes, S)] with e) -> Result[Bytes, Bytes] with Net, e
```

Sends `request` with the body `next` gives, a chunk at a time until
`None`: the response as the host leaves it, or the host's error.

### args

```ayu
fn args() -> Array[String] with Env
```

The program's arguments: `ayu run prog.ayu -- a b` gives `["a", "b"]`.

### env_var

```ayu
fn env_var(name: String) -> Option[String] with Env
```

The environment variable `name`, if it is set.

### env_vars

```ayu
fn env_vars() -> Array[(String, String)] with Env
```

Every environment variable, as (name, value), sorted by name. One whose
name or value is not UTF-8 text is left out.

### peer_address

```ayu
fn peer_address(conn: Conn) -> Option[(String, Int)] with Net
```

The address of the other end of `conn`: its IP as text (`203.0.113.7`,
`2001:db8::1`; an IPv4 address a dual-stack listener maps comes as IPv4)
and its port. Read from the socket, so the client cannot make it up; it
is not the client a proxy forwarded (std/http reads X-Forwarded-For for
that). None once the connection is closed.

### read_line

```ayu
fn read_line() -> Option[String] with Stdio
```

A line of standard input, without its line break (`\n` or `\r\n`);
None at the end of the input. Bytes that are not UTF-8 are read as
U+FFFD. Under `ayu test` there is no input: None.

### read_input

```ayu
fn read_input() -> String with Stdio
```

The rest of standard input, as text; "" at its end.

### stdin_is_terminal

```ayu
fn stdin_is_terminal() -> Bool with Stdio
```

Whether standard input, output or error is a terminal, rather than a
file or a pipe: whether to color, or to ask. Under `ayu test`, false.

### stdout_is_terminal

```ayu
fn stdout_is_terminal() -> Bool with Stdio
```

### stderr_is_terminal

```ayu
fn stderr_is_terminal() -> Bool with Stdio
```

### random_int

```ayu
fn random_int(lo: Int, hi: Int) -> Int with Random requires lo < hi
```

A random Int from `lo` up to, but not including, `hi`.

### random_float

```ayu
fn random_float() -> Float with Random
```

A random Float from 0 up to, but not including, 1.

### random_bytes

```ayu
fn random_bytes(n: Int) -> Bytes with Random requires n >= 0 ensures result.len() == n
```

`n` random bytes from the operating system's secure source, for what must
not be guessed but is not secret: a UUID, an identifier in a URL. A
recording keeps them, and in a test the seed fixes them.

### rsa_sign_sha256

```ayu
fn rsa_sign_sha256(private_key: Secret[Bytes], message: Bytes) -> Result[Bytes, String]
```

`message` signed with RSASSA-PKCS1-v1_5 and SHA-256 (RS256) under an RSA
private key of 2048 bits or more, in PKCS#8 or PKCS#1 DER. A pure
function the host computes (`ayu:crypto`): no capability, and the key
stays out of recordings, traces and the error. Its pair is
`rsa_verify_sha256(public_key, message, signature) -> Bool`, a builtin.

### secure_bytes

```ayu
fn secure_bytes(n: Int) -> Secret[Bytes] with Random requires n >= 0
```

`n` random bytes for key material: a key, a session token, a password
reset link. The same source, but a recording leaves them out, and a
replay stops where they were drawn and asks for them.

### log_debug

```ayu
fn log_debug(message: LogMessage)
```

Writes a log line at each level. Any function may log, a library's as well as a pure one: the line is
written only in a call of a function that says `Log`, at its level or
above (`with Log[Warn]` writes warnings and errors), and nowhere else
(SPEC §6.1). The host may hold back more (`AYU_LOG_LEVEL`).
Each calls `log_write` itself: the host names the span of the function
that called it (one call out).

### log_info

```ayu
fn log_info(message: LogMessage)
```

### log_warn

```ayu
fn log_warn(message: LogMessage)
```

### log_error

```ayu
fn log_error(message: LogMessage)
```

### set_tracing

```ayu
fn set_tracing(on: Bool) with Log
```

Turns tracing on or off, for every thread of the run. Off, a trace point
costs a load and a branch, and the spans open end now; on, the next span
with none open around it starts a new trace. No value the program
computes changes.

### set_trace_sampling

```ayu
fn set_trace_sampling(*, ratio: Float) -> Result[(), String] with Log
```

Keeps `ratio` (0 to 1) of the traces that start from now on. The decision
is made when a trace starts, so a trace is kept whole or not at all.

### tracing

```ayu
fn tracing() -> Tracing with Log
```

### assert_scales

```ayu
fn assert_scales[T, U](growth: Growth, *, from: Int, make: fn(Int) -> T with e, run: fn(T) -> U with e) with e
```

Fails unless the work of `run` grows with `n` no faster than `growth`
says: `make(n)` makes an input of size `n`, which is not counted, and
`run` is given it, which is. It runs at `from`, `4 * from` and
`16 * from`, and compares the work added from the second size to the
third with what was added from the first to the second.

### decimal_value

```ayu
fn decimal_value(b: Bytes, digits_from: Int, mantissa: Int, kept: Int, dropped: Int, more: Bool, fraction: Int, exponent: Int) -> Float
```

The Float nearest to the number `mantissa` * 10^(`exponent` + `dropped` -
`fraction`), written from `digits_from` in `b` with `exponent` after it:
`mantissa` is its first 18 digits that count (`kept` of them), `dropped`
digits before the point and some after it (`more`) left out. Infinity
past the largest Float.

### decimal_wide_scaled

```ayu
fn decimal_wide_scaled(w: DecimalWide, e: Int) -> DecimalWide
```

`w` times 10^e, for an e from -290 to 290. 10^22 is the largest power of
ten that is a Float exactly.

### decimal_settled

```ayu
fn decimal_settled(m: Int, e: Int) -> Float
```

The Float nearest to m * 10^e, for an m above zero and below 2^62, or NaN
where twice a Float's digits do not settle it: that is for `nearest`.

### decimal_digit

```ayu
fn decimal_digit(d: Bytes, i: Int) -> Int ensures 0 <= result && result <= 9
```

The digit at `i`: past the end, the digits go on as zeros.
A digit of `d`, which holds digits (0 to 9), or 0 past its end.

### decimal_compare

```ayu
fn decimal_compare(a: DecimalDigits, b: DecimalDigits) -> Int
```

-1, 0 or 1 as `a` is below, equal to or above `b`.

### decimal_parts

```ayu
fn decimal_parts(a: Float) -> DecimalParts ensures -1074 <= result.q && result.q < 1056 ensures -9007199254740992 < result.m && result.m < 9007199254740992
```

Multiplying and dividing by a power of two is exact, so these take a
Float apart and put it together without rounding.

### decimal_half_up

```ayu
fn decimal_half_up(p: DecimalParts) -> DecimalDigits requires -1074 <= p.q && p.q < 1056 requires -9007199254740992 < p.m && p.m < 9007199254740992
```

Halfway from `p` to the Float after it, and to the one before it: numbers
between the two are nearer to `p` than to any other Float.

### decimal_half_down

```ayu
fn decimal_half_down(p: DecimalParts) -> DecimalDigits requires -1074 <= p.q && p.q < 1056 requires -9007199254740992 < p.m && p.m < 9007199254740992
```

### decimal_in_full

```ayu
fn decimal_in_full(m: Int, q: Int) -> DecimalDigits requires -1100 <= q && q < 1100 ensures result.point <= result.digits.len() ensures result.point >= -1100
```

m * 2^q, every digit of it. For a q below zero that is m * 5^-q with the
point moved: 2^q = 5^-q / 10^-q. The number is kept nine digits to an Int.

### gen_run_once

```ayu
fn gen_run_once()
```

What a `for` test that measures `cost` calls first, in the code the
compiler writes for it: it runs once, with the inputs it makes, and is
not shrunk.

### gen_input

```ayu
fn gen_input[T: Arbitrary](name: String) -> T
```

What the compiler binds each input of a `for` test to.

### gen_sized_array

```ayu
fn gen_sized_array[T: Arbitrary](n: Int) -> Array[T]
```

Inputs of a size, for `cost`: `n` elements or characters.

### gen_sized_list

```ayu
fn gen_sized_list[T: Arbitrary](n: Int) -> List[T]
```

### gen_sized_string

```ayu
fn gen_sized_string(n: Int) -> String
```
