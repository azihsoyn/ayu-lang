//! `cargo run -p ayu-minify-runtime`: writes `src/web/ayu.min.js` and
//! `src/web/ayu.lean.min.js` after a change to `src/web/ayu.js`.

fn main() -> std::io::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/web");
    let (whole, lean) = ayu_minify_runtime::runtimes();
    std::fs::write(dir.join("ayu.min.js"), whole)?;
    std::fs::write(dir.join("ayu.lean.min.js"), lean)?;
    Ok(())
}
