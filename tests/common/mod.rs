// What the end-to-end tests share: compiling and running a program, and the
// programs and servers more than one test uses. Each tests/e2e_*.rs has
// `mod common;`, and uses only some of it.
#![allow(dead_code, unused_imports)]

pub use ayu::{compile, runtime::run};
pub use greent_wasmtime::wasmtime;

pub fn wasm(src: &str) -> Vec<u8> {
    let wasm = by_named_compiler(src, &["--trace"])
        .unwrap_or_else(|| compile(src).unwrap_or_else(|e| panic!("compile error: {e}")));
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

/// The module of `src` with its tests, as `ayu test` makes it.
pub fn tests_wasm(src: &str) -> Vec<u8> {
    by_named_compiler(src, &["--tests", "--trace"])
        .unwrap_or_else(|| ayu::compile_tests(src).unwrap_or_else(|e| panic!("compile error: {e}")))
}

/// The module of `src` by the compiler that `TEST_AYU_COMPILER` names, if it
/// does: the one written in Ayu, as a program of its own (`ayu build
/// selfhost/codegen --exe -o <file>`). So every test that makes its module
/// with [`wasm`] can be run with it, and those of that compiler do not build it
/// for each module.
fn by_named_compiler(src: &str, options: &[&str]) -> Option<Vec<u8>> {
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let compiler = std::env::var_os("TEST_AYU_COMPILER")?;
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut command = std::process::Command::new(compiler);
    command.args(options);
    Some(module_by(&mut command, &format!("named-{n}"), src))
}

/// The module that the code generator written in Ayu makes of `src`.
pub fn by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &[])
}

/// The same with its tests, for `ayu test`.
pub fn tests_by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &["--tests"])
}

/// The module of `src` with its benchmarks, which `selfhost/codegen` makes.
pub fn benches_by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &["--benches"])
}

/// The module of `src` with trace points, which `selfhost/codegen` makes.
pub fn traced_by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &["--trace"])
}

/// The module of `src` with trace points that `ayu build --selfhost` makes:
/// small functions are written in place of their calls.
pub fn deployed_by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &["--trace", "--expand"])
}

/// The module of `src` that a recording is made with (`ayu run --record`),
/// which `selfhost/codegen` makes.
pub fn recorded_by_selfhost(name: &str, src: &str) -> Vec<u8> {
    selfhost_module(name, src, &["--trace", "--record"])
}

/// The module of `src` for a page: smaller, and with `copies`, with the count
/// of what it copies (`ayu build --target web --debug`).
pub fn page_by_selfhost(name: &str, src: &str, copies: bool) -> Vec<u8> {
    let options = ["--compact", "--count-copies"];
    selfhost_module(name, src, &options[..1 + usize::from(copies)])
}

fn selfhost_module(name: &str, src: &str, options: &[&str]) -> Vec<u8> {
    if let Some(made) = by_named_compiler(src, options) {
        return made;
    }
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    command
        .args(["run", "selfhost/codegen", "--"])
        .args(options);
    module_by(&mut command, name, src)
}

/// What `command`, the compiler written in Ayu with its options, makes of
/// `src`: it prints the module's bytes as hex digits.
fn module_by(command: &mut std::process::Command, name: &str, src: &str) -> Vec<u8> {
    let file = std::env::temp_dir().join(format!("ayu-selfhost-{name}-{}.ayu", std::process::id()));
    std::fs::write(&file, src).unwrap();
    let output = command
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(&file).unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(!text.starts_with("error"), "{text}");
    ayu::selfhost::bytes_of(text.trim()).unwrap()
}

pub fn call(src: &str, name: &str, args: &[i64]) -> Option<i64> {
    run(&wasm(src), name, args, false).unwrap().0
}

pub fn printed(src: &str) -> Vec<ayu::runtime::Value> {
    run(&wasm(src), "main", &[], false).unwrap().1.output
}

pub fn compile_err(src: &str) -> String {
    compile(src)
        .expect_err("expected a compile error")
        .to_string()
}

pub fn example(name: &str) -> String {
    std::fs::read_to_string(format!("examples/{name}.ayu")).unwrap()
}

pub fn imports(wasm: &[u8]) -> Vec<(String, String)> {
    wasmparser::Parser::new(0)
        .parse_all(wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ImportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_imports().map(|i| i.unwrap()))
        .map(|i| (i.module.to_string(), i.name.to_string()))
        .collect()
}

pub fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

