//! `whoami::username`, as whoami 2.1.3 has it (github.com/ardaku/whoami,
//! Apache-2.0 OR BSL-1.0 OR MIT), and nothing else of that crate: see
//! Cargo.toml for why. On Unix it is the name of the effective user in the
//! password database (`getpwuid_r`), as there; elsewhere the `USERNAME`
//! variable.

use std::io;

/// Why the name could not be told.
#[derive(Debug)]
pub struct Error(io::Error);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Error {}

impl From<Error> for io::Error {
    fn from(e: Error) -> io::Error {
        e.0
    }
}

pub type Result<T = (), E = Error> = std::result::Result<T, E>;

fn missing(what: &'static str) -> Error {
    Error(io::Error::new(io::ErrorKind::NotFound, what))
}

/// The user's name.
#[cfg(unix)]
pub fn username() -> Result<String> {
    // The size the man page gives.
    const ROOM: usize = 16_384;
    let mut buffer = vec![0u8; ROOM];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut::<libc::passwd>();
    // SAFETY: `entry` and `buffer` are this call's own, of the sizes given,
    // and `found` is where the call says whether it filled `entry`.
    let status = unsafe {
        libc::getpwuid_r(
            libc::geteuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            ROOM,
            &mut found,
        )
    };
    if status != 0 {
        return Err(Error(io::Error::from_raw_os_error(status)));
    }
    if found.is_null() {
        return Err(missing("Null record"));
    }
    // SAFETY: the call succeeded and found an entry, so `entry` is filled
    // and its name is a C string inside `buffer`, which is still here.
    let name = unsafe { std::ffi::CStr::from_ptr(entry.assume_init().pw_name) };
    if name.is_empty() {
        return Err(missing("Empty record"));
    }
    name.to_str().map(str::to_string).map_err(|_| {
        Error(io::Error::new(
            io::ErrorKind::InvalidData,
            "not valid unicode",
        ))
    })
}

/// The user's name.
#[cfg(not(unix))]
pub fn username() -> Result<String> {
    std::env::var("USERNAME").map_err(|_| missing("Missing record"))
}
