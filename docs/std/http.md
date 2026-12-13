<!-- Made by `ayu docs` from src/std/http; edit the `///` comments there. -->

# std/http

std/http: an HTTP/1.1 server, and a client (SPEC §13.6).

```ayu fragment
import "std/http"

fn app(req: http.Request) -> http.Response {
  let at = req.route(["GET /", "GET /square/:n"])
  match at.pattern {
    "GET /" => http.text(200, "hello\n")
    "GET /square/:n" => square(at.param("n"))
    _ => at.unmatched()
  }
}

pub fn main() with Net, Spawn, Stdio {
  match http.serve(8080, app) {
    Ok(_) => {}
    Err(e) => print("cannot serve: ${e}")
  }
}
```

A server is one function from a `Request` to a `Response`. `serve` needs
`Net` and `Spawn`, and whatever capabilities the function has and no more:
a server that reads files says `with Fs` on its function, and on `main`.

Reading a request and writing a response are pure, so a server is tested
without a network: `app(http.request("GET", "/square/12"))`.

A `Client` calls another server, with `Net` alone: `http.fetch(url)`, or
`http.client()` and its methods (below).

## Types

### Request

```ayu fragment
pub struct Request {
  method: String
  path: String
  query: String
  headers: Array[(String, String)]
  // As it came: `req.text()` and `req.json()` read it.
  body: Bytes
  // The address of the other end of the connection, as the socket says
  // (so the client cannot make it up): a proxy's, if one is in between.
  // `client_ip` reads past the proxies a program trusts. `None` in a
  // request a test makes, unless it says one (`with_peer`).
  peer: Option[ip.Addr]
  // The route that answers it, where `Routes` found one: `req.param` reads
  // its `:name` parts.
  route: Route
}
```

A request. `path` is as it was sent, without the query: `/todos/3`.
`query` is what followed the `?`, and `headers` are in the order sent.

### Response

```ayu fragment
pub struct Response {
  status: Int
  headers: Array[(String, String)]
  body: Bytes
  // Whether it is sent as it is given, even against HTTP: see `as_is`.
  as_is: Bool
  // Whether it was sent already, in pieces (`Outgoing.stream` gives such a
  // response for the handler to return): the server then writes nothing.
  sent: Bool
}
```

A response. `serve` adds `Content-Length`, and `Connection: close` to the
last one of a connection.

### Route

```ayu fragment
pub struct Route {
  // The pattern that matched, or "" if none did.
  pattern: String
  // What the pattern's `:name` parts stood for.
  params: Array[(String, String)]
  // If none matched: the methods of the patterns whose path did.
  allowed: Array[String]
}
```

Which of a list of patterns a request matched: see `Request.route`.

### SameSite

```ayu fragment
pub enum SameSite derives Eq, Show {
  // With requests this site makes, and when a link on another site is
  // followed here; not with what another site's page sends by itself (a
  // form it posts, an image). The default, as browsers have it.
  Lax
  // Only with requests this site makes: not even when a link is followed.
  Strict
  // With every request, another site's too (`SameSite=None`): for a cookie
  // an API of another site's pages reads. It needs `Secure`.
  CrossSite
}
```

Where a cookie is sent from (`SameSite`).

### Cookie

```ayu fragment
pub opaque struct Cookie
```

A cookie to set. It has no `Show`: its value is often what signs a user in.

### Endpoint

```ayu fragment
pub opaque struct Endpoint[Req, Res]
```

An endpoint: a method and a path, with the type of what is sent to it and
of what comes back. It is a value that the server and what calls it share:

```ayu fragment
pub fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos")
```

`Req` says where what is sent is read from: `http.Path[T]` is the path's
`:name` parts, `http.Query[T]` the query, `http.Body[T]` the body as JSON,
and `()` nothing. A tuple of them is each of them:

```ayu fragment
pub fn rename_todo() -> http.Endpoint[(http.Path[TodoAt], http.Body[NewTodo]), Todo] =
  http.put("/todos/:id")
```

Each has one constructor, of its name, so a handler's parameter takes out
what was read:

```ayu fragment
fn one(http.Path(at): http.Path[TodoAt]) -> Result[Todo, http.Error] = find(at.id)
```

### Path

```ayu fragment
pub enum Path[T] {
  Path(T)
}
```

The `:name` parts of an endpoint's path, each the field of that name:
for `/todos/:todo/comments/:id`, a `T` with the fields `todo` and `id`. A
part is read as what its field takes, as a query's value is.

### Query

```ayu fragment
pub enum Query[T] {
  Query(T)
}
```

The query, each name a field of `T`: as `Request.query_as` reads it.

### Body

```ayu fragment
pub enum Body[T] {
  Body(T)
}
```

The body, read as JSON. No body at all is `null`, which an `Option` reads.

### Sent

```ayu fragment
pub trait Sent {
  fn read(req: Request, at: Route) -> Result[Self, Error]
}
```

What an endpoint can take: something read from a request. `at` is the
route, for the path's parts. A type of the program can be one too: one
that is read from a header, say.

### Call

```ayu fragment
pub struct Call derives Eq {
  method: String
  url: String
  body: Option[String]
}
```

A request to an endpoint, as a page sends it (`html.call`, SPEC §10.6):
the method, the path with its `:name` parts and its query filled in, and
the body as JSON, if there is one. It shows as its method and path, and
never its query or body, which may hold what is not for a log.

### Asked

```ayu fragment
pub trait Asked {
  fn ask(self, call: Call) -> Call
}
```

What can be sent to an endpoint from a page: the counterpart of `Sent`,
which puts into a request what `Sent` reads out of it.

### Error

```ayu fragment
pub struct Error derives Eq, Show {
  status: Int
  message: String
}
```

Why a handler did not answer: the status, and words for the one who asked.
It is sent as RFC 9457 has it: `{"title": "Not Found", "status": 404,
"detail": "there is no todo 9"}`, as `application/problem+json`.

### Router

```ayu fragment
pub opaque struct Router
```

A request on its way through the endpoints of a server: each `handle`
answers it if it is that endpoint's, and `response` is the answer.

```ayu fragment
fn app(req: http.Request) -> http.Response with Fs =
  http.router(req)
    .handle(api.list_todos(), list)
    .handle(api.add_todo(), add)
    .response()
```

The capabilities of `app` are those of the handlers, and no more.

### Cors

```ayu fragment
pub opaque struct Cors
```

Which origins may read, and what they may send.

### Routes

```ayu fragment
pub opaque struct Routes[e]
```

Routes whose handlers need `e`. Each method gives the routes with one
thing more.

### Server

```ayu fragment
pub opaque struct Server
```

How a server is set up: what it listens on, and when it stops. Each method
gives the server with one thing changed, and `run` starts it:

```ayu fragment
http.server().on("0.0.0.0", port: 8080).run(app)
```

What is not said is the careful choice: only this machine reaches it.

### Incoming

```ayu fragment
pub opaque linear struct Incoming
```

The body of a request that is not read yet (`Server.run_streaming`). It
is linear: a handler ends it once, by reading it (`fold`) or by refusing
it (`refuse`), and the compiler says so if it does neither, or both, or
keeps it for after the response.

