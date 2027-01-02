//! The web target: `ayu build --target web` (SPEC §10.4).
//!
//! The module is the same as for the command line; the web build adds the
//! JavaScript runtime (`web/ayu.js`), which supplies the host imports, and a
//! page that runs `main` and shows what it prints. A browser offers fewer
//! capabilities than the command-line host, so a program that needs others is
//! rejected here, at build time, rather than failing to load.

use crate::error::Span;
use crate::head::Head;
use std::path::{Component, Path, PathBuf};

/// The JavaScript runtime.
pub const RUNTIME: &str = include_str!("web/ayu.js");

/// The runtime as pages load it, minified (`tools/minify-runtime` writes
/// it from [`RUNTIME`]; its first line says from which, see [`made_from`]).
pub const RUNTIME_MIN: &str = include_str!("web/ayu.min.js");

/// The same, of the runtime [`without_jobs`].
pub const RUNTIME_NO_JOBS_MIN: &str = include_str!("web/ayu.nojobs.min.js");

/// The same, of the [`lean`] runtime.
pub const RUNTIME_LEAN_MIN: &str = include_str!("web/ayu.lean.min.js");

/// A stand-in for the DOM, which the runtime loads only when an app is
/// started without an element where there is no DOM (a test under Node):
/// a page whose updates are compiled draws into it (SPEC §10.4).
pub const STAND_IN_DOM: &str = include_str!("web/dom.js");

/// The first line of a minified runtime: a hash (64-bit FNV-1a) of the
/// `ayu.js` it was made from, so that one left behind by a change is seen.
pub fn made_from(src: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in src.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("// Made by tools/minify-runtime from ayu.js {h:016x}: do not edit.")
}

/// A minified runtime as a page loads it: its code, or, if it was made from
/// another `ayu.js` than this compiler's (one changed and not minified
/// again), the runtime with its comments left out ([`shipped`]).
fn minified(min: &str, src: &str) -> String {
    match min.split_once('\n') {
        Some((head, code)) if head == made_from(RUNTIME) => code.to_string(),
        _ => shipped(src),
    }
}

/// The import modules a page supplies. (`ayu:scale` is there so that a test
/// that calls `assert_scales` is skipped, saying why: a page counts no
/// instructions.)
const SUPPORTED: &[&str] = &[
    "ayu:stdio",
    "ayu:dom",
    "ayu:trace",
    "ayu:random",
    "ayu:log",
    // Pure functions the host computes: a page has no RSA, so a signature
    // does not verify and signing fails (SPEC §6.1, "Signatures").
    crate::typeck::CRYPTO_MODULE,
    crate::codegen::SCALE_MODULE,
];

/// Imports a page supplies from modules it does not supply whole: the clock
/// can be read, but a page cannot sleep.
const SUPPORTED_FUNCS: &[(&str, &str)] = &[
    ("ayu:clock", "now"),
    ("ayu:clock", "monotonic"),
    // A call of `http.client()`, which waits where `browser.run` runs it.
    ("ayu:net", "http_send"),
    ("ayu:net", "take"),
];

/// What a page supplies to its jobs (`browser.run`), in which tasks take
/// turns where they wait (a build with `codegen::Options::page`).
const IN_JOBS: &[(&str, &str)] = &[
    ("ayu:clock", "sleep"),
    ("ayu:clock", "deadline"),
    ("ayu:clock", "passed"),
    ("wasi", "thread-spawn"),
    (crate::codegen::SCHED_MODULE, "wait"),
    (crate::codegen::SCHED_MODULE, "notify"),
    (crate::codegen::SCHED_MODULE, "idle"),
];

/// Whether a page supplies `effect`, or part of it (the clock's readings).
/// Not `Net`: only `http.client()` works there, and only in a job.
pub fn page_has(effect: crate::effects::Effect) -> bool {
    let module = effect.import_module();
    if effect == crate::effects::Effect::Net {
        return false;
    }
    SUPPORTED.contains(&module) || SUPPORTED_FUNCS.iter().any(|(m, _)| *m == module)
}

/// The imports of a module with threads whose threads run under the
/// deterministic scheduler (a build with `codegen::Options::sched`).
const SCHEDULED: &[(&str, &str)] = &[
    ("env", "memory"),
    ("wasi", "thread-spawn"),
    (crate::codegen::SCHED_MODULE, "wait"),
    (crate::codegen::SCHED_MODULE, "notify"),
    (crate::codegen::SCHED_MODULE, "yield"),
    (crate::codegen::SCHED_MODULE, "idle"),
];

