//! Files in pieces (SPEC §6.1): `fold_chunks`, `fold_range`, `write_chunks`,
//! `file_size` and `read_range`, on both runtimes, and how a recording keeps
//! what they read and wrote (SPEC §12.8).
//!
//! The files are small and the chunks tiny: `AYU_TEST_FS_CHUNK` sets the
//! host's chunk size for a test.

use std::path::{Path, PathBuf};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("ayu-pieces-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    fn write(&self, file: &str, bytes: impl AsRef<[u8]>) -> String {
        std::fs::write(self.0.join(file), bytes).unwrap();
        file.to_string()
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
    }

    /// The names in the directory, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Runs `ayu` here with `env`: (success, stdout, stderr).
    fn ayu(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String, String) {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(args)
            .current_dir(&self.0)
            .env("AYU_NO_CACHE", "1")
            .env_remove("AYU_RUNTIME")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// `ayu run main.ayu` with chunks of `chunk` bytes, which must succeed:
    /// its output.
    fn run(&self, chunk: usize, env: &[(&str, &str)]) -> String {
        let chunk = chunk.to_string();
        let mut env = env.to_vec();
        env.push(("AYU_TEST_FS_CHUNK", &chunk));
        let (ok, out, err) = self.ayu(&["run", "main.ayu"], &env);
        assert!(ok, "the run failed:\n{out}\n{err}");
        out
    }
}

/// The two runtimes a module with tasks runs on (SPEC §8.4).
const RUNTIMES: [&str; 2] = ["greent", "threads"];

/// Text with characters of two, three and four bytes, so that a chunk ends
/// inside one at every size.
const TEXT: &str = "añb€c😀d\nline two\né\n";

#[test]
fn a_fold_sees_every_byte_once_wherever_its_chunks_end() {
    let dir = Dir::new("bounds");
    dir.write("data.txt", TEXT);
    dir.write(
        "main.ayu",
        r#"
pub fn main() with Stdio, Fs {
  let r = fold_chunks("data.txt", (Bytes.with_capacity(0), 0), fn(s: (Bytes, Int), chunk: Bytes) -> Step[(Bytes, Int)] {
    let (all, n) = s
    Continue((all.concat(chunk), n + 1))
  })
  match r {
    Ok((all, n)) => {
      print(n)
      print(all.decode_utf8().unwrap_or("not UTF-8"))
    }
    Err(e) => print(e),
  }
}
"#,
    );
    let len = TEXT.len();
    for chunk in [1, 2, 3, 5, 64 * 1024] {
        let out = dir.run(chunk, &[]);
        let chunks = len.div_ceil(chunk);
        assert_eq!(out, format!("{chunks}\n{TEXT}\n"), "chunks of {chunk}");
    }
}

#[test]
fn a_fold_over_a_range_reads_only_it() {
    let dir = Dir::new("range");
    dir.write("data.txt", "0123456789");
    dir.write(
        "main.ayu",
        r#"
fn text(from: Int, len: Int) -> String with Fs {
  let r = fold_range("data.txt", "", fn(s: String, chunk: Bytes) -> Step[String] {
    Continue("${s}${chunk.decode_utf8().unwrap_or("?")}|")
  }, from: from, len: len)
  match r {
    Ok(s) => s,
    Err(e) => "error: ${e}",
  }
}

pub fn main() with Stdio, Fs {
  print(text(2, 5))
  print(text(0, 10))
  print(text(7, 0))
  print(text(8, 3))
  print(text(10, 0))
}
"#,
    );
    let out = dir.run(2, &[]);
    assert_eq!(
        out,
        "23|45|6|\n01|23|45|67|89|\n\nerror: data.txt: bytes 8 to 11 are past its end, at 10\n\n"
    );
}

#[test]
fn a_stop_ends_the_fold_and_leaves_no_file_open() {
    let dir = Dir::new("stop");
    dir.write("data.txt", TEXT);
    dir.write(
        "main.ayu",
        r#"
fn first(path: String) -> Int with Fs {
  fold_chunks(path, 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Stop(n + chunk.len()) }).unwrap_or(-1)
}

pub fn main() with Stdio, Fs {
  var total = 0
  var i = 0
  while i < 1000 {
    total = total + first("data.txt")
    i = i + 1
  }
  print(total)
}
"#,
    );
    // Were a fold that stopped to leave its file open, the thousand folds
    // would run out of the 128 descriptors the process may have.
    if cfg!(unix) {
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "ulimit -n 128 && exec '{}' run main.ayu",
                env!("CARGO_BIN_EXE_ayu")
            ))
            .current_dir(&dir.0)
            .env("AYU_NO_CACHE", "1")
            .env("AYU_TEST_FS_CHUNK", "4")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{err}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "4000\n");
    } else {
        assert_eq!(dir.run(4, &[]), "4000\n");
    }
}

