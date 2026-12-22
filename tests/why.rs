//! `ayu why`: a recorded run, replayed on the program built with the
//! `ayu:why` hooks, explains where a value came from (SPEC §12.8).

use std::path::{Path, PathBuf};
use std::process::Command;

const SHOP: &str = r#"struct Config { name: String, key: Secret[String] }

fn tax(amount: Int, rate: Int) -> Int = amount * rate / 100

fn total(price: Int) -> Int {
  let t = tax(price, 10)
  var sum = price + t
  if sum > 100 {
    sum = sum - 5
  }
  sum
}

fn load() -> Config with Fs {
  let text = match read_file("key.txt") {
    Ok(t) => t.trim(),
    Err(_) => "none",
  }
  Config { name: "shop", key: Secret.new(text) }
}

pub fn main() with Env, Fs, Stdio {
  let text = match env_var("PRICE") {
    Some(v) => v,
    None => "50",
  }
  let price = text.to_int().unwrap_or(0)
  let result = total(price)
  var acc = 0
  var i = 0
  while i < 3 {
    acc = acc + result
    i = i + 1
  }
  let config = load()
  let key = config.key
  print(result)
  print(acc)
}
"#;

/// A directory of its own for a test, removed when it ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-why-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The program reads a key into a `Secret`, which its recording
        // seals: recorded and explained with a key, it is given back.
        let key = dir.join("record.key");
        std::fs::write(&key, format!("{}\n", "5a".repeat(32))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        Dir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Runs `ayu` here: whether it succeeded, stdout and stderr.
    fn ayu(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env("AYU_RECORD_KEY_FILE", self.0.join("record.key"))
            .env_remove("PRICE");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// `ayu why` here, which must succeed: what it printed.
    fn why(&self, args: &[&str]) -> String {
        let mut all = vec!["why"];
        all.extend(args);
        let (ok, out, err) = self.ayu(&all, &[]);
        assert!(ok, "ayu {all:?} failed: {err}");
        out
    }

    /// `ayu why` here, which must fail: its error.
    fn why_fails(&self, args: &[&str]) -> String {
        let mut all = vec!["why"];
        all.extend(args);
        let (ok, out, err) = self.ayu(&all, &[]);
        assert!(!ok, "ayu {all:?} should fail, but printed {out}");
        err
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The line of `src` that contains `text`, from 1.
fn line_of(src: &str, text: &str) -> usize {
    src.lines()
        .position(|l| l.contains(text))
        .unwrap_or_else(|| panic!("no line has {text:?}"))
        + 1
}

/// The shop program, recorded with `PRICE` set (or not).
fn recorded(name: &str, price: Option<&str>) -> Dir {
    let dir = Dir::new(name);
    std::fs::write(dir.path().join("shop.ayu"), SHOP).unwrap();
    std::fs::write(dir.path().join("key.txt"), "hunter2\n").unwrap();
    let env: Vec<(&str, &str)> = price.iter().map(|p| ("PRICE", *p)).collect();
    let (ok, out, err) = dir.ayu(&["run", "shop.ayu", "--record=shop.ayurec"], &env);
    assert!(ok, "{err}");
    let expected = match price {
        Some(_) => "127\n381\n",
        None => "55\n165\n",
    };
    assert_eq!(out, expected);
    dir
}

/// The labels of the tree's lines, without the tree's drawing and the place.
fn tree_labels(text: &str) -> Vec<String> {
    text.lines()
        .skip(2)
        .map(|l| {
            let l = l.trim_start_matches(['│', '├', '└', '─', ' ']);
            // The label ends where the place (`shop.ayu:7`) starts.
            match l.find("  shop.ayu:") {
                Some(i) => l[..i].trim_end().to_string(),
                None => l.trim_end().to_string(),
            }
        })
        .collect()
}

#[test]
fn why_follows_a_value_back_through_calls_branches_and_capabilities() {
    let dir = recorded("tree", Some("120"));
    let at = format!("shop.ayu:{}", line_of(SHOP, "let result"));
    let out = dir.why(&["shop.ayurec", &at, "result", "--depth", "10"]);
    assert!(
        out.starts_with(&format!(
            "why `result` is 127 at {at} (binding 1 of 1 in the recorded run)\n\n"
        )),
        "{out}"
    );
    let labels = tree_labels(&out);
    let has = |l: &str| labels.iter().any(|x| x == l);
    for l in [
        "result = 127",
        "price = 120",
        ".unwrap_or(…)  (standard library)",
        "text = \"120\"",
        "v = \"120\"",
        "env_var(…)  (capability call: Env)",
        "total returned 127",
        "sum = 127",
        "sum = 132",
        "price = 120  (parameter of total)",
        "t = 12",
        "tax returned 12",
        "rate = 10  (parameter of tax)  (from constants)",
        "because the if condition was true",
    ] {
        assert!(has(l), "no line {l:?} in\n{out}");
    }
    // The tree's shape: the call's result under the binding, the branch
    // under the assignment it chose, and a value shown once.
    let lines: Vec<&str> = out.lines().collect();
    let find = |l: &str| lines.iter().position(|x| x.contains(l)).unwrap();
    assert!(lines[find("total returned 127")].starts_with("└─ total returned"));
    assert!(
        lines[find("because the if condition")].starts_with("      └─ because"),
        "{out}"
    );
    assert!(
        out.contains("price = 120  (parameter of total)  (shown above)"),
        "{out}"
    );
    // Each line says where, with its source.
    assert!(
        lines[find("sum = 132")].ends_with(&format!(
            "shop.ayu:{}   var sum = price + t",
            line_of(SHOP, "var sum")
        )),
        "{out}"
    );

    // --depth cuts the tree.
    let short = dir.why(&["shop.ayurec", &at, "result", "--depth", "1"]);
    assert_eq!(
        tree_labels(&short),
        ["result = 127", "price = 120  …", "total returned 127  …"],
        "{short}"
    );
}

#[test]
fn why_picks_the_binding_of_a_loop_with_nth_and_follows_output() {
    let dir = recorded("loop", Some("120"));
    let at = format!("shop.ayu:{}", line_of(SHOP, "acc = acc + result"));
    let last = dir.why(&["shop.ayurec", &at, "acc"]);
    assert!(last.contains("why `acc` is 381"), "{last}");
    assert!(
        last.contains("(binding 3 of 3 in the recorded run)"),
        "{last}"
    );
    let second = dir.why(&["shop.ayurec", &at, "acc", "--nth", "2", "--depth", "2"]);
    assert!(second.contains("why `acc` is 254"), "{second}");
    let labels = tree_labels(&second);
    assert_eq!(labels[0], "acc = 254");
    // The value before, and the condition of the loop that ran again.
    assert!(labels.iter().any(|l| l == "acc = 127"), "{second}");
    assert!(
        labels
            .iter()
            .any(|l| l == "because the loop condition was true"),
        "{second}"
    );
    let err = dir.why_fails(&["shop.ayurec", &at, "acc", "--nth", "4"]);
    assert!(
        err.contains(&format!(
            "`acc` on line {} was bound 3 time(s) in this run; --nth takes 1 to 3",
            line_of(SHOP, "acc = acc + result")
        )),
        "{err}"
    );

    // The second line printed is `acc`.
    let output = dir.why(&["shop.ayurec", "shop.ayu", "--output", "2", "--depth", "1"]);
    assert!(
        output.starts_with("why output #2 is 381 (of 2 lines printed)"),
        "{output}"
    );
    assert_eq!(
        tree_labels(&output)[..2],
        ["output #2: 381", "acc = 381  …"]
    );
    let err = dir.why_fails(&["shop.ayurec", "shop.ayu", "--output", "3"]);
    assert!(err.contains("printed 2 line(s)"), "{err}");
}

#[test]
fn why_shows_secrets_as_stars_and_follows_files() {
    let dir = recorded("secret", Some("120"));
    let at = format!("shop.ayu:{}", line_of(SHOP, "let key"));
    let out = dir.why(&["shop.ayurec", &at, "key", "--depth", "10"]);
    let labels = tree_labels(&out);
    // Every value of the secret's type, alone or in a struct, is `***`.
    for l in labels.iter().filter(|l| l.contains("***")) {
        assert!(!l.contains("hunter2"), "{out}");
    }
    assert_eq!(labels[0], "key = ***");
    assert!(
        labels
            .iter()
            .any(|l| l == "config = Config { name: \"shop\", key: *** }"),
        "{out}"
    );
    assert!(
        labels
            .iter()
            .any(|l| l == "read_file(…)  (capability call: Fs)"),
        "{out}"
    );
    // The text read is no secret until it is wrapped in one.
    assert!(labels.iter().any(|l| l == "text = \"hunter2\""), "{out}");
    let json = dir.why(&["shop.ayurec", &at, "key", "--json"]);
    assert!(json.contains(r#""name":"key","value":"***""#), "{json}");
    assert!(
        json.starts_with(r#"{"variable":"key","file":"shop.ayu","#),
        "{json}"
    );
}

#[test]
fn why_answers_in_json() {
    let dir = recorded("json", Some("120"));
    let at = format!("shop.ayu:{}", line_of(SHOP, "var sum"));
    let out = dir.why(&["shop.ayurec", &at, "sum", "--json", "--depth", "10"]);
    let v = ayu::json::parse(&out).unwrap();
    let get = |v: &ayu::json::Value, k: &str| v.get(k).unwrap().render();
    assert_eq!(get(&v, "variable"), r#""sum""#);
    assert_eq!(get(&v, "value"), r#""132""#);
    assert_eq!(get(&v, "bindings"), "1");
    let tree = v.get("tree").unwrap();
    assert_eq!(get(tree, "kind"), r#""binding""#);
    assert_eq!(get(tree, "function"), r#""total""#);
    assert_eq!(get(tree, "source"), r#""var sum = price + t""#);
    let Some(ayu::json::Value::Arr(children)) = tree.get("children") else {
        panic!("{out}")
    };
    let kinds: Vec<String> = children.iter().map(|c| get(c, "kind")).collect();
    assert_eq!(kinds, [r#""parameter""#, r#""binding""#], "{out}");
    assert!(
        out.contains(r#""kind":"capability","function":"main""#),
        "{out}"
    );
    assert!(
        out.contains(r#""callee":"env_var","capabilities":"Env""#),
        "{out}"
    );
}

#[test]
fn why_says_what_it_cannot_answer() {
    let dir = recorded("errors", None);
    // Without `PRICE`, `None` chose the value.
    let at = format!("shop.ayu:{}", line_of(SHOP, "let text = match env_var"));
    let out = dir.why(&["shop.ayurec", &at, "text"]);
    assert_eq!(
        tree_labels(&out)[..2],
        ["text = \"50\"", "because of the match on None"],
        "{out}"
    );
    let some = line_of(SHOP, "Some(v) => v");
    let err = dir.why_fails(&["shop.ayurec", &format!("shop.ayu:{some}"), "v"]);
    assert!(
        err.contains(&format!(
            "`v` on line {some} was never bound in this run: the line did not run"
        )),
        "{err}"
    );
    let line = line_of(SHOP, "var sum");
    let err = dir.why_fails(&["shop.ayurec", &format!("shop.ayu:{line}"), "total"]);
    assert!(
        err.contains(&format!(
            "`total` is not bound on line {line}; bound there: sum"
        )),
        "{err}"
    );
    let err = dir.why_fails(&["shop.ayurec", "shop.ayu:1000", "sum"]);
    assert!(
        err.contains("nothing is bound on line 1000; `sum` is bound on line(s) 7, 9"),
        "{err}"
    );
    let err = dir.why_fails(&["shop.ayurec", "shop.ayu", "sum"]);
    assert!(err.contains("is not <file>:<line>"), "{err}");
    // A program changed since it was recorded is not replayed.
    std::fs::write(dir.path().join("shop.ayu"), SHOP.replace("10)", "20)")).unwrap();
    let err = dir.why_fails(&["shop.ayurec", &at, "text"]);
    assert!(
        err.contains("is not the program recorded in shop.ayurec"),
        "{err}"
    );
}

#[test]
fn why_follows_a_value_across_spawn_and_a_channel() {
    let dir = Dir::new("chan");
    let src = r#"fn produce(ch: Chan[Int], base: Int) with Spawn {
  let v = base * 2
  let _ = ch.send(v + 1)
}

pub fn main() with Stdio, Spawn, Env {
  let ch: Chan[Int] = chan(1)
  let start = args().len() + 5
  school {
    spawn produce(ch, start)
  }
  let got = match ch.recv() {
    Ok(n) => n,
    Err(_) => 0,
  }
  print(got)
}
"#;
    std::fs::write(dir.path().join("c.ayu"), src).unwrap();
    let (ok, out, err) = dir.ayu(&["run", "c.ayu", "--record=c.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "11\n");
    let out = dir.why(&["c.ayurec", "c.ayu:12", "got", "--depth", "8"]);
    let lines: Vec<String> = out
        .lines()
        .skip(2)
        .map(|l| {
            let l = l.trim_start_matches(['│', '├', '└', '─', ' ']);
            l[..l.find("  c.ayu:").unwrap_or(l.len())]
                .trim_end()
                .to_string()
        })
        .collect();
    for l in [
        "n = 11",
        "received from a channel",
        "sent on a channel  [thread 0.1]",
        "v = 10  [thread 0.1]",
        "base = 5  (parameter of produce)  [thread 0.1]",
        "start = 5",
        // (An array's `len()` is the compiler's, not a call.)
        "args(…)  (capability call: Env)",
    ] {
        assert!(lines.iter().any(|x| x == l), "no line {l:?} in\n{out}");
    }
}

#[test]
fn why_is_a_tool_of_ayu_mcp() {
    use std::io::{BufRead, Write};
    let dir = recorded("mcp", Some("120"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("mcp")
        .current_dir(dir.path())
        .env("AYU_NO_CACHE", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let at = format!("shop.ayu:{}", line_of(SHOP, "let result"));
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"why","arguments":{{"recording":"shop.ayurec","at":"{at}","variable":"result","depth":"2"}}}}}}"#
    )
    .unwrap();
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    drop(stdin);
    let _ = child.wait();
    let reply = ayu::json::parse(&line).unwrap();
    let result = reply.get("result").expect(&line);
    assert_eq!(result.get("isError"), Some(&ayu::json::Value::Bool(false)));
    let Some(ayu::json::Value::Arr(content)) = result.get("content") else {
        panic!("{line}")
    };
    let text = content[0].get("text").and_then(|t| t.as_str()).unwrap();
    assert!(
        text.starts_with(r#"{"variable":"result","file":"shop.ayu","#),
        "{text}"
    );
    assert!(
        text.contains(r#""kind":"return","function":"total""#),
        "{text}"
    );
}

/// A variable a struct pattern binds came from the value it took apart.
#[test]
fn why_follows_a_value_out_of_a_struct_pattern() {
    let src = "struct Order { price: Int, count: Int }\n\nfn order() -> Order = Order { price: 20, count: 3 }\n\npub fn main() with Stdio {\n  let Order { price, count } = order()\n  let total = price * count\n  print(total)\n}\n";
    let dir = Dir::new("struct-pattern");
    std::fs::write(dir.path().join("shop.ayu"), src).unwrap();
    let (ok, out, err) = dir.ayu(&["run", "shop.ayu", "--record=shop.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "60\n");
    let at = format!("shop.ayu:{}", line_of(src, "let total"));
    let out = dir.why(&["shop.ayurec", &at, "total", "--depth", "10"]);
    let labels = tree_labels(&out);
    for l in ["total = 60", "price = 20", "count = 3"] {
        assert!(labels.iter().any(|x| x == l), "{l} in {out}");
    }
}

/// A field beside its value's tag (`src/layout.rs`) is read there, and one
/// whose type is held in one word anywhere but here is not beside it.
#[test]
fn why_shows_the_fields_of_lists_tuples_and_variants() {
    let src = r#"enum Word { Whole(Int), Part(Float), Text(String) }
enum Shape { Dot, Named(Int, String, Float) }

pub fn main() with Stdio {
  let texts = ["a", "b"].to_list()
  let pair = (7, "seven", 'c')
  let held = (Text("t"), 2.5, true)
  let shape = Named(3, "n", 1.5)
  let (n, s, _) = pair
  print("${texts.len()} ${s} ${n} ${held.1}")
  match shape { Named(k, t, x) => print("${k} ${t} ${x}"), Dot => print("dot") }
  match held.0 { Text(t) => print(t), Whole(i) => print("${i}"), Part(x) => print("${x}") }
}
"#;
    let dir = Dir::new("fields");
    std::fs::write(dir.path().join("f.ayu"), src).unwrap();
    let (ok, out, err) = dir.ayu(&["run", "f.ayu", "--record=f.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "2 seven 7 2.5\n3 n 1.5\nt\n");
    for (name, shown) in [
        ("texts", r#"["a", "b"]"#),
        ("pair", r#"(7, "seven", 'c')"#),
        ("held", r#"(Text("t"), 2.5, true)"#),
        ("shape", r#"Named(3, "n", 1.5)"#),
    ] {
        let at = format!("f.ayu:{}", line_of(src, &format!("let {name} =")));
        let told = dir.why(&["f.ayurec", &at, name, "--depth", "1"]);
        assert!(told.contains(&format!("why `{name}` is {shown}")), "{told}");
    }
}
