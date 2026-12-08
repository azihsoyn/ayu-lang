//! Each module held to its own lists (SPEC §12.5, §13.2): a dependency's
//! `connect` and `read` in `ayu.toml` hold the calls its code makes at run
//! time, through `std/http` and the prelude, in its closures and in its
//! tasks; the program's own code and its closures are held to `[net]` and
//! `[fs]`. On greent and on OS threads, recorded and replayed, and shown by
//! `ayu caps`; an executable's are in `tests/exe.rs`.

mod modules_util;

use modules_util::Project;

/// Each module may reach only its own server and directory, through
/// std/http and the prelude, in a closure the prelude's fold runs and in a
/// task; the program's code, and its closure run by a module, may reach
/// all the program's. The same on greent and on OS threads.
#[test]
fn each_module_is_held_to_its_own_lists() {
    let p = Project::new("held");
    let urls = p.urls();
    let mut args = vec!["run", "main.ayu", "--"];
    args.extend(urls.iter().map(String::as_str));
    // `GREENT_INLINING` lets Cranelift inline Wasm functions into each other,
    // and an inlined frame is not in a backtrace: a module with owners is
    // compiled without it.
    for env in [
        &[][..],
        &[("AYU_RUNTIME", "threads")][..],
        &[("GREENT_INLINING", "true")][..],
    ] {
        let (ok, out, err) = p.ayu(&args, env);
        assert!(ok, "{env:?}: {err}");
        assert_eq!(out, p.held(), "{env:?}: {err}");
    }
    // A refused call reached no server: alpha's and beta's got one call
    // each from their module and one from the program, and one more from a
    // task; the program's, two from the program.
    assert_eq!(
        p.servers.iter().map(|s| s.served()).collect::<Vec<_>>(),
        [6, 9, 6]
    );
}

/// A refusal is recorded as the error it gave, and a replay gives it back
/// without the servers and without checking again.
#[test]
fn a_modules_refusals_replay() {
    let mut p = Project::new("replay");
    let urls = p.urls();
    let rec = p.base.join("main.ayurec");
    let rec = rec.to_str().unwrap().to_string();
    let record = format!("--record={rec}");
    let mut args = vec!["run", &record, "main.ayu", "--"];
    args.extend(urls.iter().map(String::as_str));
    let (ok, out, err) = p.ayu(&args, &[]);
    assert!(ok, "{err}");
    let held = p.held();
    assert_eq!(out, held);
    // Stopped: the replay reaches no server.
    p.servers.clear();
    let (ok, replayed, err) = p.ayu(&["replay", &rec], &[]);
    assert!(ok, "{replayed}\n{err}");
    assert_eq!(replayed, held);
    assert!(err.contains("the run matched the recording"), "{err}");
}

/// Without lists of their own, the modules are held to the program's, as
/// before: their calls reach every server and directory the program may.
#[test]
fn modules_without_lists_of_their_own_are_held_to_the_programs() {
    let p = Project::new("program");
    p.manifest(false);
    let urls = p.urls();
    let mut args = vec!["run", "main.ayu", "--"];
    args.extend(urls.iter().map(String::as_str));
    let (ok, out, err) = p.ayu(&args, &[]);
    assert!(ok, "{err}");
    assert!(
        !out.contains("may not") && !out.contains("outside"),
        "{out}"
    );
    // A module granted `Net` listens nowhere unless its entry says; its
    // `connect` is the program's, and so are its directories.
    let (ok, _, err) = p.ayu(&["build", "main.ayu"], &[]);
    assert!(ok, "{err}");
    let wasm = std::fs::read(p.app.join("main.wasm")).unwrap();
    let net = ayu::peers::limits_in_module(&wasm).unwrap().unwrap();
    for m in &net.modules {
        assert!(m.listen.is_empty());
        assert_eq!(m.connect, net.program.connect);
    }
    let fs = ayu::dirs::limits_in_module(&wasm).unwrap().unwrap();
    assert!(fs.modules.is_empty());
}

/// `wasm` without the custom sections `names`.
fn without(wasm: &[u8], names: &[&str]) -> Vec<u8> {
    let mut out = wasm_encoder::Module::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let payload = payload.unwrap();
        if let wasmparser::Payload::CustomSection(c) = &payload
            && names.contains(&c.name())
        {
            continue;
        }
        if let Some((id, range)) = payload.as_section() {
            out.section(&wasm_encoder::RawSection {
                id,
                data: &wasm[range.start as usize..range.end as usize],
            });
        }
    }
    out.finish()
}