#[test]
fn read_range_reads_a_version_and_refuses_another() {
    let dir = Dir::new("version");
    dir.write("data.txt", "0123456789");
    dir.write(
        "main.ayu",
        r#"
fn show(r: Result[Bytes, String]) -> String = match r {
  Ok(b) => b.decode_utf8().unwrap_or("?"),
  Err(e) => "error: ${e}",
}

pub fn main() with Stdio, Fs {
  match file_size("data.txt") {
    Ok((size, version)) => {
      print(size)
      print(show(read_range("data.txt", 3, 4, version: version)))
      print(show(read_range("data.txt", 8, 4, version: version)))
      match file_size("data.txt") {
        Ok((_, again)) => print("${again == version}"),
        Err(e) => print(e),
      }
      match write_file("data.txt", "abcdefghijk") {
        Ok(_) => print(show(read_range("data.txt", 3, 4, version: version))),
        Err(e) => print(e),
      }
    }
    Err(e) => print(e),
  }
  let missing = file_size("missing.txt").is_err()
  print("${missing}")
  let dir = file_size(".").is_err()
  print("${dir}")
}
"#,
    );
    let out = dir.run(4, &[]);
    assert_eq!(
        out,
        "10\n3456\nerror: data.txt: bytes 8 to 12 are past its end, at 10\ntrue\nerror: data.txt: the file changed: it is no longer the version it was when its size was read\ntrue\ntrue\n"
    );
}

#[test]
fn a_fold_refuses_a_file_that_changes_under_it() {
    let dir = Dir::new("changes");
    dir.write("data.txt", "0123456789");
    dir.write(
        "main.ayu",
        r#"
pub fn main() with Stdio, Fs {
  let r = fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] with Fs {
    if n == 0 {
      let _ = write_file("data.txt", "something else")
    }
    Continue(n + 1)
  })
  match r {
    Ok(n) => print(n),
    Err(e) => print(e),
  }
}
"#,
    );
    assert_eq!(
        dir.run(4, &[]),
        "data.txt: the file changed: it is no longer the version it was when its size was read\n"
    );
}

#[test]
fn write_chunks_replaces_a_file_whole_or_not_at_all() {
    let dir = Dir::new("write");
    dir.write("out.txt", "old\n");
    dir.write(
        "main.ayu",
        r#"
fn rows(n: Int, fail_at: Int) -> Result[(), String] with Fs {
  write_chunks("out.txt", 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i == fail_at { assert(false) }
    if i < n { Some(("row ${i}\n".to_bytes(), i + 1)) } else { None }
  })
}

pub fn main() with Stdio, Fs, Env {
  let fail_at = match args() {
    [a, ..] => a.to_int().unwrap_or(-1),
    [] => -1,
  }
  print("${rows(3, fail_at).is_ok()}")
  let nowhere = write_chunks("no/such/dir/out.txt", 0, fn(i: Int) -> Option[(Bytes, Int)] { None }).is_err()
  print("${nowhere}")
}
"#,
    );
    // A trap midway leaves the old file, and no new one beside it.
    let (ok, _, err) = dir.ayu(&["run", "main.ayu", "--", "2"], &[]);
    assert!(!ok && err.contains("assert"), "{err}");
    assert_eq!(dir.read("out.txt"), "old\n");
    assert_eq!(dir.names(), ["main.ayu", "out.txt"]);
    // Done, the file is replaced.
    let (ok, out, err) = dir.ayu(&["run", "main.ayu"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "true\ntrue\n");
    assert_eq!(dir.read("out.txt"), "row 0\nrow 1\nrow 2\n");
    assert_eq!(dir.names(), ["main.ayu", "out.txt"]);
}

#[test]
fn a_cancelled_task_stops_between_chunks_and_leaves_nothing_behind() {
    let dir = Dir::new("cancel");
    dir.write("data.txt", "x".repeat(400));
    dir.write("out.txt", "old\n");
    dir.write(
        "main.ayu",
        r#"
fn slow_fold() -> Result[Int, String] with Fs, Clock {
  fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] with Clock {
    let _ = sleep(Duration.ms(5))
    Continue(n + 1)
  })
}

