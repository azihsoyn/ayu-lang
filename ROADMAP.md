# Roadmap: from a working language to one people use

Ayu works today: it compiles itself, runs HTTP and Postgres services, verifies contracts,
replays recordings, and ships as a small executable. This document says what still stands
between that and other people, then companies, using it. It is about adoption: what a
newcomer needs, in the order they need it. What the language itself is and will be lives in
[SPEC.md](SPEC.md), and the order in which its parts get built is SPEC §14; this document
links to them rather than repeating them.

Each item is marked **done**, **in progress** (with its pull request), or **todo**.

## Where Ayu fits

Ayu is not trying to beat Go, Rust or TypeScript at everything. Two places are its own:

- **Services you can debug after the fact.** A recording of a production run replays
  exactly on a laptop (`ayu replay`, §12.8). "What if this database call had failed?" is a
  counterfactual replay away, and `ayu why` shows where an error came from. Postgres, HTTP,
  readiness and graceful shutdown are built in.
- **Code that AI agents write and people can trust.** A signature says what a function may
  touch (capabilities, §6.1), contracts are checked or proved (§7.1), `ayu compat` says
  whether a change breaks callers, and typed holes, JSON diagnostics and `ayu mcp` are made
  for agents. A person reviews signatures, capabilities and contracts; the compiler checks
  the rest.

Every item below should make one of these two stronger, or remove something that stops a
newcomer from getting to them.

## Stage 1: someone can try it in an hour

Most people who try a new language leave in the first hour. Nothing here is about the
language; it is about the way in.

| Item | Status |
| --- | --- |
| Tour, playground and site | done |
| Error messages that say how to fix the problem | done |
| Prebuilt binaries for macOS and Linux (x86-64, arm64) from a release workflow, with `ayu-runner` (§12.9) | todo: `cargo install` only today |
| One-line install (a script, and Homebrew) | todo |
| Language server (`ayu lsp`, §12.6) and a VS Code extension that uses it: diagnostics, hover, go to definition, completion | partly: `ayu lsp` gives diagnostics, hover, definitions, references and symbols, and Claude Code installs it as a plugin; no completion, and the VS Code extension highlights syntax only |
| `ayu new api`: a project with routes, Postgres, a Dockerfile and tests, which `ayu test` and `ayu run` accept as is | todo |
| An end-to-end demo: a failure recorded in "production", replayed and explored locally, fixed, and checked against the same recording | todo |

Of these, the editor matters most: a language without completion and inline errors is
rarely tried at all.

## Stage 2: a small service can run on it in production

The test: an ordinary API service can be written to the end without reaching for another
language. Every missing piece is a reason to go back to Go.

**Standard library**

