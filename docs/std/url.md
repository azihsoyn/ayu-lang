<!-- Made by `ayu docs` from src/std/url; edit the `///` comments there. -->

# std/url

std/url: a URL made from parts, and read into them (RFC 3986; SPEC
§13.6). It is pure.

```ayu run
import "std/url"

fn show(r: Result[url.Url, url.Error]) -> String = match r {
  Ok(u) => u.text()
  Err(e) => "not a URL: ${e}"
}

fn file(api: url.Url, name: String) -> Result[url.Url, url.Error] = url.from(t"${api}/files/${name}?as=${"a&b"}")

pub fn main() with Stdio {
  match url.parse("https://API.example.com/v1/") {
    Ok(api) => {
      print(show(file(api, "report 2026.pdf")))
      print(show(file(api, "../../admin")))
      print(show(file(api, "..")))
      print(api.host())
    }
    Err(e) => print("${e}")
  }
  print(show(url.parse("https://bank.example@evil.example/login")))
}
```

```output
https://api.example.com/v1/files/report%202026.pdf?as=a%26b
https://api.example.com/v1/files/..%2F..%2Fadmin?as=a%26b
not a URL: a value in the path is empty, `.` or `..`: it would be a segment that is not there, or one that goes up
api.example.com
not a URL: the URL has a user before its host (`user@host`): what proves who calls is given as a header, and a host after an `@` is how a URL is made to look like another's
```

**A value is written for where it stands.** `url.from(t"...")` makes a
`Url` from a template, as std/db makes a statement from one: what is in a
`${...}` (a `String`, an `Int`, a `Bool`) is one segment of the path, or
one name or value of the query or the fragment, and every byte of it that
is not a letter, a digit or one of `-._~` is written as `%XX`. So a value
cannot add a segment (`/`), a parameter (`&`, `=`), a query or a fragment
(`?`, `#`), or be read as an escape (`%`).

- A value in the path is a segment that is there: one that is empty, `.`
or `..` is an error, as a server reads those as no segment or as the
directory above.
- Where a URL goes is not a value: a `${...}` where the scheme, the host or
the port is written is an error. The first `${...}` may be a `Url`, the
base the rest is added to (with or without its last `/`); a base with a
query or a fragment, or one that is not first, is an error.
- What the template writes is then read by `url.parse`, so `from` gives
nothing that `parse` refuses.

**A URL is read one way.** `url.parse(text)` reads
`scheme://host[:port][/path][?query][#fragment]` as the RFC writes it, and
refuses what readers take differently:

- a user before the host (`https://bank.example@evil.example/`);
- a `\`, which is a `/` to a browser and a letter to others;
- a space, a tab, a line end or any other control character, anywhere,
which some readers take out;
- a letter outside ASCII (it is written as `%XX`; a host name, in its
`xn--` form);
- a `%` that is not `%XX`, and a character a path, a query or a fragment
does not hold (`"`, `<`, `{`, a second `#`);
- no scheme, no `//`, no host; a host with a character that is not a
letter, a digit, `-` or `.` (so no `_`), unless it is an IPv6 address in
`[...]` as RFC 4291 writes one (eight groups, `::` once, the last two may
be an IPv4 address; no zone, `%25eth0`); a port that is not 1 to 65535;
- a host with an empty label: a leading or trailing `.` (`bank.example.`,
`bank.example.:80`, `.bank.example`), `a..b`, `.` and `..`;
- an IPv4 address in another form than four decimal parts. A host (not in
`[...]`) whose last label is all digits, or starts with `0x` or `0X`, must
be exactly four parts of one to three digits, each 0 to 255, with no
leading zero unless the part is `0`: `2130706433`, `0x7f.1`, `0177.0.0.1`,
`127.1`, `127.0.0.01`, `1.2.3.4.5`, `256.0.0.1`, `example.123` and
`a.0x1` are refused. `1password.example`, `a.1b`, `a.0a`, `10.example` and
`0.0.0.0` are read.

The scheme and the host are given in lower case. Nothing is repaired, and
a path's `.` and `..` are kept as they are written: `parse` says what a
URL is, not what a server will make of it. std/http's client reads a URL
the same way (SPEC §13.6 says how that is checked), calls only `http` and
`https`, and refuses a fragment, which it never sends.

**What a `Url` gives**: `text()`, `scheme()`, `host()`, `port()` (`None`
if it writes none), `path()` and `query()` (as they are written, their
`%XX` not read), `origin()` (`https://api.example.com:8443`) and
`same_origin(other)`, `query_value(name)` (the first value of that name,
its `%XX` and `+` read) and `with_query(name, value)` (the URL with
`name=value` after what its query has). A `Url` is opaque: one is made by
`from` or `parse` only, so holding one says it was read.

`host()` is the text as written, in lower case, not an address: comparing
it is for allowing a known name (`u.host() == "api.example.com"`), not for
refusing addresses, which is the job of `[net]` (SPEC §12.5) and of the
client's `public_only()`.

