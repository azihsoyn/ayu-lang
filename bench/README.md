# Benchmarks

## Where Ayu stands

In one line: **plain code, maps and building text are within about 2x of Rust and Go,
arrays and text in a map are about 3x behind, allocating is faster, channels are where
Go's are, and starting a task is about 3x behind Go.** So Ayu is in the class of Go and
Rust (SPEC §1's aim) for allocation and channels, near it for loops, calls, maps and
text, and not yet for lists.

Each row is one run of the same algorithm in each language on an arm64 laptop; the
sections below say how they were measured.

| | benchmark | ayu | rust | go | next to rust | next to go |
| --- | --- | ---: | ---: | ---: | --- | --- |
| **Faster** | `trees`: allocate and free | 80.4 ms | 235.6 ms | 127.9 ms | 2.9x faster | 1.6x faster |
| **The same** | `pingpong`: unbuffered channels | 2.6 ms | | 2.6 ms | | the same |
| | `pipeline`: a channel shared by 4 workers | 9.5 ms | | 9.4 ms | | the same |
| **Within about 2x** | `collatz`: a loop | 160.6 ms | 92.3 ms | 146.4 ms | 1.7x slower | 1.1x slower |
| | `fib`: calls | 82.5 ms | 56.2 ms | 82.5 ms | 1.5x slower | the same |
| | `parallel`: `fib` in 8 tasks | 25.0 ms | | 19.9 ms | | 1.3x slower |
| | `sha256`: bit operations | 21.9 ms | 9.7 ms | | 2.3x slower | |
| | `maps`: a map of numbers | 5.9 ms | 3.1 ms | 3.1 ms | 1.9x slower | 1.9x slower |
| | `strings`: building and splitting text | 5.5 ms | 3.2 ms | 3.5 ms | 1.7x slower | 1.6x slower |
| **Within about 3x** | `sieve`: an array changed in place | 8.8 ms | 4.2 ms | 3.6 ms | 2.1x slower | 2.4x slower |
| | `arrays`: `push`, `map`, a loop | 8.4 ms | 2.9 ms | | 2.9x slower | |
| | `words`: text and a map | 7.3 ms | 2.9 ms | 2.9 ms | 2.5x slower | 2.5x slower |
| | `spawn`: start and join 10,000 tasks | 8.1 ms | | 2.7 ms | | 3.0x slower |
| | `results`: `?` through small functions | 4.7 ms | 1.2 ms | 3.6 ms | 3.9x slower | 1.3x slower |
| **Far behind** | `lists`: a linked list, against an array | 74.1 ms | 1.5 ms | 3.9 ms | 49x slower | 19x slower |

What the rows that are behind have in common:

- **`maps`, `words`**: `Map` is a hash table, as Rust's `HashMap` and Go's map are
  (as a tree it took 22.1 ms and 14.5 ms). What is left is the code for a generic
  table written in Ayu, and in `words` the text around it.
- **`lists`**: a linked list, with a cell for each element, against an array in the
  other languages. `arrays` is the same work on Ayu's `Array`, 9 times faster.
- **`results`**: the three small functions are expanded in place, as Rust's are, and
  each goes straight to the arm of the `?` that takes its result apart (SPEC §12.7);
  what is left is the arithmetic, the divisions and the overflow checks, which take
  about 3 ms with no `Result` at all.
- **`fib`, `parallel`, `collatz`**: the machine code is Cranelift's, from Wasm, against
  LLVM's and Go's own, and `Int` arithmetic checks for overflow.
- **`spawn`**: a task is a guest thread of the host's, with an instance of the module of
  its own; a goroutine is a few kilobytes of the program's own.

## Running them

Each program in [programs/](programs) stresses one thing, and [src/native.rs](src/native.rs)
has the same algorithm in idiomatic Rust. The runner compiles each program, runs both, and
fails if they do not return the same number:

```sh
cargo run --release -p ayu-bench                # all of them
cargo run --release -p ayu-bench -- maps words  # some of them
cargo run --release -p ayu-bench -- --runs 9    # the median of 9 runs each (default 5)
cargo run --release -p ayu-bench -- --json      # for tools
cargo run --release -p ayu-bench -- --trace     # built with trace points, as `ayu build` does
cargo run --release -p ayu-bench -- --compare DIR  # against modules saved with --save DIR (below)
cargo test -p ayu-bench                         # the programs agree with their Rust versions
```

## What is measured

| column | |
| --- | --- |
| `compile` | Ayu source to a Wasm module: lexer to codegen |
| `wasmtime` | [Wasmtime](https://wasmtime.dev) compiling that module to machine code (Cranelift) |
| `ayu run` | the median time of the program's `main` in Wasmtime |
| `rust` | the median time of the same algorithm, compiled into the runner |
| `ayu next to rust` | how many times longer (`slower`, red on a terminal) or shorter (`faster`, green) `ayu run` is than `rust` |

So the last column compares code that Cranelift compiled from Ayu's Wasm, with Ayu's own
reference counting and allocator inside the module, against code that LLVM compiled from
Rust.

## Results

On an arm64 laptop (`--runs 15`):

```
benchmark     compile   wasmtime    ayu run       rust  ayu next to rust
fib            8.9 ms     4.3 ms    82.5 ms    56.2 ms  1.5x slower
collatz        5.3 ms     0.7 ms   160.6 ms    92.3 ms  1.7x slower
lists          5.1 ms     1.7 ms    74.1 ms     1.5 ms  48.9x slower
arrays         5.1 ms     1.0 ms     8.4 ms     2.9 ms  2.9x slower
sieve          5.0 ms     0.8 ms     8.8 ms     4.2 ms  2.1x slower
trees          5.0 ms     0.8 ms    80.4 ms   235.6 ms  2.9x faster
maps           8.1 ms     1.7 ms     5.9 ms     3.1 ms  1.9x slower
strings        5.1 ms     1.2 ms     5.5 ms     3.2 ms  1.7x slower
words          6.3 ms     2.1 ms     7.3 ms     2.9 ms  2.6x slower
results        5.1 ms     1.8 ms     4.7 ms     1.2 ms  3.9x slower
sha256         5.9 ms     1.9 ms    21.9 ms     9.7 ms  2.3x slower
```

These are with the Wasmtime that greent is built on (53.0.0-dev, greent-wasmtime at `98e50a9`,
SPEC §8.4), which is the one `ayu` uses. A sequential program does not run on greent:
its `main` is called in one instance, on one thread. Measured against Wasmtime 51 in
turn (at greent's `c4d34d2`), the programs were within 4%, except `strings`, about 9%
slower.

| program | what it does | what the number says |
| --- | --- | --- |
| `fib` | function calls and `Int` arithmetic | nothing here allocates: the difference is the code Cranelift makes for calls, and the overflow check of `+` (SPEC §4), which Rust's release build leaves out. `n - 1` and `n - 2` have none: in the `else` of `n < 2` the compiler proves they cannot overflow (when that was measured, `fib` took 186 ms with all three checks and 125 ms with none) |
| `collatz` | a tight `while` loop | plain loops are within 2x |
| `lists` | `map`, `filter`, `fold`, `reverse` on linked lists | the Rust version is two `Vec`s and iterators; a list is a cell per element, and `map` and `filter` build a new one |
| `arrays` | what `lists` does, on arrays: `push`, `map`, a `for` over the elements, `at` | the Rust version keeps its three `Vec`s too. Next to `lists`, it says what the linked list costs: the same work is 9 times faster on an `Array` |
| `sieve` | an `Array` updated in place two million times | `at` and `set` check the index inline, and an array that is not shared is changed without a call |
| `trees` | builds and walks complete binary trees | faster than Rust: freed cells go on a free list for their size and are reused, against a general-purpose `malloc`, and a leaf is a static object. The overflow checks of `depth - 1` and the two `+` of `count` cost a fifth (when that was measured, 87 ms without them against 102 ms): `depth == 0` says nothing of a `depth` below it, and a count has no bound the compiler sees, so they stay; those of the loops' counters in `main` are proved away |
| `maps` | inserts and lookups in a `Map[Int, Int]` | a hash table written in Ayu against `HashMap`; a map that is not shared is updated in place, and a lookup counts no reference |
| `strings` | interpolation, concatenation, `split`, `len` | `line = line + ...` adds to the line where it is (SPEC §9), as the Rust version writes into one buffer, and the parts of `"w${n},"` go in one by one; the number is a string of its own first, where Rust writes it straight into the buffer |
| `words` | words built, joined, split again and counted in a `Map` with `String` keys | text and a map together, as a program that reads input does |
| `results` | `?` through three layers of functions that return a `Result`, an `Err` once in a thousand | a `Result` is returned as its tag and fields, with no cell (SPEC §9), as Rust returns it in registers; the three functions are expanded in place where they are called (SPEC §12.7), as Rust's compiler expands them; what is left is the divisions and the checked arithmetic. The `Ok` path of `?` is the same code with error provenance as without (SPEC §5) |
| `sha256` | `std/hash`'s SHA-256, written in Ayu, of a megabyte four times (the buffer is built first, a byte at a time) | bit operations on 32-bit words kept in the 64-bit `Int`, against the same rounds on `u32` in Rust with no instructions of the processor's own for SHA: each sum wraps and is masked back to 32 bits, a rotation is two shifts of the word doubled into both halves, and each word of the input is four reads of `Bytes` |

Trace points cost even when they are off (`fib` takes 180 ms with them), so `ayu run`
leaves them out unless it traces; `ayu build` keeps them, and `--trace` measures that.

### Tracing turned off by the program

A program can turn its tracing off and on while it runs (`set_tracing`, SPEC §12.7). Off,
each trace point stays in and armed, and reads a word of memory and branches past the call
to the host. A loop of calls of `fn tiny(n: Int) -> Int = n + 1`, each call one span, in
nanoseconds per call (the best of 5 rounds of 20 million calls, 200,000 when spans are
kept; release builds on an arm64 laptop, the mean of three runs, which agreed within
0.1 ns, and within 2 ns when spans are kept):

| how it runs | ns per call |
| --- | --- |
| no trace points (`ayu run`, not tracing) | 0.70 |
| trace points, the host not tracing (`ayu build --exe`, no OTLP endpoint) | 1.70 |
| trace points, the host tracing, the program turned it off | 1.75 |
| trace points, spans kept (`ayu run --trace`) | 42.8 |

Before the switch existed, the second row was 1.73 and the last 41.7 (on the same machine,
in turn): turned off costs a load and a branch more than a host that does not trace
(0.05 ns a call). A kept span costs about 1 ns more (two atomic loads in the host), within
the 2 ns its runs spread over.

## Other languages

[other/](other) has the same programs in Go ([other/go](other/go)) and MoonBit
([other/moonbit](other/moonbit)), and a script that runs them all and checks that every one returns Ayu's number:

```sh
python3 bench/other/compare.py              # uses `go`, `moon` and `wasmtime`; one that is missing is left out
python3 bench/other/compare.py --runs 15 maps words
```

Neither is part of `ayu-bench` or of CI, so building Ayu needs neither toolchain. On the
same laptop (one run with `--runs 15`; Go 1.26, moon 0.1.20260629; `arrays` and `sha256`
are in Ayu and Rust only):

| benchmark | ayu | rust | go | moonbit wasm-gc | moonbit native |
| --- | ---: | ---: | ---: | ---: | ---: |
| `fib` | 86.8 ms | 56.5 ms | 82.5 ms | 97.2 ms | 61.3 ms |
| `collatz` | 161.9 ms | 93.6 ms | 146.4 ms | 147.0 ms | 98.1 ms |
| `lists` | 74.0 ms | 1.5 ms | 3.9 ms | 7.9 ms | 2.3 ms |
| `sieve` | 9.0 ms | 4.2 ms | 3.6 ms | 7.9 ms | 4.0 ms |
| `trees` | 80.5 ms | 236.1 ms | 127.9 ms | 81.3 ms | 93.1 ms |
| `maps` | 5.9 ms | 3.1 ms | 3.1 ms | 3.6 ms | 3.8 ms |
| `strings` | 5.5 ms | 3.2 ms | 3.5 ms | 5.2 ms | 5.5 ms |
| `words` | 7.2 ms | 2.9 ms | 2.9 ms | 6.5 ms | 5.0 ms |
| `results` | 4.7 ms | 1.2 ms | 3.6 ms | 10.2 ms | 1.1 ms |

- The point is to compare, so each version, the Rust one too, is written to be fast in
  its language with what its standard library has: buffers given their size, numbers
  written straight into the text being built, no list made only to be counted. A faster
  way to write one of them is a welcome change.
- Every time is the median of the program's own runs, so starting a process or a virtual
  machine is not in it.
- `moonbit wasm-gc` is the nearest to Ayu: a Wasm module too, but one that uses Wasm's
  garbage collector, run by `moon run` (V8) where Ayu's is run by Wasmtime. `moonbit
  native` is MoonBit's C backend.
- `lists` is an array in the other languages, as in Rust. `maps` and `words` use each
  language's built-in map, a hash table in all of them; `words` lists the words in
  order, which Ayu's `Map` does when it is walked and the others do by sorting.
- `results` is `(value, error)` in Go and a function that `raise`s in MoonBit (a
  `Result` returned by hand is slower there).

### On the same engine

The table above compares Ayu on Wasmtime with other compilers and other engines at once.
With the `wasmtime` command installed, the script prints a second table: the same
programs compiled to Wasm and run by Wasmtime, as `ayu run` runs Ayu's. Rust is built for
`wasm32-wasip1` ([other/rust](other/rust), the functions of `src/native.rs`), Go with
`GOOS=wasip1`, and MoonBit for its `wasm` target, which like Ayu keeps its objects in
linear memory and counts references. The `wasmtime` command, `--runs 15`:

| benchmark | ayu | rust | go | moonbit |
| --- | ---: | ---: | ---: | ---: |
| `fib` | 86.8 ms | 96.2 ms | 346.0 ms | 124.3 ms |
| `collatz` | 161.9 ms | 166.7 ms | 174.8 ms | 164.1 ms |
| `lists` | 74.0 ms | 1.9 ms | 5.7 ms | 3.6 ms |
| `sieve` | 9.0 ms | 4.1 ms | 6.3 ms | 10.3 ms |
| `trees` | 80.5 ms | 323.7 ms | 749.2 ms | 229.9 ms |
| `maps` | 5.9 ms | 3.1 ms | 5.9 ms | 6.5 ms |
| `strings` | 5.5 ms | 5.6 ms | 6.3 ms | 20.4 ms |
| `words` | 7.2 ms | 3.7 ms | 9.1 ms | 14.2 ms |
| `results` | 4.7 ms | 1.8 ms | 9.5 ms | 7.1 ms |

- `collatz` is the same in all four, and `fib` in Ayu is what Rust's is: for loops and
  calls the engine decides.
- `trees` is where Ayu's allocator shows: a free list for each size, in the module,
  against the general allocators that Rust's and MoonBit's modules carry and Go's
  garbage collector.
- `lists`, `maps` and `results` are behind Rust on the same engine too, so those are
  Ayu's own: its lists and maps, and the code it generates for them (`maps` is level with Go and ahead of MoonBit here, and `words` ahead of both). `strings`
  is level with Rust's here, and it and `results` are ahead of Go's, where natively Go
  is 1.3x to 1.6x ahead: that distance is the engine's.

## Tasks and channels

[concurrent/tasks.ayu](concurrent/tasks.ayu) has four workloads on `spawn` and channels,
and [concurrent/go](concurrent/go) the same with goroutines:

```sh
python3 bench/concurrent/compare.py   # `ayu run` on greent and on OS threads, and Go
```

On the same laptop (18 cores), the medians of 15 timings (three runs of each program,
which times each workload five times itself), `ayu run` with greent-wasmtime at `98e50a9` next to
Go 1.26:

| workload | `ayu run` (greent) | go | ayu next to go |
| --- | ---: | ---: | --- |
| `pingpong` | 2.6 ms | 2.6 ms | the same |
| `spawn` | 7.8 ms | 2.6 ms | 3.0x slower |
| `pipeline` | 9.5 ms | 9.4 ms | the same |
| `parallel` | 25.0 ms | 19.9 ms | 1.3x slower |

- A channel is where Go is: a send writes nothing that other sends wait for unless a
  `select` is asleep, what `send` and `recv` give is taken apart without a cell (SPEC
  §9), and greent leaves a woken task to the worker that woke it for a moment.
- `spawn` is the host's: a task is a guest thread, with an instance of the module of
  its own, where a goroutine is a few kilobytes of the program's own.
- `parallel` is `fib` again (1.4x slower than Rust above, where Go is 1.5x).

What each step gave when it was made is under [History](#history-of-the-task-workloads).

## Comparing two versions of the compiler

A change to the compiler is measured against the compiler before it, not only against
Rust:

```sh
cargo run --release -p ayu-bench -- --save /tmp/before     # before the change (or on main)
# ... change the compiler ...
cargo run --release -p ayu-bench -- --compare /tmp/before  # after it
```

`--save` writes the Wasm module of each program into the directory. `--compare` builds
each program again and runs the saved module and the new one in turn (`--runs` times
each, 5 by default), so that whatever else the machine is doing falls on both. Its output looks like this:

```
benchmark      before      after   change      bytes   change
fib          125.3 ms   125.5 ms    +0.1%        419       +0  the same module
trees         89.0 ms    83.3 ms    -6.4%       1073      +38
maps          33.1 ms    33.0 ms    -0.3%       4310      +12  within the runs' spread
```

- `the same module`: the compiler's output did not change, so the difference is the
  machine's. It shows how much to trust the other rows.
- `within the runs' spread`: the difference is smaller than the runs of one module
  differ among themselves (half the range of their middle half).
- `bytes` is the size of the new module and how it changed.
- It fails if the two modules return different numbers.

It compares what the compiler generates, on the runtime of the `ayu-bench` that runs it:
a change to the runtime itself needs two builds of `ayu-bench` run in turn.

To see where a program spends its time, `ayu run prog.ayu --perf-map` writes the map a
sampling profiler needs to name the functions of the module, the runtime's helpers
(`ayu.alloc`, `ayu.drop[T]`, ...) included.

## History of the task workloads

What each step gave when it was made; the numbers now are under [Tasks and channels](#tasks-and-channels).

`ayu run` runs these on [greent](https://github.com/azihsoyn/greent-wasmtime), embedded,
with a worker for each core (SPEC §8.4); `AYU_RUNTIME=threads` gives each task an OS
thread, as `ayu run` did before. Medians of 25 (five runs of the program, each run five
times), on the same laptop (18 cores) with other work running (a load average of 7 to 44),
greent at `c4d34d2`; `parallel` needs free cores, so take it least of all:

| workload | `ayu run` before (OS threads) | `ayu run` (greent) | `AYU_RUNTIME=threads` |
| --- | ---: | ---: | ---: |
| `pingpong` | 732.6 ms | 22.5 ms | 729.1 ms |
| `spawn` | 209.2 ms | 9.6 ms | 206.8 ms |
| `pipeline` | 135.1 ms | 47.7 ms | 135.3 ms |
| `parallel` | 160.2 ms | 159.3 ms | 161.3 ms |

An executable (`ayu build --exe`, on `ayu-runner` in the `runner` profile) runs them on
greent too, from code compiled ahead of time. Medians of 25 as above, on the same laptop
(a load average of 6 to 39, partly from the runs on OS threads, which start hundreds of
threads), greent at `ccb2381`:

| workload | executable before (OS threads) | executable (greent) | `AYU_RUNTIME=threads` |
| --- | ---: | ---: | ---: |
| `pingpong` | 702.1 ms | 24.1 ms | 727.3 ms |
| `spawn` | 196.0 ms | 10.7 ms | 198.4 ms |
| `pipeline` | 147.2 ms | 60.4 ms | 146.9 ms |
| `parallel` | 45.8 ms | 45.0 ms | 46.4 ms |

Earlier, on the same laptop at rest (18 cores; medians of 20, each timed by the program
itself; Go 1.26), before greent was part of `ayu run`.
The two `greent` columns are the same module, built with `ayu build --no-trace`, run by
[greent](https://github.com/azihsoyn/greent-wasmtime) (commit `9038fab`) as a command, which
schedules guest threads as fibers on a few threads of the operating system, with 1 and
with 18 of them (`greent --workers N tasks.wasm`):

| workload | | `ayu run`, OS threads | greent, 1 | greent, 18 | go |
| --- | --- | ---: | ---: | ---: | ---: |
| `pingpong` | 100 pairs of tasks, 1,000 round trips each over unbuffered channels | 856.8 ms | 132.1 ms | 119.1 ms | 4.2 ms |
| `spawn` | start and join 10,000 tasks | 208.5 ms | 79.7 ms | 17.6 ms | 2.4 ms |
| `pipeline` | 200,000 numbers through a channel of 64 to 4 workers | 174.9 ms | 14.2 ms | 50.9 ms | 9.3 ms |
| `parallel` | `fib(35)` in 8 tasks | 43.7 ms | 237.4 ms | 31.0 ms | 19.9 ms |

- `ayu run` was Wasmtime alone, where a task is a thread of the operating system:
  starting and joining one takes about 20 µs here, and a send that has to wait goes
  through the kernel to wake the other thread. Ayu leaves scheduling to the host (SPEC
  §8), so on greent the same module is 7 times faster at `pingpong` and 12 times at
  `spawn`. Embedded in `ayu run` at greent's `c4d34d2`, as above, it is about 30 times
  faster at `pingpong` and 20 times at `spawn` than OS threads.
- A goroutine is still far cheaper: Go's scheduler is part of the program and knows its
  channels, where greent sees only threads that wait on a word of memory and wake each
  other, and gives every guest thread an instance of the module.
- `pipeline` is fastest on one worker, where no thread has to be woken on another core,
  and `parallel` needs the cores: one worker runs the eight tasks in turn.
- `parallel` under `ayu run` is 2.2 times Go's, where `fib` alone is 1.5 times: a
  program with threads is compiled there with a check at each call and loop that lets
  the runner stop them. greent stops threads with a signal instead, and is at 1.6.
  Embedded in `ayu run`, greent preempts with a signal as well.
