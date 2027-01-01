//! `ayu dev`: runs a project while it is written (SPEC §10.6, "`ayu dev`").
//!
//! `ayu dev <server> [--page <page>]`: the server is run with `ayu run`, and
//! run again each time a file of its project is saved and it still checks;
//! a change that does not check is shown, and the server that ran keeps
//! running. That is all for an API. With `--page`, the page is built for the
//! browser (`ayu build --target web`) and a dev entry serves it: its files,
//! and every other request passed on to the server, so the page calls its API
//! on its own host as it will in production. After each rebuild the entry
//! tells the page to reload, over server-sent events.
//!
//! What to run is given on the command line, never read from `ayu.toml`: the
//! command says what it does.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// What `ayu dev` was asked to run.
pub struct Options {
    /// The server's program (a file or a package directory), if any.
    pub server: Option<PathBuf>,
    /// The page's program, if any.
    pub page: Option<PathBuf>,
    /// The dev entry's port, with a page.
    pub port: u16,
    /// Where the server listens, which the entry passes requests on to.
    pub to: String,
    /// Whether the compiler written in Ayu builds the server and the page
    /// (`--selfhost`, as `ayu build --selfhost`).
    pub selfhost: bool,
}

/// The path the page listens to for "reload".
const RELOAD: &str = "/__ayu/reload";

/// The path of the script that listens to it ([`RELOADER`]).
const RELOAD_SCRIPT: &str = "/__ayu/reload.js";

/// How long to wait before the project's files are looked at again.
const LOOK: Duration = Duration::from_millis(50);

/// The longest it waits, in a project of many files.
const LOOK_LARGE: Duration = Duration::from_millis(300);

/// How long the files stay as they are before a save is taken to be over.
const SETTLE: Duration = Duration::from_millis(10);

/// How long between two tries whether the server listens: it starts in tens of
/// milliseconds, and a refused connection costs next to nothing.
const LISTENS: Duration = Duration::from_millis(5);

