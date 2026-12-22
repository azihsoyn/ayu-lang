// Checks the playground's compiler outside a browser: `node site/playground/test.mjs`,
// after `site/build.sh` (it reads what the build put in site/src/playground).
//
// Every example the site offers to run must compile and run to its end, and
// the ways a program can go wrong must be reported as the page shows them.

import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const built = fileURLToPath(new URL("../src/playground/", import.meta.url));

// The page loads these as modules; so does Node, from a directory that says so.
const dir = mkdtempSync(join(tmpdir(), "ayu-playground-"));
writeFileSync(join(dir, "package.json"), '{"type":"module"}');
for (const name of ["ayu.js", "dom.js", "compiler.js", "runner.js", "threads.js"]) {
  copyFileSync(join(built, name), join(dir, name));
}
const { loadCompiler } = await import(pathToFileURL(join(dir, "compiler.js")));
const runner = await import(pathToFileURL(join(dir, "runner.js")));
const compile = await loadCompiler(readFileSync(join(built, "compiler.wasm")));

/** Compiles and runs `source`, or its tests: what it printed, and how it ended. */
async function play(source, mode = "run") {
  const lines = [];
  const result = await runner.play(compile, source, mode, (line) => lines.push(line));
  return { ...result, lines };
}

const examples = JSON.parse(readFileSync(join(built, "examples.json"), "utf8"));
assert.ok(examples.length > 0, "the site offers no example to run");
for (const { name, source } of examples) {
  const result = await play(source);
  assert.equal(result.status, "ok", `examples/${name}.ayu: ${result.message}`);
  console.log(`ok  examples/${name}.ayu (${result.lines.length} lines)`);
}

const fib = await play(examples.find((e) => e.name === "fib").source);
assert.deepEqual(fib.lines.slice(0, 5), ["0", "1", "1", "2", "3"]);

// Standard error's lines are shown with the others, in order.
const stderr = await play('pub fn main() with Stdio {\n  print(1)\n  eprint("usage: ...")\n  eprint(2)\n}\n');
assert.deepEqual(stderr.lines, ["1", "usage: ...", "2"]);
console.log("ok  eprint");

const mismatch = await play('pub fn main() with Stdio {\n  print(1 + "a")\n}\n');
assert.equal(mismatch.status, "error");
assert.match(mismatch.message, /^2:11: type mismatch/);

const hole = await play(
  "fn abs(x: Int) -> Int\n  ensures result >= 0\n{\n  if x < 0 { ?negate } else { x }\n}\n" +
    "pub fn main() with Stdio {\n  print(abs(3))\n  print(abs(-3))\n}\n",
);
assert.equal(hole.status, "failure");
assert.deepEqual(hole.lines, ["3"]);
assert.match(hole.message, /unfinished hole \?negate in 'abs' at 4:14/);

const contract = await play(
  "fn half(n: Int) -> Int\n  requires n % 2 == 0\n= n / 2\n\npub fn main() with Stdio {\n  print(half(3))\n}\n",
);
assert.equal(contract.status, "failure");
assert.match(contract.message, /precondition failed/);

const sleeps = await play("pub fn main() with Clock {\n  let _ = sleep(Duration.ms(10))\n}\n");
assert.equal(sleeps.status, "error");
assert.match(sleeps.message, /calls sleep,/);

const files = await play('pub fn main() with Fs {\n  let _ = read_file("a.txt")\n}\n');
assert.equal(files.status, "error");
assert.match(files.message, /capability Fs/);

// A page waits for a server only in a job (`browser.run`): a program that calls one is
// refused before it runs.
const client = await play(
  'import "std/http"\n\npub fn main() with Net, Stdio {\n  match http.fetch("http://localhost:8080/") {\n    Ok(res) => print(res.status)\n    Err(e) => print("${e}")\n  }\n}\n',
);
assert.equal(client.status, "error");
assert.match(client.message, /it calls a server and waits, which a page does only in a job/);

const zero = await play("pub fn main() with Stdio {\n  var d = 0\n  print(1 / d)\n}\n");
assert.equal(zero.status, "failure");
assert.match(zero.message, /division by zero at 3:11/);

