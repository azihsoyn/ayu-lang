//! The JSON benchmarks with serde_json. `ayu-bench` has this file too
//! (bench/src/main.rs), to check Ayu's results against.
use std::hint::black_box;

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

/// `json_parse`: parse the input into a JSON value, then drop it without walking.
pub fn json_parse(text: &str) -> i64 {
    let rounds = if text.is_empty() {
        1
    } else {
        20_000_000 / text.len() as i64 + 1
    };
    let mut total = 0;
    for _ in 0..rounds {
        match serde_json::from_str::<serde_json::Value>(black_box(text)) {
            Ok(v) => {
                black_box(v);
                total += 1;
            }
            Err(_) => total -= 1,
        }
    }
    total
}
