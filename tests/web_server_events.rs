// Server-sent events (SPEC §10.6, "Events from the server"): an endpoint the
// server and the page share (`http.events`), which the server answers with
// events (`Events.serve`) and the page listens to while its state says so
// (`html.events`).
mod common;
use common::*;

// One file with both sides: the endpoint, the server's handler, and a page
// that shows the last change while it is not paused.
const APP: &str = r#"
import "std/html"
import "std/http"
import "std/json"

pub struct Change derives Eq, Show, Json {
  text: String
}

pub struct Room derives Eq, Show, Json {
  room: String
}

pub fn changes() -> http.Events[http.Path[Room], Change] = http.events("/rooms/:room/changes")

// The server: two changes, a ping, and the end.
fn next(i: Int) -> http.Pushed[Change, Int] = match i {
  0 => http.Push(Change { text: "one" }, 1)
  1 => http.Push(Change { text: "two\nlines" }, 2)
  2 => http.Ping(3)
  _ => http.Close
}

fn open(at: http.Path[Room]) -> Result[Int, http.Error] {
  let http.Path(r) = at
  if r.room == "closed" { Err(http.error(404, "no room closed")) } else { Ok(0) }
}

fn handler(req: http.Request, body: http.Incoming) -> http.Response with Net =
  changes().serve(req, body, open, next, within: Duration.s(5))

fn got(target: String) -> http.Response with Net = handler(http.request("GET", target), http.incoming_of(Bytes.new()))

test "the server sends each event as a line of JSON" with Net {
  let res = got("/rooms/a/changes")
  assert_eq(res.status, 200)
  assert_eq(res.header("Content-Type"), Some("text/event-stream"))
  assert_eq(res.body.decode_utf8(), Some("data: {\"text\":\"one\"}\n\ndata: {\"text\":\"two\\nlines\"}\n\n:\n\n"))
  assert_eq(changes().pattern(), "GET /rooms/:room/changes")
}

test "what does not open is answered as an endpoint's is" with Net {
  assert_eq(got("/rooms/closed/changes").status, 404)
  assert_eq(got("/rooms").status, 404)
  assert_eq(handler(http.request("POST", "/rooms/a/changes"), http.incoming_of(Bytes.new())).status, 405)
}

// The page.
struct Page derives Eq, Show {
  last: String
  paused: Bool
}

enum Msg derives Eq, Show {
  Changed(Change)
  Pause
}

fn update(p: Page, msg: Msg) -> (Page, Array[html.Cmd[Msg]]) = match msg {
  Changed(c) => (Page { last: c.text, paused: p.paused }, [])
  Pause => (Page { last: p.last, paused: true }, [])
}

fn view(p: Page) -> html.Html[Msg] = html.p([html.on_click(Pause)], [html.text("last: ${p.last}")])

fn subs(p: Page) -> Array[html.Sub[Msg]] = if p.paused { [] } else { [html.events(changes(), http.Path(Room { room: "a b" }), Changed)] }

pub fn main() -> html.App[Page, Msg] with Dom = html.program((Page { last: "", paused: false }, []), update, view).subs(subs)

test "what a page listens to from the server is a value" {
  assert_eq("${subs(Page { last: "", paused: false })}", "[FromServer(\"/rooms/a%20b/changes\")]")
  assert_eq(subs(Page { last: "", paused: true }), [])
  assert_eq(changes().url(http.Path(Room { room: "a b" })), "/rooms/a%20b/changes")
}
"#;

#[test]
fn a_page_hears_the_servers_events_while_its_state_listens() {
    let dir = std::env::temp_dir().join(format!("ayu-server-events-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("room.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("3 passed"), "{out}{err}");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        // (Driven without a DOM: the page as `view` draws it, SPEC §10.4.)
        "--vdom",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // An `EventSource` that keeps what it was opened with, and is told by
    // the test what the server sends.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const sources = [];
class FakeSource {
  constructor(url) {
    this.url = url;
    this.closed = false;
    sources.push(this);
  }
  close() {
    this.closed = true;
  }
}
const send = (data) => sources.at(-1).onmessage({ data });
const app = await start(readFileSync(new URL("./room.wasm", import.meta.url)), null, { EventSource: FakeSource });
const lines = [sources.map((s) => s.url).join(" ")];
send('{"text":"one"}');
lines.push(app.html());
send("not JSON"); // dropped
send('{"text":"two"}');
lines.push(app.html());
app.dispatch(0); // Pause: it stops listening.
lines.push(String(sources[0].closed));
console.log(lines.join("\n"));
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        [
            "/rooms/a%20b/changes",
            "<p onclick=\"0\">last: one</p>",
            "<p onclick=\"0\">last: two</p>",
            "true",
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
