# An application under load

The other benchmarks time computation: loops, arrays, allocation. An
application spends its time elsewhere: reading requests, routing, middleware,
reading and writing JSON, and lists of records. This benchmark measures that,
with one JSON API server of the kind a B2B SaaS has, written three times:

- [main.ayu](main.ayu): Ayu, with `std/http` and `std/json`.
- [go/](go/main.go): Go, with `net/http` and `encoding/json`.
- [rust/](rust/src/main.rs): Rust, with axum, tokio and serde.

Each one has the same routes, the same 1,000 users made when it starts, and the
same answers:

| route | what it does |
| --- | --- |
| `GET /health` | `ok`: what a request costs with no work in it |
| `GET /api/users/:id` | one user as JSON |
| `GET /api/users?role=member&limit=20&offset=40` | the query read as a type, the users filtered, a page of 20 as JSON (about 2 KB) |
| `POST /api/orders` | an order of 10 lines read as a type, checked and totalled, and its receipt as JSON |

Everything under `/api` goes through a middleware that checks the
`Authorization` header.

```sh
python3 bench/server/run.py [--seconds 10] [--connections 64] [--cores 4]
```

[run.py](run.py) does the following:

1. It builds each server for speed.
2. It checks that the three give the same status and body for every request it
   sends (and for a few that are refused: a missing user, an empty order).
3. It puts each workload on each server with [oha](https://github.com/hatoo/oha), 64
   connections kept alive.

Each server gets 4 threads (`AYU_WORKERS`, `GOMAXPROCS`, `TOKIO_WORKER_THREADS`). The
table has the requests a second, the median and 99th-percentile latency, and the most
memory the server held. `oha` runs on the same machine and takes cores too. The fastest
servers here are near what it can send.

## Results

Measured on 2026-12-14 on an arm64 laptop (Apple M-series, 18 cores, busy with other
work: load 5 to 12), 10 seconds a workload. A second run gave the same within 1%. The
last row was measured again the same day, after the change that made it 91 MB.

| workload | ayu | go | rust |
| --- | ---: | ---: | ---: |
| `health` | 133.4k/s, p50 0.46 ms, p99 1.05 ms | 145.7k/s, p50 0.43 ms, p99 0.78 ms | 154.3k/s, p50 0.41 ms, p99 0.53 ms |
| `user` | 126.9k/s, p50 0.46 ms, p99 1.26 ms | 142.7k/s, p50 0.44 ms, p99 0.84 ms | 152.3k/s, p50 0.42 ms, p99 0.52 ms |
| `page` | 64.8k/s, p50 0.89 ms, p99 2.48 ms | 41.7k/s, p50 0.50 ms, p99 7.54 ms | 148.1k/s, p50 0.43 ms, p99 0.54 ms |
| `order` | 109.5k/s, p50 0.53 ms, p99 1.47 ms | 137.0k/s, p50 0.44 ms, p99 1.11 ms | 145.5k/s, p50 0.44 ms, p99 0.55 ms |
| most memory | 28 MB | 23 MB | 6 MB |

What it shows:

- **A request costs Ayu about 1.1 times what it costs Go.** `health`, which does no
  work, answers 133k requests a second against Go's 146k. It was 60k against 146k on
  2026-12-12, when the first table was made: since then the cost in the server
  (reading the request, routing, the middleware, writing the response, and running a
  task for each request) was cut by more than half. Its 99th percentile is still above
  Go's and Rust's.
- **On JSON, Ayu is ahead of Go.** On `page`, a 2 KB array of records, Ayu answers 65k
  requests a second against Go's 42k, with a 99th percentile a third of Go's. Rust's
  serde is still more than twice as fast. On `order`, which reads JSON as a type and
  checks it, Ayu is at 80% of Go.
- **Memory.** Ayu held 28 MB at most, Go 23 MB, Rust 6 MB (the peak resident set,
  as the system counts it). It was 91 MB. Started, the server holds 8 MB, and nearly
  all that load added was the program's Wasm memory: each task kept up to 64 KB of
  each size of object it had freed, to allocate it again, and each of the 64
  connections' tasks kept that while it waited for the next request. A task now gives
  it back before it waits on the network or a clock.

None of these is from the computation the other benchmarks measure. They are why this
one exists. A change made for speed is measured here too, so that a gain in a loop is
not a loss for a server.
