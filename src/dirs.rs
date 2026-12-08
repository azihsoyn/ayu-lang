//! Where the files are (SPEC §12.5, `[fs]`): the directories a program may
//! read and write, from `[fs]` in its `ayu.toml`. The file counterpart of
//! `[net]` ([`crate::peers`]).
//!
//! ```toml
//! [fs]
//! read  = ["data", "/etc/ssl/certs"]
//! write = ["out", "/tmp/app"]
//! ```
//!
//! - **A directory** is absolute, or relative to the directory the program
//!   starts in (its current directory then, as Deno's `--allow-read=./data`
//!   is). The host makes each absolute and canonical once, as the program
//!   starts ([`Dirs::resolve`]); one that is not there stops the start.
//! - **`write` implies read** of the same directory.
//! - **Without `[fs]`** a program is not limited. With it, a key left out
//!   is an empty list: nothing may be read (or written) that way.
//!
//! The host checks every `Fs` call against the lists right before it
//! touches the file ([`Resolved::check`]): the path is made canonical (`..`
//! and symbolic links resolved; for a file not there yet, its parent), and
//! is inside a directory only by whole components. The limits travel
//! inside the compiled module as the custom section [`SECTION`] ([`embed`],
//! [`in_module`]), as `[net]`'s do.

use crate::module::Dependency;
use std::path::{Component, Path, PathBuf};

/// The custom section that carries a program's `[fs]` in its module.
pub const SECTION: &str = "ayu:fs";

/// What a call does to a file: the key of `[fs]` that lists where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Access {
    Read,
    Write,
}

impl Access {
    pub fn key(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
        }
    }
}

/// A program's `[fs]`, as written: the directories it may read and write.
/// Or a dependency's own lists (SPEC §13.2), when `module` names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dirs {
    pub read: Vec<String>,
    pub write: Vec<String>,
    /// The module these are the lists of; `None` for the program's.
    pub module: Option<String>,
}

/// The program's `[fs]` and each listed module's own lists, as written.
pub type FsLimits = crate::owners::Limits<Dirs>;

impl crate::owners::Owned for Dirs {
    fn module(&self) -> Option<&str> {
        self.module.as_deref()
    }
}

impl crate::owners::Owned for Resolved {
    fn module(&self) -> Option<&str> {
        self.dirs.module.as_deref()
    }
}

/// Checks a directory of a list, as written.
fn check_dir(dir: &str) -> Result<(), String> {
    if dir.is_empty() {
        return Err(
            "\"\" is not a directory: write \".\" for the directory the program starts in".into(),
        );
    }
    if dir.contains(['\n', '\r', '\0']) {
        return Err(format!(
            "{dir:?}: a directory's name has no line break and no NUL"
        ));
    }
    Ok(())
}

/// The directories of a list of strings; `what` names it in errors.
pub fn parse_list(value: &str, what: &str) -> Result<Vec<String>, String> {
    let list = crate::peers::string_list(value, what, "[\"data\", \"/etc/ssl/certs\"]")?;
    for d in &list {
        check_dir(d).map_err(|e| format!("{what}: {e}"))?;
    }
    Ok(list)
}

/// The words of a list in an error: `data, /etc/ssl/certs`, or `none`.
fn shown(list: &[String]) -> String {
    if list.is_empty() {
        "none".to_string()
    } else {
        list.join(", ")
    }
}

impl Dirs {
    pub fn list(&self, access: Access) -> &[String] {
        match access {
            Access::Read => &self.read,
            Access::Write => &self.write,
        }
    }

