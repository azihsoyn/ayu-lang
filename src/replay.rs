//! Recording a run and replaying it exactly: `ayu run --record` and
//! `ayu replay` (SPEC §12.8).
//!
//! An Ayu program meets the outside world only through its capability
//! imports, and its threads share nothing mutable except through channels,
//! whose state changes only under each channel's lock (§8.3). So a run is
//! determined by:
//!
//! - what each capability import returned, per thread: the results of `Net`
//!   calls (in order, for each thread);
//! - for each channel, the order in which threads took its lock;
//! - the order of output lines, which threads may print concurrently.
//!
//! A recording holds exactly that, plus the module itself. Replaying runs the
//! module on real threads, in parallel, but makes every thread take each
//! channel's lock and print in its recorded turn, and answers capability
//! calls from the recording without touching the network. Every observation
//! a thread makes is then the one it made when recorded, and so is
//! everything it does. Threads are named by their place in the spawn tree
//! (`0`, `0.1`, `0.1.2`, ...), and channels by their creator and number
//! (`0.1#3`), which are the same in both runs; addresses and OS thread ids
//! need not be.
//!
//! Compared with recording a whole process (rr), nothing inside the program
//! is recorded, the threads stay parallel, and a recording made on one
//! machine replays on any other.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The message that ends a replay whose recording was cut short (a server
/// stopped with ^C): the program wanted more than was recorded.
pub const END: &str = "the replay reached the end of the recording";

/// How long a replay waits without any progress before it calls the run
/// diverged from the recording.
const STALL: Duration = Duration::from_secs(5);

/// What a recording starts with: the module and the call to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub wasm: Vec<u8>,
    pub entry: String,
    pub args: Vec<i64>,
}

/// One capability call's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub ret: i64,
    /// Bytes the call wrote into the program's memory (`read`).
    pub bytes: Vec<u8>,
    pub error: Option<String>,
}

/// A recorder, or a recording being replayed.
pub struct Replay {
    mode: Mode,
    /// Channel addresses -> channel names, in this run.
    chans: Mutex<HashMap<u32, String>>,
    /// Events written or consumed, to report and to notice a stalled replay.
    events: AtomicU64,
}

impl std::fmt::Debug for Replay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mode = if self.is_replay() { "replay" } else { "record" };
        f.debug_struct("Replay")
            .field("mode", &mode)
            .finish_non_exhaustive()
    }
}

enum Mode {
    Record(Mutex<std::fs::File>),
    Replay(Playback),
}

struct Playback {
    state: Mutex<Script>,
    turn: Condvar,
    /// The recording ended normally (rather than being cut short).
    complete: bool,
}

/// What remains to be replayed.
#[derive(Default)]
struct Script {
    /// Channel name -> threads, in the order they took its lock.
    locks: HashMap<String, VecDeque<String>>,
    /// Lines printed: (thread, text), in order.
    output: VecDeque<(String, String)>,
    /// Thread -> its capability calls: (name, outcome), in order.
    calls: HashMap<String, VecDeque<(String, Outcome)>>,
}

/// Whose turn it is at a point of the replay.
enum Turn {
    Mine,
    Other,
    /// Nothing more was recorded here.
    Over,
}

impl Replay {
    /// Starts recording to `path`.
    pub fn record(path: &Path, header: &Header) -> std::io::Result<Replay> {
        let mut file = std::fs::File::create(path)?;
        let args: Vec<String> = header.args.iter().map(i64::to_string).collect();
        write!(
            file,
            "ayu-recording 1\nentry {} {}\nmodule {}\n",
            header.entry,
            args.join(" "),
            hex(&header.wasm)
        )?;
        Ok(Replay {
            mode: Mode::Record(Mutex::new(file)),
            chans: Mutex::default(),
            events: AtomicU64::new(0),
        })
    }

