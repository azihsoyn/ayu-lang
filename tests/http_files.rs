//! A directory's files as a server sends them (`http.files` and
//! `Routes.files`, SPEC §13.6), and the compressed ones `ayu build --target
//! web` writes beside a page's (§10.4). Each test is a failure that file
//! servers and builds are known for.

use std::path::{Path, PathBuf};

fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-http-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(dir: &Path, name: &str, body: impl AsRef<[u8]>) {
    let to = dir.join(name);
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::write(to, body).unwrap();
}

const TESTS: &str = r#"import "std/gzip"
import "std/http"

fn built(dir: String) -> http.Files with Fs = match http.files(dir) {
  Ok(f) => f
  Err(e) => {
    assert_eq(e, "")
    built(dir)
  }
}

fn ask(req: http.Request) -> http.Response with Fs {
  let routes: http.Routes = http.routes().files(built("site"))
  match routes.handler() {
    Ok(f) => f(req)
    Err(e) => http.text(500, e)
  }
}

fn get(path: String, coding: String) -> http.Response with Fs =
  ask(http.request("GET", path).with_header("Accept-Encoding", coding))

fn head(r: http.Response, name: String) -> String = r.header(name).unwrap_or("-")

test "the best form that the request takes" with Fs {
  let br = get("/page.js", "gzip, deflate, br")
  assert_eq((br.text(), head(br, "Content-Encoding")), (Some("as brotli"), "br"))
  let gz = get("/page.js", "gzip")
  assert_eq(head(gz, "Content-Encoding"), "gzip")
  match gzip.decompress(gz.body, limit: 10000) {
    Ok(b) => assert(b.decode_utf8().unwrap_or("").starts_with("let x = 1"))
    Err(_) => assert(false)
  }
  for coding in ["", "identity", "br;q=0, gzip;q=0", "zstd"] {
    let plain = get("/page.js", coding)
    assert_eq(head(plain, "Content-Encoding"), "-")
    assert(plain.text().unwrap_or("").starts_with("let x = 1"))
  }
  assert_eq(head(get("/page.js", "br;q=0, gzip"), "Content-Encoding"), "gzip")
}

// A cache between that holds one form gave it to who asked for another.
test "a cache keeps the forms apart" with Fs {
  let forms = ["br", "gzip", ""].map(fn(c: String) -> http.Response with Fs { get("/page.js", c) })
  assert(forms.all(fn(r: http.Response) -> Bool { head(r, "Vary") == "Accept-Encoding" }))
  let tags = forms.map(fn(r: http.Response) -> String { head(r, "ETag") })
  assert(tags[0] != tags[1] && tags[1] != tags[2] && tags[0] != tags[2])
  assert_eq(head(get("/plain.txt", "br"), "Vary"), "-")
}

// Every form is of the type of the file, never of its compressed one: a
// browser compiles a module as it comes only from `application/wasm`.
test "the type is the file's" with Fs {
  assert_eq(head(get("/page.js", "br"), "Content-Type"), "text/javascript")
  assert_eq(head(get("/page.wasm", "br"), "Content-Type"), "application/wasm")
  assert_eq(head(get("/img/fish.SVG", ""), "Content-Type"), "image/svg+xml")
  assert_eq(head(get("/LICENSE", ""), "Content-Type"), "application/octet-stream")
}

test "what the browser has is not sent again" with Fs {
  let first = get("/page.js", "br")
  let tag = head(first, "ETag")
  assert_eq(head(first, "Cache-Control"), "no-cache")
  let again = fn(t: String, coding: String) -> http.Response with Fs {
    ask(http.request("GET", "/page.js").with_header("Accept-Encoding", coding).with_header("If-None-Match", t))
  }
  for t in [tag, "W/" + tag, "\"other\", " + tag, "*"] {
    let r = again(t, "br")
    assert_eq((r.status, r.body.len(), head(r, "ETag"), head(r, "Vary"), head(r, "Content-Encoding")), (304, 0, tag, "Accept-Encoding", "-"))
  }
  // Another form, or another file.
  assert_eq(again(tag, "gzip").status, 200)
  assert_eq(again("\"other\"", "br").status, 200)
}

