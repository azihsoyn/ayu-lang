//! A cap on the memory of the `ayu` command itself: the compiler, the
//! verifier and the host of a run, which a program's own memory limit (its
//! Wasm memory, 4 GiB at most) does not bound. A process past the cap stops
//! with an error, rather than taking the machine's memory: several `ayu`
//! processes side by side ran a 48 GB machine out of memory, one of them at
//! 30 GB. The cap is `AYU_MAX_MEMORY_MB`, 8192 by default; 0 turns it off.
//! An executable made by `ayu build --exe` has none: a service's memory is
//! its deployment's to bound.

use std::time::Duration;

const DEFAULT_MB: u64 = 8192;

/// The cap in bytes, or `None` when turned off.
fn cap() -> Option<u64> {
    let mb = match std::env::var("AYU_MAX_MEMORY_MB") {
        Ok(v) => v.trim().parse::<u64>().unwrap_or(DEFAULT_MB),
        Err(_) => DEFAULT_MB,
    };
    (mb > 0).then(|| mb.saturating_mul(1 << 20))
}

/// Starts a thread that checks the process's memory ten times a second and
/// stops the process past the cap.
pub fn watch() {
    let Some(limit) = cap() else {
        return;
    };
    if used().is_none() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("ayu-memory-cap".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(100));
                if let Some(bytes) = used()
                    && bytes > limit
                {
                    eprintln!(
                        "error: stopped: ayu used {} MB of memory, past its cap of {} MB (AYU_MAX_MEMORY_MB; 0 turns it off)",
                        bytes >> 20,
                        limit >> 20
                    );
                    std::process::exit(1);
                }
            }
        });
}

/// The memory the process uses, as the system counts it against the machine:
/// its physical footprint on macOS, its resident set on Linux.
#[cfg(target_os = "macos")]
fn used() -> Option<u64> {
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a rusage_info_v2, the flavour asked for.
    let r = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            (&mut info as *mut libc::rusage_info_v2).cast(),
        )
    };
    (r == 0).then_some(info.ri_phys_footprint)
}

#[cfg(target_os = "linux")]
fn used() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok()?)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn used() -> Option<u64> {
    None
}
