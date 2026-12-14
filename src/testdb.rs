//! Databases of their own for each run of a test that has `Db` (SPEC §12.2),
//! made and dropped by the project's own commands, as `ayu.toml` says:
//!
//! ```toml
//! [test.db]
//! setup = ["db/test.sh", "setup"]   # once, before the tests
//! make = ["db/test.sh", "make"]     # for each run: prints the URL
//! drop = ["db/test.sh", "drop"]     # for each run, once it ended
//! ```
//!
//! or, for a program with several databases, a table for each, with the
//! variable its URL is given in:
//!
//! ```toml
//! [test.db.main]
//! var = "DATABASE_URL"
//! make = ["db/test.sh", "make"]
//!
//! [test.db.audit]
//! var = "AUDIT_DATABASE_URL"
//! make = ["db/audit.sh"]
//! ```
//!
//! Ayu knows no database here: what one is, how it is made (a copy of a
//! template, a schema, a file, a container), and which schema and data it
//! starts with are the application's, so the commands are. Any database
//! `std/db` has a driver for is tested the same way.
//!
//! - Each command is a program and its arguments, run in the project's
//!   directory, without a shell. Its standard error is the terminal's.
//! - `setup` (optional) runs once, before the first test that has `Db`.
//! - `make` runs before each run of such a test (a seed, an input of a `for`
//!   test, a schedule) and prints the database's URL as its last line. The
//!   test sees it in `var`: `DATABASE_URL` for `[test.db]`.
//! - `drop` (optional) runs once the run ended, with the URL in `var`,
//!   unless the run failed and `ayu test --keep-db` was given.
//! - Each command is given `AYU_TEST_DB` (the table's name: `db` for
//!   `[test.db]`, `audit` for `[test.db.audit]`), `AYU_TEST_NAME` (the test)
//!   and `AYU_TEST_ID` (a name no other run has: `ayu_test_<pid>_<n>`), so
//!   one script can serve several databases and name what it makes.
//! - A URL holds a password, so it is in no error and no message: a command
//!   that fails is named, with its exit status.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// One database of `[test.db]` or `[test.db.<name>]`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    /// `db` for `[test.db]`, else the table's last name.
    pub name: String,
    /// The variable the test finds the URL in.
    pub var: String,
    pub setup: Option<Vec<String>>,
    pub make: Vec<String>,
    pub drop: Option<Vec<String>>,
}

/// Reads `[test.db]` and every `[test.db.<name>]` from the text of an
/// `ayu.toml`, in the order written. Both forms at once, two tables giving
/// one variable, and a table without `make` are errors.
pub fn read(toml: &str) -> Result<Vec<Settings>, String> {
    let mut tables: Vec<String> = Vec::new();
    for line in toml.lines() {
        let line = crate::module::strip_comment(line);
        if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let inner = inner.trim();
            if (inner == "test.db" || inner.starts_with("test.db."))
                && !tables.iter().any(|t| t == inner)
            {
                tables.push(inner.to_string());
            }
        }
    }
    if tables.len() > 1 && tables.iter().any(|t| t == "test.db") {
        return Err(
            "[test.db] is for one database; with several, each is a [test.db.<name>]".into(),
        );
    }
    let mut all: Vec<Settings> = Vec::new();
    for table in tables {
        let name = table.rsplit('.').next().unwrap_or("db").to_string();
        let one = read_table(toml, &table, &name)?;
        if let Some(other) = all.iter().find(|s| s.var == one.var) {
            return Err(format!(
                "[{table}] gives its URL in {}, as [test.db.{}] does",
                one.var, other.name
            ));
        }
        all.push(one);
    }
    Ok(all)
}

fn read_table(toml: &str, table: &str, name: &str) -> Result<Settings, String> {
    let lists = crate::peers::table_lists(toml, table, ["var", "setup", "make", "drop"])?
        .unwrap_or_default();
    let mut settings = Settings {
        name: name.to_string(),
        ..Settings::default()
    };
    for (line, key, value) in lists {
        if key == "var" {
            match crate::json::parse(value.trim()) {
                Ok(crate::json::Value::Str(s)) if is_var(&s) => settings.var = s,
                _ => {
                    return Err(format!(
                        "line {line}: [{table}] var is the name of a variable in quotes, as \"DATABASE_URL\""
                    ));
                }
            }
            continue;
        }
        let args = crate::peers::string_list(
            &value,
            &format!("line {line}: [{table}] {key}"),
            "[\"db/test.sh\", \"make\"]",
        )?;
        if args.is_empty() {
            return Err(format!("line {line}: [{table}] {key} names no program"));
        }
        match key {
            "setup" => settings.setup = Some(args),
            "make" => settings.make = args,
            _ => settings.drop = Some(args),
        }
    }
    if settings.make.is_empty() {
        return Err(format!(
            "[{table}] has no make: the command that makes a test's database"
        ));
    }
    if settings.var.is_empty() {
        if table != "test.db" {
            return Err(format!(
                "[{table}] has no var: the variable a test finds its URL in, as \"DATABASE_URL\""
            ));
        }
        settings.var = "DATABASE_URL".into();
    }
    Ok(settings)
}