const overflow = await play(
  "pub fn main() with Stdio {\n  var n = 9223372036854775807\n  print(n.wrapping_add(1))\n  print(n + 1)\n}\n",
);
assert.equal(overflow.status, "failure");
assert.deepEqual(overflow.lines, ["-9223372036854775808"]);
assert.match(overflow.message, /integer overflow in `\+` at 4:11 in 'main'/);

const shift = await play(
  "pub fn main() with Stdio {\n  var n = 63\n  print(1.shift_left(n).bit_and(-1))\n  n = n + 1\n  print(1.shift_left(n))\n}\n",
);
assert.equal(shift.status, "failure");
assert.deepEqual(shift.lines, ["-9223372036854775808"]);
assert.match(shift.message, /shift by 64 out of range in `shift_left` at 5:10 in 'main'/);

const deep = await play(
  "fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }\n\npub fn main() with Stdio {\n  print(deep(100000000))\n}\n",
);
assert.equal(deep.status, "trap");

// Source nested past the parser's limit is an error, and the compiler goes on
// working; nested as deep as the limit allows, it compiles and runs.
const nested = (n) => `pub fn main() with Stdio {\n  print(${"(".repeat(n)}1${")".repeat(n)})\n}\n`;
const tooDeep = await play(nested(300));
assert.equal(tooDeep.status, "error");
assert.match(tooDeep.message, /^2:\d+: nested too deeply: more than 128 levels/);
const atLimit = await play(nested(126));
assert.equal(atLimit.status, "ok", atLimit.message);
assert.deepEqual(atLimit.lines, ["1"]);
const lambdas = await play(
  `fn f(x: Int) -> Int {\n  let _ = ${"fn(a: Int) { ".repeat(126)}x${" + 1".repeat(250)}${" }".repeat(126)}\n  x\n}\n\n` +
    "pub fn main() with Stdio {\n  print(f(1))\n}\n",
);
assert.equal(lambdas.status, "ok", lambdas.message);
const long = await play(`pub fn main() with Stdio {\n  print(1${" + 1".repeat(300)})\n}\n`);
assert.equal(long.status, "error");
assert.match(long.message, /expression nested too deeply: more than 256 levels/);

console.log("ok  errors, failures and traps are reported");

// A log line is printed as JSON, with an error's provenance; `debug` is not.
const logs = await play(
  'fn f() -> Result[Int, String] = Err("no")\n\n' +
    'pub fn main() with Log {\n  log_debug(t"hidden")\n  log_error(t"failed: ${f()}")\n}\n',
);
assert.equal(logs.status, "ok", logs.message);
assert.equal(logs.lines.length, 1, logs.lines.join("\n"));
assert.match(
  logs.lines[0],
  /^\{"time":"[^"]+Z","level":"error","msg":"failed: Err\(no\)","template":"failed: \{arg0\}","arg0":\{"err":"no"\},"err\.trace":\["<text>:1 f"\],"err\.notes":\[\]\}$/,
);
console.log("ok  log lines are printed");

// The playground is a debug run, as `ayu run` is: a log line and a failed
// `assert_eq` show a `Detailed` value's detailed text (SPEC §12.12).
const detailed =
  'struct E derives Eq { message: String, found: String }\n' +
  'impl Show for E { fn to_string(self) -> String = self.message }\n' +
  'impl Detailed for E { fn detailed(self) -> String = "${self.message}: ${self.found}" }\n' +
  'impl Hole[LogValue] for E { fn hole(self) -> LogValue = self.to_string().hole() }\n' +
  'fn e() -> E = E { message: "expected an Int", found: "Ayu" }\n' +
  'pub fn main() with Log {\n  log_error(t"failed: ${e()}")\n}\n' +
  'test "e" {\n  assert_eq(e(), E { message: "m", found: "1" })\n}\n';
const debugLog = await play(detailed);
assert.equal(debugLog.status, "ok", debugLog.message);
assert.match(debugLog.lines[0], /"msg":"failed: expected an Int: Ayu"/);
const debugTest = await play(detailed, "test");
assert.match(debugTest.lines[1], /left = expected an Int: Ayu, right = m: 1/);
console.log("ok  the playground is a debug run");

