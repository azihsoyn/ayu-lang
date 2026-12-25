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
//! - **What keeps the frames honest.** A lost frame would make a module's
//!   call the program's. The compiler does not expand one owner's function
//!   in place inside another's ([`unit`]), and nothing in the code it makes
//!   ends a frame early (no `return_call`; should one come, never across
//!   owners). The host compiles a module with owners without Cranelift's
//!   inlining (`GREENT_INLINING`), whose inlined frames are not in a
//!   backtrace, and refuses one whose name section does not name each owned
//!   function exactly once ([`Owners::in_module`]).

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
/// is laid out, which is the host's. Only functions compiled are listed: one
/// nothing calls is not named, and never on a stack.
pub fn section(program: &TProgram, deps: &[Dependency]) -> String {
    let mut out = String::new();
    let live = crate::codegen::reachable(program);
    for (f, _) in program.funcs.iter().zip(&live).filter(|(_, l)| **l) {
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
    let ends = crate::entry::Ends::of_program(program);
    embed_limits_with(path, ends, wasm, |deps| Ok(section(program, deps)))
}

/// [`embed_limits`] for a module this compiler did not compile (`ayu build
/// --selfhost`), with how its `main` ends as its compiler said: `owners`
/// gives which function is whose, from this compiler's own check of the
/// program, and is called only when a module has lists of its own. The
/// limits themselves are read from `ayu.toml` here, whichever compiler made
/// the code.
pub fn embed_limits_with(
    path: &Path,
    ends: Option<crate::entry::Ends>,
    wasm: Vec<u8>,
    owners: impl FnOnce(&[Dependency]) -> Result<String, String>,
) -> Result<Vec<u8>, String> {
    let (net, fs, deps) = of_program(path)?;
    let per_module = net.as_ref().is_some_and(|n| !n.modules.is_empty())
        || fs.as_ref().is_some_and(|f| !f.modules.is_empty());
    let owners = if per_module {
        Some(owners(&deps)?)
    } else {
        None
    };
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
    // The versions of outside standards it writes (SPEC §13.8), warned
    // about once per process when the manifest does not say.
    let (otel, warning) = crate::semconv::of_program(path)?;
    if let Some(warning) = warning {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| eprintln!("warning: ayu.toml {warning}"));
    }
    wasm = crate::peers::embed_text(wasm, crate::semconv::SECTION, &otel.encode());
    // The programs it may run (SPEC §12.5); without the list, none.
    if let Some(procs) = crate::procs::of_program(path)? {
        wasm = crate::peers::embed_text(wasm, crate::procs::SECTION, &procs.encode());
    }
    // How `main` ends, for the exit status (SPEC §6.1).
    if let Some(ends) = ends {
        wasm = crate::peers::embed_text(wasm, crate::entry::SECTION, ends.encode());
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

    /// The owners a module carries, if it carries them. The host knows a
    /// frame's function by the name in the module's name section, so each
    /// owned function must be there under exactly one index: a module
    /// whose names were stripped or changed is refused, not run with every
    /// call taken for the program's.
    pub fn in_module(wasm: &[u8]) -> Result<Option<Owners>, String> {
        let owners = match crate::peers::section_text(wasm, SECTION) {
            Ok(None) => return Ok(None),
            Err(()) => return Err("the module's ayu:owners section is not text".to_string()),
            Ok(Some(text)) => Owners::decode(&text)
                .map_err(|e| format!("the module's ayu:owners section: {e}"))?,
        };
        let named = function_names(wasm)
            .map_err(|e| format!("the module's name section does not read: {e}"))?;
        let mut count: HashMap<&str, usize> = HashMap::new();
        for n in &named {
            *count.entry(n.as_str()).or_default() += 1;
        }
        for name in owners.by_name.keys() {
            match count.get(name.as_str()) {
                Some(1) => {}
                None => {
                    return Err(format!(
                        "the module's ayu:owners names {name:?}, and its name section does not \
                         (were its names stripped?): the host could not tell whose its calls are"
                    ));
                }
                Some(_) => {
                    return Err(format!(
                        "the module's name section gives {name:?} to more than one function: \
                         the host could not tell whose its calls are"
                    ));
                }
            }
        }
        Ok(Some(owners))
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

/// A module of a name section alone, naming functions `0..` `names`.
#[cfg(test)]
pub(crate) fn naming(names: &[&str]) -> Vec<u8> {
    let mut map = wasm_encoder::NameMap::new();
    for (k, n) in names.iter().enumerate() {
        map.append(k as u32, n);
    }
    let mut section = wasm_encoder::NameSection::new();
    section.functions(&map);
    let mut m = wasm_encoder::Module::new();
    m.section(&section);
    m.finish()
}

/// The function names of `wasm`'s name section, one per entry.
fn function_names(wasm: &[u8]) -> Result<Vec<String>, wasmparser::BinaryReaderError> {
    let mut names = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::CustomSection(c) = payload?
            && let wasmparser::KnownCustom::Name(reader) = c.as_known()
        {
            for sub in reader {
                if let wasmparser::Name::Function(map) = sub? {
                    for n in map {
                        names.push(n?.name.to_string());
                    }
                }
            }
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    /// A module of the functions `names` (bodies empty) and owners `owners`.
    fn module(names: &[&str], owners: Option<&str>) -> Vec<u8> {
        use wasm_encoder::*;
        let mut m = Module::new();
        let mut types = TypeSection::new();
        types.ty().function([], []);
        m.section(&types);
        let mut funcs = FunctionSection::new();
        let mut code = CodeSection::new();
        let mut map = NameMap::new();
        for (k, n) in names.iter().enumerate() {
            funcs.function(0);
            let mut f = Function::new([]);
            f.instructions().end();
            code.function(&f);
            map.append(k as u32, n);
        }
        m.section(&funcs);
        m.section(&code);
        let mut section = NameSection::new();
        section.functions(&map);
        m.section(&section);
        if let Some(o) = owners {
            m.section(&CustomSection {
                name: SECTION.into(),
                data: o.as_bytes().into(),
            });
        }
        m.finish()
    }

    #[test]
    fn owners_need_each_owned_name_once_in_the_name_section() {
        let ok = module(&["main", "alpha.get"], Some(". main\nm alpha.get\n"));
        assert!(Owners::in_module(&ok).unwrap().is_some());
        assert_eq!(Owners::in_module(&module(&["main"], None)).unwrap(), None);
        let missing = module(&["main"], Some(". main\nm alpha.get\n"));
        assert!(
            Owners::in_module(&missing)
                .unwrap_err()
                .contains("stripped")
        );
        let twice = module(
            &["main", "alpha.get", "alpha.get"],
            Some(". main\nm alpha.get\n"),
        );
        assert!(
            Owners::in_module(&twice)
                .unwrap_err()
                .contains("more than one")
        );
        // Names no one owns (std's, the prelude's, the compiler's helpers)
        // may repeat, as copies of one function under its name do, and a
        // frame of one is skipped like any no one's.
        let copies = module(
            &["main", "std.copy", "alpha.get", "std.copy"],
            Some(". main\nm alpha.get\n"),
        );
        let owners = Owners::in_module(&copies).unwrap().unwrap();
        assert_eq!(
            owners.caller([Some("std.copy"), Some("alpha.get"), Some("main")]),
            Some("m")
        );
        assert_eq!(owners.caller([Some("std.copy"), None, Some("main")]), None);
    }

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
