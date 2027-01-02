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
use crate::experimental;
use crate::lang_version::{self, LangVersion, Versions};
use crate::module::{self, Dependency, Fetcher, Locked};
use crate::styles::Given;
use crate::{lexer, parser};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Loads the program at `path`: a `.ayu` file, or a directory whose `.ayu`
/// files form the main package. `files` receives every source file read, in
/// the order of [`Span::file`].
pub fn load(path: &Path, files: &mut Vec<PathBuf>) -> Result<Program, CompileError> {
    load_versioned(path, files).map(|(program, _)| program)
}

/// [`load`], with the language version of each package (SPEC §13.10): the
/// project's from its `ayu.toml`, a dependency's from the module's own.
pub fn load_versioned(
    path: &Path,
    files: &mut Vec<PathBuf>,
) -> Result<(Program, Versions), CompileError> {
    load_versioned_with(path, files, None)
}

/// [`load_versioned`], with the standard packages read from `std_root`, as
/// [`load_text_with`] reads them.
pub fn load_versioned_with(
    path: &Path,
    files: &mut Vec<PathBuf>,
    std_root: Option<&Path>,
) -> Result<(Program, Versions), CompileError> {
    let (program, versions, given) = load_gathering(path, files, std_root, false)?;
    if given.is_some() {
        *LAST_GIVEN.lock().unwrap_or_else(|e| e.into_inner()) = given;
    }
    Ok((program, versions))
}

/// What the page built last gives beside its module.
static LAST_GIVEN: std::sync::Mutex<Option<Given>> = std::sync::Mutex::new(None);

