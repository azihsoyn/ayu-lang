<!-- Made by `ayu docs` from src/std/der; edit the `///` comments there. -->

# std/der

std/der: ASN.1 values in DER, the encoding of keys and certificates
(X.690), and the PEM text they travel in (RFC 7468; SPEC §13.6). It is
pure. It is what a public key is read out of, a certificate's or a
JWK's, before a signature is checked with it.

```ayu run
import "std/der"

pub fn main() with Stdio {
  // An RSA public key as PKCS#1 writes it: a SEQUENCE of the modulus and the exponent.
  let key = der.write(der.Sequence([der.integer(3233), der.integer(17)]))
  let text = der.to_pem("RSA PUBLIC KEY", key)
  print(text)
  match der.pem(text) {
    Ok(blocks) => match der.read(blocks.at(0).bytes) {
      Ok(der.Sequence(parts)) => print("n ${der.small(parts.at(0))}, e ${der.small(parts.at(1))}")
      Ok(_) => print("not a SEQUENCE")
      Err(e) => print("${e}")
    }
    Err(e) => print("${e}")
  }
}
```

```output
-----BEGIN RSA PUBLIC KEY-----
MAcCAgyhAgER
-----END RSA PUBLIC KEY-----

n Some(3233), e Some(17)
```

`der.read(bytes)` is the one value in the bytes, with nothing after it,
as a `der.Value`: `Boolean`, `Integer` (its two's complement bytes),
`BitString`, `OctetString`, `Null`, `Oid` (dotted,
`1.2.840.113549.1.1.1`), `Text` (the string types that hold text),
`Time` (UTCTime and GeneralizedTime as written), `Sequence`, `Set`,
`Tagged` (`[0]` and the other classes, with their content's bytes, which
`der.read_all` reads for an EXPLICIT tag) and `Other`. `der.write(value)`
writes one, a SET's elements in DER's order. `der.integer(n)`,
`der.integer_unsigned(bytes)` (a modulus, a JWK's `n`) and
`der.small(value)` go between integers and `Integer`.

**DER only, read one way.** BER writes one value many ways: a length in
more bytes than it needs, a length left open and closed by two zero
bytes, an integer with zeros in front, a string cut into pieces, a
boolean as any byte but 0, a SET in any order. DER keeps one of each, and
`read` refuses the others, so the bytes a signature covers are the bytes
read: a reader that takes both lets two encodings of one key, or of one
certificate, pass as one (the forged signatures of CVE-2006-4339 and
BERserk hid their garbage in such slack).

**What it reads is bounded.** A length past the end of the bytes is an
error before anything is made of it, a length takes at most 4 bytes, and
values nest at most 32 deep, so no input makes it run out of memory or of
stack.

`der.pem(text)` is the blocks of a PEM text, each a label and its bytes;
text between blocks is passed over. A block with headers (`Proc-Type:
4,ENCRYPTED`, the old form of an encrypted key), an END line with another
label, and one with no END line are errors. `der.to_pem(label, bytes)`
writes one.

An error says at which byte the value is wrong, and not what is written
there: the bytes may be a private key. For the same reason a `Value` and a
`Block` have no `Show`: a key read from PEM is not printed by mistake.

`std/rsa` checks a signature with the key, and makes one. A certificate
is read, not checked: whether to trust it is another question.

`examples/der.ayu` reads a certificate made by OpenSSL and writes it back
to the same bytes, and tests each of BER's other ways of writing a value,
the bounds, and PEM.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  // The byte of the input the error is at, from 0.
  at: Int
  message: String
}
```

Why bytes are not DER, or text not PEM.

### Tag

```ayu fragment
pub struct Tag derives Eq, Show {
  // 0 universal, 1 application, 2 context-specific (`[0]`), 3 private.
  class: Int
  number: Int
  // Whether its content is other values (constructed) or bytes.
  constructed: Bool
}
```

The class and number of a tag that `Value` has no case of its own for.

### Value

```ayu fragment
pub enum Value derives Eq {
  Boolean(Bool)
  // Two's complement, big-endian, in as few bytes as it takes.
  Integer(Bytes)
  // Its bytes, and how many bits of the last one are not part of it (0 to 7).
  BitString(Bytes, Int)
  OctetString(Bytes)
  Null
  // Its arcs, dotted: `1.2.840.113549.1.1.1`.
  Oid(String)
  // A string of one of the types that hold text: its tag's number
  // (UTF8String 12, PrintableString 19, IA5String 22, VisibleString 26)
  // and its text.
  Text(Int, String)
  // UTCTime (23) or GeneralizedTime (24), as written: `YYMMDDHHMMSSZ` or
  // `YYYYMMDDHHMMSSZ`.
  Time(Int, String)
  Sequence(Array[Value])
  Set(Array[Value])
  // A value of another class (`[0]`, `[APPLICATION 1]`), with its content's
  // bytes: for an EXPLICIT tag (constructed), `read_all` reads the values
  // in it; for an IMPLICIT one, they are the content of the type it stands
  // for. A constructed one's content has been read once, so it is DER.
  Tagged(Tag, Bytes)
  // A universal value of a type not above, with its content's bytes.
  Other(Tag, Bytes)
}
```

An ASN.1 value.

### Block

```ayu fragment
pub struct Block derives Eq {
  label: String
  bytes: Bytes
}
```

A PEM block: its label (`CERTIFICATE`, `PUBLIC KEY`, `PRIVATE KEY`) and
the bytes of its base64.

## Traits implemented

- `impl Show for Error`

## Functions

### read

```ayu fragment
fn der.read(data: Bytes) -> Result[der.Value, der.Error]
```

The one value `data` holds, with nothing after it.

### read_all

```ayu fragment
fn der.read_all(data: Bytes) -> Result[Array[der.Value], der.Error]
```

The values `data` holds, one after another (the content of a
constructed `Tagged` value, or none).

### write

```ayu fragment
fn der.write(value: der.Value) -> Bytes requires has_der(value)
```

Requires `has_der(value)`.

`value` in DER. A SET's elements are written in DER's order. An
`Integer` is written as it is given: `integer_unsigned` and `integer`
make one in the fewest bytes. A `BitString` has 0 to 7 unused bits, and a
tag a class of 0 to 3 and a number that is not negative: of any other
value there is no DER, and `write` stops the program. `read` gives none.

### integer_unsigned

```ayu fragment
fn der.integer_unsigned(magnitude: Bytes) -> der.Value
```

An INTEGER of the unsigned big-endian number `magnitude` (an RSA
modulus, a JWK's `n`): its zeros in front left out, and a zero put in
front where the first bit is set, so that it is not negative.

### integer

```ayu fragment
fn der.integer(n: Int) -> der.Value
```

An INTEGER of `n`.

### small

```ayu fragment
fn der.small(value: der.Value) -> Option[Int]
```

An `Integer`'s value as an `Int`, when it fits in one.

### pem

```ayu fragment
fn der.pem(text: String) -> Result[Array[der.Block], der.Error]
```

The blocks of a PEM text, in order. Text between blocks is passed over
(RFC 7468 allows it); inside one, lines are base64, with spaces and tabs
around them, and padded at the end. A block with headers (`Proc-Type:
4,ENCRYPTED`, the old RFC 1421 form an encrypted key has), an END line
whose label is not its BEGIN line's, and a block with no END line are
errors.

### to_pem

```ayu fragment
fn der.to_pem(label: String, bytes: Bytes) -> String
```

`bytes` as a PEM block: base64 in lines of 64.