    /// The text of the module's [`SECTION`]: a line `read <dir>` or
    /// `write <dir>` for each.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for access in [Access::Read, Access::Write] {
            for d in self.list(access) {
                out += &format!("{} {d}\n", access.key());
            }
        }
        out
    }

    /// Reads what [`Dirs::encode`] wrote.
    pub fn decode(text: &str) -> Result<Dirs, String> {
        let mut dirs = Dirs::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            dirs.decode_line(line)?;
        }
        Ok(dirs)
    }

    fn decode_line(&mut self, line: &str) -> Result<(), String> {
        let (key, dir) = line
            .split_once(' ')
            .ok_or_else(|| format!("{line:?} is not a directory"))?;
        check_dir(dir)?;
        match key {
            "read" => self.read.push(dir.to_string()),
            "write" => self.write.push(dir.to_string()),
            _ => {
                return Err(format!(
                    "{key:?} is a kind of access this runner does not know; a newer ayu built the program"
                ));
            }
        }
        Ok(())
    }

    /// The directories as the host holds them: each made absolute (from
    /// the current directory, the one the program starts in) and canonical.
    /// One that is not a directory is an error that names it.
    pub fn resolve(&self) -> Result<Resolved, String> {
        let one = |d: &String, access: Access| -> Result<PathBuf, String> {
            let listed = match &self.module {
                None => format!("[fs] in ayu.toml lists {d:?} under {}", access.key()),
                Some(m) => format!("ayu.toml gives {m} {} {d:?}", access.key()),
            };
            let here = if Path::new(d).is_absolute() {
                String::new()
            } else {
                let cwd = std::env::current_dir()
                    .map(|c| c.display().to_string())
                    .unwrap_or_else(|_| "?".into());
                format!(" in {cwd}, the directory the program starts in")
            };
            match std::fs::canonicalize(d) {
                Ok(p) if p.is_dir() => Ok(p),
                Ok(_) => Err(format!("{listed}, which is a file, not a directory")),
                Err(e) => Err(format!(
                    "{listed}, but there is no such directory{here}: {e}"
                )),
            }
        };
        let all = |access: Access| -> Result<Vec<PathBuf>, String> {
            self.list(access).iter().map(|d| one(d, access)).collect()
        };
        Ok(Resolved {
            read: all(Access::Read)?,
            write: all(Access::Write)?,
            dirs: self.clone(),
        })
    }
}

/// The `[fs]` of an `ayu.toml`, if it has one. A list may span lines.
pub fn read(toml: &str) -> Result<Option<Dirs>, String> {
    let Some(lists) = crate::peers::table_lists(toml, "fs", ["read", "write"])? else {
        return Ok(None);
    };
    let mut dirs = Dirs::default();
    for (line, key, value) in lists {
        let list = parse_list(&value, &format!("line {line}: {key}"))?;
        if key == "read" {
            dirs.read = list;
        } else {
            dirs.write = list;
        }
    }
    Ok(Some(dirs))
}

/// The `[fs]` of the project `program` (a file or a directory) belongs to.
pub fn of_program(program: &Path) -> Result<Option<Dirs>, String> {
    match crate::peers::manifest_of(program) {
        Some(toml) => read(&toml).map_err(|e| format!("ayu.toml: [fs]: {e}")),
        None => Ok(None),
    }
}

/// A directory as written, read without the file system: whether it is
/// absolute, and its parts with `.` left out and each `..` taking away the
/// part before it (a relative one may start with `..`).
fn lexical(dir: &str) -> (bool, Vec<String>) {
    let mut absolute = false;
    let mut parts: Vec<String> = Vec::new();
    for c in Path::new(dir).components() {
        match c {
            Component::Prefix(p) => parts.push(p.as_os_str().to_string_lossy().into_owned()),
            Component::RootDir => absolute = true,
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(last) if last != ".." => {
                    parts.pop();
                }
                // `/..` is `/`.
                _ if absolute => {}
                _ => parts.push("..".to_string()),
            },
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
        }
    }
    (absolute, parts)
}

/// Whether the directory `inner` is `outer` or inside it, as written: both
/// absolute or both relative (to the same directory, where the program
/// starts), and `inner`'s parts begin with all of `outer`'s.
fn within(inner: &str, outer: &str) -> bool {
    let (a, i) = lexical(inner);
    let (b, o) = lexical(outer);
    a == b && i.starts_with(&o) && !i[o.len()..].iter().any(|p| p == "..")
}