/// What the program loaded last as a page (`updates::derive_pages`) gives the
/// page beside its module, if one was; asking forgets it.
pub fn last_given() -> Option<Given> {
    LAST_GIVEN.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// What the program at `path` gives its page beside its module.
pub fn page_given(path: &Path) -> Result<Given, String> {
    let mut files = Vec::new();
    load_gathering(path, &mut files, None, true)
        .map(|(_, _, given)| given.unwrap_or_default())
        .map_err(|e| describe(&files, &e))
}

/// [`load_versioned_with`], with what the program gives its page if it is
/// built as one, or with `gather`.
fn load_gathering(
    path: &Path,
    files: &mut Vec<PathBuf>,
    std_root: Option<&Path>,
    gather: bool,
) -> Result<(Program, Versions, Option<Given>), CompileError> {
    let (dir, sources) = if path.is_dir() {
        (path.to_path_buf(), ayu_files(path, Span::default())?)
    } else {
        let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
        (dir, vec![path.to_path_buf()])
    };
    let root = project_root(&dir);
    let (modules, deps) = locked_modules(&root)?;
    let main = project_version(&root)?;
    let features = project_features(&root)?;
    let mut loader = Loader {
        root,
        modules,
        deps,
        fetcher: Fetcher::from_env(),
        files,
        versions: Versions {
            main,
            packages: HashMap::new(),
        },
        module_versions: HashMap::new(),
        module_features: Vec::new(),
        features: features.clone(),
        text: false,
        done: HashSet::new(),
        stack: Vec::new(),
        names_pii: false,
        items: Vec::new(),
        hides: Vec::new(),
        texts: Default::default(),
        sheets: Vec::new(),
        std_root: std_root.map(Path::to_path_buf),
        given: (gather || crate::updates::deriving_pages()).then(Default::default),
    };
    let sources = read_all(&sources, Span::default())?;
    loader.package("", "", main, &sources)?;
    let given = loader.given.take().map(|given| Given {
        files: loader.files.clone(),
        imports: loader.sheets.clone(),
        ..given
    });
    if let Some(e) = experimental::missing(&features, &loader.module_features) {
        return Err(CompileError::new(Span::default(), e));
    }
    crate::derived::resolve(&mut loader.items)?;
    crate::budget::check(&loader.items, &loader.deps)?;
    crate::a11y::check(&loader.items)?;
    crate::endpoints::check_paths(&loader.items)?;
    let program = Program {
        experimental: Vec::new(),
        imports: loader.sheets,
        items: loader.items,
        hides: loader.hides,
        texts: Some(loader.texts),
    };
    Ok((program, loader.versions, given))
}

/// The language version of the project at `root`. A manifest that does not
/// say is warned about, once per process.
fn project_version(root: &Path) -> Result<LangVersion, CompileError> {
    let manifest = root.join("ayu.toml");
    let toml = std::fs::read_to_string(&manifest).ok();
    let (version, warning) = lang_version::resolve(toml.as_deref(), "this package")
        .map_err(|e| CompileError::new(Span::default(), format!("{}: {e}", manifest.display())))?;
    if let Some(warning) = warning {
        static WARNED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
        let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
        if !warned.contains(&manifest) {
            eprintln!("warning: {} {warning}", manifest.display());
            warned.push(manifest);
        }
    }
    Ok(version)
}

/// The experimental features the project at `root` turns on (SPEC §13.9).
/// One that became stable is warned about, once per process.
fn project_features(root: &Path) -> Result<experimental::Enabled, CompileError> {
    let manifest = root.join("ayu.toml");
    let toml = std::fs::read_to_string(&manifest).unwrap_or_default();
    let (on, warnings) = experimental::turned_on(&toml, &manifest.display().to_string())
        .map_err(|e| CompileError::new(Span::default(), e))?;
    static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap_or_else(|e| e.into_inner());
    for w in warnings {
        if !warned.contains(&w) {
            eprintln!("warning: {w}");
            warned.push(w);
        }
    }
    Ok(on)
}

/// Loads a program given as text, which has no directory: it can import the
/// standard packages, which are built into the compiler, and no others.
pub fn load_text(src: &str) -> Result<Program, CompileError> {
    load_text_into(src, &mut Vec::new())
}

/// [`load_text`], with the source files (`<text>`, then those of the
/// packages it imports) put in `files`.
pub fn load_text_into(src: &str, files: &mut Vec<PathBuf>) -> Result<Program, CompileError> {
    load_text_with(src, files, None)
}

/// [`load_text_into`], with the standard packages read from `std_root`
/// (`<std_root>/json/json.ayu` for `std/json`) instead of those built into
/// the compiler: `ayu diff` reads them so from an older revision.
pub fn load_text_with(
    src: &str,
    files: &mut Vec<PathBuf>,
    std_root: Option<&Path>,
) -> Result<Program, CompileError> {
    let mut loader = Loader {
        std_root: std_root.map(Path::to_path_buf),
        root: PathBuf::new(),
        modules: Vec::new(),
        deps: Vec::new(),
        fetcher: Fetcher::from_env(),
        files,
        versions: Versions::default(),
        module_versions: HashMap::new(),
        module_features: Vec::new(),
        features: Default::default(),
        text: true,
        done: HashSet::new(),
        stack: Vec::new(),
        names_pii: false,
        items: Vec::new(),
        hides: Vec::new(),
        texts: Default::default(),
        sheets: Vec::new(),
        given: None,
    };
    let source = [(PathBuf::from("<text>"), src.to_string())];
    loader.package("", "", lang_version::CURRENT, &source)?;
    crate::derived::resolve(&mut loader.items)?;
    crate::a11y::check(&loader.items)?;
    crate::endpoints::check_paths(&loader.items)?;
    Ok(Program {
        experimental: Vec::new(),
        imports: Vec::new(),
        items: loader.items,
        hides: loader.hides,
        texts: None,
    })
}

/// The build list in the project's `ayu.lock`, after checking that it has
/// every module `ayu.toml` requires, at the version required or later.
fn locked_modules(root: &Path) -> Result<(Vec<Locked>, Vec<Dependency>), CompileError> {
    let fail = |m: String| CompileError::new(Span::default(), m);
    let toml = std::fs::read_to_string(root.join("ayu.toml")).unwrap_or_default();
    let required = module::dependencies(&toml).map_err(|e| fail(format!("ayu.toml: {e}")))?;
    // Where the network goes (SPEC §16): `[net]` reads, and gives each
    // dependency no peer the program is not given.
    let peers = crate::peers::read(&toml).map_err(|e| fail(format!("ayu.toml: [net]: {e}")))?;
    crate::peers::check_dependencies(peers.as_ref(), &required)
        .map_err(|e| fail(format!("ayu.toml: {e}")))?;
    // And where the files are (SPEC §12.5): `[fs]` reads, and gives each
    // dependency no directory the program is not given.
    let dirs = crate::dirs::read(&toml).map_err(|e| fail(format!("ayu.toml: [fs]: {e}")))?;
    crate::dirs::check_dependencies(dirs.as_ref(), &required)
        .map_err(|e| fail(format!("ayu.toml: {e}")))?;
    let lock = match std::fs::read_to_string(root.join("ayu.lock")) {
        Ok(text) => module::read_lock(&text).map_err(|e| fail(format!("ayu.lock: {e}")))?,
        Err(_) => Vec::new(),
    };
    for Dependency { path, version, .. } in &required {
        if !lock
            .iter()
            .any(|m| &m.path == path && m.version >= *version)
        {
            return Err(fail(format!(
                "ayu.toml requires {path} {version}, but ayu.lock does not have it: run `ayu get`"
            )));
        }
    }
    Ok((lock, required))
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
    /// The build list from `ayu.lock`.
    modules: Vec<Locked>,
    /// The project's own dependencies, from `ayu.toml`.
    deps: Vec<Dependency>,
    fetcher: Fetcher,
    files: &'a mut Vec<PathBuf>,
    /// The language version of each package loaded.
    versions: Versions,
    /// The language version of each module, from its own `ayu.toml`.
    module_versions: HashMap<String, LangVersion>,
    /// The experimental features each module turns on, by its path, which
    /// the project must turn on too (SPEC §13.9).
    module_features: Vec<(String, experimental::Enabled)>,
    /// The experimental features the project turns on in its `ayu.toml`.
    features: experimental::Enabled,
    /// The program was given as text: only standard packages can be imported.
    text: bool,
    /// Packages already loaded, by import path.
    done: HashSet<String>,
    /// The packages being loaded, outermost first, to report import cycles.
    stack: Vec<String>,
    /// A package other than the standard ones says `PII`: a page of this
    /// program may show one (see `pii_mark`).
    names_pii: bool,
    items: Vec<Item>,
    /// Where the standard packages are read from, when not from the
    /// compiler: see [`load_text_with`].
    std_root: Option<PathBuf>,
    /// The style sheets the program imports, each once, by its path from the
    /// root.
    sheets: Vec<crate::ast::Import>,
    /// See [`Program::hides`].
    hides: Vec<crate::tags::Hide>,
    /// What the packages loaded so far give the page, where that is asked for.
    given: Option<Given>,
    /// See [`Program::texts`]: of every file read so far.
    texts: crate::ast::Texts,
}

impl Loader<'_> {
    /// Loads the package `path` (empty for the main package) of the module
    /// `module` (empty for the project) from `sources`, written for the
    /// language version `lang`, after the packages it imports.
    fn package(
        &mut self,
        path: &str,
        module: &str,
        lang: LangVersion,
        sources: &[(PathBuf, String)],
    ) -> Result<(), CompileError> {
        if !path.is_empty() {
            self.versions.packages.insert(path.to_string(), lang);
        }
        self.stack.push(path.to_string());
        let mut items = Vec::new();
        // The package's files are parsed at once, each on a thread; what
        // follows goes through them in order, so an error is the one that
        // parsing them one after another gives.
        let first = self.files.len() as u32;
        for (source, text) in sources {
            self.files.push(source.clone());
            self.names_pii |= !path.starts_with("std/") && text.contains("PII");
        }
        let parsed = parse_sources(sources, first, module, lang);
        for ((source, _), program) in sources.iter().zip(parsed) {
            let mut program = program?;
            if let Some(texts) = program.texts.take() {
                // Each file's hashes with its path, so that the same text
                // in another file is another text.
                use std::hash::{Hash, Hasher};
                let of = |n: u64| {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    source.hash(&mut h);
                    h.write_u64(n);
                    h.finish()
                };
                let mut h = std::collections::hash_map::DefaultHasher::new();
                h.write_u64(self.texts.rest);
                h.write_u64(of(texts.rest));
                self.texts.rest = h.finish();
                self.texts
                    .bodies
                    .extend(texts.bodies.into_iter().map(|mut b| {
                        b.key = of(b.key);
                        b
                    }));
            }
            if !module.is_empty()
                && let Some((_, at)) = program.experimental.first()
            {
                return Err(CompileError::new(
                    *at,
                    "a module turns on experimental features in its ayu.toml, which the project that builds it names too; `@experimental(...)` is for a project's own files".to_string(),
                ));
            }
            let mut on = experimental::in_a_file(&program.experimental)?;
            if !path.starts_with("std/") {
                let module_on = match module {
                    "" => Some(&self.features),
                    m => self
                        .module_features
                        .iter()
                        .find(|(p, _)| p == m)
                        .map(|(_, e)| e),
                };
                on.0.extend(module_on.into_iter().flat_map(|e| e.0.iter().cloned()));
                experimental::check_uses(&program.items, &on)?;
            }
            // The directory of the file, from the root.
            let mut dir = path.to_string();
            let file = |i: &crate::ast::Import| {
                i.path.starts_with(crate::js::FILE) || i.path.starts_with(crate::styles::FILE)
            };
            if program.imports.iter().any(file) {
                let here = |p: &Path| {
                    // (`main.ayu`, given with no directory.)
                    std::fs::canonicalize(if p.as_os_str().is_empty() {
                        Path::new(".")
                    } else {
                        p
                    })
                };
                if let Some(at) = source.parent()
                    && let (Ok(at), Ok(root)) = (here(at), here(&self.root))
                    && let Ok(at) = at.strip_prefix(&root)
                {
                    let parts: Vec<_> = at.iter().map(|p| p.to_string_lossy()).collect();
                    dir = parts.join("/");
                }
                js_from_root(&mut program.items, &dir);
            }
            for import in &program.imports {
                if let Some(file) = import.path.strip_prefix(crate::styles::FILE) {
                    let whole = self.file(&dir, module, file, "a style sheet", import.span)?;
                    let path = format!("{}{whole}", crate::styles::FILE);
                    if !self.sheets.iter().any(|s| s.path == path) {
                        let mut import = import.clone();
                        import.path = path;
                        self.sheets.push(import);
                    }
                    continue;
                }
                match import.path.strip_prefix(crate::js::FILE) {
                    Some(file) => {
                        self.file(&dir, module, file, "JavaScript", import.span)?;
                        self.import(crate::js::PACKAGE, module, import.span)?;
                    }
                    None => self.import(&import.path, module, import.span)?,
                }
            }
            items.extend(program.items);
        }
        crate::styles::read(&mut items, path)?;
        let head = crate::head::read(&mut items, path)?;
        if let Some(given) = &mut self.given
            && head.is_some()
        {
            given.head = head;
        }
        let hides = crate::tags::resolve(&mut items, &self.items, path)?;
        self.hides.extend(hides);
        if path.is_empty() {
            self.gather(&items);
            if crate::updates::deriving_pages() {
                self.derive_page(&mut items);
            }
            add_app_dispatch(&mut items, &mut self.items);
            add_main_status(&mut items);
        } else {
            // Tests run only for the package being tested.
            items.retain(|item| !matches!(item, Item::Fn(f) if f.test.is_some()));
            for item in &mut items {
                qualify(item, path);
            }
            if !path.starts_with("std/") {
                self.gather(&items);
            }
        }
        self.items.extend(items);
        self.stack.pop();
        self.done.insert(path.to_string());
        Ok(())
    }

    /// Keeps what the `items` of a package give the page.
    fn gather(&mut self, items: &[Item]) {
        if let Some(given) = &mut self.given {
            given.add(items);
        }
    }

    /// Writes the code that updates the page of the web app `main` returns, if
    /// it returns one (see `crate::parts`), `items` being the main package's.
    fn derive_page(&mut self, items: &mut Vec<Item>) {
        use crate::parts::Home;
        let home = crate::parts::home(items, &self.items);
        if self.names_pii {
            crate::pii_mark::mark_page(items, &self.items, &self.versions);
        }
        // An app made in a package is as if that were the main one, which
        // the page's own names are read in.
        let mut own = match &home {
            Home::In(of, _) => {
                let (mut own, rest): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.items)
                    .into_iter()
                    .partition(|i| package_of(i) == of);
                self.items = rest;
                if self.names_pii {
                    let others = [self.items.as_slice(), items.as_slice()].concat();
                    crate::pii_mark::mark_page(&mut own, &others, &self.versions);
                }
                for item in &mut own {
                    unqualify(item, of);
                }
                own
            }
            _ => Vec::new(),
        };
        match home {
            Home::Here(at) => {
                let more = crate::parts::add(items, &mut self.items, &at, false);
                items.extend(more);
            }
            Home::In(of, at) => {
                let asks = crate::updates::asks(items, &[]);
                items.extend(crate::parts::add(&mut own, &mut self.items, &at, asks));
                for item in &mut own {
                    qualify(item, &of);
                }
                self.items.extend(own);
            }
            Home::Nowhere => crate::parts::nowhere(items),
        }
    }

    /// The path from the root of `file`, which is `what`, imported from a file
    /// in the directory `dir`: it is there.
    fn file(
        &self,
        dir: &str,
        module: &str,
        file: &str,
        what: &str,
        at: Span,
    ) -> Result<String, CompileError> {
        let wrong = |e: &str| Err(CompileError::new(at, format!("{file:?} {e}")));
        if self.text {
            return wrong("cannot be imported by a program given as text; compile its file");
        }
        if !module.is_empty() {
            return wrong(&format!(
                "is {what}, which only the project's own packages import, not a module's"
            ));
        }
        match crate::js::from_root(dir, file) {
            None => wrong("is outside the project"),
            Some(p) if !crate::js::on_disk(&self.root, &p).is_file() => {
                wrong(&format!("is not there: no file {p}"))
            }
            Some(p) => Ok(p),
        }
    }

    /// Loads the package `path`, imported from a package of the module
    /// `from` (empty for the project).
    fn import(&mut self, path: &str, from: &str, at: Span) -> Result<(), CompileError> {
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
        if let Some(name) = path.strip_prefix("std/") {
            let Some(files) = std_files(path) else {
                let known: Vec<&str> = std_paths().collect();
                return Err(CompileError::new(
                    at,
                    format!(
                        "there is no standard package {path:?}; the standard packages are {}",
                        known.join(", ")
                    ),
                ));
            };
            let sources: Vec<(PathBuf, String)> = match &self.std_root {
                Some(root) => {
                    let file = root.join(name).join(format!("{name}.ayu"));
                    let text = std::fs::read_to_string(&file)
                        .map_err(|e| CompileError::new(at, format!("{}: {e}", file.display())))?;
                    vec![(PathBuf::from(format!("<std>/{name}/{name}.ayu")), text)]
                }
                None => files
                    .iter()
                    .map(|(f, text)| (PathBuf::from(format!("<std>/{name}/{f}")), text.to_string()))
                    .collect(),
            };
            return self.package(path, "", lang_version::CURRENT, &sources);
        }
        if self.text {
            let std: Vec<String> = std_paths().map(|p| format!("{p:?}")).collect();
            return Err(CompileError::new(
                at,
                format!(
                    "a program given as text cannot import packages, except the standard ones ({}); compile its file or directory",
                    std.join(", ")
                ),
            ));
        }
        let (dir, module, lang) = match module::module_of(path) {
            None if parser::is_remote(path) => {
                return Err(CompileError::new(
                    at,
                    format!(
                        "{path:?} is not a package path: a module path is host/owner/repo, as in \"github.com/owner/repo\""
                    ),
                ));
            }
            None => (self.root.join(path), "", self.versions.main),
            Some(module) => {
                // The project imports only the modules it lists itself, each
                // with its capability budget; a module imports those in its
                // own ayu.toml, which are in the build list too.
                if from.is_empty() && !self.deps.iter().any(|d| d.path == module) {
                    return Err(CompileError::new(
                        at,
                        format!(
                            "{module} is not a dependency of this project: run `ayu get {module}`"
                        ),
                    ));
                }
                let Some(m) = self.modules.iter().find(|m| m.path == module).cloned() else {
                    return Err(CompileError::new(
                        at,
                        format!(
                            "{module} is not a dependency of this project: run `ayu get {module}`"
                        ),
                    ));
                };
                let base = self
                    .fetcher
                    .ensure(&m)
                    .map_err(|e| CompileError::new(at, e))?;
                let lang = self.module_version(&m, &base, at)?;
                let rest = path[module.len()..].trim_start_matches('/');
                (base.join(rest), module, lang)
            }
        };
        let module = module.to_string();
        if !dir.is_dir() {
            return Err(CompileError::new(
                at,
                format!(
                    "package {path:?} not found: there is no directory {}",
                    dir.display()
                ),
            ));
        }
        let sources = read_all(&ayu_files(&dir, at)?, at)?;
        self.package(path, &module, lang, &sources)
    }

    /// The language version of the module `m`, fetched to `base`: what its
    /// own `ayu.toml` says. A module whose manifest does not say (or that has
    /// none) is compiled as the oldest version, without a warning: it is not
    /// this project's to fix.
    fn module_version(
        &mut self,
        m: &Locked,
        base: &Path,
        at: Span,
    ) -> Result<LangVersion, CompileError> {
        if let Some(v) = self.module_versions.get(&m.path) {
            return Ok(*v);
        }
        let toml = std::fs::read_to_string(base.join("ayu.toml")).unwrap_or_default();
        let what = format!("{} {}", m.path, m.version);
        let lang = match lang_version::declared(&toml)
            .map_err(|e| CompileError::new(at, format!("{what}: ayu.toml: {e}")))?
        {
            lang_version::Declared::Missing => lang_version::OLDEST,
            lang_version::Declared::Version(v) => {
                lang_version::check(v, &what).map_err(|e| CompileError::new(at, e))?
            }
        };
        self.module_versions.insert(m.path.clone(), lang);
        // A stable feature it still names is its own to tidy, not this
        // project's: no warning.
        let (features, _) = experimental::turned_on(&toml, &format!("{what}: ayu.toml"))
            .map_err(|e| CompileError::new(at, e))?;
        self.module_features.push((m.path.clone(), features));
        Ok(lang)
    }
}

