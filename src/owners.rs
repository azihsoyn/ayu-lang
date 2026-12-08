//! Whose code makes a call (SPEC §12.5, "Each module held to its own
//! lists"): the program, or a dependency the project lists in its
//! `ayu.toml` (SPEC §13.2), so that the host can hold a `Net` or `Fs` call
//! to the lists of the module whose code made it.
//!
//! - **The rule.** A call is the code's of the innermost frame on its task's
//!   stack that belongs to the program (its own packages) or to a module the
//!   project lists. The standard packages, the prelude, the compiler's own
//!   helpers and modules the project does not list itself are not anyone's:
//!   they run for whoever called them, as a module the project does not list
//!   runs inside the budget of the modules that use it (SPEC §13.2). So a
//!   dependency's function that calls `std/http` is the dependency's call,
//!   and a closure is the code's of the package that wrote it, wherever it
//!   is called from. A stack with no such frame is the program's.
//! - **The mechanism.** The compiler knows each function's package, and
//!   writes into the module which function belongs to whom: the custom
//!   section [`SECTION`], a line `<owner> <function name>` for each that is
//!   someone's ([`section`]). The host reads it, and only when a module
//!   has lists of its own does a `Net` or `Fs` call look at its stack
//!   ([`Owners::caller`]), so code that does not touch them pays nothing,
//!   and the calls themselves only a walk over their frames.
//! - **What keeps the frames honest.** The compiler does not expand one
//!   owner's function in place inside another's ([`unit`]), and nothing in
//!   the code it makes ends a frame early (no tail calls).

use crate::module::{Dependency, module_of};
use crate::typeck::{TFunc, TProgram};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The custom section that says which function belongs to whom.
pub const SECTION: &str = "ayu:owners";

/// Who a function belongs to, for the limits of `[net]` and `[fs]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// No one's: the standard packages, the prelude, the compiler's helpers,
    /// and modules the project does not list. It runs for its caller.
    Std,
    /// The program's own packages.
    Program,
    /// A module the project lists in its `ayu.toml`, by its path.
    Module(String),
}

/// Which code a function is, for expanding calls in place: `None` for the
/// standard packages and the prelude, which run for their caller; else its
/// module, or `""` for the program's own packages. The compiler expands a
/// call in place only within one of these (or of `None`), so that each
/// frame on a stack is the code of one owner.
pub fn unit(f: &TFunc) -> Option<&str> {
    if f.prelude || f.package.starts_with("std/") {
        return None;
    }
    Some(module_of(&f.package).unwrap_or(""))
}

/// Who a function of the program belongs to, given the modules the project
/// lists.
pub fn owner_of(f: &TFunc, deps: &[Dependency]) -> Owner {
    match unit(f) {
        None => Owner::Std,
        Some("") => Owner::Program,
        Some(m) if deps.iter().any(|d| d.path == m) => Owner::Module(m.to_string()),
        // A module the project does not list runs for the one that uses it.
        Some(_) => Owner::Std,
    }
}

/// The text of [`SECTION`] for `program`: a line `<owner> <name>` for each
/// function that is someone's, the owner being `.` (the program) or a
/// module's path, and the name the one the module's name section gives it.
/// A function not listed is no one's. Names, not indices: every runtime's
/// frames carry the name, and an index depends on how the module that runs
/// is laid out, which is the host's.
pub fn section(program: &TProgram, deps: &[Dependency]) -> String {
    let mut out = String::new();
    for f in &program.funcs {
        match owner_of(f, deps) {
            Owner::Std => {}
            Owner::Program => out.push_str(&format!(". {}\n", f.name)),
            Owner::Module(m) => out.push_str(&format!("{m} {}\n", f.name)),
        }
    }
    out
}

/// A program's `[net]` and `[fs]` (each `None` without its table), and the
/// modules its project lists.
pub type ProgramLimits = (
    Option<crate::peers::NetLimits>,
    Option<crate::dirs::FsLimits>,
    Vec<Dependency>,
);

/// The program's `[net]` and `[fs]`, each with the listed modules' own
/// lists, from the `ayu.toml` of the project `path` (a file or a
/// directory) belongs to. A module's lists are there only when the program
/// has the table: without it, nothing is limited.
pub fn of_program(path: &Path) -> Result<ProgramLimits, String> {
    let deps = match crate::peers::manifest_of(path) {
        Some(toml) => crate::module::dependencies(&toml).map_err(|e| format!("ayu.toml: {e}"))?,
        None => Vec::new(),
    };
    let net = crate::peers::of_program(path)?.map(|p| {
        let modules = crate::peers::of_modules(&p, &deps);
        Limits {
            program: Arc::new(p),
            modules: modules.into_iter().map(Arc::new).collect(),
            owners: None,
        }
    });
    let fs = crate::dirs::of_program(path)?.map(|d| {
        let modules = crate::dirs::of_modules(&d, &deps);
        Limits {
            program: Arc::new(d),
            modules: modules.into_iter().map(Arc::new).collect(),
            owners: None,
        }
    });
    Ok((net, fs, deps))
}

/// `wasm`, compiled from `program` at `path`, with the limits of its
/// `ayu.toml` in it (SPEC §12.5): `[net]` as the section `ayu:net`, `[fs]`
/// as `ayu:fs`, each with the listed modules' own lists, and when a module
/// has lists of its own, which function is whose ([`SECTION`]). What
/// carries the limits to `ayu run`, an executable and a replay.
pub fn embed_limits(path: &Path, program: &TProgram, wasm: Vec<u8>) -> Result<Vec<u8>, String> {
    let (net, fs, deps) = of_program(path)?;
    let per_module = net.as_ref().is_some_and(|n| !n.modules.is_empty())
        || fs.as_ref().is_some_and(|f| !f.modules.is_empty());
    let owners = per_module.then(|| section(program, &deps));
    let mut wasm = wasm;
    if let Some(net) = &net {
        wasm = crate::peers::embed_all(wasm, net);
    }
    if let Some(fs) = &fs {
        wasm = crate::dirs::embed_all(wasm, fs);
    }
    if let Some(owners) = owners {
        wasm = crate::peers::embed_text(wasm, SECTION, &owners);
    }
    Ok(wasm)
}

