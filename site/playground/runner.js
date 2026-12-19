// Compiles a program and runs it, or its tests: what the Run and Test
// buttons do. The worker uses it in the page, and test.mjs under Node.
//
//   const result = await play(compile, source, "run", print);
//
// `result.status` is
//
//   "ok"       the program ran to its end, or every test passed
//   "error"    it did not compile; `message` is the error
//   "failure"  a contract, an assertion, a hole or a deadlock stopped it, or
//              a test failed
//   "trap"     it stopped another way (division by zero, ...)
//   "unsupported"  it has threads, and this browser cannot run them; or
//              it calls `assert_scales`, which only `ayu test` counts
//
// A web app (a `main` that returns a `std/browser` App) is started, not run to
// its end: `result.app` is the running app, as `start` of ayu.js gives it
// without an element to draw in (`app.tree` is its page, and
// `app.dispatch(handler, value)` handles an event).
//
// It runs in debug mode, as `ayu run` and `ayu test` do (SPEC §12.12).
//
// A program with threads runs under the deterministic scheduler (threads.js):
// `main` with schedule seed 1, so that it runs the same way every time, and
// each test with the seeds 1 to `SCHEDULES`, as `ayu test --explore` does.

import { run, start, testHashSeed, AyuFailure, NotCounted } from "./ayu.js";
import { canRunThreads, hasThreads, runScheduled } from "./threads.js";

/** How many schedules a test with threads is tried with. */
export const SCHEDULES = 20;

const NO_THREADS =
  "this program has threads (`spawn` or channels), which this browser cannot run in a page yet: " +
  "it needs WebAssembly's JavaScript Promise Integration, which Chrome and Edge have. " +
  "On your machine, `ayu run` and `ayu test` run it.";

/**
 * Runs `entry` of the module `wasm`, with schedule `seed` if it has threads;
 * how it ended. A test without threads has the hash seed of `ayu test`'s
 * first schedule, so it runs the same every time; `main`'s is random, as
 * under `ayu run`.
 */
async function call(wasm, entry, print, seed) {
  try {
    if (seed === undefined) {
      const hashSeed = entry.startsWith("test:") ? testHashSeed(1) : undefined;
      await run(wasm, { entry, print, eprint: print, debug: true, hashSeed });
    } else {
      await runScheduled(wasm, { entry, seed, print, eprint: print, debug: true });
    }
    return { status: "ok" };
  } catch (e) {
    return stopped(e);
  }
}

/** How a run that threw `e` ended. */
export function stopped(e) {
  if (e instanceof NotCounted) {
    return { status: "unsupported", message: e.message };
  }
  return {
    status: e instanceof AyuFailure ? "failure" : "trap",
    message: String(e.message ?? e),
  };
}

/**
 * Compiles `source` with `compile` (see compiler.js) and runs `main`
 * (`mode` "run") or every `test` block (`mode` "test"). `print` gets each
 * line of output, standard error's (`eprint`) included.
 */
export async function play(compile, source, mode, print) {
  const tests = mode === "test";
  const { wasm, error } = compile(source, { tests });
  if (error) {
    return { status: "error", message: error };
  }
  const module = new WebAssembly.Module(wasm);
  const threads = hasThreads(module);
  if (threads && !canRunThreads) {
    return { status: "unsupported", message: NO_THREADS };
  }
  // (ayu.js takes the bytes; the scheduler makes many instances of the module.)
  const program = threads ? module : wasm;
  if (!tests) {
    if (WebAssembly.Module.exports(module).some((e) => e.name === "ayu_dispatch")) {
      try {
        return { status: "ok", app: await start(wasm, null, { print, eprint: print }) };
      } catch (e) {
        return stopped(e);
      }
    }
    return call(program, "main", print, threads ? 1 : undefined);
  }

  // A test is the export `test:<name>`, and each runs in a fresh instance.
  const names = WebAssembly.Module.exports(module)
    .map((e) => e.name)
    .filter((name) => name.startsWith("test:"));
  if (names.length === 0) {
    print("no tests: a test is written `test \"name\" { ... }`");
    return { status: "ok" };
  }
  let failed = 0;
  let skipped = 0;
  for (const name of names) {
    // With threads, the test is tried with one schedule after another, up
    // to the first that fails.
    let printed = [];
    let result;
    let seed = threads ? 1 : undefined;
    for (;;) {
      printed = [];
      result = await call(program, name, (line) => printed.push(line), seed);
      if (result.status !== "ok" || !threads || seed === SCHEDULES) {
        break;
      }
      seed++;
    }
    const title = name.slice("test:".length);
    if (result.status === "unsupported") {
      // `assert_scales`: it counts on your machine, under `ayu test`.
      skipped++;
      print(`skip  ${title}: ${result.message}`);
    } else if (result.status === "ok") {
      print(threads ? `ok    ${title} (${SCHEDULES} schedules)` : `ok    ${title}`);
    } else {
      failed++;
      print(`FAIL  ${title}`);
      print(`      ${result.message}`);
      if (threads) {
        print(`      schedule seed ${seed}: \`ayu test --seed ${seed}\` replays it`);
      }
    }
    for (const line of printed) {
      print(`      | ${line}`);
    }
  }
  const passed = names.length - failed - skipped;
  print(
    skipped > 0
      ? `${passed} passed, ${failed} failed, ${skipped} not run here`
      : `${passed} passed, ${failed} failed`,
  );
  return failed === 0
    ? { status: "ok" }
    : { status: "failure", message: `${failed} of ${names.length} tests failed` };
}
