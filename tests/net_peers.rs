//! Where the network goes (SPEC §16): `[net]` in `ayu.toml`, read when the
//! program is built, held by the host when it runs (listening, and
//! connecting to a database here; the HTTP client's calls are in
//! `tests/http_client.rs`, an executable's in `tests/exe.rs`), checked
//! against the dependencies' lists, and shown by `ayu caps`. Nothing here
//! reaches another machine: what is refused is refused before anything is
//! resolved or sent.

use std::path::PathBuf;
use std::process::Command;

/// A project in a directory of its own, removed when dropped.
struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Project {
    /// A project with this `ayu.toml` and `main.ayu`.
    fn new(name: &str, toml: &str, main: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("ayu-peers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ayu.toml"), toml).unwrap();
        std::fs::write(dir.join("main.ayu"), main).unwrap();
        Project(dir)
    }

    /// Runs `ayu <args> main.ayu` here: (success, stdout, stderr).
    fn ayu(&self, args: &[&str]) -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .arg("main.ayu")
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_ADMIN_PORT")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

const MANIFEST: &str = "[package]\nname = \"peers\"\nayu = \"0.1\"\n";

/// A mistake in `[net]` fails the build, and `ayu check`, saying where.
#[test]
fn net_tables_are_checked_when_the_program_is_built() {
    let main = "pub fn main() with Stdio { print(1) }\n";
    for (net, wanted) in [
        (
            "[net]\nconnect = [\"api.example.com\"]\n",
            "ayu.toml: [net]: line 5: connect: \"api.example.com\" has no port: a peer is a host and a port, as \"api.example.com:443\"",
        ),
        (
            "[net]\nlisten = [\"::1:8080\"]\n",
            "ayu.toml: [net]: line 5: listen: \"::1:8080\": an IPv6 address is written in brackets, as \"[::1]:8080\"",
        ),
        (
            "[net]\nconnect = [\"*.*.internal:443\"]\n",
            "* stands only for a whole first label",
        ),
        (
            "[net]\nhosts = []\n",
            "ayu.toml: [net]: line 5: [net] has listen and connect, not \"hosts\"",
        ),
    ] {
        let p = Project::new("parse", &format!("{MANIFEST}{net}"), main);
        for cmd in ["check", "run", "build"] {
            let (ok, _, err) = p.ayu(&[cmd]);
            assert!(!ok && err.contains(wanted), "{cmd}: {err}");
        }
    }
}

/// A listen on an address `listen` does not list is refused before
/// anything is bound; one it lists goes on.
#[test]
fn a_listen_it_does_not_list_is_refused() {
    let p = Project::new(
        "listen",
        &format!("{MANIFEST}\n[net]\nlisten = [\"127.0.0.1:0\"]\n"),
        "pub fn main() with Net, Stdio {\n  \
           match listen_on(\"0.0.0.0\", 0) {\n    Ok(_) => print(\"listening everywhere\")\n    Err(e) => print(e)\n  }\n  \
           match listen(0) {\n    Ok(l) => {\n      print(\"listening here\")\n      l.close()\n    }\n    Err(e) => print(e)\n  }\n}\n",
    );
    let (ok, out, err) = p.ayu(&["run"]);
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "[net] in ayu.toml does not list 0.0.0.0:0 to listen on: add \"0.0.0.0:0\" (or \":0\", every address) to its listen list to allow it\nlistening here\n"
    );
}

/// A database is connected to only where `connect` says: its host and
/// port, and its `hostaddr`, where the connection would go. No database is
/// needed: the refusal comes before connecting, and before any name is
/// resolved.
#[test]
fn a_database_it_does_not_list_is_refused_before_connecting() {
    let p = Project::new(
        "db",
        &format!("{MANIFEST}\n[net]\nconnect = [\"db.internal:5432\"]\n"),
        "import \"std/db\"\n\
         fn try(url: String) with Db, Stdio {\n  \
           match db.open(Secret.new(url)) {\n    Ok(_) => print(\"open\")\n    Err(e) => print(\"${e}\")\n  }\n}\n\
         pub fn main() with Db, Stdio {\n  \
           try(\"postgres://app:secret@db.example.com:5432/app\")\n  \
           try(\"postgres://app:secret@db.internal:6432/app\")\n  \
           try(\"postgres://app:secret@db.internal/app?hostaddr=10.0.0.5&sslmode=disable\")\n}\n",
    );
    let (ok, out, err) = p.ayu(&["run"]);
    assert!(ok, "{err}");
    let refused = |peer: &str| {
        format!(
            "the database could not be reached: [net] in ayu.toml does not list {peer} to connect to: add \"{peer}\" to its connect list to allow it\n"
        )
    };
    assert_eq!(
        out,
        [
            refused("db.example.com:5432"),
            refused("db.internal:6432"),
            refused("10.0.0.5:5432"),
        ]
        .concat()
    );
    // The URL, and its password, are in no error.
    assert!(!out.contains("secret"), "{out}");
}