// The tour: every lesson with a Run button runs, and its tests pass.
const tour = fileURLToPath(new URL("../src/tour/", import.meta.url));
const lessons = readdirSync(tour).filter((name) => name.endsWith(".md")).sort();
assert.ok(lessons.length > 0, "the tour has no lessons");
let runnable = 0;
for (const name of lessons) {
  const page = readFileSync(join(tour, name), "utf8");
  const block = /^```ayu,run\n([\s\S]*?)\n```$/m.exec(page);
  if (!block) {
    console.log(`--  tour/${name}: not run in a page`);
    continue;
  }
  runnable++;
  const ran = await play(block[1]);
  assert.equal(ran.status, "ok", `tour/${name}: ${ran.message}`);
  const tested = await play(block[1], "test");
  assert.equal(tested.status, "ok", `tour/${name}: ${tested.lines.join("\n")}`);
  console.log(`ok  tour/${name} (${tested.lines.at(-1)})`);
}
assert.ok(runnable > 0, "no lesson of the tour runs in a page");

const failing = await play(
  'test "right" {\n  assert_eq(1 + 1, 2)\n}\n\ntest "wrong" {\n  assert_eq(1 + 1, 3)\n}\n',
  "test",
);
assert.equal(failing.status, "failure");
assert.equal(failing.lines[0], "ok    right");
assert.equal(failing.lines[1], "FAIL  wrong");
assert.match(failing.lines[2], /left = 2, right = 3/);
assert.equal(failing.lines.at(-1), "1 passed, 1 failed");
console.log("ok  tests are run and reported");

// Threads run under the deterministic scheduler: a seed fixes the run, and
// the seeds here fail where `ayu test --seed` fails.
const threads = `
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }

fn bad(c: Chan[Int]) with Spawn {
  assert(1 == 2)
  let _ = c.send(1)
}

fn half(n: Int) -> Int = 10 / n

pub fn main() with Stdio, Spawn {
  let c = chan(2)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  print(c.recv().unwrap_or(0) * 10 + c.recv().unwrap_or(0))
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
  let c: Chan[Int] = chan(0)
  let d: Chan[Int] = chan(0)
  spawn send_one(c, 1)
  assert_eq(d.recv(), Ok(1))
}

test "waits for a failed task" with Spawn {
  let c = chan(0)
  spawn bad(c)
  assert_eq(c.recv(), Ok(1))
}

test "a task that divides by zero" with Spawn {
  let t = spawn half(0)
  assert_eq(t.join(), Ok(0))
}

test "two tasks" with Spawn {
  let a = spawn half(2)
  let b = spawn half(5)
  assert_eq(a.join().unwrap_or(0) + b.join().unwrap_or(0), 7)
}
`;
const first = await play(threads);
assert.equal(first.status, "ok", first.message);
assert.deepEqual(first.lines, ["12"]);
assert.deepEqual((await play(threads)).lines, first.lines, "the same seed, another run");

const scheduled = await play(threads, "test");
assert.equal(scheduled.status, "failure");
const report = scheduled.lines.join("\n");
const expected = `FAIL  order of two senders
      assertion failed at 24:3 in test "order of two senders": left = 21, right = 12
      schedule seed 5: \`ayu test --seed 5\` replays it
FAIL  deadlock
      deadlock: every task is waiting (main waits to receive from an empty channel in test "deadlock"; task 1 waits for a receiver to take its value in send_one)
      schedule seed 1: \`ayu test --seed 1\` replays it
FAIL  waits for a failed task
      deadlock: every task is waiting (main waits to receive from an empty channel in test "waits for a failed task"; task 1 failed: assertion failed at 5:3 in 'bad')
      schedule seed 1: \`ayu test --seed 1\` replays it
FAIL  a task that divides by zero`;
assert.ok(report.startsWith(expected), report);
assert.match(report, /division by zero at 9:29 in 'half'/);
assert.match(report, /ok    two tasks \(20 schedules\)\n1 passed, 4 failed$/);
console.log("ok  threads run under the scheduler, and a seed fixes the run");

// A web app is started, and handles events: its buttons are numbered in the
// order they appear in the page.
const counter = await play(examples.find((e) => e.name === "counter").source);
assert.equal(counter.status, "ok", counter.message);
assert.match(counter.app.html(), /<span>0<\/span>/);
counter.app.dispatch(1);
counter.app.dispatch(1);
assert.match(counter.app.html(), /<span>2<\/span>/);
const typed = await play(
  'import "std/browser"\nimport "std/html"\n\nfn view(s: String) -> html.Html[String] =\n  html.div([], [html.input([html.on_input(fn(t: String) -> String { t })]), html.text(s)])\n\npub fn main() -> browser.App[String] with Dom = browser.page_app("", view, fn(s: String, _u) { s })\n',
);
assert.equal(typed.status, "ok", typed.message);
typed.app.dispatch(0, "ayu");
assert.match(typed.app.html(), /<\/input>ayu<\/div>$/);