// Path traversal, and the files nobody meant to publish.
test "only the directory's own files are there" with Fs {
  for path in ["/../secret.txt", "/%2e%2e/secret.txt", "/..%2fsecret.txt", "/img/../../secret.txt", "//secret.txt", "/.env", "/%2eenv", "/.git/config", "/img", "/img/", "/", "/page.js.br", "/page.js.gz", "/page.js/", "/PAGE.js"] {
    assert_eq((path, get(path, "br").status), (path, 404))
  }
  assert_eq(get("/.well-known/security.txt", "").status, 200)
}

// A file changed after it was compressed went out as it was before.
test "a compressed file of something else is not used" with Fs {
  for coding in ["br", "gzip"] {
    assert_eq(get("/old.css", coding).text(), Some("p { color: blue }"))
  }
  // One alone says nothing of what it is of.
  assert_eq(get("/alone.css", "br").text(), Some("p { color: red }"))
}

// An archive that is no file's compressed form is a file.
test "an archive is a file" with Fs {
  let r = get("/data.tar.gz", "gzip")
  assert_eq((r.status, r.text(), head(r, "Content-Encoding"), head(r, "Content-Type")), (200, Some("an archive"), "-", "application/octet-stream"))
}

test "names as addresses write them" with Fs {
  for path in ["/img/a%20b.txt", "/img/%E9%AE%8E.txt", "/img/a+b@c.txt", "/img/a%2Bb%40c.txt", "/img/100%25.txt"] {
    assert_eq((path, get(path, "").status), (path, 200))
  }
}

test "a file and a route at one path are an error when the server starts" with Fs {
  let routes: http.Routes = http.routes().get("/page.js", fn(_) { http.text(200, "mine") }).files(built("site"))
  match routes.handler() {
    Ok(_) => assert(false)
    Err(e) => assert(e.contains("/page.js"))
  }
}

test "under a path, inside its middlewares" with Fs {
  let marked = fn(req: http.Request, next: fn(http.Request) -> http.Response) -> http.Response { next(req).with_header("X-Seen", "1") }
  let routes: http.Routes = http.routes().under("/static", http.routes().use(marked).files(built("site")))
  match routes.handler() {
    Ok(f) => {
      let r = f(http.request("GET", "/static/img/fish.SVG"))
      assert_eq((r.status, head(r, "X-Seen")), (200, "1"))
      assert_eq(f(http.request("GET", "/img/fish.SVG")).status, 404)
      assert_eq(f(http.request("POST", "/static/page.js")).status, 405)
    }
    Err(e) => assert_eq(e, "")
  }
}

test "text, and what is not there" with Fs {
  let all = built("site")
  assert_eq(all.text("old.css"), Ok("p { color: blue }"))
  assert(all.text("no.html").is_err())
  assert(all.text("page.wasm").is_err())
  assert(http.files("nowhere").is_err())
  assert(http.files("bad").is_err())
}
"#;

fn gzip(body: &[u8]) -> Vec<u8> {
    ayu_compress::gzip(body).unwrap()
}

