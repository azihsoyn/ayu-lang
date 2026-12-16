---
date: 2026-12-17
---
# How Ayu leaves proved checks out of WebAssembly

Ayu checks every contract, overflow and array index at run time, and leaves out the ones Z3 proves. Here is what that does to a binary search, down to the WebAssembly.

## What Ayu checks at run time

An Ayu program checks a lot while it runs:

- a function's `requires` when it is called, and its `ensures` when it returns;
- each `assert`, and a loop's `invariant` and `decreases` on every pass;
- `+`, `-` and `*` on `Int`, which stop the program on overflow instead of wrapping;
- the index of every `at` and `set` on an array.

A failed check stops the program with a message that names the clause, and who broke it. That is the default, because a wrong answer that looks right is worse than a stop. But each check is a comparison and a branch, and they add up. So the compiler tries to prove them, and leaves out what it proves.

## A binary search

```ayu run
// The index of `target` in the sorted `xs`, or -1.
fn find(xs: Array[Int], target: Int) -> Int
  ensures result == -1 || (0 <= result && result < xs.len())
{
  var lo = 0
  var hi = xs.len()
  while lo < hi
    invariant 0 <= lo && lo <= hi && hi <= xs.len()
    decreases hi - lo
  {
    let mid = (lo + hi) / 2
    let x = xs.at(mid)
    if x == target {
      return mid
    }
    if x < target {
      lo = mid + 1
    } else {
      hi = mid
    }
  }
  -1
}

pub fn main() with Stdio {
  let xs = [1, 3, 5, 7, 9, 11]
  print("${find(xs, 7)} ${find(xs, 4)}")
}
```

```output
3 -1
```

