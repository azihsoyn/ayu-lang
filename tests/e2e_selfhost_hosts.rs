// What the modules that the compiler written in Ayu makes ask of the host:
// the same functions, with the same types, as the Rust compiler's.
mod common;
use common::*;

/// What no example asks for.
const REST: &str = r#"
import "std/process"
import "std/signal"

fn texts() -> Result[String, String] with Stdio, Random, Clock {
  let line = read_line().unwrap_or("none")
  let secret = secure_bytes(8)
  Ok("${line} ${stdin_is_terminal()} ${random_int(1, 6)} ${Time.now().as_unix()} ${Instant.now().elapsed() >= Duration.ms(0)} ${secret.expose().len()}")
}

pub fn main() -> Result[(), String] with Stdio, Process, Signal, Random, Clock {
  let out = process.run(process.Command.new("cat", []).stdin("fed".to_bytes()))?
  print("${out.status}")
  let s = signal.listen([signal.Hup])?
  print("got ${s.next()?}")
  print(texts()?)
  Ok(())
}

pub fn stops() with Signal {
  signal.cancel_on_stop()
}
"#;

/// The imports of a module with their types, in the order of their names.
fn asked(wasm: &[u8]) -> Vec<String> {
    let mut types = Vec::new();
    let mut all = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            wasmparser::Payload::TypeSection(r) => {
                types = r.into_iter_err_on_gc_types().map(Result::unwrap).collect();
            }
            wasmparser::Payload::ImportSection(r) => {
                for i in r.into_imports().map(Result::unwrap) {
                    if let wasmparser::TypeRef::Func(t) = i.ty {
                        all.push(format!("{}.{} {}", i.module, i.name, types[t as usize]));
                    }
                }
            }
            _ => {}
        }
    }
    all.sort();
    all
}

/// The examples reach nearly every function of the host between them. Pages
/// also say that the arms for what a program never makes are left out:
/// `counter` starts no download, so it does not ask for `ayu:dom.give`.
#[test]
fn imports_agree() {
    let mut programs = vec![("rest".to_string(), REST.to_string())];
    for name in [
        "auth", "client", "config", "counter", "db", "download", "https", "pieces", "server",
        "spawn", "term", "tracing", "wc",
    ] {
        programs.push((name.to_string(), example(name)));
    }
    let mut reached = std::collections::BTreeSet::new();
    for (name, src) in &programs {
        let made = by_selfhost(name, src);
        wasmparser::validate(&made).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = asked(&wasm_no_trace(src));
        assert_eq!(asked(&made), want, "{name}");
        reached.extend(want);
    }
    println!("{} functions of the host agree", reached.len());
    assert!(reached.len() >= 80, "only {}", reached.len());
}

/// Signatures: the host reads keys, texts and signatures from the module's
/// memory, and writes back what it signs.
#[test]
fn signatures_agree() {
    for name in ["auth", "rsa"] {
        let src = example(name);
        let of = |wasm: &[u8]| run(wasm, "main", &[], false).unwrap().1.output;
        let want = of(&wasm_no_trace(&src));
        assert!(!want.is_empty(), "{name}");
        let made = by_selfhost(&format!("signed-{name}"), &src);
        assert_eq!(of(&made), want, "{name}");
    }
}