/// Checks that a page can run `wasm`: it imports only what the runtime
/// supplies, and has no threads.
pub fn check(wasm: &[u8]) -> Result<(), String> {
    check_imports(wasm, false)
}

/// As [`check`], for a host that also runs threads, one at a time, under a
/// scheduler of its own: the module may import the shared memory,
/// `wasi.thread-spawn` and `ayu:sched`. The site's playground is one;
/// `web/ayu.js` alone is not.
pub fn check_scheduled(wasm: &[u8]) -> Result<(), String> {
    check_imports(wasm, true)
}

fn check_imports(wasm: &[u8], scheduled: bool) -> Result<(), String> {
    let runs_jobs = has_export(wasm, crate::package::JOB_ENTRY);
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::ImportSection(reader)) = payload else {
            continue;
        };
        for import in reader.into_imports() {
            let import = import.map_err(|e| e.to_string())?;
            if import.module == "ayu:net" && import.name == "http_send" && !runs_jobs {
                return Err(
                    "this program cannot run in a browser: it calls a server and waits, which a page does only in a job that an event starts with `browser.run`".to_string(),
                );
            }
            if SUPPORTED.contains(&import.module)
                || SUPPORTED_FUNCS.contains(&(import.module, import.name))
                || (scheduled && SCHEDULED.contains(&(import.module, import.name)))
            {
                continue;
            }
            if runs_jobs && IN_JOBS.contains(&(import.module, import.name)) {
                continue;
            }
            if (import.module, import.name) == ("ayu:clock", "sleep") {
                return Err(
                    "this program cannot run in a browser: it calls sleep, which a page does only in a job that an event starts with `browser.run`".to_string(),
                );
            }
            let why = match crate::effects::Effect::ALL
                .iter()
                .find(|e| e.import_module() == import.module)
            {
                Some(e) => format!(
                    "it uses the capability {}, which pages do not have (`ayu caps` shows which functions use it)",
                    e.name()
                ),
                None if import.module == "wasi" || import.name == "memory" => {
                    "it uses threads (`spawn` or channels), which are not supported on the web yet"
                        .to_string()
                }
                None => format!("it imports {}.{}", import.module, import.name),
            };
            return Err(format!("this program cannot run in a browser: {why}"));
        }
    }
    Ok(())
}

/// What a project says of its pages: `[web]` in its `ayu.toml` (SPEC §10.4).
#[derive(Debug, Default, PartialEq)]
pub struct Site {
    /// The project's directory, which the paths are from.
    root: PathBuf,
    title: Option<String>,
    lang: Option<String>,
    style: Option<String>,
    files: Option<String>,
    /// What the program says of the page's `<head>`.
    head: Head,
    /// Where each of its addresses of files is, and its title.
    head_files: Vec<String>,
    head_title: String,
}

impl Site {
    /// The same with what the page's program puts in its `<head>`; `place`
    /// says where a span is, for an error.
    pub fn with_head(self, head: Option<Head>, place: impl Fn(Span) -> String) -> Site {
        let head = head.unwrap_or_default();
        Site {
            head_files: head.files.iter().map(|(_, at)| place(*at)).collect(),
            head_title: head.title.as_ref().map_or_else(String::new, |t| place(t.1)),
            head,
            ..self
        }
    }

    /// An error if the program's `<head>` says what `ayu.toml` does too, or
    /// has the address of a file that the page does not: `there` are its files.
    fn check_head(&self, there: &[String]) -> Result<(), String> {
        if self.title.is_some() && self.head.title.is_some() {
            return Err(format!(
                "{}: the page has a <title> here and a title in `[web]` of ayu.toml: leave one out",
                self.head_title
            ));
        }
        for ((file, _), at) in self.head.files.iter().zip(&self.head_files) {
            if !there.contains(file) {
                let put = match &self.files {
                    Some(dir) => format!("put it in {dir}/, the `files` of `[web]` in ayu.toml"),
                    None => "put it in a directory that `files` of `[web]` in ayu.toml names, `files = \"public\"`".into(),
                };
                return Err(format!("{at}: the page has no file {file}: {put}"));
            }
        }
        Ok(())
    }

