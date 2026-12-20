// The readiness check (SPEC §12.7) in the modules that the compiler written
// in Ayu makes: the host calls it beside `main`, as in the Rust compiler's.
// (One test: which run has a check is the process's.)
mod common;
use common::*;
use std::time::{Duration, Instant};

const CHECKED: &str = r#"
fn state(n: Int) -> String = "waits for ${n} more"

@health(ready)
fn warmed() -> Result[(), String] = BODY

pub fn main() -> Int with Clock {
  let _ = sleep(Duration.ms(1500))
  3
}
"#;

/// What the check gives while `main` runs, asked twice.
fn asked(wasm: Vec<u8>) -> Vec<Result<(), String>> {
    ayu::runtime::enable_ready_checks();
    let main = std::thread::spawn(move || run(&wasm, "main", &[], false).unwrap().0);
    let start = Instant::now();
    while !ayu::runtime::has_ready_check() {
        assert!(start.elapsed() < Duration::from_secs(20), "no check");
        std::thread::sleep(Duration::from_millis(5));
    }
    let given = (0..2)
        .map(|_| ayu::runtime::call_ready_check().expect("main still runs"))
        .collect();
    assert_eq!(main.join().unwrap(), Some(3));
    given
}

#[test]
fn readiness_checks_agree() {
    for (name, body, ready) in [
        ("ready", "Ok(())", true),
        ("not-ready", "Err(state(2))", false),
        ("ready-fails", "{ assert_eq(1, 2); Ok(()) }", false),
    ] {
        let src = CHECKED.replace("BODY", body);
        let made = by_selfhost(name, &src);
        wasmparser::validate(&made).expect("generated module must validate");
        let (got, want) = (asked(made), asked(wasm(&src)));
        assert_eq!(want[0].is_ok(), ready, "{want:?}");
        assert_eq!(got, want, "{name}");
    }
}
