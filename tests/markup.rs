//! Markup in Ayu code (SPEC §10.4, a prototype): `<p>${x}</p>` read into
//! calls of `std/html`. The programs are strings here, not files under
//! `tests/`, because the selfhost lexer does not read markup yet.

use std::path::PathBuf;

/// Runs `src` as a program with `ayu run`: (success, stdout, stderr).
fn run(name: &str, src: &str) -> (bool, String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-markup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file: PathBuf = dir.join(format!("{name}.ayu"));
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["run", file.to_str().unwrap()])
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// What `src` prints; it must run.
fn printed(name: &str, src: &str) -> String {
    let (ok, out, err) = run(name, src);
    assert!(ok, "{name}: {out}{err}");
    out
}

/// The error `src` fails to compile with.
fn error(name: &str, src: &str) -> String {
    let (ok, out, err) = run(name, src);
    assert!(!ok, "{name} should not compile: {out}");
    err
}

#[test]
fn an_app_view_renders() {
    let src = r#"import "std/html"

struct Item {
  id: Int
  text: String
  done: Bool
}

enum Msg {
  Typed(String)
  Add
  Toggle(Int)
}

fn view(items: Array[Item], draft: String) -> html.Html[Msg] =
  <main class="todo">
    <h1>To do (${items.len()})</h1>
    <input value=${draft} oninput=${fn(s) { Typed(s) }} />
    <button type="button" onclick=${Add} disabled=${draft == ""}>Add</button>
    $if items.is_empty() {
      <p>Nothing to do.</p>
    } else {
      <ul>
        $for t in items key t.id {
          <li class=${if t.done { Some("done") } else { None }}>${t.text}</li>
        }
      </ul>
    }
  </main>

pub fn main() with Stdio {
  print(html.render(view([Item { id: 1, text: "milk <fresh>", done: true }, Item { id: 2, text: "eggs", done: false }], "")))
  print(html.render(view([], "x")))
}
"#;
    assert_eq!(
        printed("app", src),
        concat!(
            r#"<main class="todo"><h1>To do (2)</h1><input value><button type="button" disabled>Add</button>"#,
            r#"<ul><li class="done">milk &lt;fresh&gt;</li><li>eggs</li></ul></main>"#,
            "\n",
            r#"<main class="todo"><h1>To do (0)</h1><input value="x"><button type="button">Add</button>"#,
            r#"<p>Nothing to do.</p></main>"#,
            "\n",
        )
    );
}

#[test]
fn match_else_if_and_documents() {
    let src = r#"import "std/html"

fn link(prev: Option[String], n: Int) -> html.Html[()] =
  <nav>
    $match prev {
      Some(p) => <a href="${p}.html" rel="prev">← ${p}</a>
      None => {}
    }
    $if n < 0 {
      negative
    } else if n == 0 {
      <b>zero</b>
    } else {
      ${n}
    }
  </nav>

fn page() -> html.Html[()] =
  <html lang="en">
    <head><meta charset="utf-8" /><title>T</title></head>
    <body>${[<p>a</p>, <p>b</p>]}</body>
  </html>

pub fn main() with Stdio {
  print(html.render(link(Some("intro"), -1)))
  print(html.render(link(None, 0)))
  print(html.render(link(None, 3)))
  print(html.render(page()))
}
"#;
    assert_eq!(
        printed("match", src),
        concat!(
            "<nav><a href=\"intro.html\" rel=\"prev\">← intro</a>negative</nav>\n",
            "<nav><b>zero</b></nav>\n",
            "<nav>3</nav>\n",
            "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>T</title></head>",
            "<body><p>a</p><p>b</p></body></html>\n",
        )
    );
}

#[test]
fn text_is_text() {
    // Braces and `$` alone are text, references are decoded, whitespace with
    // a line break at the ends of a run is dropped, and `<pre>` keeps all.
    let src = r#"import "std/html"

fn page(price: Int) -> html.Html[()] =
  <section>
    <p>A closure: <code>fn(x) { x + 1 }</code>, $5 &amp; ${"$"}${price}, help@ayu.dev</p>
    <p>
      one line
    </p>
    <pre>  kept
  as is</pre>
  </section>

pub fn main() with Stdio {
  print(html.render(page(7)))
}
"#;
    assert_eq!(
        printed("text", src),
        "<section><p>A closure: <code>fn(x) { x + 1 }</code>, $5 &amp; $7, help@ayu.dev</p>\
         <p>one line</p><pre>  kept\n  as is</pre></section>\n"
    );
}

#[test]
fn less_than_is_still_less_than() {
    let src = r#"import "std/html"

fn small(a: Int, b: Int) -> Bool = a <b

pub fn main() with Stdio {
  let x = 1
  print("${x < 2}")
  print("${small(1, 2)}")
  let h: html.Html[()] = if x<2 { <i>yes</i> } else { <i>no</i> }
  print(html.render(h))
}
"#;
    assert_eq!(printed("lt", src), "true\ntrue\n<i>yes</i>\n");
}

#[test]
fn mistakes_are_errors() {
    let cases = [
        ("close", "<ul><li>a</ul>", "expected </li>, found </ul>"),
        ("void", "<p><input></p>", "write it <input ... />"),
        ("upper", "<Card></Card>", "a component is a function"),
        ("class", "<p className=\"x\">a</p>", "lowercase: class"),
        ("ref", "<p>&copy;</p>", "&copy; is not a reference"),
        ("lt", "<p>a < b</p>", "write &lt;"),
        ("event", "<p onclick=\"x\">a</p>", "onclick takes a message"),
        (
            "body",
            "<div>$if true { <p>a</div> }</div>",
            "expected </p>, found </div>",
        ),
    ];
    for (name, markup, want) in cases {
        let src = format!(
            "import \"std/html\"\n\nfn f() -> html.Html[()] = {markup}\n\npub fn main() {{}}\n"
        );
        let err = error(name, &src);
        assert!(err.contains(want), "{name}: {err}");
    }
    let err = error(
        "import",
        "fn f() -> Int {\n  let x = <p>a</p>\n  1\n}\n\npub fn main() {}\n",
    );
    assert!(err.contains("add `import \"std/html\"`"), "{err}");
}

#[test]
fn fmt_leaves_markup_alone() {
    let src = "import \"std/html\"\n\nfn f() -> html.Html[()] =   <p>a</p>\n";
    assert_eq!(ayu::fmt::format(src).unwrap(), src);
}