/// What the host reads of [`SECTION`]: the owner of each function that is
/// someone's, by its name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Owners {
    /// `None` for the program's, `Some(k)` for the module `modules[k]`'s.
    by_name: HashMap<String, Option<usize>>,
    modules: Vec<String>,
}

impl Owners {
    /// Reads what [`section`] wrote.
    pub fn decode(text: &str) -> Result<Owners, String> {
        let mut owners = Owners::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let (owner, name) = line
                .split_once(' ')
                .filter(|(o, n)| !o.is_empty() && !n.is_empty())
                .ok_or_else(|| format!("{line:?} is not a function's owner"))?;
            let who = match owner {
                "." => None,
                m => Some(match owners.modules.iter().position(|n| n == m) {
                    Some(k) => k,
                    None => {
                        owners.modules.push(m.to_string());
                        owners.modules.len() - 1
                    }
                }),
            };
            owners.by_name.insert(name.to_string(), who);
        }
        Ok(owners)
    }

    /// The owners a module carries, if it carries them.
    pub fn in_module(wasm: &[u8]) -> Result<Option<Owners>, String> {
        match crate::peers::section_text(wasm, SECTION) {
            Ok(None) => Ok(None),
            Err(()) => Err("the module's ayu:owners section is not text".to_string()),
            Ok(Some(text)) => Owners::decode(&text)
                .map(Some)
                .map_err(|e| format!("the module's ayu:owners section: {e}")),
        }
    }

    /// Whose code made a call whose stack holds the functions named
    /// `frames`, innermost first: the module of the first that is someone's,
    /// `None` for the program (also when none is).
    pub fn caller<'a>(&self, frames: impl IntoIterator<Item = Option<&'a str>>) -> Option<&str> {
        for name in frames.into_iter().flatten() {
            if let Some(who) = self.by_name.get(name) {
                return who.map(|k| self.modules[k].as_str());
            }
        }
        None
    }
}

/// Lists that hold whose code a call is: `[net]`'s peers or `[fs]`'s
/// directories.
pub trait Owned {
    /// The module the lists are of, or `None` for the program's.
    fn module(&self) -> Option<&str>;
}

/// The program's lists and each listed module's own (SPEC §13.2), with
/// what tells a call's owner.
#[derive(Debug, Clone)]
pub struct Limits<T> {
    pub program: Arc<T>,
    /// The modules with lists of their own; another module's calls are held
    /// to the program's.
    pub modules: Vec<Arc<T>>,
    /// Which function belongs to whom: `Some` when `modules` is not empty.
    pub owners: Option<Arc<Owners>>,
}

impl<T: Owned> Limits<T> {
    /// The program's lists alone.
    pub fn only(program: T) -> Limits<T> {
        Limits {
            program: Arc::new(program),
            modules: Vec::new(),
            owners: None,
        }
    }

    /// The lists of `module` (`None`, the program), which are the program's
    /// when it has none of its own.
    pub fn of(&self, module: Option<&str>) -> Arc<T> {
        module
            .and_then(|m| self.modules.iter().find(|l| l.module() == Some(m)))
            .unwrap_or(&self.program)
            .clone()
    }

    /// Whether a call's stack must be read to know which lists hold it.
    pub fn per_module(&self) -> Option<&Owners> {
        self.owners.as_deref().filter(|_| !self.modules.is_empty())
    }

    /// The same limits with each list made into another, as the host makes
    /// `[fs]`'s directories canonical when a run starts.
    pub fn try_map<U, E>(&self, mut f: impl FnMut(&T) -> Result<U, E>) -> Result<Limits<U>, E> {
        Ok(Limits {
            program: Arc::new(f(&self.program)?),
            modules: self
                .modules
                .iter()
                .map(|m| f(m).map(Arc::new))
                .collect::<Result<_, E>>()?,
            owners: self.owners.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owners_read_back_and_tell_the_innermost_frame_that_is_someones() {
        let owners = Owners::decode(
            ". main\n. main.fn1\ngithub.com/a/csv github.com/a/csv.parse\ngithub.com/b/pay github.com/b/pay.charge[Map[String, Int]]\n",
        )
        .unwrap();
        let names = |n: &[&'static str]| n.iter().map(|n| Some(*n)).collect::<Vec<_>>();
        // Innermost first: std's frames above the module's function.
        assert_eq!(
            owners.caller(names(&[
                "std/http:exchange",
                "github.com/a/csv.parse",
                "main"
            ])),
            Some("github.com/a/csv")
        );
        assert_eq!(
            owners.caller(names(&[
                "github.com/b/pay.charge[Map[String, Int]]",
                "main"
            ])),
            Some("github.com/b/pay")
        );
        // The program's closure, called by a module's function.
        assert_eq!(
            owners.caller(names(&["read_file", "main.fn1", "github.com/a/csv.parse"])),
            None
        );
        // Only helpers and std, or frames without names: the program's.
        assert_eq!(owners.caller(names(&["read_file", "ayu.alloc"])), None);
        assert_eq!(
            owners.caller([None, Some("github.com/a/csv.parse")]),
            Some("github.com/a/csv")
        );
        assert!(Owners::decode("main\n").is_err());
    }
}
