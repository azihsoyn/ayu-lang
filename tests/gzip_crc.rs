//! std/gzip's CRC-32 is the host's (`crc32_update`, `ayu:crypto`, SPEC
//! §6.1): the check values of the CRC-32 that gzip, zip and PNG use, a
//! range clamped to the bytes there are, and the same CRC however the data
//! is split. Only the standard packages call it.
mod common;
use common::*;

const SRC: &str = r#"
import "std/gzip"

fn text(n: Int) -> Bytes {
  var s = ""
  var i = 0
  while i < n {
    s = s + (i * 7919 % 251).to_string()
    i = i + 1
  }
  s.to_bytes()
}

pub fn main() with Stdio {
  print(gzip.crc32("".to_bytes()))
  print(gzip.crc32("a".to_bytes()))
  print(gzip.crc32("123456789".to_bytes()))
  // A writer's CRC is that of all it was given, in whatever pieces.
  let data = text(5000)
  let (w, _) = gzip.writer().write(data.subbytes(0, 1))
  let (w2, _) = w.write(data.subbytes(1, 4097))
  let (w3, _) = w2.write(data.subbytes(4097, data.len()))
  print("${w3.crc32() == gzip.crc32(data)}")
  // And what is read back is checked against it.
  print("${gzip.decompress(gzip.compress(data), limit: 100000) == Ok(data)}")
}
"#;

#[test]
fn the_crc_of_gzip_is_computed_by_the_host() {
    assert!(
        imports(&wasm(SRC)).contains(&pair("ayu:crypto", "crc32_update")),
        "std/gzip does not import crc32_update"
    );
    let out: Vec<String> = printed(SRC).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["0", "3904355907", "3421780262", "true", "true"]);
}

#[test]
fn only_the_standard_packages_call_crc32_update() {
    let e = check_err("pub fn main() -> Int = crc32_update(0, Bytes.new(), 0, 0)");
    assert!(
        e.contains("'crc32_update' is the standard packages'"),
        "{e}"
    );
}