const others = await play('import "util"\n\npub fn main() with Stdio {\n  print(1)\n}\n');
assert.equal(others.status, "error");
assert.match(others.message, /except the standard ones/);
console.log("ok  web apps start and handle events");

// The hash seed (SPEC §4, "The hash seed"): a module that has the global
// gets it set, one without is left alone; a seed of the deterministic
// scheduler's is `ayu test`'s (`test_hash_seed` in src/runtime/mod.rs, which
// tests/hash_seed.rs holds to these numbers), and a page's is random.
const ayu = await import(pathToFileURL(join(dir, "ayu.js")));
assert.equal(ayu.testHashSeed(1), 5272463233947570727n);
assert.equal(ayu.testHashSeed(5), 6303508680818792179n);
const global = new WebAssembly.Global({ value: "i64", mutable: true }, 7n);
ayu.setHashSeed({ exports: { ayu_hash_seed: global } }, ayu.testHashSeed(1));
assert.equal(global.value, 5272463233947570727n);
ayu.setHashSeed({ exports: { ayu_hash_seed: global } }, (1n << 64n) - 2n);
assert.equal(global.value, -2n);
ayu.setHashSeed({ exports: {} }, 1n);
assert.notEqual(ayu.randomHashSeed(), ayu.randomHashSeed());
console.log("ok  the hash seed is set where a module has it");

// The bar under each editor is an Ayu app (site/controls): pressing its
// buttons asks this page to act, and what the page says back is shown, each
// a type of the app's own, as JSON.
const asked = [];
const bar = await ayu.start(readFileSync(join(built, "controls.wasm")), null, {
  onEmit: (message) => asked.push(JSON.stringify(message)),
});
assert.doesNotMatch(bar.html(), /ayu-test/, "Test is offered without a test");
bar.send({ type: "Edited", value: { source: 'pub fn main() {}\n\ntest "adds" {\n}\n' } });
assert.match(bar.html(), /class="ayu-test"/, "Test is offered with a test");
bar.dispatch(0); // Run
assert.deepEqual(asked, ['{"type":"Run","value":{"mode":"Running"}}']);
assert.match(bar.html(), /running…/);
bar.send({ type: "RunKey" }); // Ctrl+Enter, while it runs: nothing.
assert.equal(asked.length, 1);
bar.send({ type: "Done", value: { status: "ok", ms: 12, app: false } });
assert.match(bar.html(), /<span class="ayu-status" role="status">ran in 12 ms<\/span>/);
bar.dispatch(1); // Test
bar.send({ type: "Done", value: { status: "failure", ms: 3, app: false } });
assert.match(bar.html(), /tests failed/);
bar.send({ type: "Examples", value: { names: ["counter", "fib"] } });
assert.match(bar.html(), /<option value="1">fib<\/option>/);
bar.dispatch(3, "1"); // The examples' select: Run, Test, Reset, then it.
bar.dispatch(2); // Reset
assert.deepEqual(asked.slice(1), [
  '{"type":"Run","value":{"mode":"Testing"}}',
  '{"type":"Example","value":{"index":1}}',
  '{"type":"Reset"}',
]);
// A message the bar has no type for is refused, and the bar is as it was.
const before = bar.html();
assert.throws(() => bar.send({ type: "Dne" }), /the app refused what was sent/);
assert.throws(() => bar.send({ type: "Done", value: { status: 1 } }), /refused/);
assert.equal(bar.html(), before);
console.log("ok  the editors' bar, an Ayu app");

