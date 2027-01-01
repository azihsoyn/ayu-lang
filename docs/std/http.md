<!-- Made by `ayu docs` from src/std/http; edit the `///` comments there. -->

# std/http

**Not in a browser:** the functions that need `Fs`, `Net` and `Spawn`, which a page does not have.

std/http: an HTTP/1.1 server, and a client (SPEC §13.6). A server is
one function from a request to a response.

```ayu fragment
import "std/http"

fn app(req: http.Request) -> http.Response {
  let at = req.route(["GET /", "GET /square/:n", "POST /sum"])
  match at.pattern {
    "GET /" => http.text(200, "hello\n")
    "GET /square/:n" => square(at.param("n"))
    "POST /sum" => sum(req)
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

- **`http.serve(port, handle) -> Result[(), String] with Net, Spawn, e`** answers each
connection in its own task (§8.2) with `handle: fn(Request) -> Response with e`. It
needs `Net`, `Spawn` and what the function has, and no more: a server that reads files
says `with Fs` on its function and on `main`, and one that does not, does not have it.
The error is why it could not listen, or why it stopped. A signal (SIGTERM, ^C) closes
the listener: then it returns `Ok(())` once the requests in flight are answered (§8.2).
A request still running when the grace period is over is cancelled, and answered
`503 the server is stopping` if its handler has not given a response (a cancelled
handler is not a failure: `on_failure`, below, is not called).
- `serve` listens on localhost: only this machine reaches it.
- **A server set up another way is a `Server` and its methods**, each giving the server
with one thing changed, and `run` starting it:

```text
http.server().on("0.0.0.0", port: 8080).run(app)
```

| Method | Says |
| --- | --- |
| `http.server()` | a server on port 8080 of this machine alone: what is not said is the careful choice |
| `.on(host, port: port)` | the address and the port. `"0.0.0.0"` is every address the machine has: what a server in a container needs to be reached from outside |
| `.stop_after(n)` | to stop once `n` connections were taken: for a test |
| `.head_timeout(d)` | how long a request's head may take to come, from the connection's start. 10 seconds if not said |
| `.body_timeout(d)` | how long its body may take, from the head's end. 30 seconds if not said |
| `.write_timeout(d)` | how long the response may take to be taken. 30 seconds if not said |
| `.max_connections(n)` | how many connections it has at one time. 1000 if not said |
| `.idle_timeout(d)` | how long a connection may wait for its next request. 75 seconds if not said |
| `.keep_alive(false)` | that each connection is closed after its response |
| `.tls(chain, key)` | to serve `https://`: each connection is accepted inside TLS with `chain` (PEM certificates, the server's own first) and `key` (a `Secret[String]`, its PEM private key), as `listener.accept_tls` takes them (§6.1). The handshake is done in the connection's own task, so a slow or hostile client holds up no other, and one that fails ends that connection alone. A chain or key that does not read, or a key that does not fit, is `run`'s error before any request is served, and no error quotes the key. *(later)* Several certificates chosen by SNI, and certificates reloaded while it runs |
| `.run(handle)` | serve, as `http.serve` does. `http.serve(port, handle)` is `http.server().on("127.0.0.1", port: port).run(handle)` |
| `.run_with(handle, on_failure)` | serve, and say what a handler's failure is answered with (below) |

- **The limits are on unless the program says otherwise**, `http.serve`'s too: a
server without them is held by whoever sends slowly, one task for each such
connection, and by whoever opens many. Each is more than 0 (a contract), and there
is no way to write a server without them: a `0` would be read as "at once" by
some and "never" by others, and a setting that is missing would take the limit
away. One that should wait long says how long.
- **A connection that comes when the server has all it may have is answered 503**
(with `Retry-After: 1`) and closed, by the task that accepts: it gets no task of its
own, so the tasks, and the memory they hold, stay within what was said. A place is
free again once a connection is closed.
- Each time limit is a deadline for the whole of what it names (`conn.set_deadline`, §8.2), not for each read, so
sending a byte now and then does not extend it.

| | Go | Node.js | nginx | Cowboy (Erlang) | Ayu |
| --- | --- | --- | --- | --- | --- |
| The limits | head, read, write, idle | headers, request, keep-alive | header, body, send, keep-alive | request, idle | head, body, write, idle |
| If not said | none | 60 s, 300 s, 5 s | 60 s each, 75 s | 5 s, 60 s | 10 s, 30 s, 30 s, 75 s |

The names are split as Go's are; that they are on from the start is Node's, nginx's
and Cowboy's choice, since Go's servers without limits are a known trap.
- **A body too large to hold is read in pieces, by the routes that say so.**
`http.server().run_streaming(app, streams, stream)` serves as `run(app)` does,
but for the requests that match one of `streams` (patterns as `req.route` takes
them): those are given to `stream` with their head read and their body not, as
an `http.Incoming`. Every other request is read whole before `app`, within 1 MiB,
and `app` stays a pure function of a request.

```ayu
import "std/http"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

fn count(n: Int, piece: Bytes) -> Step[Int] = Continue(n + piece.len())

fn upload(req: http.Request, body: http.Incoming) -> http.Response with Net {
  if req.header("Authorization").is_none() {
    return body.refuse(http.text(401, "no\n"))
  }
  match body.fold(0, count, limit: 500000000, within: Duration.s(120)) {
    Ok(bytes) => http.text(200, "took ${bytes} bytes for ${req.route(["PUT /files/:name"]).param("name")}\n")
    Err(why) => why.response()
  }
}

pub fn main() with Net, Spawn {
  let _ = http.server().run_streaming(app, ["PUT /files/:name"], upload)
}
```

- **Which requests are read so is known from the head**, by method and path,
before any handler runs, as axum decides it by the handler's type; Go gives
every handler a stream, and the limit is what a handler forgot to set.
*(later)* The routes on the server itself (`.post_streaming(path, f)`), when a
struct can hold a handler, and `ayu endpoints` showing which routes stream.
- **`Incoming` is linear** (§4): a handler ends it exactly once, by
`body.fold(init, f, limit: n, within: d)` or by `body.refuse(response)`. A
handler that does neither (a body left on the connection), or reads it twice
(the second finds nothing), does not compile:

```ayu error is not used when the function ends
import "std/http"

fn upload(req: http.Request, body: http.Incoming) -> http.Response with Net = http.text(200, "ok\n")
```

Nor can it be read after the response in place of the next request: a task
the handler spawns is finished before the handler returns (§8), and a
channel cannot carry a linear value.
- **`fold`** gives `f` the state and each piece as it comes, as `fold_chunks` does
for a file (§6.1); a piece may end anywhere. `limit` is the most bytes the body
may be and `within` the time all of it may take, a deadline for the whole
body and not for each read; both are said at each fold and are more than 0,
and there is no "none". It gives `Err(BodyTooLarge)` (before anything is read,
when the length is said), `Err(BodyTooSlow)`, or `Err(BodyBroken(why))` for a
connection that ended first and for chunks that are not written as RFC 9112
writes them; `why.response()` is the 413, 408 or 400 that says so.
- **`Expect: 100-continue`**: one who asks before sending is told to send when
the handler calls `fold`, and not when it refuses, so a 401 costs none of the
body. Without it, a refused body is not read: the response is sent, what
still comes is read for a second and 256 KiB at most (so that the response
is not lost to a reset), and the connection is closed.
- **A body in chunks** (`Transfer-Encoding: chunked`) is read on these routes,
and only there. What readers take differently is refused: a length and a
coding together (400), a coding that is not `chunked` alone (501), and a
chunk's size that is not hex digits alone, so an extension, a space or a sign
(400). Trailers are read and not kept.
- **The connection goes on after the response only if the body was read to its
end**, and no further, as keep-alive allows (the table below): for a body with
its length, what came with the head and what was read after it make up the
length; for one in chunks, the fold reached the last chunk and the line that
ends what follows it, and nothing past it was read. The host counts the bytes a
connection reads from a mark: `conn_mark(conn)` begins the count, and
`conn_unmark(conn) -> Int` ends it and gives it, -1 when there is none (as the
fold of a body in chunks ends it at its end). Otherwise, after a refusal, a
`Stop`, an error or a body read past its end (the next request sent with it),
the connection is closed, after the response and a second of reading what
still comes, as for a refused body.
- It is `with Net`, since it reads a connection; `http.incoming_of(bytes)` is a
body made of bytes, for a handler's test, and `http.incoming_in(pieces)` one
that comes in those pieces.
- **A form with files** (`multipart/form-data`, RFC 7578, as a browser sends one) is
read whole as a type, or in pieces as it comes:

```ayu
import "std/http"
import "std/json"

struct Profile derives FromJson {
  name: String
  avatar: http.File          // .file_name, .content_type, .bytes
  photos: Array[http.File]
}

fn whole(req: http.Request) -> Result[Profile, json.Error] = req.multipart()

fn count(n: Int, p: http.Part) -> Step[Int] = match p {
  http.FileBytes(b) => Continue(n + b.len())
  _ => Continue(n)
}

fn in_pieces(req: http.Request, body: http.Incoming) -> Result[Int, http.BodyError] with Net =
  body.fold_multipart(req, 0, count, limit: 100000000, within: Duration.s(60), parts: 10)
```

