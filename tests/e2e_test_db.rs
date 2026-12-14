//! `[test.db]` (SPEC §12.2): each run of a test that has `Db` gets a
//! database the project's own commands make, as `DATABASE_URL`, and the
//! commands drop it when the run ends. Ayu knows no database here, so these
//! tests use commands that make none: a URL is only a name.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The commands: `make` names the database after `AYU_TEST_ID` and notes
/// it in `made.log`; `drop` notes what it is given in `dropped.log`.
const SCRIPT: &str = "#!/bin/sh
case \"$1\" in
  setup) echo once >> setup.log ;;
  make) echo \"$AYU_TEST_ID $AYU_TEST_NAME\" >> made.log; echo \"fake://db/$AYU_TEST_ID\" ;;
  drop) echo \"$DATABASE_URL\" >> dropped.log ;;
  fail) exit 7 ;;
esac
";

fn project(name: &str, make: &str, main: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-testdb-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tools")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        format!(
            "[package]\nayu = \"0.1\"\n\n[test.db]\nsetup = [\"tools/db\", \"setup\"]\nmake = [\"tools/db\", \"{make}\"]\ndrop = [\"tools/db\", \"drop\"]\n"
        ),
    )
    .unwrap();
    let script = dir.join("tools/db");
    std::fs::write(&script, SCRIPT).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("main.ayu"), main).unwrap();
    dir
}

