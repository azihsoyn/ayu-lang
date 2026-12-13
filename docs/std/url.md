<!-- Made by `ayu docs` from src/std/url; edit the `///` comments there. -->

# std/url

std/url: a URL made from parts, and read into them (RFC 3986; SPEC §13.6).

```ayu fragment
import "std/url"

let u = url.from(t"${base}/users/${id}/posts?tag=${tag}&limit=${n}")?
u.text()                        // "https://api.example.com/v1/users/7/posts?tag=a%26b&limit=10"
let given = url.parse(text)?    // or why the text is not a URL
given.host()                    // "api.example.com"
```

It is pure.

**A value is written for where it stands.** In `url.from`, what is in a
`${...}` is one segment of the path, or one value of the query: its `/`,
`?`, `&`, `=`, `#`, `%` and spaces are written as `%XX`, so a value cannot
add a segment, a parameter or a fragment, or end the path. A URL made by
joining text has whatever the text has. The first `${...}` may be a `Url`,
the base the rest is added to; where the URL goes (its scheme, its host,
its port) is never text from a `${...}`.

**A URL is read one way.** `parse` reads what the RFC writes and nothing
else: a URL with a user and a password before the host (`https://a@b/`),
a `\`, a space, a control character or a letter outside ASCII is an
error, as is a `%` that is not `%XX`. Two readers that take such a URL
differently are how a check made on one host lets a call go to another.

An error says what is wrong, and not what is written there: a URL may
hold a token.

## Types

### Error

```ayu fragment
pub struct Error derives Eq {
  message: String
}
```

Why text is not a URL, or a template does not make one.

### Url

```ayu fragment
pub opaque struct Url derives Eq
```

A URL: `scheme://host[:port][/path][?query][#fragment]`.

### Draft

```ayu fragment
pub opaque struct Draft
```

A URL as a template writes it, before it is checked: `url.from` takes one.

### Part

```ayu fragment
pub opaque struct Part
```

What a `${...}` of a URL holds.

## Traits implemented

- `impl Show for Error`
- `impl Template[Part] for Draft`
- `impl Hole[Part] for String`
- `impl Hole[Part] for Int`
- `impl Hole[Part] for Bool`
- `impl Hole[Part] for Url`

## Functions

### Url.text

```ayu fragment
fn url.Url.text(self: url.Url) -> String
```

The URL as text.

### Url.scheme

```ayu fragment
fn url.Url.scheme(self: url.Url) -> String
```

`https`: in lower case.

### Url.host

```ayu fragment
fn url.Url.host(self: url.Url) -> String
```

`api.example.com`, `10.0.0.7` or `[::1]`: a name in lower case.

### Url.port

```ayu fragment
fn url.Url.port(self: url.Url) -> Option[Int]
```

The port, if the URL writes one.

### Url.path

```ayu fragment
fn url.Url.path(self: url.Url) -> String
```

`/users/7`, as it is written (its `%XX` not read); "" for none.

### Url.query

```ayu fragment
fn url.Url.query(self: url.Url) -> String
```

`tag=a%26b&limit=10`, as it is written; "" for none.

### Url.origin

```ayu fragment
fn url.Url.origin(self: url.Url) -> String
```

`https://api.example.com:8443`: where the URL goes, without what it asks
for there.

### Url.same_origin

```ayu fragment
fn url.Url.same_origin(self: url.Url, other: url.Url) -> Bool
```

Whether `other` goes to the same scheme, host and port.

### Url.query_value

```ayu fragment
fn url.Url.query_value(self: url.Url, name: String) -> Option[String]
```

The first value of `name` in the query, its `%XX` and `+` read; `None`
if the name is not there.

### Url.with_query

```ayu fragment
fn url.Url.with_query(self: url.Url, name: String, value: String) -> url.Url
```

The URL with `name=value` after what its query has.

### from

```ayu fragment
fn url.from(draft: url.Draft) -> Result[url.Url, url.Error]
```

The URL a template writes: `url.from(t"${base}/users/${id}?tag=${tag}")`.
Each value is written as `%XX` wherever it is not a letter, a digit or one
of `-._~`. It is an error if a value stands where the scheme, the host or
the port is; if a value in the path is empty, `.` or `..` (a segment that
is not there, or that goes up); if a base is not the first thing, or has a
query or a fragment; or if what is written is not a URL (`parse`).

### encode

```ayu fragment
fn url.encode(text: String) -> String
```

`text` with every byte that is not a letter, a digit or one of `-._~`
written as `%XX`: one segment of a path, or one name or value of a query.

### decode

```ayu fragment
fn url.decode(text: String, plus: Bool) -> Option[String]
```

`text` with its `%XX` read as bytes, and with `plus` its `+` as a space
(a query written by a form). `None` if a `%` is not `%XX`, or the bytes
are not UTF-8.

### parse

```ayu fragment
fn url.parse(text: String) -> Result[url.Url, url.Error]
```

The URL `text` is: `scheme://host[:port][/path][?query][#fragment]`, as
RFC 3986 writes it, and nothing a reader would have to guess at.
