//! Packages (SPEC §13.1). A directory of `.ayu` files is a package, and a
//! file imports one by its directory, relative to the project root: the
//! nearest directory above the program with an `ayu.toml`, or else the
//! program's own directory.
//!
//! The loader reads the main package and everything it imports, and merges
//! their items into one program. An imported package's items are renamed
//! `path.name` when public and `path:name` when not; the type checker looks
//! up a plain name in the package that uses it first (see `typeck::find`), so
//! other packages reach only the public ones, by `name.item`.

use crate::ast::{Item, Program};
use crate::error::{CompileError, Span};
use crate::{lexer, parser};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Loads the program at `path`: a `.ayu` file, or a directory whose `.ayu`
/// files form the main package. `files` receives every source file read, in
/// the order of [`Span::file`].
pub fn load(path: &Path, files: &mut Vec<PathBuf>) -> Result<Program, CompileError> {
    let (dir, sources) = if path.is_dir() {
        (path.to_path_buf(), ayu_files(path, Span::default())?)
    } else {
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        (dir, vec![path.to_path_buf()])
    };
    let root = project_root(&dir);
    let mut loader = Loader {
        root,
        files,
        done: HashSet::new(),
        stack: Vec::new(),
        items: Vec::new(),
    };
    loader.package("", &sources, Span::default())?;
    Ok(Program {
        imports: Vec::new(),
        items: loader.items,
    })
}

/// The project root for a program in `dir`: the nearest directory with an
/// `ayu.toml`, or `dir` itself.
pub fn project_root(dir: &Path) -> PathBuf {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    dir.ancestors()
        .find(|d| d.join("ayu.toml").is_file())
        .unwrap_or(dir)
        .to_path_buf()
}

/// Formats an error with the file it is in, as `file:line:col: message`.
pub fn describe(files: &[PathBuf], e: &CompileError) -> String {
    match files.get(e.span.file as usize) {
        Some(file) if e.span.line > 0 => format!("{}:{e}", file.display()),
        _ => e.message.clone(),
    }
}

struct Loader<'a> {
    root: PathBuf,
    files: &'a mut Vec<PathBuf>,
    /// Packages already loaded, by import path.
    done: HashSet<String>,
    /// The packages being loaded, outermost first, to report import cycles.
    stack: Vec<String>,
    items: Vec<Item>,
}

impl Loader<'_> {
    /// Loads the package `path` (empty for the main package) from `sources`,
    /// after the packages it imports.
    fn package(&mut self, path: &str, sources: &[PathBuf], at: Span) -> Result<(), CompileError> {
        self.stack.push(path.to_string());
        let mut items = Vec::new();
        for source in sources {
            let text = std::fs::read_to_string(source).map_err(|e| {
                CompileError::new(at, format!("cannot read {}: {e}", source.display()))
            })?;
            let file = self.files.len() as u32;
            self.files.push(source.clone());
            let program = parser::parse(lexer::lex_file(&text, file)?, &text)?;
            for import in &program.imports {
                self.import(&import.path, import.span)?;
            }
            items.extend(program.items);
        }
        if !path.is_empty() {
            // Tests run only for the package being tested.
            items.retain(|item| !matches!(item, Item::Fn(f) if f.test.is_some()));
            for item in &mut items {
                qualify(item, path);
            }
        }
        self.items.extend(items);
        self.stack.pop();
        self.done.insert(path.to_string());
        Ok(())
    }

    fn import(&mut self, path: &str, at: Span) -> Result<(), CompileError> {
        if let Some(start) = self.stack.iter().position(|p| p == path) {
            let mut chain: Vec<String> = self.stack[start..]
                .iter()
                .map(|p| format!("{p:?}"))
                .collect();
            chain.push(format!("{path:?}"));
            return Err(CompileError::new(
                at,
                format!(
                    "import cycle: {}; packages may not import each other",
                    chain.join(" imports ")
                ),
            ));
        }
        if self.done.contains(path) {
            return Ok(());
        }
        if parser::is_remote(path) {
            return Err(CompileError::new(
                at,
                format!(
                    "cannot import {path:?}: packages from other hosts are not supported yet; import a directory of this project, as in \"util/text\""
                ),
            ));
        }
        let dir = self.root.join(path);
        if !dir.is_dir() {
            return Err(CompileError::new(
                at,
                format!(
                    "package {path:?} not found: there is no directory {}",
                    dir.display()
                ),
            ));
        }
        let sources = ayu_files(&dir, at)?;
        self.package(path, &sources, at)
    }
}

/// The `.ayu` files in `dir`, sorted by name.
fn ayu_files(dir: &Path, at: Span) -> Result<Vec<PathBuf>, CompileError> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| CompileError::new(at, format!("cannot read {}: {e}", dir.display())))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ayu"))
        .collect();
    if files.is_empty() {
        return Err(CompileError::new(
            at,
            format!("{} has no .ayu files", dir.display()),
        ));
    }
    files.sort();
    Ok(files)
}

/// Renames an imported package's item, and its constructors, to the names
/// other packages see.
fn qualify(item: &mut Item, path: &str) {
    let name = |public: bool, name: &str| {
        let sep = if public { '.' } else { ':' };
        format!("{path}{sep}{name}")
    };
    match item {
        Item::Fn(f) => {
            f.name = name(f.public, &f.name);
            f.package = path.to_string();
        }
        Item::Struct(s) => {
            s.name = name(s.public, &s.name);
            s.package = path.to_string();
        }
        Item::Enum(e) => {
            e.name = name(e.public, &e.name);
            for v in &mut e.variants {
                v.name = name(e.public, &v.name);
            }
            e.package = path.to_string();
        }
    }
}
