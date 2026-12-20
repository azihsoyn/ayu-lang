// Files in and out of a page (SPEC §10.4): a file input's `ayu:onfile` hands the
// app each file picked, and `browser.download` hands the browser a file the
// app made to save. The bytes go both ways as they are.
mod common;
use common::*;

const APP: &str = r#"
import "std/browser"
import "std/html"

struct Model derives Eq, Show {
  said: String
  last: Bytes
}

enum Msg derives Eq, Show {
  Picked(html.File)
  Save
}

fn update(m: Model, msg: Msg) -> (Model, Array[browser.Cmd[Msg]]) = match msg {
  Picked(f) => (Model { said: "${m.said}[${f.name}|${f.mime}|${f.bytes.len()}|${f.bytes.get(f.bytes.len() - 1).unwrap_or(-1)}]", last: f.bytes }, [])
  Save => (m, [browser.download("echo.bin", "application/octet-stream", m.last)])
}

fn view(m: Model) -> html.Html[Msg] =
  <div>
    <input type="file" multiple=${true} ayu:onfile=${Picked} />
    <button onclick=${Save}>Save</button>
    <span>${m.said}</span>
  </div>

pub fn main() -> browser.App[Model, Msg] with Dom = browser.program((Model { said: "", last: Bytes.new() }, []), update, view)

test "a download is a value: compared by what it saves, shown by its size" {
  let (_, cmds) = update(Model { said: "", last: Bytes.filled(3, 7) }, Save)
  assert_eq(cmds, [browser.download("echo.bin", "application/octet-stream", Bytes.filled(3, 7))])
  assert(cmds != [browser.download("echo.bin", "application/octet-stream", Bytes.filled(3, 8))])
  assert(cmds != [browser.download("other.bin", "application/octet-stream", Bytes.filled(3, 7))])
  assert_eq("${cmds}", "[Download(\"echo.bin\", \"application/octet-stream\", 3 bytes)]")
}

test "a file picked is a message like any other" {
  let (m, _) = update(Model { said: "", last: Bytes.new() }, Picked(html.File { name: "a.txt", mime: "text/plain", bytes: Bytes.filled(2, 65) }))
  assert_eq(m.said, "[a.txt|text/plain|2|65]")
}
"#;

#[test]
fn files_come_in_and_go_out_as_they_are() {
    let dir = std::env::temp_dir().join(format!("ayu-page-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"files\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n",
    )
    .unwrap();
    let app = dir.join("files.ayu");
    std::fs::write(&app, APP).unwrap();
    let (ok, out, err) = ayu_cli(&["test", app.to_str().unwrap()]);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("node is not installed: not running the web app");
        return;
    }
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
    // Files as a browser's `FileList` holds them; the input's handler is
    // 0 and the button's 1. Every byte value, and a name with a line break.
    std::fs::write(
        out.join("drive.mjs"),
        r#"
import { start } from "./ayu.js";
import { readFileSync } from "node:fs";
const saved = [];
const onDownload = (name, type, bytes) => {
  let sum = 0;
  for (const b of bytes) sum = (sum + b) % 65521;
  saved.push(`${name} ${type} ${bytes.length} ${sum}`);
};
const app = await start(readFileSync(new URL("./files.wasm", import.meta.url)), null, { onDownload });
const span = () => app.html().match(/<span>(.*)<\/span>/s)[1];
const file = (name, type, bytes) => ({ name, type, arrayBuffer: async () => bytes.buffer });
const big = new Uint8Array(70000).map((_, i) => (i * 7) % 256);
let sum = 0;
for (const b of big) sum = (sum + b) % 65521;
await app.pick(0, [file("a.bin", "application/octet-stream", big), file("two\nlines.csv", "", new Uint8Array([0, 255]))]);
console.log(span());
// The last file picked goes back out.
app.dispatch(1);
await app.pick(0, [file("a.bin", "", big)]);
app.dispatch(1);
console.log(saved.join("\n"));
console.log(`expected ${sum}`);
"#,
    )
    .unwrap();
    let node = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&node.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        5,
        "{stdout}{}",
        String::from_utf8_lossy(&node.stderr)
    );
    let expected = lines[4].strip_prefix("expected ").unwrap();
    assert_eq!(
        lines[..4],
        [
            "[a.bin|application/octet-stream|70000|9][two",
            "lines.csv||2|255]",
            "echo.bin application/octet-stream 2 255",
            &format!("echo.bin application/octet-stream 70000 {expected}"),
        ],
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
