//! What `ayu`, and so every executable it builds, loads when it starts.
//! tokio-postgres asks the `whoami` crate for the user's name; that crate
//! links macOS's SystemConfiguration and CoreFoundation for the computer's
//! name, which cost every start about a millisecond. `tools/whoami` stands in
//! for it (Cargo.toml's `[patch.crates-io]`).

/// The name is the one the environment has for this user: what a connection
/// to Postgres that names no user is made with.
#[test]
fn the_stand_in_tells_this_users_name() {
    let name = whoami::username().unwrap();
    assert!(!name.is_empty());
    if let Ok(user) = std::env::var(if cfg!(unix) { "USER" } else { "USERNAME" }) {
        assert_eq!(name, user);
    }
}

/// No package that links those frameworks is among what is built: a new
/// dependency that brings one back shows here.
#[test]
fn nothing_built_links_the_system_frameworks() {
    let lock = include_str!("../Cargo.lock");
    for package in [
        "objc2-system-configuration",
        "objc2-core-foundation",
        "system-configuration",
        "core-foundation",
        "security-framework",
    ] {
        assert!(
            !lock.contains(&format!("name = \"{package}\"")),
            "{package} is in Cargo.lock: it links a macOS framework into every executable"
        );
    }
}

/// On macOS, the binary itself: only the system's own library, and libiconv
/// (which the `libc` crate names).
#[cfg(target_os = "macos")]
#[test]
fn ayu_loads_no_framework() {
    let out = std::process::Command::new("otool")
        .args(["-L", env!("CARGO_BIN_EXE_ayu")])
        .output();
    // Without the developer tools there is nothing to ask.
    let Ok(out) = out else { return };
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains(".framework"), "{text}");
}
