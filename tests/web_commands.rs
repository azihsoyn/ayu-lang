// Commands of std/html (SPEC §10.4): what `update` returns besides the next
// state, carried out once the page is drawn. Here, timers.
mod common;
use common::*;

const APP: &str = r#"
import "std/html"

struct Model derives Eq, Show {
  toast: String
  ticks: Int
}

enum Msg derives Eq, Show {
  Save
  Hide
  Tick
}

fn update(m: Model, msg: Msg) -> (Model, Array[html.Cmd[Msg]]) = match msg {
  Save => (Model { toast: "saved", ticks: m.ticks }, [html.after(20, Hide)])
  Hide => (Model { toast: "", ticks: m.ticks }, [])
  Tick if m.ticks < 2 => (Model { toast: m.toast, ticks: m.ticks + 1 }, [html.after(5, Tick)])
  Tick => (Model { toast: m.toast, ticks: m.ticks + 1 }, [])
}

fn view(m: Model) -> html.Html[Msg] =
  html.div([], [html.button([html.on_click(Save)], [html.text("Save")]), html.span([], [html.text("${m.toast} ${m.ticks}")])])

pub fn main() -> html.App[Model, Msg] with Dom =
  html.program((Model { toast: "", ticks: 0 }, [html.after(5, Tick)]), update, view)

test "a save shows a toast, and hides it later" {
  let (m, cmds) = update(Model { toast: "", ticks: 0 }, Save)
  assert_eq(m.toast, "saved")
  assert_eq(cmds, [html.after(20, Hide)])
  assert(cmds != [html.after(30, Hide)])
  assert_eq("${cmds}", "[After(20, Hide)]")
}
"#;

#[test]
fn commands_are_values_and_only_std_html_makes_them() {
    let dir = std::env::temp_dir().join(format!("ayu-commands-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("timers.ayu");
    std::fs::write(&app, APP).unwrap();
    // A test of `update` compares the commands it returns.
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("1 passed"), "{out}{err}");
    // `ayu screens` takes an `html.program`, from what `init` starts with.
    let shots = dir.join("shots");
    let (ok, out, err) = ayu_cli(&[
        "screens",
        app.to_str().unwrap(),
        "-o",
        shots.to_str().unwrap(),
    ]);
    assert!(
        ok && out.starts_with("2 screens within 3 steps"),
        "{out}{err}"
    );
    // A command is made only by std/html's functions: `Cmd` is opaque.
    let forged = dir.join("forged.ayu");
    std::fs::write(
        &forged,
        "import \"std/html\"\nenum Msg { A }\npub fn f() -> html.Cmd[Msg] = html.After(1, A)\n",
    )
    .unwrap();
    let (ok, _, err) = ayu_cli(&["check", forged.to_str().unwrap()]);
    assert!(!ok && err.contains("opaque"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn timers_run_out_in_the_page() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
    let dir = std::env::temp_dir().join(format!("ayu-timers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = dir.join("timers.ayu");
    std::fs::write(&app, APP).unwrap();
    let out = dir.join("web");
    let (ok, _, err) = ayu_cli(&[
        "build",
        app.to_str().unwrap(),
        "--target",
        "web",
        "-o",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{err}");
    // `init` sets a timer that sets another, three times; a save shows a
    // toast that a timer hides.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const app = await start(readFileSync(new URL("./timers.wasm", import.meta.url)), null);
const lines = [app.html()];
await wait(100);
lines.push(app.html());
app.dispatch(0);
lines.push(app.html());
await wait(100);
lines.push(app.html());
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
            r#"<div><button onclick="0">Save</button><span> 0</span></div>"#,
            r#"<div><button onclick="0">Save</button><span> 3</span></div>"#,
            r#"<div><button onclick="0">Save</button><span>saved 3</span></div>"#,
            r#"<div><button onclick="0">Save</button><span> 3</span></div>"#,
        ],
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