fn ayu(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(dir)
        .args(args)
        .env("DATABASE_URL", "process://outside")
        .env_remove("AYU_TEST_DATABASE_URL")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

fn lines(dir: &Path, file: &str) -> Vec<String> {
    std::fs::read_to_string(dir.join(file))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

const MAIN: &str = r#"pub fn main() {}

fn url() -> String with Env = env_var("DATABASE_URL").unwrap_or("none")

test "a test with Db sees its own database" with Db, Env {
  assert(url().starts_with("fake://db/ayu_test_"))
}

test "each input gets a database of its own" for n: Int with Db, Env {
  assert(url().starts_with("fake://db/"))
}

test "a test without Db sees the process's" with Env {
  assert_eq(url(), "process://outside")
}
"#;

#[test]
fn each_run_of_a_test_with_db_gets_a_database_and_drops_it() {
    let dir = project("runs", "make", MAIN);
    let (ok, out) = ayu(&dir, &["test", "main.ayu"]);
    assert!(ok, "{out}");
    assert!(out.contains("3 passed, 0 failed"), "{out}");
    assert_eq!(lines(&dir, "setup.log"), ["once"]);
    let made = lines(&dir, "made.log");
    // One for the plain test, and one for each of the `for` test's 100
    // inputs; none for the test without `Db`.
    assert_eq!(made.len(), 101, "{made:?}");
    let ids: std::collections::HashSet<&str> =
        made.iter().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(ids.len(), made.len(), "every run has a database of its own");
    assert!(made[0].ends_with(" a test with Db sees its own database"));
    // Every database made is dropped, by its URL.
    let mut dropped = lines(&dir, "dropped.log");
    let mut wanted: Vec<String> = made
        .iter()
        .map(|l| format!("fake://db/{}", l.split(' ').next().unwrap()))
        .collect();
    dropped.sort();
    wanted.sort();
    assert_eq!(dropped, wanted);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failed_run_keeps_its_database_with_keep_db() {
    let main = "pub fn main() {}\n\ntest \"fails\" with Db {\n  assert(false)\n}\n";
    let dir = project("keep", "make", main);
    let (ok, out) = ayu(&dir, &["test", "main.ayu", "--keep-db"]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("kept the databases ayu_test_") && out.contains("of test 'fails'"),
        "{out}"
    );
    assert!(lines(&dir, "dropped.log").is_empty());
    // Without the flag it is dropped all the same.
    let (_, out) = ayu(&dir, &["test", "main.ayu"]);
    assert!(!out.contains("kept the database"), "{out}");
    assert_eq!(lines(&dir, "dropped.log").len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_command_that_fails_fails_the_test_and_says_which() {
    let main = "pub fn main() {}\n\ntest \"needs a database\" with Db {\n  assert(true)\n}\n";
    let dir = project("fails", "fail", main);
    let (ok, out) = ayu(&dir, &["test", "main.ayu"]);
    assert!(!ok, "{out}");
    assert!(out.contains("FAIL  needs a database"), "{out}");
    assert!(out.contains("[test.db] make (tools/db) failed"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn several_databases_each_in_its_own_variable() {
    let main = "pub fn main() {}\n\ntest \"both\" with Db, Env {\n  assert(env_var(\"DATABASE_URL\").unwrap_or(\"\").starts_with(\"fake://db/\"))\n  assert(env_var(\"AUDIT_URL\").unwrap_or(\"\").starts_with(\"fake://db/\"))\n}\n";
    let dir = project("several", "make", main);
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nayu = \"0.1\"\n\n[test.db.main]\nvar = \"DATABASE_URL\"\nmake = [\"tools/db\", \"make\"]\ndrop = [\"tools/db\", \"drop\"]\n\n[test.db.audit]\nvar = \"AUDIT_URL\"\nmake = [\"tools/db\", \"make\"]\n",
    )
    .unwrap();
    let (ok, out) = ayu(&dir, &["test", "main.ayu"]);
    assert!(ok, "{out}");
    // One of each; only `main` has a drop.
    assert_eq!(lines(&dir, "made.log").len(), 2);
    assert_eq!(lines(&dir, "dropped.log").len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The example of SPEC §12.2 against a real Postgres (CI runs one):
/// a template made once from the migrations, a copy for each run. Each run
/// starts from the migrations, whatever an earlier one committed.
#[test]
fn postgres_copies_of_a_template_keep_runs_apart() {
    let Ok(admin) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    if Command::new("psql").arg("--version").output().is_err() {
        eprintln!("skipped: no psql");
        return;
    }
    let main = r#"import "std/db"

pub fn main() {}

// How many rows there were, after adding one.
fn add(n: Int) -> Result[Int, db.Error] with Db, Env {
  let pool = db.open(Secret.new(env_var("DATABASE_URL").unwrap_or("")))?
  let before: Int = pool.one(t"select count(*) from items")?
  let _ = pool.run(t"insert into items (n) values (${n})")?
  Ok(before)
}

test "each run starts from the migrations" for n: Int with Db, Env {
  assert(match add(n) {
    Ok(before) => before == 1
    Err(_) => false
  })
}
"#;
    let dir = project("postgres", "make", main);
    let template = format!("ayu_template_{}", std::process::id());
    std::fs::write(
        dir.join("tools/db"),
        format!(
            "#!/bin/sh\nset -e\nT={template}\ncase \"$1\" in\n  setup) psql \"$ADMIN_URL\" -qc \"drop database if exists $T\" -c \"create database $T\"\n         for f in db/migrations/*.sql; do psql \"${{ADMIN_URL%/*}}/$T\" -q -v ON_ERROR_STOP=1 -f \"$f\"; done ;;\n  make)  psql \"$ADMIN_URL\" -qc \"create database $AYU_TEST_ID template $T\"\n         echo \"${{ADMIN_URL%/*}}/$AYU_TEST_ID\" ;;\n  drop)  psql \"$ADMIN_URL\" -qc \"drop database $AYU_TEST_ID with (force)\" ;;\nesac\n"
        ),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("db/migrations")).unwrap();
    std::fs::write(
        dir.join("db/migrations/001_items.sql"),
        "create table items (n bigint not null);\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("db/migrations/002_seed.sql"),
        "insert into items (n) values (0);\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(&dir)
        .args(["test", "main.ayu"])
        .env("ADMIN_URL", &admin)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let _ = Command::new("psql")
        .arg(&admin)
        .args(["-qc", &format!("drop database if exists {template}")])
        .output();
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
    // Neither the URL nor its password is said.
    assert!(!text.contains("ayu:ayu@"), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}