/// The standard packages, built into the compiler: import path -> files.
/// `import "std/html"` loads one, so a project's own directory `std` cannot
/// be imported.
/// A standard package: its import path, its files (each in
/// `src/std/<name>/`), and its proofs (`ayu.proofs`, SPEC §13.10).
macro_rules! std_package {
    ($name:literal) => {
        StdPackage {
            path: concat!("std/", $name),
            files: &[(
                concat!($name, ".ayu"),
                include_str!(concat!("std/", $name, "/", $name, ".ayu")),
            )],
            proofs: include_str!(concat!("std/", $name, "/ayu.proofs")),
        }
    };
}

/// A standard package, as built into the compiler.
pub struct StdPackage {
    /// `std/yaml`.
    pub path: &'static str,
    /// Its files: name and text.
    pub files: &'static [(&'static str, &'static str)],
    /// Its `ayu.proofs`.
    pub proofs: &'static str,
}

const STD: &[StdPackage] = &[
    std_package!("args"),
    std_package!("auth"),
    std_package!("base64"),
    std_package!("browser"),
    std_package!("config"),
    std_package!("csv"),
    std_package!("db"),
    std_package!("der"),
    std_package!("gzip"),
    std_package!("hash"),
    std_package!("html"),
    std_package!("http"),
    std_package!("ip"),
    std_package!("js"),
    std_package!("json"),
    std_package!("process"),
    std_package!("regex"),
    std_package!("rsa"),
    std_package!("signal"),
    std_package!("sjis"),
    std_package!("tar"),
    std_package!("term"),
    std_package!("toml"),
    std_package!("url"),
    std_package!("uuid"),
    std_package!("xml"),
    std_package!("yaml"),
    std_package!("zip"),
];