    /// Opens a recording for replay.
    pub fn load(path: &Path) -> Result<(Replay, Header), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bad = |n: usize, why: &str| format!("{}:{}: {why}", path.display(), n + 1);
        let mut lines = text.lines().enumerate();
        if lines.next().map(|(_, l)| l) != Some("ayu-recording 1") {
            return Err(bad(0, "not an Ayu recording (made by `ayu run --record`)"));
        }
        let mut header = Header {
            wasm: Vec::new(),
            entry: String::new(),
            args: Vec::new(),
        };
        let mut script = Script::default();
        let mut complete = false;
        for (n, line) in lines {
            let mut f = line.split(' ');
            let tag = f.next().unwrap_or_default();
            let mut field = || f.next().ok_or_else(|| bad(n, "a field is missing"));
            match tag {
                "entry" => {
                    header.entry = field()?.to_string();
                    for a in f.by_ref().filter(|a| !a.is_empty()) {
                        header
                            .args
                            .push(a.parse().map_err(|_| bad(n, "bad argument"))?);
                    }
                }
                "module" => header.wasm = unhex(field()?).ok_or_else(|| bad(n, "bad module"))?,
                "L" => {
                    let chan = field()?.to_string();
                    let thread = field()?.to_string();
                    script.locks.entry(chan).or_default().push_back(thread);
                }
                "O" => {
                    let thread = field()?.to_string();
                    let text = unhex(field()?).ok_or_else(|| bad(n, "bad output"))?;
                    let text = String::from_utf8(text).map_err(|_| bad(n, "bad output"))?;
                    script.output.push_back((thread, text));
                }
                "N" => {
                    let thread = field()?.to_string();
                    let call = field()?.to_string();
                    let ret = field()?.parse().map_err(|_| bad(n, "bad result"))?;
                    let bytes = unhex(field()?).ok_or_else(|| bad(n, "bad bytes"))?;
                    let error = match field()? {
                        "-" => None,
                        e => Some(
                            String::from_utf8(unhex(e).ok_or_else(|| bad(n, "bad error"))?)
                                .map_err(|_| bad(n, "bad error"))?,
                        ),
                    };
                    let outcome = Outcome { ret, bytes, error };
                    script
                        .calls
                        .entry(thread)
                        .or_default()
                        .push_back((call, outcome));
                }
                "E" => complete = true,
                "" => {}
                _ => return Err(bad(n, "unknown event")),
            }
        }
        if header.wasm.is_empty() || header.entry.is_empty() {
            return Err(bad(0, "the recording has no module"));
        }
        let replay = Replay {
            mode: Mode::Replay(Playback {
                state: Mutex::new(script),
                turn: Condvar::new(),
                complete,
            }),
            chans: Mutex::default(),
            events: AtomicU64::new(0),
        };
        Ok((replay, header))
    }

    pub fn is_replay(&self) -> bool {
        matches!(self.mode, Mode::Replay(_))
    }

    /// Events written (recording) or replayed so far.
    pub fn events(&self) -> u64 {
        self.events.load(Ordering::SeqCst)
    }

    /// Ends a recording: the program ran to its end.
    pub fn finish(&self) {
        if let Mode::Record(file) = &self.mode {
            let _ = file.lock().unwrap().write_all(b"E\n");
        }
    }

    /// Events left unreplayed: output lines, lock turns and calls.
    pub fn left(&self) -> usize {
        match &self.mode {
            Mode::Record(_) => 0,
            Mode::Replay(p) => {
                let s = p.state.lock().unwrap();
                s.output.len()
                    + s.locks.values().map(VecDeque::len).sum::<usize>()
                    + s.calls.values().map(VecDeque::len).sum::<usize>()
            }
        }
    }

    /// Whether the recording ended normally rather than being cut short.
    pub fn complete(&self) -> bool {
        match &self.mode {
            Mode::Record(_) => true,
            Mode::Replay(p) => p.complete,
        }
    }

    fn write(&self, line: &str) {
        if let Mode::Record(file) = &self.mode {
            // One write per event, so a recording cut short by ^C keeps
            // everything up to that point.
            let _ = file.lock().unwrap().write_all(line.as_bytes());
            self.events.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The channel made at `addr` by `thread`, its `n`-th.
    pub fn chan(&self, addr: u32, thread: &str, n: u32) {
        self.chans
            .lock()
            .unwrap()
            .insert(addr, format!("{thread}#{n}"));
    }

    fn chan_name(&self, addr: u32) -> String {
        self.chans
            .lock()
            .unwrap()
            .get(&addr)
            .cloned()
            .unwrap_or_else(|| format!("@{addr}"))
    }

    /// Before `thread` takes the lock of the channel at `addr`: in a replay,
    /// waits for its recorded turn.
    pub fn lock(&self, addr: u32, thread: &str, stopping: &dyn Fn() -> bool) -> Result<(), String> {
        let Mode::Replay(p) = &self.mode else {
            return Ok(());
        };
        let name = self.chan_name(addr);
        let what = || format!("its turn at the lock of channel {name}");
        self.wait(p, thread, stopping, &what, |s| {
            match s.locks.get(&name).and_then(|q| q.front()) {
                Some(t) if t == thread => Turn::Mine,
                Some(_) => Turn::Other,
                None => Turn::Over,
            }
        })
        .map(drop)
    }

    /// Once `thread` holds the lock of the channel at `addr`.
    pub fn locked(&self, addr: u32, thread: &str) {
        let name = self.chan_name(addr);
        match &self.mode {
            Mode::Record(_) => self.write(&format!("L {name} {thread}\n")),
            Mode::Replay(p) => {
                if let Some(q) = p.state.lock().unwrap().locks.get_mut(&name) {
                    q.pop_front();
                }
                self.events.fetch_add(1, Ordering::SeqCst);
                p.turn.notify_all();
            }
        }
    }

    /// `thread` prints `text` with `emit`: recording, notes it in the same
    /// step, so the recorded order is the order of the output; replaying,
    /// waits for its turn and checks that it prints what it printed then.
    pub fn print(
        &self,
        thread: &str,
        text: &str,
        stopping: &dyn Fn() -> bool,
        emit: impl FnOnce(),
    ) -> Result<(), String> {
        let p = match &self.mode {
            Mode::Record(file) => {
                let mut file = file.lock().unwrap();
                let _ = file.write_all(format!("O {thread} {}\n", hex(text.as_bytes())).as_bytes());
                emit();
                self.events.fetch_add(1, Ordering::SeqCst);
                return Ok(());
            }
            Mode::Replay(p) => p,
        };
        let what = || "its turn to print".to_string();
        let mut s = self.wait(p, thread, stopping, &what, |s| match s.output.front() {
            Some((t, _)) if t == thread => Turn::Mine,
            Some(_) => Turn::Other,
            None => Turn::Over,
        })?;
        let (_, recorded) = s.output.pop_front().expect("its turn");
        if recorded != text {
            return Err(format!(
                "the replay diverged from the recording: thread {thread} printed {text:?}, but the recording has {recorded:?}"
            ));
        }
        emit();
        drop(s);
        self.events.fetch_add(1, Ordering::SeqCst);
        p.turn.notify_all();
        Ok(())
    }

    /// A capability call `call` by `thread`: recording, makes it with `real`
    /// and writes the outcome; replaying, returns the recorded outcome.
    pub fn call(
        &self,
        thread: &str,
        call: &str,
        stopping: &dyn Fn() -> bool,
        real: impl FnOnce() -> Outcome,
    ) -> Result<Outcome, String> {
        let p = match &self.mode {
            Mode::Record(_) => {
                let o = real();
                let error = o
                    .error
                    .as_ref()
                    .map_or("-".to_string(), |e| hex(e.as_bytes()));
                self.write(&format!(
                    "N {thread} {call} {} {} {error}\n",
                    o.ret,
                    hex(&o.bytes)
                ));
                return Ok(o);
            }
            Mode::Replay(p) => p,
        };
        let what = || format!("the result of {call}");
        let mut s = self.wait(p, thread, stopping, &what, |s| {
            match s.calls.get(thread).and_then(|q| q.front()) {
                Some(_) => Turn::Mine,
                None => Turn::Over,
            }
        })?;
        let (recorded, outcome) = s
            .calls
            .get_mut(thread)
            .and_then(|q| q.pop_front())
            .expect("its turn");
        if recorded != call {
            return Err(format!(
                "the replay diverged from the recording: thread {thread} called {call}, but the recording has {recorded}"
            ));
        }
        drop(s);
        self.events.fetch_add(1, Ordering::SeqCst);
        p.turn.notify_all();
        Ok(outcome)
    }

    /// Waits until `turn` says it is `thread`'s turn, and returns the script.
    ///
    /// Where nothing more was recorded, the main thread ends the replay
    /// ([`END`]); other threads wait for the run to stop, as they were
    /// stopped there when the recording ended. A replay that makes no
    /// progress for [`STALL`] has diverged.
    fn wait<'a>(
        &self,
        p: &'a Playback,
        thread: &str,
        stopping: &dyn Fn() -> bool,
        what: &dyn Fn() -> String,
        turn: impl Fn(&Script) -> Turn,
    ) -> Result<MutexGuard<'a, Script>, String> {
        let mut s = p.state.lock().unwrap();
        let mut seen = self.events();
        let mut since = Instant::now();
        loop {
            match turn(&s) {
                Turn::Mine => return Ok(s),
                Turn::Over if thread == "0" => {
                    return Err(if p.complete {
                        format!(
                            "the replay diverged from the recording: the main thread waits for {}, which the recording does not have",
                            what()
                        )
                    } else {
                        END.to_string()
                    });
                }
                Turn::Other | Turn::Over => {}
            }
            if stopping() {
                return Err("stopped because the run ended".to_string());
            }
            s = p.turn.wait_timeout(s, Duration::from_millis(50)).unwrap().0;
            let now = self.events();
            if now != seen {
                (seen, since) = (now, Instant::now());
            } else if since.elapsed() > STALL && matches!(turn(&s), Turn::Other) {
                return Err(format!(
                    "the replay diverged from the recording: thread {thread} waited {}s for {}",
                    STALL.as_secs(),
                    what()
                ));
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2 + 1);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    if s.is_empty() {
        s.push('-');
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s == "-" {
        return Some(Vec::new());
    }
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_round_trip() {
        let dir = std::env::temp_dir().join(format!("ayu-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.ayurec");
        let header = Header {
            wasm: b"\0asm".to_vec(),
            entry: "main".into(),
            args: vec![3, -4],
        };
        let r = Replay::record(&path, &header).unwrap();
        let never = || false;
        r.chan(64, "0", 1);
        r.locked(64, "0.1");
        r.print("0", "hi there", &never, || ()).unwrap();
        let got = r
            .call("0.1", "read", &never, || Outcome {
                ret: 3,
                bytes: b"abc".to_vec(),
                error: None,
            })
            .unwrap();
        assert_eq!(got.ret, 3);
        r.call("0", "listen", &never, || Outcome {
            error: Some("in use".into()),
            ..Outcome::default()
        })
        .unwrap();
        r.finish();
        let (p, h) = Replay::load(&path).unwrap();
        assert_eq!(h, header);
        assert!(p.complete());
        assert_eq!(p.left(), 4);
        // A replayed thread gets the recorded outcome, without the real call.
        let o = p.call("0.1", "read", &never, || unreachable!()).unwrap();
        assert_eq!(o.bytes, b"abc");
        let o = p.call("0", "listen", &never, || unreachable!()).unwrap();
        assert_eq!(o.error.as_deref(), Some("in use"));
        p.chan(128, "0", 1);
        p.lock(128, "0.1", &never).unwrap();
        p.locked(128, "0.1");
        assert!(
            p.print("0", "something else", &never, || ())
                .unwrap_err()
                .contains("diverged")
        );
        assert_eq!(p.left(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
