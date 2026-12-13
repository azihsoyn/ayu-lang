<!-- Made by `ayu docs` from src/std/rsa; edit the `///` comments there. -->

# std/rsa

std/rsa: RSA signatures with SHA-256 (PKCS#1 v1.5, RFC 8017: JWT's
RS256), and the keys they are made and checked with (SPEC §13.6).

```ayu fragment
import "std/rsa"

let key = rsa.public_key(pem)?          // a certificate, or a public key
rsa.verify_sha256(key, message, signature)   // Bool

let private = rsa.private_key(settings.signing_key)?   // a Secret[String]
let signature = rsa.sign_sha256(private, message)?
```

Keys are read here, in Ayu (std/der); the arithmetic is the runtime's
(aws-lc, `ayu:crypto`), which takes the same time whatever the key.

**A key is checked when it is read**, not when it is used: one of fewer
than 2048 bits (or more than 8192), an exponent that is even or below 3,
a key of another algorithm (an EC key, RSA-PSS's) in a PEM block, and an
encrypted private key are errors there. A signature that does not check
is `false`, whatever is wrong with it.

An error says what is wrong with a key, never what is written in it.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  message: String
}
```

Why a key was not read, or a signature not made.

### PublicKey

```ayu fragment
pub opaque struct PublicKey derives Eq
```

An RSA public key: PKCS#1's RSAPublicKey, in DER.

### PrivateKey

```ayu fragment
pub opaque struct PrivateKey
```

An RSA private key: PKCS#8's PrivateKeyInfo, in DER, a secret.

## Traits implemented

- `impl Show for Error`

## Functions

### PublicKey.bits

```ayu fragment
fn rsa.PublicKey.bits(self: rsa.PublicKey) -> Int
```

The size of the modulus.

### PrivateKey.bits

```ayu fragment
fn rsa.PrivateKey.bits(self: rsa.PrivateKey) -> Int
```

### public_key

```ayu fragment
fn rsa.public_key(text: String) -> Result[rsa.PublicKey, rsa.Error]
```

The public key of the first PEM block of `text`: a `CERTIFICATE` (its
subject's key; the certificate is not checked), a `PUBLIC KEY`
(SubjectPublicKeyInfo) or an `RSA PUBLIC KEY` (PKCS#1).

### public_key_der

```ayu fragment
fn rsa.public_key_der(bytes: Bytes) -> Result[rsa.PublicKey, rsa.Error]
```

A public key in DER: a SubjectPublicKeyInfo, as `PUBLIC KEY` holds.

### public_key_jwk

```ayu fragment
fn rsa.public_key_jwk(n: String, e: String) -> Result[rsa.PublicKey, rsa.Error]
```

A public key from a JWK's `n` and `e` (RFC 7518 §6.3.1): base64url, no
padding, with no zero byte in front.

### private_key

```ayu fragment
fn rsa.private_key(text: Secret[String]) -> Result[rsa.PrivateKey, rsa.Error]
```

The private key of the first PEM block of `text`: a `PRIVATE KEY`
(PKCS#8, unencrypted) or an `RSA PRIVATE KEY` (PKCS#1). An `ENCRYPTED
PRIVATE KEY`, and an RSA PRIVATE KEY with `Proc-Type: 4,ENCRYPTED`, are
errors: decrypt it first.

### verify_sha256

```ayu fragment
fn rsa.verify_sha256(key: rsa.PublicKey, message: Bytes, signature: Bytes) -> Bool
```

Whether `signature` is `key`'s RS256 signature of `message`.

### sign_sha256

```ayu fragment
fn rsa.sign_sha256(key: rsa.PrivateKey, message: Bytes) -> Result[Bytes, rsa.Error]
```

`key`'s RS256 signature of `message`: as many bytes as the modulus.