/// The standard packages' import paths, in order.
pub fn std_paths() -> impl Iterator<Item = &'static str> {
    STD.iter().map(|p| p.path)
}

/// The standard packages, as built into the compiler.
pub fn std_packages() -> &'static [StdPackage] {
    STD
}

/// The files of the standard package `path` (`std/yaml`), as built into the
/// compiler: name and text. `ayu lint std/yaml` lints them.
pub fn std_files(path: &str) -> Option<&'static [(&'static str, &'static str)]> {
    STD.iter().find(|p| p.path == path).map(|p| p.files)
}

/// For a web app: `main` returns the `std/browser.App` it starts, and the page
/// calls `ayu_dispatch(app, handler)` for each event (see `std/browser`). That
/// function is generated here, for `main`'s own types.
fn add_app_dispatch(items: &mut Vec<Item>, imported: &mut [Item]) {
    let Some(ret) = items.iter().find_map(|i| match i {
        Item::Fn(f) if f.name == "main" => match &f.ret {
            Some(t @ crate::ast::TypeExpr::Named(n, _, _)) if n == "std/browser.App" => {
                Some(t.clone())
            }
            _ => None,
        },
        _ => None,
    }) else {
        return;
    };
    let src =
        "pub fn ayu_dispatch(app: Int, handler: Int) -> Int with Dom = dispatch(app, handler)\n";
    let tokens = lexer::lex(src).expect("the dispatch function lexes");
    let mut program = parser::parse(tokens, src).expect("the dispatch function parses");
    let Some(Item::Fn(mut f)) = program.items.pop() else {
        unreachable!("one function")
    };
    // A page updated by its parts' code (`parts`) is not drawn from `view`:
    // no handler is looked for in it.
    let derived = items
        .iter()
        .any(|i| matches!(i, Item::Fn(g) if g.name == "ayu_derived_parts"));
    let lean = items
        .iter()
        .any(|i| matches!(i, Item::Fn(g) if g.name == "ayu_derived_lean"));
    let to = if lean {
        "std/browser.dispatch_lean"
    } else if derived {
        "std/browser.dispatch_derived"
    } else {
        "std/browser.dispatch"
    };
    f.body = rename_call(f.body, "dispatch", to);
    f.params[0].ty = ret.clone();
    f.ret = Some(ret);
    items.push(Item::Fn(f));
    add_job(items, imported);
}

