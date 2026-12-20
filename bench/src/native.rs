//! The benchmarks in idiomatic Rust: the same algorithms, and the same
//! results, as the programs in `programs/`. Inputs pass through
//! `black_box`, so that the compiler cannot compute them ahead of time.

use std::collections::HashMap;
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

/// A linked list as Ayu's `List` is one: a cell for each element, owned by
/// the one before it.
struct Cell {
    value: i64,
    next: Link,
}

type Link = Option<Box<Cell>>;

struct LinkedList(Link);

impl Drop for LinkedList {
    /// Cell by cell: dropping the first would drop the rest by recursion,
    /// 100,000 deep.
    fn drop(&mut self) {
        let mut next = self.0.take();
        while let Some(mut cell) = next {
            next = cell.next.take();
        }
    }
}

/// On linked lists, as the Ayu program is: one made of 100,000 numbers,
/// mapped and filtered (in its own cells, which is what Ayu does with a list
/// nobody else holds), and a reversed copy of the result folded.
pub fn lists() -> i64 {
    let mut total = 0;
    for round in 0..black_box(20) {
        let mut xs = LinkedList(None);
        for value in (0..100_000).rev() {
            xs.0 = Some(Box::new(Cell {
                value,
                next: xs.0.take(),
            }));
        }
        // map
        let mut at = &mut xs.0;
        while let Some(cell) = at {
            cell.value = cell.value * 3 + round;
            at = &mut cell.next;
        }
        // filter
        let mut ys = xs;
        let mut at = &mut ys.0;
        while at.is_some() {
            if at.as_ref().is_some_and(|cell| cell.value % 2 == 0) {
                at = &mut at.as_mut().unwrap().next;
            } else {
                let rest = at.as_mut().and_then(|cell| cell.next.take());
                *at = rest;
            }
        }
        // reverse: a copy, as `ys` is counted afterwards
        let mut reversed = LinkedList(None);
        let mut at = &ys.0;
        while let Some(cell) = at {
            reversed.0 = Some(Box::new(Cell {
                value: cell.value,
                next: reversed.0.take(),
            }));
            at = &cell.next;
        }
        let mut folded = 0;
        let mut at = &reversed.0;
        while let Some(cell) = at {
            folded += cell.value % 1000;
            at = &cell.next;
        }
        let mut len = 0;
        let mut at = &ys.0;
        while let Some(cell) = at {
            len += 1;
            at = &cell.next;
        }
        total += folded + len;
    }
    total
}