// The tour's navigation is another (site/lessons): told the lessons, the
// page shown and those done, it links the lessons around it, marks what was
// done, and asks this page to open a lesson and to remember what was done.
const opened = [];
const nav = await ayu.start(readFileSync(join(built, "lessons.wasm")), null, {
  onEmit: (message) => opened.push(JSON.stringify(message)),
});
const listed = JSON.parse(readFileSync(join(built, "lessons.json"), "utf8"));
assert.ok(listed.length > 2, "lessons.json lists the tour");
nav.send({ type: "Opened", value: { lessons: listed, page: listed[1].page, ending: "", runs: true, done: [listed[0].page] } });
assert.match(nav.html(), new RegExp(`<a class="ayu-tour-prev" rel="prev" href="${listed[0].page}">`));
assert.match(nav.html(), new RegExp(`<a class="ayu-tour-next" rel="next" href="${listed[2].page}">`));
assert.match(nav.html(), new RegExp(`1\\. ${listed[0].title.replace(/[?()]/g, "\\$&")} ✓</option>`));
assert.match(nav.html(), new RegExp(`1 of ${listed.length} done`));
nav.send({ type: "Ran" });
nav.dispatch(0, listed[2].page); // The select.
assert.deepEqual(opened, [
  JSON.stringify({ type: "Remember", value: { pages: [listed[0].page, listed[1].page] } }),
  JSON.stringify({ type: "Open", value: { page: listed[2].page } }),
]);
console.log("ok  the tour's navigation, an Ayu app");

// The benchmarks pages (site/bench) read every measurement the site has, and
// each kind has its page.
const results = join(built, "..", "bench-results");
if (existsSync(join(results, "index.json"))) {
  const wanted = [];
  const board = await ayu.start(readFileSync(join(built, "bench.wasm")), null, {
    onEmit: (message) => wanted.push(message),
  });
  const { files } = JSON.parse(readFileSync(join(results, "index.json"), "utf8"));
  board.send({ type: "Index", value: { files } });
  assert.deepEqual(wanted, [{ type: "Fetch", value: { file: files[0].file } }]);
  for (const { file, kind } of files) {
    const page = readFileSync(join(built, "..", "benchmarks", `${kind}.md`), "utf8");
    assert.ok(page.includes(`data-kind="${kind}"`), `${file}: no page for ${kind}`);
    const each = await ayu.start(readFileSync(join(built, "bench.wasm")), null, { onEmit: () => {} });
    const report = JSON.parse(readFileSync(join(results, file), "utf8"));
    each.send({ type: "Index", value: { files: [{ file, kind: report.kind, date: report.date, commit: report.commit }] } });
    each.send({ type: "Measured", value: { file, report } });
    for (const b of report.benchmarks) assert.ok(each.html().includes(`<b>${b.name}</b>`), `${file}: ${b.name}`);
  }
  console.log("ok  the benchmarks page, an Ayu app");
}

// And the playground page (site/play): it says which program the editor
// starts with, keeps the address a link to the program, and loads examples.
const said = [];
const playPage = await ayu.start(readFileSync(join(built, "play.wasm")), null, {
  onEmit: (message) => said.push(message),
});
const program = 'pub fn main() with Stdio {\n  print("héllo")\n}\n';
const hash = "#code=" + Buffer.from(program).toString("base64url");
playPage.send({ type: "Opened", value: { hash } });
assert.deepEqual(said.shift(), { type: "Load", value: { source: program } });
playPage.send({ type: "Edited", value: { source: program } });
assert.deepEqual(said.shift(), { type: "Address", value: { hash } });
playPage.send({ type: "Opened", value: { hash: "#code=%%%" } });
assert.match(said.shift().value.source, /^\/\/ Edit this program/);
assert.deepEqual(said.shift(), { type: "Address", value: { hash: "" } });
playPage.send({ type: "Followed", value: { hash } });
assert.deepEqual(said.shift(), { type: "Load", value: { source: program } });
playPage.send({ type: "Followed", value: { hash: "#top" } });
assert.equal(said.length, 0);
const loadable = JSON.parse(readFileSync(join(built, "examples.json"), "utf8"));
playPage.send({ type: "Examples", value: { examples: loadable } });
assert.deepEqual(said.shift(), { type: "Offer", value: { names: loadable.map((e) => e.name) } });
playPage.send({ type: "Picked", value: { index: 0 } });
assert.deepEqual(said.shift(), { type: "Load", value: { source: loadable[0].source } });
assert.equal(said.shift().value.hash, "#code=" + Buffer.from(loadable[0].source).toString("base64url"));
playPage.dispatch(0); // Copy a link.
assert.deepEqual(said.shift(), { type: "CopyLink" });
playPage.send({ type: "Copied", value: { ok: true } });
assert.match(playPage.html(), /link copied/);
console.log("ok  the playground page, an Ayu app");