/// Each listed module's own lists, for a program with `[fs]` (SPEC
/// §13.2): a module whose entry gives it `read` or `write`, with a key its
/// entry leaves out being the program's.
pub fn of_modules(program: &Dirs, deps: &[Dependency]) -> Vec<Dirs> {
    deps.iter()
        .filter_map(|d| {
            let (read, write) = (d.dirs(Access::Read), d.dirs(Access::Write));
            if read.is_none() && write.is_none() {
                return None;
            }
            Some(Dirs {
                read: read.map_or_else(|| program.read.clone(), <[String]>::to_vec),
                write: write.map_or_else(|| program.write.clone(), <[String]>::to_vec),
                module: Some(d.path.clone()),
            })
        })
        .collect()
}

/// Checks the directories each dependency's entry gives against the
/// program's `[fs]` (SPEC §13.2): a dependency may read only within what
/// the program may read or write, and write only within what it may write.
/// The paths are compared as written, both relative to where the program
/// starts. At run time the host holds each call to the lists of the module
/// whose code made it ([`of_modules`], [`crate::owners`]).
pub fn check_dependencies(program: Option<&Dirs>, deps: &[Dependency]) -> Result<(), String> {
    // Without `[fs]` the program, and so each dependency, reads and writes
    // anywhere.
    let Some(program) = program else {
        return Ok(());
    };
    for d in deps {
        for access in [Access::Read, Access::Write] {
            let Some(list) = d.dirs(access) else {
                continue;
            };
            let (allowed, under): (Vec<&String>, &str) = match access {
                Access::Read => (
                    program.read.iter().chain(&program.write).collect(),
                    "read or write",
                ),
                Access::Write => (program.write.iter().collect(), "write"),
            };
            if let Some(dir) = list
                .iter()
                .find(|dir| !allowed.iter().any(|outer| within(dir, outer)))
            {
                return Err(format!(
                    "{} is given {} \"{dir}\", which is not within a directory the program's [fs] lists under {under}: add \"{dir}\" to {} under [fs], or take it out of the dependency's entry",
                    d.path,
                    access.key(),
                    access.key()
                ));
            }
        }
    }
    Ok(())
}

/// `wasm` with `dirs` as its [`SECTION`], at its end.
pub fn embed(wasm: Vec<u8>, dirs: &Dirs) -> Vec<u8> {
    crate::peers::embed_text(wasm, SECTION, &dirs.encode())
}

/// `wasm` with the program's lists and each module's own as its
/// [`SECTION`], at its end: the program's lines, then for each module a
/// line `module <path>` and its lines. A runner from before modules had
/// lists of their own refuses a section with a `module` line.
pub fn embed_all(wasm: Vec<u8>, limits: &FsLimits) -> Vec<u8> {
    let mut text = limits.program.encode();
    for m in &limits.modules {
        text += &format!("module {}\n", m.module.as_deref().unwrap_or_default());
        text += &m.encode();
    }
    crate::peers::embed_text(wasm, SECTION, &text)
}

/// Reads what [`embed_all`] wrote, without the owners of the functions.
pub fn decode_all(text: &str) -> Result<FsLimits, String> {
    let mut program = Dirs::default();
    let mut modules: Vec<Dirs> = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        if let Some(path) = line.strip_prefix("module ") {
            if path.is_empty() || path.contains(' ') {
                return Err(format!("{path:?} is not a module"));
            }
            modules.push(Dirs {
                module: Some(path.to_string()),
                ..Dirs::default()
            });
            continue;
        }
        modules
            .last_mut()
            .unwrap_or(&mut program)
            .decode_line(line)?;
    }
    Ok(FsLimits {
        program: std::sync::Arc::new(program),
        modules: modules.into_iter().map(std::sync::Arc::new).collect(),
        owners: None,
    })
}

/// The directories a module carries (see [`embed`]): `None` for a program
/// without `[fs]`. A section that does not read is an error, not no limits.
pub fn in_module(wasm: &[u8]) -> Result<Option<Dirs>, String> {
    limits_in_module(wasm).map(|l| l.map(|l| (*l.program).clone()))
}

