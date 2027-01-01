//! The checks of the standard packages that the verifier proves, worked out
//! when the compiler is built (SPEC §7.1, "Proved once for every build").
//!
//! The standard packages are built into the compiler, so what `--verify`
//! proves of them is the same for every program. Each package's
//! `ayu.proofs` (`src/std/<name>/ayu.proofs`, SPEC §13.10) lists those
//! checks under a hash of what its proofs rest on: its own files, those of
//! the standard packages it imports, and the parts of the prelude its
//! functions reach.
//! A build of any program leaves them out, as `ayu build --verify` would; a
//! package whose sources no longer match its hash (edited, and its proofs
//! not written again) keeps all of its checks: the hash is of the sources
//! built into this compiler, so it is checked by every build, not only by
//! the test. `tests/std_proofs.rs` fails when a hash is stale; with
//! `-- --ignored` it also checks that the verifier refutes nothing listed,
//! and with `AYU_BLESS=1` writes the files again.
//!
//! A check is named by its function, its kind, its text and which of the
//! function's checks of that kind and text it is, so that a file does not
//! depend on the program it was worked out in.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, OnceLock};

use crate::typeck::{ArrayOp, Callee, TExprKind, TProgram};

/// A check: function, kind, text, and which of the function's checks of
/// that kind and text it is.
type Key = (String, String, String, usize);

/// A package's `ayu.proofs` (SPEC §13.10), read.
#[derive(Debug, Clone, PartialEq)]
pub struct Proofs {
    /// The solver that proved them, `Z3 5.4.1`.
    pub solver: String,
    /// What the proofs rest on, hashed: 16 hex digits.
    pub hash: String,
    /// The prelude functions the package's functions reach, which the hash
    /// covers.
    pub prelude: Vec<String>,
    /// The checks proved.
    pub proved: Vec<Key>,
}

impl Proofs {
    /// Reads an `ayu.proofs`: a TOML document of `solver`, `hash`,
    /// `prelude` and `proved`, as [`Proofs::write`] makes it.
    pub fn parse(text: &str) -> Result<Proofs, String> {
        let table = toml::document(text)?;
        let string = |key: &str| match table.iter().find(|(k, _)| k == key) {
            Some((_, toml::Value::String(s))) => Ok(s.clone()),
            _ => Err(format!("`{key}` is not a string")),
        };
        let array = |key: &str| match table.iter().find(|(k, _)| k == key) {
            Some((_, toml::Value::Array(a))) => Ok(a.clone()),
            _ => Err(format!("`{key}` is not an array")),
        };
        let prelude = array("prelude")?
            .into_iter()
            .map(|v| match v {
                toml::Value::String(s) => Ok(s),
                _ => Err("`prelude` holds a value that is not a string".to_string()),
            })
            .collect::<Result<_, _>>()?;
        let mut proved = Vec::new();
        for v in array("proved")? {
            let toml::Value::Table(t) = v else {
                return Err("`proved` holds a value that is not a table".to_string());
            };
            let field = |key: &str| t.iter().find(|(k, _)| k == key).map(|(_, v)| v);
            match (field("fn"), field("kind"), field("nth"), field("check")) {
                (
                    Some(toml::Value::String(func)),
                    Some(toml::Value::String(kind)),
                    Some(toml::Value::Int(nth)),
                    Some(toml::Value::String(check)),
                ) if *nth >= 0 => {
                    proved.push((func.clone(), kind.clone(), check.clone(), *nth as usize))
                }
                _ => {
                    return Err(
                        "a check of `proved` needs `fn`, `kind`, `nth` and `check`".to_string()
                    );
                }
            }
        }
        Ok(Proofs {
            solver: string("solver")?,
            hash: string("hash")?,
            prelude,
            proved,
        })
    }

