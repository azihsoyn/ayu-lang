// Checks the playground's compiler outside a browser: `node site/playground/test.mjs`,
// after `site/build.sh` (it reads what the build put in site/src/playground).
//
// Every example the site offers to run must compile and run to its end, and
// the ways a program can go wrong must be reported as the page shows them.

import assert from "node:assert/strict";
import { copyFileSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const built = fileURLToPath(new URL("../src/playground/", import.meta.url));

// The page loads these as modules; so does Node, from a directory that says so.
const dir = mkdtempSync(join(tmpdir(), "ayu-playground-"));
writeFileSync(join(dir, "package.json"), '{"type":"module"}');
for (const name of ["ayu.js", "compiler.js"]) {
  copyFileSync(join(built, name), join(dir, name));
}
const { loadCompiler } = await import(pathToFileURL(join(dir, "compiler.js")));
const { run, AyuFailure } = await import(pathToFileURL(join(dir, "ayu.js")));
const compile = await loadCompiler(readFileSync(join(built, "compiler.wasm")));

/** Compiles and runs `source`: what it printed, and how it ended. */
async function play(source) {
  const { wasm, error } = compile(source);
  if (error) {
    return { status: "error", message: error, lines: [] };
  }
  const lines = [];
  try {
    await run(wasm, { print: (line) => lines.push(line) });
    return { status: "ok", lines };
  } catch (e) {
    return { status: e instanceof AyuFailure ? "failure" : "trap", message: e.message, lines };
  }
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
