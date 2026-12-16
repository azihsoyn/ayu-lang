// What reading many small DEFLATE entries costs (std/zip reads each entry
// so), counted in instructions. The tables a reader builds run again for
// every entry, and their loop invariants read whole arrays at each pass:
// checked at run time, a thousand entries take about 2.7 billion
// instructions. Proved once and left out (src/std/gzip/ayu.proofs), they take
// about 0.25 billion, 11 times fewer. A large input does not show it. If this fails after
// a change to std/gzip, `AYU_BLESS=1 cargo test --test std_proofs` may be
// all it needs: a package whose list is stale keeps all its checks. So it
// waits while the list is stale, as it is in a pull request that changes
// std/gzip or the prelude, until the bot writes it again on main.
mod common;
use common::*;

const SMALL: &str = r#"
import "std/gzip"

test "a thousand small entries inflate" {
  let packed = gzip.deflate("line 12345\n".to_bytes())
  var k = 0
  while k < 1000 {
    assert_eq(gzip.inflate(packed, limit: 100).map(fn(b: Bytes) -> Int { b.len() }), Ok(11))
    k = k + 1
  }
}
"#;

#[test]
fn small_inflates_stay_within_their_work() {
    let text = std::fs::read_to_string("src/std/gzip/ayu.proofs").unwrap_or_default();
    if ayu::std_proofs::stale(&[("std/gzip", text)])
        .iter()
        .any(|p| p == "std/gzip")
    {
        eprintln!("std/gzip's ayu.proofs is stale: skipped until it is written again");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-gzip-cost-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("small.ayu");
    std::fs::write(&file, SMALL).unwrap();
    // About 250 million today: a fifth more fails.
    let (ok, out, err) = ayu_cli(&["test", file.to_str().unwrap(), "--max-work", "300000000"]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
