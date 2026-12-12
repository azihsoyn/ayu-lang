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

Measured on 2026-12-12 on an arm64 laptop (Apple M-series, 18 cores, busy with other
work: load 5 to 13), 10 seconds a workload:

| workload | ayu | go | rust |
| --- | ---: | ---: | ---: |
| `health` | 60.6k/s, p50 0.99 ms, p99 2.50 ms | 145.9k/s, p50 0.43 ms, p99 0.78 ms | 154.8k/s, p50 0.41 ms, p99 0.51 ms |
| `user` | 58.9k/s, p50 1.02 ms, p99 2.52 ms | 143.5k/s, p50 0.43 ms, p99 0.86 ms | 151.6k/s, p50 0.42 ms, p99 0.53 ms |
| `page` | 36.3k/s, p50 1.60 ms, p99 5.19 ms | 40.3k/s, p50 0.50 ms, p99 7.90 ms | 146.5k/s, p50 0.43 ms, p99 0.55 ms |
| `order` | 51.3k/s, p50 1.19 ms, p99 2.59 ms | 135.9k/s, p50 0.44 ms, p99 1.14 ms | 146.5k/s, p50 0.43 ms, p99 0.54 ms |
| most memory | 93 MB | 22 MB | 7 MB |

What it shows:

- **A request costs Ayu 2.4 times what it costs Go.** `health`, which does no work,
  answers 60k requests a second against Go's 146k. That cost is in the server and not
  in the handler: reading the request, routing, the middleware, writing the response,
  and how connections are run. Which of these takes it is not profiled yet. Every
  route pays it, so it is the first thing to make faster.
- **JSON is where Go falls behind.** On `page`, a 2 KB array of records, Ayu is close
  to Go (36k and 40k a second), and its 99th percentile is lower. Rust's serde is 4
  times faster than both.
- **Memory.** Ayu held 93 MB at most (61 MB in a run of 3 seconds a workload), Go 22 MB,
  Rust 7 MB. Built without an `ayu-runner` next to `ayu`, the executable carries the
  whole compiler (SPEC §12.9). And tasks keep memory they freed, to allocate it again.
  How much of the 93 MB is which is not measured yet.

None of these is from the computation the other benchmarks measure. They are why this
one exists. A change made for speed is measured here too, so that a gain in a loop is
not a loss for a server.
