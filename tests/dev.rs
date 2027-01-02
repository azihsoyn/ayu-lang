//! `ayu dev` (SPEC §10.6): the server run again on each save that checks,
//! the one that ran kept when a save does not check, and with a page, a dev
//! entry that serves it, passes the rest on to the server, and tells the page
//! to reload. On ports of this machine alone.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A port nothing listens on now.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Two of them: both held until both are chosen, or the second may be the first
/// again.
fn two_free_ports() -> (u16, u16) {
    let held = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    let [a, b] = held.each_ref().map(|l| l.local_addr().unwrap().port());
    (a, b)
}

/// A GET's whole answer, or `None` if nothing answers.
fn get(port: u16, path: &str) -> Option<String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Waits (up to a minute) until `f` gives something.
fn until<T>(what: &str, f: impl FnMut() -> Option<T>) -> T {
    until_for(what, Duration::from_secs(60), f)
}

/// The same, up to `limit`.
fn until_for<T>(what: &str, limit: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(x) = f() {
            return x;
        }
        assert!(start.elapsed() < limit, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `ayu dev` with `args`, in `dir`.
struct Dev(Child);

impl Dev {
    fn start(dir: &Path, args: &[&str]) -> Dev {
        Dev::start_with(dir, args, &[])
    }

    /// The same with the variables `envs` set.
    fn start_with(dir: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Dev {
        Dev(Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("dev")
            .args(args)
            .current_dir(dir)
            .env("AYU_NO_CACHE", "1")
            .envs(envs.iter().copied())
            .spawn()
            .unwrap())
    }
}

impl Drop for Dev {
    /// Interrupts it, as ^C does: it stops the server it runs.
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-INT", &self.0.id().to_string()])
            .status();
        let _ = self.0.wait();
    }
}

/// What an `ayu dev` has said, read as it says it (so that it never waits to
/// say it), for a test to wait for and to show when it fails.
struct Said(Arc<Mutex<String>>);

impl Said {
    fn start(dir: &Path, args: &[&str]) -> (Dev, Said) {
        let mut dev = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("dev")
            .args(args)
            .current_dir(dir)
            .env("AYU_NO_CACHE", "1")
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(dev.stderr.take().unwrap()).lines();
        let said = Arc::new(Mutex::new(String::new()));
        let all = Arc::clone(&said);
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                *all.lock().unwrap() += &format!("{line}\n");
            }
        });
        (Dev(dev), Said(said))
    }

    /// Waits (up to a minute) until it has said `what`.
    fn until(&self, what: &str) {
        self.wait(what, Duration::from_millis(1), || {
            self.0.lock().unwrap().contains(what)
        });
    }

    /// Waits (up to a minute) until the server says hello from `version`.
    fn answers(&self, port: u16, version: &str) {
        let end = format!("\"hello {version}\"");
        self.wait(version, Duration::from_millis(200), || {
            get(port, "/api/hello").is_some_and(|a| a.ends_with(&end))
        });
    }

    fn wait(&self, what: &str, pause: Duration, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "waited too long for {what}; ayu dev said:\n{}",
                self.0.lock().unwrap()
            );
            std::thread::sleep(pause);
        }
    }
}

fn project(name: &str, port: u16) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-dev-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["api", "server", "page"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"todo\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("api/api.ayu"),
        "import \"std/http\"\n\npub fn hello() -> http.Endpoint[(), String] = http.get(\"/api/hello\")\n",
    )
    .unwrap();
    write_server(&dir, port, "v1");
    std::fs::write(
        dir.join("page/main.ayu"),
        r#"import "std/browser"
import "std/html"
import "std/http"
import "api"

struct Page derives Eq, Show { said: String }

impl Page {
  fn got(self, r: Result[String, http.Error]) -> Page = match r {
    Ok(t) => Page { said: t }
    Err(e) => Page { said: e.message }
  }
}

fn view(p: Page) -> html.Html[Page] = <p>said: ${p.said}</p>

pub fn main() -> browser.App[Page] with Dom = browser.page_app(Page { said: "" }, view, fn(p, _) {
  browser.fetch(api.hello(), (), Page.got)
  p
})
"#,
    )
    .unwrap();
    dir
}

