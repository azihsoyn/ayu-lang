<!-- Made by `ayu docs` from src/std/auth; edit the `///` comments there. -->

# std/auth

std/auth: JSON Web Tokens signed with RS256 or ES256 (RFC 7519, RFC 7515,
RFC 7518), checked, made with RS256, and the keys that check them (JWKS,
RFC 7517; SPEC §13.6). Checking is pure; fetching keys needs `Net` and
`Clock`.

```ayu
import "std/auth"
import "std/json"

struct Claims derives Json {
  sub: String
}

fn user(token: String, keys: auth.Keys) -> Result[String, auth.Error] with Clock {
  let rules = auth.rules(issuer: "https://issuer.example", audience: "my-app")
  let claims: Claims = auth.verify(token, keys, rules)?
  Ok(claims.sub)
}

fn keys() -> Result[auth.Keys, auth.Error] with Net, Clock =
  auth.fetch_keys("https://issuer.example/.well-known/jwks.json")
```

`auth.verify(token, keys, rules)` gives the claims as the program's
type, or an `auth.Error`, whose `kind` says which check failed
(`Expired`, `Signature`, `Audience`, ...). `auth.verify_at(token, keys,
rules, now)` is the same check at a given time, and is pure.
`auth.rules(issuer:, audience:)` gives a leeway of a minute for clocks
that differ.

A token is three parts in base64url: a header, the claims, and the
signature of the first two. `verify` checks, in this order, and stops at
the first that fails:

- **the header**: `alg` is `RS256` or `ES256`, and nothing else is.
`none`, and `HS256` with the public key as its secret (the confusion of
algorithms that let tokens be forged where a library took the header's
word), are errors. A header with `crit` is one too, as RFC 7515 §4.1.11 asks of a
reader that knows no extension;
- **the key**: the one whose `kid` the header names; with no `kid`, the
only key there is. Its type decides the algorithm: an RSA key checks
RS256 and an EC P-256 key ES256, and a header that names the other is
an error, so the header never chooses how its own signature is checked;
- **the signature**, with that key (std/rsa, or ECDSA over P-256 with
SHA-256, the signature `r` and `s` of 32 bytes each as JWS writes it);
- **the times**: `exp` is required and in the future; `nbf` and `iat`, if
there, are not; each with `leeway` for clocks that differ;
- **who it is from and for**: `iss` is the rules' issuer, and `aud` (one
name or a list) holds its audience;
- **the claims**, read as the program's type `C` (std/json).

The JSON of the header and the claims is read strictly: a name twice is an
error, so two readers cannot take two values of one claim.

An error says what is wrong, never what the token holds: the token is a
credential, and its claims may be personal data.

**Keys.** `auth.jwks(text)` reads a JWK Set's keys for signing: RSA keys,
and EC keys of P-256 (`crv: "P-256"`, `x` and `y` of 32 bytes each). Keys
of other curves and types (`OKP`) and keys for encryption are passed
over. `auth.ec_key(kid, pem)` reads one EC key of P-256 from a `PUBLIC
KEY` in PEM, and `auth.key(kid, key)` takes one RSA key.
`auth.certificates(text)` reads the RSA keys of certificates by id, as
Google publishes them for Firebase; the certificates are not checked.

`auth.fetch_keys(url)` reads either form, from an `https://` URL only:
whoever could change the keys on their way could sign any token, so any
other URL is a `Keys` error. The keys are fresh for the answer's
`Cache-Control: max-age`, a day at most (a longer one would keep a key
the issuer has replaced), and `keys.fresh(now)` says when to fetch them
again.

**A server holds its keys** with `auth.with_keys(url, body)`. It runs
`body` with an `auth.KeyCache`, which a task behind it fills. The
handlers check tokens with `cache.verify(token, rules)`:

```ayu
import "std/auth"
import "std/http"
import "std/json"

struct Claims derives Json {
  sub: String
}

pub fn main() with Net, Clock, Spawn, Stdio {
  let rules = auth.rules(issuer: "https://issuer.example", audience: "my-app")
  let served = auth.with_keys("https://issuer.example/jwks.json", fn(cache: auth.KeyCache) -> Result[(), String] with Net, Clock, Spawn {
    http.serve(8080, fn(req: http.Request) -> http.Response with Clock, Spawn {
      let claims: Result[Claims, auth.Error] = cache.verify(req.header("authorization").unwrap_or(""), rules)
      match claims {
        Ok(c) => http.text(200, "hello, ${c.sub}")
        Err(e) => http.text(401, "${e}")
      }
    })
  })
  print("${served}")
}
```

