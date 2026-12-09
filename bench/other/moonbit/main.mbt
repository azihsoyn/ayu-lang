// The benchmarks in idiomatic MoonBit: the same algorithms, and the same
// results, as the programs in ../../programs. Prints `name result ms` for
// each, the median of the runs.
//
//   moon run --release --target wasm-gc . -- [--runs N] [name...]
//   moon run --release --target native . -- [--runs N] [name...]
//   moon build --release --target wasm && wasmtime _build/wasm/release/build/benchmarks.wasm
//
// The clock and the arguments are the host's: host.mbt where `moon run` is
// the host, host_wasi.mbt for the `wasm` target, which any WASI host runs.
//
// Numbers are Int64 where Ayu's Int (64 bits) holds the values computed, and
// Int for indices and sizes.

///|
fn fib_rec(n : Int64) -> Int64 {
  if n < 2 {
    n
  } else {
    fib_rec(n - 1) + fib_rec(n - 2)
  }
}

///|
fn fib() -> Int64 {
  fib_rec(38)
}

///|
fn steps(start : Int64) -> Int64 {
  let mut n = start
  let mut count = 0L
  while n != 1 {
    n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
    count += 1
  }
  count
}

///|
fn collatz() -> Int64 {
  let mut best = 0L
  let mut at = 0L
  for i = 1L; i < 1000000; i = i + 1 {
    let s = steps(i)
    if s > best {
      best = s
      at = i
    }
  }
  at * 1000 + best
}

///|
fn lists() -> Int64 {
  let mut total = 0L
  for round = 0L; round < 20; round = round + 1 {
    let xs : Array[Int64] = Array::makei(100000, i => i.to_int64())
    let ys : Array[Int64] = Array::new(capacity=xs.length())
    for x in xs {
      let y = x * 3 + round
      if y % 2 == 0 {
        ys.push(y)
      }
    }
    let mut folded = 0L
    for i = ys.length() - 1; i >= 0; i = i - 1 {
      folded += ys[i] % 1000
    }
    total += folded + ys.length().to_int64()
  }
  total
}

///|
/// `lists` with the arrays kept: one built by `push`, one mapped from it, one
/// of what is kept of that, read from the end.
fn arrays() -> Int64 {
  let mut total = 0L
  for round = 0L; round < 20; round = round + 1 {
    let xs : Array[Int64] = []
    for i = 0L; i < 100000; i = i + 1 {
      xs.push(i)
    }
    let mapped = xs.map(x => x * 3 + round)
    let ys : Array[Int64] = []
    for x in mapped {
      if x % 2 == 0 {
        ys.push(x)
      }
    }
    let mut folded = 0L
    for j = ys.length() - 1; j >= 0; j = j - 1 {
      folded += ys[j] % 1000
    }
    total += folded + ys.length().to_int64()
  }
  total
}

///|
fn sieve() -> Int64 {
  let n = 2000000
  let composite = FixedArray::make(n + 1, false)
  for i = 2; i * i <= n; i = i + 1 {
    if !composite[i] {
      for j = i * i; j <= n; j = j + i {
        composite[j] = true
      }
    }
  }
  let counts : Array[Int64] = Array::new(capacity=n + 1)
  let mut seen = 0L
  for k, c in composite {
    if k >= 2 && !c {
      seen += 1
    }
    counts.push(seen)
  }
  counts[n] + counts[n / 2] + counts.length().to_int64()
}

///|
enum Tree {
  Leaf
  Node(Tree, Tree)
}

///|
fn make(depth : Int) -> Tree {
  if depth == 0 {
    Leaf
  } else {
    Node(make(depth - 1), make(depth - 1))
  }
}

///|
fn count(t : Tree) -> Int64 {
  match t {
    Leaf => 1
    Node(l, r) => 1 + count(l) + count(r)
  }
}

///|
fn trees() -> Int64 {
  let max = 20
  let long_lived = make(max)
  let mut total = 0L
  for depth = 4; depth <= max; depth = depth + 2 {
    for i = 0; i < 1 << (max - depth); i = i + 1 {
      total += count(make(depth))
    }
  }
  total + count(long_lived)
}