fn slow_write() -> Result[(), String] with Fs, Clock {
  write_chunks("out.txt", 0, fn(i: Int) -> Option[(Bytes, Int)] with Clock {
    let _ = sleep(Duration.ms(5))
    if i < 400 { Some(("row ${i}\n".to_bytes(), i + 1)) } else { None }
  })
}

pub fn main() with Stdio, Fs, Clock, Spawn {
  let (a, b) = school(deadline: Duration.ms(100)) {
    let a = spawn slow_fold()
    let b = spawn slow_write()
    (a.join(), b.join())
  }
  match a {
    Ok(Err(e)) => print("fold: ${e}"),
    _ => print("fold: not cancelled"),
  }
  match b {
    Ok(Err(e)) => print("write: ${e}"),
    _ => print("write: not cancelled"),
  }
}
"#,
    );
    for runtime in RUNTIMES {
        let out = dir.run(1, &[("AYU_RUNTIME", runtime)]);
        assert_eq!(out, "fold: cancelled\nwrite: cancelled\n", "{runtime}");
        assert_eq!(dir.read("out.txt"), "old\n", "{runtime}");
        assert_eq!(
            dir.names(),
            ["data.txt", "main.ayu", "out.txt"],
            "{runtime}"
        );
    }
}

#[test]
fn files_in_pieces_need_fs_and_their_builtins_are_the_preludes() {
    let dir = Dir::new("caps");
    dir.write(
        "a.ayu",
        "fn n(path: String) -> Result[Int, String] = fold_chunks(path, 0, fn(n: Int, c: Bytes) -> Step[Int] { Continue(n) })\npub fn main() {}\n",
    );
    let (ok, _, err) = dir.ayu(&["check", "a.ayu"], &[]);
    assert!(!ok && err.contains("Fs"), "{err}");
    dir.write(
        "b.ayu",
        "pub fn main() with Fs {\n  let _ = fs_chunk(\"x\", 0, 1, \"\")\n}\n",
    );
    let (ok, _, err) = dir.ayu(&["check", "b.ayu"], &[]);
    assert!(!ok && err.contains("'fs_chunk' is the prelude's"), "{err}");
    dir.write(
        "c.ayu",
        "pub fn main() with Fs {\n  let _ = write_chunks(\"x\", 0, fn(i: Int) -> Option[(Bytes, Int)] { None })\n}\n",
    );
    let (ok, _, err) = dir.ayu(&["check", "c.ayu"], &[]);
    assert!(ok, "{err}");
}

/// The lines of `recording` that are calls named `call`.
fn calls<'a>(recording: &'a str, call: &str) -> Vec<&'a str> {
    let tag = format!(" {call} ");
    recording.lines().filter(|l| l.contains(&tag)).collect()
}

const RECORDED: &str = r#"
pub fn main() with Stdio, Fs {
  let r = fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + chunk.len()) })
  print(r.unwrap_or(-1))
  let again = fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + 1) })
  print(again.unwrap_or(-1))
  let w = write_chunks("out.txt", 0, fn(i: Int) -> Option[(Bytes, Int)] {
    if i < 3 { Some(("row ${i}\n".to_bytes(), i + 1)) } else { None }
  })
  print("${w.is_ok()}")
}
"#;

