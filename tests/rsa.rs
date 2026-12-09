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
      print("${{sig}}")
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
