// Compiles and runs a program off the page's thread, so that a program that
// loops forever can be stopped (the page ends the worker).
//
// The page sends `{ id, source, mode }`, with `mode` "run" or "test". The
// worker answers with any number of `{ id, lines }` (what was printed), then
// one `{ id, done }`: `done.status` is as in runner.js, or "broken" if the
// compiler could not be loaded.

import { loadCompiler } from "./compiler.js";
import { play } from "./runner.js";

const compiler = loadCompiler(new URL("./compiler.wasm", import.meta.url));

/** More than this is cut: a page cannot show it. */
const MAX_LINES = 2000;

self.onmessage = async ({ data: { id, source, mode } }) => {
  const done = (status, message) => self.postMessage({ id, done: { status, message } });
  let compile;
  try {
    compile = await compiler;
  } catch (e) {
    done("broken", String(e.message ?? e));
    return;
  }

  // The program runs without a pause, so lines are sent in batches as it
  // goes: a long run shows its output before it ends.
  let batch = [];
  let printed = 0;
  let sent = performance.now();
  const flush = () => {
    if (batch.length > 0) {
      self.postMessage({ id, lines: batch });
      batch = [];
    }
    sent = performance.now();
  };
  const print = (line) => {
    printed++;
    if (printed > MAX_LINES) {
      return;
    }
    batch.push(line);
    if (batch.length >= 200 || performance.now() - sent > 50) {
      flush();
    }
  };

  const { status, message } = await play(compile, source, mode, print);
  if (printed > MAX_LINES) {
    batch.push(`… and ${printed - MAX_LINES} more lines`);
  }
  flush();
  done(status, message);
};
