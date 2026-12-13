<!-- Made by `ayu docs` from src/std/base64; edit the `///` comments there. -->

# std/base64

std/base64: bytes as text, and back (RFC 4648; SPEC §13.6).

```ayu fragment
import "std/base64"

base64.encode(data)             // "Zm9vYg==": `+` and `/`, padded with `=`
base64.decode(text)?            // the bytes, or where the text is not base64
base64.encode_url(data)         // "Zm9vYg": `-` and `_`, no padding (a URL, a JWT)
base64.decode_url(text)?
```

It is pure.

**Bytes have one text, and a text is read one way.** `decode` reads what
`encode` writes and nothing else: text with a space or a line break in
it, with padding that is missing, too long or in the middle, with a digit
of the other alphabet, or whose last digit has bits that no byte uses
(`Zh==`, where `Zg==` is written) is an error. A reader that takes those
gives two texts the same bytes, so a check made on the text (a signature,
a list of what was seen) does not hold for the bytes.

An error says where the text is wrong, and not what is written there: the
text may be a password or a key.

It is not written to take the same time for every text of a length, so
how long a call takes may tell something of what is read.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  // The byte of the text the error is at, from 0.
  at: Int
  message: String
}
```

Why a text is not base64.

## Traits implemented

- `impl Show for Error`

## Functions

### encode

```ayu fragment
fn base64.encode(data: Bytes) -> String
```

`data` in base64: four digits for every three bytes, of `A`-`Z`, `a`-`z`,
`0`-`9`, `+` and `/`, and `=` after the last ones to make them four.

### decode

```ayu fragment
fn base64.decode(text: String) -> Result[Bytes, base64.Error]
```

The bytes `text` is the base64 of, as `encode` writes it.

### encode_url

```ayu fragment
fn base64.encode_url(data: Bytes) -> String
```

`data` in the base64 for a URL or a file name (RFC 4648 §5): `-` and `_`
where `encode` writes `+` and `/`, and no padding, as in a JWT.

### decode_url

```ayu fragment
fn base64.decode_url(text: String) -> Result[Bytes, base64.Error]
```

The bytes `text` is the URL base64 of, as `encode_url` writes it.