| Item | Status |
| --- | --- |
| HTTP server, typed endpoints, Postgres, JSON, TOML, YAML, config, logs | done |
| TOML 1.1: inline tables on several lines, `\e` and `\xHH`, times without seconds (`std/toml`, §13.6) | done |
| XML 1.0 with namespaces, read as a tree, a part at a time, found by paths, written, and a struct or enum by `derives Xml`; no DTD read (`std/xml`, §13.6) | done |
| `BigInt` and `Decimal` for exact amounts; `Int` overflow fails instead of wrapping | done |
| Labelled arguments (`a.div(b, scale: 2, round: RoundHalfEven)`) | done (#243) |
| Time types: `Instant`, `Duration` and `Time` with a calendar, replacing milliseconds as `Int` (§4) | done |
| A date without a time (`Date`, a birthday, a `date` column) and a wall clock (`DateTime`) (§4) | done (#672) |
| Time zones: `Zone` and `Zoned` from the IANA database the compiler bundles, each program carrying only the zones it can use (§4) | done (#691, #696) |
| HTTP client: HTTP/1.1, with timeouts, limits, redirects, secrets kept out of recordings, and `traceparent` (§13.6) | done (#287) |
| Forms with files (`multipart/form-data`): `req.multipart()` whole as a type, `body.fold_multipart(...)` in pieces, every limit said (§13.6) | done |
| TLS, client first (outgoing HTTP and Postgres); servers behind a proxy until then | done for clients (#308): `https://` and Postgres's `sslmode` (§13.6 "TLS", §6.1) |
| TLS for servers: `listener.accept_tls(chain, key)`, and `.tls(chain, key)` in `std/http` (§6.1, §13.6) | done (#615, #637); several certificates chosen by SNI, and certificates reloaded while it runs, later |
| Cryptography: SHA-256, HMAC-SHA-256 and a comparison that looks at every byte (`std/hash`, §13.6) | done (#282) |
| Cryptography: secure random bytes from the OS (`random_bytes`, `secure_bytes`, §6.1) | done (#431) |
| Cryptography: signatures, RS256 checked and made (`std/rsa`) and ES256 checked, in JSON Web Tokens (`std/auth`, §13.6) | done (#519, #527, #540, #668, #678); ES256 made later |
| Cryptography: authenticated encryption, password hashing | later (see below) |
| base64 (`std/base64`) and hex (`hash.hex`, `hash.from_hex`) (§13.6) | done (#278, #282) |
| UUID (`std/uuid`, §13.6): read, written, ordered, in JSON and `std/db` | done |
| UUID v4 and v7 made (`uuid.v4()`, `uuid.v7()`) | done |
| ULID, a package under [x/](x) (`x/ulid`): made in order within a process, read one way, the same bits as a UUID | done |
| IP addresses and ranges (`std/ip`, §13.6) | done |
| A request's peer and client address (`req.peer`, `req.client_ip(proxies: set)`, §13.6) | done |
| gzip (`std/gzip`, §13.6): `gzip.compress(data)` and `gzip.decompress(data, limit: n)`, in Ayu | done |
| gzip read a piece at a time (`gzip.reader`, `gzip.fold_file`, §13.6) | done |
| gzip written a piece at a time (`gzip.writer`, `gzip.write_file`, §13.6) | done |
| gzip: a response compressed where the request takes it (`res.gzipped(req)`, §13.6) | done |
| gzip: a response in pieces, each flushed as it is given (`out.gzipped(req)`, `w.flush()`, §13.6) | done |
| gzip: the client asks for gzip and reads it, within `max_body` as read (§13.6) | done |
| Command-line arguments as a type (`std/args`, `derives Args`, §13.6), with the help made from it | done |
| Command-line arguments: commands, an enum that derives `Args` (§13.6) | done |
| Command-line arguments: shell completion, options before the command | later |
| zip (`std/zip`, §13.6): files read within a limit and by names that stay in their folder, and written the same every time | done |
| zip: names in Shift_JIS, as Japanese Windows writes them | later |
| zip: written a piece at a time, for an export that is not whole in memory (`zip.writer()`, §13.6) | done |
| tar (`std/tar`, §13.6): files by names that stay in their folder, links refused, and written the same every time | done |
| Regular expressions (`std/regex`, §13.6): linear time, in Ayu, with Go's matches | done |
| Shift_JIS (`std/sjis`, §13.6): Windows' code page 932 as the Encoding Standard has it, a character it does not have an error unless the program says what to write | done |
| Regular expressions: two DFAs find where a match is (§13.6) | done |
| Regular expressions: the bytes every match starts with looked for first (§13.6) | done |
| Regular expressions: DFAs with assertions (§13.6) | done |
| Regular expressions that take time in proportion to the text, whatever the pattern (as Go's and Rust's do): one that a user's input can make take minutes is not offered | done (#398, `std/regex`, §13.6) |
| Bitwise operations on `Int`, as methods (`a.bit_and(b)`, `x.shift_left(n)`) rather than operators | done |
| Database migrations | todo, as a tool under [x/](x) and not a standard package: there are many ways to migrate (files of SQL run in order, a schema compared with the database, at start or as a step of its own), and the standard library does not choose one |
| From #242: `List.contains`, writing to stderr (`eprint`), `with` in a lambda's header, generic functions as values, the builtins' names in SPEC §6.2 | done |
| The other gaps found in #242 (`http.Error` deriving `Eq`; base64 is above) | done |
| A database driver as a value (`db.pool_with`), so that a package can give one; the host's Postgres is the built-in one (§13.6) | done (#316): the interface. todo: a driver written in Ayu, which needs to connect out (`[net]`, #314) |

**Runtime and operations**

| Item | Status |
| --- | --- |
| Small executables with code compiled ahead of time (§12.9) | done |
| An import that is not used costs nothing: only the functions that can be reached are compiled (§6.1), but a package that is imported and not called still adds to a program (a 4 KB program is 82 KB with `import "std/sjis"`, 74 KB of it data, and 34 KB with `std/uuid`, whose impls bring `std/json`). Leave out what nothing reaches, for a smaller program and less code in it to attack | todo |
| Readiness, liveness and graceful shutdown | done |
| M:N scheduling on greent for threaded modules (§8.4) | done: `ayu run` (#265) and executables |
| Fewer overflow checks where a range analysis proves them unneeded | in progress |
| Exporting logs and spans over OTLP (§12.7) | todo |
| Allocator behaviour under many workers: a benchmark where one task allocates and another frees, and the host allocator measured on Linux | todo |
| CI on Linux and macOS for every release target; Windows at least built | todo |

**Stability**

| Item | Status |
| --- | --- |
| A language version per package (`ayu = "0.1"`, §13.7) | done |
| `ayu compat` for the API of a package | done |
| `ayu fix --to <version>`: rewriting code across a breaking change | todo |
| A written policy for what may break before 1.0, and how it is announced | todo |
| CHANGELOG | todo |

## Stage 3: other people adopt it

| Item | Status |
| --- | --- |
| An agent kit: `llms.txt`, `ayu mcp` (done), an agent skill that teaches the idioms | todo |
| SECURITY.md: how to report a vulnerability, and what happens next | todo |
| Signed releases and a dependency audit in CI (`cargo deny` / `cargo audit`) | todo |
| Tracking security fixes in the patched Wasmtime that greent publishes | todo: needs an owner and a process |
| A package index, or a documented way to find packages (`ayu get` works from git today) | todo |
| Any WASI runtime: `ayu build --target wasip1` writes the capabilities' imports in terms of WASI, so Wasmtime, Wasmer, WasmEdge, wazero or Node run the module (§10.9); a capability WASI lacks is refused when the program is built; `Net` and `--target wasip2` after | todo |
| Writing: why the two places above matter, with the demo from stage 1 | todo |
| At least one real service of our own running on Ayu, and a write-up of what it took | todo |

**What the standard library leaves to packages.** A standard package is one whose shape
is settled and whose contents do not follow the world outside: a format, a protocol, a
type. What has many right ways, or changes when someone else changes, is a package of its
own or a tool under [x/](x):

- **Database migrations**: many ways, as the table above says.
- **Clients of one service** (a payment provider, a chat, a mail sender): they follow
  that service's changes. A database driver is the same (§13.6, "Drivers").
- **Object storage** (S3 and the like) and **job queues**: each is a service with its own
  protocol and guarantees, built on what the standard library has (the HTTP client's
  bodies in pieces, `std/hash` for signing, `std/db`).
- **The table of the world's currencies** (ISO 4217, which is amended several times a
  year): an amount that cannot be added to one of another currency is a type a program
  writes with `Decimal`, for the currencies it has.

Not decided: limiting how often one caller may ask. Within one process it is a small
thing beside the server's own limits; across several it needs a store they share.

## Stage 4: companies depend on it

None of this is code.

- **At least three maintainers** who can review and release. Today there is one.
- **A change process** (RFCs) for anything in SPEC §2's territory.
- **1.0**, with the compatibility promise that comes with it, and supported versions.
- **Funding**: sponsors, a foundation, or a company that earns from Ayu.
- **A security team** that answers within days.

## Cryptography and TLS: how they will be built

Getting these wrong is worse than not having them, so the rules come first.

- **Cryptography runs in the host, in audited crates**: rustls for TLS, and aws-lc-rs or
  ring for the primitives. Wasm gives no constant-time guarantee, and new code has no
  review history. The one exception is `std/hash` (SHA-256, HMAC-SHA-256 and its
  comparison), which is written in Ayu and checked against FIPS 180-4's and RFC 4231's
  vectors. No step of it depends on a byte's value as it is written, which is all Ayu can
  promise of it; and its API is one the host can take over without a program changing.
  Encryption, signatures, password hashing and random bytes are not written in Ayu.
- **Only a high-level API is exposed**, one that is hard to misuse: hashes (SHA-256,
  BLAKE3), HMAC, constant-time equality, authenticated encryption whose nonce the library
  makes, password hashing (Argon2id), Ed25519 signatures, and random bytes from the OS. No
  raw cipher modes or IVs. Broken algorithms, if ever needed, carry `insecure` in their
  name.
- **Ayu's guarantees extend to them.** Keys are `Secret` (never printed or logged).
  Randomness and TLS sit behind capabilities (`Random`, `Net`). Recordings must not keep
  key material; this goes with redaction in recordings.
- **Certificates are verified by default.** Turning verification off needs a name that says
  it is dangerous. The client has no such setting at all: a private authority is trusted
  instead (`.trust(pem)`, §13.6 "TLS"), which keeps verification on for tests too.
- **Checked against known answers**: NIST vectors and Wycheproof, run through Ayu's API.
- **The API is designed in SPEC first**, reviewed, then built.
- **Size has a cost**: TLS adds 2.3 MB to `ayu-runner` (rustls on aws-lc-rs, with the
  public roots built in; ring would be 0.9 MB, without post-quantum key exchange). It is
  not a build feature: whether a program calls `https://` is known only when it runs, and
  a runner without TLS would turn that into a failure in production. A runner without it
  for programs that use neither `Net` nor `Db` is *(later)* (§12.9). The playground uses
  the browser's WebCrypto.

## Capabilities of libraries, infrastructure and authorization

These are directions only; each is designed in SPEC before it is built.

- **Libraries declare their own capabilities today** (§6.1, "Capabilities of the program's
  own"). An `aws` package can declare `pub capability S3Read` and `S3Write`. Then
  `fn fetch_image(path: String) -> Result[Bytes, Error] with Net, aws.S3Read` says what
  the function touches, a caller must say it too, and `ayu caps` lists every function that
  reads S3.
- **Next: a manifest, not IAM in the program.** `ayu caps --json` lists each capability
  with the functions and entry points that use it. The program does not name cloud
  permissions. Mapping a capability to IAM actions and resources (`aws.S3Read` to
  `s3:GetObject` on a bucket) stays with the infrastructure, in its own repository and
  tools, so the application says what it does and the infrastructure decides what that
  is allowed to be. Whether a capability may carry such a mapping itself is open; the
  worry is that it blurs which side owns permissions.
- **Next: capability budgets for dependencies** (§13.2, *later*). A library could still
  call S3 with only `Net` and never declare `S3Read`. A budget closes that: the project
  says which packages may use `Net` directly.
- **Later:** a capability that implies another (`S3Read` needs `Net`), so signatures stay
  short. Also host-side enforcement of where `Net` may connect, so the manifest is also a
  limit at run time.
- **Authentication and authorization** have a design in SPEC §16: the actor as a
  capability (`with Actor[User]`), a `Permit[Edit, Doc]` that only `authorize` makes, and
  policies as pure functions the verifier can analyze. What exists now is the
  foundation: opaque types (§13.1: holding an `Admin` proves the check that made it ran)
  and the program's own capabilities. Building the rest needs capabilities with a type
  parameter, a permit type that cannot be forged or stored, and `act_as`.

## Keeping an AI-built project honest

Ayu is written almost entirely by AI agents, many at once. That makes speed cheap and
consistency expensive, so these stay in place at every stage:

- **SPEC.md is the source of truth**, and the principles in §2 and the "Decided against"
  list in §16 are checked before any change to the language is merged.
- **The docs are checked like code** (`tests/docs.rs`, `features.toml`): examples compile,
  the CLI matches §12, references resolve, and status claims can't contradict each other.
- **A weekly audit** compares the spec with the implementation and files an issue labelled
  `spec-audit`.
- **The self-hosted compiler** is compared with the Rust one on every change.
- **People own the decisions.** Agents propose and build; what the language is, and what it
  promises, is decided by its maintainers.
