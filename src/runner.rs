//! `ayu-runner`: the runner of executables made by `ayu build --exe` (SPEC
//! §12.9). It is the host (the capabilities, the scheduler, tracing, the admin
//! server) and Wasmtime's runtime, without the compiler and without Cranelift:
//! the program it carries was compiled ahead of time, for this runner's target.
//!
//! On its own, without a program, it only says what it is.

use std::process::ExitCode;

/// The allocator of the host and the compiler (the program's own memory is
/// Wasm's): see Cargo.toml.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    if let Some(result) = ayu::exe::run_embedded() {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--runner-info"] {
        print!("{}", ayu::exe::RUNNER_INFO);
        return ExitCode::SUCCESS;
    }
    let info = ayu::exe::RunnerInfo::this();
    eprintln!(
        "ayu-runner {} for {}: it runs the programs `ayu build --exe --runner <this file>` \
         appends to it, and nothing on its own\n  ayu-runner --runner-info   (what `ayu build --exe` reads from it)",
        info.version, info.target
    );
    ExitCode::from(2)
}
