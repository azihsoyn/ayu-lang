//! `rsa_sign_sha256` and `rsa_verify_sha256` (SPEC §6.1, "Signatures"):
//! RS256, computed by the host (`ayu:crypto`), with no capability.

use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};
use ayu::{compile, runtime::run};

fn lines(src: &str) -> Vec<String> {
    let wasm = compile(src).unwrap_or_else(|e| panic!("compile error: {e}"));
    run(&wasm, "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect()
}

fn array(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(|b| b.to_string()).collect();
    format!("[{}]", items.join(", "))
}

/// A signature made in Ayu is the one aws-lc makes, and verifies; a
/// changed message, signature or key does not. The function that signs
/// needs no capability.
#[test]
fn signs_and_verifies_rs256() {
    let pair = RsaKeyPair::generate(KeySize::Rsa2048).unwrap();
    let pkcs8: Pkcs8V1Der = pair.as_der().unwrap();
    let public = pair.public_key().as_ref().to_vec();
    let mut want = vec![0; pair.public_modulus_len()];
    pair.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        b"header.payload",
        &mut want,
    )
    .unwrap();
    let src = format!(
        r#"
fn of(xs: Array[Int]) -> Bytes {{
  var b = Bytes.new()
  for x in xs {{ b = b.push(x) }}
  b
}}

// Pure: no `with`.
fn signed(key: Secret[Bytes], message: Bytes) -> Result[Bytes, String] = rsa_sign_sha256(key, message)

pub fn main() with Stdio {{
  let key = Secret.new(of({key}))
  let public = of({public})
  let message = "header.payload".to_bytes()
  match signed(key, message) {{
    Ok(sig) => {{
      print("${{sig.to_list()}}")
      print("${{rsa_verify_sha256(public, message, sig)}}")
      print("${{rsa_verify_sha256(public, "header.payloae".to_bytes(), sig)}}")
      print("${{rsa_verify_sha256(public, message, sig.set(7, sig.at(7).bit_xor(1)))}}")
      print("${{rsa_verify_sha256(message, message, sig)}}")
    }}
    Err(e) => print(e)
  }}
  match rsa_sign_sha256(Secret.new("not a key".to_bytes()), message) {{
    Ok(_) => print("signed with no key")
    Err(e) => print(e)
  }}
}}
"#,
        key = array(pkcs8.as_ref()),
        public = array(&public),
    );
    let out = lines(&src);
    assert_eq!(out[0], array(&want));
    assert_eq!(out[1..5], ["true", "false", "false", "false"]);
    assert_eq!(
        out[5],
        "the key is not an RSA private key in PKCS#8 or PKCS#1 DER, or is shorter than 2048 bits"
    );
}

/// `rsa_sign` itself is the prelude's: a program signs with a `Secret`.
#[test]
fn the_raw_signer_is_the_preludes() {
    let err =
        ayu::check("pub fn main() {\n  let n = rsa_sign(\"k\".to_bytes(), \"m\".to_bytes())\n}\n")
            .err()
            .expect("an error");
    assert!(
        err.to_string().contains("'rsa_sign' is the prelude's"),
        "{err}"
    );
}

/// A page has no RSA: it builds, a signature does not verify, and signing
/// fails with a reason (SPEC §6.1, "Signatures").
#[test]
fn a_page_runs_without_rsa() {
    let dir = std::env::temp_dir().join(format!("ayu-rsa-web-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("app.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio {
  let b = "x".to_bytes()
  print("${rsa_verify_sha256(b, b, b)}")
  match rsa_sign_sha256(Secret.new(b), b) {
    Ok(_) => print("signed")
    Err(e) => print(e)
  }
}
"#,
    )
    .unwrap();
    let out = dir.join("site");
    let built = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["build", program.to_str().unwrap(), "--target", "web", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the page");
        return;
    }
    std::fs::write(
        out.join("run.mjs"),
        r#"
import { run } from "./ayu.js";
import { readFileSync } from "node:fs";
const lines = [];
await run(readFileSync(new URL("./app.wasm", import.meta.url)), { print: (t) => lines.push(t) });
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("run.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        node.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(stdout.trim(), "false\nRSA is not available in the browser");
}

/// A program that spawns runs on greent's threads, whose instances link
/// `ayu:crypto` as a single-threaded run's do: a task verifies.
#[test]
fn a_spawned_task_verifies() {
    let dir = std::env::temp_dir().join(format!("ayu-rsa-spawn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("app.ayu");
    std::fs::write(
        &program,
        r#"
fn work() -> Bool = rsa_verify_sha256(Bytes.new(), Bytes.new(), Bytes.new())

pub fn main() with Spawn, Stdio {
  let t = spawn work()
  print("${t.join()}")
}
"#,
    )
    .unwrap();
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", program.to_str().unwrap()])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "Ok(false)");
}