/// The program's directories and each module's own that a module carries
/// (see [`embed_all`]), with the owners of its functions
/// ([`crate::owners`]): `None` for a program without `[fs]`.
pub fn limits_in_module(wasm: &[u8]) -> Result<Option<FsLimits>, String> {
    let what = "the program's [fs] (its ayu:fs section)";
    let mut limits = match crate::peers::section_text(wasm, SECTION) {
        Ok(None) => return Ok(None),
        Err(()) => return Err(format!("{what} is not text")),
        Ok(Some(text)) => decode_all(&text).map_err(|e| format!("{what}: {e}"))?,
    };
    if !limits.modules.is_empty() {
        let owners = crate::owners::Owners::in_module(wasm)?.ok_or_else(|| {
            format!(
                "{what} has modules' lists, and the module does not say which function is whose"
            )
        })?;
        limits.owners = Some(std::sync::Arc::new(owners));
    }
    Ok(Some(limits))
}

/// A program's `[fs]` as the host holds it ([`Dirs::resolve`]): each
/// directory absolute and canonical.
#[derive(Debug, Clone)]
pub struct Resolved {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
    /// As written, for the errors.
    dirs: Dirs,
}

impl Resolved {
    /// Where a call that does `access` to the file at `path` (as the
    /// program gave it) goes: its canonical path, if that is inside a
    /// directory listed for it (`write` counts for reading too); else the
    /// error the call gives.
    pub fn check(&self, path: &str, access: Access) -> Result<PathBuf, String> {
        let inside = |dirs: &[PathBuf], p: &Path| dirs.iter().any(|d| p.starts_with(d));
        if let Some(p) = canonical(Path::new(path)) {
            let ok = match access {
                Access::Read => inside(&self.read, &p) || inside(&self.write, &p),
                Access::Write => inside(&self.write, &p),
            };
            if ok {
                return Ok(p);
            }
        }
        let (read, write) = (shown(&self.dirs.read), shown(&self.dirs.write));
        if let Some(m) = &self.dirs.module {
            return Err(match access {
                Access::Write => format!("{path} is outside {m}'s write ({write}) in ayu.toml"),
                Access::Read => {
                    format!("{path} is outside {m}'s read ({read}) and write ({write}) in ayu.toml")
                }
            });
        }
        Err(match access {
            Access::Write => format!("{path} is outside [fs] write ({write})"),
            Access::Read if self.dirs.write.is_empty() => {
                format!("{path} is outside [fs] read ({read})")
            }
            Access::Read => format!("{path} is outside [fs] read ({read}) and write ({write})"),
        })
    }
}