    /// The file for the package `path`.
    pub fn write(&self, path: &str) -> String {
        let q = toml::quote;
        let mut out = format!(
            "# The checks of {path} that the verifier proves, which every build leaves out (SPEC §13.10).\n# Written by `AYU_BLESS=1 cargo test --test std_proofs -- --ignored`; do not edit.\n"
        );
        out += &format!("solver = {}\nhash = {}\n", q(&self.solver), q(&self.hash));
        if self.prelude.is_empty() {
            out += "prelude = []\n";
        } else {
            out += "prelude = [\n";
            for p in &self.prelude {
                out += &format!("  {},\n", q(p));
            }
            out += "]\n";
        }
        if self.proved.is_empty() {
            out += "proved = []\n";
        } else {
            out += "proved = [\n";
            for (func, kind, check, nth) in &self.proved {
                out += &format!(
                    "  {{ fn = {}, kind = {}, nth = {nth}, check = {} }},\n",
                    q(func),
                    q(kind),
                    q(check)
                );
            }
            out += "]\n";
        }
        out
    }

    /// Whether the hash is that of the sources of `path` built in.
    fn current(&self, path: &str) -> bool {
        source_hash(path, &self.prelude)
            .map(|h| format!("{h:016x}"))
            .as_deref()
            == Some(self.hash.as_str())
    }
}

/// The part of TOML that an `ayu.proofs` is written in: keys with strings,
/// integers, arrays and inline tables, and comments.
mod toml {
    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        String(String),
        Int(i64),
        Array(Vec<Value>),
        Table(Vec<(String, Value)>),
    }

    /// A string as TOML writes it.
    pub fn quote(s: &str) -> String {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out += "\\\"",
                '\\' => out += "\\\\",
                '\n' => out += "\\n",
                '\t' => out += "\\t",
                c if c.is_control() => out += &format!("\\u{:04X}", c as u32),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    struct Reader<'a> {
        chars: std::iter::Peekable<std::str::Chars<'a>>,
        line: usize,
    }

    impl Reader<'_> {
        fn error<T>(&self, what: &str) -> Result<T, String> {
            Err(format!("line {}: {what}", self.line))
        }

        /// Skips spaces, and with `lines` also line ends and comments.
        fn skip(&mut self, lines: bool) {
            while let Some(&c) = self.chars.peek() {
                match c {
                    ' ' | '\t' | '\r' => {}
                    '\n' if lines => self.line += 1,
                    '#' if lines => {
                        while self.chars.peek().is_some_and(|&c| c != '\n') {
                            self.chars.next();
                        }
                        continue;
                    }
                    _ => return,
                }
                self.chars.next();
            }
        }

        fn key(&mut self) -> Result<String, String> {
            let mut key = String::new();
            while let Some(&c) = self.chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    key.push(c);
                    self.chars.next();
                } else {
                    break;
                }
            }
            if key.is_empty() {
                return self.error("a key was expected");
            }
            self.skip(false);
            if self.chars.next() != Some('=') {
                return self.error("`=` was expected after a key");
            }
            self.skip(false);
            Ok(key)
        }

        fn value(&mut self) -> Result<Value, String> {
            match self.chars.peek() {
                Some('"') => {
                    self.chars.next();
                    let mut s = String::new();
                    loop {
                        match self.chars.next() {
                            Some('"') => return Ok(Value::String(s)),
                            Some('\\') => match self.chars.next() {
                                Some('n') => s.push('\n'),
                                Some('t') => s.push('\t'),
                                Some('"') => s.push('"'),
                                Some('\\') => s.push('\\'),
                                Some('u') => {
                                    let hex: String =
                                        (0..4).filter_map(|_| self.chars.next()).collect();
                                    match u32::from_str_radix(&hex, 16)
                                        .ok()
                                        .and_then(char::from_u32)
                                    {
                                        Some(c) => s.push(c),
                                        None => return self.error("a bad \\u escape"),
                                    }
                                }
                                _ => return self.error("an escape TOML does not have"),
                            },
                            Some('\n') | None => return self.error("a string is not closed"),
                            Some(c) => s.push(c),
                        }
                    }
                }
                Some('[') => {
                    self.chars.next();
                    let mut items = Vec::new();
                    loop {
                        self.skip(true);
                        if self.chars.peek() == Some(&']') {
                            self.chars.next();
                            return Ok(Value::Array(items));
                        }
                        items.push(self.value()?);
                        self.skip(true);
                        match self.chars.next() {
                            Some(',') => {}
                            Some(']') => return Ok(Value::Array(items)),
                            _ => return self.error("`,` or `]` was expected in an array"),
                        }
                    }
                }
                Some('{') => {
                    self.chars.next();
                    let mut fields = Vec::new();
                    loop {
                        self.skip(false);
                        if self.chars.peek() == Some(&'}') && fields.is_empty() {
                            self.chars.next();
                            return Ok(Value::Table(fields));
                        }
                        let key = self.key()?;
                        fields.push((key, self.value()?));
                        self.skip(false);
                        match self.chars.next() {
                            Some(',') => {}
                            Some('}') => return Ok(Value::Table(fields)),
                            _ => return self.error("`,` or `}` was expected in a table"),
                        }
                    }
                }
                Some(c) if c.is_ascii_digit() || *c == '-' => {
                    let mut n = String::new();
                    while let Some(&c) = self.chars.peek() {
                        if c.is_ascii_digit() || c == '-' || c == '_' {
                            n.push(c);
                            self.chars.next();
                        } else {
                            break;
                        }
                    }
                    match n.replace('_', "").parse() {
                        Ok(n) => Ok(Value::Int(n)),
                        Err(_) => self.error("a bad integer"),
                    }
                }
                _ => self.error("a string, an integer, an array or a table was expected"),
            }
        }
    }

    /// The keys and values of a document without tables (`[name]`).
    pub fn document(text: &str) -> Result<Vec<(String, Value)>, String> {
        let mut r = Reader {
            chars: text.chars().peekable(),
            line: 1,
        };
        let mut out: Vec<(String, Value)> = Vec::new();
        loop {
            r.skip(true);
            if r.chars.peek().is_none() {
                return Ok(out);
            }
            let key = r.key()?;
            if out.iter().any(|(k, _)| *k == key) {
                return r.error(&format!("`{key}` is given twice"));
            }
            let value = r.value()?;
            out.push((key, value));
            r.skip(false);
            match r.chars.peek() {
                None | Some('\n') | Some('#') => {}
                _ => return r.error("a line holds one key"),
            }
        }
    }
}