/// Runs until interrupted (SIGINT, SIGTERM), then stops the server.
pub fn run(opts: Options) -> Result<(), String> {
    if opts.page.is_some() && is_own(&opts.to, opts.port) {
        return Err(
            "--to is where the page itself is served (--port): each request would be passed on to itself, without end; give the server's port, or another --port"
                .into(),
        );
    }
    let ayu = std::env::current_exe().map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).map_err(|e| e.to_string())?;
    }
    let roots: Vec<PathBuf> = opts
        .server
        .iter()
        .chain(&opts.page)
        .map(|p| project_root(p))
        .collect();
    let built = std::env::temp_dir().join(format!("ayu-dev-{}", std::process::id()));
    let listeners: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
    // Before the first builds, so that a save that comes during them is seen.
    let mut seen = fingerprint(&roots);
    let mut page_dirty = false;
    // Whether the page in `built` is of the program as it was last seen.
    let mut page_built = false;
    if let Some(page) = &opts.page {
        page_built = build_page(&ayu, page, &built, opts.selfhost, false, || {
            page_dirty = fingerprint(&roots) != seen;
        });
        let listener = TcpListener::bind(("127.0.0.1", opts.port))
            .map_err(|e| format!("cannot listen on port {}: {e}", opts.port))?;
        eprintln!(
            "dev: http://127.0.0.1:{}/ serves {}, and passes the rest on to {}",
            opts.port,
            page.display(),
            opts.to
        );
        let (dir, to, listeners) = (built.clone(), opts.to.clone(), Arc::clone(&listeners));
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let (dir, to, listeners) = (dir.clone(), to.clone(), Arc::clone(&listeners));
                std::thread::spawn(move || entry(conn, &dir, &to, &listeners));
            }
        });
    }
    let module = built.with_extension("wasm");
    let mut server = opts
        .server
        .as_ref()
        .filter(|s| build_server(&ayu, s, &module, opts.selfhost))
        .and_then(|s| start_server(&ayu, s, &module));
    let mut pause = LOOK;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(pause);
        let start = Instant::now();
        let mut now = fingerprint(&roots);
        // A project of many files is looked at less often, so that waiting
        // for a save takes little of the machine.
        pause = (start.elapsed() * 10).clamp(LOOK, LOOK_LARGE);
        if !page_dirty && now == seen {
            continue;
        }
        // One save may write several files, or a file in parts: built once
        // they stay as they are.
        loop {
            std::thread::sleep(SETTLE);
            let after = fingerprint(&roots);
            if after == now || stop.load(Ordering::Relaxed) {
                break;
            }
            now = after;
        }
        // A style sheet or a picture is the page's alone (`[web]`): the
        // server goes on as it is, and the page keeps its module.
        let of_server = changed_program(&seen, &now);
        let around =
            page_built && !page_dirty && seen != now && !changed(&seen, &now).any(is_compiled);
        seen = now;
        page_dirty = false;
        // Both are built at the same time, and the page reloads once.
        let changed = std::thread::scope(|scope| {
            let page = opts.page.as_ref().map(|page| {
                let (ayu, built) = (&ayu, &built);
                let check = || page_dirty = fingerprint(&roots) != seen;
                scope.spawn(move || build_page(ayu, page, built, opts.selfhost, around, check))
            });
            let mut server_changed = false;
            if let Some(s) = opts.server.as_ref().filter(|_| of_server) {
                if build_server(&ayu, s, &module, opts.selfhost) {
                    if let Some(mut old) = server.take() {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                    eprintln!("dev: running {} again", s.display());
                    server = start_server(&ayu, s, &module);
                    server_changed = true;
                } else {
                    eprintln!(
                        "dev: {} does not check; the server that ran keeps running",
                        s.display()
                    );
                }
            }
            if let Some(page) = page {
                page_built = page.join().unwrap_or(false);
            }
            server_changed | page_built
        });
        if changed && opts.page.is_some() {
            // The page asks the server as it loads: once it listens (or
            // after 20 seconds, for one that does not start).
            if server.is_some() && of_server {
                let start = Instant::now();
                while TcpStream::connect(&opts.to).is_err()
                    && start.elapsed() < Duration::from_secs(20)
                    && !stop.load(Ordering::Relaxed)
                {
                    std::thread::sleep(LISTENS);
                }
            }
            reload(&listeners);
        }
    }
    if let Some(mut s) = server {
        let _ = s.kill();
        let _ = s.wait();
    }
    let _ = std::fs::remove_dir_all(&built);
    let _ = std::fs::remove_file(&module);
    Ok(())
}

/// Whether the address `to` is that of the dev entry, which listens on `port`
/// of this machine alone.
fn is_own(to: &str, port: u16) -> bool {
    // (The port first: a name of another port need not be looked up.)
    to.rsplit_once(':')
        .is_some_and(|(_, p)| p.parse() == Ok(port))
        && to.to_socket_addrs().is_ok_and(|mut found| {
            found.any(|a| match a.ip().to_canonical() {
                IpAddr::V4(ip) => ip == Ipv4Addr::LOCALHOST || ip.is_unspecified(),
                IpAddr::V6(ip) => ip.is_unspecified(),
            })
        })
}

/// The directory of the project `program` is in: the nearest above it with an
/// `ayu.toml`, or its own.
fn project_root(program: &Path) -> PathBuf {
    let start = if program.is_dir() {
        program.to_path_buf()
    } else {
        // (`main.ayu` has an empty parent, which is no directory to read.)
        match program.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
            _ => PathBuf::from("."),
        }
    };
    let start = std::fs::canonicalize(&start).unwrap_or(start);
    let mut at = start.as_path();
    loop {
        if at.join("ayu.toml").is_file() {
            return at.to_path_buf();
        }
        match at.parent() {
            Some(up) => at = up,
            None => return start,
        }
    }
}

/// The files that differ: changed, added or gone.
fn changed<'a>(was: &'a Files, now: &'a Files) -> impl Iterator<Item = &'a Path> {
    was.iter()
        .filter(|(p, seen)| now.get(*p) != Some(seen))
        .map(|(p, _)| p.as_path())
        .chain(
            now.keys()
                .filter(|p| !was.contains_key(*p))
                .map(PathBuf::as_path),
        )
}

