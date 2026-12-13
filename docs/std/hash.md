<!-- Made by `ayu docs` from src/std/hash; edit the `///` comments there. -->

# std/hash

std/hash: SHA-256, and HMAC-SHA-256 to sign a message with a key
(FIPS 180-4, RFC 2104; SPEC §13.6). It is pure.

```ayu
import "std/hash"

fn etag(body: Bytes) -> String = hash.hex(hash.sha256(body))   // 64 hex digits

// A message as a service sends it to a program it shares a key with: the body, and
// the signature of the body as hex digits. Is it from the service?
fn from_the_service(key: Secret[Bytes], body: Bytes, signature: String) -> Bool =
  match hash.from_hex(signature) {
    Some(given) => hash.hmac_sha256(key, body).same(given)
    None => false
  }
```

`hash.sha256(data)` is the 32 bytes of the hash. `hash.hex(bytes)` writes
bytes as hex digits in lower case, and `hash.from_hex(text)` reads them,
in either case, as `Option[Bytes]`: `None` for anything but two hex
digits for every byte.

`hash.hmac_sha256(key, message)` is an `Hmac`. The key is a
`Secret[Bytes]`, so it is not printed or logged; a key that is read as
text, as `std/config` reads one, is `key.to_bytes()`, which is a secret
still. `mac.bytes()` and `mac.hex()` are what is sent with a message,
and `mac.same(signature)` says whether a signature that came is this one.

**A signature is not compared with `==`.** `==` stops at the first byte
that differs, so how long it takes tells how much of a guess is right,
and a signature can be found a byte at a time. An `Hmac` has no `==`
(`hash.hmac_sha256(key, body) == sent` does not compile). `hash.same(a,
b)` is the same comparison for two `Bytes`, for a token that is compared
with one that came. Bytes of another length are not the same, and nor is
nothing: a comparison of the bytes that both have would take an empty
signature, or the first byte of one.

What `same` promises is how it is written: it looks at every byte of its
first value, and no step depends on what a byte is. What the machine that
runs it does is not in its hands. `mac.bytes() == signature` can be
written, and is the comparison this is here to avoid: `ayu lint` reports
it (`timing_compare`).

**A key may be empty**, as RFC 2104 has it, and then anyone can sign. One
that is written so is reported by `ayu lint` (`empty_key`), and
`std/config` does not read a `Secret` that is set to nothing.

**Not for a password.** SHA-256 is fast, which is what a password's hash
must not be: one that is stolen is guessed a billion times a second. And
not here: MD5 and SHA-1, which are broken, encryption, and keys or tokens
made at random. Signatures with a public key are `std/rsa`'s.

`examples/hash.ayu` tests the examples of FIPS 180-4, every case of RFC
4231, and the lengths around a block, where the padding changes.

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
