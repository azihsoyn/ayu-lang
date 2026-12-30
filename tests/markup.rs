//! Markup in Ayu code (SPEC §10.4): `<p>${x}</p>` read into calls of `std/html`. The programs are strings here, not files under
//! `tests/`, because the selfhost lexer does not read markup yet.

use std::path::PathBuf;

/// Runs `src` as a program with `ayu run`: (success, stdout, stderr).
fn run(name: &str, src: &str) -> (bool, String, String) {
    // A project per program: tests run at once, and each writes its ayu.toml.
    let dir = std::env::temp_dir()
        .join(format!("ayu-markup-{}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("ayu.toml"),
        "[package]\nname = \"markup\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n",
    )
    .unwrap();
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

/// What `ayu screens` finds of the app `src`, `steps | page` a line.
fn screens(name: &str, src: &str, flags: &[&str]) -> String {
    let dir = std::env::temp_dir()
        .join(format!("ayu-markup-{}", std::process::id()))
        .join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.ayu"));
    std::fs::write(&file, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("screens")
        .arg(&file)
        .args(flags)
        .arg("-o")
        .arg(dir.join("shots"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{name}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let text = std::fs::read_to_string(dir.join("shots/screens.txt")).unwrap();
    text.trim_end()
        .split("\n\n")
        .map(|screen| {
            let (head, page) = screen.split_once('\n').unwrap();
            format!("{} | {page}\n", head.split_once(": ").unwrap().1)
        })
        .collect()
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

/// Whitespace right inside a body's braces is no part of it, so a body on one
/// line is what it is over three. Between words it stays, and in `<pre>` all
/// of it does.
#[test]
fn a_body_on_one_line_is_as_over_three() {
    let src = r#"import "std/html"

fn page(xs: Array[Int], new: Bool) -> html.Html[()] =
  <main>
    <ul>$for x in xs key x { <li>${x}</li> }</ul>
    <ul>
      $for x in xs key x {
        <li>${x}</li>
      }
    </ul>
    <p>a$if new { <b>b</b> } else { <i>c</i> }d</p>
    <p>a $if new { b  <b>c</b> d } e</p>
    <p>$match xs.get(0) {
      Some(x) => { ${x} }
      None => { none }
    }</p>
    <p>a$if new { ${" "}b${" "} }c$if new { &nbsp;d }</p>
    <p>$if new { }$if !new { x } else { }</p>
    <pre>$if new { a }</pre>
  </main>

pub fn main() with Stdio {
  print(html.render(page([1, 2], true)))
  print(html.render(page([], false)))
}
"#;
    assert_eq!(
        printed("one_line_bodies", src),
        "<main><ul><li>1</li><li>2</li></ul><ul><li>1</li><li>2</li></ul>\
         <p>a<b>b</b>d</p><p>a b  <b>c</b> d e</p><p>1</p><p>a b c\u{a0}d</p><p></p>\
         <pre> a </pre></main>\n\
         <main><ul></ul><ul></ul>\
         <p>a<i>c</i>d</p><p>a  e</p><p>none</p><p>ac</p><p>x</p>\
         <pre></pre></main>\n"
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
  let h = if x<2 { <i>yes</i> } else { <i>no</i> }
  print(html.render(h))
}
"#;
    assert_eq!(printed("lt", src), "true\ntrue\n<i>yes</i>\n");
}

#[test]
fn markup_without_events_needs_no_type() {
    // Nothing decides the message type of these: it is (). Where an
    // Html[M] is expected, or an event says, it is that.
    let src = r#"import "std/html"

enum Msg { Go }

fn title(s: String) -> html.Html[Msg] = <h1>${s}</h1>

pub fn main() with Stdio {
  let p = <p>hello</p>
  print(html.render(p))
  let parts = [<b>a</b>, <i>b</i>]
  print(html.render(<div>${parts}</div>))
  print(html.render(<div>${title("x")}<button onclick=${Go}>go</button></div>))
}
"#;
    assert_eq!(
        printed("static", src),
        "<p>hello</p>\n<div><b>a</b><i>b</i></div>\n<div><h1>x</h1><button>go</button></div>\n"
    );
}

#[test]
fn mistakes_are_errors() {
    let cases = [
        ("close", "<ul><li>a</ul>", "expected </li>, found </ul>"),
        ("void", "<p><input></p>", "write it <input ... />"),
        (
            "upper",
            "<Card></Card>",
            "<Card>: there is no part of this name",
        ),
        ("class", "<p className=\"x\">a</p>", "lowercase: class"),
        (
            "svg_tag",
            "<svg><lineargradient/></svg>",
            "SVG writes it <linearGradient>",
        ),
        (
            "svg_attr",
            "<svg viewbox=\"0 0 1 1\"/>",
            "SVG writes it viewBox",
        ),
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
fn fmt_lays_out_around_markup() {
    // The code around markup is laid out, and so is markup: its lines as
    // written, each indented by how deep it is (a closer one level less),
    // except where spaces are content: in `<pre>`, and in text after its
    // first line.
    let src = "import \"std/html\"

enum Msg { Typed(String) }

fn f(xs:Array[String]) -> html.Html[()] =
      <ul>
    $for x in xs key x {
          <li>
       ${x}
            </li>
  }
      </ul>

fn g() -> html.Html[()] {
let a=[<p>a</p>,<p>b</p>]
<pre>  one
    two</pre>
}

fn h(on: Bool) -> html.Html[Msg] =
  <div>
        <input
      value=${\"a\"}
              oninput=${fn(s: String) -> Msg { Typed(s) }}
  />
  $if on {
<p>
    one line
        and another
</p>
  } else {
        <pre>
  kept
</pre>
      }
  </div>
";
    let want = "import \"std/html\"

enum Msg { Typed(String) }

fn f(xs: Array[String]) -> html.Html[()] =
  <ul>
    $for x in xs key x {
      <li>
        ${x}
      </li>
    }
  </ul>

fn g() -> html.Html[()] {
  let a = [<p>a</p>, <p>b</p>]
  <pre>  one
    two</pre>
}

fn h(on: Bool) -> html.Html[Msg] =
  <div>
    <input
      value=${\"a\"}
      oninput=${fn(s: String) -> Msg { Typed(s) }}
    />
    $if on {
      <p>
        one line
        and another
      </p>
    } else {
      <pre>
  kept
</pre>
    }
  </div>
";
    assert_eq!(ayu::fmt::format(src).unwrap(), want);
    assert_eq!(ayu::fmt::format(want).unwrap(), want);
}

#[test]
fn type_errors_point_at_the_markup() {
    // An error in a `${...}` is at the value, in the markup's words, not
    // those of the calls of std/html the markup is read into. (The line is
    // `fn f(s: S) -> html.Html[()] = ` and the markup: it starts at column 31.)
    let cases = [
        (
            "content",
            "<p>${s}</p>",
            "4:36: markup cannot show a value of type S: `${...}` in content is a String, an Int, an Html or an Array of Html",
        ),
        (
            "attribute",
            "<p class=${1.5}>x</p>",
            "4:42: an attribute cannot be a value of type Float",
        ),
        (
            "field",
            "<p>${s.b}</p>",
            "4:37: struct 'S' has no field 'b'",
        ),
        (
            "if",
            "<div>$if 3 { <i>a</i> }</div>",
            "4:40: type mismatch: expected Bool, found Int",
        ),
        (
            "for",
            "<div>$for x in 5 { <i>a</i> }</div>",
            "4:46: type mismatch: expected Array[_], found Int",
        ),
        (
            "event",
            "<div><button onclick=${s.a}>x</button></div>",
            "4:55: a message of type Int in markup whose messages are (): this markup is an Html[()]",
        ),
        (
            "input",
            "<input oninput=${fn(t: String) -> Int { 1 }} />",
            "4:48: a message of type Int in markup whose messages are ()",
        ),
        // An event that says nothing more, given a function: at the function,
        // and not at the content beside it.
        (
            "change",
            "<select onchange=${fn(t: String) { }}>${[<option>a</option>]}</select>",
            "4:50: onchange takes a value, not a function (fn(String)): for what is chosen or typed, give the function to `oninput`, and for a checkbox, to `ayu:oncheck`",
        ),
        (
            "blur",
            "<input onblur=${g} />",
            "4:47: onblur takes a value, not a function (fn(String)): it says only that it happened, so write what the function gives in its place",
        ),
    ];
    for (name, markup, want) in cases {
        let src = format!(
            "import \"std/html\"\n\nstruct S {{ a: Int }}\nfn f(s: S) -> html.Html[()] = {markup}\nfn g(t: String) {{ }}\n\npub fn main() {{}}\n"
        );
        let err = error(name, &src);
        assert!(err.contains(want), "{name}: {err}");
    }
}

/// Personal data is for the person at the page to read and to correct: text,
/// an input's `value` and what is typed need no `expose()`.
#[test]
fn personal_data_is_shown_and_typed_without_expose() {
    let src = r#"import "std/html"

struct S { email: PII[String], note: String }
enum Msg { Email(PII[String]), Note(String) }

fn view(s: S) -> html.Html[Msg] = <main>
  <p>To ${s.email}</p>
  <input value=${s.email} oninput=${Email} />
  <input name="note" value=${s.note} oninput=${fn(t) { Note(t.trim()) }} />
</main>

pub fn main() with Stdio {
  print(html.render(view(S { email: PII.new("<a@b>"), note: "x" })))
  let _ = html.on_typed(Email)
}
"#;
    assert_eq!(
        printed("pii_shown", src),
        "<main><p data-pii>To &lt;a@b&gt;</p><input value=\"&lt;a@b&gt;\" data-pii><input name=\"note\" value=\"x\"></main>\n"
    );
}

/// The compiler marks each element that shows a `PII` or takes one typed, for
/// what records the page: that element, not the ones around it.
#[test]
fn an_element_that_shows_personal_data_is_marked() {
    let src = r#"import "std/html"

struct Customer { id: Int, email: PII[String] }
struct S { name: PII[String], note: String, all: Array[Customer], other: Option[PII[String]] }
enum Msg { Email(PII[String]) }

trait Card {
  fn name(self) -> PII[String]
  fn card(self) -> html.Html[Msg] = <b>${self.name()}</b>
}

impl Card for S {
  fn name(self) -> PII[String] = self.name
}

fn cell[T: html.Nodes[Msg]](x: T) -> html.Html[Msg] = <td>${x}</td>

fn view(s: S) -> html.Html[Msg] = <main>
  <p>${s.note}</p>
  <input value=${s.note} oninput=${Email} />
  <ul>$for c in s.all { <li>${c.id}<b>${c.email}</b></li> }</ul>
  <ol>$for c in s.all {${c.email}}</ol>
  <div>$match s.other {
    Some(x) => {${x}}
    None => {}
  }</div>
  <i data-pii>${s.name}</i>
  <i>${s.name.expose()}</i>
  ${cell(s.name)}
  ${s.card()}
</main>

pub fn main() with Stdio {
  let c = Customer { id: 1, email: PII.new("c") }
  print(html.render(view(S { name: PII.new("n"), note: "x", all: [c], other: None })))
}
"#;
    let page = printed("pii_marked", src);
    let page: String = page.split_whitespace().collect::<Vec<_>>().join(" ");
    for want in [
        "<main><p>x</p>",
        "<input value=\"x\" data-pii>",
        "<li>1<b data-pii>c</b></li>",
        "<ol data-pii>c</ol>",
        // Nothing is shown now, and may be after the next message.
        "<div data-pii></div>",
        "<i data-pii>n</i><i>n</i>",
        "<td data-pii>n</td><b data-pii>n</b></main>",
    ] {
        assert!(page.contains(want), "{want} in {page}");
    }
}

/// Where the browser sends what markup holds on its own: an attribute (the
/// address of an image, a link, a style), and what a `<form>` writes into
/// the URL of its GET (a field with a `name`, the text of an `<option>`).
#[test]
fn markup_puts_personal_data_where_no_request_takes_it() {
    let attribute = "an attribute does not take personal data";
    let form = "the text of a <textarea> or an <option> does not take";
    for (name, markup, want) in [
        ("pii_src", r#"<img alt="" src=${s.email} />"#, attribute),
        ("pii_href", "<a href=${s.email}>x</a>", attribute),
        ("pii_style", "<p style=${s.email}>x</p>", attribute),
        ("pii_title", "<p title=${s.email}>x</p>", attribute),
        ("pii_action", "<form action=${s.email}></form>", attribute),
        (
            "pii_name",
            r#"<input name="e" value=${s.email} />"#,
            attribute,
        ),
        (
            "pii_name_after",
            r#"<input value=${s.email} name="e" />"#,
            attribute,
        ),
        (
            "pii_name_hole",
            r#"<input value=${s.email} name=${"e"} />"#,
            attribute,
        ),
        ("pii_textarea", "<textarea>${s.email}</textarea>", form),
        (
            "pii_option",
            "<select>$if true { <option>${s.email}</option> }</select>",
            form,
        ),
    ] {
        let src = format!(
            "import \"std/html\"\n\nstruct S {{ email: PII[String] }}\nfn f(s: S) -> html.Html[()] = {markup}\n\npub fn main() {{}}\n"
        );
        let err = error(name, &src);
        assert!(err.contains(want) && err.contains(":4:"), "{name}: {err}");
    }
    // A Secret is shown nowhere.
    for (name, markup) in [
        ("secret_text", "<p>${s.key}</p>"),
        ("secret_value", "<input value=${s.key} />"),
    ] {
        error(
            name,
            &format!(
                "import \"std/html\"\n\nstruct S {{ key: Secret[String] }}\nfn f(s: S) -> html.Html[()] = {markup}\n\npub fn main() {{}}\n"
            ),
        );
    }
}

#[test]
fn markup_needs_nothing_turned_on() {
    // Markup is stable (SPEC §13.9): a file without an ayu.toml, and a
    // program given as text, write it.
    let dir = std::env::temp_dir().join(format!("ayu-markup-on-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("on.ayu");
    std::fs::write(
        &file,
        "import \"std/html\"\n\nfn f() -> html.Html[()] =\n  <p>a</p>\n\npub fn main() {}\n",
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(["check", file.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ayu::check("import \"std/html\"\nfn f() -> html.Html[()] = <p>a</p>\n").is_ok());
}

#[test]
fn a_for_key_marks_its_elements() {
    // Each element of a keyed `$for` body carries the key (`ayu.js` matches
    // children by it); render leaves it out.
    let src = r#"import "std/html"

struct T { id: Int, text: String }

fn keys(h: html.Html[()]) -> Array[String] = match h {
  html.Text(_) => []
  html.Element(_, attrs, children) => {
    var out: Array[String] = []
    for a in attrs {
      match a {
        html.Key(k) => {
          out = out.push(k)
        }
        _ => {}
      }
    }
    for c in children {
      for k in keys(c) {
        out = out.push(k)
      }
    }
    out
  }
}

pub fn main() with Stdio {
  let ts = [T { id: 7, text: "a" }, T { id: 9, text: "b" }]
  let h = <ul>
    $for t in ts key t.id {
      <li>${t.text}</li>
      <li>more</li>
    }
    $for s in ["x"] key s {
      <li>${s}</li>
    }
  </ul>
  print(keys(h).join(" "))
  print(html.render(h))
}
"#;
    assert_eq!(
        printed("keys", src),
        "7 7#1 9 9#1 x\n<ul><li>a</li><li>more</li><li>b</li><li>more</li><li>x</li></ul>\n"
    );
    let err = error(
        "badkey",
        "import \"std/html\"\n\nfn f(xs: Array[Float]) -> html.Html[()] =\n  <ul>$for x in xs key x { <li>a</li> }</ul>\n\npub fn main() {}\n",
    );
    assert!(
        err.contains(
            "4:24: a key cannot be a value of type Float: `$for ... key k` takes a String or an Int"
        ),
        "{err}"
    );
}

#[test]
fn screens_lists_the_pages_an_app_reaches() {
    // From the start, every handler on each page is used (an input with each
    // sample text), and each page found once, with the shortest way to it.
    let src = r#"import "std/browser"
import "std/html"

struct Model derives With { n: Int, name: String }

impl Model {
  fn more(self) -> Model = if self.n < 2 { self.with(n: self.n + 1) } else { self }
}

fn view(m: Model) -> html.Html[Model] =
  <div>
    <input aria-label="Name" oninput=${fn(s: String) { m.with(name: s) }} />
    <p>${m.name} ${m.n}</p>
    <button onclick=${m.more()}>more</button>
    $if m.n > 0 {
      <button onclick=${m.with(n: 0)}>reset</button>
    }
  </div>

pub fn main() -> browser.App[Model] with Dom = browser.page_app(Model { n: 0, name: "" }, view, fn(m, _) { m })
"#;
    let out = screens("screens", src, &["--text", "Ann", "--depth", "5"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            r#"the start | <div><input aria-label="Name"><p> 0</p><button>more</button></div>"#,
            r#"type "Ann" into input "Name" | <div><input aria-label="Name"><p>Ann 0</p><button>more</button></div>"#,
            r#"click button "more" | <div><input aria-label="Name"><p> 1</p><button>more</button><button>reset</button></div>"#,
            r#"type "Ann" into input "Name", click button "more" | <div><input aria-label="Name"><p>Ann 1</p><button>more</button><button>reset</button></div>"#,
            r#"click button "more", click button "more" | <div><input aria-label="Name"><p> 2</p><button>more</button><button>reset</button></div>"#,
            r#"type "Ann" into input "Name", click button "more", click button "more" | <div><input aria-label="Name"><p>Ann 2</p><button>more</button><button>reset</button></div>"#,
        ],
        "{out}"
    );
}

#[test]
fn a_checkbox_and_a_key_have_markups_own_words() {
    // `ayu:oncheck=${f}` is `html.on_check(f)`, and `onkeydown=${html.key(k, m)}`
    // is `html.on_key(k, m)`: `ayu screens` checks the box and presses the key.
    let src = r#"import "std/browser"
import "std/html"

struct Model derives With { done: Bool, draft: String, added: Int }

impl Model {
  fn add(self) -> Model = Model { done: self.done, draft: "", added: self.added + 1 }
}

fn view(m: Model) -> html.Html[Model] =
  <div>
    <input type="checkbox" aria-label="Done" checked=${m.done} ayu:oncheck=${fn(on: Bool) { m.with(done: on) }} />
    <input aria-label="Draft" value=${m.draft} oninput=${fn(s: String) { m.with(draft: s) }} onkeydown=${html.key("Enter", m.add())} />
    <p>${if m.done { "done" } else { "open" }} ${m.added}</p>
  </div>

pub fn main() -> browser.App[Model] with Dom =
  browser.page_app(Model { done: false, draft: "", added: 0 }, view, fn(m, _) { m })
"#;
    let out = screens("check_key", src, &["--depth", "1"]);
    assert!(out.contains("check input \"Done\" | "), "{out}");
    assert!(out.contains("<p>done 0</p>"), "{out}");
    assert!(out.contains("press Enter in input \"Draft\" | "), "{out}");
    assert!(out.contains("<p>open 1</p>"), "{out}");
    // A message where `onkeydown` takes a key and a message is an error at it.
    let err = error(
        "keydown_message",
        "import \"std/html\"\n\nenum M { A }\nfn f() -> html.Html[M] = <input onkeydown=${A} />\n\npub fn main() {}\n",
    );
    assert!(
        err.contains("onkeydown takes a key and its message"),
        "{err}"
    );
}

#[test]
fn what_a_person_cannot_do_is_an_error() {
    // A pressing event on what a keyboard cannot reach, and an image that does
    // not say what it shows, are errors where they are written. (The markup
    // starts at column 37: `fn f(alt: String) -> html.Html[M] = `.)
    let cases = [
        (
            "li",
            "<ul><li onclick=${A}>a</li></ul>",
            "4:45: onclick on <li> needs a mouse: a keyboard does not reach a <li>, and a screen reader does not say it can be pressed; put the event on a <button> (or an <a href>, an <input>) inside it",
        ),
        (
            "div",
            "<div onkeydown=${html.key(\"Enter\", A)}>a</div>",
            "4:42: onkeydown on <div> needs a mouse: a keyboard does not reach a <div>, and a screen reader does not say it can be pressed; put the event on a <button> (or an <a href>, an <input>) inside it; to hear a key wherever the focus is on the page, place `${browser.page_key(\"Escape\", op)}` in it",
        ),
        (
            "img",
            "<p><img src=\"cat.png\" /></p>",
            "4:40: <img> needs alt: what the image shows, in words, or alt=\"\" if it only decorates",
        ),
    ];
    let program = |markup: &str| {
        format!(
            "import \"std/html\"\n\nenum M {{ A }}\nfn f(alt: String) -> html.Html[M] = {markup}\n\npub fn main() {{}}\n"
        )
    };
    for (name, markup, want) in cases {
        let err = error(&format!("a11y_{name}"), &program(markup));
        assert!(err.contains(want), "{name}: {err}");
    }
    // What a person can do compiles.
    let ok = "<div><button onclick=${A}>a</button><a href=\"/x\" onclick=${A}>b</a><img src=\"x.png\" alt=\"\" /><img src=\"y.png\" alt=${alt} /><form onsubmit=${A}></form></div>";
    let src = program(ok).replace(
        "pub fn main() {}",
        "pub fn main() with Stdio {\n  print(html.render(f(\"a cat\")))\n}",
    );
    assert!(printed("a11y_ok", &src).contains(r#"<img src="y.png" alt="a cat">"#));
}

/// Cross-site scripting through a link, which escaping does not stop: an
/// address that runs (`javascript:`), also written as a browser still reads
/// it, is left out wherever it is worked out; one the program wrote stays.
#[test]
fn an_address_that_runs_is_left_out() {
    let out = printed(
        "addresses",
        r##"import "std/html"

fn show(h: html.Html[()]) with Stdio { print(html.render(h)) }

pub fn main() with Stdio {
  let bad = [
    "javascript:alert(1)", "JaVaScRiPt:alert(1)", " javascript:alert(1)", "java\nscript:alert(1)",
    "java\tscript:alert(1)", "\u{1}javascript:alert(1)", "javascript\n:alert(1)", "vbscript:x",
    "data:text/html,<script>alert(1)</script>", "view-source:javascript:x", ":x",
  ]
  for x in bad {
    show(<a href=${x}>x</a>)
    show(<a href="${x}">x</a>)
    show(<form action=${x}><button formaction=${Some(x)}>x</button></form>)
    show(<iframe title="t" src=${x}></iframe>)
    show(<object data=${x}></object>)
    show(html.el("a", [html.attr("HREF", x)], []))
    show(html.link(x, []))
  }
  print("--")
  for x in ["", "/a:b", "?q=a:b", "#a:b", "a/b:c", "a b", "https://x.example/?u=javascript:1", "HTTP://x.example", "mailto:a", "tel:1"] {
    show(<a href=${x} title="javascript:x">x</a>)
  }
  show(<img alt="" src=${"data:image/png;base64,AA"} />)
  show(<img alt="" src=${"blob:https://x.example/1"} />)
  show(<a href=${"data:image/svg+xml,x"}>x</a>)
  show(<a href="slack://open" title=${"a:b"}>x</a>)
}
"##,
    );
    let (bad, good) = out.split_once("--\n").unwrap();
    let each = [
        "<a>x</a>",
        "<a>x</a>",
        "<form><button>x</button></form>",
        r#"<iframe title="t"></iframe>"#,
        "<object></object>",
        r#"<a data-ayu-refused="HREF:"></a>"#,
        r#"<a data-ayu-refused="href:" data-ayu-go></a>"#,
    ];
    let lines: Vec<&str> = bad.lines().collect();
    assert_eq!(lines.len(), 11 * each.len(), "{bad}");
    for (i, line) in lines.iter().enumerate() {
        assert_eq!(*line, each[i % each.len()], "line {i} of {bad}");
    }
    assert_eq!(
        good,
        r##"<a href title="javascript:x">x</a>
<a href="/a:b" title="javascript:x">x</a>
<a href="?q=a:b" title="javascript:x">x</a>
<a href="#a:b" title="javascript:x">x</a>
<a href="a/b:c" title="javascript:x">x</a>
<a href="a b" title="javascript:x">x</a>
<a href="https://x.example/?u=javascript:1" title="javascript:x">x</a>
<a href="HTTP://x.example" title="javascript:x">x</a>
<a href="mailto:a" title="javascript:x">x</a>
<a href="tel:1" title="javascript:x">x</a>
<img alt src="data:image/png;base64,AA">
<img alt src="blob:https://x.example/1">
<a>x</a>
<a href="slack://open" title="a:b">x</a>
"##
    );
}

/// Cross-site scripting through an attribute that is itself a program:
/// `onclick` as text, and a page in `srcdoc` that is not kept apart.
#[test]
fn an_attribute_that_holds_a_program_is_refused() {
    let out = printed(
        "programs",
        r##"import "std/html"

fn show(h: html.Html[()]) with Stdio { print(html.render(h)) }

pub fn main() with Stdio {
  let x = "alert(1)"
  for name in ["onclick", "ONLOAD", "onanything", "srcdoc", "one", "title"] {
    show(html.el("p", [html.attr(name, x)], []))
  }
  show(<iframe title="t" sandbox="" srcdoc=${x}></iframe>)
  show(<iframe title="t" srcdoc="<b>${x}</b>" sandbox="allow-scripts"></iframe>)
  show(<iframe title="t" srcdoc="written"></iframe>)
}
"##,
    );
    assert_eq!(
        out,
        r##"<p data-ayu-refused="onclick:"></p>
<p data-ayu-refused="ONLOAD:"></p>
<p data-ayu-refused="onanything:"></p>
<p data-ayu-refused="srcdoc:"></p>
<p data-ayu-refused="one:"></p>
<p title="alert(1)"></p>
<iframe title="t" sandbox srcdoc="alert(1)"></iframe>
<iframe title="t" srcdoc="&lt;b&gt;alert(1)&lt;/b&gt;" sandbox="allow-scripts"></iframe>
<iframe title="t" srcdoc="written"></iframe>
"##
    );
    for (name, frame) in [
        ("srcdoc_bare", "<iframe srcdoc=${x}></iframe>"),
        ("srcdoc_text", "<iframe srcdoc=\"<p>${x}</p>\"></iframe>"),
        (
            "srcdoc_same",
            "<iframe srcdoc=${x} sandbox=\"allow-scripts Allow-Same-Origin\"></iframe>",
        ),
        ("srcdoc_hole", "<iframe srcdoc=${x} sandbox=${x}></iframe>"),
    ] {
        let err = error(
            name,
            &format!(
                "import \"std/html\"\n\nfn f(x: String) -> html.Html[()] = {frame}\n\npub fn main() {{}}\n"
            ),
        );
        assert!(
            err.contains("srcdoc is a page") && err.contains(":3:"),
            "{name}: {err}"
        );
    }
}

/// A browser reads what is in a `<style>` as it is, up to `</style`: escaped, the
/// `>` of a selector was `&gt;`; and as it is, a value could end the element and
/// go on as HTML (the known hole of raw text in templates).
#[test]
fn css_in_a_style_is_written_as_it_is_and_never_ends_it() {
    let src = r#"
import "std/html"

fn style(css: String) -> html.Html[()] = html.element("style", [Some(html.Prop("media", "a>b"))], [[html.text(css)]])

fn styled(css: String) -> html.Html[()] = <div>${style(css)}<p>${css}</p></div>

// (In markup the CSS is text, `$` and all.)
fn written() -> html.Html[()] = <main><style>main > p { d: "&${e}" }</style></main>

fn within(tag: String, css: String) -> html.Html[()] =
  html.element(tag, [], [[<g>${style(css)}</g>]])

pub fn main() with Stdio {
  print(html.render(styled("a > b, [c=\"&\"] { d: e } @media (width < 9px) {}")))
  print(html.render(styled("</style><script>")))
  print(html.render(styled("</STYLE ><</style")))
  print(html.render(written()))
  let split: html.Html[()] = html.element("style", [], [[html.text("<"), html.text("/style><i>")]])
  print(html.render(split))
  for tag in ["svg", "SVG", "math", "select", "main"] {
    print(html.render(within(tag, "a > b</style><i>")))
  }
}
"#;
    assert_eq!(
        printed("style", src),
        r#"<div><style media="a&gt;b">a > b, [c="&"] { d: e } @media (width < 9px) {}</style><p>a &gt; b, [c=&quot;&amp;&quot;] { d: e } @media (width &lt; 9px) {}</p></div>
<div><style media="a&gt;b"><\/style><script></style><p>&lt;/style&gt;&lt;script&gt;</p></div>
<div><style media="a&gt;b"><\/STYLE ><<\/style</style><p>&lt;/STYLE &gt;&lt;&lt;/style</p></div>
<main><style>main > p { d: "&${e}" }</style></main>
<style><\/style><i></style>
<svg><g><style media="a&gt;b">a &gt; b&lt;/style&gt;&lt;i&gt;</style></g></svg>
<SVG><g><style media="a&gt;b">a &gt; b&lt;/style&gt;&lt;i&gt;</style></g></SVG>
<math><g><style media="a&gt;b">a &gt; b&lt;/style&gt;&lt;i&gt;</style></g></math>
<select><g><style media="a&gt;b">a &gt; b&lt;/style&gt;&lt;i&gt;</style></g></select>
<main><g><style media="a&gt;b">a > b<\/style><i></style></g></main>
"#
    );
}