/// Compiles without trace points.
pub fn wasm_no_trace(src: &str) -> Vec<u8> {
    let wasm = by_named_compiler(src, &[]).unwrap_or_else(|| {
        let program = ayu::check(src).unwrap();
        ayu::generate_with(
            &program,
            ayu::codegen::Options {
                trace: false,
                ..Default::default()
            },
        )
    });
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

// ------------------------------------------------------------- contracts

pub fn run_err(src: &str, name: &str, args: &[i64]) -> String {
    run(&wasm(src), name, args, false)
        .expect_err("expected a runtime failure")
        .to_string()
}

pub const FACT: &str = "
pub fn fact(n: Int) -> Int
  requires n >= 0
  ensures result >= 1
{
  if n == 0 { 1 } else { n * fact(n - 1) }
}
";

// ----------------------------------------------------------------- holes

pub const HOLE: &str = "
fn abs(x: Int) -> Int
  ensures result >= 0
{
  if x < 0 { ?negate } else { x }
}
fn double(x: Int) -> Int = x * 2
fn shout(x: Int) with Stdio { print(x) }
pub fn f(x: Int) -> Int = abs(x)
";

// ----------------------------------------------------------------- tests

pub use ayu::runtime::{TestResult, run_tests, test_names};

pub fn tests(src: &str) -> Vec<TestResult> {
    let wasm = tests_wasm(src);
    wasmparser::validate(&wasm).expect("generated module must validate");
    run_tests(&wasm, "")
}

pub fn check_err(src: &str) -> String {
    match ayu::check_mode(src, ayu::Mode::Test) {
        Ok(_) => panic!("expected a compile error"),
        Err(e) => e.to_string(),
    }
}

pub fn failures(src: &str) -> Vec<(String, String)> {
    tests(src)
        .into_iter()
        .filter_map(|r| r.failure.map(|f| (r.name, f)))
        .collect()
}

// --------------------------------------------------------------- tracing

pub use ayu::runtime::{RunOptions, run_with};
pub use ayu::trace::Span;

/// Runs `name` with tracing on and returns the spans as (name, parent name, error?).
pub fn traced(src: &str, name: &str, args: &[i64]) -> Vec<Span> {
    spans_of(&wasm(src), name, args)
}

/// The spans of a run of `name` in a module with trace points.
pub fn spans_of(wasm: &[u8], name: &str, args: &[i64]) -> Vec<Span> {
    let options = RunOptions {
        trace: true,
        ..RunOptions::default()
    };
    let (host, failure) = match run_with(wasm, name, args, options) {
        Ok((_, host)) => (host, None),
        Err(e) => {
            let f = e.downcast::<ayu::runtime::Failure>().unwrap();
            (f.host, Some(f.message))
        }
    };
    let rec = host.trace.unwrap();
    ayu::trace::all_spans(
        &rec,
        &ayu::runtime::sites(wasm),
        rec.now(),
        failure.as_deref(),
    )
}

pub fn tree(spans: &[Span]) -> Vec<String> {
    spans
        .iter()
        .map(|s| {
            let parent = s.parent.map_or("-", |p| spans[p].name.as_str());
            let error = if s.error.is_some() { " !" } else { "" };
            format!("{} <- {parent}{error}", s.name)
        })
        .collect()
}

pub fn span(name: &str, start: u64, end: u64, parent: Option<usize>) -> Span {
    Span {
        name: name.into(),
        line: 1,
        col: 1,
        start,
        end,
        parent,
        tid: 0,
        error: None,
        client: None,
    }
}

pub const THREADS: &str = "
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
fn pos(n: Int where n > 0) -> Int = n
fn bad(x: Int) -> Int = pos(x)
fn slow(n: Int) -> Int { var i = 0; while i < n { i = i + 1 }; i }
fn id[T](x: T) -> T = x
fn inner(n: Int) -> Int with Spawn { (spawn fib(n)).join().unwrap_or(0) + 1 }
fn flag(b: Bool, u: (), n: Int) -> Bool = b && n > 0
struct Point { x: Int, y: Int }
fn norm(p: Point) -> Int = p.x * p.x + p.y * p.y

pub fn par(n: Int) -> Int with Spawn {
  let a = spawn fib(n)
  let b = spawn fib(n - 1)
  a.join().unwrap_or(0) + b.join().unwrap_or(0)
}
pub fn nested(n: Int) -> Int with Spawn = (spawn inner(n)).join().unwrap_or(0)
pub fn generic() -> Int with Spawn = (spawn id(41)).join().unwrap_or(0) + 1
pub fn values() -> Bool with Spawn = (spawn flag(true, (), 3)).join().unwrap_or(false)
pub fn heap() -> Int with Spawn = (spawn norm(Point { x: 3, y: 4 })).join().unwrap_or(0)
pub fn many() -> Int with Spawn {
  var i = 0
  var total = 0
  while i < 40 {
    total = total + (spawn slow(i)).join().unwrap_or(0)
    i = i + 1
  }
  total
}
pub fn child_fails() -> Int with Spawn = (spawn bad(0)).join().unwrap_or(0)
pub fn unjoined() -> Int with Spawn {
  let t = spawn slow(1000)
  7
}
fn fire() with Spawn { let _ = spawn bad(0) }
pub fn unjoined_fails() -> Int with Spawn { fire(); 1 }
fn start(n: Int) -> Task[Int] with Spawn = spawn slow(n)
fn start_bad() -> Task[Int] with Spawn {
  let t = spawn bad(0)
  t
}
pub fn handed_over() -> Int with Spawn = start(5).join().unwrap_or(0) + start(6).join().unwrap_or(0)
pub fn handed_over_fails() -> Int with Spawn {
  let t = start_bad()
  2
}
pub fn school_value() -> Int with Spawn {
  let a = school {
    let x = spawn slow(3)
    let y = spawn slow(4)
    x.join().unwrap_or(0) + y.join().unwrap_or(0)
  }
  let t = school { spawn slow(9) }
  a + t.join().unwrap_or(0)
}
pub fn school_fails() -> Int with Spawn {
  let a = school {
    spawn bad(0)
    1
  }
  a
}
pub fn many_unjoined(n: Int) -> Int with Spawn {
  var i = 0
  while i < n { spawn slow(i); i = i + 1 }
  n
}
fn said(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"precondition failed at 3:15: 'pos' requires n > 0; the caller passed arguments that break it\" { -1 } else { -2 },
}
pub fn caught(n: Int) -> Int with Spawn = said((spawn bad(n)).try_join())
pub fn caught_twice() -> Int with Spawn {
  let t = spawn bad(0)
  said(t.try_join()) + said(t.try_join())
}
pub fn joined_after_caught() -> Int with Spawn {
  let t = spawn bad(0)
  let _ = t.try_join()
  t.join().unwrap_or(0)
}
pub fn guarded(n: Int) -> Int with Spawn {
  var i = 0
  var failed = 0
  while i < n {
    let t = spawn bad(i % 2)
    spawn slow(i)
    if said(t.try_join()) < 0 { failed = failed + 1 }
    i = i + 1
  }
  failed
}
// Never ends unless a failure stops it: the school throws it at a spawn.
pub fn endless() -> Int with Spawn {
  var i = 0
  while true {
    spawn bad(0)
    i = i + 1
  }
  i
}
pub fn caught_text() -> Result[Int, String] with Spawn = (spawn half(3)).try_join()
fn half(n: Int) -> Int {
  assert(n % 2 == 0)
  n / 2
}
";

// ------------------------------------------------------------ cancellation

pub const CANCEL: &str = r#"
fn said[T](r: Result[Result[T, String], String]) -> String with Stdio = match r {
  Ok(Ok(_)) => "ok",
  Ok(Err(why)) => why,
  Err(why) => "join: ${why}",
}

// Waits for a value that never comes; `?` passes the cancellation on.
fn waiter(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v + 1)
}
pub fn woken() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let t = spawn waiter(ch)
  let _ = sleep(Duration.ms(20)) // long enough for it to be waiting
  t.cancel()
  print(said(t.join()))
}

