// Compiles and runs a program off the page's thread, so that a program that
// loops forever can be stopped (the page ends the worker).
//
// The page sends `{ id, source, mode }`, with `mode` "run" or "test". The
// worker answers with any number of `{ id, lines }` (what was printed), then
// one `{ id, done }`: `done.status` is as in runner.js, or "broken" if the
// compiler could not be loaded.
//
// A web app stays running after its `done` (which has `app: true`). Its page
// is sent as `{ id, page }`, a list of `{ tag, attrs, events, children }` and
// `{ text }`, before the `done`. The page then sends `{ id, event: { handler,
// value } }` for each event, and gets the next `{ id, page }` and a `done`.
// The next program replaces the app.

import { loadCompiler } from "./compiler.js";
import { play, stopped } from "./runner.js";

const compiler = loadCompiler(new URL("./compiler.wasm", import.meta.url));

/** More than this is cut: a page cannot show it. */
const MAX_LINES = 2000;

/** The web app the last program started, if it is still running. */
let app = null;
/** Where a printed line goes: to the message being answered. */
let sink = () => {};
const print = (line) => sink(line);

self.onmessage = async ({ data }) => {
  const { id } = data;
  const done = (status, message, rest = {}) =>
    self.postMessage({ id, done: { status, message, ...rest } });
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
  sink = (line) => {
    printed++;
    if (printed > MAX_LINES) {
      return;
    }
    batch.push(line);
    if (batch.length >= 200 || performance.now() - sent > 50) {
      flush();
    }
  };
  const finish = (result) => {
    if (printed > MAX_LINES) {
      batch.push(`… and ${printed - MAX_LINES} more lines`);
    }
    flush();
    if (app) {
      self.postMessage({ id, page: app.tree });
    }
    done(result.status, result.message, { app: app !== null });
  };

  if (data.event) {
    if (!app) {
      done("stopped");
      return;
    }
    try {
      app.dispatch(data.event.handler, data.event.value);
      finish({ status: "ok" });
    } catch (e) {
      // The program owned the app it was given: nothing is left of it.
      app = null;
      finish(stopped(e));
    }
    return;
  }

  app = null;
  const result = await play(compile, data.source, data.mode, print);
  app = result.app ?? null;
  finish(result);
};