/// Whether an Ayu file or an `ayu.toml` is among what differs.
fn changed_program(was: &Files, now: &Files) -> bool {
    changed(was, now).any(is_program)
}

fn is_program(p: &Path) -> bool {
    p.extension().is_some_and(|e| e == "ayu") || p.file_name().is_some_and(|n| n == "ayu.toml")
}

/// Whether the compiler reads `p` as it builds a page: an Ayu file or an
/// `ayu.toml`, or JavaScript and its type definitions, which the program is
/// checked against.
fn is_compiled(p: &Path) -> bool {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    is_program(p) || crate::js::is_file(&name) || crate::dts::is_file(&name)
}

/// Files with when each was last changed and its size.
type Files = BTreeMap<PathBuf, (SystemTime, u64)>;

/// Each Ayu file, JavaScript file and `ayu.toml` under the roots; `target/`,
/// `node_modules/` and hidden
/// directories left out. And the style sheet and the files that `[web]` puts
/// on the page.
fn fingerprint(roots: &[PathBuf]) -> Files {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, (SystemTime, u64)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "target" || name == "node_modules" {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                walk(&path, out);
            } else if name.ends_with(".ayu") || name == "ayu.toml" {
                let when = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                // `card.css` of `card.ayu`, which is on the page.
                if let Some(css) = crate::styles::beside(&path)
                    && let Ok(meta) = std::fs::metadata(&css)
                {
                    let when = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    out.insert(css, (when, meta.len()));
                }
                out.insert(path, (when, meta.len()));
            } else if crate::js::is_file(&name)
                || crate::dts::is_file(&name)
                || name.ends_with(".css")
            {
                let when = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                out.insert(path, (when, meta.len()));
            }
        }
    }
    let mut out = BTreeMap::new();
    for r in roots {
        walk(r, &mut out);
        // (A `[web]` that does not read is what the build says.)
        for path in crate::web::Site::of_root(r).map_or_else(|_| Vec::new(), |s| s.sources()) {
            if let Ok(meta) = std::fs::metadata(&path) {
                let when = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                out.insert(path, (when, meta.len()));
            }
        }
    }
    out
}

/// Builds the server into `module`, as `ayu run` would: whether it checks.
/// What is wrong is shown, and the module built before stays. The server is
/// run from the module, not from its files: a save that comes after this and
/// does not check would leave none running, as the one before is stopped.
/// Nor does a program without a `main` take its place: a file is empty for a
/// moment as it is saved, which builds.
fn build_server(ayu: &Path, program: &Path, module: &Path, selfhost: bool) -> bool {
    let next = module.with_extension("next.wasm");
    let mut build = Command::new(ayu);
    build.arg("build").arg(program);
    if selfhost {
        build.arg("--selfhost");
    }
    // `ayu run` has trace points only where it traces.
    if crate::trace::otlp_endpoint().is_none() {
        build.arg("--no-trace");
    }
    build
        .arg("-o")
        .arg(&next)
        .status()
        .is_ok_and(|s| s.success())
        && std::fs::read(&next).is_ok_and(|wasm| {
            let found = has_main(&wasm);
            if !found {
                eprintln!(
                    "error: {} has no function named 'main' to run (did you mark it `pub`?)",
                    program.display()
                );
            }
            found
        })
        && std::fs::rename(&next, module).is_ok()
}

/// Whether a module has a `main` to run.
fn has_main(wasm: &[u8]) -> bool {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .any(|payload| match payload {
            Ok(wasmparser::Payload::ExportSection(exports)) => {
                exports.into_iter().flatten().any(|e| e.name == "main")
            }
            _ => false,
        })
}

fn start_server(ayu: &Path, program: &Path, module: &Path) -> Option<Child> {
    let mut built = std::ffi::OsString::from("--built=");
    built.push(module);
    match Command::new(ayu).arg("run").arg(built).arg(program).spawn() {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("dev: cannot run {}: {e}", program.display());
            None
        }
    }
}

