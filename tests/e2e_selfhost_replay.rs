// Recording and replay of the modules that the compiler written in Ayu
// makes: a replay repeats what timing decided in the recorded run.
mod common;
use ayu::replay::{Header, Replay};
use common::*;
use std::path::Path;
use std::sync::Arc;

/// The file of a recording, which goes when the test ends.
struct Recording(std::path::PathBuf);

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// What a run of `entry` prints, recorded or replayed by `replay`.
fn run_of(wasm: &[u8], entry: &str, replay: &Arc<Replay>) -> String {
    let options = ayu::runtime::RunOptions {
        replay: Some(replay.clone()),
        ..Default::default()
    };
    let (_, host) = ayu::runtime::run_with(wasm, entry, &[], options)
        .unwrap_or_else(|e| panic!("{entry}: {e}"));
    format!("{:?}", host.output)
}

fn record(wasm: &[u8], entry: &str, file: &Path) -> String {
    let header = Header {
        wasm: wasm.to_vec(),
        entry: entry.to_string(),
        args: Vec::new(),
        debug: false,
        hash_seed: None,
    };
    let recorder = Arc::new(Replay::record(file, &header).unwrap());
    let printed = run_of(wasm, entry, &recorder);
    recorder.finish();
    printed
}

/// Cancellations and deadlines, whose moment only timing decides, in a
/// `recv`, a loop that asks `cancelled()`, a `sleep`, a `join` and the wait
/// of an unbuffered `send`.
#[test]
fn cancellations_replay_exactly() {
    let wasm = recorded_by_selfhost("recorded", include_str!("data/cancels.ayu"));
    wasmparser::validate(&wasm).expect("generated module must validate");
    for (entry, kind) in [("main", "check"), ("waits", "wait")] {
        let name = format!("ayu-selfhost-{entry}-{}.ayurec", std::process::id());
        let file = Recording(std::env::temp_dir().join(name));
        let printed = record(&wasm, entry, &file.0);
        let text = std::fs::read_to_string(&file.0).unwrap();
        let has = |start: &str, end: &str| {
            text.lines()
                .any(|l| l.starts_with(start) && l.ends_with(end))
        };
        assert!(has("L ", ""), "{entry}: no turn at a lock");
        assert!(has("C ", kind), "{entry}: no cancellation in a {kind}");
        for _ in 0..10 {
            let (replay, header) = Replay::load(&file.0).unwrap();
            let replay = Arc::new(replay);
            assert_eq!(run_of(&header.wasm, entry, &replay), printed, "{entry}");
            assert_eq!(replay.left(), 0, "{entry}");
        }
    }
}

/// Only a module with tasks that is built for a recording asks for the hooks.
#[test]
fn other_modules_have_no_hooks() {
    let hooks = |wasm: &[u8]| imports(wasm).iter().any(|(m, _)| m == "ayu:replay");
    let tasks = include_str!("data/cancels.ayu");
    assert!(hooks(&recorded_by_selfhost("hooks", tasks)));
    assert!(!hooks(&by_selfhost("no-hooks", tasks)));
    let alone = "pub fn main() with Stdio { print(1) }";
    assert!(!hooks(&recorded_by_selfhost("alone", alone)));
}

/// Whether a module imports `ayu:replay.seal`: a recording build marks a
/// call whose answers it seals.
fn seals(wasm: &[u8]) -> bool {
    imports(wasm)
        .iter()
        .any(|(m, n)| m == "ayu:replay" && n == "seal")
}

/// A recording build seals the calls whose value the program makes a
/// `Secret` or a `PII`, through variables and a `match`, and those whose
/// result holds one; a program that makes neither imports nothing for it.
#[test]
fn calls_made_secrets_are_sealed() {
    let read = "fn key() -> Secret[String] with Env = Secret.new(env_var(\"API_KEY\").unwrap_or(\"\"))\npub fn main() with Stdio, Env {\n  print(key().expose().len())\n}\n";
    let matched = "fn load() -> Int with Fs {\n  let text = match read_file(\"key.txt\") {\n    Ok(t) => t.trim(),\n    Err(_) => \"none\",\n  }\n  let k = PII.new(text)\n  k.expose().len()\n}\npub fn main() with Fs, Stdio {\n  print(load())\n}\n";
    let held = "struct Login { name: String, token: Option[Secret[String]] }\nfn login() -> Login with Env = Login { name: \"a\", token: None }\nfn logins() -> List[Login] with Env = [login()].to_list()\npub fn main() with Stdio, Env {\n  print(logins().len())\n}\n";
    for (name, src) in [("read", read), ("matched", matched), ("held", held)] {
        let wasm = recorded_by_selfhost(name, src);
        wasmparser::validate(&wasm).expect("generated module must validate");
        assert!(seals(&wasm), "{name}");
        // Only a recording build says so.
        assert!(!seals(&by_selfhost(name, src)), "{name}");
    }
    let fixed = "fn key() -> Secret[String] = Secret.new(\"fixed\")\npub fn main() with Stdio, Env {\n  print(\"${key().expose().len()} ${env_var(\"REGION\").unwrap_or(\"\")}\")\n}\n";
    assert!(!seals(&recorded_by_selfhost("fixed", fixed)));
}