fn sleeper() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
pub fn woken_from_sleep() with Spawn, Stdio, Clock {
  let t = spawn sleeper()
  let _ = sleep(Duration.ms(20))
  t.cancel()
  print(said(t.join()))
}

// Waits in a `select`, which a cancellation does not interrupt.
fn gated(gate: Chan[Int]) -> Int with Spawn = select { let v = gate.recv() => v }

// The joined task goes on waiting, so the `Err` comes from the cancelled
// task's own `join`. The gate opens only once `join` has given its result,
// so the joined task cannot have ended first.
fn joiner(gate: Chan[Int], out: Chan[String]) with Spawn {
  let t = spawn gated(gate)
  let _ = out.send(match t.join() {
    Ok(n) => "${n}",
    Err(why) => "join: ${why}",
  })
}
pub fn cancelled_joiner() with Spawn, Stdio, Clock {
  let gate: Chan[Int] = chan(1)
  let out: Chan[String] = chan(1)
  let t = spawn joiner(gate, out)
  let _ = sleep(Duration.ms(20))
  t.cancel()
  print(out.recv().unwrap_or("?"))
  let _ = gate.send(1) // lets the joined task end
  let _ = t.join()
}

// A cancellation reaches the tasks a task spawned. The grandchild's send
// still happens: a send that need not wait does not stop.
fn grandchild(ch: Chan[Int], out: Chan[String]) with Spawn {
  let got = match ch.recv() {
    Ok(_) => "value",
    Err(why) => why,
  }
  let _ = out.send(got)
}
fn child(ch: Chan[Int], out: Chan[String], gate: Chan[Int]) -> Int with Spawn {
  spawn grandchild(ch, out)
  gated(gate)
}
pub fn grandchildren() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let out: Chan[String] = chan(1)
  let gate: Chan[Int] = chan(1)
  let t = spawn child(ch, out, gate)
  let _ = sleep(Duration.ms(20))
  t.cancel()
  let _ = gate.send(1)
  let _ = t.join()
  print(out.recv().unwrap_or("nothing"))
}

// A loop with no wait asks `cancelled()` itself.
fn spin() -> Int with Spawn {
  var rounds = 0
  while !cancelled() { rounds = rounds + 1 }
  7
}
pub fn checks() with Spawn, Stdio, Clock {
  let t = spawn spin()
  let _ = sleep(Duration.ms(5))
  t.cancel()
  print(t.join().unwrap_or(0))
}

// Cancelling a task that has ended does nothing.
fn five() -> Int = 5
pub fn ended() with Spawn, Stdio {
  let t = spawn five()
  print(t.join().unwrap_or(0))
  t.cancel()
  print(t.join().unwrap_or(0))
  print(if cancelled() { "main cancelled" } else { "main goes on" })
}

// `for` over a channel ends when the task is cancelled; `try_join` in a
// cancelled task gives `Err("cancelled")`. The joined task waits in a
// `select` until the gate opens, which happens only once `try_join` has
// given its result, so it cannot have ended first.
fn drain(ch: Chan[Int]) -> Int with Spawn {
  var n = 0
  for v in ch { n = n + v }
  -1
}
fn tries(gate: Chan[Int], out: Chan[String]) with Spawn {
  let t = spawn gated(gate)
  let _ = out.send(match t.try_join() {
    Ok(n) => "${n}",
    Err(why) => why,
  })
}
pub fn loops_and_tries() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(0)
  let gate: Chan[Int] = chan(1)
  let out: Chan[String] = chan(1)
  let d = spawn drain(ch)
  let t = spawn tries(gate, out)
  let _ = sleep(Duration.ms(20))
  d.cancel()
  t.cancel()
  print(d.join().unwrap_or(0))
  print(out.recv().unwrap_or("?"))
  let _ = gate.send(1) // lets the joined task end
  let _ = t.join()
}
"#;

/// Stage 3 of cancellation: the `cancelled()` arm of `select`, and school
/// deadlines.
pub const CANCEL_STAGE3: &str = r#"
// Waits in a select with a `cancelled()` arm.
fn picker(ch: Chan[Int]) -> String with Spawn = select {
  let v = ch.recv() => "got ${v}"
  cancelled() => "cancelled"
}

// Is cancelled before it selects: the arm is ready at once.
fn late_picker(ch: Chan[Int]) -> String with Spawn {
  while !cancelled() {}
  picker(ch)
}