/// Builds the page into `dir`: whether it built. A page that does not build
/// is shown, and the one built before stays. With `around`, the program is as
/// it was when `dir` was built, and only what is around its module is made
/// again.
fn build_page(
    ayu: &Path,
    page: &Path,
    dir: &Path,
    selfhost: bool,
    around: bool,
    before_publish: impl FnOnce(),
) -> bool {
    let next = dir.with_extension("next");
    let _ = std::fs::remove_dir_all(&next);
    let mut build = Command::new(ayu);
    if around {
        let mut built = std::ffi::OsString::from("--built=");
        built.push(dir);
        build.arg("build").arg(built).arg(page);
    } else {
        build.arg("build").arg(page);
    }
    let ok = build
        .args(selfhost.then_some("--selfhost"))
        .args(["--target", "web", "--debug", "-o"])
        .arg(&next)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map(|o| {
            if !o.status.success() {
                eprint!("{}", String::from_utf8_lossy(&o.stderr));
            }
            o.status.success()
        })
        .unwrap_or(false);
    if ok {
        // A file added during the build can be served and removed before
        // the next poll. Remember that the inputs changed before making
        // the result visible, even if the next poll sees the old set.
        before_publish();
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::rename(&next, dir);
    } else {
        eprintln!(
            "dev: {} does not build; the page built before stays",
            page.display()
        );
    }
    ok
}

/// Tells every page listening to reload, and forgets those gone.
fn reload(listeners: &Mutex<Vec<TcpStream>>) {
    let mut ls = listeners.lock().unwrap();
    ls.retain_mut(|s| {
        s.write_all(b"data: reload\n\n")
            .and_then(|()| s.flush())
            .is_ok()
    });
}

/// The script the entry adds to the page: reload when told to, keeping the
/// state of an app given `.keep_on_reload()` (in the tab's session storage,
/// read back once). It runs before the page's module, which reads
/// `ayuDev` (see `crate::web`).
const RELOADER: &str = r#"(() => {
  const KEY = "ayu-dev-kept";
  const kept = sessionStorage.getItem(KEY);
  sessionStorage.removeItem(KEY);
  let app = null;
  globalThis.ayuDev = { kept: kept ?? undefined, started: (a) => { app = a; } };
  new EventSource("/__ayu/reload").onmessage = () => {
    try {
      const state = app?.keep();
      if (state != null) sessionStorage.setItem(KEY, state);
    } catch (e) {
      // A state that cannot be written is not kept; the page reloads all the same.
    }
    location.reload();
  };
})();
"#;

/// What loads it: a script of the page's own origin, since the server may
/// send a content security policy that refuses one written in the page. It
/// is no module, so it runs before the page's.
const LOAD_RELOADER: &str = r#"<script src="/__ayu/reload.js"></script>"#;

/// One connection to the dev entry: one request (the entry answers with
/// `Connection: close`).
fn entry(mut conn: TcpStream, dir: &Path, to: &str, listeners: &Mutex<Vec<TcpStream>>) {
    let Some((head, early)) = read_head(&mut conn) else {
        return;
    };
    let target = head
        .lines()
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");
    if path == RELOAD {
        let ok = conn
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\n")
            .is_ok();
        if ok {
            listeners.lock().unwrap().push(conn);
        }
        return;
    }
    // The app's own address too, where the server draws the page
    // (`browser.pages`); the page built here where it does not.
    if path == "/"
        && head.starts_with("GET ")
        && let Some(page) = drawn_page(&head, to, dir)
    {
        let _ = conn.write_all(&page);
        return;
    }
    let file = if path == RELOAD_SCRIPT {
        Some((RELOADER.as_bytes().to_vec(), "text/javascript"))
    } else {
        page_file(dir, path)
    };
    if let Some((body, kind)) = file {
        let _ = write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .and_then(|()| conn.write_all(&body));
        return;
    }
    pass_on(conn, &head, &early, to, dir);
}

