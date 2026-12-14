<!-- Made by `ayu docs` from src/std/rsa; edit the `///` comments there. -->

# std/rsa

std/rsa: RSA signatures with SHA-256 (PKCS#1 v1.5, RFC 8017: JWT's
RS256), and the keys they are made and checked with (SPEC §13.6). No
function in it has a capability.

```ayu
import "std/rsa"

// Whether `signature` is the signature of `message` by the certificate's key.
fn signed(certificate: String, message: Bytes, signature: Bytes) -> Result[Bool, rsa.Error] {
  let key = rsa.public_key(certificate)?
  Ok(rsa.verify_sha256(key, message, signature))
}

fn sign(pem: Secret[String], message: Bytes) -> Result[Bytes, rsa.Error] {
  let key = rsa.private_key(pem)?
  rsa.sign_sha256(key, message)
}
```

Keys are read here, in Ayu (std/der); the arithmetic is the runtime's
`rsa_verify_sha256` and `rsa_sign_sha256` (aws-lc, `ayu:crypto`), which
take the same time whatever the key.

- `rsa.public_key(pem)` reads the first PEM block of a text: a
`CERTIFICATE` (its subject's key; the certificate itself is not
checked), a `PUBLIC KEY` (SubjectPublicKeyInfo) or an `RSA PUBLIC KEY`
(PKCS#1).
- `rsa.public_key_der(bytes)` reads a SubjectPublicKeyInfo in DER.
- `rsa.public_key_jwk(n, e)` reads a JWK's two numbers (RFC 7518, section
6.3.1).
- `rsa.private_key(pem)` takes a `Secret[String]` holding a `PRIVATE KEY`
(PKCS#8) or an `RSA PRIVATE KEY` (PKCS#1).
- `rsa.verify_sha256(key, message, signature)` is a `Bool`.
- `rsa.sign_sha256(key, message)` is the signature, as many bytes as the
modulus. PKCS#1 v1.5 is deterministic, so it is the same signature
OpenSSL makes.

**A key is checked when it is read**, not when it is used: one of fewer
than 2048 bits (or more than 8192), an exponent that is even or below 3,
a key of another algorithm (an EC key, RSA-PSS's) in a `PUBLIC KEY`
block, and an encrypted private key (PKCS#8's `ENCRYPTED PRIVATE KEY` or
the old `Proc-Type: 4,ENCRYPTED`; decrypt it first) are errors there. A
signature that does not check is `false`, whatever is wrong with it.

**Bleichenbacher's forgery** (CVE-2006-4339) does not check. A reader
that stops at the hash, and does not look at what follows it, takes a
forged signature for a key whose exponent is 3. The runtime compares the
whole padded block.

An error says what is wrong with a key, never what is written in it. A
`PrivateKey` holds its bytes as a `Secret`, and neither key has `Show`.

`examples/rsa.ayu` tests that a key read from a certificate, from SPKI,
from PKCS#1 and from a JWK checks a signature OpenSSL made; that signing
gives OpenSSL's signature byte for byte; that a 1024-bit key and the e=3
forgery are refused; and each of the errors above.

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

The size of the modulus.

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