#[test]
fn a_recording_keeps_pieces_by_content_and_replays_them() {
    let dir = Dir::new("record");
    dir.write("data.txt", "aaaabbbbaaaacc");
    dir.write("main.ayu", RECORDED);
    let (ok, out, err) = dir.ayu(
        &["run", "main.ayu", "--record=run.ayurec"],
        &[("AYU_TEST_FS_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    assert_eq!(out, "14\n4\ntrue\n");
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    // Eight chunks read, of three contents: `aaaa` read four times is kept
    // once.
    let chunks = calls(&text, "fs.chunk");
    assert_eq!(chunks.len(), 8, "{text}");
    assert!(chunks.iter().all(|l| l.contains(" @")), "{text}");
    let mut blobs = std::fs::read_dir(dir.path("run.blobs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    blobs.sort();
    let mut want: Vec<String> = ["aaaa", "bbbb", "cc"]
        .iter()
        .map(|b| ayu::replay::sha256(b.as_bytes()))
        .collect();
    want.sort();
    assert_eq!(blobs, want);
    // What was written is kept by its hash and length.
    let appends = calls(&text, "fs.append");
    assert_eq!(appends.len(), 3);
    assert!(!text.contains(&hex(b"row 0")), "{text}");
    // The replay reads no file: not data.txt, which is gone.
    std::fs::remove_file(dir.path("data.txt")).unwrap();
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "14\n4\ntrue\n");
    assert!(err.contains("the run matched the recording"), "{err}");
    // A write of other bytes than were recorded is a divergence.
    let first = appends[0];
    let payload = first.rsplit(' ').next().unwrap();
    let other = hex(format!("sha256 {} (5 bytes)", ayu::replay::sha256(b"other")).as_bytes());
    let changed = text.replace(first, &first.replace(payload, &other));
    std::fs::write(dir.path("changed.ayurec"), changed).unwrap();
    std::fs::create_dir_all(dir.path("changed.blobs")).unwrap();
    for b in &want {
        std::fs::copy(
            dir.path("run.blobs").join(b),
            dir.path("changed.blobs").join(b),
        )
        .unwrap();
    }
    let (ok, _, err) = dir.ayu(&["replay", "changed.ayurec"], &[]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("the replay diverged from the recording: thread 0 wrote sha256 ")
            && err.contains(&format!(
                "(6 bytes) with fs.append(1), but the recording has sha256 {} (5 bytes)",
                ayu::replay::sha256(b"other")
            )),
        "{err}"
    );
}

#[test]
fn past_max_blob_a_recording_keeps_hashes_and_a_replay_asks_for_the_bytes() {
    let dir = Dir::new("max-blob");
    dir.write("data.txt", "aaaabbbbaaaacc");
    dir.write("main.ayu", RECORDED);
    // Six bytes of each file: the first chunk is kept, the rest only by
    // their hashes.
    dir.write(
        "ayu.toml",
        "[package]\nname = \"p\"\n\n[record]\nmax_blob = \"6B\"\n",
    );
    let (ok, _, err) = dir.ayu(
        &["run", "main.ayu", "--record=run.ayurec"],
        &[("AYU_TEST_FS_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.path("run.ayurec")).unwrap();
    let chunks = calls(&text, "fs.chunk");
    let bbbb = ayu::replay::sha256(b"bbbb");
    assert!(chunks[0].contains(" @"), "{text}");
    assert!(chunks[1].contains(&format!(" #{bbbb}:4 ")), "{text}");
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok);
    let blob = dir.path("run.blobs").join(&bbbb);
    assert!(
        err.contains(&format!(
            "the replay stopped: fs.chunk(\"data.txt\", 4, 10) in task 0 (fs.chunk#2) read 4 bytes, sha256 {bbbb}, which the recording keeps only by its hash ([record] max_blob in ayu.toml): put those bytes in {} and replay again",
            Path::new("run.blobs").join(&bbbb).display()
        )),
        "{err}"
    );
    // Wrong bytes are not taken in their place.
    std::fs::write(&blob, "bbbx").unwrap();
    let (ok, _, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(!ok && err.contains("holds other bytes"), "{err}");
    // The right ones are.
    std::fs::write(&blob, "bbbb").unwrap();
    std::fs::write(dir.path("run.blobs").join(ayu::replay::sha256(b"cc")), "cc").unwrap();
    let (ok, out, err) = dir.ayu(&["replay", "run.ayurec"], &[]);
    assert!(ok, "{err}");
    assert_eq!(out, "14\n4\ntrue\n");

    // `0` keeps only hashes, and a blob that is lost stops the replay too.
    dir.write("ayu.toml", "[record]\nmax_blob = 0\n");
    let (ok, _, err) = dir.ayu(
        &["run", "main.ayu", "--record=zero.ayurec"],
        &[("AYU_TEST_FS_CHUNK", "4")],
    );
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(dir.path("zero.ayurec")).unwrap();
    assert!(
        calls(&text, "fs.chunk").iter().all(|l| l.contains(" #")),
        "{text}"
    );
    assert!(!dir.path("zero.blobs").exists());
    let (ok, _, err) = dir.ayu(&["replay", "zero.ayurec"], &[]);
    assert!(!ok && err.contains("(fs.chunk#1) read 4 bytes"), "{err}");

    // `"none"` keeps everything; a size that does not read is an error.
    dir.write("ayu.toml", "[record]\nmax_blob = \"none\"\n");
    let (ok, _, err) = dir.ayu(&["run", "main.ayu", "--record=all.ayurec"], &[]);
    assert!(ok, "{err}");
    std::fs::remove_file(
        dir.path("all.blobs")
            .join(ayu::replay::sha256(b"aaaabbbbaaaacc")),
    )
    .unwrap();
    let (ok, _, err) = dir.ayu(&["replay", "all.ayurec"], &[]);
    assert!(
        !ok && err.contains("which the recording kept beside it, but"),
        "{err}"
    );
    dir.write("ayu.toml", "[record]\nmax_blob = \"lots\"\n");
    let (ok, _, err) = dir.ayu(&["run", "main.ayu", "--record=bad.ayurec"], &[]);
    assert!(!ok && err.contains("max_blob is a size"), "{err}");
}

/// A chunk is read into the program's memory where its bytes are. On greent
/// the read is on the worker its task is on, or on a thread of the host's,
/// which does not wait for it once
/// `main` has returned: a read that ends after its run must not write into a
/// memory that is gone (a use after free, the failure of a buffer lent to
/// another thread). The read holds the memory for that, which this cannot
/// show failing: it shows the case happening, a chunk's read still waiting
/// (`AYU_TEST_FS_SLOW_MS`) when `main` returns, and the program ending well.
#[test]
fn a_read_that_outlives_its_run_harms_nothing() {
    let dir = Dir::new("outlives");
    dir.write("data.txt", "x".repeat(1000));
    dir.write(
        "main.ayu",
        r#"
fn size() -> Int with Fs =
  fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + chunk.len()) }).unwrap_or(-1)

pub fn main() with Stdio, Fs, Clock, Spawn {
  let reading = spawn size()
  let _ = sleep(Duration.ms(50))
  print("main returns")
}
"#,
    );
    for runtime in RUNTIMES {
        // The host waits a second for its threads, so the read goes on just
        // after that, while the run is taken down.
        let (ok, out, err) = dir.ayu(
            &["run", "main.ayu"],
            &[("AYU_RUNTIME", runtime), ("AYU_TEST_FS_SLOW_MS", "1050")],
        );
        assert!(ok, "{runtime}:\n{out}\n{err}");
        assert_eq!(out, "main returns\n", "{runtime}: {err}");
    }
}

/// On greent a chunk is read on the worker its task runs on, since a read
/// is usually over sooner than handing it to another thread takes. Work
/// that waits on the threads that run the tasks is how such a runtime
/// stops: every worker inside a read of a slow disk, and no task runs, a
/// timer's included (blocking calls on an async executor's own threads).
/// So more tasks than there are workers each wait in a slow read
/// (`AYU_TEST_FS_SLOW_MS`), and a task that only sleeps must be done long
/// before any of them.
#[test]
fn tasks_all_in_slow_reads_do_not_stop_the_others() {
    let dir = Dir::new("slow-reads");
    dir.write("data.txt", "x".repeat(1000));
    dir.write(
        "main.ayu",
        r#"
fn size() -> Int with Fs, Stdio {
  let n = fold_chunks("data.txt", 0, fn(n: Int, chunk: Bytes) -> Step[Int] { Continue(n + chunk.len()) }).unwrap_or(-1)
  print("read")
  n
}

fn ticks() -> Int with Clock, Stdio {
  var n = 0
  while n < 10 {
    let _ = sleep(Duration.ms(5))
    n += 1
  }
  print("ticked")
  n
}

pub fn main() with Stdio, Fs, Clock, Spawn {
  let readers = [spawn size(), spawn size(), spawn size(), spawn size(), spawn size(), spawn size()]
  let ticking = spawn ticks()
  var read = 0
  for r in readers {
    read += r.join().unwrap_or(-1)
  }
  print("${read} bytes, ${ticking.join().unwrap_or(-1)} ticks")
}
"#,
    );
    for workers in ["1", "2", "4"] {
        let out = dir.run(
            1000,
            &[
                ("AYU_RUNTIME", "greent"),
                ("AYU_WORKERS", workers),
                ("AYU_TEST_FS_SLOW_MS", "700"),
            ],
        );
        assert_eq!(
            out, "ticked\nread\nread\nread\nread\nread\nread\n6000 bytes, 10 ticks\n",
            "{workers} workers"
        );
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
