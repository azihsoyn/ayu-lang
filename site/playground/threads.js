// Runs a program with threads in one JavaScript thread, under the
// deterministic scheduler of `ayu test` (SPEC §8.5; `src/sched.rs` is the
// same scheduler for the command line).
//
//   const result = await runScheduled(wasm, { entry: "main", seed: 1, print });
//
// Every Ayu thread is an instance of the module on one shared memory. Only
// one runs at a time. At each point where threads meet (`spawn`, `send`,
// `recv`, `join`, and the waits under them) the module calls `ayu:sched`,
// and the scheduler picks who runs next with a random number generator
// seeded by `seed`. So a seed fixes the whole interleaving: the same seed
// gives the same run, here and with `ayu test --seed`.
//
// A thread that is not picked is parked in the middle of its call. That
// needs WebAssembly's JavaScript Promise Integration: see `canRunThreads`.

import { hostImports, explain, setDebug, setHashSeed, testHashSeed, AyuFailure } from "./ayu.js";

/** Whether this browser can park a WebAssembly call (JSPI). */
export const canRunThreads =
  typeof WebAssembly.Suspending === "function" && typeof WebAssembly.promising === "function";

/** The most pages of shared memory: `MAX_SHARED_PAGES` in src/codegen.rs. */
const MAX_PAGES = 16384;

/** What a thread waits for, by the code `ayu:sched.wait` passes. */
const WAITS = [
  "waits for a task to finish",
  "waits for a channel's lock",
  "waits to receive from an empty channel",
  "waits to send to a full channel",
  "waits for a receiver to take its value",
];
const WAIT_IN_SELECT = "waits in a select for any of its channels";

/** The address `task.cancel()` wakes: every waiting thread (`WAKE_ALL` in src/sched.rs). */
const WAKE_ALL = 0xffffffff;

/** Thrown into a parked thread when the run is over. */
class Stopped extends Error {}

const MASK = (1n << 64n) - 1n;

/**
 * The scheduler: `src/sched.rs`, with a promise for each parked thread where
 * that one blocks an OS thread. Thread 0 is the one that made the call.
 */
class Sched {
  constructor(seed) {
    this.rng = BigInt(seed) & MASK;
    this.current = 0;
    /** Thread id to `{ state, addr, what, failure }`. */
    this.threads = new Map([[0, { state: "runnable" }]]);
    this.deadlock = null;
    this.aborted = false;
    /** Thread id to the `{ resolve, reject }` of its turn. */
    this.parked = new Map();
  }

  /** SplitMix64, as in src/sched.rs: the same seed picks the same threads. */
  random() {
    this.rng = (this.rng + 0x9e3779b97f4a7c15n) & MASK;
    let z = this.rng;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & MASK;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & MASK;
    return z ^ (z >> 31n);
  }

  add(tid) {
    this.threads.set(tid, { state: "runnable" });
  }

  /** Picks the thread to run next, and lets it go on if it is parked. */
  pick() {
    const ids = [...this.threads.keys()].sort((a, b) => a - b);
    const runnable = ids.filter((t) => this.threads.get(t).state === "runnable");
    if (runnable.length > 0) {
      this.current = runnable[Number(this.random() % BigInt(runnable.length))];
    } else if (!this.aborted) {
      // (After an abort, threads stop: that is not a deadlock.)
      const waiting = ids
        .filter((t) => this.threads.get(t).state === "blocked")
        .map((t) => `${threadName(t)} ${this.threads.get(t).what}`);
      if (waiting.length > 0) {
        for (const t of ids) {
          const thread = this.threads.get(t);
          if (thread.state === "failed") {
            waiting.push(`${threadName(t)} failed: ${thread.failure}`);
          }
        }
        this.deadlock = `deadlock: every task is waiting (${waiting.join("; ")})`;
        this.abort();
      }
    }
    const next = this.parked.get(this.current);
    if (next && !this.aborted) {
      this.parked.delete(this.current);
      next.resolve();
    }
  }

  /** Waits until thread `me` is the one to run: at once, if it is. */
  turn(me) {
    if (this.aborted) {
      return Promise.reject(new Stopped());
    }
    if (this.current === me) {
      return undefined;
    }
    return new Promise((resolve, reject) => this.parked.set(me, { resolve, reject }));
  }

  /** A point where another thread may run. */
  yieldNow(me) {
    this.pick();
    return this.turn(me);
  }

  /** Thread `me` waits at `addr` until a `wake` there. */
  block(me, addr, what) {
    this.threads.set(me, { state: "blocked", addr, what });
    this.pick();
    return this.turn(me);
  }

  /**
   * Makes every thread waiting at `addr` runnable again; at `WAKE_ALL`
   * (from `task.cancel()`), every waiting thread, which checks again what it
   * waits for.
   */
  wake(addr) {
    for (const thread of this.threads.values()) {
      if (thread.state === "blocked" && (thread.addr === addr || addr === WAKE_ALL)) {
        thread.state = "runnable";
      }
    }
  }

  /** Thread `me` has ended, with `failure` if it failed; another one runs. */
  finish(me, failure) {
    this.threads.set(me, failure ? { state: "failed", failure } : { state: "done" });
    this.pick();
  }

  /** Ends the run: every parked thread stops. */
  abort() {
    this.aborted = true;
    for (const thread of this.parked.values()) {
      thread.reject(new Stopped());
    }
    this.parked.clear();
  }
}

function threadName(tid) {
  return tid === 0 ? "main" : `task ${tid}`;
}

/**
 * Where a thread is, for a deadlock report: " in send_one <- produce", from
 * the program's functions on the stack (innermost first).
 */
