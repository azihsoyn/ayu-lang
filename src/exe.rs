//! `ayu build --exe`: a program as one executable file.
//!
//! The executable is a copy of a runner (an `ayu` binary, by default the one
//! running) with the compiled module appended, then its length and a magic
//! number. At start, `ayu` looks at its own end: if the magic is there, it
//! runs the module it carries instead of reading a command line.
//!
//! ```text
//! [runner bytes] [module] [module length: u64 LE] [MAGIC]
//! ```
//!
//! The runner is not changed, so any `ayu` built for the target serves:
//! one built in a Linux container makes Linux executables.

/// Ends an executable that carries a module.
pub const MAGIC: &[u8; 8] = b"AYUEXE01";

/// The runner with `wasm` appended.
pub fn pack(runner: &[u8], wasm: &[u8]) -> Vec<u8> {
    // A runner that already carries a module: carry this one instead.
    let base = match unpack(runner) {
        Some(_) => &runner[..runner.len() - trailer_len(runner)],
        None => runner,
    };
    let mut out = Vec::with_capacity(base.len() + wasm.len() + 16);
    out.extend_from_slice(base);
    out.extend_from_slice(wasm);
    out.extend_from_slice(&(wasm.len() as u64).to_le_bytes());
    out.extend_from_slice(MAGIC);
    out
}

/// The module an executable carries, if it carries one.
pub fn unpack(exe: &[u8]) -> Option<&[u8]> {
    let n = exe.len();
    if n < 16 || &exe[n - 8..] != MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(exe[n - 16..n - 8].try_into().ok()?);
    let len = usize::try_from(len).ok()?;
    let start = (n - 16).checked_sub(len)?;
    Some(&exe[start..n - 16])
}

/// The bytes after the runner: the module and the 16-byte trailer.
fn trailer_len(exe: &[u8]) -> usize {
    unpack(exe).map_or(0, |m| m.len() + 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks() {
        let exe = pack(b"runner", b"\0asm module");
        assert_eq!(unpack(&exe), Some(&b"\0asm module"[..]));
        assert_eq!(unpack(b"runner"), None);
        // Packing again replaces the module.
        let again = pack(&exe, b"other");
        assert_eq!(unpack(&again), Some(&b"other"[..]));
        assert!(again.starts_with(b"runner"));
        assert_eq!(again.len(), 6 + 5 + 16);
        // A length past the start is not a module.
        let mut bad = b"x".to_vec();
        bad.extend_from_slice(&100u64.to_le_bytes());
        bad.extend_from_slice(MAGIC);
        assert_eq!(unpack(&bad), None);
    }
}
