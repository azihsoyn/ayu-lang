// Compiles a program and runs it, or its tests: what the Run and Test
// buttons do. The worker uses it in the page, and test.mjs under Node.
//
//   const result = await play(compile, source, "run", print);
//
// `result.status` is
//
//   "ok"       the program ran to its end, or every test passed
//   "error"    it did not compile; `message` is the error
//   "failure"  a contract, an assertion or a hole stopped it, or a test failed
//   "trap"     it stopped another way (division by zero, ...)

import { run, AyuFailure } from "./ayu.js";

/** Runs `entry` of the module; how it ended. */
async function call(wasm, entry, print) {
  try {
    await run(wasm, { entry, print });
    return { status: "ok" };
  } catch (e) {
    return {
      status: e instanceof AyuFailure ? "failure" : "trap",
      message: String(e.message ?? e),
    };
  }
}

/**
 * Compiles `source` with `compile` (see compiler.js) and runs `main`
 * (`mode` "run") or every `test` block (`mode` "test"). `print` gets each
 * line of output.
 */
export async function play(compile, source, mode, print) {
  const tests = mode === "test";
  const { wasm, error } = compile(source, { tests });
  if (error) {
    return { status: "error", message: error };
  }
  if (!tests) {
    return call(wasm, "main", print);
  }

  // A test is the export `test:<name>`, and each runs in a fresh instance.
  const names = WebAssembly.Module.exports(new WebAssembly.Module(wasm))
    .map((e) => e.name)
    .filter((name) => name.startsWith("test:"));
  if (names.length === 0) {
    print("no tests: a test is written `test \"name\" { ... }`");
    return { status: "ok" };
  }
  let failed = 0;
  for (const name of names) {
    const printed = [];
    const result = await call(wasm, name, (line) => printed.push(line));
    const title = name.slice("test:".length);
    if (result.status === "ok") {
      print(`ok    ${title}`);
    } else {
      failed++;
      print(`FAIL  ${title}`);
      print(`      ${result.message}`);
    }
    for (const line of printed) {
      print(`      | ${line}`);
    }
  }
  const passed = names.length - failed;
  print(`${passed} passed, ${failed} failed`);
  return failed === 0
    ? { status: "ok" }
    : { status: "failure", message: `${failed} of ${names.length} tests failed` };
}
