//! The goals of one function share a time budget (SPEC §7.1): those still
//! to be solved when it is spent are not checked.

fn has_z3() -> bool {
    std::process::Command::new("z3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn goals_past_the_functions_time_are_not_checked() {
    if !has_z3() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-budget-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(
        &program,
        "fn half(n: Int) -> Int\n  requires n >= 0\n  ensures result <= n\n= n / 2\n\npub fn main() {}\n",
    )
    .unwrap();
    let run = |budget: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["check", "--verify", program.to_str().unwrap()])
            .env("AYU_VERIFY_BUDGET_MS", budget)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // No time at all: nothing is solved.
    let none = run("0");
    assert!(
        none.contains("not checked: ensures result <= n (half): the function's time (0 ms"),
        "{none}"
    );
    // The usual time: it is proved.
    let usual = run("30000");
    assert!(
        usual.contains("proved: ensures result <= n (half)"),
        "{usual}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
