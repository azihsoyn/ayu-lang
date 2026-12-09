//! HTTP bodies in pieces, the server's half (SPEC §13.6, "Bodies in
//! pieces"): a connection that carried a body read in pieces goes on when
//! the handler read it to its end, and is closed otherwise; and a recording
//! keeps what such a body read beside it, as it keeps a file's pieces
//! (SPEC §12.8).
//!
//! Each test starts a server on port 0 of this machine and stops it; the
//! bodies are a few KB, sent in pieces a little apart.

mod streamed;

use std::path::{Path, PathBuf};
use std::process::Command;
use streamed::{SERVER, body, serve};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir =
            std::env::temp_dir().join(format!("ayu-server-pieces-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ayu"), SERVER).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    fn command(&self, args: &[&str], env: &[(&str, &str)]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_RUNTIME")
            .env_remove("AYU_ADMIN_PORT")
            .env_remove("AYU_DRAIN_MS")
            .env_remove("AYU_GRACE_MS")
            .envs(env.iter().copied());
        cmd
    }

    /// Runs `ayu` here: (success, stdout, stderr).
    fn ayu(&self, args: &[&str]) -> (bool, String, String) {
        let out = self.command(args, &[]).output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Starts the server with `args` and `env`, runs
    /// [`streamed::exercise`] against it, and waits for it to stop after its
    /// four connections.
    fn serve(&self, args: &[&str], env: &[(&str, &str)]) {
        serve(self.command(args, env));
    }
}

/// A recording's lines of the call `call`.
fn calls<'a>(recording: &'a str, call: &str) -> Vec<&'a str> {
    let tag = format!(" {call} ");
    recording.lines().filter(|l| l.contains(&tag)).collect()
}

/// The pieces (`@sha:len` or `#sha:len`) of a recording's reads.
fn pieces(recording: &str) -> Vec<String> {
    calls(recording, "read_bytes")
        .iter()
        .filter_map(|l| l.split(' ').nth(4))
        .filter(|f| f.starts_with(['@', '#']))
        .map(str::to_string)
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_connection_goes_on_after_a_body_read_to_its_end() {
    let dir = Dir::new("kept");
    for runtime in ["greent", "threads"] {
        dir.serve(&["run", "main.ayu"], &[("AYU_RUNTIME", runtime)]);
    }
}

#[test]
fn a_recording_keeps_a_servers_body_beside_it_and_replays_it() {
    let dir = Dir::new("record");
    dir.serve(&["run", "main.ayu", "--record=run.ayurec"], &[]);
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    // The bodies' reads are pieces kept beside the recording, and none of
    // their bytes is in it. (What the server reads past a body it did not
    // read to its end, before it closes, is in it.)
    let kept = pieces(&text);
    assert!(kept.len() >= 4, "{text}");
    assert!(kept.iter().all(|p| p.starts_with('@')), "{text}");
    for p in &kept {
        let sha = &p[1..p.find(':').unwrap()];
        assert!(dir.path("run.blobs").join(sha).exists(), "{p}");
    }
    let body = body();
    assert!(!text.contains(&hex(&body[1500..1532])), "{text}");
    // The `100 Continue` and the responses are written as they were.
    assert!(text.contains(&hex(b"HTTP/1.1 100 Continue")), "{text}");
    assert!(text.contains(&hex(b"took 4500 sum ")), "{text}");

    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "stopped\n");

    // A recording from before, with each read's bytes in its line, still
    // replays.
    let mut old = String::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        if fields.len() > 4 && fields[0] == "N" && fields[4].starts_with('@') {
            let sha = &fields[4][1..fields[4].find(':').unwrap()];
            let bytes = std::fs::read(dir.path("run.blobs").join(sha)).unwrap();
            let mut fields = fields.clone();
            let bytes = hex(&bytes);
            fields[4] = &bytes;
            old.push_str(&fields.join(" "));
        } else {
            old.push_str(line);
        }
        old.push('\n');
    }
    std::fs::write(dir.path("old.ayurec"), old).unwrap();
    let (ok, out, err) = dir.ayu(&["replay", "old.ayurec"]);
    assert!(ok && err.contains("the run matched the recording"), "{err}");
    assert_eq!(out, "stopped\n");
    assert!(!dir.path("old.blobs").exists());

    // A piece that is missing stops the replay, which names it.
    let first = &kept[0];
    let sha = &first[1..first.find(':').unwrap()];
    std::fs::remove_file(dir.path("run.blobs").join(sha)).unwrap();
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"]);
    let blob = Path::new("run.blobs").join(sha);
    assert!(!ok);
    assert!(
        err.contains("the replay stopped: read_bytes(")
            && err.contains(&format!(
                "sha256 {sha}, which the recording kept beside it, but {} is missing: put those bytes there and replay again",
                blob.display()
            )),
        "{err}"
    );
}

#[test]
fn past_max_blob_a_servers_body_is_kept_by_its_hashes() {
    let dir = Dir::new("max-blob");
    // 2,000 bytes of each body: the first of its pieces is kept, and those
    // past it only by their hashes.
    std::fs::write(
        dir.path("ayu.toml"),
        "[package]\nname = \"p\"\n\n[record]\nmax_blob = \"2000B\"\n",
    )
    .unwrap();
    dir.serve(&["run", "main.ayu", "--record=run.ayurec"], &[]);
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    let kept = pieces(&text);
    assert!(kept.iter().any(|p| p.starts_with('@')), "{text}");
    let hashed: Vec<&String> = kept.iter().filter(|p| p.starts_with('#')).collect();
    assert!(!hashed.is_empty(), "{text}");
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"]);
    assert!(!ok);
    // The replay stops at the first hashed piece it reaches, which need
    // not be the first in the file: the bodies are read by tasks of their
    // own, and how a body falls into reads differs from run to run.
    let sha = hashed
        .iter()
        .map(|p| &p[1..p.find(':').unwrap()])
        .find(|sha| err.contains(&format!("sha256 {sha},")))
        .unwrap_or_else(|| panic!("no hashed piece of {hashed:?} named in: {err}"));
    assert!(
        err.contains("the replay stopped: read_bytes(")
            && err.contains(&format!(
                "sha256 {sha}, which the recording keeps only by its hash ([record] max_blob in ayu.toml): put those bytes in {} and replay again",
                Path::new("run.blobs").join(sha).display()
            )),
        "{err}"
    );
}
