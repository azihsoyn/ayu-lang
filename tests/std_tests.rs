//! The `test` blocks of the standard packages, for what their private
//! functions do, which the examples cannot call.

use std::process::Command;

#[test]
fn the_standard_packages_pass_their_tests() {
    let mut ran = 0;
    for entry in std::fs::read_dir("src/std").unwrap() {
        let dir = entry.unwrap().path();
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let path = dir.join(format!("{name}.ayu"));
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if !text.lines().any(|l| l.starts_with("test \"")) {
            continue;
        }
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("test")
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}: {}{}",
            path.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        ran += 1;
    }
    assert!(ran > 0);
}
