//! `std/term`'s `App.run` in a terminal: a pseudo-terminal of the test's own,
//! since `run` does nothing without one.
#![cfg(unix)]

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The two ends of a new terminal of 80 columns and 24 rows, or why there is none.
fn terminal() -> std::io::Result<(File, OwnedFd)> {
    let (mut ours, mut theirs) = (-1, -1);
    let mut size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: the two descriptors and the size outlive the call, and the
    // others may be null.
    let made = unsafe {
        libc::openpty(
            &mut ours,
            &mut theirs,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            // (Linux only reads it, and macOS says that it may write.)
            &raw mut size,
        )
    };
    if made != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: both were just opened, and are nobody else's.
    Ok(unsafe { (File::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) })
}

/// A channel given to `from` that is closed ends its messages only. The task
/// that waited on it once failed there, and `run` with it as the program
/// quit, before it had put the terminal back.
#[test]
fn a_closed_channel_leaves_the_program_and_its_terminal_well() {
    let (mut ours, theirs) = match terminal() {
        Ok(t) => t,
        // A sandbox may have none to give; CI has.
        Err(e) if std::env::var_os("CI").is_none() => {
            eprintln!("skipped: no pseudo-terminal ({e})");
            return;
        }
        Err(e) => panic!("no pseudo-terminal: {e}"),
    };
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("term_pty");
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("main.ayu");
    std::fs::write(
        &program,
        r##"import "std/term"

fn on_event(e: term.Event) -> String = match e {
  term.Key(term.Char(c)) => c
  _ => ""
}

fn update(s: String, m: String) -> term.Step[String] = if m == "q" { term.quit() } else { term.keep("${s}${m}") }

fn view(s: String, on: term.Screen) -> term.Screen = on.text(on.rect(), s, term.plain())

pub fn main() with Stdio, Spawn {
  let news: Chan[String] = chan(4)
  let _ = news.send("@")
  news.close()
  let last = term.app("", on_event, update, view).from(news, fn(s: String) -> String { s }).run()
  print("ended with ${last}")
}
"##,
    )
    .unwrap();
    let end = || Stdio::from(theirs.try_clone().unwrap());
    let mut child = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&program)
        .stdin(end())
        .stdout(end())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(theirs);

    let shown = Arc::new(Mutex::new(Vec::new()));
    let (mut from, to) = (ours.try_clone().unwrap(), shown.clone());
    std::thread::spawn(move || {
        let mut some = [0; 4096];
        // (The other end closed is an error on Linux, and an end on macOS.)
        while let Ok(n @ 1..) = from.read(&mut some) {
            to.lock().unwrap().extend_from_slice(&some[..n]);
        }
    });
    let text = || String::from_utf8_lossy(&shown.lock().unwrap()).into_owned();
    let began = Instant::now();
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        while !done() {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "{what} did not happen; the terminal got {:?}",
                text()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until("the message", &mut || text().contains('@'));
    // The channel is closed by now, and a key still does what it does.
    ours.write_all(b"#").unwrap();
    until("the key", &mut || text().contains('#'));
    ours.write_all(b"q").unwrap();
    until("the end", &mut || {
        text().contains("ended with") || child.try_wait().unwrap().is_some()
    });
    let status = child.wait().unwrap();
    let mut why = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut why)
        .unwrap();
    assert!(status.success(), "{status}: {why}");
    until("the last line", &mut || {
        text().contains(r##"ended with Ok("@#")"##)
    });
    // The main screen and the cursor are back before it.
    let text = text();
    let back = text.find("\u{1b}[?1049l").expect("the main screen");
    assert!(back < text.find("ended with").unwrap(), "{text:?}");
}
