//! The benchmarks in idiomatic Rust: the same algorithms, and the same
//! results, as the programs in `programs/`. Inputs pass through
//! `black_box`, so that the compiler cannot compute them ahead of time.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::hint::black_box;

pub fn fib() -> i64 {
    fn fib(n: i64) -> i64 {
        if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
    }
    fib(black_box(38))
}

pub fn collatz() -> i64 {
    fn steps(start: i64) -> i64 {
        let mut n = start;
        let mut count = 0;
        while n != 1 {
            n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 };
            count += 1;
        }
        count
    }
    let (mut best, mut at) = (0, 0);
    for i in 1..black_box(1_000_000) {
        let s = steps(i);
        if s > best {
            best = s;
            at = i;
        }
    }
    at * 1000 + best
}

pub fn lists() -> i64 {
    let mut total = 0;
    for round in 0..black_box(20) {
        let xs: Vec<i64> = (0..100_000).collect();
        let ys: Vec<i64> = xs
            .iter()
            .map(|x| x * 3 + round)
            .filter(|x| x % 2 == 0)
            .collect();
        let folded = ys.iter().rev().fold(0, |acc, x| acc + x % 1000);
        total += folded + ys.len() as i64;
    }
    total
}

pub fn sieve() -> i64 {
    let n = black_box(2_000_000usize);
    let mut composite = vec![false; n + 1];
    let mut i = 2;
    while i * i <= n {
        if !composite[i] {
            let mut j = i * i;
            while j <= n {
                composite[j] = true;
                j += i;
            }
        }
        i += 1;
    }
    let mut counts = Vec::with_capacity(n + 1);
    let mut seen = 0i64;
    for (k, c) in composite.iter().enumerate() {
        if k >= 2 && !c {
            seen += 1;
        }
        counts.push(seen);
    }
    counts[n] + counts[n / 2] + counts.len() as i64
}

pub fn trees() -> i64 {
    enum Tree {
        Leaf,
        Node(Box<Tree>, Box<Tree>),
    }
    fn make(depth: i64) -> Tree {
        if depth == 0 {
            Tree::Leaf
        } else {
            Tree::Node(Box::new(make(depth - 1)), Box::new(make(depth - 1)))
        }
    }
    fn count(t: &Tree) -> i64 {
        match t {
            Tree::Leaf => 1,
            Tree::Node(l, r) => 1 + count(l) + count(r),
        }
    }
    let max = black_box(20);
    let long_lived = make(max);
    let mut total = 0;
    let mut depth = 4;
    while depth <= max {
        for _ in 0..1i64 << (max - depth) {
            total += count(&make(depth));
        }
        depth += 2;
    }
    total + count(&long_lived)
}

pub fn maps() -> i64 {
    let mut m = BTreeMap::new();
    let mut x: i64 = black_box(12345);
    for i in 0..100_000 {
        x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
        m.insert(x % 50_000, i);
    }
    let (mut hits, mut sum) = (0, 0);
    for k in 0..100_000 {
        if let Some(v) = m.get(&k) {
            hits += 1;
            sum += v % 7;
        }
    }
    m.len() as i64 * 1_000_000 + hits * 10 + sum % 10
}

pub fn strings() -> i64 {
    let mut total = 0;
    for round in 0..black_box(1000) {
        let mut line = String::new();
        for i in 0..200 {
            write!(line, "w{},", i * round).unwrap();
        }
        let (mut parts, mut lens) = (0, 0);
        for p in line.split(',') {
            parts += 1;
            lens += p.len();
        }
        total += (line.len() + parts + lens) as i64;
    }
    total
}

pub fn words() -> i64 {
    let mut words: Vec<String> = Vec::with_capacity(50_000);
    let mut x: i64 = black_box(12345);
    for _ in 0..50_000 {
        x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
        words.push(format!("w{}", x % 2000));
    }
    words.reverse();
    let text = words.join(" ");
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for w in text.split(' ') {
        *counts.entry(w).or_insert(0) += 1;
    }
    let mut report = String::new();
    for (i, (k, v)) in counts.iter().enumerate() {
        if i > 0 {
            report.push(',');
        }
        write!(report, "{k}={v}").unwrap();
    }
    let most = counts.values().copied().max().unwrap_or(0);
    (text.len() + counts.len() * 1000 + report.len()) as i64 + most
}

pub fn results() -> i64 {
    fn digit(d: i64) -> Result<i64, &'static str> {
        if (0..=9).contains(&d) {
            Ok(d)
        } else {
            Err("not a digit")
        }
    }
    fn pair(a: i64, b: i64) -> Result<i64, &'static str> {
        let x = digit(a)?;
        let y = digit(b)?;
        Ok(x * 10 + y)
    }
    fn quad(i: i64) -> Result<i64, &'static str> {
        let hi = pair(i % 10, i / 10 % 10)?;
        let last = if i % 1000 == 999 { 10 } else { i / 1000 % 10 };
        let lo = pair(i / 100 % 10, last)?;
        Ok(hi * 100 + lo)
    }
    let (mut total, mut errors) = (0, 0);
    for i in 0..black_box(1_000_000) {
        match quad(i) {
            Ok(n) => total += n,
            Err(_) => errors += 1,
        }
    }
    total * 10 + errors
}