`(lo + hi) / 2` is a well-known place for an overflow. With 32-bit integers, `lo + hi` overflows on an array of about a billion elements or more, and many binary searches were written that way (see ["Nearly All Binary Searches and Mergesorts are Broken"](https://research.google/blog/extra-extra-read-all-about-it-nearly-all-binary-searches-and-mergesorts-are-broken/), Google Research blog, 2006). In Ayu, `Int` is 64-bit, an array has at most 2^28 elements, and an overflow would stop the program rather than give a negative index.

## Proving it

`ayu check --verify` hands each check to Z3 as a goal:

```console
$ ayu check --verify search.ayu
search.ayu:3:3: proved: ensures result == -1 || (0 <= result && result < xs.len()) (find)
search.ayu:8:5: proved: invariant 0 <= lo && lo <= hi && hi <= xs.len(): on entry (find)
search.ayu:8:5: proved: invariant 0 <= lo && lo <= hi && hi <= xs.len(): kept by each pass (find)
search.ayu:9:5: proved: decreases hi - lo: at least 0 (find)
search.ayu:9:5: proved: decreases hi - lo: goes down (find)
search.ayu:12:15: proved: 'at' requires 0 <= index < len() (find)
proved: 6 operation(s) do not overflow
search.ayu: ok
```

The `ensures` holds, the loop keeps its invariant, the loop ends, `xs.at(mid)` stays inside the array, and no arithmetic overflows.

Here the `invariant` and `decreases` lines are not even needed. Without them, the verifier still proves the `ensures` and the index, because it infers what it needs about `lo` and `hi`. Harder loops still need you to write the invariant.

## When it cannot prove

Add `+ 1`, and the search is wrong: `(lo + hi + 1) / 2` rounds up, so when `lo` is `hi - 1`, `mid` is `hi`, one past the end.

```console
$ ayu check --verify search.ayu
search.ayu:3:3: proved: ensures result == -1 || (0 <= result && result < xs.len()) (find)
search.ayu:12:15: might fail: 'at' requires 0 <= index < len() (find), e.g. when xs = an array of 11798 elements, target = 0
...
error: 1 contract goal(s) might not hold
```

The verifier says which check might fail and gives an input for which it does (here, with no `requires` that the array is sorted, Z3 chose an unsorted one). That check stays in every build. On `[1, 3, 5, 7, 9]` with a target of 10, the program stops instead of reading past the array:

```console
$ ayu run search.ayu
error: precondition failed at 12:15: 'at' requires 0 <= index < len(); the caller passed arguments that break it
```

## What `--verify` leaves out

`ayu build --verify` proves the program the same way, then builds it without the checks it proved:

```console
$ ayu build search.ayu --verify
verify: 4 of 4 contract check(s) and 3 overflow check(s) proved and left out (`ayu check --verify search.ayu` lists the rest)
```

The rules are careful about what a proof leans on:

- A function loses its checks only when all of its goals are proved. A proof can use the function's `requires`, the contracts of what it calls, and the fact that nothing overflows. So if one goal is not proved, the function keeps all of its checks.
- A `requires` is left out only when every call proves it. A function the host can call (an export) keeps it, since the host may pass anything. So does a function called from code the verifier does not check, such as a closure.
- A proved overflow check turns `+` into its wrapping form, which gives the same result when nothing overflows.
- A proved index check reads the array's slot with no comparison.

Here is `find`'s bounds check in the plain build, in the WebAssembly text format. It compares `mid` with the array's length, and traps if it is out of range:

```text
local.get 4        ;; mid
local.get 3
i32.load           ;; the array's length
i64.extend_i32_u
i64.ge_u
if
  i32.const 167    ;; which check failed
  global.set 1
  unreachable
end
```

With `--verify`, the loop goes straight to the load:

```text
local.get 0
local.set 2
local.get 2
local.get 3        ;; mid
i32.wrap_i64
i32.const 3
i32.shl
i32.add
i64.load offset=8  ;; xs.at(mid)
```

The invariant and `decreases` checks go the same way, and so does the `ensures` check that the plain build runs on each return. The loop's body goes from 94 instructions to 46, and the whole module from 3,377 bytes to 2,842.

The three overflow checks it counts were not in the plain build either. Some checks never need Z3: in every build, the compiler follows the range each `Int` can be in, from literals, `len()` and the conditions of `if` and `while`. So it already knew that `lo + hi`, `mid + 1` and `hi - lo` cannot overflow here. Z3 proves them too, and that is what the count says.

Does it make the program faster? Here is a program that searches a 1,000-element array 40 million times:

```ayu
fn find(xs: Array[Int], target: Int) -> Int
  ensures result == -1 || (0 <= result && result < xs.len())
{
  var lo = 0
  var hi = xs.len()
  while lo < hi
    invariant 0 <= lo && lo <= hi && hi <= xs.len()
    decreases hi - lo
  {
    let mid = (lo + hi) / 2
    let x = xs.at(mid)
    if x == target {
      return mid
    }
    if x < target {
      lo = mid + 1
    } else {
      hi = mid
    }
  }
  -1
}

pub fn main() with Stdio {
  var ys = Array.new().push(0)
  var i = 1
  while i < 1000 {
    ys = ys.push(i * 2)
    i = i + 1
  }
  var found = 0
  var round = 0
  while round < 20000 {
    var t = 0
    while t < 2000 {
      if find(ys, t) >= 0 {
        found = found + 1
      }
      t = t + 1
    }
    round = round + 1
  }
  print("${found}")
}
```

Built as an executable (`ayu build --exe --release`) on an Apple Silicon Mac, it took 0.45 seconds without `--verify` and 0.32 seconds with it (the median of six runs each).

Most of that is the loop's `invariant` and `decreases`, which a plain build checks on every pass. Without those two lines, the plain build took 0.34 seconds and the `--verify` build 0.30, the difference being the index check and the `ensures`. So the clauses you write to help the prover cost time at run time, until it proves them. This is a small program on one machine, so take the numbers as a sign, not a benchmark.

## The standard library

Your own code loses its proved checks only with `--verify`, which needs Z3. The standard library loses them in every build, with no solver at all.

The proofs are made once, and kept beside each package's sources in a file named `ayu.proofs`:

```toml
# The checks of std/gzip that the verifier proves, which every build leaves out (SPEC §13.10).
# Written by `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`; do not edit.
solver = "Z3 5.4.1"
hash = "9ac16d672a1793f1"
```

Below it, after the list of prelude functions the package calls, comes one line for each proved check:

```toml
proved = [
  { fn = "std/gzip:backwards", kind = "invariant", nth = 0, check = "0 <= k && k <= n && 0 <= out && out < 1.shift_left(k)" },
]
```

The hash covers what the proofs rest on: the package's files, the packages it imports, and the parts of the prelude it calls. If any of them changes, the hash no longer matches, and the package keeps all of its checks until the proofs are made again. An edit can make the file stale, but never wrong. After each change lands, CI proves the stale packages again and opens a pull request with the new files.

As of 17 December 2026, the 25 standard packages list 1,914 proved checks. `std/gzip` alone has 433 of them: 210 overflow checks, 136 `requires` (array indexes among them), 60 loop invariants, 15 `ensures` and 12 shifts. Without them, inflating gzip data takes about 11 times fewer instructions, as [the first article](introducing-ayu.html) measured.

## What you are trusting

Leaving out a proved check trusts the proof.

- **Z3, and the way Ayu turns code into goals.** A bug in either could remove a check that was needed.
- **The prelude's contracts.** The verifier assumes what the prelude says of its functions, for example that `xs.map(f)` keeps the length. CI runs those contracts as checks, on each function's edge cases.
- **Index checks, with `--verify`.** If a proof were wrong, a read could land on the wrong slot. It would still be inside the module's own memory, since WebAssembly bounds every load and store itself.

A plain build keeps every check of your own code, so leaving them out is your choice. What the verifier cannot prove stays in, so proving more makes a program faster, never less checked.

## Try it

Ayu is pre-alpha, and its syntax will change. The [tour](https://ayu-lang.org/tour/01-hello.html) runs in the browser, and [SPEC §7](https://ayu-lang.org/spec/07-contracts-and-proofs.html) has the details. The code is at <https://github.com/azihsoyn/ayu-lang>, and `ayu check --verify` needs Z3 (the repository pins 5.4.1).
