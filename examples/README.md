# Examples

<!-- Made from the comment at the top of each example by `AYU_BLESS=1 cargo test --test docs`: change the comments, not this file. -->

Run one with `ayu run examples/<name>` (or `cargo run -- run ...` from a checkout); the comment at its top says what else to try.

| Example | What it shows |
|---|---|
| [api](api/) | A server whose API is typed: each endpoint of the package `api` gets a handler of its types. |
| [args.ayu](args.ayu) | std/args: a program's command-line arguments, read as a type. |
| [auth.ayu](auth.ayu) | std/auth: JSON Web Tokens signed with RS256 or ES256, checked, and made with RS256. |
| [base64.ayu](base64.ayu) | std/base64: bytes as text, and back, read one way only. |
| [bits.ayu](bits.ayu) | Base64 (RFC 4648) and the 64-bit FNV-1a hash, written with the bit methods of `Int`: `bit_and`, `bit_or`, `bit_xor` and the shifts (SPEC §4). |
| [chan.ayu](chan.ayu) | Channels: `chan(capacity)` makes a `Chan[T]`. |
| [client.ayu](client.ayu) | An HTTP client (SPEC §13.6, "The client"): GET the URL given as the argument and print the status, a header and the body. |
| [closures.ayu](closures.ayu) | Closures: `fn(x) { ... }` literals, functions as values, and capture. |
| [config.ayu](config.ayu) | Settings read from the environment as a type (`std/config`). |
| [contracts.ayu](contracts.ayu) | Contracts: `requires` is checked when the function is called, `ensures` when it returns. |
| [cookies.ayu](cookies.ayu) | Cookies with std/http: a session set at sign-in, read on the next request, and taken back at sign-out. |
| [cors.ayu](cors.ayu) | CORS with std/http: which other sites' pages may read this API. |
| [counter.ayu](counter.ayu) | A web app: `ayu build examples/counter.ayu --target web`, then serve examples/counter-web/ and open it. |
| [cross_site.ayu](cross_site.ayu) | Pages of other sites with std/http: which of them may send to a server that knows its user by a cookie (cross-site request forgery). |
| [csv.ayu](csv.ayu) | std/csv: rows read as a type, a piece at a time, and written so that a spreadsheet does not run what a user typed. |
| [db.ayu](db.ayu) | std/db: SQL written as a template, and rows read as types. |
| [der.ayu](der.ayu) | std/der: ASN.1 values in DER, and the PEM text they travel in. |
| [download.ayu](download.ayu) | A body of any size, in pieces (SPEC §13.6, "Bodies in pieces"): GET the URL given as the argument and count its bytes and lines as they come, without holding the body; then read its first bytes again with a range, and send the lines it counted as an upload made a chunk at a time. |
| [echo.ayu](echo.ayu) | A TCP echo server with one task per connection, as in Go. |
| [fib.ayu](fib.ayu) | Recursive and iterative Fibonacci. |
| [first_page](first_page/) | A web app whose first page the server draws (`browser.pages`): the HTML of `/orders/7` has the order in it, before any Wasm has come, and the app goes on from there without asking for the order again. |
| [generics.ayu](generics.ayu) | Generic data types and functions (monomorphized at compile time). |
| [genui.ayu](genui.ayu) | A page a model draws while its answer streams in, that keeps what the user typed when the model sends the page again: `ayu build examples/genui.ayu --target web`; the page's JavaScript hands it the answer as it comes, `app.send({chunk: null})` for a new answer, then `app.send({chunk: text})` for each piece. |
| [gzip.ayu](gzip.ayu) | std/gzip: writing gzip, and reading what gzip wrote, all at once or a piece at a time. |
| [hash.ayu](hash.ayu) | std/hash: SHA-256, and a message signed with a key (HMAC-SHA-256). |
| [http.ayu](http.ayu) | A small HTTP/1.1 server: one task per connection, routing with string patterns. |
| [https.ayu](https.ayu) | A server inside TLS: std/http's server, given a certificate chain and its key in PEM files. |
| [invoice.ayu](invoice.ayu) | An invoice with Japan's consumption tax, in exact numbers (`Decimal`). |
| [ip.ayu](ip.ayu) | std/ip: IP addresses and ranges, read one way, for a list of who may come in. |
| [json.ayu](json.ayu) | JSON with std/json: writing values, and reading text into typed values. |
| [middleware.ayu](middleware.ayu) | Middleware with std/http: functions around a handler, for what every request needs (a log line, a header, a check of who asks). |
| [mocks.ayu](mocks.ayu) | `mock` (SPEC §12.2): a test replaces a function that calls another service, to see what the program does when the service refuses, or takes the money and does not answer. |
| [packages](packages/) | Packages: each import names a directory of the project (the one with ayu.toml), and `as` renames it. |
| [page_policy.ayu](page_policy.ayu) | A page's policy with std/http: what a browser lets the pages of this server load, call and be shown in (Content-Security-Policy and others). |
| [pages.ayu](pages.ayu) | A site's pages as a type (std/url, `derives Route`): each constructor is a page, at the path its `@route` gives. |
| [pieces.ayu](pieces.ayu) | Files in pieces (SPEC §6.1): a file of any size is read with a fold and written with an unfold, a chunk at a time, and never held whole. |
| [primes.ayu](primes.ayu) | Prints every prime below 50. |
| [regex.ayu](regex.ayu) | std/regex: regular expressions, matched in time linear in the text. |
| [routes.ayu](routes.ayu) | Routes with std/http: a server's handlers by method and path, built once, with middleware for all of them or for those under a path; and a web app's page at the addresses its own table of pages has. |
| [rsa.ayu](rsa.ayu) | std/rsa: RS256 signatures, checked and made, and the keys they take. |
| [server.ayu](server.ayu) | A server with std/http: one function from a request to a response. |
| [shapes.ayu](shapes.ayu) | Structs, enums and pattern matching. |
| [sjis.ayu](sjis.ayu) | Text in Shift_JIS, as Excel in Japan opens a CSV file (`std/sjis`). |
| [spawn.ayu](spawn.ayu) | Threads: `spawn f(x)` runs the call on a new thread and returns a Task. |
| [tar.ayu](tar.ayu) | std/tar: a backup of a few files as a .tar.gz, and an upload of one read back, with the limit gzip's. |
| [term.ayu](term.ayu) | std/term: a list to move through with the arrow keys, in the whole terminal; q quits. |
| [todo](todo/) | A to-do list for the web: `ayu build examples/todo --target web`, then serve examples/todo-web/ and open it. |
| [toml.ayu](toml.ayu) | std/toml: TOML read as a type, the same way JSON is. |
| [tracing.ayu](tracing.ayu) | Turning tracing on and off while a service runs, from a route of its own. |
| [traits.ayu](traits.ayu) | Traits: `impl Eq`, `Ord` and `Show` make `==`, `<` and sorting, and "${...}" work on a type. |
| [upload.ayu](upload.ayu) | std/http: a form with files (multipart/form-data), read whole as a type or in pieces as it comes. |
| [url.ayu](url.ayu) | std/url: a URL made from parts, each written for where it stands, and read one way only. |
| [uuid.ayu](uuid.ayu) | std/uuid: UUIDs read, written and compared. |
| [wc.ayu](wc.ayu) | Counts the lines, words and characters of files, like `wc`: `ayu run examples/wc.ayu -- README.md SPEC.md` (with no files, it counts itself). |
| [words.ayu](words.ayu) | Counts words with a `Map`, and groups them by count. |
| [xml.ayu](xml.ayu) | std/xml: XML read as a tree, and written back. |
| [yaml.ayu](yaml.ayu) | std/yaml: YAML read as a type, where the type says what a value is. |
| [zip.ayu](zip.ayu) | std/zip: an export of several CSV files as one download, and an upload of a zip read back with a limit. |