/// A name a variable may have: letters, digits and `_`, not first a digit.
fn is_var(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// What makes and drops the databases of a test run's tests.
pub struct Maker {
    dbs: Vec<Settings>,
    /// Where the commands run: the project's directory.
    root: PathBuf,
    /// Keep the databases of a run that failed (`--keep-db`).
    keep: bool,
    made: AtomicU64,
    /// The databases kept: the test, and the id they were made with.
    pub kept: Mutex<Vec<(String, String)>>,
}

/// The databases of one run: its id, and each database's settings and URL.
pub struct Made {
    pub id: String,
    urls: Vec<(usize, String)>,
}

impl Made {
    /// The variables the run sees: each database's URL.
    pub fn env(&self, maker: &Maker) -> Vec<(String, String)> {
        self.urls
            .iter()
            .map(|(i, url)| (maker.dbs[*i].var.clone(), url.clone()))
            .collect()
    }
}

impl Maker {
    /// Runs each database's `setup`.
    pub fn new(dbs: &[Settings], root: &Path, keep: bool) -> Result<Maker, String> {
        let maker = Maker {
            dbs: dbs.to_vec(),
            root: root.to_path_buf(),
            keep,
            made: AtomicU64::new(0),
            kept: Mutex::new(Vec::new()),
        };
        for db in &maker.dbs {
            if let Some(setup) = &db.setup {
                maker.run(db, "setup", setup, &[], false)?;
            }
        }
        Ok(maker)
    }

    /// Makes every database for a run of `test`. If one cannot be made, the
    /// ones made before it are dropped.
    pub fn make(&self, test: &str) -> Result<Made, String> {
        let n = self.made.fetch_add(1, Ordering::SeqCst);
        let mut made = Made {
            id: format!("ayu_test_{}_{n}", std::process::id()),
            urls: Vec::new(),
        };
        for (i, db) in self.dbs.iter().enumerate() {
            let vars = [("AYU_TEST_NAME", test), ("AYU_TEST_ID", made.id.as_str())];
            let url = self.run(db, "make", &db.make, &vars, true).and_then(|out| {
                out.lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty())
                    .map(String::from)
                    .ok_or_else(|| {
                        format!(
                            "[{}] make ({}) printed no URL for test '{test}'",
                            table(db),
                            db.make[0]
                        )
                    })
            });
            match url {
                Ok(url) => made.urls.push((i, url)),
                Err(e) => {
                    self.drop_all(test, &made);
                    return Err(e);
                }
            }
        }
        Ok(made)
    }

    /// Drops a run's databases, or keeps them if the run failed and
    /// `--keep-db` was given.
    pub fn done(&self, test: &str, made: &Made, failed: bool) {
        if failed && self.keep {
            self.kept
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((test.to_string(), made.id.clone()));
            return;
        }
        self.drop_all(test, made);
    }

    fn drop_all(&self, test: &str, made: &Made) {
        for (i, url) in &made.urls {
            let db = &self.dbs[*i];
            let Some(drop) = &db.drop else { continue };
            let vars = [
                ("AYU_TEST_NAME", test),
                ("AYU_TEST_ID", made.id.as_str()),
                (db.var.as_str(), url.as_str()),
            ];
            // A database left behind is only space: a failure here is
            // said, and is not the test's.
            if let Err(e) = self.run(db, "drop", drop, &vars, false) {
                eprintln!("{e}");
            }
        }
    }

    /// Runs one of a database's commands, and gives what it printed if
    /// `capture`.
    fn run(
        &self,
        db: &Settings,
        key: &str,
        args: &[String],
        vars: &[(&str, &str)],
        capture: bool,
    ) -> Result<String, String> {
        let program = &args[0];
        // A relative path to a program is the project's; a bare name is
        // looked up on the PATH.
        let resolved = if program.contains('/') && Path::new(program).is_relative() {
            self.root.join(program)
        } else {
            PathBuf::from(program)
        };
        let mut cmd = Command::new(&resolved);
        cmd.args(&args[1..])
            .current_dir(&self.root)
            .env("AYU_TEST_DB", &db.name)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .stdout(if capture {
                Stdio::piped()
            } else {
                Stdio::inherit()
            });
        for (k, v) in vars {
            cmd.env(k, v);
        }
        let out = cmd
            .output()
            .map_err(|e| format!("[{}] {key} ({program}) could not start: {e}", table(db)))?;
        if !out.status.success() {
            return Err(format!(
                "[{}] {key} ({program}) failed: {}",
                table(db),
                out.status
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// The table a database is written in.
fn table(db: &Settings) -> String {
    if db.name == "db" && db.var == "DATABASE_URL" {
        "test.db".into()
    } else {
        format!("test.db.{}", db.name)
    }
}

/// What a test run needs of its databases: the variables it sees and what
/// ends them (see [`crate::runtime::Fixture`]).
#[cfg(feature = "runner")]
pub fn prepare(maker: Arc<Maker>) -> crate::runtime::Prepare {
    crate::runtime::Prepare(Arc::new(move |test: &str| {
        let made = maker.make(test)?;
        let env = made.env(&maker);
        let maker = maker.clone();
        let test = test.to_string();
        Ok(crate::runtime::Fixture {
            env,
            done: Some(Box::new(move |failed| maker.done(&test, &made, failed))),
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn reads_one_database() {
        let toml = "[package]\nayu = \"0.1\"\n\n[test.db]\nsetup = [\"t/db\", \"setup\"]\nmake = [\"t/db\", \"make\"] # each run\ndrop = [\"t/db\", \"drop\"]\n";
        assert_eq!(
            read(toml).unwrap(),
            [Settings {
                name: "db".into(),
                var: "DATABASE_URL".into(),
                setup: Some(args(&["t/db", "setup"])),
                make: args(&["t/db", "make"]),
                drop: Some(args(&["t/db", "drop"])),
            }]
        );
        assert_eq!(read("[package]\n").unwrap(), []);
        assert!(
            read("[test.db]\ndrop = [\"x\"]\n")
                .unwrap_err()
                .contains("no make")
        );
        assert!(
            read("[test.db]\nmake = []\n")
                .unwrap_err()
                .contains("names no program")
        );
        assert!(read("[test.db]\nurl = [\"x\"]\n").is_err());
    }

    #[test]
    fn reads_several_databases() {
        let toml = "[test.db.main]\nvar = \"DATABASE_URL\"\nmake = [\"db/test.sh\"]\n\n[test.db.audit]\nvar = \"AUDIT_URL\"\nmake = [\"db/audit.sh\"]\n";
        let dbs = read(toml).unwrap();
        let names: Vec<(&str, &str)> = dbs
            .iter()
            .map(|d| (d.name.as_str(), d.var.as_str()))
            .collect();
        assert_eq!(names, [("main", "DATABASE_URL"), ("audit", "AUDIT_URL")]);
        let err = read("[test.db.a]\nmake = [\"x\"]\n").unwrap_err();
        assert!(err.contains("has no var"), "{err}");
        let err = read(
            "[test.db.a]\nvar = \"U\"\nmake = [\"x\"]\n[test.db.b]\nvar = \"U\"\nmake = [\"y\"]\n",
        )
        .unwrap_err();
        assert!(err.contains("as [test.db.a] does"), "{err}");
        let err = read("[test.db]\nmake = [\"x\"]\n[test.db.b]\nvar = \"U\"\nmake = [\"y\"]\n")
            .unwrap_err();
        assert!(err.contains("each is a [test.db.<name>]"), "{err}");
        let err = read("[test.db.a]\nvar = \"1-x\"\nmake = [\"x\"]\n").unwrap_err();
        assert!(err.contains("name of a variable"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_gets_what_make_printed_and_drop_hears_of_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ayu-testdb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("db");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  setup) echo \"$AYU_TEST_DB\" >> setup.log ;;\n  make) echo \"made $AYU_TEST_ID\"; echo \"mem://$AYU_TEST_DB/$AYU_TEST_ID\" ;;\n  drop) echo \"$AYU_TEST_DB $DATABASE_URL$AUDIT_URL $AYU_TEST_NAME\" >> dropped.log ;;\n  fail) exit 3 ;;\nesac\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let db = |name: &str, var: &str, make: &str| Settings {
            name: name.into(),
            var: var.into(),
            setup: Some(args(&["./db", "setup"])),
            make: args(&["./db", make]),
            drop: Some(args(&["./db", "drop"])),
        };
        let dbs = [
            db("main", "DATABASE_URL", "make"),
            db("audit", "AUDIT_URL", "make"),
        ];
        let maker = Maker::new(&dbs, &dir, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("setup.log")).unwrap(),
            "main\naudit\n"
        );
        // The last line is the URL; what comes before it is the script's.
        let made = maker.make("t").unwrap();
        let id = made.id.clone();
        assert_eq!(
            made.env(&maker),
            [
                ("DATABASE_URL".to_string(), format!("mem://main/{id}")),
                ("AUDIT_URL".to_string(), format!("mem://audit/{id}")),
            ]
        );
        maker.done("t", &made, false);
        // Kept: not dropped, and said.
        let kept = maker.make("u").unwrap();
        maker.done("u", &kept, true);
        assert_eq!(
            std::fs::read_to_string(dir.join("dropped.log")).unwrap(),
            format!("main mem://main/{id} t\naudit mem://audit/{id} t\n")
        );
        assert_eq!(*maker.kept.lock().unwrap(), [("u".to_string(), kept.id)]);
        // The second cannot be made: the first is dropped, and the error
        // names the table.
        let half = [
            db("main", "DATABASE_URL", "make"),
            db("audit", "AUDIT_URL", "fail"),
        ];
        let maker = Maker::new(&half, &dir, false).unwrap();
        std::fs::remove_file(dir.join("dropped.log")).unwrap();
        let err = maker.make("v").err().unwrap();
        assert!(err.contains("[test.db.audit] make (./db) failed"), "{err}");
        let dropped = std::fs::read_to_string(dir.join("dropped.log")).unwrap();
        assert!(
            dropped.starts_with("main mem://main/") && dropped.ends_with(" v\n"),
            "{dropped}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