/// The function a page calls to run a job (see `add_job`).
pub const JOB_ENTRY: &str = "ayu_job";

/// For a web app that starts jobs (`browser.run`): `ayu_job(job)`, which the
/// page calls to run one, and which waits where the job does (`ayu.js`).
fn add_job(items: &mut Vec<Item>, imported: &mut [Item]) {
    let mut runs = false;
    // Whether it may stop one (`job.cancel()`; what is called `cancel` is
    // not known to be a job's here): then each runs in a task of its own.
    let mut stops = false;
    for item in items.iter_mut().chain(imported) {
        if let Item::Fn(f) = item {
            let own = !f.package.starts_with("std/");
            f.body.walk_mut(&mut |e| {
                stops |= own
                    && matches!(&e.kind, crate::ast::ExprKind::Method(_, m, _) | crate::ast::ExprKind::Field(_, m) if m == "cancel");
                // Called, or held as a value (`let f = browser.run`).
                runs |= matches!(&e.kind, crate::ast::ExprKind::Call(n, _) | crate::ast::ExprKind::Var(n) if n == "std/browser.run");
            });
        }
    }
    if !runs {
        return;
    }
    let src = "pub fn ayu_job(job: fn() -> (fn() with Dom) with Net, Spawn, Clock) -> (fn() with Dom) with Net, Spawn, Clock = run_job(job)\n";
    let tokens = lexer::lex(src).expect("the job function lexes");
    let mut program = parser::parse(tokens, src).expect("the job function parses");
    let Some(Item::Fn(mut f)) = program.items.pop() else {
        unreachable!("one function")
    };
    let run = if stops {
        "std/browser.run_job_apart"
    } else {
        "std/browser.run_job"
    };
    f.body = rename_call(f.body, "run_job", run);
    items.push(Item::Fn(f));
}

