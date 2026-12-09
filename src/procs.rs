//! `[process]` (SPEC §12.5): the other programs a program may run, which
//! `Process` (§6.1) calls on. Unlike `[net]` and `[fs]`, the list is never
//! implied: without it, nothing runs.
//!
//! ```toml
//! [process]
//! run = ["git", "gh", "/usr/bin/ssh"]
//! ```
//!
//! The compiler writes the list into the module as the custom section
//! `ayu:process`, one entry a line, which the host reads when it runs.

use std::path::{Path, PathBuf};

/// The custom section that holds the list.
pub const SECTION: &str = "ayu:process";

/// The variables a child gets from the program's environment; the rest it
/// gets only when the code sets them (SPEC §12.5).
pub const PASSED_ENV: &[&str] = &["PATH", "HOME", "USER", "LANG", "TERM", "TMPDIR"];

/// Whether the variable `name` is passed to a child: one of
/// [`PASSED_ENV`], or a locale's `LC_*`.
pub fn passed(name: &str) -> bool {
    PASSED_ENV.contains(&name) || name.starts_with("LC_")
}

/// The programs a program may run: names, looked up in `PATH`, and paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Procs {
    pub run: Vec<String>,
}

impl Procs {
    /// The text of [`SECTION`].
    pub fn encode(&self) -> String {
        self.run.iter().map(|p| format!("{p}\n")).collect()
    }

    pub fn decode(text: &str) -> Procs {
        Procs {
            run: text
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
        }
    }

    /// The list the module `wasm` carries; `None` without one, when
    /// nothing runs.
    pub fn of_module(wasm: &[u8]) -> Result<Option<Procs>, String> {
        crate::peers::section_text(wasm, SECTION)
            .map_err(|()| format!("the module's {SECTION} is not text"))
            .map(|t| t.map(|t| Procs::decode(&t)))
    }

    /// The file to run for `program`: a name the list holds, found in
    /// `path` (the program's `PATH`), or a path the list holds as it is.
    pub fn resolve(&self, program: &str, path: Option<&str>) -> Result<PathBuf, String> {
        if !self.run.iter().any(|p| p == program) {
            return Err(not_listed(program));
        }
        if program.contains('/') {
            return Ok(PathBuf::from(program));
        }
        let path = path.unwrap_or("");
        std::env::split_paths(path)
            .map(|dir| dir.join(program))
            .find(|f| is_executable(f))
            .ok_or_else(|| format!("{program}: not found in PATH"))
    }
}

/// The error for a program the list does not hold.
pub fn not_listed(program: &str) -> String {
    format!("[process] in ayu.toml does not list \"{program}\": add it to run")
}

/// The error for a run when the program has no `[process]`.
pub fn no_list(program: &str) -> String {
    format!(
        "this program runs no other programs: ayu.toml has no [process]; add [process] with run = [\"{program}\"]"
    )
}

fn is_executable(f: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        f.is_file()
    }
}

/// The `[process]` of an `ayu.toml`; `None` without the table.
pub fn read(toml: &str) -> Result<Option<Procs>, String> {
    let mut in_table = false;
    let mut found = false;
    let mut procs = Procs::default();
    let mut lines = toml.lines();
    while let Some(line) = lines.next() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') && !line.starts_with("[\"") {
            in_table = line == "[process]";
            found |= in_table;
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "run" {
            return Err(format!("'{}' is not a key; it takes run", key.trim()));
        }
        let mut text = value.trim().to_string();
        while !text.contains(']') {
            match lines.next() {
                Some(more) => text += more.split('#').next().unwrap_or(""),
                None => break,
            }
        }
        procs.run = names(&text)?;
    }
    Ok(found.then_some(procs))
}

/// `["git", "/usr/bin/ssh"]`: names and paths, never a pattern.
fn names(text: &str) -> Result<Vec<String>, String> {
    let bad = || format!("run is a list of programs, as `run = [\"git\"]`, not `{text}`");
    let inner = text
        .trim()
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .ok_or_else(bad)?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| {
            let n = n
                .strip_prefix('"')
                .and_then(|n| n.strip_suffix('"'))
                .filter(|n| !n.is_empty() && !n.contains('"'))
                .ok_or_else(bad)?;
            if n.contains(['*', '?', '[']) {
                return Err(format!(
                    "\"{n}\" is a pattern; run lists each program by its name or path"
                ));
            }
            if n.contains('/') && !n.starts_with('/') {
                return Err(format!(
                    "\"{n}\" is a relative path; give a name, looked up in PATH, or an absolute path"
                ));
            }
            Ok(n.to_string())
        })
        .collect()
}

/// The program's `[process]`, from the `ayu.toml` of the project
/// `program` belongs to.
pub fn of_program(program: &Path) -> Result<Option<Procs>, String> {
    match crate::peers::manifest_of(program) {
        Some(toml) => read(&toml).map_err(|e| format!("ayu.toml: [process]: {e}")),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_lists_programs() {
        let p = read("[process]\nrun = [\"git\", \"/usr/bin/ssh\"]\n")
            .unwrap()
            .unwrap();
        assert_eq!(p.run, ["git", "/usr/bin/ssh"]);
        assert_eq!(Procs::decode(&p.encode()), p);
        assert_eq!(read("[package]\nayu = \"0.1\"\n").unwrap(), None);
        assert_eq!(
            read("[process]\nrun = []\n").unwrap(),
            Some(Procs::default())
        );
        assert!(
            read("[process]\nrun = [\"*\"]\n")
                .unwrap_err()
                .contains("is a pattern")
        );
        assert!(
            read("[process]\nrun = [\"bin/x\"]\n")
                .unwrap_err()
                .contains("relative path")
        );
        assert!(
            read("[process]\nallow = []\n")
                .unwrap_err()
                .contains("takes run")
        );
    }

    #[test]
    fn programs_resolve_in_path_or_as_listed() {
        let p = Procs {
            run: vec!["sh".into(), "/bin/sh".into()],
        };
        assert_eq!(
            p.resolve("/bin/sh", None).unwrap(),
            PathBuf::from("/bin/sh")
        );
        assert!(
            p.resolve("sh", Some("/bin:/usr/bin"))
                .unwrap()
                .ends_with("sh")
        );
        assert_eq!(
            p.resolve("curl", Some("/usr/bin")).unwrap_err(),
            not_listed("curl")
        );
        assert!(
            p.resolve("sh", Some("/nonexistent"))
                .unwrap_err()
                .contains("not found")
        );
        assert!(passed("LC_ALL") && passed("PATH") && !passed("API_KEY"));
    }
}