    /// The `[web]` of the project that `program` (a file or a directory) is in.
    pub fn of_program(program: &Path) -> Result<Site, String> {
        let dir = if program.is_dir() {
            program
        } else {
            program.parent().unwrap_or(Path::new(""))
        };
        Site::of_root(&crate::package::project_root(dir))
    }

    /// The `[web]` of the project at `root`.
    pub fn of_root(root: &Path) -> Result<Site, String> {
        let toml = std::fs::read_to_string(root.join("ayu.toml")).unwrap_or_default();
        let site = Site::read(&toml).map_err(|e| format!("ayu.toml: [web]: {e}"))?;
        Ok(Site {
            root: if root.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                root.to_path_buf()
            },
            ..site
        })
    }

    fn read(toml: &str) -> Result<Site, String> {
        let mut site = Site::default();
        let mut within = false;
        for line in toml.lines() {
            let line = crate::module::strip_comment(line);
            if line.starts_with('[') {
                within = line == "[web]";
                continue;
            }
            if !within || line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("expected `key = \"value\"`, found `{line}`"))?;
            let key = key.trim();
            let field = match key {
                "title" => &mut site.title,
                "lang" => &mut site.lang,
                "style" => &mut site.style,
                "files" => &mut site.files,
                _ => {
                    return Err(format!(
                        "there is no `{key}`: it has title, lang, style and files"
                    ));
                }
            };
            let text = value
                .trim()
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .filter(|v| !v.contains(['"', '\\']))
                .ok_or_else(|| format!("{key} is a text in quotes, with no `\"` or `\\` in it"))?;
            // A path stays in the project, whose build it is part of.
            if matches!(key, "style" | "files")
                && !Path::new(text)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            {
                return Err(format!(
                    "{key} = \"{text}\" is no path within the project, from the directory of ayu.toml"
                ));
            }
            *field = Some(text.to_string());
        }
        Ok(site)
    }

    /// Where the project's style sheet is, if it gives one.
    pub fn style_path(&self) -> Option<PathBuf> {
        self.style.as_ref().map(|s| self.root.join(s))
    }

    /// The style sheet, if the project gives one.
    fn style(&self) -> Result<Option<Vec<u8>>, String> {
        let Some(style) = &self.style else {
            return Ok(None);
        };
        std::fs::read(self.root.join(style))
            .map(Some)
            .map_err(|e| format!("ayu.toml: [web]: style = \"{style}\": {e}"))
    }

    /// The files that go beside the page built into `out`, each with its
    /// path there. Those whose names begin with a dot are left out (`.env`,
    /// `.DS_Store`): what is there is for everyone. `.well-known` is not.
    fn files(&self, out: &Path, name: &str) -> Result<Vec<(PathBuf, PathBuf)>, String> {
        let Some(files) = &self.files else {
            return Ok(Vec::new());
        };
        let wrong = |why: String| format!("ayu.toml: [web]: files = \"{files}\": {why}");
        let dir = self.root.join(files);
        let real = std::fs::canonicalize(&dir).map_err(|e| wrong(e.to_string()))?;
        if !real.is_dir() {
            return Err(wrong("it is no directory".into()));
        }
        // The project's own directory has its program in it.
        if std::fs::canonicalize(&self.root).is_ok_and(|r| r.starts_with(&real)) {
            return Err(wrong(
                "it is the project itself, and every file of it would be on the page: give a directory of its own".into(),
            ));
        }
        // (Where it is built may not be there yet.)
        let at = out.ancestors().find_map(|a| {
            std::fs::canonicalize(if a.as_os_str().is_empty() {
                Path::new(".")
            } else {
                a
            })
            .ok()
        });
        if at.is_some_and(|o| o.starts_with(&real)) {
            return Err(wrong(
                "the page is built into it, so it would hold itself".into(),
            ));
        }
        let mut found = Vec::new();
        published(&dir, Path::new(""), &mut found).map_err(wrong)?;
        let mine = [
            "index.html".to_string(),
            "ayu.js".into(),
            "dom.js".into(),
            "page.js".into(),
            "page.css".into(),
            "updates.json".into(),
            format!("{name}.wasm"),
            format!("{name}.sites"),
        ];
        for (_, to) in &found {
            // (Some file systems take `Page.js` and `page.js` as one.)
            if mine
                .iter()
                .any(|m| to.to_str().is_some_and(|t| t.eq_ignore_ascii_case(m)))
            {
                return Err(wrong(format!(
                    "the build writes a {} of its own: give yours another name",
                    to.display()
                )));
            }
        }
        Ok(found)
    }

    /// What the project's pages are made of beside its programs: the style
    /// sheet and the files, for `ayu dev` to look at.
    pub fn sources(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.style.iter().map(|s| self.root.join(s)).collect();
        if let Some(files) = &self.files {
            let mut found = Vec::new();
            let _ = published(&self.root.join(files), Path::new(""), &mut found);
            out.extend(found.into_iter().map(|(from, _)| from));
        }
        out
    }
}