// A select without the arm goes on waiting in a cancelled task: it has no
// `Err` to give.
fn plain(ch: Chan[Int]) -> String with Spawn = select {
  let v = ch.recv() => "got ${v}"
}

pub fn select_arms() with Spawn, Stdio, Clock {
  let ch: Chan[Int] = chan(1)
  let t = spawn picker(ch)
  let _ = sleep(Duration.ms(20)) // long enough for it to be waiting
  t.cancel()
  print(t.join().unwrap_or("?"))

  let u = spawn late_picker(ch)
  u.cancel()
  print(u.join().unwrap_or("?"))

  // A ready arm is taken even in a cancelled task, as a `recv` that need
  // not wait completes.
  let _ = ch.send(5)
  let v = spawn late_picker(ch)
  v.cancel()
  print(v.join().unwrap_or("?"))

  let w = spawn plain(ch)
  w.cancel()
  let _ = sleep(Duration.ms(50))
  let _ = ch.send(6) // what it waits for
  print(w.join().unwrap_or("?"))
}

fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
fn fast(n: Int) -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(10))?
  Ok(n)
}
fn stuck(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
// A loop with no wait sees its deadline through `cancelled()`.
fn spin() -> Int with Spawn {
  var n = 0
  while !cancelled() { n = n + 1 }
  7
}
// The tasks a task spawns have its deadline. (Its own `join` or the
// child's `recv` gives the `Err`, whichever sees the deadline first.)
fn parent(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let t = spawn stuck(ch)
  let r = t.join()?
  r
}

pub fn deadlines() with Spawn, Stdio, Clock {
  let start = Instant.now()
  let ch: Chan[Int] = chan(0)
  let (a, b, c, d, e) = school(deadline: Duration.ms(300)) {
    let a = spawn slow()
    let b = spawn fast(2)
    let c = spawn spin()
    let d = spawn stuck(ch)
    let e = spawn parent(ch)
    (a.join(), b.join(), c.join(), d.join(), e.join())
  }
  let ms = start.elapsed().as_ms()
  print("${a}")
  print("${b}")
  print("${c}")
  print("${d}")
  print("${e}")
  print(if ms >= 250 && ms < 20000 { "at the deadline" } else { "after ${ms} ms" })
  // After the block, tasks have no deadline.
  let f = spawn fast(3)
  print("${f.join()}")
}
"#;

/// Stage 2 of cancellation: a task waiting in `accept`, `read` or `write`
/// gives `Err("cancelled")` when it is cancelled.
pub const CANCEL_NET: &str = r#"
fn said[T](r: Result[Result[T, String], String]) -> String = match r {
  Ok(Ok(_)) => "ok",
  Ok(Err(why)) => why,
  Err(why) => "join: ${why}",
}

fn acceptor(l: Listener) -> Result[Int, String] with Net {
  let c = l.accept()?
  c.close()
  Ok(1)
}

fn reader(c: Conn) -> Result[String, String] with Net {
  let text = c.read()?
  Ok(text)
}

fn bytes_reader(c: Conn) -> Result[Int, String] with Net {
  let b = c.read_bytes()?
  Ok(b.len())
}

// Writes until the peer, which reads nothing, stops taking bytes.
fn writer(c: Conn) -> Result[Int, String] with Net {
  var chunk = "x"
  while chunk.len() < 65536 { chunk = chunk + chunk }
  var n = 0
  while true {
    c.write(chunk)?
    n = n + 1
  }
  Ok(n)
}

fn waited(start: Instant) -> String with Clock {
  let ms = start.elapsed().as_ms()
  if ms < 2000 { "promptly" } else { "after ${ms} ms" }
}

pub fn accepting() -> Result[(), String] with Net, Spawn, Clock, Stdio {
  let l = listen(0)?
  let t = spawn acceptor(l)
  let _ = sleep(Duration.ms(50)) // long enough for it to be waiting
  let start = Instant.now()
  t.cancel()
  print(said(t.join()))
  print(waited(start))
  print(if l.is_open() { "still open" } else { "closed" })
  l.close()
  Ok(())
}

// The test's client connects three times and sends nothing.
pub fn reading(port: Int) -> Result[(), String] with Net, Spawn, Clock, Stdio {
  let l = listen(port)?
  let a = l.accept()?
  let b = l.accept()?
  let c = l.accept()?
  let ta = spawn reader(a)
  let tb = spawn bytes_reader(b)
  let tc = spawn writer(c)
  let _ = sleep(Duration.ms(100))
  let start = Instant.now()
  ta.cancel()
  tb.cancel()
  tc.cancel()
  // Each join is timed, so that a slow one says which wait it was.
  print(said(ta.join()))
  print("read ${waited(start)}")
  print(said(tb.join()))
  print("read_bytes ${waited(start)}")
  print(said(tc.join()))
  print("write ${waited(start)}")
  l.close()
  Ok(())
}
"#;

pub const CHANNELS: &str = "
fn produce(out: Chan[Int], from: Int, n: Int) with Spawn {
  var i = 0
  while i < n { let _ = out.send(from + i); i = i + 1 }
}
fn consume(input: Chan[Int], n: Int, done: Chan[Int]) -> Result[(), String] with Spawn {
  var total = 0
  var i = 0
  while i < n { total = total + input.recv()?; i = i + 1 }
  done.send(total)
}
pub fn fan(cap: Int) -> Int with Spawn {
  let c = chan(cap)
  let done = chan(cap)
  spawn produce(c, 0, 1000)
  spawn produce(c, 1000, 1000)
  spawn produce(c, 2000, 1000)
  spawn consume(c, 1500, done)
  spawn consume(c, 1500, done)
  done.recv().unwrap_or(0) + done.recv().unwrap_or(0)
}
struct P { x: Int, y: Int }
pub fn values() -> Int with Spawn {
  let ints = chan(1)
  let structs = chan(1)
  let bools = chan(1)
  let units = chan(1)
  let chans = chan(1)
  let _ = structs.send(P { x: 3, y: 4 })
  let _ = bools.send(true)
  let _ = units.send(())
  let _ = chans.send(ints)
  let _ = ints.send(5)
  let p = structs.recv().unwrap_or(P { x: 0, y: 0 })
  let _ = units.recv()
  if bools.recv().unwrap_or(false) { p.x * 100 + p.y * 10 + chans.recv().unwrap_or(ints).recv().unwrap_or(0) } else { 0 }
}
pub fn bad_capacity(n: Int) -> Int with Spawn {
  let c = chan(n)
  let _ = c.send(1)
  c.recv().unwrap_or(0)
}
";

// ------------------------------------------------- deterministic scheduler

pub const SCHEDULED: &str = r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }
fn produce(out: Chan[Int], from: Int, n: Int) with Spawn {
  var i = 0
  while i < n { let _ = out.send(from + i); i = i + 1 }
}
test "order of two senders" with Spawn {
  let c = chan(2)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  let first = c.recv().unwrap_or(0)
  let second = c.recv().unwrap_or(0)
  assert_eq(first * 10 + second, 12)
}
test "deadlock" with Spawn {
  let c = chan(0)
  let d = chan(0)
  spawn send_one(c, 1)
  assert_eq(d.recv(), Ok(1))
}
test "interleaving" with Spawn, Stdio {
  let c = chan(3)
  spawn produce(c, 100, 10)
  spawn produce(c, 200, 10)
  var i = 0
  while i < 20 { print(c.recv().unwrap_or(0)); i = i + 1 }
}
"#;

