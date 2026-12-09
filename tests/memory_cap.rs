//! The `ayu` command's own memory cap (SPEC §12, `AYU_MAX_MEMORY_MB`).

/// The `ayu` command stops past `AYU_MAX_MEMORY_MB` (SPEC §12), rather than
/// take the machine's memory, and runs as before under it or with it off.
#[test]
fn the_command_stops_past_its_memory_cap() {
    let dir = std::env::temp_dir().join(format!("ayu-memory-cap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("grow.ayu");
    std::fs::write(
        &program,
        r#"
pub fn main() with Stdio {
  var keep: Array[Array[Int]] = Array.new()
  for k in 0..3000 {
    var xs: Array[Int] = Array.new()
    for i in 0..50000 { xs = xs.push(i * k % 13) }
    keep = keep.push(xs)
  }
  print("${keep.len()}")
}
"#,
    )
    .unwrap();
    let run = |mb: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", program.to_str().unwrap()])
            .env("AYU_MAX_MEMORY_MB", mb)
            .output()
            .unwrap()
    };
    let out = run("150");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("past its cap of 150 MB"), "{err}");
    let out = run("0");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "3000\n");
    std::fs::remove_dir_all(&dir).unwrap();
}