/// For a `main` that returns `Result[(), String]`, the function a run
/// calls in its place (SPEC §6.1, "Exit status"): the error on standard
/// error, and the status 1.
fn add_main_status(items: &mut Vec<Item>) {
    use crate::ast::TypeExpr;
    let Some(effects) = items.iter().find_map(|i| match i {
        Item::Fn(f) if f.name == "main" && f.params.is_empty() && f.test.is_none() => {
            match &f.ret {
                Some(TypeExpr::Named(n, args, _))
                    if n == "Result"
                        && matches!(args.as_slice(), [TypeExpr::Unit(_), TypeExpr::Named(s, a, _)] if s == "String" && a.is_empty()) =>
                {
                    Some(f.effects.iter().map(|(e, _)| e.clone()).collect::<Vec<_>>())
                }
                _ => None,
            }
        }
        _ => None,
    }) else {
        return;
    };
    let mut with = vec!["Stdio".to_string()];
    with.extend(effects.into_iter().filter(|e| e != "Stdio"));
    let src = format!(
        "pub fn {}() -> Int with {} = match main() {{\n  Ok(_) => 0\n  Err(e) => {{\n    eprint(e)\n    1\n  }}\n}}\n",
        crate::entry::STATUS_EXPORT,
        with.join(", ")
    );
    let tokens = lexer::lex(&src).expect("the status function lexes");
    let mut program = parser::parse(tokens, &src).expect("the status function parses");
    let Some(Item::Fn(f)) = program.items.pop() else {
        unreachable!("one function")
    };
    items.push(Item::Fn(f));
}