### Outgoing

```ayu fragment
pub opaque linear struct Outgoing
```

The response to a request, not sent yet (`Incoming.reply`,
`Incoming.fold_to_reply`). It is linear: a handler ends it once, by
sending a response in pieces (`stream`) or whole (`send`).

### Piece

```ayu fragment
pub enum Piece[S] {
  // These bytes, and the state to go on with.
  More(Bytes, S)
  // The response is whole.
  End
  // It cannot be finished: the connection is closed without the end of the
  // response, so that the one who reads it knows it is not whole. The text
  // is the handler's own (to write down before it says so): it is not sent.
  Fail(String)
}
```

What the function of a response in pieces says next.

### BodyError

```ayu fragment
pub enum BodyError derives Eq {
  // It is larger than the `limit`.
  BodyTooLarge
  // It did not come within the time.
  BodyTooSlow
  // The connection ended first, or what came is not a body in chunks.
  BodyBroken(String)
}
```

Why a body was not read to its end.

### Events

```ayu fragment
pub opaque struct Events[Req, Ev]
```

An endpoint that sends events, one after another, for as long as the
connection lasts: server-sent events (`text/event-stream`), as a page
listens to them with `html.events` (SPEC §10.6, "Events from the
server"). Like an `Endpoint`, a value the server and the page share:

```ayu fragment
pub fn changes() -> http.Events[(), Change] = http.events("/todos/changes")
```

It is a `GET`. `Req` is what the page sends with it, read as an
endpoint's is: `http.Path[T]`, `http.Query[T]`, or `()`; a body cannot
be sent. Each event is an `Ev`, sent as JSON.

### Pushed

```ayu fragment
pub enum Pushed[Ev, S] {
  // Send this event, and go on with the state.
  Push(Ev, S)
  // Send nothing the page sees (a comment line), and go on: what keeps a
  // quiet connection from being closed by what is between the two.
  Ping(S)
  // The stream is over. A browser then connects again after a few
  // seconds; a page that wants no more stops listening.
  Close
}
```

What the function of an event stream says next.

### Part

```ayu fragment
pub enum Part derives Eq, Show {
  // A field's name and its text.
  Field(String, String)
  FileStart(FileStart)
  FileBytes(Bytes)
  FileEnd
}
```

A part of a body in `multipart/form-data` (RFC 7578), as
`Incoming.fold_multipart` gives them, in the order they came: a field of
text whole, a file in pieces between its start and its end.

### FileStart

```ayu fragment
pub struct FileStart derives Eq, Show {
  field: String
  // Without its directories (`../../etc/passwd` is `passwd`), without
  // control characters, and "" for `.` and `..`. It is the name that the
  // sender chose: a name to show, and not one to store a file by.
  file_name: String
  // What the sender says it is (`image/png`), and not checked: its bytes
  // say what it is. `application/octet-stream` if it says nothing.
  content_type: String
}
```

The start of a file: the field it is for, the name it had where it was
sent, and the type that the sender said it is.

### File

```ayu fragment
pub struct File derives Eq {
  // As `FileStart.file_name`: a name to show.
  file_name: String
  // As `FileStart.content_type`: what the sender says.
  content_type: String
  bytes: Bytes
}
```

A file sent with a form, whole: a field of a type that `Request.multipart`
reads (`avatar: http.File`).

### Client

```ayu fragment
pub opaque struct Client
```

How a client calls: each method gives the client with one thing changed.
What is not said is the careful choice: 30 seconds for a whole call, a
body of at most 10 MiB, and no redirect followed.

### ClientError

```ayu fragment
pub enum ClientError derives Eq {
  // The request is not one the client sends: a URL or a header that is not
  // as the RFCs write it, which is refused, never repaired.
  Invalid(String)
  // What the client does not do: any call under `ayu test`.
  Unsupported(String)
  // The host's name could not be resolved.
  Dns(String)
  // No connection could be made, or `[net]` in ayu.toml does not list the
  // host and port: nothing was sent.
  Connect(String)
  // No TLS connection could be made: the server's certificate was refused
  // (not trusted, expired, for another name), or the handshake failed.
  // Nothing was sent.
  Tls(String)
  // The client's timeout passed.
  Timeout
  // The task was cancelled, or its deadline passed (SPEC §8.2).
  Cancelled
  // The response's head or body is larger than the client takes.
  TooLarge(String)
  // The response is not HTTP/1.1 as RFC 9112 writes it, or its body is not
  // the gzip its `Content-Encoding` says it is.
  Protocol(String)
  // A redirect that was not followed: one more than the client follows, or
  // one that does not say where to, or one to a host and port `[net]` in
  // ayu.toml does not list.
  Redirect(String)
  // The connection failed after the request began to be sent: the server
  // may have acted on it.
  Io(String)
}
```

Why a call got no response. Its text names the host at most: never the
URL (its query may hold a token), a header's value or a body.

## Traits implemented

- `impl Sent for ()`
- `impl[T: json.FromJson] Sent for Path[T]`
- `impl[T: json.FromJson] Sent for Query[T]`
- `impl[T: json.FromJson] Sent for Body[T]`
- `impl[A: Sent, B: Sent] Sent for (A, B)`
- `impl[A: Sent, B: Sent, C: Sent] Sent for (A, B, C)`
- `impl Show for Call`
- `impl Asked for ()`
- `impl[T: json.ToJson] Asked for Path[T]`
- `impl[T: json.ToJson] Asked for Query[T]`
- `impl[T: json.ToJson] Asked for Body[T]`
- `impl[A: Asked, B: Asked] Asked for (A, B)`
- `impl[A: Asked, B: Asked, C: Asked] Asked for (A, B, C)`
- `impl Show for BodyError`
- `impl Show for File`
- `impl json.FromJson for File`
- `impl Show for ClientError`

## Functions

### text

```ayu fragment
fn http.text(status: Int, body: String) -> http.Response
```

A response with a body of plain text.

### html

```ayu fragment
fn http.html(status: Int, body: String) -> http.Response
```

A response with a body of HTML.

### json

```ayu fragment
fn http.json[T: json.ToJson](status: Int, x: T) -> http.Response
```

A response whose body is `x` as JSON.

### bytes

```ayu fragment
fn http.bytes(status: Int, content_type: String, body: Bytes) -> http.Response
```

A response whose body is those bytes, of that type: `http.bytes(200,
"image/png", picture)`.

### empty

```ayu fragment
fn http.empty(status: Int) -> http.Response
```

A response without a body: `http.empty(204)`.

### Response.with_header

```ayu fragment
fn http.Response.with_header(self: http.Response, name: String, value: String) -> http.Response
```

The response with one more header, as `Request.with_header`.

### Response.as_is

```ayu fragment
fn http.Response.as_is(self: http.Response) -> http.Response
```

The response, to be sent as it is given even where HTTP says otherwise:
with its body, though its status has none (a 204, say). It is for a
server that must answer as another one did; what reads such a response
may take the body for the next response. `ayu lint` reports each use.

### Response.gzipped

```ayu fragment
fn http.Response.gzipped(self: http.Response, req: http.Request) -> http.Response
```

The response with its body as gzip, if `req` says it takes gzip
(`Accept-Encoding`) and the body is worth it: of a type that is text
(`gzip_worth`), of 1 KiB or more, with a status whose body is the
resource (not a 206, a 204 or a 304) and not encoded already. Otherwise
it is the response as it is. Where the answer depends on the request it
says so (`Vary: Accept-Encoding`), so a cache keeps both; a strong
`ETag` becomes weak, as the bytes are not those it named.

**It is asked for, response by response, and never of a secret beside
what someone else chose.** How small a body becomes tells what repeats
in it: a page with a token and text from the request, compressed
together, gives the token away to who sees its size (BREACH). So
nothing compresses every response of a server.

### Response.text

```ayu fragment
fn http.Response.text(self: http.Response) -> Option[String]
```

The body as text, if it is UTF-8: what a test compares.

### Response.header

```ayu fragment
fn http.Response.header(self: http.Response, name: String) -> Option[String]
```

The first header of that name, whatever its letters' case: what a
client reads of a response.

### Response.json

```ayu fragment
fn http.Response.json[T: json.FromJson](self: http.Response) -> Result[T, json.Error]
```

The body read as JSON: what a test of an endpoint compares, and what a
client reads of a response.

### request

```ayu fragment
fn http.request(method: String, target: String) -> http.Request
```

A request as a test makes it: `http.request("GET", "/todos?done=true")`.

### Request.with_body

```ayu fragment
fn http.Request.with_body(self: http.Request, body: String) -> http.Request
```

The request with a body of text, for a test.

### Request.with_bytes

```ayu fragment
fn http.Request.with_bytes(self: http.Request, body: Bytes) -> http.Request
```

The request with a body of bytes.

### Request.text

```ayu fragment
fn http.Request.text(self: http.Request) -> Option[String]
```

The body as text, if it is UTF-8.

### Request.with_json

```ayu fragment
fn http.Request.with_json[T: json.ToJson](self: http.Request, x: T) -> http.Request
```

The request with `x` as its body, as JSON and said to be: what a test
sends an endpoint that takes a `Body`.

### Request.with_json_text

```ayu fragment
fn http.Request.with_json_text(self: http.Request, body: String) -> http.Request
```

The request with JSON that is written out as its body: what a test
sends to see a body that does not fit refused.

### Request.with_header

```ayu fragment
fn http.Request.with_header(self: http.Request, name: String, value: String) -> http.Request
```

The request with one more header, for a test.

### Request.with_peer

```ayu fragment
fn http.Request.with_peer(self: http.Request, peer: ip.Addr) -> http.Request
```

The request from `peer`, for a test.

### Request.client_ip

```ayu fragment
fn http.Request.client_ip(self: http.Request, *, proxies: ip.Set) -> Option[ip.Addr]
```

The client's address: the peer's, or, where the peer is one of
`proxies` (a load balancer's addresses), the address it says it
forwarded the request for.

`X-Forwarded-For` is read from its right (every such header, in the
order sent, is one list), past each address in `proxies`, to the first
that is not one, and no further: what is to its left was written by the
client, who may write anything, so it is never looked at. Without
`proxies` nothing is read from it.

`None` where who sent it is not known: the peer is not known (a test's
request), the peer is a proxy and no header says for whom (a proxy that
was set up without it, another way in, a service beside it), every
address is a proxy's, or an address it was to read is not one
(`unknown`, a name). A list of who may come in then lets none in. A
proxy's own address is never the client's.

An address may have a port as some proxies write it (`203.0.113.7:4711`,
`[2001:db8::1]:443`): digits, and nothing else after it.

`Forwarded` (RFC 7239) is not read: the load balancers in use promise
to write X-Forwarded-For, not to write `Forwarded` or remove a client's,
and one that passes a client's on would let the client name itself
(SPEC §16).

### Request.param

```ayu fragment
fn http.Request.param(self: http.Request, name: String) -> String
```

What the `:name` part of its route stood for, decoded, where `Routes`
answers it: "" for a name its route does not have.

### Request.header

```ayu fragment
fn http.Request.header(self: http.Request, name: String) -> Option[String]
```

The first header of that name, whatever its letters' case.

### Request.query_value

```ayu fragment
fn http.Request.query_value(self: http.Request, name: String) -> Option[String]
```

The first value of that name in the query, decoded: for `?q=a+b%21`,
`req.query_value("q")` is `Some("a b!")`.

### Request.json

```ayu fragment
fn http.Request.json[T: json.FromJson](self: http.Request) -> Result[T, json.Error]
```

The body read as JSON: `let new: NewTodo = req.json()?`.

### Request.multipart

```ayu fragment
fn http.Request.multipart[T: json.FromJson](self: http.Request) -> Result[T, json.Error]
```

The body read as a form in `multipart/form-data`, whole (it is within
1 MiB, as every body read so): `let p: Profile = req.multipart()?`. Its
fields are read as `query_as` reads a query's names, and a file as a
`File` field. A body too large to hold is read in pieces, by
`Incoming.fold_multipart`.

### Request.query_as

```ayu fragment
fn http.Request.query_as[T: json.FromJson](self: http.Request) -> Result[T, json.Error]
```

The query read as a type, each name as a field: for `?done=true&limit=10`,
`let search: Search = req.query_as()?` is `Search { done: Some(true),
limit: 10 }`. A value is read as what its field takes: a number or
`true` or `false` where the field is one, and text where it is text. A
name written more than once is a list (`?tag=a&tag=b`), and so is one
written once whose field is a list. A name that is not written is a
field that is missing: an `Option` reads it as `None`.

### Request.route

```ayu fragment
fn http.Request.route(self: http.Request, patterns: Array[String]) -> http.Route
```

The first of `patterns` that the request matches. A pattern is a method
and a path, `"GET /todos/:id"`: a part that starts with `:` stands for
any one part of the path, and `Route.param` gives what it stood for.

```ayu fragment
let at = req.route(["GET /todos", "GET /todos/:id"])
match at.pattern {
  "GET /todos" => list()
  "GET /todos/:id" => show(at.param("id"))
  _ => at.unmatched()
}
```

### Route.param

```ayu fragment
fn http.Route.param(self: http.Route, name: String) -> String
```

What `:name` stood for in the path, decoded; "" if the pattern has none.

### Route.unmatched

```ayu fragment
fn http.Route.unmatched(self: http.Route) -> http.Response
```

The response for a request that matched no pattern: 404, or 405 with the
methods there are if the path is one of the patterns'.

### cookie

```ayu fragment
fn http.cookie(name: String, value: String) -> Result[http.Cookie, String]
```

A cookie `name` of `value`: `HttpOnly`, `Secure`, `SameSite=Lax`, for
this host and every path, until the browser is closed. An error if the
name is not a word (a token of RFC 9110) or the value has a character a
cookie's cannot: a space, `"`, `,`, `;`, `\`, a control character, or one
outside ASCII. What may hold any text goes in as `base64.encode_url`.

### secret_cookie

```ayu fragment
fn http.secret_cookie(name: String, value: Secret[String]) -> Result[http.Cookie, String]
```

As `cookie`, of a value that is a secret (a session's token).

### Cookie.name

```ayu fragment
fn http.Cookie.name(self: http.Cookie) -> String
```

### Cookie.max_age

```ayu fragment
fn http.Cookie.max_age(self: http.Cookie, d: Duration) -> http.Cookie requires d.as_ms() >= 1000 && d.as_ms() <= 34560000000
```

Requires `d.as_ms() >= 1000 && d.as_ms() <= 34560000000`.

How long the browser keeps it (`Max-Age`): at least a second, and at
most 400 days, which is as long as browsers keep one.

### Cookie.same_site

```ayu fragment
fn http.Cookie.same_site(self: http.Cookie, s: http.SameSite) -> http.Cookie requires s != CrossSite || self.secure
```

Requires `s != CrossSite || self.secure`.

From where it is sent: see `SameSite`. `CrossSite` is for a cookie that
is `Secure`, as browsers take no other.

### Cookie.path

```ayu fragment
fn http.Cookie.path(self: http.Cookie, path: String) -> http.Cookie requires is_cookie_path(path) && (path == "/" || !self.name.starts_with("__Host-"))
```

Requires `is_cookie_path(path) && (path == "/" || !self.name.starts_with("__Host-"))`.

Sent only with requests under `path`. A cookie is not kept from the
rest of the site by its path (a page of the site reads it through a
frame): it is which requests carry it. Not for a `__Host-` cookie,
whose path is `/`.

### Cookie.domain

```ayu fragment
fn http.Cookie.domain(self: http.Cookie, domain: String) -> http.Cookie requires is_cookie_domain(domain) && !self.name.starts_with("__Host-")
```

Requires `is_cookie_domain(domain) && !self.name.starts_with("__Host-")`.

Sent to `domain` and every host under it, where without it the cookie
is for the host that set it alone. Every host under the domain can
then read it, and set one of its name. Not for a `__Host-` cookie.

### Cookie.readable_by_scripts

```ayu fragment
fn http.Cookie.readable_by_scripts(self: http.Cookie) -> http.Cookie
```

Read by the page's scripts too (without `HttpOnly`): for what a page
shows, never for what signs a user in, which a script injected into
the page would then read.

### Cookie.over_http

```ayu fragment
fn http.Cookie.over_http(self: http.Cookie) -> http.Cookie requires !self.name.starts_with("__Host-") && !self.name.starts_with("__Secure-") && self.same_site != CrossSite
```

Requires `!self.name.starts_with("__Host-") && !self.name.starts_with("__Secure-") && self.same_site != CrossSite`.

Sent over `http://` too (without `Secure`): for a server run on a
developer's machine without TLS, in a browser that does not take
`localhost` for secure. Not for a `__Host-` or `__Secure-` cookie, nor a
`CrossSite` one, which browsers take only with `Secure`.

### Cookie.expired

```ayu fragment
fn http.Cookie.expired(self: http.Cookie) -> http.Cookie
```

The cookie that takes this one back: of the same name, path and domain
(a browser keeps a cookie that another path's or domain's would
replace), with no value, and gone at once.

### Cookie.header

```ayu fragment
fn http.Cookie.header(self: http.Cookie) -> String
```

The value of its `Set-Cookie` header.

### Response.with_cookie

```ayu fragment
fn http.Response.with_cookie(self: http.Response, cookie: http.Cookie) -> http.Response
```

The response, setting `cookie` (one `Set-Cookie` header a cookie).

### Request.cookie

```ayu fragment
fn http.Request.cookie(self: http.Request, name: String) -> Option[String]
```

The value of the cookie `name`, if the request carries it once: `None`
if it does not, and if it carries two of that name, of which neither
can be told to be the one this server set (see "cookies" above).

### Request.secret_cookie

```ayu fragment
fn http.Request.secret_cookie(self: http.Request, name: String) -> Option[Secret[String]]
```

As `cookie`, of a value that is a secret (a session's token).

### Request.cookies

```ayu fragment
fn http.Request.cookies(self: http.Request, name: String) -> Array[String]
```

Every value the request carries for the cookie `name`, in order.

### Endpoint.status

```ayu fragment
fn http.Endpoint.status[Req, Res](self: http.Endpoint[Req, Res], status: Int) -> http.Endpoint[Req, Res] requires 200 <= status && status < 300 && status != 204 && status != 205
```

Requires `200 <= status && status < 300 && status != 204 && status != 205`.

The endpoint with another status for what it gives than 200:
`http.post("/todos").status(201)`. It is one of a success that has a
body: not 204 nor 205, which have none (`no_content`).

### Endpoint.no_content

```ayu fragment
fn http.Endpoint.no_content[Req](self: http.Endpoint[Req, ()]) -> http.Endpoint[Req, ()]
```

The endpoint with the status 204, "no content": nothing is sent back.
Only an endpoint that gives `()` has it, so no handler's answer is
dropped: `http.delete("/todos/:id").no_content()`.

### get

```ayu fragment
fn http.get[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

### post

```ayu fragment
fn http.post[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

### put

```ayu fragment
fn http.put[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

### patch

```ayu fragment
fn http.patch[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

### delete

```ayu fragment
fn http.delete[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

### Endpoint.call

```ayu fragment
fn http.Endpoint.call[Req: http.Asked, Res](self: http.Endpoint[Req, Res], req: Req) -> http.Call
```

The request that sends `req` to this endpoint: what `Sent` reads on
the server, written the other way round.

### error

```ayu fragment
fn http.error(status: Int, message: String) -> http.Error
```

### router

```ayu fragment
fn http.router(req: http.Request) -> http.Router
```

### Router.handle

```ayu fragment
fn http.Router.handle[Req: http.Sent, Res: json.ToJson](self: http.Router, to: http.Endpoint[Req, Res], f: fn(Req) -> Result[Res, http.Error] with e) -> http.Router with e
```

Needs `e`.

Answers the request with `f` if it is this endpoint's: what is sent is
read as `Req`, and what `f` gives is written as JSON. A request that
does not read is a 422 that says where.

### Router.response

```ayu fragment
fn http.Router.response(self: http.Router) -> http.Response
```

The answer: what a handler gave, or 404, or 405 with the methods there
are if the path is an endpoint's under another method.

### Router.at

```ayu fragment
fn http.Router.at(self: http.Router, method: String, path: String) -> Result[http.Route, http.Router]
```

The route if the request is that endpoint's and is not answered yet;
otherwise the router to go on with.

### Router.answered

```ayu fragment
fn http.Router.answered(self: http.Router, res: http.Response) -> http.Router
```

### wrap

```ayu fragment
fn http.wrap(handle: fn(http.Request) -> http.Response with e, around: Array[fn(http.Request, fn(http.Request) -> http.Response with e) -> http.Response with e]) -> fn(http.Request) -> http.Response with e
```

`handle` with each of `around` around it, the first outermost.

### under

```ayu fragment
fn http.under(prefix: String, middleware: fn(http.Request, fn(http.Request) -> http.Response with e) -> http.Response with e) -> fn(http.Request, fn(http.Request) -> http.Response with e) -> http.Response with e requires prefix == "/" || (prefix.starts_with("/") && !prefix.ends_with("/"))
```

Requires `prefix == "/" || (prefix.starts_with("/") && !prefix.ends_with("/"))`.

`middleware` for the requests under `prefix` alone, the others going
straight to what is next. A prefix is a path from `/` that does not end
in one, or `/` itself, which is every request.

### wrap_failure

```ayu fragment
fn http.wrap_failure(on_failure: fn(http.Request, String) -> http.Response with e, around: Array[fn(http.Request, fn(http.Request) -> http.Response with e) -> http.Response with e]) -> fn(http.Request, String) -> http.Response with e
```

What answers a request whose handler failed (`run_with`'s `on_failure`),
with `around` around it too. A handler that fails is answered outside
the middlewares around it, so a header they add to every response (CORS's,
without which a browser shows the page a failure of its own in place of
the 500) is missing from that one unless the failure's answer is wrapped
as the handler is:

```ayu fragment
http.server().run_with(http.wrap(app, around), http.wrap_failure(on_failure, around))
```

### cors

```ayu fragment
fn http.cors(origins: Array[String]) -> Result[http.Cors, String]
```

The pages of `origins` may read. An origin is written as a browser sends
it: a scheme, a host and a port if it is not the scheme's own, in lower
case, with no path (`https://app.example.com`, `http://localhost:5173`).
`https://*.example.com` is every host one label under `example.com`, and
not `example.com` itself. An error says which origin is not one.

They may send GET, HEAD, POST, PUT, PATCH and DELETE with the headers
`Content-Type` and `Authorization`, without the user's cookies, and a
browser keeps what a preflight said for ten minutes, unless the methods
below say otherwise.

### cors_any

```ayu fragment
fn http.cors_any() -> http.Cors
```

The pages of every origin may read, without the user's cookies: for
what is public anyway. As `cors` otherwise.

### Cors.methods

```ayu fragment
fn http.Cors.methods(self: http.Cors, methods: Array[String]) -> http.Cors requires methods.all(is_token)
```

Requires `methods.all(is_token)`.

The methods a page may send, in place of the six.

### Cors.headers

```ayu fragment
fn http.Cors.headers(self: http.Cors, names: Array[String]) -> http.Cors requires names.all(is_token)
```

Requires `names.all(is_token)`.

The request headers a page may set, in place of `Content-Type` and
`Authorization`.

### Cors.expose

```ayu fragment
fn http.Cors.expose(self: http.Cors, names: Array[String]) -> http.Cors requires names.all(is_token)
```

Requires `names.all(is_token)`.

The response headers a page's script may read, beyond the few it
always may (`Content-Type`, `Content-Length` and such).

### Cors.credentials

```ayu fragment
fn http.Cors.credentials(self: http.Cors) -> http.Cors requires !self.any
```

Requires `!self.any`.

The page's requests come with the user's cookies for this server, and
it reads the answers: every origin allowed acts as the user. Never
with `cors_any`.

### Cors.max_age

```ayu fragment
fn http.Cors.max_age(self: http.Cors, d: Duration) -> http.Cors requires d.as_s() >= 0 && d.as_s() <= 86400
```

Requires `d.as_s() >= 0 && d.as_s() <= 86400`.

How long a browser keeps what a preflight said: up to a day (browsers
keep it two hours or a day at most).

### Cors.allows

```ayu fragment
fn http.Cors.allows(self: http.Cors, origin: String) -> Bool
```

Whether the pages of `origin` may read.

### Cors.apply

```ayu fragment
fn http.Cors.apply(self: http.Cors, req: http.Request, next: fn(http.Request) -> http.Response with e) -> http.Response with e
```

Needs `e`.

What answers `req`: a preflight is answered here, and another request
by `next`, with the headers that let the origin's page read it if the
origin is allowed. It is a middleware's body:

```ayu fragment
fn cors(req: Request, next: fn(Request) -> Response with Db) -> Response with Db = policy.apply(req, next)
```

### Cors.allowed

```ayu fragment
fn http.Cors.allowed(self: http.Cors, res: http.Response, origin: String) -> http.Response
```

The response, readable by the pages of `origin`.

### Cors.varied

```ayu fragment
fn http.Cors.varied(self: http.Cors, res: http.Response) -> http.Response
```

The response, saying that it depends on the request's origin, which
it does not when every origin gets the same.

### routes

```ayu fragment
fn http.routes() -> http.Routes[e]
```

No routes yet.

### Routes.on

```ayu fragment
fn http.Routes.on(self: http.Routes[e], method: String, path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_token(method) && is_route_path(path)
```

Requires `is_token(method) && is_route_path(path)`.

`handle` answers `method` requests for `path`. A part of the path
written `:name` stands for any one part that is not empty, which the
handler reads with `req.param("name")`.

### Routes.get

```ayu fragment
fn http.Routes.get(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

### Routes.post

```ayu fragment
fn http.Routes.post(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

### Routes.put

```ayu fragment
fn http.Routes.put(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

### Routes.patch

```ayu fragment
fn http.Routes.patch(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

### Routes.delete

```ayu fragment
fn http.Routes.delete(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

### Routes.handle

```ayu fragment
fn http.Routes.handle[Req: http.Sent, Res: json.ToJson](self: http.Routes[e], to: http.Endpoint[Req, Res], f: fn(Req) -> Result[Res, http.Error] with e) -> http.Routes[e] requires is_token(to.method) && is_route_path(to.path)
```

Requires `is_token(to.method) && is_route_path(to.path)`.

`f` answers the endpoint `to` (see "endpoints"): what is sent is read
as `Req`, and what `f` gives is written as JSON.

### Routes.use

```ayu fragment
fn http.Routes.use(self: http.Routes[e], middleware: fn(http.Request, fn(http.Request) -> http.Response with e) -> http.Response with e) -> http.Routes[e]
```

`middleware` around every route of these, and around the answer to a
request that none of them takes. Of two, the first is the outermost.

### Routes.under

```ayu fragment
fn http.Routes.under(self: http.Routes[e], prefix: String, inner: http.Routes[e]) -> http.Routes[e] requires is_route_path(prefix) && !prefix.ends_with("/")
```

Requires `is_route_path(prefix) && !prefix.ends_with("/")`.

The routes of `inner` under `prefix`, inside its middlewares: its
`/users/:id` is `/api/users/:id` under `/api`, and its `/` is `/api`.
A prefix is a path that does not end in `/`.

### Routes.handler

```ayu fragment
fn http.Routes.handler(self: http.Routes[e]) -> Result[fn(http.Request) -> http.Response with e, String]
```

What answers a request: the handler of its route with `req.param`
filled in, inside the middlewares. An error if two routes are one
(see "routes" above), which says both.

### parse

```ayu fragment
fn http.parse(source: String) -> Result[http.Request, http.Response]
```

The request written in `source`, which is its head and its body; or the
response that says why it is not one (400).

### render

```ayu fragment
fn http.render(res: http.Response) -> Bytes
```

The response as it is sent. A header whose name or value holds a line
break is left out: it would be read as two. A response whose status has
no body (`has_no_body`) is sent without the one it was given, and without
a `Content-Length`: what reads it takes the next bytes for the next
response, whatever the length says. (`as_is` says otherwise.)

### serve

```ayu fragment
fn http.serve(port: Int, handle: fn(http.Request) -> http.Response with e) -> Result[(), String] with Net, Spawn, e
```

Needs `Net`, `Spawn` and `e`.

Serves requests on a port, each in its own task, until the program is
asked to stop (SIGTERM, ^C: then it returns `Ok` once the requests in
flight are answered) or the listener fails: `handle` answers each. The
error is why it could not listen, or why it stopped. Only this machine can
reach it. It is `http.server().on("127.0.0.1", port: port).run(handle)`: a
server that is set up another way is written so.

A request whose `handle` fails (a contract, an `assert`) is answered with
a 500, and the server goes on. `run_with` says what else to do then.

### server

```ayu fragment
fn http.server() -> http.Server
```

A server on port 8080 of this machine alone.
It waits 10 seconds for a request's head, 30 for its body, and 30 for the
response to be taken: a server without such limits is held by whoever
sends slowly.

### Server.on

```ayu fragment
fn http.Server.on(self: http.Server, host: String, *, port: Int) -> http.Server
```

On an address of this machine and a port: `"0.0.0.0"` is every address
it has, which is what a container needs to be reached from outside.

### Server.stop_after

```ayu fragment
fn http.Server.stop_after(self: http.Server, connections: Int) -> http.Server requires connections > 0
```

Requires `connections > 0`.

Stopping once that many connections were taken: for a test.

### Server.head_timeout

```ayu fragment
fn http.Server.head_timeout(self: http.Server, d: Duration) -> http.Server requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a request's head may take to come, from the connection's start:
one that takes longer is answered 408 and closed.

### Server.body_timeout

```ayu fragment
fn http.Server.body_timeout(self: http.Server, d: Duration) -> http.Server requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a request's body may take to come, from its head's end: one
that takes longer is answered 408 and closed.

### Server.write_timeout

```ayu fragment
fn http.Server.write_timeout(self: http.Server, d: Duration) -> http.Server requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long the response may take to be taken: the connection of one who
does not read is closed then.

### Server.idle_timeout

```ayu fragment
fn http.Server.idle_timeout(self: http.Server, d: Duration) -> http.Server requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a connection may wait for its next request, after a response:
it is closed then.

### Server.keep_alive

```ayu fragment
fn http.Server.keep_alive(self: http.Server, kept: Bool) -> http.Server
```

Whether a connection carries more than one request, one after another
(it does, unless this says `false`: then each is closed after its
response).

### Server.max_connections

```ayu fragment
fn http.Server.max_connections(self: http.Server, connections: Int) -> http.Server requires connections > 0
```

Requires `connections > 0`.

How many connections it has at one time: one that comes when it has that
many is answered 503 and closed, without a task of its own.

### Server.limited

```ayu fragment
fn http.Server.limited(self: http.Server, limits: http.Limits) -> http.Server
```

### Server.tls

```ayu fragment
fn http.Server.tls(self: http.Server, chain: String, key: Secret[String]) -> http.Server
```

Inside TLS: `https://`. Each connection is accepted with `chain` (PEM
certificates, the server's own first) and `key` (its PEM private key),
as `Listener.accept_tls` takes them: TLS 1.3 and 1.2, and a handshake
done in the connection's own task, so a slow client holds up no other.
A chain or key that does not read, or a key that does not fit the
certificate, is `run`'s error before any connection is served, and the
error never quotes the key.

```ayu fragment
http.server().on("0.0.0.0", port: 8443).tls(chain, key).run(app)
```

### Server.run

```ayu fragment
fn http.Server.run(self: http.Server, handle: fn(http.Request) -> http.Response with e) -> Result[(), String] with Net, Spawn, e
```

Needs `Net`, `Spawn` and `e`.

Serves, as `http.serve` does.

### Server.run_with

```ayu fragment
fn http.Server.run_with(self: http.Server, handle: fn(http.Request) -> http.Response with e, on_failure: fn(http.Request, String) -> http.Response with e) -> Result[(), String] with Net, Spawn, e
```

Needs `Net`, `Spawn` and `e`.

As `run`, with what to answer when `handle` fails: `on_failure` is given
the request and the failure as the host would print it, to write it down
and to choose the response. The text is for the server's own eyes: it
names the program's lines, so it does not belong in the response.

### Server.run_streaming

```ayu fragment
fn http.Server.run_streaming(self: http.Server, handle: fn(http.Request) -> http.Response with e, streams: Array[String], stream: fn(http.Request, http.Incoming) -> http.Response with Net, e) -> Result[(), String] with Net, Spawn, e
```

Needs `Net`, `Spawn` and `e`.

As `run`, where the requests that match one of `streams` (patterns as
`Request.route` takes them, `"POST /imports/:name"`) are given to
`stream` with their body not read yet: a body too large to hold, read
in pieces (`Incoming.fold`). Every other request is `handle`'s, read whole
as with `run`.

```ayu fragment
fn import_csv(req: http.Request, body: http.Incoming) -> http.Response with Net { ... }
http.server().run_streaming(app, ["POST /imports"], import)
```

Which requests are read so is decided from the head, before any handler
runs. A connection that carried one goes on after its response only if
the handler read the body to its end.

### Server.run_streaming_with

```ayu fragment
fn http.Server.run_streaming_with(self: http.Server, handle: fn(http.Request) -> http.Response with e, on_failure: fn(http.Request, String) -> http.Response with e, streams: Array[String], stream: fn(http.Request, http.Incoming) -> http.Response with Net, e) -> Result[(), String] with Net, Spawn, e
```

Needs `Net`, `Spawn` and `e`.

As `run_streaming`, with what to answer when a handler fails (as
`run_with`).

### BodyError.response

```ayu fragment
fn http.BodyError.response(self: http.BodyError) -> http.Response
```

The response that says so: 413, 408 or 400.

### incoming_of

```ayu fragment
fn http.incoming_of(bytes: Bytes) -> http.Incoming
```

A body that is `bytes`, for a handler's test: `fold` gives them as one
piece.

### incoming_in

```ayu fragment
fn http.incoming_in(pieces: Array[Bytes]) -> http.Incoming
```

A body that comes in `pieces`, for a handler's test: `fold` gives them
one at a time, as they would come from a connection (where a piece may
end anywhere).

### Incoming.fold

```ayu fragment
fn http.Incoming.fold[S](self: http.Incoming, init: S, f: fn(S, Bytes) -> Step[S] with e, *, limit: Int, within: Duration) -> Result[S, http.BodyError] with Net, e requires limit > 0 && within.as_ms() > 0
```

Needs `Net` and `e`.

Requires `limit > 0 && within.as_ms() > 0`.

Reads the body: folds `f` over its pieces as they come, as `fold_chunks`
folds over a file's, and gives the last state. A piece may end anywhere.
`limit` is the most bytes it may be, and `within` the time all of it
may take: both are said for each body, and neither has a "none". A
larger one is `BodyTooLarge`, before any of it is read when its length is
said; one that takes longer is `BodyTooSlow`.

One who asked first (`Expect: 100-continue`) is told to send only now.
After a `Stop`, or an error, the rest is not read.

### Incoming.fold_to_reply

```ayu fragment
fn http.Incoming.fold_to_reply[S](self: http.Incoming, init: S, f: fn(S, Bytes) -> Step[S] with e, *, limit: Int, within: Duration) -> (Result[S, http.BodyError], http.Outgoing) with Net, e requires limit > 0 && within.as_ms() > 0
```

Needs `Net` and `e`.

Requires `limit > 0 && within.as_ms() > 0`.

As `fold`, giving also the response to send: for a handler that reads
the body and answers in pieces (`Outgoing.stream`).

### Incoming.reply

```ayu fragment
fn http.Incoming.reply(self: http.Incoming) -> http.Outgoing
```

The response to send, without reading the body (as `refuse`): for a
handler that answers in pieces.

### Incoming.refuse

```ayu fragment
fn http.Incoming.refuse(self: http.Incoming, res: http.Response) -> http.Response
```

Answers without reading the body: `res`, as it is. One who asked first
(`Expect: 100-continue`) then sends none of it.

### Outgoing.gzipped

```ayu fragment
fn http.Outgoing.gzipped(self: http.Outgoing, req: http.Request) -> http.Outgoing
```

The response, to be sent in gzip when `req` takes it and `stream`'s
head is worth it, as `Response.gzipped` says (a body's size is not
known before it is sent, so it is not asked). Each piece `next` gives
is sent when it is given, in gzip (a sync flush): a piece of an export
or an event of a stream is not held back for the ones after it.
`send` sends its response as it is: `res.gzipped(req)` asks for it.

### Outgoing.send

```ayu fragment
fn http.Outgoing.send(self: http.Outgoing, res: http.Response) -> http.Response
```

Sends `res`, whole: what a handler answers when it has nothing to send
in pieces (an error it knows before the first piece).

### Outgoing.stream

```ayu fragment
fn http.Outgoing.stream[S](self: http.Outgoing, given: http.Response, init: S, next: fn(S) -> http.Piece[S] with e, *, within: Duration) -> http.Response with Net, e requires within.as_ms() > 0
```

Needs `Net` and `e`.

Requires `within.as_ms() > 0`.

Sends a response in pieces: the status and headers of `head` (its body
is not used), then what `next` gives from the state, piece after piece,
as `write_chunks` writes a file (chunked transfer encoding). It gives
the response for the handler to return, which says it was sent.

`next` says `More(bytes, state)`, `End`, or `Fail(why)`. After the head
is sent the status cannot change, so a response that cannot be
finished is cut: the connection is closed without the chunk that ends
a response, and the one who reads knows it is not whole. `within`
is the time all of it may take, a millisecond or more: there is no response
without one. One who stops reading ends it the same way.

HTTP/1.0 has no chunks: to such a request the pieces are sent as they
are, and the response ends where the connection does (RFC 9112, 6.3),
so there one that is cut cannot be told from a whole one.

### events

```ayu fragment
fn http.events[Req: http.Sent, Ev: json.ToJson](path: String) -> http.Events[Req, Ev]
```

### Events.pattern

```ayu fragment
fn http.Events.pattern[Req, Ev](self: http.Events[Req, Ev]) -> String
```

The pattern of its requests, for `run_streaming`'s list:
`"GET /todos/changes"`.

### Events.url

```ayu fragment
fn http.Events.url[Req: http.Asked, Ev](self: http.Events[Req, Ev], req: Req) -> String
```

The address a page listens to for `req`: the path with its `:name`
parts and its query filled in.

### Events.serve

```ayu fragment
fn http.Events.serve[Req: http.Sent, Ev: json.ToJson, S](self: http.Events[Req, Ev], req: http.Request, body: http.Incoming, open: fn(Req) -> Result[S, http.Error] with e, next: fn(S) -> http.Pushed[Ev, S] with e, *, within: Duration) -> http.Response with Net, e requires within.as_ms() > 0
```

Needs `Net` and `e`.

Requires `within.as_ms() > 0`.

Answers `req`, a request of this endpoint, with events: `open` reads
what was sent and gives the first state (or the error to answer
instead), and `next` is asked for each event in turn, as `Outgoing.stream`
asks for pieces; it may wait (on a channel, say) until there is one.
Each is sent as it is given. `within` is the time the stream may last,
after which the connection is closed and the browser connects again.

```ayu fragment
fn changes(req: http.Request, body: http.Incoming) -> http.Response with Net, Spawn =
  api.changes().serve(req, body, fn(nothing: ()) -> Result[Int, http.Error] { Ok(0) }, next, within: Duration.s(300))
```

A request of another method or path is answered 405 or 404, and one
whose `Req` does not read 422, as `Router.handle` answers them.

### Incoming.fold_multipart

```ayu fragment
fn http.Incoming.fold_multipart[S](self: http.Incoming, req: http.Request, init: S, f: fn(S, http.Part) -> Step[S] with e, *, limit: Int, within: Duration, parts: Int) -> Result[S, http.BodyError] with Net, e requires limit > 0 && within.as_ms() > 0 && parts > 0
```

Needs `Net` and `e`.

Requires `limit > 0 && within.as_ms() > 0 && parts > 0`.

Reads a body in `multipart/form-data` (RFC 7578), as a browser sends a
form with files: folds `f` over its parts as they come, as `fold` does
over its pieces. A field is given whole, and a file in pieces:
`FileStart`, then `FileBytes` as they come, then `FileEnd`. `limit` and
`within` are `fold`'s, and `parts` the most parts it may have: none of
them has a "none", since a form without them is how a server is run
out of memory. A field's text is at most 64 KiB, and a part's headers
8 KiB.

A body that is not a form, or that ends before its last boundary, is
`BodyBroken` (400), which says why and not what was written.

### client

```ayu fragment
fn http.client() -> http.Client
```

A client with the careful settings.

### fetch

```ayu fragment
fn http.fetch(url: String) -> Result[http.Response, http.ClientError] with Net
```

Needs `Net`.

GET `url`, with the careful settings: `http.client().get(url)`.

### Client.timeout

```ayu fragment
fn http.Client.timeout(self: http.Client, d: Duration) -> http.Client requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a whole call may take: resolving the name, connecting,
sending, the response's head and body, and every redirect. 30 seconds
if not said. There is no call without a limit. At least a millisecond.

### Client.max_body

```ayu fragment
fn http.Client.max_body(self: http.Client, bytes: Int) -> http.Client requires bytes > 0 && bytes <= 1073741824
```

Requires `bytes > 0 && bytes <= 1073741824`.

The largest body of a response that is read: a larger one is
`TooLarge`. 10 MiB if not said; at most 1 GiB.

### Client.max_redirects

```ayu fragment
fn http.Client.max_redirects(self: http.Client, n: Int) -> http.Client requires n >= 0 && n <= 20
```

Requires `n >= 0 && n <= 20`.

How many redirects (301, 302, 303, 307, 308) a call follows: 0 if not
said, so that a redirect is the response; at most 20.

### Client.public_only

```ayu fragment
fn http.Client.public_only(self: http.Client) -> http.Client
```

Connecting only to public addresses: not to this machine, a private
network or a link-local address (where clouds keep instance metadata).
For a URL that comes from a user (a webhook), so that it cannot reach
what is inside. Checked on the address connected to, after its name is
resolved, and at each redirect.

### Client.keep_alive

```ayu fragment
fn http.Client.keep_alive(self: http.Client, on: Bool) -> http.Client
```

Whether the connection of a call is kept, idle, for the next call to the
same place (scheme, host and port) by a client with the same settings,
which then has no connecting and no TLS handshake to do. It is, if not
said. A connection is kept when its response was read to the end, for
90 seconds at most, or a second less than the server says it keeps it
(`Keep-Alive: timeout`). One the server closed meanwhile is found
closed before it is used; if it closes as the request is sent, a `GET`,
`HEAD`, `PUT`, `DELETE` or `OPTIONS` is sent again on a new connection,
once, and a `POST` or `PATCH` is the error it met (`Io`): it may have
been acted on.

### Client.secret_header

```ayu fragment
fn http.Client.secret_header(self: http.Client, name: String, value: Secret[String]) -> http.Client
```

A header every request has, whose value is a secret: left out of
recordings, never in an error, and not sent on to another host by a
redirect. To an `http://` URL it crosses the network in the clear, as
all of the call does; to an `https://` one, inside TLS. A header HTTP
gives one value (`Authorization`, say) is given once: set twice, here or
in the request, the call is `Invalid`.

### Client.bearer

```ayu fragment
fn http.Client.bearer(self: http.Client, token: Secret[String]) -> http.Client
```

`Authorization: Bearer <token>` on every request.

### Client.basic_auth

```ayu fragment
fn http.Client.basic_auth(self: http.Client, user: String, password: Secret[String]) -> http.Client requires user.find(":").is_none()
```

Requires `user.find(":").is_none()`.

`Authorization: Basic ...` (RFC 7617) on every request. A user's name
cannot hold a colon.

### Client.trust

```ayu fragment
fn http.Client.trust(self: http.Client, pem: String) -> http.Client
```

For `https://` only: trusts the certificate authorities in `pem` (one
or more PEM certificates, `-----BEGIN CERTIFICATE-----`) instead of the
public ones the runner carries, for a private service or a test's
server. Given again, it trusts those too. A `pem` that does not read as
certificates makes each `https://` call `Invalid`; an `http://` call
has no TLS, and this changes nothing of it. Nothing turns verifying off.

### Client.client_cert

```ayu fragment
fn http.Client.client_cert(self: http.Client, cert: String, key: Secret[String]) -> http.Client
```

For `https://` only: the client's own certificate (PEM, the chain from
its own up), shown to a server that asks for one (mutual TLS), and its
private key (PEM), a secret: never in a recording or an error. An
empty or unreadable certificate or key makes each `https://` call
`Invalid`; an `http://` call shows no certificate.

### Client.get

```ayu fragment
fn http.Client.get(self: http.Client, url: String) -> Result[http.Response, http.ClientError] with Net
```

Needs `Net`.

GET `url`: `self.send(http.request("GET", url))`.

### Client.send

```ayu fragment
fn http.Client.send(self: http.Client, req: http.Request) -> Result[http.Response, http.ClientError] with Net
```

Needs `Net`.

Sends a request made with `http.request(method, url)`, whose target is
a whole `http://` or `https://` URL, and its `with_header`, `with_body`, `with_bytes`
or `with_json`; the response, whatever its status.

**A body in gzip is read for the program**, as Go's client reads it: a
request that does not say `Accept-Encoding` itself (nor `Range`, and is
not a `HEAD`) is sent with `Accept-Encoding: gzip`, and a response in
gzip comes back read, its `Content-Encoding` and `Content-Length` gone.
`max_body` is of the body as it is read, so a few bytes of gzip that
stand for gigabytes are `TooLarge`. A request that says
`Accept-Encoding` (`identity`, to have none) gets the body as it came.

### Client.send_fold

```ayu fragment
fn http.Client.send_fold[S](self: http.Client, req: http.Request, init: S, f: fn(S, Bytes) -> Step[S] with e, *, limit: Int) -> Result[(http.Response, S), http.ClientError] with Net, e requires limit > 0
```

Needs `Net` and `e`.

Requires `limit > 0`.

Sends the request, and folds `f` over the response's body as it comes,
in pieces of up to 64 KiB, as `fold_chunks` folds over a file: the
response, without its body, and the last state.

Only a success (2xx) is folded, as `curl -f` fails on an error, so
an error page never reaches `f`: another status gives the response
with its body read whole, as `send` reads it (within `max_body`, and
`TooLarge` past it), and `init` untouched. With redirects followed
(`max_redirects`), only the last response is folded; the ones before
it are dropped unread.

`limit` is the most bytes of body folded, in place of `max_body`; a
larger body is `TooLarge`, before it is read when its length is said.
It is more than 0: there is no "no limit", so a program that takes
anything writes a large number. The client's timeout covers the whole
call, the fold included. It does not ask for gzip (`send` does): what
is folded is the body as it came, even one a server sent in gzip
unasked (its `Content-Encoding` says so).

### Client.get_fold

```ayu fragment
fn http.Client.get_fold[S](self: http.Client, url: String, init: S, f: fn(S, Bytes) -> Step[S] with e, *, limit: Int) -> Result[(http.Response, S), http.ClientError] with Net, e requires limit > 0
```

Needs `Net` and `e`.

Requires `limit > 0`.

GET `url`, folding over the body of a success: `self.send_fold(
http.request("GET", url), init, f, limit: limit)`.

### Client.send_unfold

```ayu fragment
fn http.Client.send_unfold[S](self: http.Client, req: http.Request, init: S, next: fn(S) -> Option[(Bytes, S)] with e) -> Result[http.Response, http.ClientError] with Net, e
```

Needs `Net` and `e`.

Sends the request with the body `next` gives, a chunk at a time until
`None` (chunked transfer encoding), in place of its own: an upload
that is never whole. A redirect is the response, whatever
`max_redirects` says: the body cannot be sent again.

### Client.get_range

```ayu fragment
fn http.Client.get_range(self: http.Client, url: String, *, from: Int, len: Int) -> Result[http.Response, http.ClientError] with Net requires from >= 0 && len > 0
```

Needs `Net`.

Requires `from >= 0 && len > 0`.

GET the `len` bytes of `url` from `from` (`Range: bytes=...`). A 206
must say in its `Content-Range` that it starts at `from` and ends no
later than the range asked (it may end early, at the resource's end),
or the call is `Protocol`; its body is those bytes. A server that does
not serve ranges answers 200 with the whole body: it is read up to the
range's end and no further, the range is cut out of it, and a range
that ends past `max_body` is `TooLarge`, before anything is read. Any
other status is the response as `send` gives it. `len` is at most
`max_body`. Two calls to a resource that changes between them may see
two versions of it (`If-Range` is not sent yet).