The task fetches the keys when they are first asked for, and again once
their `max-age` has passed; stale keys are never used. A fetch that fails
is the answer to every request for ten seconds, and the next request
after that fetches again, so a failing issuer is not asked on every
request. A token whose `kid` is not among the keys has them fetched
again, at most once a minute, so tokens with made-up ids cannot make each
request fetch. `auth.with_keys_from(fetch, body)` does the same with keys
from elsewhere, such as a file or a test's keys; `keys.until(t)` sets
when keys like that go stale.

`auth.sign(claims, private_key, kid)` makes a token, signed with RS256. A
service account uses one to ask for an access token (RFC 7523). Signing
with ES256 is not built (*later*).

`examples/auth.ayu` tests that a token made by Node checks, and so does
one signed here; that `none`, HS256 with the public key as its secret,
`crit`, a changed token, an unknown `kid`, a claim written twice, and a
key of the other type than the header's `alg` are refused; expiry at the
edges of the leeway, issuer and audience; a JWK Set and Google's
certificates; RFC 7515's ES256 example; and when held keys are fetched.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  kind: Kind
  message: String
}
```

Why a token was not taken, or keys not read.

### Kind

```ayu fragment
pub enum Kind derives Eq, Show {
  // Not three parts of base64url, or a part that is not JSON.
  Malformed
  // An `alg` other than RS256 and ES256, one not that of its key, or a
  // `crit` header.
  Algorithm
  // No key has the header's `kid`.
  UnknownKey
  // The signature does not check.
  Signature
  // `exp` has passed.
  Expired
  // `nbf` or `iat` is in the future.
  NotYetValid
  // `iss` is not the issuer.
  Issuer
  // `aud` does not hold the audience.
  Audience
  // The claims are not the program's type, or `exp` is missing.
  Claims
  // Keys could not be fetched or read.
  Keys
}
```

What was wrong, for a program that answers each differently (an expired
token asks the client to sign in again; a bad signature does not).

### Rules

```ayu fragment
pub struct Rules derives Eq, Show {
  issuer: String
  audience: String
  // How far the clocks of the issuer and of this program may differ.
  leeway: Duration
}
```

What a token must say: who issued it, and whom it is for.

### Keys

```ayu fragment
pub opaque struct Keys derives Eq
```

Public keys by their ids (`kid`), and until when they may be kept.

### KeyCache

```ayu fragment
pub opaque struct KeyCache
```

Keys held for a server's requests, and fetched again when they are stale:
see `with_keys`. A value to pass to the handlers; each asks the task that
holds the keys for them.

## Traits implemented

- `impl Show for Error`

## Functions

### rules

```ayu fragment
fn auth.rules(*, issuer: String, audience: String) -> auth.Rules
```

Rules with a leeway of a minute.

### Keys.len

```ayu fragment
fn auth.Keys.len(self: auth.Keys) -> Int
```

How many keys there are.

### Keys.fresh

```ayu fragment
fn auth.Keys.fresh(self: auth.Keys, now: Time) -> Bool
```

Whether they may still be used at `now`: until the time their answer's
`max-age` gave, or always, for keys that were not fetched.

### Keys.find

```ayu fragment
fn auth.Keys.find(self: auth.Keys, kid: Option[String]) -> Option[auth.Key]
```

The key with `kid`; with no `kid`, the only key.

### key

```ayu fragment
fn auth.key(kid: String, key: rsa.PublicKey) -> auth.Keys
```

One RSA key, with its id (or "" for a token with no `kid`).

### ec_key

```ayu fragment
fn auth.ec_key(kid: String, pem: String) -> Result[auth.Keys, auth.Error]
```

One EC P-256 key for ES256, with its id (or ""), from PEM: a `PUBLIC
KEY` (SubjectPublicKeyInfo), as `openssl ec -pubout` writes it.

### Keys.until

```ayu fragment
fn auth.Keys.until(self: auth.Keys, t: Time) -> auth.Keys
```

These keys, to be fetched again after `t` (for keys a program fetches
in its own way, for `with_keys_from`).

### jwks

```ayu fragment
fn auth.jwks(text: String) -> Result[auth.Keys, auth.Error]
```

The keys of a JWK Set (RFC 7517 §5), as an issuer publishes them at its
`jwks_uri`: RSA keys for RS256 and EC keys of P-256 for ES256. Keys of
another type (`OKP`) or curve, for encryption, or for another algorithm
are passed over; a key of these that does not read is an error, as is a
set with no key to use.

### certificates

```ayu fragment
fn auth.certificates(text: String) -> Result[auth.Keys, auth.Error]
```

The keys of an object of ids and certificates in PEM, as Google publishes
them for Firebase's ID tokens and session cookies. The certificates are
read for their keys; they are not checked.

### fetch_keys

```ayu fragment
fn auth.fetch_keys(url: String) -> Result[auth.Keys, auth.Error] with Net, Clock
```

Needs `Net` and `Clock`.

The keys at `url`, a JWK Set or an object of certificates, fetched now.
They are fresh for the `max-age` of the answer's `Cache-Control`, and
for no time if it has none: fetch them again when `keys.fresh(now)` is
false. Only over https: whoever could change the keys on their way could
sign any token. Keys from elsewhere come through `with_keys_from`.

### KeyCache.keys

```ayu fragment
fn auth.KeyCache.keys(self: auth.KeyCache) -> Result[auth.Keys, auth.Error] with Spawn
```

Needs `Spawn`.

The keys, fresh.

### KeyCache.ask

```ayu fragment
fn auth.KeyCache.ask(self: auth.KeyCache, make: fn(Chan[Result[auth.Keys, auth.Error]]) -> auth.Ask) -> Result[auth.Keys, auth.Error] with Spawn
```

Needs `Spawn`.

Asks the task that holds the keys: sends it the request `make` makes
of a reply channel, and waits for the answer. An error once
`with_keys` has ended.

### KeyCache.verify

```ayu fragment
fn auth.KeyCache.verify[C: json.FromJson](self: auth.KeyCache, token: String, rules: auth.Rules) -> Result[C, auth.Error] with Clock, Spawn
```

Needs `Clock` and `Spawn`.

As `auth.verify`, with these keys. A token whose `kid` is not among
them has the keys fetched again (at most once a minute, so tokens with
made-up ids do not make each request fetch), as an issuer that starts
signing with a new key publishes it first.

### with_keys

```ayu fragment
fn auth.with_keys[T](url: String, body: fn(auth.KeyCache) -> T with e) -> T with Net, Clock, Spawn, e
```

Needs `Net`, `Clock`, `Spawn` and `e`.

Runs `body` with the keys at `url` held: fetched when first asked for,
and again once their `max-age` has passed. A server's `main` starts with
it, and its handlers check tokens with `cache.verify(token, rules)`:

```ayu fragment
auth.with_keys(url, fn(cache: auth.KeyCache) -> Result[(), String] with Net, Spawn, Clock {
  http.serve(8080, fn(req: http.Request) -> http.Response with Spawn, Clock { ... })
})
```

A fetch that fails is the error of each request that asks for ten
seconds, then the next request fetches again: keys that are stale are
not used, and a failing issuer is not asked on every request.

### with_keys_from

```ayu fragment
fn auth.with_keys_from[T](fetch: fn() -> Result[auth.Keys, auth.Error] with e2, body: fn(auth.KeyCache) -> T with e) -> T with Clock, Spawn, e, e2
```

Needs `Clock`, `Spawn`, `e` and `e2`.

As `with_keys`, with the keys from `fetch` (a file, a test's keys).

### verify

```ayu fragment
fn auth.verify[C: json.FromJson](token: String, keys: auth.Keys, rules: auth.Rules) -> Result[C, auth.Error] with Clock
```

Needs `Clock`.

The claims of `token`, checked against `keys` and `rules` at the time it
is now (see the top of this file for what is checked).

### verify_at

```ayu fragment
fn auth.verify_at[C: json.FromJson](token: String, keys: auth.Keys, rules: auth.Rules, now: Time) -> Result[C, auth.Error]
```

As `verify`, at the time `now`.

### sign

```ayu fragment
fn auth.sign[C: json.ToJson](claims: C, key: rsa.PrivateKey, kid: Option[String]) -> Result[String, auth.Error]
```

A token of `claims`, signed with `key` (RS256), its header naming `kid`
if there is one. The claims are the caller's: `exp`, `iat`, `iss` and
`aud` are written as they are given.