fn rename_call(mut e: crate::ast::Expr, from: &str, to: &str) -> crate::ast::Expr {
    if let crate::ast::ExprKind::Call(name, _) = &mut e.kind
        && name == from
    {
        *name = to.to_string();
    }
    e
}

/// The files of a package, lexed and parsed, in their order; `first` is the
/// number of the first of them among the program's files. Two files or more
/// that are long enough to pay for it are parsed on threads, each with the
/// compiler's stack.
fn parse_sources(
    sources: &[(PathBuf, String)],
    first: u32,
    module: &str,
    lang: LangVersion,
) -> Vec<Result<Program, CompileError>> {
    let one = |i: usize| {
        let text = &sources[i].1;
        let tokens = lexer::lex_file(text, first + i as u32)?;
        parser::parse_versioned(tokens, text, module, lang)
    };
    let bytes: usize = sources.iter().map(|(_, text)| text.len()).sum();
    let threads = if cfg!(target_family = "wasm") || bytes < PARSED_AT_ONCE {
        1
    } else {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(sources.len())
    };
    if threads < 2 {
        return (0..sources.len()).map(one).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Result<Program, CompileError>>>> = sources
        .iter()
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            std::thread::Builder::new()
                .stack_size(crate::COMPILER_STACK)
                .spawn_scoped(scope, || {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= sources.len() {
                            break;
                        }
                        let program = one(i);
                        *slots[i].lock().expect("a parsing thread stopped") = Some(program);
                    }
                })
                .expect("starting a parsing thread");
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .expect("a parsing thread stopped")
                .expect("every file was parsed")
        })
        .collect()
}

/// The length of a package's files, in bytes, from which they are parsed on
/// threads: below it, starting the threads takes longer than the parsing.
const PARSED_AT_ONCE: usize = 32 << 10;

/// Reads each of `files`.
fn read_all(files: &[PathBuf], at: Span) -> Result<Vec<(PathBuf, String)>, CompileError> {
    files
        .iter()
        .map(|f| {
            crate::sources::read(f)
                .map(|t| (f.clone(), t))
                .map_err(|e| CompileError::new(at, format!("cannot read {}: {e}", f.display())))
        })
        .collect()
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
pub(crate) fn qualify(item: &mut Item, path: &str) {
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
        Item::Impl(i) => i.package = path.to_string(),
        Item::Capability(c) => {
            c.name = name(c.public, &c.name);
            c.package = path.to_string();
        }
        Item::Trait(t) => {
            t.name = name(t.public, &t.name);
            t.package = path.to_string();
            for f in &mut t.methods {
                f.package = path.to_string();
            }
        }
    }
}

/// The package an item was imported from, empty for the main one's.
fn package_of(item: &Item) -> &str {
    match item {
        Item::Fn(f) => &f.package,
        Item::Struct(s) => &s.package,
        Item::Enum(e) => &e.package,
        Item::Impl(i) => &i.package,
        Item::Capability(c) => &c.package,
        Item::Trait(t) => &t.package,
    }
}