/// `lists` with the arrays kept: one built by `push`, one mapped from it,
/// one of what is kept of that, read from the end.
pub fn arrays() -> i64 {
    let mut total = 0;
    for round in 0..black_box(20) {
        let mut xs: Vec<i64> = Vec::new();
        for i in 0..100_000 {
            xs.push(i);
        }
        let mapped: Vec<i64> = xs.iter().map(|x| x * 3 + round).collect();
        let mut ys: Vec<i64> = Vec::new();
        for x in &mapped {
            if x % 2 == 0 {
                ys.push(*x);
            }
        }
        let mut folded = 0;
        let mut j = ys.len();
        while j > 0 {
            j -= 1;
            folded += ys[j] % 1000;
        }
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
    // A leaf is `None`, so that it allocates nothing: nor does Ayu's or Go's.
    struct Node {
        left: Tree,
        right: Tree,
    }
    type Tree = Option<Box<Node>>;
    fn make(depth: i64) -> Tree {
        if depth == 0 {
            None
        } else {
            Some(Box::new(Node {
                left: make(depth - 1),
                right: make(depth - 1),
            }))
        }
    }
    fn count(t: &Tree) -> i64 {
        match t {
            None => 1,
            Some(node) => 1 + count(&node.left) + count(&node.right),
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
    let mut m = HashMap::new();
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
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for w in text.split(' ') {
        *counts.entry(w).or_insert(0) += 1;
    }
    // In key order, as Ayu's map is walked.
    let mut entries: Vec<(&str, i64)> = counts.iter().map(|(k, v)| (*k, *v)).collect();
    entries.sort_unstable();
    let mut report = String::new();
    for (i, (k, v)) in entries.iter().enumerate() {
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

/// SHA-256 as FIPS 180-4 writes it, a block at a time, with no instructions
/// of the processor's own for it: what `std/hash` does in Ayu.
fn sha256_digest(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut s: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let block = |s: &mut [u32; 8], b: &[u8]| {
        let mut w = [0u32; 64];
        for (i, word) in b.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *s;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in s.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *x = x.wrapping_add(y);
        }
    };
    let whole = data.len() - data.len() % 64;
    for b in data[..whole].as_chunks::<64>().0 {
        block(&mut s, b);
    }
    let mut last = data[whole..].to_vec();
    last.push(0x80);
    while last.len() % 64 != 56 {
        last.push(0);
    }
    last.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    for b in last.as_chunks::<64>().0 {
        block(&mut s, b);
    }
    let mut out = [0u8; 32];
    for (i, word) in s.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn sha256() -> i64 {
    let mut data: Vec<u8> = Vec::new();
    let mut x: i64 = 12345;
    for _ in 0..1_000_000 {
        x = (x * 1103515245 + 12345) % 2147483648;
        data.push((x / 65536 % 256) as u8);
    }
    let mut total: i64 = 0;
    for round in 0..4u8 {
        for b in sha256_digest(black_box(&data)) {
            total = (total * 31 + i64::from(b)) % 1_000_000_007;
        }
        data.push(round);
    }
    total
}

pub fn csvcheck() -> i64 {
    fn check(row: &str) -> i64 {
        let fields: Vec<&str> = row.split(',').collect();
        if fields.len() != 4 {
            return -1;
        }
        let id = fields[0].parse::<i64>().ok();
        let age = fields[2].parse::<i64>().ok();
        let email = fields[3];
        match (id, age) {
            (Some(i), Some(a)) => {
                if !(0..=150).contains(&a) {
                    -2
                } else if !email.contains('@') {
                    -3
                } else {
                    i % 1000 + a
                }
            }
            _ => -4,
        }
    }
    let mut rows: Vec<String> = Vec::new();
    let mut x: i64 = black_box(12345);
    for i in 0..100_000 {
        x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
        let email = if x % 7 == 0 {
            format!("user{i}.example.com")
        } else {
            format!("user{i}@example.com")
        };
        let row = if x % 13 == 0 {
            format!("{i},n{},{}", x % 1000, x % 200)
        } else if x % 17 == 0 {
            format!("{i},n{},x{},{email}", x % 1000, x % 200)
        } else {
            format!("{i},n{},{},{email}", x % 1000, x % 200)
        };
        rows.push(row);
    }
    let checked: Vec<i64> = rows.iter().map(|r| check(r)).collect();
    let (mut total, mut errors) = (0i64, 0i64);
    for (position, c) in checked.into_iter().enumerate() {
        if c < 0 {
            errors += 1;
            total += position as i64 * -c;
        } else {
            total += c;
        }
    }
    total * 10 + errors
}

pub fn topk() -> i64 {
    fn best(scores: &[f64]) -> i64 {
        let mut top: Vec<usize> = Vec::with_capacity(11);
        for (i, &s) in scores.iter().enumerate() {
            if top.len() < 10 || s > scores[top[top.len() - 1]] {
                if top.len() == 10 {
                    top.pop();
                }
                top.push(i);
                let mut j = top.len() - 1;
                while j > 0 && scores[top[j - 1]] < s {
                    top[j] = top[j - 1];
                    j -= 1;
                }
                top[j] = i;
            }
        }
        top.iter().fold(0i64, |t, &i| {
            t * 7 + i as i64 + (scores[i] * 1_000_000.0) as i64
        })
    }
    let mut x: i64 = black_box(12345);
    let mut next = || {
        x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
        (x % 2001 - 1000) as f64 / 1000.0
    };
    let vs: Vec<f64> = (0..3_200_000).map(|_| next()).collect();
    let mut total = 0i64;
    for round in 0..8 {
        let q: Vec<f64> = (0..64).map(|_| next()).collect();
        let qn = q.iter().fold(0.0, |acc, c| acc + c * c).sqrt();
        let scores: Vec<f64> = (0..50_000)
            .map(|i| {
                let (mut dot, mut norm) = (0.0f64, 0.0f64);
                for j in 0..64 {
                    let v = vs[i * 64 + j];
                    dot += q[j] * v;
                    norm += v * v;
                }
                dot / (qn * norm.sqrt())
            })
            .collect();
        total += best(&scores) * (round + 1);
    }
    total
}

/// The routes of `routes`: those of the GitHub API that Go's routers are
/// compared on (julienschmidt/go-http-routing-benchmark).
const GITHUB_API: &[(&str, &str)] = &[
    ("GET", "/authorizations"),
    ("GET", "/authorizations/:id"),
    ("POST", "/authorizations"),
    ("DELETE", "/authorizations/:id"),
    ("GET", "/applications/:client_id/tokens/:access_token"),
    ("DELETE", "/applications/:client_id/tokens"),
    ("DELETE", "/applications/:client_id/tokens/:access_token"),
    ("GET", "/events"),
    ("GET", "/repos/:owner/:repo/events"),
    ("GET", "/networks/:owner/:repo/events"),
    ("GET", "/orgs/:org/events"),
    ("GET", "/users/:user/received_events"),
    ("GET", "/users/:user/received_events/public"),
    ("GET", "/users/:user/events"),
    ("GET", "/users/:user/events/public"),
    ("GET", "/users/:user/events/orgs/:org"),
    ("GET", "/feeds"),
    ("GET", "/notifications"),
    ("GET", "/repos/:owner/:repo/notifications"),
    ("PUT", "/notifications"),
    ("PUT", "/repos/:owner/:repo/notifications"),
    ("GET", "/notifications/threads/:id"),
    ("GET", "/notifications/threads/:id/subscription"),
    ("PUT", "/notifications/threads/:id/subscription"),
    ("DELETE", "/notifications/threads/:id/subscription"),
    ("GET", "/repos/:owner/:repo/stargazers"),
    ("GET", "/users/:user/starred"),
    ("GET", "/user/starred"),
    ("GET", "/user/starred/:owner/:repo"),
    ("PUT", "/user/starred/:owner/:repo"),
    ("DELETE", "/user/starred/:owner/:repo"),
    ("GET", "/repos/:owner/:repo/subscribers"),
    ("GET", "/users/:user/subscriptions"),
    ("GET", "/user/subscriptions"),
    ("GET", "/repos/:owner/:repo/subscription"),
    ("PUT", "/repos/:owner/:repo/subscription"),
    ("DELETE", "/repos/:owner/:repo/subscription"),
    ("GET", "/user/subscriptions/:owner/:repo"),
    ("PUT", "/user/subscriptions/:owner/:repo"),
    ("DELETE", "/user/subscriptions/:owner/:repo"),
    ("GET", "/users/:user/gists"),
    ("GET", "/gists"),
    ("GET", "/gists/:id"),
    ("POST", "/gists"),
    ("PUT", "/gists/:id/star"),
    ("DELETE", "/gists/:id/star"),
    ("GET", "/gists/:id/star"),
    ("POST", "/gists/:id/forks"),
    ("DELETE", "/gists/:id"),
    ("GET", "/repos/:owner/:repo/git/blobs/:sha"),
    ("POST", "/repos/:owner/:repo/git/blobs"),
    ("GET", "/repos/:owner/:repo/git/commits/:sha"),
    ("POST", "/repos/:owner/:repo/git/commits"),
    ("GET", "/repos/:owner/:repo/git/refs"),
    ("POST", "/repos/:owner/:repo/git/refs"),
    ("GET", "/repos/:owner/:repo/git/tags/:sha"),
    ("POST", "/repos/:owner/:repo/git/tags"),
    ("GET", "/repos/:owner/:repo/git/trees/:sha"),
    ("POST", "/repos/:owner/:repo/git/trees"),
    ("GET", "/issues"),
    ("GET", "/user/issues"),
    ("GET", "/orgs/:org/issues"),
    ("GET", "/repos/:owner/:repo/issues"),
    ("GET", "/repos/:owner/:repo/issues/:number"),
    ("POST", "/repos/:owner/:repo/issues"),
    ("GET", "/repos/:owner/:repo/assignees"),
    ("GET", "/repos/:owner/:repo/assignees/:assignee"),
    ("GET", "/repos/:owner/:repo/issues/:number/comments"),
    ("POST", "/repos/:owner/:repo/issues/:number/comments"),
    ("GET", "/repos/:owner/:repo/issues/:number/events"),
    ("GET", "/repos/:owner/:repo/labels"),
    ("GET", "/repos/:owner/:repo/labels/:name"),
    ("POST", "/repos/:owner/:repo/labels"),
    ("DELETE", "/repos/:owner/:repo/labels/:name"),
    ("GET", "/repos/:owner/:repo/issues/:number/labels"),
    ("POST", "/repos/:owner/:repo/issues/:number/labels"),
    ("DELETE", "/repos/:owner/:repo/issues/:number/labels/:name"),
    ("PUT", "/repos/:owner/:repo/issues/:number/labels"),
    ("DELETE", "/repos/:owner/:repo/issues/:number/labels"),
    ("GET", "/repos/:owner/:repo/milestones/:number/labels"),
    ("GET", "/repos/:owner/:repo/milestones"),
    ("GET", "/repos/:owner/:repo/milestones/:number"),
    ("POST", "/repos/:owner/:repo/milestones"),
    ("DELETE", "/repos/:owner/:repo/milestones/:number"),
    ("GET", "/emojis"),
    ("GET", "/gitignore/templates"),
    ("GET", "/gitignore/templates/:name"),
    ("POST", "/markdown"),
    ("POST", "/markdown/raw"),
    ("GET", "/meta"),
    ("GET", "/rate_limit"),
    ("GET", "/users/:user/orgs"),
    ("GET", "/user/orgs"),
    ("GET", "/orgs/:org"),
    ("GET", "/orgs/:org/members"),
    ("GET", "/orgs/:org/members/:user"),
    ("DELETE", "/orgs/:org/members/:user"),
    ("GET", "/orgs/:org/public_members"),
    ("GET", "/orgs/:org/public_members/:user"),
    ("PUT", "/orgs/:org/public_members/:user"),
    ("DELETE", "/orgs/:org/public_members/:user"),
    ("GET", "/orgs/:org/teams"),
    ("GET", "/teams/:id"),
    ("POST", "/orgs/:org/teams"),
    ("DELETE", "/teams/:id"),
    ("GET", "/teams/:id/members"),
    ("GET", "/teams/:id/members/:user"),
    ("PUT", "/teams/:id/members/:user"),
    ("DELETE", "/teams/:id/members/:user"),
    ("GET", "/teams/:id/repos"),
    ("GET", "/teams/:id/repos/:owner/:repo"),
    ("PUT", "/teams/:id/repos/:owner/:repo"),
    ("DELETE", "/teams/:id/repos/:owner/:repo"),
    ("GET", "/user/teams"),
    ("GET", "/repos/:owner/:repo/pulls"),
    ("GET", "/repos/:owner/:repo/pulls/:number"),
    ("POST", "/repos/:owner/:repo/pulls"),
    ("GET", "/repos/:owner/:repo/pulls/:number/commits"),
    ("GET", "/repos/:owner/:repo/pulls/:number/files"),
    ("GET", "/repos/:owner/:repo/pulls/:number/merge"),
    ("PUT", "/repos/:owner/:repo/pulls/:number/merge"),
    ("GET", "/repos/:owner/:repo/pulls/:number/comments"),
    ("PUT", "/repos/:owner/:repo/pulls/:number/comments"),
    ("GET", "/user/repos"),
    ("GET", "/users/:user/repos"),
    ("GET", "/orgs/:org/repos"),
    ("GET", "/repositories"),
    ("POST", "/user/repos"),
    ("POST", "/orgs/:org/repos"),
    ("GET", "/repos/:owner/:repo"),
    ("GET", "/repos/:owner/:repo/contributors"),
    ("GET", "/repos/:owner/:repo/languages"),
    ("GET", "/repos/:owner/:repo/teams"),
    ("GET", "/repos/:owner/:repo/tags"),
    ("GET", "/repos/:owner/:repo/branches"),
    ("GET", "/repos/:owner/:repo/branches/:branch"),
    ("DELETE", "/repos/:owner/:repo"),
    ("GET", "/repos/:owner/:repo/collaborators"),
    ("GET", "/repos/:owner/:repo/collaborators/:user"),
    ("PUT", "/repos/:owner/:repo/collaborators/:user"),
    ("DELETE", "/repos/:owner/:repo/collaborators/:user"),
    ("GET", "/repos/:owner/:repo/comments"),
    ("GET", "/repos/:owner/:repo/commits/:sha/comments"),
    ("POST", "/repos/:owner/:repo/commits/:sha/comments"),
    ("GET", "/repos/:owner/:repo/comments/:id"),
    ("DELETE", "/repos/:owner/:repo/comments/:id"),
    ("GET", "/repos/:owner/:repo/commits"),
    ("GET", "/repos/:owner/:repo/commits/:sha"),
    ("GET", "/repos/:owner/:repo/readme"),
    ("GET", "/repos/:owner/:repo/keys"),
    ("GET", "/repos/:owner/:repo/keys/:id"),
    ("POST", "/repos/:owner/:repo/keys"),
    ("DELETE", "/repos/:owner/:repo/keys/:id"),
    ("GET", "/repos/:owner/:repo/downloads"),
    ("GET", "/repos/:owner/:repo/downloads/:id"),
    ("DELETE", "/repos/:owner/:repo/downloads/:id"),
    ("GET", "/repos/:owner/:repo/forks"),
    ("POST", "/repos/:owner/:repo/forks"),
    ("GET", "/repos/:owner/:repo/hooks"),
    ("GET", "/repos/:owner/:repo/hooks/:id"),
    ("POST", "/repos/:owner/:repo/hooks"),
    ("POST", "/repos/:owner/:repo/hooks/:id/tests"),
    ("DELETE", "/repos/:owner/:repo/hooks/:id"),
    ("POST", "/repos/:owner/:repo/merges"),
    ("GET", "/repos/:owner/:repo/releases"),
    ("GET", "/repos/:owner/:repo/releases/:id"),
    ("POST", "/repos/:owner/:repo/releases"),
    ("DELETE", "/repos/:owner/:repo/releases/:id"),
    ("GET", "/repos/:owner/:repo/releases/:id/assets"),
    ("GET", "/repos/:owner/:repo/stats/contributors"),
    ("GET", "/repos/:owner/:repo/stats/commit_activity"),
    ("GET", "/repos/:owner/:repo/stats/code_frequency"),
    ("GET", "/repos/:owner/:repo/stats/participation"),
    ("GET", "/repos/:owner/:repo/stats/punch_card"),
    ("GET", "/repos/:owner/:repo/statuses/:ref"),
    ("POST", "/repos/:owner/:repo/statuses/:ref"),
    ("GET", "/search/repositories"),
    ("GET", "/search/code"),
    ("GET", "/search/issues"),
    ("GET", "/search/users"),
    (
        "GET",
        "/legacy/issues/search/:owner/:repository/:state/:keyword",
    ),
    ("GET", "/legacy/repos/search/:keyword"),
    ("GET", "/legacy/user/search/:keyword"),
    ("GET", "/legacy/user/email/:email"),
    ("GET", "/users/:user"),
    ("GET", "/user"),
    ("GET", "/users"),
    ("GET", "/user/emails"),
    ("POST", "/user/emails"),
    ("DELETE", "/user/emails"),
    ("GET", "/users/:user/followers"),
    ("GET", "/user/followers"),
    ("GET", "/users/:user/following"),
    ("GET", "/user/following"),
    ("GET", "/user/following/:user"),
    ("GET", "/users/:user/following/:target_user"),
    ("PUT", "/user/following/:user"),
    ("DELETE", "/user/following/:user"),
    ("GET", "/users/:user/keys"),
    ("GET", "/user/keys"),
    ("GET", "/user/keys/:id"),
    ("POST", "/user/keys"),
    ("DELETE", "/user/keys/:id"),
];

pub fn routes() -> i64 {
    use std::collections::HashMap;
    #[derive(Default)]
    struct Node {
        fixed: HashMap<&'static str, usize>,
        param: Option<usize>,
        ends: Vec<(&'static str, usize)>,
    }
    // The place the parts from `i` end at, if routes end there: a part that
    // is written out before a name.
    fn walk(tree: &[Node], at: usize, parts: &[&str], i: usize) -> Option<usize> {
        let node = &tree[at];
        if i >= parts.len() {
            return (!node.ends.is_empty()).then_some(at);
        }
        if let Some(&next) = node.fixed.get(parts[i])
            && let Some(found) = walk(tree, next, parts, i + 1)
        {
            return Some(found);
        }
        match node.param {
            Some(next) if !parts[i].is_empty() => walk(tree, next, parts, i + 1),
            _ => None,
        }
    }
    // What the handler is given and what it gives, as `std/http`'s are: a
    // request with the route that answers it, and a response.
    struct Request<'a> {
        #[allow(dead_code)]
        method: &'a str,
        #[allow(dead_code)]
        path: &'a str,
        #[allow(dead_code)]
        pattern: &'a str,
        params: Vec<(&'a str, &'a str)>,
    }
    struct Response {
        status: i64,
        #[allow(dead_code)]
        headers: Vec<(String, String)>,
        #[allow(dead_code)]
        body: Vec<u8>,
    }
    fn seen(req: &Request) -> Response {
        Response {
            status: 200 + req.params.len() as i64,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
    let handle: fn(&Request) -> Response = black_box(seen);
    let table = black_box(GITHUB_API);
    let mut tree = vec![Node::default()];
    let mut shapes: Vec<Vec<&str>> = Vec::new();
    let mut requests: Vec<(&str, String)> = Vec::new();
    for (entry, &(method, path)) in table.iter().enumerate() {
        let parts: Vec<&str> = path.split('/').collect();
        let mut at = 0;
        for &part in &parts[1..] {
            at = if part.starts_with(':') {
                match tree[at].param {
                    Some(next) => next,
                    None => {
                        tree.push(Node::default());
                        let next = tree.len() - 1;
                        tree[at].param = Some(next);
                        next
                    }
                }
            } else {
                match tree[at].fixed.get(part) {
                    Some(&next) => next,
                    None => {
                        tree.push(Node::default());
                        let next = tree.len() - 1;
                        tree[at].fixed.insert(part, next);
                        next
                    }
                }
            };
        }
        tree[at].ends.push((method, entry));
        let asked: Vec<String> = parts
            .iter()
            .map(|p| match p.strip_prefix(':') {
                Some(name) => format!("x{name}"),
                None => p.to_string(),
            })
            .collect();
        requests.push((method, asked.join("/")));
        shapes.push(
            parts
                .iter()
                .map(|p| p.strip_prefix(':').unwrap_or(""))
                .collect(),
        );
    }
    let mut sum = 0i64;
    for _ in 0..200 {
        for (method, path) in &requests {
            let parts: Vec<&str> = path.split('/').collect();
            let Some(at) = walk(&tree, 0, &parts, 1) else {
                continue;
            };
            let Some(&(_, entry)) = tree[at].ends.iter().find(|(m, _)| m == method) else {
                continue;
            };
            let params: Vec<(&str, &str)> = shapes[entry]
                .iter()
                .zip(&parts)
                .filter(|(name, _)| !name.is_empty())
                .map(|(name, part)| (*name, *part))
                .collect();
            let req = Request {
                method,
                path,
                pattern: table[entry].1,
                params,
            };
            sum += black_box(handle(black_box(&req))).status;
        }
    }
    sum
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Order {
    id: i64,
    customer: String,
    status: i64,
    amount: i64,
    day: i64,
}

fn orders(n: i64) -> Vec<Order> {
    let words: Vec<&str> = "pretty large big small tall short long handsome plain quaint clean \
         elegant easy angry crazy helpful mushy odd unsightly adorable table chair house desk car \
         pony cookie burger pizza mouse"
        .split_whitespace()
        .collect();
    let mut x: i64 = black_box(42);
    (0..n)
        .map(|i| {
            x = (x * 1_103_515_245 + 12345) % 2_147_483_648;
            let (a, b) = (words[(x % 30) as usize], words[(x / 30 % 30) as usize]);
            Order {
                id: i,
                customer: format!("{a} {b}"),
                status: x % 4,
                amount: 100 + x % 99900,
                day: x % 365,
            }
        })
        .collect()
}

pub fn json_read() -> i64 {
    let text = serde_json::to_string(&orders(black_box(10_000))).unwrap();
    let mut total = 0;
    for _ in 0..10 {
        match serde_json::from_str::<Vec<Order>>(black_box(&text)) {
            Ok(all) => {
                for o in all {
                    total += o.amount + o.day + o.customer.len() as i64;
                }
            }
            Err(_) => total -= 1,
        }
    }
    total
}

pub fn json_write() -> i64 {
    let all = orders(black_box(10_000));
    let mut total = 0;
    for _ in 0..10 {
        total += serde_json::to_string(black_box(&all)).unwrap().len() as i64;
    }
    total
}

/// `json_value`: the file read into a `serde_json::Value` 20 MB's worth of
/// times over, each time counted as the Ayu program counts it.
pub fn json_value(text: &str) -> i64 {
    fn count(v: &serde_json::Value) -> i64 {
        match v {
            serde_json::Value::String(s) => 1 + s.len() as i64,
            serde_json::Value::Array(xs) => 1 + xs.iter().map(count).sum::<i64>(),
            serde_json::Value::Object(fields) => {
                1 + fields
                    .iter()
                    .map(|(k, x)| k.len() as i64 + count(x))
                    .sum::<i64>()
            }
            _ => 1,
        }
    }
    let rounds = if text.is_empty() {
        1
    } else {
        20_000_000 / text.len() as i64 + 1
    };
    let mut total = 0;
    for _ in 0..rounds {
        match serde_json::from_str::<serde_json::Value>(black_box(text)) {
            Ok(v) => total += count(&v),
            Err(_) => total -= 1,
        }
    }
    total
}