/// The page's file at `path`, with its type: `/` is its `index.html`, with
/// the reloader added.
fn page_file(dir: &Path, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let name = if path == "/" {
        "index.html"
    } else {
        path.strip_prefix('/')?
    };
    // (What the build says of itself is for tests, not on the page.)
    let name = percent_decoded(name)?;
    if name == "updates.json"
        || name
            .split(['/', '\\'])
            .any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let file = dir.join(&name);
    let kind = match file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    };
    let body = std::fs::read(&file).ok()?;
    if name == "index.html" {
        return Some((with_reloader(&body), kind));
    }
    Some((body, kind))
}

/// A path of a request with its `%41` read, or `None` if it does not read.
fn percent_decoded(path: &str) -> Option<String> {
    let mut out = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [b, after @ ..] = rest {
        rest = after;
        if *b != b'%' {
            out.push(*b);
            continue;
        }
        let two = std::str::from_utf8(after.get(..2)?).ok()?;
        out.push(u8::from_str_radix(two, 16).ok()?);
        rest = &after[2..];
    }
    String::from_utf8(out).ok().filter(|p| !p.contains('\0'))
}

/// A page's `index.html` with the reloader added.
fn with_reloader(page: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(page)
        .replace("</body>", &format!("{LOAD_RELOADER}\n</body>"))
        .into_bytes()
}

/// What `browser.pages` has between the page's app and its other parts: the
/// answers the app was drawn with, after the app itself.
const ANSWERS: &str = r#"<script type="application/json" id="ayu-answers">"#;

/// How the title begins that the server drew of the app's.
const DRAWN_TITLE: &str = "<title data-page=";

/// The page's `<title>`, whole.
fn title(page: &str) -> Option<&str> {
    let from = page.find("<title")?;
    let end = from + page[from..].find("</title>")? + "</title>".len();
    Some(&page[from..end])
}

/// What is between an element's tags.
fn text_of(element: &str) -> &str {
    let from = element.find('>').map_or(0, |i| i + 1);
    &element[from..element.rfind("</").unwrap_or(element.len()).max(from)]
}

/// Where a built page shows its app.
const APP: &str = r#"<div id="app"></div>"#;

/// What the server drew in `page` in place of [`APP`], if it did: the app and
/// its answers. (The answers have no `<`, and nothing after them has their tag.) The title
/// it drew is in the page's own place ([`DRAWN_TITLE`]).
fn drawn(page: &str) -> Option<&str> {
    let from = page.find(r#"<div id="app">"#)?;
    let answers = page.rfind(ANSWERS).filter(|&at| at > from)?;
    let end = answers + page[answers..].find("</script>")? + "</script>".len();
    Some(&page[from..end])
}

/// The server's answer for `/`, if it is a page it drew.
fn drawn_page(head: &str, to: &str, dir: &Path) -> Option<Vec<u8>> {
    let mut up = TcpStream::connect(to).ok()?;
    up.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    up.write_all(closing(head).as_bytes()).ok()?;
    let mut got = Vec::new();
    // A server may answer with something else that does not end: read only
    // as far as it is a page.
    let mut buf = [0u8; 16 * 1024];
    let mut split = None;
    loop {
        match up.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(_) => return None,
        }
        if split.is_none() {
            split = got.windows(4).position(|w| w == b"\r\n\r\n");
            if split.is_some_and(|at| !is_html_answer(&String::from_utf8_lossy(&got[..at]))) {
                return None;
            }
        }
    }
    let at = split?;
    let body = &got[at + 4..];
    drawn(&String::from_utf8_lossy(body))?;
    fresh_page(&String::from_utf8_lossy(&got[..at]), body, dir)
}

/// Whether the head of an answer says a page: 200, in HTML.
fn is_html_answer(head: &str) -> bool {
    let mut lines = head.split("\r\n");
    let ok = lines
        .next()
        .is_some_and(|l| l.split(' ').nth(1) == Some("200"));
    ok && lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("content-type:") && l.contains("text/html")
    })
}