/// The canonical path of `path`: absolute, with `..` and every symbolic
/// link resolved. For a file that is not there yet (one about to be
/// written), the canonical path of the nearest directory above it that is,
/// with the names below it. `None` when that cannot be told without
/// guessing: a symbolic link that leads nowhere (a write would follow it,
/// to wherever it points), or a `..` below a directory that is not there.
fn canonical(path: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::fs::canonicalize(path) {
        return Some(p);
    }
    let mut names = Vec::new();
    let mut at = path;
    loop {
        // There, but not to be resolved: a link to nothing.
        if std::fs::symlink_metadata(at).is_ok() {
            return None;
        }
        // `None` for a path that ends in `..`.
        names.push(at.file_name()?);
        at = match at.parent()? {
            p if p.as_os_str().is_empty() => Path::new("."),
            p => p,
        };
        if let Ok(mut p) = std::fs::canonicalize(at) {
            p.extend(names.iter().rev());
            return Some(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(read: &[&str], write: &[&str]) -> Dirs {
        Dirs {
            read: read.iter().map(|s| s.to_string()).collect(),
            write: write.iter().map(|s| s.to_string()).collect(),
            module: None,
        }
    }

    #[test]
    fn fs_tables_are_read_and_checked() {
        let toml = "[package]\nname = \"x\"\n\n[fs]\nread = [\"data\", \"/etc/ssl/certs\"] # inputs\nwrite = [\n  \"out\", # results\n  \"/tmp/app\",\n]\n\n[lint]\n";
        let d = read(toml).unwrap().unwrap();
        assert_eq!(d, dirs(&["data", "/etc/ssl/certs"], &["out", "/tmp/app"]));
        assert_eq!(Dirs::decode(&d.encode()), Ok(d));
        assert_eq!(read("[package]\nname = \"x\"\n"), Ok(None));
        // A key left out is an empty list.
        assert_eq!(
            read("[fs]\nread = [\"data\"]\n"),
            Ok(Some(dirs(&["data"], &[])))
        );
        assert_eq!(read("[fs]\n"), Ok(Some(Dirs::default())));
        let err = |t: &str| read(t).unwrap_err();
        assert!(err("[fs]\nread = \"data\"\n").contains("must be a list of strings"));
        assert!(err("[fs]\nread = [\"\"]\n").contains("line 2: read: \"\" is not a directory"));
        assert!(err("[fs]\nallow = []\n").contains("[fs] has read and write, not \"allow\""));
        assert!(err("[fs]\nwrite = [\n\"out\",\n").contains("not closed"));
        assert!(err("[fs]\nread = []\nread = [\"a\"]\n").contains("gives read twice"));
        assert!(err("[fs]\n[fs]\n").contains("twice"));
        assert!(
            Dirs::decode("exec /bin\n")
                .unwrap_err()
                .contains("newer ayu")
        );
    }

    #[test]
    fn modules_carry_their_dirs() {
        let wasm = wasm_encoder::Module::new().finish();
        assert_eq!(in_module(&wasm), Ok(None));
        let d = dirs(&["data dir"], &["out"]);
        let with = embed(wasm.clone(), &d);
        assert!(wasmparser::Validator::new().validate_all(&with).is_ok());
        assert_eq!(in_module(&with), Ok(Some(d)));
        // An empty [fs] is a limit too: no file at all.
        assert_eq!(
            in_module(&embed(wasm, &Dirs::default())),
            Ok(Some(Dirs::default()))
        );
    }

    #[test]
    fn directories_are_within_others_by_whole_parts() {
        assert!(within("data", "data"));
        assert!(within("data/in", "data"));
        assert!(within("./data/in/", "data"));
        assert!(within("data/in", "."));
        assert!(within("/data/in", "/data"));
        assert!(within("/etc/../data/x", "/data"));
        assert!(!within("data2", "data"));
        assert!(!within("/data2", "/data"));
        assert!(!within("data/../secret", "data"));
        assert!(!within("..", "."));
        assert!(!within("../../x", ".."));
        assert!(within("../x", ".."));
        // A relative directory and an absolute one are not compared.
        assert!(!within("/abs/data", "data"));
        assert!(!within("data", "/"));
    }

    /// A directory of its own under the system's temporary one, canonical.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ayu-dirs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn paths_are_held_to_the_directories() {
        let root = scratch("check");
        for d in ["data", "data2", "out", "ro"] {
            std::fs::create_dir(root.join(d)).unwrap();
        }
        std::fs::write(root.join("data/a.txt"), "a").unwrap();
        std::fs::write(root.join("secret.txt"), "s").unwrap();
        std::fs::write(root.join("data2/b.txt"), "b").unwrap();
        let s = |p: &str| root.join(p).display().to_string();
        let limits = dirs(&[&s("data"), &s("ro")], &[&s("out")])
            .resolve()
            .unwrap();
        let read = |p: &str| limits.check(&s(p), Access::Read);
        let write = |p: &str| limits.check(&s(p), Access::Write);
        assert_eq!(read("data/a.txt"), Ok(root.join("data/a.txt")));
        assert_eq!(read("data"), Ok(root.join("data")));
        // Not there yet: inside by its parent.
        assert_eq!(read("data/new.txt"), Ok(root.join("data/new.txt")));
        assert_eq!(write("out/x/y.txt"), Ok(root.join("out/x/y.txt")));
        // Write implies read.
        assert!(read("out/z.txt").is_ok());
        // Whole parts: data2 is not in data.
        assert!(read("data2/b.txt").is_err());
        // `..` is resolved before the check.
        assert!(read("data/../secret.txt").is_err());
        assert!(read("data/missing/../../secret.txt").is_err());
        assert_eq!(read("data/../data/a.txt"), Ok(root.join("data/a.txt")));
        // Read is not write.
        assert_eq!(
            write("data/a.txt").unwrap_err(),
            format!("{} is outside [fs] write ({})", s("data/a.txt"), s("out"))
        );
        assert_eq!(
            read("secret.txt").unwrap_err(),
            format!(
                "{} is outside [fs] read ({}, {}) and write ({})",
                s("secret.txt"),
                s("data"),
                s("ro"),
                s("out")
            )
        );
        // A directory that is not there stops the start.
        let missing = s("nowhere");
        let err = dirs(&[&missing], &[]).resolve().unwrap_err();
        assert!(
            err.starts_with(&format!(
                "[fs] in ayu.toml lists {missing:?} under read, but there is no such directory: "
            )),
            "{err}"
        );
        let file = s("secret.txt");
        assert!(
            dirs(&[], &[&file])
                .resolve()
                .unwrap_err()
                .contains("which is a file, not a directory")
        );
        // An empty list allows nothing.
        let none = Dirs::default().resolve().unwrap();
        assert_eq!(
            none.check(&s("data/a.txt"), Access::Read).unwrap_err(),
            format!("{} is outside [fs] read (none)", s("data/a.txt"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_before_the_check() {
        let root = scratch("links");
        for d in ["data", "out"] {
            std::fs::create_dir(root.join(d)).unwrap();
        }
        std::fs::write(root.join("secret.txt"), "s").unwrap();
        std::fs::write(root.join("data/a.txt"), "a").unwrap();
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(root.join(to), root.join(at));
        link("secret.txt", "data/escape.txt").unwrap();
        link("data/a.txt", "data/inside.txt").unwrap();
        link(".", "data/up").unwrap();
        link("nowhere.txt", "out/dangling.txt").unwrap();
        let s = |p: &str| root.join(p).display().to_string();
        let limits = dirs(&[&s("data")], &[&s("out")]).resolve().unwrap();
        // A link inside that points outside is refused.
        assert!(limits.check(&s("data/escape.txt"), Access::Read).is_err());
        assert!(
            limits
                .check(&s("data/up/secret.txt"), Access::Read)
                .is_err()
        );
        assert!(limits.check(&s("data/up/new.txt"), Access::Read).is_err());
        // One that stays inside is where it points.
        assert_eq!(
            limits.check(&s("data/inside.txt"), Access::Read),
            Ok(root.join("data/a.txt"))
        );
        // A link to nothing would be written through to where it points.
        assert!(limits.check(&s("out/dangling.txt"), Access::Write).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn modules_dirs_travel_after_the_programs_and_name_the_module() {
        let program = dirs(&["data"], &["out"]);
        let mut csv = Dependency::new(
            "github.com/example/csv",
            crate::module::Version(1, 0, 0),
            crate::effects::Effects::one(crate::effects::Effect::Fs),
        );
        csv.read = Some(vec!["data/in".to_string()]);
        let modules = of_modules(&program, &[csv]);
        // The key its entry leaves out is the program's.
        assert_eq!(modules[0].write, ["out"]);
        let limits = FsLimits {
            program: std::sync::Arc::new(program),
            modules: modules.into_iter().map(std::sync::Arc::new).collect(),
            owners: None,
        };
        let wasm = embed_all(wasm_encoder::Module::new().finish(), &limits);
        assert!(
            limits_in_module(&wasm)
                .unwrap_err()
                .contains("which function is whose")
        );
        let text = crate::peers::section_text(&wasm, SECTION).unwrap().unwrap();
        assert_eq!(
            text,
            "read data\nwrite out\nmodule github.com/example/csv\nread data/in\nwrite out\n"
        );
        assert!(Dirs::decode(&text).unwrap_err().contains("newer ayu"));
        let back = decode_all(&text).unwrap();
        assert_eq!(back.modules, limits.modules);
        // Its refusal and its missing directory name it.
        let tmp = std::env::temp_dir();
        let module = Dirs {
            read: vec![tmp.display().to_string()],
            write: Vec::new(),
            module: Some("github.com/example/csv".to_string()),
        };
        assert_eq!(
            module
                .resolve()
                .unwrap()
                .check("/nowhere/x", Access::Write)
                .unwrap_err(),
            "/nowhere/x is outside github.com/example/csv's write (none) in ayu.toml"
        );
        let gone = Dirs {
            read: vec!["/no/such/dir/ayu".to_string()],
            ..module
        };
        assert!(
            gone.resolve()
                .unwrap_err()
                .starts_with("ayu.toml gives github.com/example/csv read \"/no/such/dir/ayu\", but there is no such directory: ")
        );
    }
}
