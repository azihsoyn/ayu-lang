//! `ecdsa_p256_verify_sha256` (SPEC §6.1, "Signatures"): ES256, as JWS
//! signs with it. The example is RFC 7515's A.3.
mod common;
use common::*;

// RFC 7515, A.3: the signing input, the public key's x and y, and the
// signature, all base64url as the RFC prints them.
const INPUT: &str = "eyJhbGciOiJFUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
const X: &str = "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU";
const Y: &str = "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0";
const SIG: &str =
    "DtEhU3ljbEg8L38VWAfUAqOyKAM6-Xx-F4GawxaepmXFCgfTjDxw5djxLa8ISlSApmWQxfKTUJqPP3-Kg6NU1Q";

fn program(sig_change: &str) -> String {
    format!(
        r#"import "std/base64"

fn b(s: String) -> Bytes = base64.decode_url(s).unwrap_or(Bytes.new())

pub fn main() with Stdio {{
  let key = Bytes.new().push(4).concat(b("{X}")).concat(b("{Y}"))
  let message = "{INPUT}".to_bytes()
  let sig = b("{SIG}"){sig_change}
  print("${{ecdsa_p256_verify_sha256(key, message, sig)}}")
  print("${{ecdsa_p256_verify_sha256(key, "x".to_bytes(), sig)}}")
  print("${{ecdsa_p256_verify_sha256(key.subbytes(1, 65), message, sig)}}")
  print("${{ecdsa_p256_verify_sha256(key, message, Bytes.new())}}")
  print("${{ecdsa_p256_verify_sha256(Bytes.new(), Bytes.new(), Bytes.new())}}")
}}
"#
    )
}

#[test]
fn rfc_7515_a3_verifies_and_nothing_else_does() {
    let out: Vec<String> = printed(&program(""))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(out, ["true", "false", "false", "false", "false"]);
    let flipped: Vec<String> = printed(&program(".set(0, 1)"))
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(flipped[0], "false");
}

#[test]
fn it_needs_no_capability() {
    // A pure function, as `rsa_verify_sha256`: no `with`, and an import of
    // `ayu:crypto`.
    let wasm = wasm(
        "fn ok(k: Bytes) -> Bool = ecdsa_p256_verify_sha256(k, k, k)\npub fn main() with Stdio { print(\"${ok(Bytes.new())}\") }",
    );
    assert!(
        imports(&wasm).contains(&(
            "ayu:crypto".to_string(),
            "ecdsa_p256_verify_sha256".to_string()
        )),
        "{:?}",
        imports(&wasm)
    );
}