`url.encode(text)` is what `from` writes for a value, and
`url.decode(text, plus)` reads `%XX` back, and `+` as a space if `plus` (a
query written by a form); it is `None` for a `%` that is not `%XX`, or
bytes that are not UTF-8. A space is written `%20`, never `+`.

An error says what is wrong, and not what is written there: a URL may
hold a token.

`examples/url.ayu` tests each of the above.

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

### Route

```ayu fragment
pub trait Route {
  /// The page at the path `segments` has from `from` on (with the query of
  /// `u`), or `None`: what a table that holds this one in a field reads it
  /// with. (Written by `derives Route`.)
  fn parse_at(segments: Array[String], from: Int, u: Url) -> Option[Self]

  /// The page's address: its path, then its query if it has one
  /// (`/search?q=milk`), each value written as `%XX` where it is not a
  /// letter, a digit or one of `-._~`.
  fn href(self) -> String

  /// The page at `u` (its path, and its query), or `None` if no page is
  /// there.
  fn parse(u: Url) -> Option[Self] = match route_segments(u) {
    Some(s) => Self.parse_at(s, 0, u)
    None => None
  }
}
```

A type whose values are the pages of a site, each at an address of its
own: `derives Route` writes it from the `@route("/todos/:id")` on each
constructor (SPEC §10.4, "Routes"). The two directions are made from one
declaration, so a link and the page it opens cannot disagree:
`Page.parse(u)` is `Some(p)` for the address `p.href()` of every page `p`.
A field whose type is another table takes the rest of the path
(`@route("/admin") Admin(page: AdminPage)`), so that tables nest.

```ayu run
import "std/url"

enum Page derives Eq, Show, Route {
  @route("/")
  Home
  @route("/todos/new")
  New
  @route("/todos/:id")
  Todo(id: Int)
  @route("/users/:name/todos")
  UserTodos(name: String)
  @route("/search")
  Search(q: String, page: Option[Int])
}

fn at(path: String) -> String = match url.parse("https://example.com${path}") {
  Ok(u) => match Page.parse(u) {
    Some(p) => "${p}"
    None => "no page"
  }
  Err(_) => "not a URL"
}

pub fn main() with Stdio {
  print(Todo(id: 3).href())
  print(UserTodos(name: "Ada Lovelace").href())
  print(Search(q: "milk & eggs", page: Some(2)).href())
  print(at("/"))
  print(at("/todos/new"))
  print(at("/todos/42/"))
  print(at("/todos/forty-two"))
  print(at("/users/a%2Fb/todos"))
  print(at("/search?q=milk"))
  print(at("/search"))
}
```

```output
/todos/3
/users/Ada%20Lovelace/todos
/search?q=milk%20%26%20eggs&page=2
Home
New
Todo(42)
no page
UserTodos("a/b")
Search("milk", None)
no page
```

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

### route_nested

```ayu fragment
fn url.route_nested[T: url.Route](segments: Array[String], from: Int, u: url.Url) -> Option[T]
```

The page of a table held in a field, at what is left of the path from
`from` on. (For `derives Route`.)

### route_nest

```ayu fragment
fn url.route_nest(prefix: String, href: String) -> String
```

The address of a page of a table held in a field, `href`, after the
path `prefix` of the page that holds it: `/admin` and `/users` make
`/admin/users`, and `/admin` and `/` make `/admin`. (For `derives
Route`.)

### route_segments

```ayu fragment
fn url.route_segments(u: url.Url) -> Option[Array[String]]
```

The segments of `u`'s path, each with its `%XX` read: `[]` for `/` (or
no path), `["todos", "3"]` for `/todos/3` or `/todos/3/`. `None` if a
segment is empty (`//`), `.` or `..`, or is not `%XX` and UTF-8, as no
page is there. (For `derives Route`.)

### route_int

```ayu fragment
fn url.route_int(text: String) -> Option[Int]
```

The `Int` a segment or a query value writes, in the one way `href`
writes it: digits with no leading `0` (but `0` itself), after a `-` for
one below zero. `None` for any other text, and for one too large. (For
`derives Route`.)

### route_bool

```ayu fragment
fn url.route_bool(text: String) -> Option[Bool]
```

The `Bool` a query value writes: `true` or `false`. (For `derives
Route`.)

### route_value_int

```ayu fragment
fn url.route_value_int(u: url.Url, name: String) -> Option[Option[Int]]
```

The `Int` of the query's `name`: `Some(None)` if it is not there, and
`None` if what is there is not an `Int` (`route_int`). (For `derives
Route`.)

### route_value_bool

```ayu fragment
fn url.route_value_bool(u: url.Url, name: String) -> Option[Option[Bool]]
```

The `Bool` of the query's `name`: `Some(None)` if it is not there, and
`None` if what is there is not `true` or `false`. (For `derives Route`.)

### route_query

```ayu fragment
fn url.route_query(href: String, name: String, value: String) -> String
```

`href` with `name=value` after its query. (For `derives Route`.)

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
