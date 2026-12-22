//! `cargo run -p ayu-minify-runtime`: writes `src/web/ayu.min.js`,
//! `src/web/ayu.nojobs.min.js` and `src/web/ayu.lean.min.js` after a change to `src/web/ayu.js`.

fn main() -> std::io::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/web");
    for (name, text) in ayu_minify_runtime::runtimes() {
        std::fs::write(dir.join(name), text)?;
    }
    Ok(())
}