/// An item of the package `path` as it was before [`qualify`].
fn unqualify(item: &mut Item, path: &str) {
    let name = |name: &mut String| *name = name[path.len() + 1..].to_string();
    match item {
        Item::Fn(f) => {
            name(&mut f.name);
            f.package.clear();
        }
        Item::Struct(s) => {
            name(&mut s.name);
            s.package.clear();
        }
        Item::Enum(e) => {
            name(&mut e.name);
            e.variants.iter_mut().for_each(|v| name(&mut v.name));
            e.package.clear();
        }
        Item::Impl(i) => i.package.clear(),
        Item::Capability(c) => {
            name(&mut c.name);
            c.package.clear();
        }
        Item::Trait(t) => {
            name(&mut t.name);
            t.package.clear();
            t.methods.iter_mut().for_each(|f| f.package.clear());
        }
    }
}

/// The JavaScript files `items` of a file in the directory `dir` import, each
/// by its path from the program's root, by which the page has it.
fn js_from_root(items: &mut [Item], dir: &str) {
    use crate::ast::ExprKind;
    for item in items {
        if let Item::Fn(f) = item {
            f.body.walk_mut(&mut |e| {
                if let ExprKind::Call(n, args) = &mut e.kind
                    && n == crate::js::MODULE
                    && let Some(arg) = args.first_mut()
                    && let ExprKind::Str(file) = &mut arg.kind
                    && let Some(whole) = crate::js::from_root(dir, file)
                {
                    *file = format!("./{whole}");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn packages_of_the_project_take_its_language_version() {
        use crate::lang_version::{CURRENT, LangVersion};
        let dir = std::env::temp_dir().join(format!("ayu-package-version-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("ayu.toml"), "[package]\nayu = \"0.1\"\n").unwrap();
        std::fs::write(
            dir.join("main.ayu"),
            "import \"lib\"\nimport \"std/json\"\npub fn main() -> Int = lib.one()\n",
        )
        .unwrap();
        std::fs::write(dir.join("lib/lib.ayu"), "pub fn one() -> Int = 1\n").unwrap();
        let (_, versions) =
            super::load_versioned(&dir.join("main.ayu"), &mut Vec::new()).expect("it loads");
        assert_eq!(versions.main, LangVersion::new(0, 1));
        assert_eq!(versions.of("lib"), LangVersion::new(0, 1));
        assert_eq!(versions.of("std/json"), CURRENT);
        // A version this compiler does not know stops the load.
        std::fs::write(dir.join("ayu.toml"), "[package]\nayu = \"9.0\"\n").unwrap();
        let e = super::load_versioned(&dir.join("main.ayu"), &mut Vec::new()).unwrap_err();
        assert!(e.message.contains("this package needs ayu 9.0"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A package's files are parsed on threads; the error is still that of
    /// the first file with one, and of what it imports before the next
    /// file's.
    #[test]
    fn files_parsed_at_once_report_the_first_error() {
        let dir = std::env::temp_dir().join(format!("ayu-package-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Long enough for threads.
        let long = "// a line of a comment, to make the file long\n".repeat(1000);
        assert!(long.len() > super::PARSED_AT_ONCE);
        let bad = |name: &str| format!("{long}fn {name}( = 1\n");
        std::fs::write(dir.join("a.ayu"), bad("a")).unwrap();
        std::fs::write(dir.join("b.ayu"), bad("b")).unwrap();
        std::fs::write(dir.join("c.ayu"), format!("{long}pub fn main() {{}}\n")).unwrap();
        let mut files = Vec::new();
        let e = super::load(&dir, &mut files).unwrap_err();
        assert!(files[e.span.file as usize].ends_with("a.ayu"), "{e}");

        // What the first file imports is loaded before the second's error.
        std::fs::write(dir.join("a.ayu"), format!("import \"nowhere\"\n{long}")).unwrap();
        let mut files = Vec::new();
        let e = super::load(&dir, &mut files).unwrap_err();
        assert!(files[e.span.file as usize].ends_with("a.ayu"), "{e}");
        assert!(e.message.contains("nowhere"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_given_as_text_imports_standard_packages_only() {
        let app = "import \"std/browser\"\nimport \"std/html\"\n\
                   fn view(n: Int) -> html.Html[Int] = html.text(\"${n}\")\n\
                   pub fn main() -> browser.App[Int] with Dom = browser.page_app(0, view, fn(n: Int, _u) { n })\n";
        let typed = crate::check(app).expect("std/browser is built in");
        // A web app gets the entry the page calls for each event.
        let wasm = crate::codegen::generate(&typed, crate::codegen::Options::default());
        assert!(crate::web::is_app(&wasm));

        let fails = |src: &str| crate::check(src).err().expect("an error");
        let other = fails("import \"lib\"\npub fn main() {}\n");
        assert!(
            other.message.contains("cannot import packages, except"),
            "{other}"
        );
        let unknown = fails("import \"std/nothing\"\npub fn main() {}\n");
        assert!(
            unknown.message.contains("there is no standard package"),
            "{unknown}"
        );
    }
}