/// A module from before modules had lists of their own carries the
/// program's `[net]` alone: its host holds every call to the program's.
/// The same module with them holds each module to its own, run in this
/// process as well as by `ayu run`.
#[test]
fn a_module_without_modules_lists_keeps_the_programs() {
    let p = Project::new("old");
    let main = r#"import "github.com/test/alpha"

pub fn main() with Stdio, Net, Env {
  for url in args() { print(alpha.get(url)) }
}
"#;
    std::fs::write(p.app.join("net.ayu"), main).unwrap();
    let (ok, _, err) = p.ayu(&["build", "net.ayu"], &[]);
    assert!(ok, "{err}");
    // Its directories are relative to where `ayu run` starts, which this
    // process is not: the run here holds it to `[net]` alone.
    let wasm = without(
        &std::fs::read(p.app.join("net.wasm")).unwrap(),
        &[ayu::dirs::SECTION],
    );
    let urls = p.urls();
    let run = |wasm: &[u8]| -> Vec<String> {
        let options = ayu::runtime::RunOptions {
            args: std::sync::Arc::new(urls.clone()),
            ..ayu::runtime::RunOptions::default()
        };
        let (_, host) = ayu::runtime::run_with(wasm, "main", &[], options).unwrap();
        host.output
            .iter()
            .map(|v| match v {
                ayu::runtime::Value::Str(s) | ayu::runtime::Value::Stderr(s) => s.clone(),
                ayu::runtime::Value::Int(n) => n.to_string(),
            })
            .collect()
    };
    let limits = ayu::peers::limits_in_module(&wasm).unwrap().unwrap();
    assert_eq!(limits.modules.len(), 2);
    let out = run(&wasm);
    assert_eq!(out[0], "ok 200");
    assert!(
        out[1].starts_with("error: github.com/test/alpha may not connect to 127.0.0.1:"),
        "{out:?}"
    );
    assert!(out[2].starts_with("error: github.com/test/alpha may not connect to"));
    // As an older ayu wrote it: the program's lists, and no owners.
    let old = ayu::peers::embed(
        without(&wasm, &[ayu::peers::SECTION, ayu::owners::SECTION]),
        &limits.program,
    );
    assert_eq!(
        ayu::peers::limits_in_module(&old)
            .unwrap()
            .unwrap()
            .modules
            .len(),
        0
    );
    assert_eq!(run(&old), ["ok 200", "ok 200", "ok 200"]);
    // The host knows whose a frame is by its function's name: a module whose
    // name section was stripped is refused, not run with the program's lists.
    let stripped = without(&wasm, &["name"]);
    let err = ayu::peers::limits_in_module(&stripped).unwrap_err();
    assert!(err.contains("were its names stripped?"), "{err}");
    let options = ayu::runtime::RunOptions {
        args: std::sync::Arc::new(urls.clone()),
        ..ayu::runtime::RunOptions::default()
    };
    let err = ayu::runtime::run_with(&stripped, "main", &[], options).unwrap_err();
    assert!(
        format!("{err:#}").contains("were its names stripped?"),
        "{err:#}"
    );
    // Every build keeps the names: without the trace too.
    let (ok, _, err) = p.ayu(&["build", "--no-trace", "net.ayu", "-o", "bare.wasm"], &[]);
    assert!(ok, "{err}");
    let bare = std::fs::read(p.app.join("bare.wasm")).unwrap();
    assert!(ayu::owners::Owners::in_module(&bare).unwrap().is_some());
    assert_eq!(
        ayu::peers::limits_in_module(&bare)
            .unwrap()
            .unwrap()
            .modules
            .len(),
        2
    );
    // No tail calls: a `return_call` would end its caller's frame early.
    for payload in wasmparser::Parser::new(0).parse_all(&bare) {
        if let wasmparser::Payload::CodeSectionEntry(body) = payload.unwrap() {
            let mut ops = body.get_operators_reader().unwrap();
            while !ops.eof() {
                let op = ops.read().unwrap();
                assert!(
                    !matches!(
                        op,
                        wasmparser::Operator::ReturnCall { .. }
                            | wasmparser::Operator::ReturnCallIndirect { .. }
                            | wasmparser::Operator::ReturnCallRef { .. }
                    ),
                    "{op:?}"
                );
            }
        }
    }
}

/// `ayu caps` shows each module's own lists under the program's, and
/// `--json` under `modules`.
#[test]
fn caps_shows_each_modules_lists() {
    let p = Project::new("caps");
    let [a, b, c] = [0, 1, 2].map(|i| p.servers[i].port);
    let (ok, out, err) = p.ayu(&["caps", "main.ayu"], &[]);
    assert!(ok, "{err}");
    let net = out.split("\nnet (").nth(1).unwrap();
    assert!(
        net.starts_with(&format!(
            "[net] in ayu.toml: the host refuses any other listen or connect):\n  \
             listen   none\n  \
             connect  \"127.0.0.1:{a}\", \"127.0.0.1:{b}\", \"127.0.0.1:{c}\"\n  \
             github.com/test/alpha (its entry in ayu.toml: the host holds the calls of its code to these):\n    \
             listen   none\n    \
             connect  \"127.0.0.1:{a}\"\n  \
             github.com/test/beta (its entry in ayu.toml: the host holds the calls of its code to these):\n    \
             listen   none\n    \
             connect  \"127.0.0.1:{b}\"\n"
        )),
        "{out}"
    );
    assert!(
        out.ends_with(
            "\nfs ([fs] in ayu.toml: the host refuses any other file; write implies read):\n  \
             read   \"a\", \"b\", \"p\"\n  \
             write  none\n  \
             github.com/test/alpha (its entry in ayu.toml: the host holds the calls of its code to these):\n    \
             read   \"a\"\n    \
             write  none\n  \
             github.com/test/beta (its entry in ayu.toml: the host holds the calls of its code to these):\n    \
             read   \"b\"\n    \
             write  none\n"
        ),
        "{out}"
    );
    let (ok, json, err) = p.ayu(&["caps", "--json", "main.ayu"], &[]);
    assert!(ok, "{err}");
    assert!(
        json.contains(&format!(
            "\"modules\":{{\"github.com/test/alpha\":{{\"listen\":[],\"connect\":[\"127.0.0.1:{a}\"]}},\"github.com/test/beta\":{{\"listen\":[],\"connect\":[\"127.0.0.1:{b}\"]}}}}"
        )),
        "{json}"
    );
    assert!(
        json.contains("\"fs\":{\"read\":[\"a\",\"b\",\"p\"],\"write\":[],\"modules\":{\"github.com/test/alpha\":{\"read\":[\"a\"],\"write\":[]},\"github.com/test/beta\":{\"read\":[\"b\"],\"write\":[]}}}"),
        "{json}"
    );
}