pub fn scheduled(filter: &str, seed: u64, explore: u64) -> TestResult {
    let wasm = tests_wasm(SCHEDULED);
    let mut results = ayu::runtime::run_tests_with(
        &wasm,
        filter,
        ayu::runtime::TestOptions {
            seed,
            explore,
            ..Default::default()
        },
    );
    assert_eq!(results.len(), 1);
    results.remove(0)
}

pub fn systematic(filter: &str, preemptions: u32) -> TestResult {
    let wasm = tests_wasm(SCHEDULED);
    let mut results = ayu::runtime::run_tests_with(
        &wasm,
        filter,
        ayu::runtime::TestOptions {
            preemptions: Some(preemptions),
            ..Default::default()
        },
    );
    assert_eq!(results.len(), 1);
    results.remove(0)
}

// ------------------------------------------------------------------ strings

pub const STRINGS: &str = r#"
struct Point { x: Int, y: Int }
fn show(p: Point) -> String = "(${p.x}, ${p.y})"
fn greet(name: String) -> String { "hello, " + name + "!" }
pub fn main() with Stdio {
  print("plain")
  print(greet("ayu"))
  print(show(Point { x: 3, y: -42 }))
  let n = 9223372036854775807
  print("max ${n} min ${-n - 1} zero ${0}")
  print("${1 < 2} {\"a\": 1} $5 \${x} ${ Point { x: 1, y: 2 }.y }")
  print("héllo".len())
  print(42.to_string() + false.to_string())
  print(if greet("a") == "hello, a!" { 1 } else { 0 })
  print(if "ab" != "ab" { 1 } else { 0 })
  print("")
  print("nested ${"in" + "ner"} ${show(Point { x: 0, y: 0 })}")
}
"#;

// ------------------------------------------------------- reference counting

/// Runs `func(n)` and returns the result and the memory size in pages.
pub fn run_and_measure(wasm: &[u8], func: &str, n: i64) -> (i64, u64) {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    // Trace imports are never called unless tracing is on.
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let result = f.call(&mut store, n).unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    (result, memory.size(&store))
}

// ------------------------------------------------------------------ net

/// The thread a program serves in, which [`serving`] starts.
pub type Serving = std::thread::JoinHandle<anyhow::Result<(Option<i64>, ayu::runtime::Host)>>;

/// Runs `name` of `wasm` with `args` in a thread of its own, and returns
/// the port its first listener got, with the thread. The program is given
/// port 0 and the system chooses: a port found free here and then handed to
/// the program could be taken in between by another test's server (several
/// suites run at once on one machine), and the client would reach that one.
pub fn serving(wasm: Vec<u8>, name: &'static str, args: Vec<i64>) -> (u16, Serving) {
    let (tx, rx) = std::sync::mpsc::channel();
    let options = ayu::runtime::RunOptions {
        listening: Some(ayu::runtime::Listening(std::sync::Arc::new(move |port| {
            let _ = tx.send(port);
        }))),
        ..Default::default()
    };
    let server = std::thread::spawn(move || ayu::runtime::run_with(&wasm, name, &args, options));
    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(port) => (port, server),
        Err(_) if server.is_finished() => {
            panic!(
                "the program ended before it listened: {:?}",
                server.join().unwrap().map(|(r, _)| r)
            )
        }
        Err(e) => panic!("the program did not listen: {e}"),
    }
}

/// The instructions `func(n)` runs, counted with Wasmtime's fuel.
pub fn work(wasm: &[u8], func: &str, n: i64) -> u64 {
    let mut config = wasmtime::Config::new();
    config.consume_fuel(true);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    store.set_fuel(u64::MAX).unwrap();
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let before = store.get_fuel().unwrap();
    f.call(&mut store, n).unwrap();
    before - store.get_fuel().unwrap()
}