/// FNV-1a, 64 bits: stable across builds and platforms.
fn fnv(bytes: &[u8], mut h: u64) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// The standard packages a source imports.
fn imports(src: &str) -> Vec<&str> {
    src.lines()
        .filter_map(|l| l.trim().strip_prefix("import \""))
        .filter_map(|l| l.split('"').next())
        .filter(|p| p.starts_with("std/"))
        .collect()
}

/// The prelude in parts: each declaration at the start of a line with what
/// follows it up to the next, without comment lines (a comment changes no
/// proof). A part is keyed by what it declares: `fn` and its name, `impl`
/// and its first line, or `decl` for a type, a trait or a capability.
fn prelude_parts() -> &'static [(String, String)] {
    static PARTS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
        let mut parts: Vec<(String, String)> = Vec::new();
        for line in crate::PRELUDE.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let starts = line.starts_with(|c: char| c.is_ascii_alphabetic() || c == '@');
            if starts || parts.is_empty() {
                let head = line.strip_prefix("pub ").unwrap_or(line);
                let key = if let Some(rest) = head.strip_prefix("fn ") {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    format!("fn {name}")
                } else if head.starts_with("impl") {
                    head.to_string()
                } else {
                    "decl".to_string()
                };
                parts.push((key, String::new()));
            }
            let text = &mut parts.last_mut().expect("a part").1;
            text.push_str(line);
            text.push('\n');
        }
        parts
    });
    &PARTS
}