/// The answer the server gave for a page address (std/http's `pages`), with
/// the page this entry built in place of the one the server read when it
/// started, which may be older, around the app if the server drew it; `None`
/// if the body is no page built by Ayu (it loads `./ayu.js`), or nothing was
/// built.
fn fresh_page(head: &str, body: &[u8], dir: &Path) -> Option<Vec<u8>> {
    let body = String::from_utf8_lossy(body);
    if !body.contains("\"./ayu.js\"") {
        return None;
    }
    let built = std::fs::read(dir.join("index.html")).ok()?;
    let page = with_reloader(&built);
    let page = String::from_utf8_lossy(&page);
    let page = if page.contains("<base") {
        page.into_owned()
    } else {
        page.replacen("<head>", "<head>\n<base href=\"/\">", 1)
    };
    let page = match drawn(&body) {
        Some(app) => {
            let page = page.replacen(APP, app, 1);
            match (
                title(&page),
                title(&body).filter(|t| t.starts_with(DRAWN_TITLE)),
            ) {
                (Some(own), Some(drawn)) => {
                    // The app's, beside the title the page has now.
                    let kept = text_of(own).replace('"', "&quot;");
                    let new = format!("{DRAWN_TITLE}\"{kept}\">{}</title>", text_of(drawn));
                    page.replacen(&own.to_string(), &new, 1)
                }
                _ => page,
            }
        }
        None => page,
    };
    let lines: Vec<&str> = head
        .split("\r\n")
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            !l.starts_with("content-length:") && !l.starts_with("transfer-encoding:")
        })
        .collect();
    let mut out = format!(
        "{}\r\nContent-Length: {}\r\n\r\n",
        lines.join("\r\n"),
        page.len()
    )
    .into_bytes();
    out.extend_from_slice(page.as_bytes());
    Some(out)
}

/// Reads a request's head: it, and what came after it in the same read.
fn read_head(conn: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut reader = BufReader::new(conn.try_clone().ok()?);
    let mut head = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let end = line == "\r\n" || line == "\n";
        head.push_str(&line);
        if end || head.len() > 64 * 1024 {
            break;
        }
    }
    Some((head, reader.buffer().to_vec()))
}

/// A request's head for a connection of its own: its `Connection` header goes.
fn closing(head: &str) -> String {
    let mut lines: Vec<&str> = head
        .trim_end()
        .split("\r\n")
        .filter(|l| !l.to_ascii_lowercase().starts_with("connection:"))
        .collect();
    lines.push("Connection: close");
    format!("{}\r\n\r\n", lines.join("\r\n"))
}

/// Passes a request on to the server and its answer back, as one
/// connection each.
fn pass_on(mut conn: TcpStream, head: &str, early: &[u8], to: &str, dir: &Path) {
    let Ok(mut up) = TcpStream::connect(to) else {
        let text =
            format!("the server at {to} is not answering: it may be starting, or not build\n");
        let _ = write!(
            conn,
            "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        return;
    };
    let head = closing(head);
    if up
        .write_all(head.as_bytes())
        .and_then(|()| up.write_all(early))
        .is_err()
    {
        return;
    }
    if let (Ok(mut from), Ok(mut into)) = (conn.try_clone(), up.try_clone()) {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from, &mut into);
            let _ = into.shutdown(Shutdown::Write);
        });
    }
    let mut buf = [0u8; 16 * 1024];
    // The answer's head: a page's body is read whole (the server closes the
    // connection after it), any other answer passed on as it comes, so
    // that an event stream flows.
    let mut got = Vec::new();
    let split = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(at);
        }
        match up.read(&mut buf) {
            Ok(0) | Err(_) => break None,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    };
    if let Some(at) = split {
        let answer_head = String::from_utf8_lossy(&got[..at]).into_owned();
        if is_html_answer(&answer_head) {
            let mut body = got[at + 4..].to_vec();
            let _ = up.read_to_end(&mut body);
            let _ = match fresh_page(&answer_head, &body, dir) {
                Some(page) => conn.write_all(&page),
                None => conn
                    .write_all(&got[..at + 4])
                    .and_then(|()| conn.write_all(&body)),
            };
            let _ = conn.shutdown(Shutdown::Both);
            return;
        }
    }
    if conn.write_all(&got).is_err() {
        return;
    }
    loop {
        match up.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if conn.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = conn.shutdown(Shutdown::Both);
}