function where() {
  const names = [];
  for (const line of String(new Error().stack).split("\n")) {
    // V8: `at name (wasm://...)`. Firefox and Safari: `name@wasm...`.
    const frame = /^\s*at (.+) \(wasm:\/\//.exec(line) ?? /^(.+)@.*wasm/.exec(line);
    if (!frame || /^(ayu\.|wasi)/.test(frame[1]) || /wasm-function\[/.test(frame[1])) {
      continue;
    }
    const last = names[names.length - 1];
    if (last && last.name === frame[1]) {
      last.count++;
    } else {
      names.push({ name: frame[1], count: 1 });
    }
  }
  if (names.length === 0) {
    return "";
  }
  const parts = names.slice(0, 8).map((n) => (n.count === 1 ? n.name : `${n.name} x${n.count}`));
  if (names.length > 8) {
    parts.push(`... ${names.length - 8} more`);
  }
  return ` in ${parts.join(" <- ")}`;
}

/** True if the module has threads: it imports its memory, to share it. */
export function hasThreads(module) {
  return WebAssembly.Module.imports(module).some(
    (i) => i.module === "env" && i.name === "memory",
  );
}

/**
 * Runs `entry` (default `main`) of the module `wasm` (its bytes, or a
 * `WebAssembly.Module`) with the schedule `seed` (default 1). `print` gets
 * each line of output. A failure of the program, a deadlock among them, is
 * thrown as an `AyuFailure`.
 */
export async function runScheduled(wasm, options = {}) {
  const {
    entry = "main",
    seed = 1,
    print = console.log,
    eprint = console.error,
    debug = false,
  } = options;
  // Fixed by the schedule seed, as under `ayu test --seed`, and the same in
  // every thread: maps live in the shared memory and cross tasks.
  const hashSeed = options.hashSeed ?? testHashSeed(seed);
  if (!canRunThreads) {
    throw new Error("this browser cannot run a program with threads");
  }
  const module = wasm instanceof WebAssembly.Module ? wasm : new WebAssembly.Module(wasm);
  const memory = new WebAssembly.Memory({ initial: 1, maximum: MAX_PAGES, shared: true });
  const sched = new Sched(seed);
  const host = hostImports(print, null, eprint);
  host.memory = memory;
  /** The failure that ended the run, if a task trapped. */
  let fatal = null;
  let nextTid = 1;
  const tasks = [];

  const instantiate = (tid) => {
    const instance = new WebAssembly.Instance(module, {
      ...host.imports,
      env: { memory },
      wasi: {
        "thread-spawn": (arg) => {
          if (sched.aborted) {
            return -1;
          }
          // Thread ids are positive (wasi-threads); the main thread is 0.
          const child = nextTid++;
          sched.add(child);
          tasks.push(runThread(child, arg));
          return child;
        },
      },
      "ayu:sched": {
        wait: new WebAssembly.Suspending((addr, expected, offset, wide, what) => {
          const at = (addr + offset) >>> 0;
          const view = new DataView(memory.buffer);
          const value = wide ? view.getBigInt64(at, true) : BigInt(view.getUint32(at, true));
          if (value !== expected) {
            return undefined;
          }
          return sched.block(tid, at, (WAITS[what] ?? WAIT_IN_SELECT) + where());
        }),
        notify: new WebAssembly.Suspending((addr, offset) => {
          sched.wake((addr + offset) >>> 0);
          return sched.yieldNow(tid);
        }),
        yield: new WebAssembly.Suspending(() => sched.yieldNow(tid)),
        // The program's own `cancelled()`. `src/sched.rs` lets virtual time
        // pass there for `sleep_ms` and school deadlines, which a page does
        // not offer, so here it is a yield.
        idle: new WebAssembly.Suspending(() => sched.yieldNow(tid)),
      },
    });
    setDebug(instance, debug);
    setHashSeed(instance, hashSeed);
    return instance;
  };

  const runThread = async (tid, arg) => {
    let failure = null;
    try {
      const instance = instantiate(tid);
      try {
        await sched.turn(tid);
        await WebAssembly.promising(instance.exports.wasi_thread_start)(tid, arg);
        // A failure caught by `wasi_thread_start` left its site in `ayu_fail`.
        failure = explain(module, instance);
      } catch (e) {
        if (e instanceof Stopped) {
          failure = sched.deadlock ?? "stopped because the run ended";
        } else {
          // A trap (division by zero, ...) ends the whole run.
          failure = explain(module, instance) ?? String(e.message ?? e);
          fatal ??= `a spawned task failed: ${failure}`;
          sched.abort();
        }
      }
    } catch (e) {
      failure = `could not start a thread: ${e.message ?? e}`;
      fatal ??= failure;
      sched.abort();
    }
    sched.finish(tid, failure);
  };

  const main = instantiate(0);
  const fn = main.exports[entry];
  if (typeof fn !== "function") {
    throw new Error(`no exported function named '${entry}' (did you mark it \`pub\`?)`);
  }
  let failure = null;
  let trap = null;
  try {
    await WebAssembly.promising(fn)();
  } catch (e) {
    failure = sched.deadlock ?? fatal ?? explain(module, main);
    if (!failure) {
      trap = e;
    }
  }
  // The run is over: whatever is still parked stops, and nothing more runs.
  sched.abort();
  sched.finish(0, failure ?? (trap ? String(trap.message ?? trap) : null));
  await Promise.all(tasks);
  if (failure) {
    throw new AyuFailure(failure);
  }
  if (trap) {
    throw trap;
  }
}
