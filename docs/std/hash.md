<!-- Made by `ayu docs` from src/std/hash; edit the `///` comments there. -->

# std/hash

std/hash: SHA-256, and HMAC-SHA-256 to sign a message with a key
(FIPS 180-4, RFC 2104; SPEC §13.6).

```ayu fragment
import "std/hash"

hash.hex(hash.sha256(data))                 // "ba7816bf...", 64 digits
let mac = hash.hmac_sha256(key, message)    // key: Secret[Bytes]; of a
                                            // Secret[String], key.to_bytes()
mac.same(signature)                         // is this the signature that came?
```

It is pure.

**A signature is not compared with `==`.** `==` stops at the first byte
that differs, so how long it takes tells how much of a guess is right,
and a signature can be found a byte at a time. An `Hmac` has no `==`:
`same` looks at every byte whatever they are. `hash.same(a, b)` is the
same for two `Bytes`, for a token that is compared with one that came.

What `same` promises is how it is written: no step of it depends on a
byte's value. What a machine does with it is not in its hands.

**Not for a password.** SHA-256 is fast, which is what a password's hash
must not be: one that is stolen is guessed a billion times a second. And
not here: MD5 and SHA-1, which are broken, encryption, and keys or tokens
made at random.

## Types

### Hmac

```ayu fragment
pub opaque struct Hmac
```

What a message and a key give: only one who has the key can make it, so
a message that comes with it came from one, as it is.

## Functions

### sha256

```ayu fragment
fn hash.sha256(data: Bytes) -> Bytes
```

The SHA-256 of `data`: 32 bytes.

### hex

```ayu fragment
fn hash.hex(data: Bytes) -> String
```

`data` as hex digits, two for a byte, `a` to `f` in lower case.

### from_hex

```ayu fragment
fn hash.from_hex(text: String) -> Option[Bytes]
```

The bytes `text` is the hex digits of, in either case, or `None` if it is
not two hex digits for every byte.

### hmac_sha256

```ayu fragment
fn hash.hmac_sha256(key: Secret[Bytes], message: Bytes) -> hash.Hmac
```

The HMAC-SHA-256 of `message` with `key`: 32 bytes.

### Hmac.same

```ayu fragment
fn hash.Hmac.same(self: hash.Hmac, signature: Bytes) -> Bool
```

Whether `signature` is this, looking at every byte.

### Hmac.bytes

```ayu fragment
fn hash.Hmac.bytes(self: hash.Hmac) -> Bytes
```

Its 32 bytes, to send with the message.

### Hmac.hex

```ayu fragment
fn hash.Hmac.hex(self: hash.Hmac) -> String
```

Its bytes as 64 hex digits, to send with the message.

### same

```ayu fragment
fn hash.same(a: Bytes, b: Bytes) -> Bool
```

Whether `a` and `b` are the same bytes, looking at every byte of `a`
whatever `b` is: how long it takes says how long `a` is and nothing else.