/// A dependency's `connect` and `listen` must be within the program's
/// `[net]`: the build fails naming both, before anything is fetched.
#[test]
fn a_dependency_is_given_no_peer_the_program_is_not() {
    let main = "pub fn main() with Stdio { print(1) }\n";
    let dep = |entry: &str| {
        format!(
            "{MANIFEST}\n[net]\nconnect = [\"*.internal:443\", \"api.stripe.com:443\"]\n\n[dependencies]\n\"github.com/example/pay\" = {entry}\n"
        )
    };
    let p = Project::new(
        "deps",
        &dep(
            "{ version = \"v1.0.0\", caps = [\"Net\"], connect = [\"api.stripe.com:443\", \"evil.example.com:443\"] }",
        ),
        main,
    );
    let (ok, _, err) = p.ayu(&["check"]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("ayu.toml: github.com/example/pay is given connect \"evil.example.com:443\", which the program's [net] does not list under connect: add \"evil.example.com:443\" to connect under [net], or take it out of the dependency's entry"),
        "{err}"
    );
    // Listening is not given to a dependency unless its entry says so, and
    // what it says must be the program's too.
    let p = Project::new(
        "deps-listen",
        &dep("{ version = \"v1.0.0\", caps = [\"Net\"], listen = [\":8080\"] }"),
        main,
    );
    let (ok, _, err) = p.ayu(&["check"]);
    assert!(
        !ok && err.contains(
            "is given listen \":8080\", which the program's [net] does not list under listen"
        ),
        "{err}"
    );
    // Peers are for a module granted Net.
    let p = Project::new(
        "deps-caps",
        &dep("{ version = \"v1.0.0\", connect = [\"db.internal:443\"] }"),
        main,
    );
    let (ok, _, err) = p.ayu(&["check"]);
    assert!(
        !ok && err.contains("connect gives peers to a module that is not granted Net"),
        "{err}"
    );
    // Within the program's lists, the build goes on to the lock.
    let p = Project::new(
        "deps-ok",
        &dep("{ version = \"v1.0.0\", caps = [\"Net\"], connect = [\"db.internal:443\"] }"),
        main,
    );
    let (ok, _, err) = p.ayu(&["check"]);
    assert!(
        !ok && err.contains("ayu.lock does not have it: run `ayu get`"),
        "{err}"
    );
}

/// `ayu caps` says which way each function's connections go, from the
/// imports it can reach, and ends with the program's `[net]`.
#[test]
fn caps_shows_the_direction_and_the_peers() {
    let main = "import \"std/http\"\n\
                fn call() -> Int with Net = match http.fetch(\"http://api.internal:8080/\") {\n  Ok(r) => r.status\n  Err(_) => 0\n}\n\
                fn serve() with Net = match listen(8080) {\n  Ok(l) => l.close()\n  Err(_) => ()\n}\n\
                fn reads(c: Conn) -> String with Net = c.read().unwrap_or(\"\")\n\
                pub fn main() with Net, Stdio {\n  serve()\n  print(call())\n}\n\
                pub fn other(c: Conn) -> String with Net = reads(c)\n";
    let p = Project::new(
        "caps",
        &format!("{MANIFEST}\n[net]\nlisten = [\":8080\"]\nconnect = [\"api.internal:8080\"]\n"),
        main,
    );
    let (ok, out, err) = p.ayu(&["caps"]);
    assert!(ok, "{err}");
    let line = |name: &str| {
        out.lines()
            .find(|l| l.split_whitespace().next() == Some(name))
            .unwrap_or_else(|| panic!("{name} in {out}"))
            .split_whitespace()
            .skip(1)
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(line("main"), "with Stdio, Net (listen, connect) (exported)");
    assert_eq!(line("call"), "with Net (connect)");
    assert_eq!(line("serve"), "with Net (listen)");
    assert_eq!(line("reads"), "with Net");
    assert!(
        out.ends_with(
            "\nnet ([net] in ayu.toml: the host refuses any other listen or connect):\n  listen   \":8080\"\n  connect  \"api.internal:8080\"\n"
        ),
        "{out}"
    );
    let (ok, json, err) = p.ayu(&["caps", "--json"]);
    assert!(ok, "{err}");
    let v = ayu::json::parse(&json).unwrap();
    let ayu::json::Value::Arr(funcs) = v.get("functions").unwrap() else {
        panic!("{json}")
    };
    let func = |name: &str| {
        funcs
            .iter()
            .find(|f| f.get("name").and_then(|n| n.as_str()) == Some(name))
            .unwrap_or_else(|| panic!("{name} in {json}"))
            .render()
    };
    assert_eq!(
        func("main"),
        r#"{"name":"main","caps":["Stdio","Net"],"net":["listen","connect"],"exported":true}"#
    );
    assert_eq!(
        func("call"),
        r#"{"name":"call","caps":["Net"],"net":["connect"],"exported":false}"#
    );
    assert_eq!(
        func("reads"),
        r#"{"name":"reads","caps":["Net"],"net":[],"exported":false}"#
    );
    assert_eq!(
        v.get("net").unwrap().render(),
        r#"{"listen":[":8080"],"connect":["api.internal:8080"]}"#
    );
    // Without [net], nothing limits it, and the JSON says so.
    let p = Project::new("caps-none", MANIFEST, main);
    let (_, out, _) = p.ayu(&["caps"]);
    assert!(out.contains("\nnet: no [net] in ayu.toml"), "{out}");
    let (_, json, _) = p.ayu(&["caps", "--json"]);
    assert!(json.trim_end().ends_with(",\"net\":null}"), "{json}");
}