#[test]
fn a_directory_s_files_are_served() {
    let dir = fresh("served");
    let site = dir.join("site");
    let js = format!("let x = 1;\n{}", "// the same again\n".repeat(100));
    put(&site, "page.js", &js);
    put(&site, "page.js.br", "as brotli");
    put(&site, "page.js.gz", gzip(js.as_bytes()));
    put(&site, "page.wasm", b"\0asm\xff\xff");
    put(&site, "plain.txt", "plain");
    put(&site, "LICENSE", "free");
    put(&site, "old.css", "p { color: blue }");
    put(&site, "old.css.br", "as brotli, before");
    put(&site, "old.css.gz", gzip(b"p { color: red }"));
    put(&site, "alone.css", "p { color: red }");
    put(&site, "alone.css.br", "as brotli, of what?");
    put(&site, "data.tar.gz", "an archive");
    put(&site, "img/fish.SVG", "<svg/>");
    for name in ["a b.txt", "鮎.txt", "a+b@c.txt", "100%.txt"] {
        put(&site, &format!("img/{name}"), name);
    }
    put(&site, ".env", "KEY=1");
    put(&site, ".git/config", "x");
    put(&site, ".well-known/security.txt", "Contact: x");
    put(&dir, "secret.txt", "secret");
    put(&dir, "bad/:id", "x");
    put(&dir, "main.ayu", TESTS);
    let out = ayu_in(&dir, &["test", "main.ayu"]);
    assert!(out.0 && out.1.contains("11 passed"), "{}{}", out.1, out.2);
    let _ = std::fs::remove_dir_all(&dir);
}

fn ayu_in(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .current_dir(dir)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `ayu build --target web` writes each file compressed beside it, and no build
/// leaves another's: one served with the module of today is the module of
/// yesterday.
#[test]
fn a_page_s_files_are_compressed() {
    let dir = fresh("built");
    let page = |n: &str| {
        format!(
            "import \"std/browser\"\nimport \"std/html\"\n\nstruct N derives With {{ n: Int }}\n\nimpl N {{\n  fn view(self) -> html.Html[N] = <button onclick=${{with(n: n + {n})}}>${{n}}</button>\n}}\n\npub fn main() -> browser.App[N] with Dom = browser.page_app(N {{ n: 0 }}, N.view, fn(n, _) {{ n }})\n"
        )
    };
    let text = "the same line again\n".repeat(200);
    put(&dir, "ayu.toml", "[web]\nfiles = \"public\"\n");
    put(&dir, "main.ayu", page("1"));
    put(&dir, "public/long.txt", &text);
    put(&dir, "public/short.txt", "short");
    put(&dir, "public/photo.jpg", &text);
    put(&dir, "public/own.js", &text);
    put(&dir, "public/own.js.br", "the project's own");
    let web = dir.join("web");
    let build = |flags: &[&str]| {
        let args = [
            &["build", "main.ayu", "--target", "web", "-o", "web"],
            flags,
        ]
        .concat();
        let out = ayu_in(&dir, &args);
        assert!(out.0, "{}", out.2);
    };
    let there = |name: &str| web.join(name).exists();
    let whole = |name: &str| {
        let file = std::fs::read(web.join(name)).unwrap();
        let (br, gz) = (
            std::fs::read(web.join(format!("{name}.br"))).unwrap(),
            std::fs::read(web.join(format!("{name}.gz"))).unwrap(),
        );
        assert!(br.len() < gz.len() && gz.len() < file.len(), "{name}");
        assert_eq!(br, ayu_compress::brotli(&file).unwrap(), "{name}");
        assert_eq!(gz, gzip(&file), "{name}");
    };

    build(&[]);
    for name in ["main.wasm", "ayu.js", "page.js", "long.txt"] {
        whole(name);
    }
    for name in ["short.txt.br", "short.txt.gz", "photo.jpg.gz", "own.js.gz"] {
        assert!(!there(name), "{name}");
    }
    let own = std::fs::read_to_string(web.join("own.js.br")).unwrap();
    assert_eq!(own, "the project's own");

    // Another program: its module and what it is compressed to.
    put(&dir, "main.ayu", page("2222"));
    build(&[]);
    whole("main.wasm");

    // `ayu dev` builds so, at every change: nothing is compressed, or left.
    build(&["--debug"]);
    for name in ["main.wasm.br", "main.wasm.gz", "ayu.js.br", "long.txt.gz"] {
        assert!(!there(name), "{name}");
    }
    assert!(there("own.js.br"));
    let _ = std::fs::remove_dir_all(&dir);
}
