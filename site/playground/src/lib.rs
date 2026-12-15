//! The Ayu compiler as a WebAssembly module, for the site's playground.
//!
//! Build it for `wasm32-unknown-unknown`. It imports nothing. `compiler.js`
//! wraps the exports below as `compile(source)`:
//!
//! 1. `alloc(len)` gives room for the source, which the page writes there;
//! 2. `compile(ptr, len, tests)` takes it, and returns 0 if it compiled
//!    (`tests` not 0: with its `test` blocks, each exported as `test:<name>`);
//! 3. `result_ptr()` and `result_len()` say where the result is: the module
//!    after a 0, and otherwise the error message.
//!
//! The module is the one `ayu build --target web` makes, checked the same
//! way: a program that needs what a page does not have (files, the network)
//! is an error here, not a module that fails to load. One thing differs: a
//! program with threads compiles, as `ayu test` builds it, with every point
//! where threads meet routed through `ayu:sched`. The page runs its threads
//! one at a time under the deterministic scheduler (`threads.js`).

use std::cell::RefCell;

thread_local! {
    /// The result of the last `compile`.
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Room for `len` bytes, which `compile` takes back.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len);
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// Compiles the `len` bytes of source at `ptr`, which came from `alloc(len)`.
///
/// # Safety
///
/// `ptr` must be the result of `alloc(len)`, with all `len` bytes written,
/// and not passed to `compile` before.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn compile(ptr: *mut u8, len: usize, tests: u32) -> u32 {
    // SAFETY: `alloc` made this buffer with capacity `len`, and the caller
    // filled it.
    let bytes = unsafe { Vec::from_raw_parts(ptr, len, len) };
    let source = String::from_utf8_lossy(&bytes);
    let mode = if tests == 0 {
        ayu::Mode::Build
    } else {
        ayu::Mode::Test
    };
    let (code, result) = match build(&source, mode) {
        Ok(wasm) => (0, wasm),
        Err(message) => (1, message.into_bytes()),
    };
    RESULT.with(|r| *r.borrow_mut() = result);
    code
}

fn build(source: &str, mode: ayu::Mode) -> Result<Vec<u8>, String> {
    let typed = ayu::check_mode(source, mode).map_err(|e| e.to_string())?;
    let wasm = ayu::codegen::generate(
        &typed,
        ayu::codegen::Options {
            // Pages do not trace yet.
            trace: false,
            sched: true,
            // The page runs plain tests: each case is one.
            plain_cases: true,
            ..ayu::codegen::Options::default()
        },
    );
    ayu::web::check_scheduled(&wasm)?;
    Ok(wasm)
}

#[unsafe(no_mangle)]
pub extern "C" fn result_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn result_len() -> usize {
    RESULT.with(|r| r.borrow().len())
}