/// The files under `dir`, each with its path from there after `at`.
fn published(dir: &Path, at: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .and_then(Iterator::collect::<std::io::Result<Vec<_>>>)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') && name != ".well-known" {
            continue;
        }
        let (from, to) = (entry.path(), at.join(&name));
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err(format!(
                "{} is a symbolic link, which may lead out of it: put the file there",
                to.display()
            ));
        }
        if kind.is_dir() {
            published(&from, &to, out)?;
        } else {
            out.push((from, to));
        }
    }
    Ok(())
}

/// Writes a web build of `wasm` to `dir`: `<name>.wasm`, `ayu.js` and an
/// `index.html` that runs `main` (with its `page.js` and `page.css`), and `dom.js`, which a browser never loads
/// (see [`STAND_IN_DOM`]); and what the project says of its pages (`site`).
/// `sheets` is the CSS its program gives ([`crate::styles::sheets`]), around the
/// project's own. With `lean` (an app whose page the
/// compiler derived, that gives no commands and listens to nothing), the
/// runtime is without what such an app never asks for (see [`lean`]); one
/// that starts no job gets it without what runs them ([`without_jobs`]). The
/// module's `ayu:sites` goes in a file of its own, `<name>.sites`, which
/// the page fetches only to explain a failure. Gives the files it wrote, by
/// their paths from `dir`.
pub fn write(
    dir: &Path,
    name: &str,
    wasm: &[u8],
    lean_app: bool,
    site: &Site,
    sheets: &crate::styles::Sheets,
    scripts: &crate::js::Scripts,
) -> Result<Vec<PathBuf>, String> {
    let around = Around::read(dir, name, site, sheets, scripts)?;
    write_files(
        dir,
        name,
        wasm,
        lean_app,
        site,
        &around.style,
        &scripts.modules,
    )
    .and_then(|mut written| {
        written.extend(around.copy(dir)?);
        Ok(written)
    })
    .map_err(|e| format!("writing {}: {e}", dir.display()))
}

/// Writes the page `name` into `dir` again, its module and runtime being those
/// of the same page built in `built`: for when only what is around them
/// changed (a style sheet, a picture), and no Ayu or JavaScript file did.
pub fn write_around(
    dir: &Path,
    built: &Path,
    name: &str,
    site: &Site,
    sheets: &crate::styles::Sheets,
    scripts: &crate::js::Scripts,
) -> Result<(), String> {
    let around = Around::read(dir, name, site, sheets, scripts)?;
    let write = || {
        std::fs::create_dir_all(dir)?;
        for file in [&format!("{name}.wasm"), "ayu.js", "dom.js", "page.js"] {
            std::fs::copy(built.join(file), dir.join(file))?;
        }
        // (A page may have neither.)
        for file in [&format!("{name}.sites"), "updates.json"] {
            if built.join(file).is_file() {
                std::fs::copy(built.join(file), dir.join(file))?;
            }
        }
        std::fs::write(dir.join("index.html"), page(name, site))?;
        std::fs::write(dir.join("page.css"), &around.style)?;
        around.copy(dir).map(|_| ())
    };
    write().map_err(|e: std::io::Error| format!("writing {}: {e}", dir.display()))
}

/// What goes around a page's module and runtime, read before anything is
/// written: a page is written whole or not at all.
struct Around {
    style: Vec<u8>,
    /// The files copied, each with its path in the page's directory.
    files: Vec<(PathBuf, PathBuf)>,
}