/// The parts of the prelude that the functions named `reached` (prelude
/// functions, as `TFunc::name` gives them) stand on, hashed into `h`, with
/// the declarations of types, traits and capabilities, which any may use.
/// A name no part is found for hashes the whole prelude: what cannot be
/// placed is taken to rest on everything.
fn prelude_hash(reached: &[String], h: u64) -> u64 {
    let parts = prelude_parts();
    let mut take = vec![false; parts.len()];
    for (i, (key, _)) in parts.iter().enumerate() {
        take[i] = key == "decl";
    }
    for name in reached {
        let name = name.split('[').next().unwrap_or(name);
        let mut found = false;
        let closure_of = name.split_once('.').map(|(f, _)| f);
        if let Some(f) = closure_of
            && parts
                .iter()
                .any(|(key, _)| key.strip_prefix("fn ") == Some(f))
        {
            // A closure (`array_sort.fn1`): in its function's part.
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.strip_prefix("fn ") == Some(f) {
                    take[i] = true;
                    found = true;
                }
            }
        } else if let Some((ty, _)) = name.split_once('.') {
            // A method: every impl for its type.
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.starts_with("impl")
                    && key
                        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                        .any(|w| w == ty)
                {
                    take[i] = true;
                    found = true;
                }
            }
        } else {
            for (i, (key, _)) in parts.iter().enumerate() {
                if key.strip_prefix("fn ") == Some(name) {
                    take[i] = true;
                    found = true;
                }
            }
        }
        if !found {
            return fnv(crate::PRELUDE.as_bytes(), h);
        }
    }
    let mut h = h;
    for (i, (_, text)) in parts.iter().enumerate() {
        if take[i] {
            h = fnv(text.as_bytes(), h);
        }
    }
    h
}