/// Asserts that the work of `func(n)` grows in proportion to `n`: four
/// times the input takes about four times the instructions (sixteen if
/// each round copied what the rounds before built).
pub fn assert_linear(wasm: &[u8], func: &str, n: i64) {
    let (small, large) = (work(wasm, func, n), work(wasm, func, 4 * n));
    assert!(
        large < 6 * small,
        "{func}: {n} -> {small} instructions, {} -> {large}",
        4 * n
    );
}

/// Loads a program from disk, as `ayu run` does; errors name their file.
pub fn load(path: &std::path::Path, mode: ayu::Mode) -> Result<ayu::typeck::TProgram, String> {
    let mut files = Vec::new();
    ayu::check_path(path, mode, &mut files).map_err(|e| ayu::package::describe(&files, &e))
}

/// Runs `ayu` with `args`; returns (success, stdout, stderr).
pub fn ayu_cli(args: &[&str]) -> (bool, String, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

pub fn lines(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

/// A trait with type parameters (`Hole[P]`), the base of the generic traits
/// tests below.
pub const GENERIC_TRAITS: &str = r#"
struct Part { text: String }
struct Html { tag: String }

trait Hole[P] {
  fn hole(self) -> P
  fn twice(self) -> List[P] = [self.hole(), self.hole()].to_list()
}

impl Hole[Part] for Int { fn hole(self) -> Part = Part { text: "p${self}" } }
impl Hole[Html] for Int { fn hole(self) -> Html = Html { tag: "<${self}>" } }
impl[T: Show] Hole[Part] for List[T] {
  fn hole(self) -> Part = Part { text: self.map(fn(x: T) -> String { "${x}" }).join("+") }
}

fn as_part[H: Hole[Part]](x: H) -> Part = x.hole()
fn as_html[H: Hole[Html]](x: H) -> Html = x.hole()
"#;

/// A small `Sql` made by template literals: its text keeps a `?` for each
/// value, and the values apart; a nested `Sql` is spliced into the text.
/// `Html` is a second template type, whose holes are escaped, for the same
/// `Int` holes.
pub const TEMPLATES: &str = r#"
enum Part {
  Text(String)
  Value(Int)
  Name(String)
}

struct Sql { text: String, values: Array[Int] }

impl Template[Part] for Sql {
  fn from_template(pieces: Array[String], parts: Array[Part]) -> Sql {
    var text = ""
    var values: Array[Int] = []
    for (i, p) in pieces.enumerate() {
      text = text + p
      match parts.get(i) {
        Some(Text(s)) => text = text + s,
        Some(Value(n)) => {
          text = text + "?"
          values = values.push(n)
        },
        Some(Name(s)) => text = text + "'" + s + "'",
        None => {},
      }
    }
    Sql { text: text, values: values }
  }
}

impl Hole[Part] for Int { fn hole(self) -> Part = Value(self) }
impl Hole[Part] for String { fn hole(self) -> Part = Name(self) }
impl Hole[Part] for Sql { fn hole(self) -> Part = Text(self.text) }

fn render(q: Sql) -> String = "${q.text} ${q.values}"

struct Esc { s: String }
struct Html { s: String }

impl Template[Esc] for Html {
  fn from_template(pieces: Array[String], parts: Array[Esc]) -> Html =
    Html { s: pieces.zip(parts.push(Esc { s: "" })).map(fn(pair: (String, Esc)) -> String { pair.0 + pair.1.s }).join("") }
}
impl Hole[Esc] for Int { fn hole(self) -> Esc = Esc { s: "<b>${self}</b>" } }
"#;

// ------------------------------------------------------------------ logs

pub const LOGS: &str = r#"
struct User { id: Int, email: PII[String] }

fn sign_in(user: User, ip: String) with Log {
  log_debug(t"checking ${user.id}")
  log_info(t"user ${user.id} <${user.email}> signed in from ${ip} {not a hole} ${user.id + 1} ${[1, 2].to_list()}")
  log_warn(t"slow: ${1.5} ${Some(true)} ${'x'} \"q\"")
  log_error(t"failed for ${ip}${ip}")
}

pub fn main() with Log, Stdio {
  print("before")
  sign_in(User { id: 42, email: PII.new("ann@example.com") }, "10.0.0.1")
  print("after")
}
"#;

/// Runs `src` with `ayu run` and the environment `env`: its standard output
/// and error.
pub fn run_logs(name: &str, src: &str, args: &[&str], env: &[(&str, &str)]) -> (String, String) {
    let dir = std::env::temp_dir().join(format!("ayu-logs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("main.ayu");
    std::fs::write(&file, src).unwrap();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.arg("run")
        .arg(&file)
        .args(args)
        .current_dir(&dir)
        .env("AYU_NO_CACHE", "1")
        .env_remove("AYU_LOG_LEVEL")
        .env_remove("AYU_LOG_FORMAT")
        .env_remove("OTEL_SERVICE_NAME")
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A log line without its time, which changes: `{"level":...`.
pub fn timeless(line: &str) -> String {
    let rest = line
        .strip_prefix("{\"time\":\"")
        .unwrap_or_else(|| panic!("not a log line: {line}"));
    let (time, rest) = rest.split_once("\",").unwrap();
    assert!(
        time.len() == 24 && time.ends_with('Z') && time.as_bytes()[10] == b'T',
        "{time}"
    );
    format!("{{{rest}")
}

/// How many functions of the module are named `name`.
pub fn functions_named(wasm: &[u8], name: &str) -> usize {
    let mut count = 0;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(section)) = payload
            && let wasmparser::KnownCustom::Name(names) = section.as_known()
        {
            for part in names.into_iter().flatten() {
                if let wasmparser::Name::Function(map) = part {
                    count += map.into_iter().flatten().filter(|n| n.name == name).count();
                }
            }
        }
    }
    count
}

/// `GET path` on localhost's `port`: the status and the body, or `None` if
/// nothing listens there.
pub fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    use std::io::{Read, Write};
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        conn,
        "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = String::new();
    conn.read_to_string(&mut response).ok()?;
    let status = response.get(9..12)?.parse().ok()?;
    let body = response.split_once("\r\n\r\n")?.1.to_string();
    Some((status, body))
}

/// A process a test started, its stderr read as it comes.
///
/// The servers the tests start listen on port 0, and `ayu run` says on stderr
/// which port the system gave them (`listening on 127.0.0.1:N`, and
/// `the admin server listens on port N` with `AYU_ADMIN_PORT=0`):
/// [`Spawned::port`] and [`Spawned::admin_port`] wait for those lines. So no
/// port is chosen before its server holds it, and tests running at the same
/// time, in other worktrees too, never share one.
///
/// Dropping it kills the process (SIGKILL, which a server stuck in a
/// handler cannot put off) and waits for it, so a test that fails or panics
/// leaves no server behind. `ayu run` starts no processes of its own (tasks
/// are threads), so there are no grandchildren to kill; the child stays in
/// the test's process group, so that ^C on `cargo test` stops it too.
pub struct Spawned {
    pub child: Option<std::process::Child>,
    /// What the process wrote to stderr so far, if it was piped.
    pub stderr: std::sync::Arc<std::sync::Mutex<String>>,
    pub reader: Option<std::thread::JoinHandle<()>>,
    /// The ports it reported: `(admin, port)`.
    pub ports: std::sync::mpsc::Receiver<(bool, u16)>,
    /// Those reported, not yet asked for.
    pub pending: Vec<(bool, u16)>,
}

impl Spawned {
    pub fn new(cmd: &mut std::process::Command) -> Spawned {
        let mut child = cmd.spawn().unwrap();
        let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let (tx, ports) = std::sync::mpsc::channel();
        let reader = child.stderr.take().map(|pipe| {
            let stderr = stderr.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                let mut pipe = std::io::BufReader::new(pipe);
                let mut line = Vec::new();
                while pipe.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                    let text = String::from_utf8_lossy(&line).into_owned();
                    if let Some(port) = reported_port(&text, "listening on ", ':') {
                        let _ = tx.send((false, port));
                    }
                    if let Some(port) = reported_port(&text, "the admin server listens on ", ' ') {
                        let _ = tx.send((true, port));
                    }
                    stderr.lock().unwrap().push_str(&text);
                    line.clear();
                }
            })
        });
        Spawned {
            child: Some(child),
            stderr,
            reader,
            ports,
            pending: Vec::new(),
        }
    }

    /// The port the program listens on: the next one it reported.
    pub fn port(&mut self) -> u16 {
        self.reported(false)
    }

    /// The admin server's port (`AYU_ADMIN_PORT=0`).
    pub fn admin_port(&mut self) -> u16 {
        self.reported(true)
    }

    pub fn reported(&mut self, admin: bool) -> u16 {
        if let Some(i) = self.pending.iter().position(|p| p.0 == admin) {
            return self.pending.remove(i).1;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.ports.recv_timeout(left) {
                Ok((a, port)) if a == admin => return port,
                Ok(other) => self.pending.push(other),
                Err(why) => panic!(
                    "the server reported no port ({why}); its stderr:\n{}",
                    self.stderr.lock().unwrap()
                ),
            }
        }
    }

    /// Waits for the process to exit, and collects the rest of its output.
    pub fn wait_with_output(mut self) -> std::io::Result<std::process::Output> {
        let mut out = self.child.take().unwrap().wait_with_output()?;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        out.stderr = std::mem::take(&mut *self.stderr.lock().unwrap()).into_bytes();
        Ok(out)
    }
}