impl Around {
    fn read(
        dir: &Path,
        name: &str,
        site: &Site,
        sheets: &crate::styles::Sheets,
        scripts: &crate::js::Scripts,
    ) -> Result<Around, String> {
        let mut style = site.style()?.unwrap_or_else(|| PAGE_STYLE.into());
        if !sheets.libraries.is_empty() {
            let own = String::from_utf8_lossy(&style);
            style = crate::styles::after(&sheets.libraries, &own).into_bytes();
        }
        style.extend_from_slice(sheets.parts.as_bytes());
        let mut files = site.files(dir, name)?;
        for (from, to) in &scripts.files {
            if to == "ayu.js" || to == "page.js" || to == "dom.js" {
                return Err(format!(
                    "{} would replace the page's own {to}: give it another name, or put it in a directory",
                    from.display()
                ));
            }
            files.push((from.clone(), to.into()));
        }
        for (from, to) in &sheets.files {
            files.push((from.clone(), to.into()));
        }
        let mut there: Vec<String> = files
            .iter()
            .map(|(_, to)| to.to_string_lossy().replace('\\', "/"))
            .collect();
        there.extend(["page.css", "ayu.js", "page.js"].map(String::from));
        site.check_head(&there)?;
        Ok(Around { style, files })
    }

    /// Copies the files into `dir`, and gives their paths there.
    fn copy(self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut written = Vec::new();
        for (from, at) in self.files {
            let to = dir.join(&at);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(from, to)?;
            written.push(at);
        }
        Ok(written)
    }
}

fn write_files(
    dir: &Path,
    name: &str,
    wasm: &[u8],
    lean_app: bool,
    site: &Site,
    style: &[u8],
    modules: &[String],
) -> std::io::Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let (wasm, sites) = without_section(wasm, crate::codegen::SITES_SECTION);
    std::fs::write(dir.join(format!("{name}.wasm")), &wasm)?;
    if let Some(sites) = &sites {
        std::fs::write(dir.join(format!("{name}.sites")), sites)?;
    }
    let runtime = if has_export(&wasm, crate::package::JOB_ENTRY) {
        minified(RUNTIME_MIN, RUNTIME)
    } else if lean_app {
        minified(RUNTIME_LEAN_MIN, &lean(RUNTIME))
    } else {
        minified(RUNTIME_NO_JOBS_MIN, &without_jobs(RUNTIME))
    };
    std::fs::write(dir.join("ayu.js"), runtime)?;
    std::fs::write(dir.join("dom.js"), STAND_IN_DOM)?;
    std::fs::write(dir.join("index.html"), page(name, site))?;
    std::fs::write(dir.join("page.css"), style)?;
    std::fs::write(
        dir.join("page.js"),
        page_script(name, is_app(&wasm), sites.is_some(), modules),
    )?;
    let mut written = vec![
        format!("{name}.wasm").into(),
        "ayu.js".into(),
        "dom.js".into(),
        "index.html".into(),
        "page.css".into(),
        "page.js".into(),
    ];
    if sites.is_some() {
        written.push(format!("{name}.sites").into());
    }
    Ok(written)
}

/// What a compressed file is named after the file it is of: brotli, which
/// every browser takes from a server with TLS or on localhost, and gzip for
/// what takes no brotli.
#[cfg(feature = "runner")]
const COMPRESSED: [&str; 2] = ["br", "gz"];