///|
fn maps() -> Int64 {
  let m : @hashmap.HashMap[Int64, Int64] = @hashmap.HashMap([])
  let mut x = 12345L
  for i = 0L; i < 100000; i = i + 1 {
    x = (x * 1103515245 + 12345) % 2147483648
    m[x % 50000] = i
  }
  let mut hits = 0L
  let mut sum = 0L
  for k = 0L; k < 100000; k = k + 1 {
    if m.get(k) is Some(v) {
      hits += 1
      sum += v % 7
    }
  }
  m.length().to_int64() * 1000000 + hits * 10 + sum % 10
}

///|
fn strings() -> Int64 {
  let mut total = 0
  for round = 0; round < 1000; round = round + 1 {
    let line = StringBuilder::new()
    for i = 0; i < 200; i = i + 1 {
      line.write_char('w')
      line.write_object(i * round)
      line.write_char(',')
    }
    let text = line.to_string()
    let mut parts = 0
    let mut lens = 0
    for p in text.split(",") {
      parts += 1
      lens += p.length()
    }
    total += text.length() + parts + lens
  }
  total.to_int64()
}

///|
fn words() -> Int64 {
  let words : Array[String] = Array::new(capacity=50000)
  let mut x = 12345L
  for i = 0; i < 50000; i = i + 1 {
    x = (x * 1103515245 + 12345) % 2147483648
    words.push("w\{x % 2000}")
  }
  words.rev_in_place()
  let text = words.join(" ")
  let counts : @hashmap.HashMap[StringView, Int64] = @hashmap.HashMap([])
  for w in text.split(" ") {
    counts[w] = counts.get_or_default(w, 0) + 1
  }
  // The report lists the words in order, as Ayu's and Rust's maps do.
  let entries = counts.to_array()
  entries.sort_by_key(e => e.0)
  let report = StringBuilder::new()
  for i, e in entries {
    if i > 0 {
      report.write_char(',')
    }
    report.write_view(e.0)
    report.write_char('=')
    report.write_object(e.1)
  }
  let report = report.to_string()
  let mut most = 0L
  for n in counts.values() {
    if n > most {
      most = n
    }
  }
  (text.length() + counts.length() * 1000 + report.length()).to_int64() + most
}

///|
suberror NotADigit

///|
fn digit(d : Int64) -> Int64 raise NotADigit {
  if d >= 0 && d <= 9 {
    d
  } else {
    raise NotADigit
  }
}

///|
fn pair(a : Int64, b : Int64) -> Int64 raise NotADigit {
  let x = digit(a)
  let y = digit(b)
  x * 10 + y
}

///|
fn quad(i : Int64) -> Int64 raise NotADigit {
  let hi = pair(i % 10, i / 10 % 10)
  let last = if i % 1000 == 999 { 10L } else { i / 1000 % 10 }
  let lo = pair(i / 100 % 10, last)
  hi * 100 + lo
}

///|
fn results() -> Int64 {
  let mut total = 0L
  let mut errors = 0L
  for i = 0L; i < 1000000; i = i + 1 {
    try quad(i) catch {
      NotADigit => errors += 1
    } noraise {
      n => total += n
    }
  }
  total * 10 + errors
}

///|
fn main {
  let benches : Array[(String, () -> Int64)] = [
    ("fib", fib),
    ("collatz", collatz),
    ("lists", lists),
    ("arrays", arrays),
    ("sieve", sieve),
    ("trees", trees),
    ("maps", maps),
    ("strings", strings),
    ("words", words),
    ("results", results),
  ]
  let mut runs = 5
  let only : Array[String] = []
  let args = arguments()
  // The program's own name comes first.
  let mut i = 1
  while i < args.length() {
    if args[i] == "--runs" && i + 1 < args.length() {
      i += 1
      runs = try! @string.parse_int(args[i])
    } else {
      only.push(args[i])
    }
    i += 1
  }
  for b in benches {
    let (name, run) = b
    if !only.is_empty() && !only.contains(name) {
      continue
    }
    let times : Array[Double] = []
    let mut result = 0L
    for _ in 0..<runs {
      let start = clock_us()
      result = run()
      times.push(clock_us() - start)
    }
    times.sort()
    let median_us = (times[times.length() / 2] + 0.5).to_int()
    let ms = median_us / 1000
    let frac = (median_us % 1000).to_string().pad_start(3, '0')
    println("\{name} \{result} \{ms}.\{frac}")
  }
}
