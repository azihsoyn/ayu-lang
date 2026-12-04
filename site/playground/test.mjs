// Checks the playground's compiler outside a browser: `node site/playground/test.mjs`,
// after `site/build.sh` (it reads what the build put in site/src/playground).
//
// Every example the site offers to run must compile and run to its end, and
// the ways a program can go wrong must be reported as the page shows them.

import assert from "node:assert/strict";
import { copyFileSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const built = fileURLToPath(new URL("../src/playground/", import.meta.url));

// The page loads these as modules; so does Node, from a directory that says so.
const dir = mkdtempSync(join(tmpdir(), "ayu-playground-"));
writeFileSync(join(dir, "package.json"), '{"type":"module"}');
for (const name of ["ayu.js", "compiler.js", "runner.js"]) {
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

const threads = await play(
  "fn one() -> Int = 1\npub fn main() with Stdio, Spawn {\n  let task = spawn one()\n  print(task.join())\n}\n",
);
assert.equal(threads.status, "error");
assert.match(threads.message, /threads/);

const files = await play('pub fn main() with Fs {\n  let _ = read_file("a.txt")\n}\n');
assert.equal(files.status, "error");
assert.match(files.message, /capability Fs/);

const zero = await play("pub fn main() with Stdio {\n  var d = 0\n  print(1 / d)\n}\n");
assert.equal(zero.status, "trap");

console.log("ok  errors, failures and traps are reported");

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