/// The prelude functions the files name that no part of the prelude is
/// found for: each makes its package's hash cover the whole prelude, so a
/// change anywhere in it makes that package's file stale.
#[doc(hidden)]
pub fn unplaced(files: &[(&str, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (_, text) in files {
        if let Ok(proofs) = Proofs::parse(text) {
            for name in proofs.prelude {
                let h = prelude_hash(std::slice::from_ref(&name), 1);
                if h == fnv(crate::PRELUDE.as_bytes(), 1) {
                    out.push(name);
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Which checks a list can name, and by which rules they were proved. A
/// change to either (a kind of check the list did not hold before, a proof
/// the verifier should not have made) changes this, so that every file is
/// stale and is written again.
const LIST_FORMAT: &str = "4: each proved check, whatever else its function has";

/// What a package's proofs rest on, hashed: its files, those of the
/// standard packages it imports (and theirs), the parts of the prelude in
/// `reached` (see [`prelude_hash`]), and [`LIST_FORMAT`].
pub fn source_hash(package: &str, reached: &[String]) -> Option<u64> {
    let mut seen = vec![package.to_string()];
    let mut i = 0;
    let mut h = prelude_hash(reached, fnv(LIST_FORMAT.as_bytes(), 0xcbf2_9ce4_8422_2325));
    while i < seen.len() {
        let files = crate::package::std_files(&seen[i])?;
        h = fnv(seen[i].as_bytes(), h);
        for (name, text) in files {
            h = fnv(name.as_bytes(), h);
            h = fnv(text.as_bytes(), h);
            for p in imports(text) {
                if !seen.iter().any(|s| s == p) {
                    seen.push(p.to_string());
                }
            }
        }
        i += 1;
    }
    Some(h)
}

/// The proofs built in, read: the proved checks of each package, in the order
/// of [`crate::package::std_packages`], if its hash matches the sources built
/// in. Hashing those takes a while, so a build reads the packages it uses.
static LISTED: LazyLock<Vec<OnceLock<HashSet<Key>>>> = LazyLock::new(|| {
    crate::package::std_packages()
        .iter()
        .map(|_| OnceLock::new())
        .collect()
});

/// The proved checks of the standard package `path` ([`LISTED`]).
fn listed(path: &str) -> Option<&'static HashSet<Key>> {
    let all = crate::package::std_packages();
    let i = all.iter().position(|p| p.path == path)?;
    Some(LISTED[i].get_or_init(|| read([(all[i].path, all[i].proofs)].into_iter())))
}

/// Reads the proofs of the standard packages that `program` uses on a thread
/// of its own, for [`apply`] once the program is checked.
pub(crate) fn read_ahead(program: &crate::ast::Program) {
    let used: HashSet<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            crate::ast::Item::Fn(f) if f.package.starts_with("std/") => Some(f.package.clone()),
            _ => None,
        })
        .collect();
    if !used.is_empty() {
        crate::ahead(move || {
            for path in used {
                listed(&path);
            }
        });
    }
}

/// Reads the `ayu.proofs` of standard packages, by path: the checks of
/// each whose hash matches the sources built into the compiler. A package
/// edited since its file was written has another hash, so none of its
/// checks is read: it keeps them all until the file is written again. A
/// file that cannot be read gives none either.
fn read<'a>(files: impl Iterator<Item = (&'a str, &'a str)>) -> HashSet<Key> {
    let mut out = HashSet::new();
    for (path, text) in files {
        if let Ok(proofs) = Proofs::parse(text)
            && proofs.current(path)
        {
            out.extend(proofs.proved);
        }
    }
    out
}

/// The prelude functions each standard package's functions reach, through
/// the calls of the typed program (those the compiler adds included), by
/// name, sorted.
fn reached_prelude(prog: &TProgram) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    for path in crate::package::std_paths() {
        let mut seen = vec![false; prog.funcs.len()];
        let mut stack: Vec<usize> = (0..prog.funcs.len())
            .filter(|&i| prog.funcs[i].package == path && !prog.funcs[i].prelude)
            .collect();
        let mut names = std::collections::BTreeSet::new();
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            let f = &prog.funcs[i];
            // By the name declared, without the instance's type arguments
            // (`Map.get[String, Int]` is `Map.get`), which may hold spaces.
            if f.prelude {
                names.insert(f.name.split('[').next().unwrap_or(&f.name).to_string());
            }
            let contracts = f
                .requires
                .iter()
                .chain(&f.ensures)
                .chain(&f.same)
                .map(|(_, e)| e);
            for body in std::iter::once(&f.body).chain(contracts).chain(&f.trusted) {
                crate::verify::each_expr(body, &mut |e| match &e.kind {
                    TExprKind::Call(Callee::Func(g), _)
                    | TExprKind::Spawn {
                        callee: Callee::Func(g),
                        ..
                    }
                    | TExprKind::MakeClosure { func: g, .. } => stack.push(*g),
                    _ => {}
                });
            }
        }
        out.insert(path.to_string(), names.into_iter().collect());
    }
    out
}

/// A check's kind as `ayu.proofs` names it: `overflow`, `assert_eq`.
fn kind_name(kind: &crate::typeck::SiteKind) -> String {
    let mut out = String::new();
    for (i, c) in format!("{kind:?}").chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The key of each site of a standard package's function, by site id.
fn keys(prog: &TProgram) -> HashMap<u32, (String, Key)> {
    keys_where(prog, &|f| f.package.starts_with("std/"))
}

/// The key of each site of a function `own` picks, by site id, with its
/// package.
fn keys_where(
    prog: &TProgram,
    own: &dyn Fn(&crate::typeck::TFunc) -> bool,
) -> HashMap<u32, (String, Key)> {
    let package: HashMap<&str, &str> = prog
        .funcs
        .iter()
        .filter(|f| own(f))
        .map(|f| (f.name.as_str(), f.package.as_str()))
        .collect();
    // The site of an `at`, a `set`, a `raw_append` or a `raw_word` names
    // the method; its check belongs to
    // the function the call is in. A site is made once, in one body; were a
    // body ever copied into two functions, the first in `prog.funcs` would
    // name it, which is the same in every build.
    let mut within: HashMap<u32, &str> = HashMap::new();
    for f in &prog.funcs {
        crate::verify::each_expr(&f.body, &mut |e| {
            if let TExprKind::ArrayOp(
                ArrayOp::Get(site)
                | ArrayOp::Set(site)
                | ArrayOp::Append(site)
                | ArrayOp::AppendStr(site)
                | ArrayOp::AppendWord(site)
                | ArrayOp::Word(site),
                _,
                _,
            ) = &e.kind
                && *site != 0
            {
                within.entry(*site).or_insert(f.name.as_str());
            }
        });
    }
    let mut count: HashMap<(String, String, String), usize> = HashMap::new();
    let mut out = HashMap::new();
    for (i, site) in prog.sites.iter().enumerate() {
        let id = i as u32 + 1;
        let (func, text) = match within.get(&id) {
            Some(f) => (f.to_string(), format!("'{}' {}", site.func, site.text)),
            None => (site.func.clone(), site.text.clone()),
        };
        let Some(pkg) = package.get(func.as_str()) else {
            continue;
        };
        let kind = kind_name(&site.kind);
        let n = count
            .entry((func.clone(), kind.clone(), text.clone()))
            .or_insert(0);
        out.insert(id, (pkg.to_string(), (func, kind, text, *n)));
        *n += 1;
    }
    out
}

/// The checks of the program's own functions that `goals` prove, for the
/// compiler written in Ayu to leave out (`ayu build --selfhost --verify`):
/// a line `package = "<path>"` for each package of the program, `""` the
/// main one, then a line for each check, as the `proved` of an
/// `ayu.proofs` has it. Not the checks of the standard packages, which
/// their files list, the prelude's, a closure's or a generic function's:
/// those the Ayu compiler keeps, as it does what is not listed.
pub fn program_proved(prog: &TProgram, goals: &[crate::verify::Goal]) -> String {
    let own = |f: &crate::typeck::TFunc| {
        !f.package.starts_with("std/") && !f.prelude && !f.closure && f.test.is_none()
    };
    let proved = crate::verify::proved_sites(prog, goals);
    let keys = keys_where(prog, &own);
    let mut packages: Vec<&str> = prog
        .funcs
        .iter()
        .filter(|f| own(f))
        .map(|f| f.package.as_str())
        .collect();
    packages.sort();
    packages.dedup();
    let mut lines: Vec<String> = proved
        .iter()
        .filter_map(|s| keys.get(s))
        .filter(|(_, (func, ..))| !func.contains('['))
        .map(|(_, (func, kind, check, nth))| {
            format!(
                "  {{ fn = {}, kind = {}, nth = {nth}, check = {} }},",
                toml::quote(func),
                toml::quote(kind),
                toml::quote(check)
            )
        })
        .collect();
    lines.sort();
    let mut out: String = packages
        .iter()
        .map(|p| format!("package = {}\n", toml::quote(p)))
        .collect();
    for l in lines {
        out += &l;
        out.push('\n');
    }
    out
}

/// Leaves out of `prog` the checks of the standard packages that their files
/// says are proved. A `requires` goes only where every function that calls
/// it is a standard package's, outside a closure or a test, and none calls it
/// with `spawn`: those calls are not verified. Returns how many checks went, contract and overflow.
pub fn apply(prog: &mut TProgram) -> usize {
    apply_from(prog, &|package, key| {
        listed(package).is_some_and(|l| l.contains(key))
    })
}

/// [`apply`] with the `ayu.proofs` files `files` (by package path) in place
/// of those built in: for the tests of what a file that no longer matches
/// its package does.
#[doc(hidden)]
pub fn apply_files(prog: &mut TProgram, files: &[(&str, String)]) -> usize {
    let listed = read(files.iter().map(|(p, t)| (*p, t.as_str())));
    apply_from(prog, &|_, key| listed.contains(key))
}

fn apply_from(prog: &mut TProgram, listed: &dyn Fn(&str, &Key) -> bool) -> usize {
    let keys = keys(prog);
    let mut erased: HashSet<u32> = keys
        .iter()
        .filter(|(_, (package, k))| listed(package, k))
        .map(|(site, _)| *site)
        .collect();
    if erased.is_empty() {
        return 0;
    }
    let unverified = crate::verify::called_unchecked(prog, &|f| {
        f.closure || f.prelude || f.test.is_some() || !f.package.starts_with("std/")
    });
    for (fi, f) in prog.funcs.iter().enumerate() {
        if f.export || unverified.contains(&fi) {
            for (site, _) in &f.requires {
                erased.remove(site);
            }
        }
    }
    let (contracts, _, overflow) = crate::verify::erase_sites(prog, &|s| erased.contains(s));
    contracts + overflow
}

/// A program that imports every standard package.
fn every_package() -> String {
    crate::package::std_paths()
        .map(|p| format!("import {p:?}\n"))
        .chain(["pub fn main() {}\n".to_string()])
        .collect()
}

/// Works the proofs out: verifies every standard package's functions, in a
/// program that imports them all, and gives each package's `ayu.proofs`,
/// by path, as [`apply`] reads them.
/// It runs one solver at a time, in this thread: a few minutes, and no
/// more memory than one goal needs.
pub fn generate() -> Result<Vec<(&'static str, String)>, String> {
    let mut found: Result<Vec<(String, Key)>, String> = Ok(Vec::new());
    let mut reached = HashMap::new();
    crate::check_with_before(&every_package(), crate::Mode::Build, |prog| {
        reached = reached_prelude(prog);
        found = crate::verify::verify_std(prog).map(|goals| {
            let proved = crate::verify::proved_sites(prog, &goals);
            let keys = keys(prog);
            // Not a generic function's: its instances share their checks,
            // and a program may make one of a type that is not proved here.
            let mut out: Vec<(String, Key)> = proved
                .iter()
                .filter_map(|s| keys.get(s).cloned())
                .filter(|(_, (func, ..))| !func.contains('['))
                .collect();
            out.sort();
            out
        });
    })
    .map_err(|e| e.to_string())?;
    let found = found?;
    // What a solver proves depends on its version: each file says which
    // made it, the one `tools/z3/VERSION` pins.
    let solver = crate::verify::solver_version().unwrap_or_else(|| "unknown".to_string());
    Ok(crate::package::std_paths()
        .map(|path| {
            let prelude = reached.get(path).cloned().unwrap_or_default();
            let hash = source_hash(path, &prelude).expect("a standard package");
            let proofs = Proofs {
                solver: format!("Z3 {solver}"),
                hash: format!("{hash:016x}"),
                prelude,
                proved: found
                    .iter()
                    .filter(|(p, _)| p == path)
                    .map(|(_, k)| k.clone())
                    .collect(),
            };
            (path, proofs.write(path))
        })
        .collect())
}

/// A package's `ayu.proofs` worked out again (`now`), or the one it had
/// (`old`) when both rest on the same: hash, prelude functions and solver.
/// What was proved once stays proved for the same sources; only how long
/// the solver takes varies, so a goal at the edge of its time limit would
/// otherwise come and go with each rewrite.
pub fn keep_unchanged(old: &str, now: &str) -> String {
    match (Proofs::parse(old), Proofs::parse(now)) {
        (Ok(o), Ok(n)) if o.hash == n.hash && o.prelude == n.prelude && o.solver == n.solver => {
            old.to_string()
        }
        _ => now.to_string(),
    }
}

/// The packages whose `ayu.proofs` (in `files`, by path) is not for the
/// sources built in, cannot be read, or is missing: files to write again.
pub fn stale(files: &[(&str, String)]) -> Vec<String> {
    crate::package::std_paths()
        .filter(|path| {
            !files.iter().any(|(p, text)| {
                p == path && Proofs::parse(text).is_ok_and(|proofs| proofs.current(path))
            })
        })
        .map(str::to_string)
        .collect()
}

/// The checks listed in the current files of `files` that the verifier now
/// refutes: those with a goal that fails for some input. A goal the solver
/// gives up on (out of time) is not one: what was proved once stays proved
/// for the same sources, and how long the solver takes depends on the
/// machine.
pub fn refuted(files: &[(&str, String)]) -> Result<Vec<String>, String> {
    let mut found: Result<HashSet<Key>, String> = Ok(HashSet::new());
    crate::check_with_before(&every_package(), crate::Mode::Build, |prog| {
        let keys = keys(prog);
        found = crate::verify::verify_std(prog).map(|goals| {
            goals
                .iter()
                .filter(|g| matches!(g.outcome, crate::verify::Outcome::Refuted(_)))
                .filter_map(|g| keys.get(&g.site?).map(|(_, k)| k.clone()))
                .collect()
        });
    })
    .map_err(|e| e.to_string())?;
    let failing = found?;
    let mut out = Vec::new();
    for (path, text) in files {
        // A stale file's checks stay in every build, whatever it says.
        let proofs = Proofs::parse(text)?;
        if !proofs.current(path) {
            continue;
        }
        for key in proofs.proved {
            if failing.contains(&key) {
                let (func, kind, check, nth) = key;
                out.push(format!("{func} {kind} {nth} {check}"));
            }
        }
    }
    Ok(out)
}