fn write_server(dir: &Path, port: u16, says: &str) {
    std::fs::write(
        dir.join("server/main.ayu"),
        format!(
            r#"import "std/http"
import "api"

fn hi(nothing: ()) -> Result[String, http.Error] = Ok("hello {says}")

fn app(req: http.Request) -> http.Response = http.router(req).handle(api.hello(), hi).response()

pub fn main() with Net, Spawn {{
  let _ = http.server().on("127.0.0.1", port: {port}).run(app)
}}
"#
        ),
    )
    .unwrap();
}

#[test]
fn an_api_alone_runs_again_on_each_save_that_checks() {
    let port = free_port();
    let dir = project("api", port);
    let said = |port| get(port, "/api/hello").filter(|a| a.starts_with("HTTP/1.1 200"));
    {
        let _dev = Dev::start(&dir, &["server/main.ayu"]);
        let first = until("the server", || said(port));
        assert!(first.ends_with("\"hello v1\""), "{first}");
        write_server(&dir, port, "v2");
        until("the server run again", || {
            said(port).filter(|a| a.ends_with("\"hello v2\""))
        });
        // A save that does not check: the server that ran keeps answering.
        // One request may find it busy on a loaded machine (or between the
        // runs a late event of the last save starts), so it is asked again
        // for a while; one that was stopped would not answer at all.
        std::fs::write(dir.join("server/main.ayu"), "fn broken( {\n").unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let kept = until("the server that ran", || said(port));
        assert!(kept.ends_with("\"hello v2\""), "{kept}");
    }
    // Interrupted, it stopped the server.
    until("the server to stop", || {
        get(port, "/api/hello").is_none().then_some(())
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A save that does not check right after one that does: what was checked is
/// what runs, and the files are not read again once the server before it is
/// stopped.
#[test]
fn a_broken_save_right_after_a_good_one_stops_nothing() {
    let port = free_port();
    let dir = project("quick", port);
    let (_dev, said) = Said::start(&dir, &["server/main.ayu"]);
    said.answers(port, "v1");
    write_server(&dir, port, "v2");
    // As soon as it says that it runs the server again.
    said.until("again");
    std::fs::write(dir.join("server/main.ayu"), "fn broken( {\n").unwrap();
    said.answers(port, "v2");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file is empty for a moment as it is saved (emptied, then written), and an
/// empty program builds: the server that ran is not stopped for one.
#[test]
fn a_save_seen_while_its_file_is_empty_stops_nothing() {
    let port = free_port();
    let dir = project("empty", port);
    let (_dev, said) = Said::start(&dir, &["server/main.ayu"]);
    said.answers(port, "v1");
    std::fs::write(dir.join("server/main.ayu"), "").unwrap();
    said.until("keeps running");
    said.answers(port, "v1");
    write_server(&dir, port, "v2");
    said.answers(port, "v2");
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ayu dev main.ayu`, in the program's own directory: the parent of that path
/// is the empty one, which is no directory to look for changes in.
#[test]
fn a_program_named_without_a_directory_is_watched() {
    let port = free_port();
    let dir = project("bare", port);
    let says = |says: &str| {
        write_server(&dir, port, says);
        std::fs::rename(dir.join("server/main.ayu"), dir.join("main.ayu")).unwrap();
    };
    says("v1");
    let _dev = Dev::start(&dir, &["main.ayu"]);
    for version in ["v1", "v2"] {
        says(version);
        until(version, || {
            get(port, "/api/hello").filter(|a| a.ends_with(&format!("\"hello {version}\"")))
        });
    }
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_is_served_with_its_api_and_reloads_after_a_save() {
    let (entry, port) = two_free_ports();
    let dir = project("page", port);
    let to = format!("127.0.0.1:{port}");
    let entry_port = entry.to_string();
    let _dev = Dev::start(
        &dir,
        &[
            "server/main.ayu",
            "--page",
            "page/main.ayu",
            "--port",
            &entry_port,
            "--to",
            &to,
        ],
    );
    // The page, with what reloads it, and its module and runtime.
    let index = until("the page", || {
        get(entry, "/").filter(|a| a.contains("200 OK"))
    });
    assert!(
        index.contains("<script src=\"/__ayu/reload.js\"></script>"),
        "{index}"
    );
    let reloader = get(entry, "/__ayu/reload.js").unwrap();
    assert!(
        reloader.contains("text/javascript")
            && reloader.contains("new EventSource(\"/__ayu/reload\")"),
        "{reloader}"
    );
    assert!(get(entry, "/ayu.js").unwrap().contains("200 OK"));
    assert!(get(entry, "/page.js").unwrap().contains("text/javascript"));
    assert!(get(entry, "/page.css").unwrap().contains("text/css"));
    assert!(
        get(entry, "/main.wasm")
            .unwrap()
            .contains("application/wasm")
    );
    // Anything else is the server's.
    let api = until("the API through the entry", || {
        get(entry, "/api/hello").filter(|a| a.starts_with("HTTP/1.1 200"))
    });
    assert!(api.ends_with("\"hello v1\""), "{api}");
    // A page listening to the entry is told to reload after a save.
    let mut events = TcpStream::connect(("127.0.0.1", entry)).unwrap();
    events
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    write!(
        events,
        "GET /__ayu/reload HTTP/1.1\r\nHost: localhost\r\n\r\n"
    )
    .unwrap();
    let mut buf = [0u8; 4096];
    let n = events.read(&mut buf).unwrap();
    assert!(String::from_utf8_lossy(&buf[..n]).contains("text/event-stream"));
    write_server(&dir, port, "v2");
    let mut got = String::new();
    while !got.contains("data: reload") {
        let n = events.read(&mut buf).unwrap();
        assert!(n > 0, "the entry closed the events: {got}");
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    // Told once the server listens again: the page's call is answered.
    let api = get(entry, "/api/hello").expect("the server, listening again");
    assert!(api.ends_with("\"hello v2\""), "{api}");
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `--selfhost`, the compiler written in Ayu builds the server and the
/// page (it is built first, into `$AYU_HOME`), and a save builds them again.
#[test]
fn the_ayu_compiler_builds_what_it_serves_with_selfhost() {
    let (entry, port) = two_free_ports();
    let dir = project("selfhost", port);
    let home = dir.join("home");
    let to = format!("127.0.0.1:{port}");
    let entry_port = entry.to_string();
    let _dev = Dev::start_with(
        &dir,
        &[
            "server/main.ayu",
            "--page",
            "page/main.ayu",
            "--port",
            &entry_port,
            "--to",
            &to,
            "--selfhost",
        ],
        &[("AYU_HOME", &home)],
    );
    // (Building the compiler takes a while the first time.)
    let long = Duration::from_secs(600);
    let index = until_for("the page", long, || {
        get(entry, "/").filter(|a| a.contains("200 OK"))
    });
    assert!(index.contains("/__ayu/reload.js"), "{index}");
    assert!(
        get(entry, "/main.wasm")
            .unwrap()
            .contains("application/wasm")
    );
    let api = until_for("the API through the entry", long, || {
        get(entry, "/api/hello").filter(|a| a.starts_with("HTTP/1.1 200"))
    });
    assert!(api.ends_with("\"hello v1\""), "{api}");
    // The Ayu compiler was built, and built them.
    assert!(
        home.join("selfhost").is_dir(),
        "no compiler in {}",
        home.display()
    );
    write_server(&dir, port, "v2");
    until_for("the server built again", long, || {
        get(entry, "/api/hello").filter(|a| a.ends_with("\"hello v2\""))
    });
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What `[web]` puts on the page is served as it is, wherever it lies, and a
/// save of it is shown; the server goes on as it was.
#[test]
fn a_style_sheet_and_a_picture_are_the_pages() {
    let (entry, port) = two_free_ports();
    let dir = project("site", port);
    let toml = std::fs::read_to_string(dir.join("ayu.toml")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        format!("{toml}\n[web]\ntitle = \"Rods\"\nstyle = \"style.css\"\nfiles = \"public\"\n"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("public/img")).unwrap();
    std::fs::write(dir.join("style.css"), "p { color: red }").unwrap();
    std::fs::write(dir.join("public/img/a b.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("public/.env"), "SECRET").unwrap();
    let to = format!("127.0.0.1:{port}");
    let entry_port = entry.to_string();
    let _dev = Dev::start(
        &dir,
        &[
            "server/main.ayu",
            "--page",
            "page/main.ayu",
            "--port",
            &entry_port,
            "--to",
            &to,
        ],
    );
    let index = until("the page", || {
        get(entry, "/").filter(|a| a.contains("page.js"))
    });
    assert!(index.contains("<title>Rods</title>"), "{index}");
    let css = get(entry, "/page.css").unwrap();
    assert!(css.contains("color: red"), "{css}");
    let svg = get(entry, "/img/a%20b.svg").unwrap();
    assert!(
        svg.contains("image/svg+xml") && svg.ends_with("<svg/>"),
        "{svg}"
    );
    // (Dev servers have served what is beside the page.)
    for path in [
        "/.env",
        "/img/../../ayu.toml",
        "/..%2f..%2fayu.toml",
        "/%2e%2e/%2e%2e/ayu.toml",
        "/..%5cayu.toml",
        "//etc/passwd",
        "/%00",
        "/%zz",
        "/updates.json",
    ] {
        let said = get(entry, path).unwrap_or_default();
        assert!(
            !said.contains("SECRET") && !said.contains("[package]") && !said.contains("root:"),
            "{path}: {said}"
        );
    }
    std::fs::write(dir.join("style.css"), "p { color: blue; }").unwrap();
    until("the style sheet saved", || {
        get(entry, "/page.css").filter(|a| a.contains("color: blue"))
    });
    // The CSS beside `page/main.ayu`, new and changed.
    for color in ["green", "teal"] {
        std::fs::write(dir.join("page/main.css"), format!("b {{ color: {color} }}")).unwrap();
        until("the component's style sheet", || {
            get(entry, "/page.css").filter(|a| a.contains(color) && a.contains("color: blue"))
        });
    }
    // A JavaScript file that the page imports.
    let page = dir.join("page/main.ayu");
    let text = std::fs::read_to_string(&page).unwrap();
    std::fs::write(
        &page,
        format!("import \"./lib.js\"\n{text}\nfn two() -> js.Value with Dom = lib.two\n").replacen(
            "import \"std/html\"",
            "import \"std/html\"\nimport \"std/js\"",
            1,
        ),
    )
    .unwrap();
    for n in ["2", "3"] {
        std::fs::write(dir.join("page/lib.js"), format!("export const two = {n};")).unwrap();
        until("the JavaScript file", || {
            get(entry, "/page/lib.js").filter(|a| a.contains(&format!("two = {n}")))
        });
    }
    // A library's style sheet, imported and then changed.
    let text = std::fs::read_to_string(&page).unwrap();
    std::fs::write(dir.join("page/lib.css"), "i { color: pink }").unwrap();
    std::fs::write(&page, format!("import \"./lib.css\"\n{text}")).unwrap();
    for color in ["pink", "plum"] {
        std::fs::write(dir.join("page/lib.css"), format!("i {{ color: {color} }}")).unwrap();
        until("the library's style sheet", || {
            get(entry, "/page.css").filter(|a| a.contains(color))
        });
    }
    // Its type definitions, which are wrong and then right.
    std::fs::write(dir.join("page/lib.d.ts"), "export const three: number;").unwrap();
    std::fs::write(dir.join("page/lib.js"), "export const two = 4;").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(1));
    std::fs::write(dir.join("page/lib.d.ts"), "export const two: number;").unwrap();
    until(
        "the JavaScript file, once its definitions are right",
        || get(entry, "/page/lib.js").filter(|a| a.contains("two = 4")),
    );
    std::fs::write(dir.join("public/new.txt"), "new").unwrap();
    until("a file added", || {
        get(entry, "/new.txt").filter(|a| a.ends_with("new"))
    });
    std::fs::remove_file(dir.join("public/new.txt")).unwrap();
    let start = std::time::Instant::now();
    loop {
        let answer = get(entry, "/new.txt");
        if answer.as_ref().is_some_and(|a| !a.ends_with("new")) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "after removing a published file, the entry {}",
            if answer.is_some() {
                "still served its previous contents"
            } else {
                "gave no response"
            }
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A form's state, kept across a reload: what `ayu dev`'s entry does with
/// `app.keep()` and the `kept` option, here in Node with the module itself.
#[test]
fn an_app_that_keeps_its_state_goes_on_from_it_after_a_reload() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-dev-keep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = |name: &str, keeps: bool, field: &str| {
        let src = format!(
            r#"import "std/browser"
import "std/html"
import "std/json"

struct Form derives Eq, Show, Json, With {{
  {field}: String
  count: Int
}}

fn view(f: Form) -> html.Html[Form] =
  <div>
    <input oninput=${{fn(s: String) {{ f.with({field}: s) }}}}/>
    <button onclick=${{f.with(count: f.count + 1)}}>${{f.{field}}} ${{f.count}}</button>
  </div>

pub fn main() -> browser.App[Form] with Dom = browser.page_app(Form {{ {field}: "", count: 0 }}, view, fn(f, _) {{ f }}){}
"#,
            if keeps { ".keep_on_reload()" } else { "" }
        );
        let file = dir.join(format!("{name}.ayu"));
        std::fs::write(&file, src).unwrap();
        let out = dir.join(name);
        let built = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["build", file.to_str().unwrap(), "--target", "web", "-o"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        out.join(format!("{name}.wasm"))
    };
    let keeps = app("keeps", true, "draft");
    let changed = app("changed", true, "title");
    let forgets = app("forgets", false, "draft");
    let runtime = dir.join("keeps/ayu.js");
    std::fs::write(
        dir.join("drive.mjs"),
        format!(
            r#"
import {{ start }} from {runtime:?};
import {{ readFileSync }} from "node:fs";
const load = (p, kept) => start(readFileSync(p), null, {{ kept }});
const lines = [];
const a = await load({keeps:?});
a.dispatch(0, "milk");
a.dispatch(1);
const kept = a.keep();
lines.push(kept);
// The page reloads: the app starts again, and goes on from what was kept.
lines.push((await load({keeps:?}, kept)).html());
// Code whose state no longer reads as what was kept starts as `init` says.
lines.push((await load({changed:?}, kept)).html());
// An app that does not keep its state keeps nothing, and ignores `kept`.
const f = await load({forgets:?});
f.dispatch(0, "eggs");
lines.push(String(f.keep()));
lines.push((await load({forgets:?}, kept)).html());
console.log(lines.join("\n"));
"#
        ),
    )
    .unwrap();
    let node = Command::new("node")
        .arg(dir.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            r#"{"draft":"milk","count":1}"#,
            "<div><input oninput=\"0\"></input><button onclick=\"1\">milk 1</button></div>",
            "<div><input oninput=\"0\"></input><button onclick=\"1\"> 0</button></div>",
            "null",
            "<div><input oninput=\"0\"></input><button onclick=\"1\"> 0</button></div>",
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server that answers a page's addresses with a page it read when it
/// started (std/http's `pages`), here an older one.
fn write_server_with_pages(dir: &Path, port: u16) {
    std::fs::write(
        dir.join("server/main.ayu"),
        format!(
            r#"import "std/http"
import "std/url"
import "api"

enum Page derives Route {{
  @route("/")
  Home
  @route("/todos/:id")
  Todo(id: Int)
}}

fn hi(nothing: ()) -> Result[String, http.Error] = Ok("hello")

// What a build wrote before: it loads `./ayu.js`, as each does.
fn old() -> String = "<html><head></head><body>old<script type=\"module\">import {{ start }} from \"./ayu.js\";</script></body></html>"

pub fn main() with Net, Spawn {{
  match http.routes().handle(api.hello(), hi).pages(Page.parse, old()).handler() {{
    Ok(app) => {{
      let _ = http.server().on("127.0.0.1", port: {port}).run(app)
    }}
    Err(_) => {{}}
  }}
}}
"#
        ),
    )
    .unwrap();
}

#[test]
fn a_page_address_is_the_page_built_now_and_any_other_is_the_servers_404() {
    let (entry, port) = two_free_ports();
    let dir = project("pages", port);
    write_server_with_pages(&dir, port);
    let to = format!("127.0.0.1:{port}");
    let entry_port = entry.to_string();
    let _dev = Dev::start(
        &dir,
        &[
            "server/main.ayu",
            "--page",
            "page/main.ayu",
            "--port",
            &entry_port,
            "--to",
            &to,
        ],
    );
    let page = until("a page's address", || {
        get(entry, "/todos/7").filter(|a| a.starts_with("HTTP/1.1 200"))
    });
    // The page this entry built, with what reloads it, its files read from
    // the root; not the one the server read when it started.
    assert!(!page.contains("old"), "{page}");
    assert!(page.contains("/__ayu/reload.js"), "{page}");
    assert!(page.contains("<base href=\"/\">"), "{page}");
    assert!(page.contains("./page.js"), "{page}");
    let length = page
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .and_then(|n| n.trim().parse::<usize>().ok())
        .expect("a length");
    assert_eq!(length, page.split_once("\r\n\r\n").unwrap().1.len());
    // An address that is no page is the server's 404, and the API is the API.
    let none = get(entry, "/todo/7").unwrap();
    assert!(none.starts_with("HTTP/1.1 404"), "{none}");
    assert!(get(entry, "/api/hello").unwrap().ends_with("\"hello\""));
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the server drew (`browser.pages`) stays in the page the entry built, at
/// the app's own address too.
#[test]
fn a_page_the_server_draws_keeps_what_it_drew() {
    let (entry, port) = two_free_ports();
    let dir = project("drawn", port);
    std::fs::create_dir_all(dir.join("site")).unwrap();
    std::fs::write(
        dir.join("site/site.ayu"),
        r#"import "api"
import "std/browser"
import "std/html"
import "std/http"
import "std/url"

pub enum Place derives Route {
  @route("/")
  Home
  @route("/todos/:id")
  Todo(id: Int)
}

pub struct Site derives With { said: String }

impl Site {
  fn opened(self, _: url.Url) -> Site with Dom {
    browser.fetch(api.hello(), (), Site.got)
    self
  }

  fn got(self, r: Result[String, http.Error]) -> Site = self.with(said: r.unwrap_or("failed"))

  fn view(self) -> html.Html[Site] = <main><title>Said ${said}</title><p>it says ${said}</p></main>
}

pub fn app() -> browser.App[Site] with Dom = browser.page_app(Site { said: "nothing" }, Site.view, Site.opened)
"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("page/main.ayu"),
        "import \"site\"\nimport \"std/browser\"\nimport \"std/html\"\n\nfn head() -> html.Head = <head><meta name=\"theme-color\" content=\"#0a7\" /></head>\n\npub fn main() -> browser.App[site.Site] with Dom = site.app()\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("server/main.ayu"),
        format!(
            r#"import "api"
import "site"
import "std/browser"
import "std/http"

fn hi(nothing: ()) -> Result[String, http.Error] = Ok("$1 and </script>")

fn old() -> String = "<html><head><title>old</title></head><body>old<div id=\"app\"></div><script type=\"module\">import {{ start }} from \"./ayu.js\";</script></body></html>"

pub fn main() with Net, Spawn, Clock {{
  match browser.pages(http.routes().handle(api.hello(), hi), site.Place.parse, old(), site.app).handler() {{
    Ok(app) => {{
      let _ = http.server().on("127.0.0.1", port: {port}).run(app)
    }}
    Err(_) => {{}}
  }}
}}
"#
        ),
    )
    .unwrap();
    let to = format!("127.0.0.1:{port}");
    let entry_port = entry.to_string();
    let _dev = Dev::start(
        &dir,
        &[
            "server/main.ayu",
            "--page",
            "page/main.ayu",
            "--port",
            &entry_port,
            "--to",
            &to,
        ],
    );
    for path in ["/todos/7", "/"] {
        // (Until the server listens, `/` is the page without it.)
        let page = until("a page the server draws", || {
            get(entry, path).filter(|a| a.contains("it says $1"))
        });
        assert!(
            page.contains("<div id=\"app\"><main><title>Said $1 and &lt;/script&gt;</title><p>it says $1 and &lt;/script&gt;</p></main></div>\n<script type=\"application/json\" id=\"ayu-answers\">[{\"url\":\"/api/hello\""),
            "{page}"
        );
        assert!(
            page.contains("<title data-page=\"main\">Said $1 and &lt;/script&gt;</title>"),
            "{page}"
        );
        // Around it is the page this entry built.
        assert!(!page.contains("old"), "{page}");
        assert!(page.contains("/__ayu/reload.js"), "{page}");
        assert!(page.contains("./page.js"), "{page}");
        assert!(page.contains("private, no-store"), "{page}");
        assert!(
            page.contains("<meta name=\"theme-color\" content=\"#0a7\">"),
            "{page}"
        );
        assert!(page.trim_end().ends_with("</html>"), "{page}");
        let (head, body) = page.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
    }
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An entry that passes requests on to its own port would ask itself until the
/// machine has no more threads (the forwarding loop of proxies).
#[test]
fn an_entry_does_not_pass_requests_on_to_itself() {
    let port = free_port().to_string();
    let dir = project("itself", 1);
    for host in ["127.0.0.1", "localhost", "0.0.0.0", "[::ffff:127.0.0.1]"] {
        let mut dev = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["dev", "--page", "page/main.ayu", "--port", &port])
            .args(["--to", &format!("{host}:{port}")])
            .current_dir(&dir)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while dev.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        // (One that goes on running is a failure, not a hang.)
        let _ = dev.kill();
        let out = dev.wait_with_output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.code() == Some(1) && err.contains("--to is where the page itself is served"),
            "{host}: {}: {err}",
            out.status
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A page with each kind of thing that goes around a module: a `style` of a
/// component in a package, the CSS beside a file, an imported style sheet, a
/// JavaScript file, its `<head>`, and what `[web]` names.
fn project_with_styles(name: &str, port: u16) -> std::path::PathBuf {
    let dir = project(name, port);
    let toml = std::fs::read_to_string(dir.join("ayu.toml")).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        format!("{toml}\n[web]\ntitle = \"Rods\"\nstyle = \"style.css\"\nfiles = \"public\"\n"),
    )
    .unwrap();
    for d in ["public", "card"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(
        dir.join("card/card.ayu"),
        "import \"std/html\"\n\npub struct Card { says: String }\n\nimpl Card {\n  pub fn style() -> html.Css = <style>p { color: red }</style>\n\n  pub fn view(self) -> html.Html[Card] = <p>${says}</p>\n}\n",
    )
    .unwrap();
    std::fs::write(dir.join("card/card.css"), "b { color: green }").unwrap();
    std::fs::write(dir.join("style.css"), "body { color: navy }").unwrap();
    std::fs::write(dir.join("public/a.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("public/icon.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("page/lib.css"), "i { color: pink }").unwrap();
    std::fs::write(dir.join("page/lib.js"), "export const two = 2;").unwrap();
    let page = dir.join("page/main.ayu");
    let text = std::fs::read_to_string(&page)
        .unwrap()
        .replacen(
            "import \"std/html\"",
            "import \"std/html\"\nimport \"std/js\"\nimport \"card\"\nimport \"./lib.js\"\nimport \"./lib.css\"",
            1,
        );
    std::fs::write(
        &page,
        format!("{text}\nfn two() -> js.Value with Dom = lib.two\n\nfn head() -> html.Head = <head><link rel=\"icon\" href=\"./icon.svg\" /></head>\n"),
    )
    .unwrap();
    dir
}

/// Each file under `dir`, by its path from there.
fn files_of(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut left = vec![dir.to_path_buf()];
    while let Some(at) = left.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                let text = std::fs::read(&path).unwrap();
                found.insert(path.strip_prefix(dir).unwrap().to_path_buf(), text);
            }
        }
    }
    found
}

/// A save of a style sheet or a picture builds only what is around the module:
/// the page is, file by file, the one a whole build gives.
#[test]
fn a_page_around_a_module_built_before_is_that_of_a_whole_build() {
    let dir = project_with_styles("around", 1);
    let build = |out: &str, built: Option<&str>| {
        let mut ayu = Command::new(env!("CARGO_BIN_EXE_ayu"));
        ayu.current_dir(&dir).env("AYU_NO_CACHE", "1").arg("build");
        if let Some(built) = built {
            ayu.arg(format!("--built={built}"));
        }
        let out = ayu
            .args(["page", "--target", "web", "--debug", "-o", out])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    build("first", None);
    let css = std::fs::read_to_string(dir.join("first/page.css")).unwrap();
    for color in ["red", "green", "navy", "pink"] {
        assert!(css.contains(color), "no {color}: {css}");
    }
    assert!(dir.join("first/page/lib.js").is_file());
    assert!(dir.join("first/a.svg").is_file());
    let html = std::fs::read_to_string(dir.join("first/index.html")).unwrap();
    assert!(
        html.contains("<link rel=\"icon\" href=\"./icon.svg\">"),
        "{html}"
    );
    std::fs::write(dir.join("card/card.css"), "b { color: lime }").unwrap();
    std::fs::write(dir.join("page/lib.css"), "i { color: plum }").unwrap();
    std::fs::write(dir.join("style.css"), "body { color: teal }").unwrap();
    std::fs::write(dir.join("page/main.css"), "u { color: gold }").unwrap();
    std::fs::remove_file(dir.join("public/a.svg")).unwrap();
    std::fs::write(dir.join("public/b.svg"), "<svg/>").unwrap();
    build("whole", None);
    build("around", Some("first"));
    let (whole, around) = (files_of(&dir.join("whole")), files_of(&dir.join("around")));
    assert_eq!(
        whole.keys().collect::<Vec<_>>(),
        around.keys().collect::<Vec<_>>()
    );
    for (path, text) in &whole {
        assert!(text == &around[path], "{} differs", path.display());
    }
    assert!(whole != files_of(&dir.join("first")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A style sheet saved while the program does not build is not shown with the
/// module of the program before it; both come once the program builds.
#[test]
fn a_style_sheet_saved_while_the_program_is_broken_waits_for_it() {
    let (entry, port) = two_free_ports();
    let dir = project_with_styles("waits", port);
    let entry_port = entry.to_string();
    let _dev = Dev::start(&dir, &["--page", "page", "--port", &entry_port]);
    let css = |color: &str| {
        let color = color.to_string();
        move || get(entry, "/page.css").filter(|a| a.contains(&color))
    };
    until("the page", css("navy"));
    let page = dir.join("page/main.ayu");
    let text = std::fs::read_to_string(&page).unwrap();
    std::fs::write(&page, "fn broken( {\n").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write(dir.join("style.css"), "body { color: teal }").unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let kept = get(entry, "/page.css").unwrap();
    assert!(kept.contains("navy"), "{kept}");
    std::fs::write(&page, text).unwrap();
    until("the style sheet", css("teal"));
    drop(_dev);
    let _ = std::fs::remove_dir_all(&dir);
}