/// Writes each of `files` in `dir` (what [`write`] gave) compressed beside
/// it, `<file>.br` and `<file>.gz`, for a server to send as they are
/// (std/http's `files`): both or neither, and only where they are smaller
/// than the file. A file the project gives one for itself is left alone. With
/// `off` nothing is compressed. What an earlier build left is taken away
/// either way, so no compressed file is of another build than its file.
#[cfg(feature = "runner")]
pub fn compress(dir: &Path, files: &[PathBuf], off: bool) -> std::io::Result<()> {
    let beside = |file: &Path, end: &str| {
        let mut name = file.as_os_str().to_owned();
        name.push(".");
        name.push(end);
        PathBuf::from(name)
    };
    let mut wanted = Vec::new();
    for file in files {
        let ours: Vec<PathBuf> = COMPRESSED.iter().map(|end| beside(file, end)).collect();
        if ours.iter().any(|f| files.contains(f)) {
            continue;
        }
        for f in &ours {
            match std::fs::remove_file(dir.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        if !off && compresses(file) {
            wanted.push(file);
        }
    }
    // The module takes nearly all of the time, so the others go beside it.
    std::thread::scope(|s| {
        let tasks: Vec<_> = wanted
            .into_iter()
            .map(|file| {
                s.spawn(move || {
                    let whole = std::fs::read(dir.join(file))?;
                    if whole.len() < 1024 {
                        return Ok(());
                    }
                    let (br, gz) = (ayu_compress::brotli(&whole)?, ayu_compress::gzip(&whole)?);
                    if br.len().max(gz.len()) >= whole.len() {
                        return Ok(());
                    }
                    std::fs::write(dir.join(beside(file, "br")), br)?;
                    std::fs::write(dir.join(beside(file, "gz")), gz)
                })
            })
            .collect();
        tasks
            .into_iter()
            .try_for_each(|t| t.join().expect("a file is compressed"))
    })
}

/// Whether a file is of a kind that gets smaller: text and modules, not
/// pictures, sound, WOFF fonts or archives, which are compressed already.
#[cfg(feature = "runner")]
fn compresses(file: &Path) -> bool {
    let end = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    matches!(
        end.to_ascii_lowercase().as_str(),
        "wasm"
            | "js"
            | "mjs"
            | "css"
            | "html"
            | "sites"
            | "json"
            | "map"
            | "webmanifest"
            | "txt"
            | "xml"
            | "svg"
            | "ico"
            | "ttf"
            | "otf"
    )
}

/// Whether `wasm` exports `name`.
fn has_export(wasm: &[u8], name: &str) -> bool {
    wasmparser::Parser::new(0).parse_all(wasm).any(|payload| {
        let Ok(wasmparser::Payload::ExportSection(reader)) = payload else {
            return false;
        };
        reader.into_iter().flatten().any(|e| e.name == name)
    })
}

/// `wasm` without its `name` section, the functions' names, which only a
/// browser's stack traces show (a failure's message is read from
/// `ayu:sites`); `wasm` itself if it cannot be read.
pub fn without_names(wasm: &[u8]) -> Vec<u8> {
    without_section(wasm, "name").0
}

/// `wasm` without the custom section `name`, and that section's contents,
/// if it has one; `wasm` itself if it cannot be read.
pub fn without_section(wasm: &[u8], name: &str) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut out = wasm_encoder::Module::new();
    let mut taken = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(payload) = payload else {
            return (wasm.to_vec(), None);
        };
        if let wasmparser::Payload::CustomSection(c) = &payload
            && c.name() == name
        {
            taken = Some(c.data().to_vec());
            continue;
        }
        if let Some((id, range)) = payload.as_section() {
            out.section(&wasm_encoder::RawSection {
                id,
                data: &wasm[range.start as usize..range.end as usize],
            });
        }
    }
    (out.finish(), taken)
}

/// The runtime [`without_jobs`], and without the lines between
/// `// ayu:full {` and `// ayu:full }`: drawing a page from `view` (a derived
/// page is drawn by operations), commands (timers, calls, downloads, what
/// goes to JavaScript), what the app listens to, and a state kept over a
/// reload.
pub fn lean(src: &str) -> String {
    without(&without_jobs(src), "full")
}

/// The runtime without the lines between `// ayu:jobs {` and
/// `// ayu:jobs }`: what runs a job (`browser.run`), its tasks and its calls.
/// A module that runs none does not export `ayu_job`.
pub fn without_jobs(src: &str) -> String {
    without(src, "jobs")
}