/// The port in a line `ayu run` writes when the system chose it: the number
/// after the last `sep` following `prefix`.
pub fn reported_port(line: &str, prefix: &str, sep: char) -> Option<u16> {
    let rest = line.strip_prefix(prefix)?;
    let rest = rest.split(" (").next()?;
    rest.rsplit(sep).next()?.trim().parse().ok()
}

impl std::ops::Deref for Spawned {
    type Target = std::process::Child;
    fn deref(&self) -> &std::process::Child {
        self.child.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for Spawned {
    fn deref_mut(&mut self) -> &mut std::process::Child {
        self.child.as_mut().unwrap()
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Not if it was waited for: its pid may be another's now.
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// A connection to `port` of 127.0.0.1, where a server listens.
pub fn connect(port: u16) -> std::net::TcpStream {
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap()
}

/// `ayu run` on `file`, with stdout and stderr piped and without the
/// variables of SPEC §12.9 that the test's environment may have set.
pub fn ayu_run(file: &std::path::Path) -> std::process::Command {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.args(["run", file.to_str().unwrap()])
        .env_remove("AYU_ADMIN_PORT")
        .env_remove("AYU_DRAIN_MS")
        .env_remove("AYU_GRACE_MS")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Starts `ayu run` on `file` with `env`, and waits until it listens: the
/// process, and the port.
pub fn start_server(file: &std::path::Path, env: &[(&str, &str)]) -> (Spawned, u16) {
    let mut cmd = ayu_run(file);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = Spawned::new(&mut cmd);
    let port = child.port();
    (child, port)
}

/// A server on a port the system chooses.
pub fn hello_server() -> String {
    "import \"std/http\"\n\
     fn hello(req: http.Request) -> http.Response {\n  http.text(200, \"hello\\n\")\n}\n\
     pub fn main() with Net, Spawn, Clock, Stdio {\n  match http.serve(0, hello) {\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }\n}\n"
        .to_string()
}

pub fn readiness_check_decides_readyz(runtime: &str) {
    let dir = std::env::temp_dir().join(format!("ayu-ready-{}-{runtime}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state");
    std::fs::write(&state, "starting").unwrap();
    let server = dir.join("server.ayu");
    std::fs::write(
        &server,
        format!(
            "import \"std/http\"\n\
             fn hello(req: http.Request) -> http.Response {{\n  http.text(200, \"hello\\n\")\n}}\n\
             @health(ready)\n\
             fn ready() -> Result[(), String] with Fs, Clock {{\n  let s = read_file({state:?})?.trim()\n  if s == \"hang\" {{\n    let _ = sleep(Duration.ms(60000))\n  }}\n  assert(s != \"fail\")\n  if s == \"ok\" {{ Ok(()) }} else {{ Err(\"the state is ${{s}}\") }}\n}}\n\
             pub fn main() with Net, Spawn, Clock, Stdio {{\n  match http.serve(0, hello) {{\n    Ok(_) => print(\"stopped cleanly\")\n    Err(e) => print(\"error: \" + e)\n  }}\n}}\n"
        ),
    )
    .unwrap();
    let (mut child, port) = start_server(
        &server,
        &[
            ("AYU_ADMIN_PORT", "0"),
            ("AYU_READY_TIMEOUT_MS", "1000"),
            ("AYU_RUNTIME", runtime),
        ],
    );
    let admin = child.admin_port();
    assert_eq!(
        http_get(admin, "/readyz"),
        Some((503, "not ready: the state is starting\n".into()))
    );
    std::fs::write(&state, "ok").unwrap();
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    // A check that fails is not ready, and the program goes on.
    std::fs::write(&state, "fail").unwrap();
    let (status, body) = http_get(admin, "/readyz").unwrap();
    assert_eq!(status, 503);
    assert!(
        body.starts_with("not ready: the readiness check failed: assertion failed"),
        "{body}"
    );
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    // A check that hangs is not ready within the time limit; liveness is
    // not held up by it.
    std::fs::write(&state, "hang").unwrap();
    let asked = std::time::Instant::now();
    let (status, body) = http_get(admin, "/readyz").unwrap();
    let took = asked.elapsed();
    assert_eq!(status, 503);
    assert!(
        body.starts_with("not ready: the readiness check has not returned after"),
        "{body}"
    );
    assert!(
        took >= std::time::Duration::from_millis(950) && took < std::time::Duration::from_secs(10),
        "{took:?}"
    );
    assert_eq!(http_get(admin, "/livez"), Some((200, "ok\n".into())));
    assert_eq!(http_get(port, "/"), Some((200, "hello\n".into())));
    child.kill().unwrap();
    let _ = child.wait();

    // Under `--record` the check is not run: it would be Ayu code outside
    // the recording. Readiness follows the listener.
    std::fs::write(&state, "starting").unwrap();
    let recording = dir.join("server.ayurec");
    let mut child = Spawned::new(
        ayu_run(&server)
            .arg(format!("--record={}", recording.display()))
            .env("AYU_ADMIN_PORT", "0")
            .stdout(std::process::Stdio::null()),
    );
    let admin = child.admin_port();
    let _ = child.port();
    assert_eq!(http_get(admin, "/readyz"), Some((200, "ok\n".into())));
    child.kill().unwrap();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------- turning tracing on and off

/// The names of the spans, and for each the index of its parent.
pub fn shape(spans: &[Span]) -> Vec<(String, Option<usize>, u32)> {
    spans
        .iter()
        .map(|s| (s.name.clone(), s.parent, s.tid))
        .collect()
}

/// `text` with the count after a repeated frame (` x8178`) replaced by `xN`.
pub fn mask_repeats(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(" x") {
        out.push_str(&rest[..i + 2]);
        rest = &rest[i + 2..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            out.push('N');
            rest = &rest[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// The calls of the function named `callee` inside the loops of the
/// exported function `name`.
pub fn calls_in_loops(wasm: &[u8], name: &str, callee: &str) -> usize {
    use wasmparser::{ExternalKind, Operator, Payload, TypeRef};
    let (mut imports, mut index, mut bodies) = (0, None, Vec::new());
    let mut target = None;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        match payload.unwrap() {
            Payload::ImportSection(r) => {
                for group in r {
                    for import in group.unwrap() {
                        let (_, import) = import.unwrap();
                        imports += matches!(import.ty, TypeRef::Func(_)) as u32;
                    }
                }
            }
            Payload::ExportSection(r) => {
                for export in r {
                    let export = export.unwrap();
                    if export.kind == ExternalKind::Func && export.name == name {
                        index = Some(export.index);
                    }
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for sub in reader {
                        if let Ok(wasmparser::Name::Function(map)) = sub {
                            for naming in map {
                                let naming = naming.unwrap();
                                if naming.name == callee {
                                    target = Some(naming.index);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let target = target.expect("the callee is in the module");
    let body = &bodies[(index.expect("the function is exported") - imports) as usize];
    // For each open block, whether it is a loop.
    let (mut open, mut calls) = (Vec::new(), 0);
    for op in body.get_operators_reader().unwrap() {
        match op.unwrap() {
            Operator::Loop { .. } => open.push(true),
            Operator::Block { .. } | Operator::If { .. } => open.push(false),
            Operator::End => {
                open.pop();
            }
            Operator::Call { function_index } if open.contains(&true) => {
                calls += (function_index == target) as usize;
            }
            _ => {}
        }
    }
    calls
}
