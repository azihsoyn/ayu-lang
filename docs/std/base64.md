<!-- Made by `ayu docs` from src/std/base64; edit the `///` comments there. -->

# std/base64

std/base64: bytes as text, and back (RFC 4648; SPEC §13.6). It is pure.

```ayu
import "std/base64"

fn both(data: Bytes) -> (String, String) =
  (base64.encode(data), base64.encode_url(data))   // ("+/8=", "-_8") for the bytes fb ff

fn back(text: String) -> Result[Bytes, base64.Error] = base64.decode(text)
```

`encode` writes the digits `A`-`Z`, `a`-`z`, `0`-`9`, `+` and `/`, and `=`
after the last ones to make them four. `encode_url` writes `-` and `_` for
the last two digits and no padding (RFC 4648 §5), as a URL, a file name and
a JWT have it. `decode` and `decode_url` read them.

**A text is read one way**: `decode` reads what `encode` writes and nothing
else. Each of these is an error:

- a space or a line break, and any other byte that is not a digit: none is
skipped. Text from a writer that breaks lines (MIME, PEM) has its line
breaks taken out by the program, which so says that it takes them;
- padding that is missing, too long or not at the end (`Zg`, `Zg===`,
`Zg==Zg==`), and any padding in URL base64;
- a digit of the other alphabet (`-` in `decode`, `+` in `decode_url`);
- a last digit with bits that no byte uses and that are not 0: `Zh==`,
which other readers take as the bytes of `Zg==`.

An error says where the text is wrong, and not what is written there
(`byte 8: not a base64 digit`): the text may be a password or a key.

It is not written to take the same time for every text of a length, so
how long a call takes may tell something of what is read.

`examples/base64.ayu` tests the vectors of RFC 4648 §10, and each of the
texts above.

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
