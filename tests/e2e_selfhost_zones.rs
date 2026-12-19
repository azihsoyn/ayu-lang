// The time zones in the modules that the compiler written in Ayu makes: the
// same bytes as the Rust compiler's, and the same times.
mod common;
use common::*;

const NAMED: &str = r#"
pub fn main() with Stdio {
  let t = Time.unix(1700000000)
  print("${Zone.named("Asia/Tokyo").at(t)}")
  print("${Zone.named("America/New_York").at(t)}")
  print("${Zone.named("Asia/Calcutta").at(t)}")
}
"#;

const FOUND: &str = r#"
pub fn main() with Stdio {
  let t = Time.unix(1700000000)
  for name in ["Asia/Kolkata", "Asia/Tokio", "Pacific/Apia"] {
    match Zone.find(name) {
      Some(z) => print("${z.at(t)}"),
      None => print("no ${name}"),
    }
  }
}
"#;

/// The zones a module carries: a static `Bytes`, its length before it.
fn zones(module: &[u8]) -> &[u8] {
    let at = module.windows(5).position(|w| w == b"AYTZ\x01").unwrap();
    let len = u32::from_le_bytes(module[at - 8..at - 4].try_into().unwrap());
    &module[at..at + len as usize]
}

#[test]
fn zones_agree() {
    for (name, src) in [("zones-named", NAMED), ("zones-found", FOUND)] {
        let made = by_selfhost(name, src);
        wasmparser::validate(&made).expect("generated module must validate");
        let rust = wasm(src);
        assert!(zones(&made) == zones(&rust), "{name}: other zones");
        let output = |m: &[u8]| format!("{:?}", run(m, "main", &[], false).unwrap().1.output);
        assert_eq!(output(&made), output(&rust), "{name}");
    }
}