/// `src` without the lines between `// ayu:<part> {` and `// ayu:<part> }`.
fn without(src: &str, part: &str) -> String {
    let (open, close) = (format!("// ayu:{part} {{"), format!("// ayu:{part} }}"));
    let mut out = String::with_capacity(src.len());
    let mut cut = 0;
    for line in src.lines() {
        match line.trim() {
            t if t == open => cut += 1,
            t if t == close => cut -= 1,
            _ if cut == 0 => {
                out.push_str(line);
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

/// The runtime as a page loads it: without its comments, blank lines and
/// indentation (it is about two fifths of the size compressed). Every line
/// of code stays a line of its own, so no statement runs into the next; a
/// line in a template literal over several lines would change, so with one
/// (a line of code with an odd number of backquotes) it is shipped as it is.
pub fn shipped(src: &str) -> String {
    let mut out = String::with_capacity(src.len() / 2);
    let mut in_comment = false;
    for line in src.lines() {
        let t = line.trim();
        if in_comment {
            if t.contains("*/") {
                if !t.ends_with("*/") {
                    return src.to_string();
                }
                in_comment = false;
            }
            continue;
        }
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t.starts_with("/*") {
            match t.find("*/") {
                None => in_comment = true,
                Some(e) if e + 2 == t.len() => {}
                Some(_) => return src.to_string(),
            }
            continue;
        }
        if t.matches('`').count() % 2 == 1 {
            return src.to_string();
        }
        out.push_str(t);
        out.push('\n');
    }
    out
}

/// Whether `wasm` is a web app: it exports `ayu_dispatch` (see `std/browser`).
pub fn is_app(wasm: &[u8]) -> bool {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(Result::ok)
        .any(|p| match p {
            wasmparser::Payload::ExportSection(r) => r
                .into_iter()
                .filter_map(Result::ok)
                .any(|e| e.name == "ayu_dispatch"),
            _ => false,
        })
}

/// A page's `index.html`. Its script and its style are files of their own
/// ([`page_script`], [`PAGE_STYLE`]): a content security policy without
/// 'unsafe-inline' refuses those written in the page. `ayu.js` is named too,
/// so that it is fetched with `page.js` and not after it.
fn page(name: &str, site: &Site) -> String {
    let title = match (&site.head.title, &site.title) {
        (Some((title, _)), _) => title.clone(),
        (_, Some(title)) => escaped(title),
        _ => file_name(name),
    };
    let viewport = if site.head.viewport {
        ""
    } else {
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n"
    };
    // Before the style sheet, which a script after it would wait for.
    let head: String = site.head.tags.iter().map(|t| format!("{t}\n")).collect();
    let lang = escaped(site.lang.as_deref().unwrap_or("en"));
    format!(
        r#"<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
{viewport}<title>{title}</title>
{head}<link rel="stylesheet" href="./page.css">
<link rel="modulepreload" href="./ayu.js">
<script type="module" src="./page.js"></script>
</head>
<body>
<div id="app"></div>
<pre id="out"></pre>
</body>
</html>
"#
    )
}

/// `text` as HTML has it.
pub(crate) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `name` as the page's files are named after it.
fn file_name(name: &str) -> String {
    name.replace(['<', '>', '&', '"'], "")
}

/// A page's `page.css`.
const PAGE_STYLE: &str = "body { font-family: ui-monospace, monospace; margin: 2rem; }
.failure { color: #b00020; }
#out:empty { display: none; }
";

/// A page's `page.js`: runs `main`, or starts the app.
fn page_script(name: &str, app: bool, sites: bool, modules: &[String]) -> String {
    // The JavaScript files the program imports, loaded before it starts.
    let mut imports = String::new();
    let mut given = String::new();
    for (i, path) in modules.iter().enumerate() {
        let path = format!("{path:?}");
        imports += &format!("import * as js{i} from {path};\n");
        given += &format!("{path}: js{i}, ");
    }
    let given = if modules.is_empty() {
        String::new()
    } else {
        format!(", modules: {{ {} }}", given.trim_end_matches(", "))
    };
    let name = file_name(name);
    let sites = if sites {
        format!("\"./{name}.sites\"")
    } else {
        "undefined".to_string()
    };
    format!(
        r#"import {{ run, start }} from "./ayu.js";
{imports}const out = document.getElementById("out");
const show = (text, cls) => {{
  const line = document.createElement("div");
  line.textContent = text;
  if (cls) line.className = cls;
  out.append(line);
}};
const source = "./{name}.wasm";
// What explains a failure, fetched only when there is one.
const sites = {sites};
const print = (text) => show(text);
const fail = (e) => {{
  show(`error: ${{e.message}}`, "failure");
  // Where it happened, for one of a JavaScript library's.
  console.error(e);
}};
try {{
  if ({app}) {{
    // `ayuDev` is set by `ayu dev`'s entry alone: the state kept across
    // a reload, and what to tell it once the app has started.
    const dev = globalThis.ayuDev;
    // What the server answered as it drew the page (`browser.pages`).
    const answers = JSON.parse(document.getElementById("ayu-answers")?.textContent ?? "[]");
    const app = await start(source, document.getElementById("app"), {{ print, sites, onFailure: fail, kept: dev?.kept, answers{given} }});
    dev?.started(app);
  }} else {{
    const result = await run(source, {{ print, sites }});
    if (result !== undefined) show(`=> ${{result}}`);
  }}
}} catch (e) {{
  fail(e);
}}
"#
    )
}