- `req.multipart()` reads a body within its 1 MiB as `query_as` reads a query: a
name sent twice is a list, a file is an `http.File` (or a list of one), and a
file field left empty (a browser sends one with no name and no bytes) is missing
(`None`, or a list of none).
- `body.fold_multipart(req, init, f, limit:, within:, parts:)` gives the parts as
they come: `Field(name, text)` whole, and a file as `FileStart`, its bytes in
`FileBytes` pieces (wherever the connection's pieces end), and `FileEnd`. It
is `fold`, with the most parts the form may have: **none of the limits has a
"none"**, since a form without them is how Go's reader was run out of memory
(CVE-2023-24536). A field's text is at most 64 KiB, and a part's headers 8 KiB.
- **A file's name is one to show.** Its directories are dropped (`../../etc/passwd`
is `passwd`, `C:\\a\\b.jpg` is `b.jpg`), and so are control characters; `.`
and `..` are `""`. A file is stored under a name the program makes (a UUID),
not this one. `content_type` is what the sender says, and not checked.
- **A form is read one way.** A quoted value is as a browser writes it (`"` as
`%22`, and `\` a character, where Go's reader takes it as an escape); a
parameter given twice, `filename*` (which a form does not have, and some readers
prefer to `filename`), a CR or an LF alone in a part's headers, a field that is
not UTF-8 text, and a body that ends before its last boundary are errors (400),
which say why and not what was written. The boundary and the headers are read a
byte at a time, in time linear in them (Python's reader took minutes over a
crafted header, CVE-2024-24762, and over many line ends, CVE-2024-53981).
- `examples/upload.ayu` tests each of the above. On 3,000 forms, cut and changed at
random, in pieces of 1 to 7 bytes, it reads what Go's `mime/multipart` reads,
the names of files as the rule above makes them, and refuses what is above
where Go reads it.
- **A response too large to hold is sent in pieces, by the same routes.** A handler
of `run_streaming` takes the response to send from the body it was given:
`body.reply()` (the body is not read, as `refuse`), or
`body.fold_to_reply(init, f, limit: n, within: d)`, which reads the body as
`fold` does and gives `(Result[S, BodyError], Outgoing)`. An `http.Outgoing` is
linear too: it is ended once, by `out.stream(head, init, next, within: d)` or
by `out.send(response)` for a response sent whole (an error known before the
first piece).

```ayu
import "std/http"
import "std/csv"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

// A page of the export, or its end. (With `with Db`, a page is a query.)
fn page(i: Int) -> http.Piece[Int] =
  if i >= 1000 { http.End } else { http.More(csv.record(["${i}", "a customer"]).to_bytes(), i + 1) }

fn export(req: http.Request, body: http.Incoming) -> http.Response with Net {
  let out = body.reply()
  if req.header("Authorization").is_none() {
    return out.send(http.text(401, "no\n"))
  }
  out.stream(http.empty(200).with_header("Content-Type", "text/csv"), 0, page, within: Duration.s(300))
}

pub fn main() with Net, Spawn {
  let _ = http.server().run_streaming(app, ["GET /export"], export)
}
```

- **`stream`** sends the status and headers of `head`, then what `next` gives
from the state, piece after piece, as `write_chunks` writes a file (§6.1), with
chunked transfer encoding; a `Content-Length` the handler wrote is not sent.
`next` has the handler's capabilities (a page of an export is a query), which a
`Response` holding a function could not have: that is why the response is sent
by the handler and not returned by it. What `stream` gives is the response for
the handler to return, which says it was sent (`sent`): the server writes
nothing more.
- **A response that cannot be finished is cut, not ended.** `next` says
`http.More(bytes, state)`, `http.End`, or `http.Fail(why)`. Once the head is
sent the status cannot change, so after a `Fail` the connection is closed
without the chunk that ends a response, and whoever reads it knows it is not
whole; `why` is the handler's own, to write down, and is not sent. With only
"more" and "end", a query that fails on page 40 would end the response, and a
file of 39 pages would be taken for the export: Go's handler that returns in
the middle does that, and axum's stream of results is the shape taken here.
- **`within`** is the time all of the response may take, a millisecond or more, said at
each `stream`; one that takes longer is cut the same way, and so is one whose
reader went away, without the server waiting.
- **To an HTTP/1.0 request the pieces are sent without chunks**, and the response
ends where the connection does: HTTP/1.0 has no chunked coding, and RFC 9112
(6.3) gives a body without a length this end, as Go's, Node's and nginx's
servers do. There a response that is cut cannot be told from a whole one, which
is HTTP/1.0's own limit; so a proxy before the server is told to speak HTTP/1.1
to it (nginx's `proxy_http_version 1.1`).
- A HEAD is answered with the head alone, and a status without a body (204, 304)
with no pieces. `http.incoming_of(bytes).reply().stream(...)` gives the pieces
as one response's body, for a test.
- *(later)* A handler that fails after the first piece: the server then writes
its 500 after what was sent, which a reader of chunks refuses as it does a cut
response; it will write nothing once it can tell that the head was sent.
- **A connection carries its requests one after another** (keep-alive), so that one
who asks often does not connect each time. It is closed after a response:

| When | |
| --- | --- |
| the request said `Connection: close`, or is HTTP/1.0 | the response says `Connection: close` |
| the request was refused (400, 408, 411, 413, 431) | what follows it cannot be told from its body |
| the response was sent `as_is()` with a body its status has not | what follows it could be read as the next response |
| the next request does not begin within the idle time | nothing is sent: the one who asks sees the close |
| the server is stopping (SIGTERM, `stop_after`) | a waiting connection sees it within a second |

- Requests sent before their responses came (pipelined) are answered in order.
- The idle time is longer than the 60 seconds a load balancer commonly keeps a
connection for (nginx's 75), so that it is the balancer that closes first: a
server that closes first loses the request that was on its way.
- A connection has its place among the server's connections until it is closed.
- `Server` is opaque (§13.1): a program sets one up through its methods, whose
contracts say what a setting may be, and cannot build one by hand.
- A new setting is a new method, so a program that does not use it does not change:
there is one way to write a server, not a function for each combination.
- The handler is given to `run`, not to `server`: a struct cannot yet hold a function
with a capability variable (§5), and `run` is where its capabilities are needed.
- **A handler that fails is a 500, and the server goes on.** The handler runs in a task
whose failure (a contract, an `assert`, a hole) is taken as a value (`try_join`, §8.2).
- `.run_with(handle, on_failure)` says what to do then: `on_failure` is
given the request and the failure as the host would print it (`precondition failed
at 36:3: 'percent' requires whole > 0; ...`), to write it down and to choose the
response. The text names the program's lines, so `serve` alone answers `internal
server error` and no more.
- If `on_failure` fails too, the answer is the plain 500.
- A division by zero, an overflow, and a trap of the machine in the request's task (a
stack too deep), are failures like these (§8.4). Memory that ran out still ends the program.
- **Everything else is pure**, so a server is tested without a network:
`assert_eq(app(http.request("GET", "/square/12")).text(), Some("144\n"))`
(`examples/server.ayu`).
- **A `Request`** has `method`, `path` (as sent, without the query), `query`, `headers`
(in the order sent) and `body`.
- The `body` is `Bytes`, as it came: it need not be text. `req.text()` is it as a
`String`, `None` unless it is UTF-8.
- `req.header(name)` is the first header of that name, whatever its letters' case.
- `req.query_value(name)` is the first value of that name in the query, decoded.
- `req.query_as() -> Result[T, json.Error]` reads the whole query as the type it is
used as, each name as a field: `?done=true&limit=10` as
`Search { done: Some(true), limit: 10 }`.
- Each value is read as what its field takes, as `json.from_texts` reads names
and texts (`std/json`): a number where the field is one, text where it is text.
- A name written more than once is a list (`?tag=a&tag=b`), and so is one written
once whose field is a list.
- A query of more than 64 names is an error: it is refused, not read.
- `req.json() -> Result[T, json.Error]` reads the body as the type it is used as (§13.6,
`std/json`).
- `http.request(method, target)`, `req.with_body(text)`, `req.with_bytes(bytes)` and
`req.with_header(name, value)` make one, for a test.
- **Routing.** `req.route(patterns)` is the first pattern the request matches. A pattern
is a method and a path, and a part of the path that starts with `:` stands for any one
part: `"GET /todos/:id"`.
- The `Route` has the `pattern` that matched, `""` if none did, so a `match` on it
lists the same strings; `at.param("id")` is what `:id` stood for, decoded.
- `at.unmatched()` is the response when none did: 404, or 405 with an `Allow` header
if the path is a pattern's under another method.
- A path is matched as it was sent: `%2F` in it is not a `/`, and is one in the
`param` it is part of.
- **Routes.** `http.routes()` is a server's handlers by method and path, built once,
with middleware for all of them or for those under a path. `app.handler()` is what
answers a request, for `serve`, `run` or a test.

```ayu
import "std/http"

fn health(_req: http.Request) -> http.Response = http.text(200, "ok\n")

fn user(req: http.Request) -> http.Response = http.text(200, "user ${req.param("id")}\n")

fn guarded[e](req: http.Request, next: fn(http.Request) -> http.Response with e) -> http.Response with e =
  match req.header("Authorization") {
    Some(_) => next(req)
    None => http.text(401, "sign in\n")
  }

pub fn main() with Net, Spawn, Stdio {
  let app = http.routes()
    .get("/health", health)
    .under("/api", http.routes().use(guarded).get("/users/:id", user))
  match app.handler() {
    Ok(handle) => {
      let _ = http.serve(8080, handle)
    }
    Err(why) => print(why)
  }
}
```

| A `Routes` | |
| --- | --- |
| `.get(path, handle)`, `.post`, `.put`, `.patch`, `.delete`, `.on(method, path, handle)` | a route. A handler is a `fn(Request) -> Response`, as everywhere |
| `.handle(endpoint, f)` | a route for an `Endpoint[Req, Res]` (below): what is sent is read as `Req`, and what `f` gives is written as JSON (`Bytes` as they are, §10.6) |
| `.use(middleware)` | a middleware around every route of these |
| `.under(prefix, routes)` | the routes of another `Routes` under a path, inside its middlewares |
| `.cors(policy)` | the pages of a policy's origins may read these and send to them ("CORS" below) |
| `.page_policy(policy)` | what a browser lets these pages do ("A page's policy" below) |
| `.files(files)` | each file of a directory that `http.files(dir)` read, at its path ("A directory's files" below) |
| `.from_any_site()` | the pages of any site may send to these, with the user's cookies |
| `.handler()` | what answers a request, a `Result`: an `Err` if two routes are one |

- **A page of another site may not send to a route** (cross-site request forgery,
CSRF): its request is answered 403 before the handler runs, unless the route is a
`GET`, a `HEAD` or an `OPTIONS`. A browser sends the user's cookies with a form that
any page posts, so without this another site's page acts as the user. There is no
token to write in a form.
- What is read is `Sec-Fetch-Site`, which a browser sends and a page cannot set:
`same-origin`, and `none` for what the user did, go on. Without it (an old
browser, or a server on plain http that is not localhost) the host of `Origin` is
compared with `Host`. With neither, the sender is no browser: a webhook, `curl`,
another server.
- Another subdomain is another site here. Its pages are let in by `.cors(policy)`,
and those of a site not known beforehand by `.from_any_site()`, as for what a SAML
identity provider posts.
- **A `GET` is not guarded**, since a link is one: it must change nothing.
- Only `http.routes()` does this, not a handler given to `serve` by itself.

- **A part of a path written `:name`** stands for any one part that is not empty.
`req.param("name")` is what it stood for, decoded.
- **A request is matched by walking its own parts** through a tree of the routes'
paths, so the work does not grow with the number of routes (a test of
`tests/data/scales/std.ayu` holds this). On the 203 routes of the GitHub API that
Go's routers are compared on, a request takes about 0.33 µs, handler included, where
`req.route` on the same patterns takes 18 µs.
- **The order routes are written in changes nothing.** A part that is written out is
tried before a `:name`. Of `/users/new` and `/users/:id`, a request for `/users/new`
is the first's wherever it stands, and `/users/new/x` is still `/users/:id/x`'s.
Express and Hono take the first route written, so one can hide those after it.
- **Two routes that are one are an error** from `handler()`, which names both: the
same method and path twice, or paths that differ only in their names (`/users/:id`
and `/users/:name`). `/users/:id` and `/users/:name/posts` are two routes, the names
being each route's own. Gin panics on these when the server starts.
- **A middleware is around every route of its `Routes`**, those written before it
too, the first `use` outermost. Express's and Hono's are around the routes written
after them.
- **What has no route is answered inside the middlewares its path is under**: the 404
and the 405 go through them too. A guard around routes alone is passed by asking for
what is not there, which also tells which paths exist; and a header for every
response would be missing from the 404.
- **A path is matched as it was sent**, part by part: `/api//users`, `/API/users`,
`/api/users/` and `/%61pi/users` are not `/api/users`. A middleware and a route
cannot read one path two ways.
- **A path whose method has no route is 405** with `Allow`. A `HEAD` is answered by
the `GET`'s handler, the server leaving the body out.
- **The capabilities of a `Routes` are its handlers'**: `http.Routes[Net, Db]` needs
what all of them need together, inferred with nothing written (§5), and a handler
that needs less goes in.
- A path is from `/`, has no query, and names each `:`. A prefix does not end in `/`.
Another is a broken `requires`.
- *(later)* A part that stands for the rest of a path (`/files/*path`). A middleware
that gives its routes a value, as an argument (who is signed in).
- `examples/routes.ayu` tests each of the above.
- **Middleware.** A middleware is a function of the request and of what answers it
next. It answers by itself, or calls `next` and gives its response, as it is or
changed. `http.wrap(handle, around)` is `handle` with each of `around` around it.

```ayu
import "std/http"

fn logged(req: http.Request, next: fn(http.Request) -> http.Response with Stdio) -> http.Response with Stdio {
  print("> ${req.method} ${req.path}")
  let res = next(req)
  print("< ${res.status}")
  res
}

// It needs nothing itself: it goes around a handler with any capabilities.
fn no_sniff[e](req: http.Request, next: fn(http.Request) -> http.Response with e) -> http.Response with e =
  next(req).with_header("X-Content-Type-Options", "nosniff")

fn routes(req: http.Request) -> http.Response = http.text(200, "ok\n")

pub fn main() with Net, Spawn, Stdio {
  let _ = http.serve(8080, http.wrap(routes, [logged, no_sniff]))
}
```

- **A middleware gives a response or does not compile.** Express's waits for a
`next()` that a branch forgot, and the request hangs.
- **The first of the list is the outermost**: it sees the request first and the
response last. axum's layers run in the reverse of the order they are written.
- **What a middleware finds out is an argument** of the function it calls, as in
`fn signed_in[e](req: Request, next: fn(Request, User) -> Response with e) -> Response with e`.
A handler that is not called by it has no `User` to read. Go's `ctx.Value(key)`
and Hono's `c.get(key)` are there or not only when the program runs.
- **`http.under(prefix, middleware)`** is the middleware for the requests under
`prefix` alone.
- It reads the path as the routes do, part by part as it was sent. `/api` is over
`/api` and `/api/users`. It is not over `/apiv2`, `/API`, `/%61pi` or `//api`,
which no route of `/api` answers either.
- A guard that compares the start of the text, or that decodes the path where the
router does not, is passed by a path written another way.
- A prefix is a path from `/` that does not end in one, or `/` itself (every
request). Another is a broken `requires`.
- **A handler that fails is answered outside its middlewares**, so that answer lacks
what they add (a CORS header, without which a browser hides the 500 behind a
failure of its own). `http.wrap_failure(on_failure, around)` wraps it the same way:
`server.run_with(http.wrap(app, around), http.wrap_failure(on_failure, around))`.
- A middleware that calls `next` twice runs the handler twice. Nothing checks this.
- *(later)* A middleware around a body read in pieces (`run_streaming`'s `stream`).
- `examples/middleware.ayu` tests each of the above.
- **CORS**: which other sites' pages may read this server's responses (the Fetch
standard). `http.cors(origins)` is a policy, and `policy.apply(req, next)` is a
middleware's body.

```ayu
import "std/http"

fn routes(req: http.Request) -> http.Response = http.text(200, "[]\n")

pub fn main() with Net, Spawn, Stdio {
  match http.cors(["https://app.example.com", "https://*.example.app", "http://localhost:5173"]) {
    Ok(policy) => {
      let cors = fn(req: http.Request, next: fn(http.Request) -> http.Response) -> http.Response { policy.apply(req, next) }
      let _ = http.serve(8080, http.wrap(routes, [cors]))
    }
    Err(why) => print(why)
  }
}
```

- **CORS opens, and guards nothing.** Without it a browser already keeps other
sites' pages from reading. A request from an origin that is not allowed still
reaches the handler; only its answer goes unread. (`http.routes()` refuses it, if
it may change something.)
- **With `http.routes()` a policy is given by `.cors(policy)`**, which also lets the
pages of its origins send. With `policy.apply` in a `.use`, they read and may not.
- **An origin is written as a browser sends it**: a scheme, a host in lower case, and
a port if it is not the scheme's own, with no path. What is not one is an `Err`
from `http.cors` that says which.
- `null` is not an origin: a sandboxed frame of any site is `null`.
- `https://*.example.com` is every host one label under `example.com`, and not
`example.com` itself. The `*` stands only first, over two labels or more.
- **An origin is compared whole.** Matching by the end or the start of the text lets
`evilexample.com` and `example.com.evil.example` pass for `example.com`.
- **Every origin, and credentials, are not said together.** `http.cors_any()` answers
`*`, and `.credentials()` on it is a broken `requires`. Express's `cors` with
`origin: true, credentials: true` answers every site with the user's cookies.

| A `Cors` says | Unless said |
| --- | --- |
| `.methods([...])` | `GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE` |
| `.headers([...])`, the request headers a page may set | `Content-Type`, `Authorization` |
| `.expose([...])`, the response headers a script may read | none more |
| `.credentials()`, that requests come with the user's cookies | without them |
| `.max_age(d)`, how long a browser keeps a preflight's answer, a day at most | ten minutes |

- **A preflight is answered by the policy**, not by the routes, which would answer
an `OPTIONS` they do not have with 404 or 405: a 204 with what is allowed, or a 403
for an origin that is not.
- **`Vary: Origin` is on every response** of a policy that names origins, beside a
`Vary` the handler set, so a cache does not give one origin's answer to another.
- A request with two `Origin` headers has none. `policy.allows(origin)` says whether
an origin may read.
- *(later)* `policy.middleware()`, when a capability is taken from the type expected
(see "Middleware"); origins on an IPv6 address; Private Network Access.
- `examples/cors.ayu` tests each of the above, and `examples/cross_site.ayu` who may
send.
- **A page's policy** is the headers that keep a script which got into a page from
running, or from sending what it read to another site. They are sent only where a
policy is given:

```ayu
import "std/http"

fn app(page: String) -> http.Routes =
  http.routes()
    .page_policy(http.page_policy().connect(["https://api.example.com"]).images(["https://img.example.com", "data:"]))
    .get("/", fn(_req: http.Request) -> http.Response { http.html(200, page) })
```

| A `PagePolicy` says | Unless said |
| --- | --- |
| `.connect([...])`, `.images([...])`, `.styles([...])`, `.fonts([...])`, `.scripts([...])`, `.frames([...])` | from this server only |
| `.forms([...])`, where a form may be sent | to this server only |
| `.framed_by([...])`, whose pages may show these in a frame | this server's only |
| `.https_only(d)`, that a browser asks by https only | nothing |

- A page that `ayu build --target web` writes runs under it as it is. A script or a
style written in the HTML does not run, and no method lets it.
- A source is an origin, written as for CORS, so it cannot hold a directive of its own.
- A link to another site tells it this server's origin, not the page's path or query
(`Referrer-Policy: strict-origin-when-cross-origin`).
- A header the handler set stays. `policy.apply(res)` is for a server without
`http.routes()`. `examples/page_policy.ayu` tests these.
- **A `Response`** has `status`, `headers` and `body`, which is `Bytes` too.
- `http.text(status, body)`, `http.html(status, body)` and `http.json(status, x)` (any
`x` whose type has `Json`) set the `Content-Type`.
- `http.bytes(status, content_type, body)` sends bytes of any kind: `http.bytes(200,
"image/png", picture)`.
- `http.empty(status)` has no body; `res.with_header(name, value)` adds a header
and `res.header(name)` reads one, as on a request; `res.text()` is the body as a
`String` if it is UTF-8, which a test compares.
- **Cookies** (RFC 6265). A response sets one with `res.with_cookie(c)`, and a request's
are read with `req.cookie(name)`.

```ayu
import "std/http"

fn signed_in(token: Secret[String]) -> http.Response =
  match http.secret_cookie("__Host-session", token) {
    Ok(c) => http.empty(204).with_cookie(c.max_age(Duration.h(24 * 14)))
    Err(why) => http.text(500, why)
  }

fn session(req: http.Request) -> Option[Secret[String]] = req.secret_cookie("__Host-session")
```

- **A cookie is careful unless it says otherwise**: `HttpOnly`, `Secure`,
`SameSite=Lax`, for the host that set it and every path, until the browser is
closed. Go's and Express's cookies are none of these unless each is asked for.

| A `Cookie` says | |
| --- | --- |
| `.max_age(d)` | how long the browser keeps it, a `Duration` of a second to 400 days (as long as browsers keep one). Express's `maxAge` is milliseconds where the header's `Max-Age` is seconds |
| `.same_site(http.Strict)` | from where it is sent: `Lax`, `Strict`, or `CrossSite` (`SameSite=None`), which needs `Secure` |
| `.path(p)`, `.domain(d)` | which requests carry it. With a domain, every host under it reads the cookie and can set one of its name |
| `.readable_by_scripts()` | that the page's scripts read it (no `HttpOnly`): never for what signs a user in |
| `.over_http()` | that it is sent over `http://` too (no `Secure`), for a developer's machine without TLS |
| `.expired()` | the cookie that takes this one back: the same name, path and domain, gone at once |

- **A name or a value a cookie cannot hold is an error** where the cookie is made:
`http.cookie(name, value)` and `http.secret_cookie(name, secret)` give a `Result`.
- A name is a token.
- A value has no space, quote, comma, semicolon, backslash or control character,
and nothing outside ASCII. A JWT, a UUID and hex are fine as they are, and other
text goes in as `base64.encode_url`.
- Go's `SetCookie` drops such a cookie without a word. A value written as it is
would add attributes (`; Domain=`) or headers.
- **A cookie a browser would refuse is not made.** Each of these is a broken `requires`
where the cookie is built, not a cookie that silently never comes back:
- a `__Host-` cookie with a domain or a path other than `/`;
- a `__Host-` or `__Secure-` cookie over `http://`;
- a `CrossSite` cookie without `Secure`;
- a `max_age` outside a second to 400 days.
- **A cookie is taken back by itself**: `res.with_cookie(c.expired())`. A browser keeps
a cookie when the one that clears it has another path or domain, which is how
Express's `clearCookie` clears nothing.
- **Reading.**
- `req.cookie(name)` is the value, an `Option[String]`.
- `req.secret_cookie(name)` is the value as a `Secret[String]`, for a session.
- `req.cookies(name)` is every value of that name.
- Names are compared as they are written. A value in quotes is read without them.
- **A name that comes twice is no cookie**: `req.cookie(name)` is `None`. A page of a
sibling host can set a cookie of the session's name for the whole domain ("cookie
tossing"), and the browser sends both. Servers differ on which they read (Go and
Express the first), so here neither is read. A `__Host-` name cannot be set that
way at all.
- A `Cookie` has no `Show`, and its value is held as a `Secret`.
- *(later)* Signed and encrypted cookies; a cookie jar for the client; `Partitioned`.
- `examples/cookies.ayu` tests each of the above.
- **What is refused**, before `handle` is called:

| The request | The answer |
| --- | --- |
| a head that is not UTF-8, a first line that is not `METHOD /path HTTP/1.1`, a header without a colon or with a name that is not a word (a space before the colon among them) | 400 |
| a head of more than 16 KiB | 431 |
| a `Content-Length` that is not digits, or more than one `Content-Length` | 400 |
| a control character in the head: a line break that is not CR LF, a NUL | 400 |
| HTTP/1.1 without a `Host`, or with more than one | 400 |
| a body of more than 1 MiB, on a route that does not read it in pieces | 413 |
| a head or a body that takes longer than the server's limit | 408 |
| a connection more than the server may have at one time | 503 |
| a `Transfer-Encoding` (a body in chunks), on a route that does not read it in pieces | 411 |

The rows that are about how a request is cut out of the connection's bytes are there
against **request smuggling**: where a proxy and the server behind it take one stream
for different requests (two lengths, a length and an encoding, a header that only one
of them sees), what one takes for a body the other answers as the next request, with
another user's. Each is refused and the connection closed, since what follows cannot
be trusted to be a request. `tests/e2e_net.rs` sends each over a connection.

- **What is sent.** `Content-Length` and `Connection` are the server's (`Connection:
close` on the last response of a connection). A header whose name is not a word or whose value has a
line break (or any other control character) is left out, so that what a program puts
in a value cannot become a second header. A response with a body says
`X-Content-Type-Options: nosniff`, unless it says something else of it: the body is
what its `Content-Type` says, and a browser does not read text a user wrote as a
page. `http.render(res)` is the bytes sent, and `http.parse(text)` reads a request written
as text.
- **A `HEAD` is answered with the head alone**: the response's head as it is,
`Content-Length` and all, and no body (RFC 9110). The handler is the program's:
a pattern `"HEAD /path"` routes it.
- **A request that is refused is read a little further before the close** (a second,
256 KiB): closing on bytes that were not read resets the connection, and the answer
that says why would be lost with it (RFC 9112).
- **A status that has no body is sent without one**: for 1xx, 204, 205 and 304 the
response's body and `Content-Length` are left out, whatever the program gave. What
reads such a response takes the bytes after its head for the next response, so a
body there could be read as one. (Go's `net/http` does the same.)
- **`res.as_is()`** is the way out, for a server that must answer as another one
did: the response is sent as it is given, body and all.
- **`ayu lint` reports both** (`http_no_body`, §12.3): a body given to a status
that is written out and has none (`http.text(204, "gone")`: use `http.empty(204)`),
and each `as_is()`, which stays only with an `@allow(http_no_body)` that says why.
- **`res.gzipped(req)`** is the response with its body as gzip (`std/gzip`), when the
request takes it, and as it is otherwise. It is asked for response by response.

```ayu run
import "std/gzip"
import "std/http"

fn report(req: http.Request) -> http.Response {
  var text = ""
  for i in 0..100 {
    text = text + "line ${i % 10} of the report\n"
  }
  http.text(200, text).gzipped(req)
}

pub fn main() with Stdio {
  let sent = report(http.request("GET", "/report").with_header("Accept-Encoding", "gzip, br"))
  print("${sent.header("Content-Encoding")} ${sent.header("Vary")} ${sent.body.len()} bytes")
  match gzip.decompress(sent.body, limit: 4096) {
    Ok(body) => print("read back: ${body.len()} bytes")
    Err(why) => print("${why}")
  }
  let plain = report(http.request("GET", "/report"))
  print("${plain.header("Content-Encoding")} ${plain.header("Vary")} ${plain.body.len()} bytes")
}
```

```output
Some("gzip") Some("Accept-Encoding") 96 bytes
read back: 2100 bytes
None Some("Accept-Encoding") 2100 bytes
```

- **Only where the request says it takes gzip**: its `Accept-Encoding` names `gzip`
(or `x-gzip`, or `*`) with a weight that is not 0, and does not give `gzip` the
weight 0 (RFC 9110 §12.5.3; a weight that is not one, `q=2`, is 0). Without the
header HTTP lets a server choose; none sends gzip then, and neither does this.
- **Only where it is worth it**: a body of 1 KiB or more, of a type that is text
(`text/*`, JSON, XML, JavaScript, SVG; not pictures, sound, video or archives, which
are compressed already, nor a type not known), with a status whose body is the
resource (not 1xx, 204, 206 or 304), not encoded already, and not `as_is()`.
- Where the answer depends on the request, it says so (`Vary: Accept-Encoding`,
added once), so a cache keeps both; and a strong `ETag` becomes weak, as the bytes
are not those it named (an ETag kept strong is how Apache's caches mixed the two up).
- **Nothing compresses every response of a server**, because of what compression
tells: how small a body becomes says what repeats in it, so a page with a token and
text from the request, compressed together, gives the token away to who can see its
size (BREACH). A response with a secret in it and something someone else chose is
not `gzipped`. A random padding (Django's) would make the same response other
bytes each time, which a replay (§12.8) could not compare; it is not done.
- **A response in pieces** is in gzip by `out.gzipped(req)` before `out.stream(head,
...)`: as `res.gzipped(req)`, by what the request takes and the head's status and
type, but whatever its size, which is not known when the head is sent. **Each
piece `next` gives is sent when it is given**, flushed (`w.flush()`): an event of a
stream (`text/event-stream`) or a page of an export is not held back for the pieces
after it, as a gzip writer that waits for a block would, and as a stream through
Go's `gzhttp` without a `Flush` is. A piece costs a few bytes more so, and a
program that wants fewer gives larger pieces. `out.send(res)` sends `res` as it
is.

```ayu
import "std/http"

fn app(req: http.Request) -> http.Response = http.text(200, "hello\n")

fn tick(i: Int) -> http.Piece[Int] =
  if i >= 3 { http.End } else { http.More("data: event ${i}\n\n".to_bytes(), i + 1) }

fn events(req: http.Request, body: http.Incoming) -> http.Response with Net =
  body.reply().gzipped(req).stream(http.empty(200).with_header("Content-Type", "text/event-stream"), 0, tick, within: Duration.s(60))

pub fn main() with Net, Spawn {
  let _ = http.server().run_streaming(app, ["GET /events"], events)
}
```

- *(later)*: compression said for a group of routes, with what else a router says of a group (a
middleware, how it is authenticated).
- **A directory's files**, such as what `ayu build --target web` wrote, are read by
`http.files(dir)` and served by `.files(files)` of a `Routes`:

```ayu
import "std/http"

fn hello(req: http.Request) -> http.Response = http.text(200, "hello\n")

fn serve() -> Result[(), String] with Net, Spawn, Fs {
  let built = http.files("public")?
  http.serve(8080, http.routes().get("/hello", hello).files(built).handler()?)
}

pub fn main() with Net, Spawn, Fs, Stdio {
  match serve() {
    Ok(_) => {}
    Err(why) => print(why)
  }
}
```

- **They are read once, when the server starts**, and kept in memory, 256 MiB at most
together. So no path of a request reaches the file system (no `../`), and the handlers
need no `Fs`. A file changed later is served once the server starts again. Large
files, such as video, are for a server or a storage made for them: a range of a file
is not answered.
- **A compressed form is sent as it is, where there is one**: `page.wasm.br` and
`page.wasm.gz` beside `page.wasm`, which `ayu build --target web` writes. A request
that takes brotli gets it, else gzip, else the file; the type is the file's, and
`Vary: Accept-Encoding` keeps the forms apart in a cache. The server compresses
nothing itself. Both are left unused unless the `.gz` is there and is of the file as it
is now, by its CRC-32 and length.
- **A browser asks each time whether a file changed** (`Cache-Control: no-cache`, with an
`ETag` of the file's bytes), and a 304 says it did not, without the file. A new build
is seen at once.
- `index.html` is not served at `/`: `files.text("index.html")` is what `.pages` and
`browser.pages` take, or a route of yours.
- Names that begin with a dot are left out (`.env`, `.git`), but for `.well-known`. A
file and a route at one path are two routes that are one, an error from `handler()`.
- Go's `http.FileServer` reads a file for each request and compresses nothing; Rust's
`tower-http` sends compressed files that are there, where it is told to
(`precompressed_br`).
- *(later)*: names with a hash in them, which a browser keeps without asking.
- **An `Endpoint[Req, Res]`** is a method and a path, with the type of what is sent and
of what comes back (§10.6). It is a value in a package that the server and what calls
it share (`examples/api`):

```ayu fragment
pub struct Filter derives Json { done: Option[Bool] }
pub struct TodoAt derives Json { id: Int }

pub fn list_todos() -> http.Endpoint[http.Query[Filter], List[Todo]] = http.get("/todos")
pub fn one_todo() -> http.Endpoint[http.Path[TodoAt], Todo] = http.get("/todos/:id")
pub fn add_todo() -> http.Endpoint[http.Body[NewTodo], Todo] = http.post("/todos")
pub fn rename_todo() -> http.Endpoint[(http.Path[TodoAt], http.Body[NewTodo]), Todo] =
  http.put("/todos/:id")
```

- **`Req` says where what is sent is read from**, and the handler is given it. Its
parameter is a pattern that takes what was read out (§5):

```ayu fragment
fn one(http.Path(at): http.Path[TodoAt]) -> Result[Todo, http.Error] = find(at.id)

fn rename((http.Path(at), http.Body(new)): (http.Path[TodoAt], http.Body[NewTodo])) -> ...
```

| `Req` | Is read from |
| --- | --- |
| `()` | nothing |
| `http.Path[T]` | the path's `:name` parts, each the field of that name of `T`: `/todos/:todo/comments/:id` is a `T` with `todo` and `id`. A part is read as what its field takes, as a query's value is |
| `http.Query[T]` | the query, as `req.query_as()` reads it |
| `http.Body[T]` | the body, as JSON. No body at all is read as `null`, which an `Option` reads. A body is JSON only if its `Content-Type` says so (`application/json`, or one that ends `+json`): otherwise 415. A page of another site can make a browser send a body as text, as a form or with no type, with the user's cookies and without asking first; it cannot send one that says it is JSON, so an endpoint is not reached that way (CSRF by a "simple request") |
| a tuple of two or three of them | each of them |

- Each is an enum with one constructor of its name, `http.Path(x)`, so that a
parameter and a `let` can take the `T` out. `T` has `FromJson`: it is what says how a struct is
read by its fields' names, in a path and a query as in JSON.
- They are the impls of a trait, `http.Sent` (`fn read(req: Request, at: Route) ->
Result[Self, http.Error]`). A type of the program may implement it too: one read
from a header, say.
- **A path's `:name` parts are the fields of its `http.Path[T]`**, or the program does
not compile: each `:name` is a field of `T`, each field of `T` that is not an `Option`
is a `:name`, and a path with `:name` parts has an `http.Path[T]`, or a type with its own
`http.Sent`. It is checked where a function says it gives the endpoint, for a `T` that
derives `Json` (or `FromJson`).

- `http.get`, `post`, `put`, `patch` and `delete` make one. The types come from what
the function says it gives.
- **`http.router(req)`** takes a request through the endpoints:
`.handle(endpoint, f)` answers it with `f: fn(Req) -> Result[Res, http.Error]` if it
is that endpoint's, and `.response()` is the answer. The handlers may differ in
their capabilities; the function that chains them has them all. An `http.Error`
has `Eq` and `Show`, so a test compares what a handler gives as it is:
`assert_eq(find(9), Err(http.error(404, "there is no todo 9")))`.
- What comes back is `Res` as JSON, with the status 200, or the one the endpoint
says: `http.post("/todos").status(201)`. It is one of a success that has a body
(200 to 299 but 204 and 205; a contract of `status`).
- **204, "no content"**, is `.no_content()`, which only an endpoint that gives `()`
has: `http.delete("/todos/:id").no_content()`. Nothing is sent back, and no
handler's answer can be dropped, because there is none. (An endpoint that gives
`()` without it answers 200 with `null`.)
- Every other answer is a problem as RFC 9457 writes one, `application/problem+json`:
`{"title": "Not Found", "status": 404, "detail": "there is no todo 9"}`. The
`title` is the status's own words and the `detail` is the message; `type` is left
out, which stands for "the status says it all".

| When | The answer |
| --- | --- |
| the request does not read as `Req` | 422, and its `detail` says where: `text: expected a String, found an Int` for a body, `in the path, id: expected an Int, found a String`, `in the query, done: expected a Bool, found "later"` |
| the handler gives `Err(http.error(status, message))` | that status, and the message as `detail` |
| no endpoint has the path | 404 |
| one has, under another method | 405, with `Allow` |

- **`ayu endpoints <program>` writes the endpoints out**, as JSON, for the tools of
other languages (§10.6, stage 1): `examples/api/endpoints.json` is what it prints for
`examples/api`.

```text
{
  "endpoints": [
    {
      "name": "add_todo", "package": "api",
      "method": "POST", "path": "/todos", "params": [],
      "request": {"path": null, "query": null, "body": {"kind": "ref", "name": "api.NewTodo", "args": []}},
      "status": 201,
      "response": {"kind": "ref", "name": "api.Todo", "args": []}
    }
  ],
  "types": {
    "api.NewTodo": {
      "kind": "object", "params": [], "strict": true,
      "fields": [
        {"name": "text", "type": {"kind": "string"}, "required": true, "omitted_when_none": false}
      ]
    }
  }
}
```

- **An endpoint** is a function without parameters that gives an `http.Endpoint[Req,
Res]`: any of the main package, and the public ones of the others. `params` are the
`:name` parts of its path.
- **`request`** is what is sent, by where it is read from: the type of its `path`,
of its `query` and of its `body`, each `null` if the endpoint does not take it. A
type of the program with its own `http.Sent` is listed under `other`.
- **`status`** is the status of an answer that is a `response`.
- **Its method and path are read from its body**, which is `http.get("/path")` (or
`post`, `put`, `patch`, `delete`) with the path written out, then `.status(201)`
or `.no_content()` if it has one, and no more. The
program is not run; an endpoint written another way is an error that names it.
- **A type is described as it is read (`FromJson`) and written (`ToJson`)**:

| `kind` | Stands for | With |
| --- | --- | --- |
| `int`, `float`, `bool`, `string` | the JSON of that type | |
| `bytes` | `Bytes`: in JSON a string of base64; as an endpoint's answer, sent as it is (§10.6) | |
| `null` | `()` | |
| `any` | `json.Value`: any JSON | |
| `list` | `Array[T]` or `List[T]`, an array | `items` |
| `option` | `Option[T]`: `null`, or the value | `of` |
| `map` | `Map[String, T]`, an object with any keys | `values` |
| `pii` | `PII[T]`: personal data, as `T` | `of` |
| `secret` | `Secret[T]`: as `T`, and only ever read | `of` |
| `ref` | a type of the program, by its name in `types` | `name`, and `args` for its type parameters |
| `param` | a type parameter of the type it is in | `name` |

- **`types`** has each struct and enum that is reached, once, under its package's
path and its name (`api.Todo`), with its type parameters in `params`:

| `kind` | Stands for | With |
| --- | --- | --- |
| `object` | a struct | `strict` (`@json(strict)`), and `fields`: each `name` as it is in the JSON (after `@json(name)` and `names`), its `type`, `required` (false for an `Option`, which may be missing), `omitted_when_none` (`omit_none`) |
| `strings` | an enum none of whose constructors holds a value | `values`, the names in the JSON |
| `tagged` | any other enum | `cases`: each `type`, the name in the JSON, and its `value` if it holds any: the type of the one it holds, a `tuple` with `items`, or an `object` with `fields` if they are named |
| `custom` | a type whose `ToJson` or `FromJson` is written by hand | nothing: its shape is the program's to say |

- The program must compile: the list is of what would be served.
- What reads the list is not part of the language. `x/openapi` is one such tool,
written in Ayu: it makes an OpenAPI document from it.
- **Not yet**:
- The list does not say which endpoints a server gives a handler, nor the statuses a
handler answers with when it gives an `Err`.
- Also: a body sent in chunks (`Transfer-Encoding`), a `HEAD` answered by the
handler of its `GET` outside `http.routes()`, and a limit on the requests of one
connection.

**The client.** `std/http` also calls other servers, over HTTP/1.1, inside TLS for an
`https://` URL ("TLS", below), with `Net` alone.

```ayu
import "std/http"
import "std/json"

pub struct Todo derives Json { id: Int, text: String }
pub struct NewTodo derives Json { text: String }

fn add(base: String, token: Secret[String], text: String) -> Result[Todo, String] with Net {
  let api = http.client().timeout(Duration.s(5)).bearer(token)
  let res = match api.send(http.request("POST", "${base}/todos").with_json(NewTodo { text: text })) {
    Ok(res) => res
    Err(e) => return Err("the todo service could not be called: ${e}")
  }
  if res.status != 201 {
    return Err("the todo service answered ${res.status}")
  }
  match res.json() {
    Ok(todo) => Ok(todo)
    Err(e) => Err("the todo service answered something else: ${e}")
  }
}
```

- **A call sends a `Request` and gives a `Response`**, the types a server is given and
answers, so there is one of each to learn. The request is made as a test makes one,
`http.request(method, url)` and its `with_header`, `with_body`, `with_bytes` and
`with_json`, with a whole URL as its target (the absolute form of RFC 9112); the
client sends its path and query, and a `Host`. The response has the `status`, the
`headers` in the order they came, and the `body` as `Bytes`; `res.text()`,
`res.json()` and `res.header(name)` (the first of that name, whatever its
case) read it.
- **`http.fetch(url) -> Result[Response, ClientError] with Net`** is a GET with the
careful settings: `http.client().get(url)`. `http.get` and `http.post` are not the
client's: they make endpoints (above).
- **A client set up another way is a `Client` and its methods**, each giving the client
with one thing changed, as a `Server` is set up. A program keeps one for each service
it calls.

| Method | Says |
| --- | --- |
| `http.client()` | a client with the settings below: what is not said is the careful choice |
| `.timeout(d)` | how long a whole call may take: resolving the name, connecting, sending, the response's head and body, and every redirect. 30 seconds if not said; at least a millisecond is a contract, so no call waits without a limit |
| `.max_body(bytes)` | the largest body read; a larger one is `TooLarge`. 10 MiB if not said; at most 1 GiB |
| `.max_redirects(n)` | how many redirects a call follows. 0 if not said, so that a redirect is the response; at most 20 |
| `.public_only()` | to connect only to public addresses (below) |
| `.keep_alive(false)` | that each connection is closed after its response. If not said, it is kept for the next call (below) |
| `.secret_header(name, value)` | a header every request has, its value a `Secret[String]` (below) |
| `.bearer(token)` | `.secret_header("Authorization", ...)` with `Bearer <token>` |
| `.basic_auth(user, password)` | the same with `Basic` and `user:password` in base64 (RFC 7617; `std/base64`); the password is a `Secret[String]`, and a user's name holds no colon |
| `.trust(pem)` | for `https://` only (an `http://` call has no TLS, and it changes nothing of it): to trust the certificate authorities in `pem` (PEM certificates) instead of the public ones the runner carries, for a private service or a test's server; given again, those too (below, "TLS") |
| `.client_cert(cert, key)` | for `https://` only: the client's certificate (PEM, its chain) and its private key (PEM, a `Secret[String]`), shown to a server that asks for one (mutual TLS); an empty or unreadable one makes each `https://` call `Invalid` |
| `.get(url)` | `.send(http.request("GET", url))` |
| `.send(req)` | sends the request; the response, whatever its status |
| `.send_fold(req, init, f, limit: n)`, `.get_fold(url, init, f, limit: n)` | the same, folding `f` over the response's body as it comes: the response without its body, and the last state (below, "Bodies in pieces") |
| `.send_unfold(req, init, next)` | sends the request with the body `next` gives, a chunk at a time (below) |
| `.get_range(url, from: a, len: n)` | GET the `n` bytes from `a` of the body, with `Range` (below) |

`Client` is opaque: a program sets one up through these methods, whose contracts say
what a setting may be. The settings that differ in type (`secret_header`'s name and
`Secret`) are passed by position; none takes two of one type.
- **A status is not an error.** A 404 or a 503 is a `Response`, and `Err` is a call that
got none. The status is the server's answer, which the program reads as it reads the
body: a 404 may be "there is none", a 409 a conflict to show the user, and the body of
a 422 says what was wrong, which an error made of the status alone would drop. A
`match` on `res.status` says which answers the program expects. Go's `net/http`,
Rust's reqwest, the browser's `fetch` and Python's requests do the same.
- **`ClientError`** says why there is no response. It has `Eq` and `Show`; its text
names the host at most, never the URL (whose query may hold a token), a header's value
or a body, since an error is printed and kept in logs.

| Variant | When |
| --- | --- |
| `Invalid(why)` | the request is not one the client sends (below): nothing was sent |
| `Unsupported(why)` | any call under `ayu test` (below) |
| `Dns(why)` | the host's name could not be resolved |
| `Connect(why)` | no connection could be made (refused, unreachable, not a public address under `public_only`, or a peer `[net]` does not list, §12.5): nothing was sent |
| `Tls(why)` | for `https://`, the server's certificate was refused (not trusted, expired, not valid yet, for another name) or the handshake failed (below, "TLS"): nothing was sent |
| `Timeout` | the client's timeout passed |
| `Cancelled` | the task was cancelled, or its deadline or the shutdown's grace period passed (§8.2) |
| `TooLarge(why)` | the response's head is over 64 KiB, or its body over `max_body` |
| `Protocol(why)` | the response is not HTTP/1.1 as RFC 9112 writes it, or its body not the gzip its `Content-Encoding` says (below) |
| `Redirect(why)` | one redirect more than `max_redirects`, a redirect with more than one `Location`, one that is not to an `http://` or `https://` URL, one from `https` to `http`, or one to a peer `[net]` does not list (§12.5) |
| `Io(why)` | the connection failed after the request began to be sent: the server may have acted on it, which a retry must consider |

- **What is refused, before anything is sent** (`Invalid`): one reading of a request,
never a repaired one.
- A URL that is not `http://host[:port][/path][?query]` or `https://...`: another
scheme, no host, a port that is not 1 to 65535, a user and a
password in it (`user:pass@host`: logs and recordings keep a URL, so credentials go in
`basic_auth` or `secret_header`), a fragment (`#...`, which is never sent), or a
character that RFC 3986 does not allow where it is (a space, a control character, a
line break, a character that is not ASCII, `|`, a `%` not followed by two hex
digits). It is not percent-encoded for the program: what it meant is not the
client's to guess. A host is a name (letters, digits, `-` and `.`, without an
empty label: `example.com.`, `.example.com` and `a..b` are refused), an IPv4
address as four decimal parts of 0 to 255 without a leading zero (a host whose
last label is all digits or starts with `0x` is one, or is refused: `2130706433`,
`0x7f.1`, `0177.0.0.1`, `127.1`), or an IPv6 one in brackets, without a zone; a
name that is not ASCII is written in its `xn--` form. The client reads a URL as
`std/url`'s `url.parse` does (above), held to one corpus with it, and then refuses
another scheme and a fragment. The host it reads is text: a program that refuses
addresses does it with `[net]` and `public_only()`, which compare the addresses
a call resolves to, not with the host's spelling (`url.parse`, "`host()` is the
text as written").
- A method or a header's name that is not a token (RFC 9110), and a header's value with
a line break or another control character, or a space at either end: CR LF in a value
would end the header there and start another, or another request (request
splitting).
- A header the client writes itself: `Host`, `Content-Length`, `Transfer-Encoding`,
`Connection`, `Keep-Alive`, `Proxy-Connection`, `TE`, `Trailer`, `Upgrade` and
`Expect`. A request says its body's length as the body has it, and only one way.
- A header that HTTP gives one value, twice: `Authorization`, `Proxy-Authorization`,
`Cookie` (RFC 6265), `Content-Type`, `Content-Location`, `User-Agent`,
`traceparent` (W3C Trace Context), `Date`, `From`, `Referer`, `Origin`,
`Max-Forwards`, `Range`, `If-Range`, `If-Modified-Since` and
`If-Unmodified-Since`, counted over the request's headers and the client's secret
headers together, whatever their letters' case. So `bearer(t).basic_auth(u, p)`, a
`secret_header("Authorization", ...)` given twice, and `bearer(t)` with a request
that has its own `Authorization` are each refused: servers and proxies differ on
which of two they read, the same two readings the response side refuses. Other
headers (`Accept`, say) may be given more than once, as lists.
- **What is sent**: the request line with the URL's path and query, `Host`,
`User-Agent: ayu` unless the request has one, the request's headers in order, the
client's secret headers, `traceparent` in a traced run (below), `Accept-Encoding: gzip`
when the client asks for gzip (below), `Content-Length` when there is a body (and for
a `POST`, `PUT` or `PATCH` without one), and `Connection: close` when the connection
is not kept (below).
- **A body in gzip is read for the program**, as Go's client reads it, so that a
program need not know RFC 9110's codings to call a server that compresses.
- `send` (and `get`, `fetch`, `send_unfold`) asks for gzip when the request does
not say `Accept-Encoding` itself, is not a `HEAD` and asks for no `Range` (whose
bytes are of the body as sent). A response that says `Content-Encoding: gzip` (or
`x-gzip`) comes back read (`std/gzip`), without its `Content-Encoding` and
`Content-Length`, which were of the gzip.
- `max_body` is of the body as it is read, not of the gzip: a few kilobytes that
stand for gigabytes (a "zip bomb") are `TooLarge`, and no more than `max_body` is
ever held. A body that is not the gzip it says it is (damaged, cut short, a wrong
checksum) is `Protocol`, never bytes that are not the body.
- A request that says `Accept-Encoding` gets the body as it came, for the program to
read: `identity` asks for none. `send_fold`, `get_fold` and `get_range` do not ask
for gzip: what they fold or cut is the body as sent, even one a server sent in
gzip unasked (its `Content-Encoding` says so).
- **What is read, strictly** (`Protocol`, unless it says `TooLarge`): what is not read
one way is refused, so that the client and a proxy before it cannot take one response
for two.

| The response | |
| --- | --- |
| a first line that is not `HTTP/1.1` or `HTTP/1.0`, a space, a status from 100 to 599, and a reason (or none) | refused |
| a line that does not end in CR LF; a control character in the head; a header without a colon, or whose name is not a token (a space before the colon among them); a header continued on the next line (obs-fold) | refused |
| a head of more than 64 KiB | `TooLarge` |
| a `Content-Length` that is not digits, or more than one | refused |
| both a `Content-Length` and a `Transfer-Encoding`, or a `Transfer-Encoding` other than one `chunked` | refused |
| a body in chunks | read, its trailers passed over |
| neither a length nor chunks | read to the end of the connection |
| a body larger than `max_body`, said or sent | `TooLarge`, when it is said, before it is read |
| an interim response (1xx) | passed over; `101` (switching protocols, not asked for) is refused |
| a response to `HEAD`, a 204 or a 304 | read without a body, whatever its length says |
| a header's value that is not UTF-8 | refused (a `String` is UTF-8) |

- **Limits.** Every call has a timeout, the client's or 30 seconds, and is bounded in
what it reads: 64 KiB of head, `max_body` of body (10 MiB), or a fold's `limit` in
its place.
- **Connections are kept.** A connection whose response was read to its end is kept,
idle, for the next call to the same place, which then has no connecting and no TLS
handshake to do. `.keep_alive(false)` closes each after its response
(`Connection: close`).
- **The place** is the scheme, host and port, together with what the client trusts,
the certificate it shows and `public_only`. A connection made with one identity is
never used by a client with another. Clients with the same settings share
connections, since a client is its settings.
- **How long.** 90 seconds at most (Go's and reqwest's), or a second less than the
server says it keeps it (`Keep-Alive: timeout=5`). Up to 100 are kept to one place,
and 1024 in all. Go keeps 2 a host by default, so tasks that call one service keep
opening connections.
- **What is not kept**:
- a connection either side closes (`Connection: close`, HTTP/1.0);
- one whose body ran to the connection's end;
- one whose response was not read to its end, such as a body past `max_body` or a
redirect that was followed;
- one used by `send_fold` or `send_unfold`.
- **A connection the server closed meanwhile** (Node's `ECONNRESET`, Go's "server
closed idle connection") is looked at before it is used, and is not used if it is
closed or has bytes on it. Bytes after a response are never read as the next
response.
- **A request sent again.** If the server closes a kept connection as the request
arrives, with no byte of a response, a `GET`, `HEAD`, `PUT`, `DELETE` or `OPTIONS`
is sent again once, on a new connection. These are the methods that may be sent
twice (RFC 9110, section 9.2.2). A `POST` or `PATCH` may have been acted on, so it is not
sent again, and the call is `Io`.
- `get_range` keeps its connection too, so a file read in ranges goes on one.
- *(later)* Keeping the connection of a redirect that was followed (its body is not
read today), and of bodies read in pieces.
- **Deadlines and cancellation** (§8.2). A call in a task stops when its task is
cancelled, when the task's deadline (a school's) passes, or at the shutdown's grace
period, within 10 ms, with `Cancelled`; the client's own timeout gives `Timeout`. The
host's waits are the network's: resolving the name and connecting run beside the task
so that neither can hold it past its deadline, and each read and write waits in
slices, as `conn.read` does. *(later)* Sending the callee what is left of the
deadline (`x-envoy-expected-rq-timeout-ms`, §16 "Cloud native, 2").
- **Redirects** are followed only when `max_redirects(n)` says so, since a redirect is a
call to another place, which a program that follows none does not make.
- 301, 302, 303, 307 and 308, with one `Location`: an `http://` or `https://` URL,
or a reference resolved against the URL (RFC 3986). A redirect without one is the
response.
- A 303, and a 301 or 302 after a `POST`, are followed with a `GET` without the body
(and its `Content-Type`), as browsers do; a 307 or 308 sends the request again as it
was.
- To another origin (scheme, host or port), the request goes without `Authorization`,
`Proxy-Authorization`, `Cookie` and the client's secret headers: what proves who
the program is goes only where it was meant to.
- Never from `https` to `http` (`Redirect`): what was sent inside TLS is not sent
again in the clear. From `http` to `https` is followed.
- With `[net]` (§12.5), only to a peer its `connect` lists (`Redirect`), checked
before the next request is sent.
- **Secrets in headers.** A token goes in with `secret_header`, `bearer` or `basic_auth`,
which take a `Secret[String]` (§4), so it is not shown, logged or written as JSON on
its way. The values of those headers, and of `Authorization`, `Proxy-Authorization` and
`Cookie` however they were set, are left out of recordings (`***`), never in an error
or a span, and not sent on to another host by a redirect. A header set with
`with_header(name, token.expose())` works too, and `.expose()` is the place a review
looks for. What the server answers is recorded as it came (below). To an
`https://` URL a secret header travels inside TLS, to the server whose certificate
was verified. To an `http://` URL it travels in the clear: anyone on the network's
path can read the token, and `public_only()` with `bearer` over the internet is no
exception. The client does not refuse to send one over `http://`; it is said here so
that a token worth protecting is sent over `https://`, or only where the path is
trusted.
- **Calling what a user names (SSRF).** By default the client connects wherever the URL
says, this machine and private networks included: a service calls its neighbours,
its sidecar and its database's admin port by such addresses. A URL that comes from a
user (a webhook, an import from a link) could name those as well, so `.public_only()`
refuses any address that is not public: loopback (127.0.0.0/8, ::1), private
(10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, fc00::/7), link-local (169.254.0.0/16,
where clouds keep instance metadata, and fe80::/10), shared (100.64.0.0/10), this
network (0.0.0.0/8, ::), multicast, broadcast, reserved (240.0.0.0/4), the
documentation and benchmarking ranges, these written as IPv4-mapped IPv6 addresses,
and all of 6to4 (2002::/16), NAT64 (64:ff9b::/96, and 64:ff9b:1::/48 for local use,
RFC 8215) and Teredo (2001::/32), which carry an IPv4 address inside. It is checked on each address the name resolves to, before connecting, and
again at every redirect, so a name that resolves to an inner address (DNS rebinding)
is refused too. Not checked: the port, the path, and which public host it is; the
hosts a program calls are listed in `[net]` (§12.5).
- **Record and replay** (§12.8). A call is one recorded call, `http.send` (a body in
pieces is recorded piece by piece, below), asked the
method, the URL, the headers (sensitive values as `***`), the settings, and the body
as what it wrote; its answer is the whole response, or the error. A replay connects
to nothing and gives the recorded answer, and a call that asks something else is a
replay that diverged. The URL is recorded as it was asked, so a token belongs in a
header, not in a query. TLS is below the recorded call, so a replay makes no
handshake either; the settings name the authorities of `trust` and the certificate
of `client_cert` by a hash of their PEM (`trust=3f2a...`), and never the key. The response's headers and body are recorded as they came,
as a database's rows are: a response that holds a secret is in the recording (§12.8,
Secrets).
- **Tracing** (§12.7). In a traced run the call is a span of kind `CLIENT`, named by
its method, with OpenTelemetry's attributes for an HTTP client: `http.request.method`,
`server.address`, `server.port`, `url.scheme` (`http` or `https`), `http.response.status_code`, and
`error.type` (the `ClientError`'s kind, or the status from 400) with an error status.
`url.full` is left out, as an error leaves the URL out. The request carries
`traceparent` (W3C Trace Context) naming that span, unless the request has one, so
the server's spans join the trace. Without a trace (a run on greent, §8.4, or one
whose trace is off or not sampled) nothing is added. *(later)* `tracestate` and
`baggage`, and the server reading `traceparent` (§12.7).
- **Under `ayu test`** a call is `Unsupported`, at once: a test's time is virtual and
its schedule the seed's (§8.5), and a call to the network would make its result
depend on what answered. Code that calls a service is tested around the call (the
handler of a server is a function, above), with the program's own function that makes
the call replaced by `mock` (§12.2), or recorded with `ayu run --record` and replayed.
- **The capability is `Net`**, as for listening: a call to another service is what
`Net` is for (§6.1), and one more capability would split the same thing in two.
What a program does with `Net` is still known before it runs: the module imports
`ayu:net.http_send` only when it calls out, and `listen` only when it listens, and
`ayu caps` lists both, and says which way each function's connections go. To whom
they go is `[net]` in `ayu.toml` (§12.5).
- **On greent** (§8.4) a call waits on greent's blocking pool, as `accept`, `read`,
`write` and `Db` do, its TLS handshake included: its green thread alone waits.
- **TLS.** An `https://` URL is the same exchange inside TLS, made by rustls in the host
(ROADMAP, "Cryptography and TLS"): no cryptography is written in Ayu or by hand.
- **Verified, always.** The server's certificate must chain to an authority the client
trusts, be valid now, and be for the URL's host: a name (also sent as SNI) or an IP
address. Nothing turns this off, so no setting says `insecure`: a test's server, or a
service whose certificate a private authority issued, is called by trusting that
authority (`.trust(pem)`), which is as short as turning verification off and keeps
it on. A review sees which clients trust what by finding `.trust(`.
- **Whom it trusts.** Without `.trust`, the public authorities of Mozilla's root
program, built into the runner (webpki-roots, about 50 KB): the same on every
machine a program runs on, a container without a CA bundle (distroless, `scratch`)
included, and changed only with the runner, so what a call trusts is known from the
program and the runner's version, not from the machine. The machine's own store is
not read *(later, as a setting that names it)*. `.trust(pem)` replaces the public
authorities with those in `pem` for that client; a program that calls both keeps two
clients.
- **Versions.** TLS 1.3 and 1.2, nothing older. The key exchange prefers
X25519MLKEM768 (post-quantum, with X25519), then X25519 and the NIST curves. ALPN
says `http/1.1`.
- **Client certificates** (mutual TLS): `.client_cert(cert, key)`, the key a
`Secret[String]` (§4): it is never in a recording, an error or a span. An empty
certificate is `Invalid`, as `std/config` refuses a secret set to nothing, not "no
client certificate". `.trust` and `.client_cert` apply to `https://` calls only.
- **Errors.** A certificate refused, or a handshake that fails, is `Tls(why)`, before
anything of the request is sent. It names the host, never what the certificate
holds (its subject, its names): `the certificate of api.example.com is not trusted:
no authority the client trusts issued it`, `... has expired`, `... is not valid
yet`, `... is for another name`, `api.example.com does not speak TLS 1.2 or 1.3, the
versions the client speaks`, `the TLS handshake with api.example.com failed: ...`.
In TLS 1.3 a server refuses the client's certificate only after the client has
finished its side of the handshake, and may have read the request: that is `Io`
(`api.example.com asks for a client certificate (client_cert)`, `... did not accept
the client's certificate`). A `pem` that does not read as certificates, or a key
that does not, is `Invalid`.
- **Cut short.** A body read to the end of the connection (neither a length nor
chunks) must end with TLS's `close_notify`: without it someone on the path could
have cut the body short, so it is `Io`. A body with a length, or in chunks, is
whole without it.
- **The provider** is aws-lc-rs, rustls's default: it has the post-quantum key
exchange, which ring does not (rustls deprecates its ring provider for that), and a
FIPS build if one is ever needed. It costs more than ring: 2.3 MB of the runner
where ring took 0.9 MB, and about 20 ms the first time a process makes a TLS
connection (aws-lc seeds its random generator from CPU jitter as well as the
operating system); later calls cost what ring's do. It builds with a C compiler,
without CMake, for every target `ayu-runner` is built for.
- **The cost.** `ayu-runner` grows from 3.5 MB to 5.9 MB (arm64 macOS, the `runner`
profile), whether a program calls `https://` or not: the URL is a string known only
when the program runs, so the runner always has TLS, and an executable never meets
a runner without it. A call to a server on the same machine took 0.6 ms over
`https://` (TLS 1.3) and 0.4 ms over `http://`. A client's TLS settings are made
into a configuration once and kept, with the sessions it can resume.
- **Built on two builtins** (§6.2): `http_send(request)`, which sends a request encoded
as `Bytes` and leaves the response or the error with the host, and `http_take(n)`,
which takes it. Only `std/http` calls them. The client is written in the host, in
Rust: a small, strict HTTP/1.1 client of its own, with rustls for TLS. Bodies in
pieces have builtins of their own (below).
- **Bodies in pieces.** A body of hundreds of megabytes is never held whole: the client
folds over a response's body as it comes, and sends a request's body as an unfold, in
the shapes files have (§6.1, "Files in pieces"); `get_range` reads a part of one.

```ayu
import "std/http"

fn newlines(piece: Bytes) -> Int = piece.fold(0, fn(n: Int, b: Int) -> Int { if b == 10 { n + 1 } else { n } })

// The rows of an export of any size, counted without holding it.
fn rows(url: String) -> Result[Int, String] with Net {
  let api = http.client().timeout(Duration.s(600))
  match api.get_fold(url, 0, fn(n: Int, piece: Bytes) -> Step[Int] { Continue(n + newlines(piece)) }, limit: 10737418240) {
    Ok((res, n)) => if res.status == 200 { Ok(n) } else { Err("the export answered ${res.status}") }
    Err(e) => Err("the export could not be read: ${e}")
  }
}

// Rows sent as they are made, never all of them at once.
fn upload(url: String, count: Int) -> Result[Int, String] with Net {
  let req = http.request("PUT", url).with_header("Content-Type", "text/csv")
  let sent = http.client().send_unfold(req, 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < count { Some(("${i},row\n".to_bytes(), i + 1)) } else { None }
  })
  match sent {
    Ok(res) => Ok(res.status)
    Err(e) => Err("the import could not be sent: ${e}")
  }
}

// The last 22 bytes of a ZIP file, which say where its directory is.
fn zip_end(url: String, size: Int) -> Result[Bytes, String] with Net {
  if size < 22 {
    return Err("not a ZIP file")
  }
  match http.client().get_range(url, from: size - 22, len: 22) {
    Ok(res) => if res.status == 206 || res.status == 200 { Ok(res.body) } else { Err("answered ${res.status}") }
    Err(e) => Err("${e}")
  }
}
```

- **A fold.** `send_fold(req, init, f, limit: n)`, and `get_fold(url, init, f, limit:
n)` for a GET, with `f: fn(S, Bytes) -> Step[S]` as for `fold_chunks`: the request is
sent as `send` sends it, redirects followed as the client says (within
`max_redirects`; only the last response is folded, and the ones before it are
dropped unread), and `f` is called with each piece of the last response's body, in
order, until its end or a `Stop`. A piece is what has come, 64 KiB at most: `f` is
called as soon as there is any, so an answer sent little by little (server-sent
events, a model's words) is folded as it is sent. A piece may end
anywhere: inside a chunk of a chunked body, a UTF-8 character or a row. The answer
is `Ok((res, state))`, `res` the status and the headers with an empty `body`.
- **Only a success is folded.** A status other than 2xx gives the response with its
body read whole, as `send` reads it (within `max_body`, `TooLarge` past it), and
`init` untouched: `f` is never called. So a `(res, state)` whose `res.status` is
not 2xx folded nothing, by construction, and an error page (a 404's, a 503's) never
reaches a fold that expects the data, as `curl -f` fails rather than write one
into the output. A status is still not an error: the program reads `res.status`,
and the error's body in `res.body`.
- **The limit.** `limit` is the most bytes of body folded, in place of `max_body`: a
larger one is `TooLarge`, before anything of it is read when its `Content-Length`
says so, and at the piece that passes it otherwise (`f` has then seen the pieces
before it). It is more than 0 (`requires limit > 0`): 0 would be neither "no
limit" (as a timeout of 0 is for a server, above) nor "no bytes", so it cannot be
written, and there is no form without a limit; a program that takes anything
writes a large number. The client's timeout covers the whole call, the fold
included, so a client that reads large bodies says a longer one.
- **An unfold.** `send_unfold(req, init, next)`, with `next: fn(S) -> Option[(Bytes,
S)]` as for `write_chunks`: the request's head is sent with `Transfer-Encoding:
chunked` in place of a length, then each chunk `next` gives (an empty one is
skipped: it would end the body), then the end, and the response is read as
`send` reads it. The request's own body is not sent. A redirect is the response,
whatever `max_redirects` says: the body cannot be sent again. A server that stops
reading (it answered early, a 413) makes the next chunk `Io`.
- **A range.** `get_range(url, from: a, len: n)` (`a >= 0 && n > 0`, and `n` at most
`max_body`) sends `Range: bytes=a-(a+n-1)`. A `206` must say in its
`Content-Range` that it starts at `a` and ends no later than `a+n-1` (it may end
early, at the resource's end), or the call is `Protocol`; its body is those bytes. A
server without ranges answers `200` with the whole body: it is read up to the
range's end and no further, the `n` bytes from `a` are cut out of it, and the
body is shorter, or empty, when the resource is. Those bytes read count against
`max_body`: a range that ends past it is `TooLarge`, before anything is read. Any
other status is the response as `send` gives it (a `416` for a range past the
end). A request that has its own `Range` is `Invalid`. Two calls see one version
of the resource only if it does not change between them: *(later)* `If-Range`
with its `ETag` (§16).
- **The connection is held between calls**: the one place where the host keeps
something open while the program runs. A file is opened again for each piece
(§6.1), but a response cannot be asked for again from where it was, so the loop's
calls (`http_open`, then `http_chunk` for each piece, or `http_begin`, then
`http_write` for each chunk and `http_finish`) share one connection, by a handle
the host keeps for the task that opened it. It is closed at the body's end, on an
error, a cancellation or a deadline (checked before each piece and in every wait,
`Cancelled`), by `http_close` after a `Stop`, and by the host when the task ends,
a trap in `f` or `next` included. The loop is the prelude's, in Ayu, so the host
never calls into the program; those six builtins are the prelude's alone (`'http_open'
is the prelude's: the host holds the connection between calls; call a client's
send_fold, get_fold or send_unfold (std/http)`). `get_range` is one call,
`http_range`, as `http_send` is.
- **The same rules as every call**: `[net]` (§12.5) is checked before connecting,
`public_only` on each address, a call under `ayu test` is `Unsupported`, each read
and write runs on greent's blocking pool (§8.4), or on the task's own thread under
`AYU_RUNTIME=threads`, and a traced call is a `CLIENT` span.
- **Record and replay** (§12.8): each piece read, and the answer of a range, is kept
beside the recording by its content, up to `[record] max_blob` (§12.5) of each
body; each chunk sent is kept by its hash, and a replay that sends other bytes
diverges.
- *(later)*: the
machine's own trust store, as a setting that names it; a pool of connections kept
alive for each host, which would also save TLS handshakes; a proxy (`HTTP_PROXY` is
not read);
`Expect: 100-continue`; compressed bodies; cookies; changing an `http.send` answer in a
counterfactual replay (§12.8); calling an `Endpoint` with its types; and retries, only
for what is marked idempotent (§16, "Cloud native, 2"). The page calls its own server
with a command, not this client (§10.6).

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

A request to an endpoint, as a page sends it (`browser.call`, SPEC §10.6):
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
which puts into a request what `Sent` reads out of it. A `Path` or a
`Query` that holds a `PII` or a `Secret` is a type error, as a URL is kept
in logs: a search by email sends it in a `Body`.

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

### PagePolicy

```ayu fragment
pub opaque struct PagePolicy
```

What the pages of this server may load and call, and who may show them
in a frame. Each method gives the policy with one thing more allowed.

### Routes

```ayu fragment
pub opaque struct Routes[e]
```

Routes whose handlers need `e`. Each method gives the routes with one
thing more.

### Files

```ayu fragment
pub opaque struct Files
```

The files of a directory, as `http.files` read them: `Routes.files`
answers with them, and `text` is one of them.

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
listens to them with `browser.events` (SPEC §10.6, "Events from the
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
- `impl[T: json.ToJson + PIIFree] Asked for Path[T]`
- `impl[T: json.ToJson + PIIFree] Asked for Query[T]`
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

The cookie's name.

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

The `GET` endpoint at `path` (`/todos/:id`), which reads a `Req` and gives
a `Res` as JSON, with the status 200 unless `status` says otherwise.

### post

```ayu fragment
fn http.post[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

The `POST` endpoint at `path` (`/todos/:id`), which reads a `Req` and gives
a `Res` as JSON, with the status 200 unless `status` says otherwise.

### put

```ayu fragment
fn http.put[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

The `PUT` endpoint at `path` (`/todos/:id`), which reads a `Req` and gives
a `Res` as JSON, with the status 200 unless `status` says otherwise.

### patch

```ayu fragment
fn http.patch[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

The `PATCH` endpoint at `path` (`/todos/:id`), which reads a `Req` and gives
a `Res` as JSON, with the status 200 unless `status` says otherwise.

### delete

```ayu fragment
fn http.delete[Req: http.Sent, Res: json.ToJson](path: String) -> http.Endpoint[Req, Res]
```

The `DELETE` endpoint at `path` (`/todos/:id`), which reads a `Req` and gives
a `Res` as JSON, with the status 200 unless `status` says otherwise.

### Endpoint.call

```ayu fragment
fn http.Endpoint.call[Req: http.Asked, Res](self: http.Endpoint[Req, Res], req: Req) -> http.Call
```

The request that sends `req` to this endpoint: what `Sent` reads on
the server, written the other way round.

### Endpoint.route

```ayu fragment
fn http.Endpoint.route[Req: http.Asked, Res](self: http.Endpoint[Req, Res]) -> String
```

The endpoint's method and path as its route writes it, before a request
fills it in: `GET /todos/:id`. Two calls of one endpoint have the same
one, whatever they ask (std/browser cancels the older of two such GETs).

### error

```ayu fragment
fn http.error(status: Int, message: String) -> http.Error
```

A handler's failure: the status (`404`) and words for the one who asked
(`"there is no todo 9"`), which are sent to them, so they say nothing
that is not theirs to know.

### join

```ayu fragment
fn http.join[T](task: Task[Result[T, http.Error]]) -> Result[T, http.Error]
```

Waits for a task that asks a server (`spawn browser.call(...)`, or a
function of yours) and gives what it gave. `task.join()` puts that in a
`Result` of its own, `Err` when the task that waits is cancelled; here
that is an `Error` of status 0, as a call that got no answer is, so one
`?` passes on both.

```ayu fragment
let c = spawn get_customer(id)
let o = spawn get_orders(id)
Ok(Loaded { customer: http.join(c)?, orders: http.join(o)? })
```

### router

```ayu fragment
fn http.router(req: http.Request) -> http.Router
```

A router for `req`, which no endpoint has answered yet.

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

### page_policy

```ayu fragment
fn http.page_policy() -> http.PagePolicy
```

The policy a page that `ayu build --target web` writes runs under:
everything is from this server, no script or style is written in the
HTML, no other site shows the page in a frame, and a site it links to is
told this server's origin and not the page's address.

### PagePolicy.connect

```ayu fragment
fn http.PagePolicy.connect(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_called)
```

Requires `origins.all(is_called)`.

The origins a page may call, beside this server: by `fetch`, and by a
WebSocket if written `wss://`.

### PagePolicy.images

```ayu fragment
fn http.PagePolicy.images(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_picture)
```

Requires `origins.all(is_picture)`.

The origins a page may show pictures from; `data:` and `blob:` are those
the page makes itself.

### PagePolicy.styles

```ayu fragment
fn http.PagePolicy.styles(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins a page may load style sheets from.

### PagePolicy.fonts

```ayu fragment
fn http.PagePolicy.fonts(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins a page may load fonts from.

### PagePolicy.scripts

```ayu fragment
fn http.PagePolicy.scripts(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins a page may run scripts from: all that they serve runs as the
page itself.

### PagePolicy.frames

```ayu fragment
fn http.PagePolicy.frames(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins a page may show in a frame.

### PagePolicy.forms

```ayu fragment
fn http.PagePolicy.forms(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins a page's form may be sent to, or be redirected to once sent.

### PagePolicy.framed_by

```ayu fragment
fn http.PagePolicy.framed_by(self: http.PagePolicy, origins: Array[String]) -> http.PagePolicy requires origins.all(is_origin)
```

Requires `origins.all(is_origin)`.

The origins whose pages may show this server's in a frame.

### PagePolicy.https_only

```ayu fragment
fn http.PagePolicy.https_only(self: http.PagePolicy, d: Duration) -> http.PagePolicy requires d.as_s() > 0
```

Requires `d.as_s() > 0`.

The browser asks for this host by https only, for `d` from each
response on (`Strict-Transport-Security`). It cannot be taken back
before that: a host that stops serving https is out of reach until then.

### PagePolicy.apply

```ayu fragment
fn http.PagePolicy.apply(self: http.PagePolicy, res: http.Response) -> http.Response
```

The response with the policy's headers. One that it has already stays
as it is.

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

`handle` answers `GET` requests for `path`, as `on("GET", path, handle)`.

### Routes.post

```ayu fragment
fn http.Routes.post(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

`handle` answers `POST` requests for `path`, as `on("POST", path, handle)`.

### Routes.put

```ayu fragment
fn http.Routes.put(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

`handle` answers `PUT` requests for `path`, as `on("PUT", path, handle)`.

### Routes.patch

```ayu fragment
fn http.Routes.patch(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

`handle` answers `PATCH` requests for `path`, as `on("PATCH", path, handle)`.

### Routes.delete

```ayu fragment
fn http.Routes.delete(self: http.Routes[e], path: String, handle: fn(http.Request) -> http.Response with e) -> http.Routes[e] requires is_route_path(path)
```

Requires `is_route_path(path)`.

`handle` answers `DELETE` requests for `path`, as `on("DELETE", path, handle)`.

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

### Routes.cors

```ayu fragment
fn http.Routes.cors(self: http.Routes[e], policy: http.Cors) -> http.Routes[e]
```

The pages of `policy`'s origins may read these routes and send to
them: `policy.apply` around them, outside every middleware of `use`,
so that a guard does not refuse a preflight, which carries no
credentials. A policy without `credentials()` lets a page of another
origin send only what comes without a cookie.

A path has one policy: a second, here or in routes under these, is an
error from `handler()`.

### Routes.page_policy

```ayu fragment
fn http.Routes.page_policy(self: http.Routes[e], policy: http.PagePolicy) -> http.Routes[e]
```

The headers of `policy` on every response of these routes, outside the
middlewares of `use`. Routes under these with a policy of their own keep
theirs.

### Routes.from_any_site

```ayu fragment
fn http.Routes.from_any_site(self: http.Routes[e]) -> http.Routes[e]
```

The pages of any site may send to these routes, with the user's
cookies: for a form another site is meant to post, as a SAML identity
provider's is. What such a route does has to be checked by what is
sent, such as its signature.

```ayu fragment
http.routes().under("/saml", http.routes().from_any_site().post("/acs", signed_in))
```

### Routes.pages

```ayu fragment
fn http.Routes.pages[P](self: http.Routes[e], parse: fn(url.Url) -> Option[P], page: String) -> http.Routes[e]
```

The web app's page, `page` (its `index.html`, read when the server
starts), at each address that `parse` reads as one of its pages: a
table that derives std/url's `Route` gives it, as `Page.parse`. So a page
opened from a link, a bookmark or a reload is there, and an address
that is no page is 404, as the app itself says. A route of these comes
first; the page answers GET and HEAD, with `Cache-Control: no-cache`,
so that a new build is seen. Given to the outermost `Routes`.

The page's own files are read from the root, as its addresses are:
a page without a `<base>` gets `<base href="/">` in its `<head>`, so
that its `./ayu.js` at `/todos/7` is `/ayu.js`, not `/todos/ayu.js`.

```ayu fragment
http.routes().get("/api/todos/:id", show).pages(Page.parse, index)
```

### Routes.pages_drawn

```ayu fragment
fn http.Routes.pages_drawn[P](self: http.Routes[e], parse: fn(url.Url) -> Option[P], page: String, mark: String, draw: fn(http.Request, fn(http.Request) -> http.Response with e) -> (String, Array[(String, String)]) with e) -> http.Routes[e] requires page.contains(mark)
```

Requires `page.contains(mark)`.

`pages`, with something of each request's own in the page: what `draw`
gives stands in place of `mark`, which `page` has once, with the headers it
gives beside it. `draw` gets the request, and what answers one of these routes
(inside their middlewares), so that it can ask them as the page would.
`browser.pages` draws a web app with it. The answer is one person's:
`Cache-Control: private, no-store`.

### Routes.files

```ayu fragment
fn http.Routes.files(self: http.Routes[e], files: http.Files) -> http.Routes[e]
```

A `GET` for each file of `files`, at its path from the directory they
were read from: `page.wasm` at `/page.wasm`, `img/fish.svg` at
`/img/fish.svg`. See "A directory's files" above. A file and a route at one
path are two routes that are one, which `handler()` says; `index.html`
is at `/index.html` and not at `/`, which a route or `pages` has.

```ayu fragment
http.routes().handle(api.get_order(), order).files(built)
```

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

### files

```ayu fragment
fn http.files(dir: String) -> Result[http.Files, String] with Fs
```

Needs `Fs`.

The files in the directory at `dir` and those below it, read whole, once:
what `Routes.files` then serves is what was there when the server started,
and no request reads a file. See "A directory's files" above.

An error if `dir` cannot be read, if its files are more than 256 MiB
together (they are kept in memory), or if a name cannot be a path of a
route. A name that begins with a dot is left out (`.env`, `.git`), but for
`.well-known`.

```ayu fragment
let built = http.files("page-web")?
```

### Files.text

```ayu fragment
fn http.Files.text(self: http.Files, name: String) -> Result[String, String]
```

The file `name`, which must be UTF-8 text: the `index.html` that
`Routes.pages` and `browser.pages` take. An error if there is none.

```ayu fragment
let index = built.text("index.html")?
```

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

The event stream at `path` (`/todos/changes`), as `Events` says.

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
