//! How `http.routes()` finds a request's route (SPEC §13.6): over random
//! tables and paths, the route and what its names stand for are those that
//! cutting the path at each `/` and comparing part by part gives.

use std::process::Command;

const PROGRAM: &str = r#"import "std/http"

// Parts of every length about the eight bytes the router reads at once, some
// with the same start. `abcdefghb` and `bbcdefghC` have one key there.
fn words() -> Array[String] = ["", "a", "ab", "bC", "abc", "abcd", "abce", "abcdefgh", "abcdefgi", "abcdefghb", "bbcdefghC", "abcdefghijk", "abcdefghijl", "abcdefghijklmnop", "abcdefghijklmnopq", "日本", "%41"]

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

fn pick(state: Int, n: Int) -> Int where n > 0 = state / 65536 % n

// The route for `path`: of those that match, the one with a part written
// out where the others have a name, at the first place they differ.
fn expected(table: Array[String], path: String) -> String {
  let parts = path.split("/")
  var best = ""
  var best_rank = "~"
  for pattern in table {
    let wants = pattern.split("/")
    if wants.len() == parts.len() {
      var rank = ""
      var said = pattern
      var i = 1
      while i < parts.len() {
        let want = wants.at(i)
        let part = parts.at(i)
        if want.starts_with(":") && part != "" {
          rank = rank + "1"
          said = said + "|" + want.substring(1, want.len()) + "=" + part.replace("%41", "A")
        } else if want == part {
          rank = rank + "0"
        } else {
          rank = rank + "x"
        }
        i = i + 1
      }
      if !rank.contains("x") && rank < best_rank {
        best = said
        best_rank = rank
      }
    }
  }
  best
}

fn told(req: http.Request) -> http.Response = http.text(200, req.route.pattern.substring(4, req.route.pattern.len()) + req.route.params.map(fn(p: (String, String)) -> String { "|${p.0}=${p.1}" }).join(""))

test "the route is the one that going part by part finds" {
  var state = 7
  var found = 0
  var missed = 0
  for _ in 0..150 {
    var table: Array[String] = []
    for _ in 0..14 {
      var path = ""
      state = draw(state)
      for i in 0..pick(state, 4) + 1 {
        state = draw(state)
        let k = pick(state, words().len() + 6)
        path = path + "/" + (if k < words().len() { words().at(k) } else { ":p${i}" })
      }
      if !table.contains(path) { table = table.push(path) }
    }
    var app: http.Routes = http.routes()
    for path in table {
      app = app.on("GET", path, told)
    }
    match app.handler() {
      Err(why) => assert_eq(why, "")
      Ok(handle) => for _ in 0..60 {
        var path = ""
        state = draw(state)
        for _ in 0..pick(state, 4) + 1 {
          state = draw(state)
          path = path + "/" + words().at(pick(state, words().len()))
        }
        let res = handle(http.request("GET", path))
        let want = expected(table, path)
        if want == "" {
          assert_eq((path, res.status), (path, 404))
          missed = missed + 1
        } else {
          assert_eq((path, res.status, res.text()), (path, 200, Some(want)))
          found = found + 1
        }
      }
    }
  }
  assert(found > 1000 && missed > 1000)
}

test "a path that is no path has no route" {
  let app: http.Routes = http.routes().on("GET", "/", told).on("GET", "/:p", told)
  match app.handler() {
    Err(why) => assert_eq(why, "")
    Ok(handle) => {
      assert_eq(handle(http.request("OPTIONS", "*")).status, 404)
      assert_eq(handle(http.request("GET", "")).status, 404)
      assert_eq(handle(http.request("GET", "//")).status, 404)
      assert_eq(handle(http.request("GET", "/")).status, 200)
      assert_eq(handle(http.request("POST", "/x")).status, 405)
    }
  }
}
"#;

#[test]
fn a_route_is_found_as_part_by_part() {
    let file = std::env::temp_dir().join(format!("ayu-http-routes-{}.ayu", std::process::id()));
    std::fs::write(&file, PROGRAM).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("test")
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(said.contains("2 passed"), "{said}");
}
