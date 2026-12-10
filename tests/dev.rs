//! `ayu dev` (SPEC §10.6): the server run again on each save that checks,
//! the one that ran kept when a save does not check, and with a page, a dev
//! entry that serves it, passes the rest on to the server, and tells the page
//! to reload. On ports of this machine alone.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// A port nothing listens on now.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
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
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(x) = f() {
            return x;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "waited too long for {what}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// `ayu dev` with `args`, in `dir`.
struct Dev(Child);

impl Dev {
    fn start(dir: &Path, args: &[&str]) -> Dev {
        Dev(Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg("dev")
            .args(args)
            .current_dir(dir)
            .env("AYU_NO_CACHE", "1")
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
        r#"import "std/html"
import "std/http"
import "api"

enum Msg derives Eq, Show {
  Got(Result[String, http.Error])
}

fn update(s: String, msg: Msg) -> (String, Array[html.Cmd[Msg]]) = match msg {
  Got(Ok(t)) => (t, [])
  Got(Err(e)) => (e.message, [])
}

fn view(s: String) -> html.Html[Msg] = html.p([], [html.text("said: ${s}")])

pub fn main() -> html.App[String, Msg] with Dom = html.program(("", [html.call(api.hello(), (), Got)]), update, view)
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
        std::fs::write(dir.join("server/main.ayu"), "fn broken( {\n").unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let kept = said(port).expect("the server that ran");
        assert!(kept.ends_with("\"hello v2\""), "{kept}");
    }
    // Interrupted, it stopped the server.
    until("the server to stop", || {
        get(port, "/api/hello").is_none().then_some(())
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_page_is_served_with_its_api_and_reloads_after_a_save() {
    let (entry, port) = (free_port(), free_port());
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
        index.contains("new EventSource(\"/__ayu/reload\")"),
        "{index}"
    );
    assert!(get(entry, "/ayu.js").unwrap().contains("200 OK"));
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
