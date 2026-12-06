//! The compiler's stack in the page. Its stages walk the program's tree by
//! recursion, as deep as the parser lets a program nest (`MAX_NESTING` and
//! `MAX_HEIGHT` in `src/parser.rs`); Rust's default of 1 MB for WebAssembly
//! holds too little of that, and running out traps the module for good.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-cdylib-link-arg=-zstack-size={}", 8 << 20);
    }
}
