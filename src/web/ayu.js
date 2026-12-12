// The Ayu runtime for the web: loads a module built with
// `ayu build --target web` and runs one of its exported functions.
//
//   import { run } from "./ayu.js";
//   await run("app.wasm", { print: (line) => console.log(line) });
//
// It supplies the host imports the module may have: `ayu:stdio` (printing;
// `eprint`'s lines go to the `eprint` option, `console.error` unless given),
// `ayu:dom` (drawing a page, for `std/html`), `ayu:random`, `ayu:crypto`
// (whose RSA is not here: a signature does not verify), the reading
// half of `ayu:clock`, `ayu:log` (a log line is printed, as JSON, from
// `info` up), `ayu:trace` (tracing, left off) and `ayu:scale`, whose
// `assert_scales` fails here: only `ayu test` counts instructions. A failure of the program (a broken contract, an assertion, a hole) is
// thrown as an `AyuFailure` with the same message the command-line runner
// prints.
//
// A page runs in release mode (SPEC §12.12): a failed `assert_eq` and a log
// line show a value's `Show` text. `run(source, { debug: true })` runs in
// debug mode, as `ayu run` does, where they show a `Detailed` value's
// detailed text; what the program computes is the same.
//
// A module whose `Map` places its keys by hash has the global
// `ayu_hash_seed` (SPEC §4, "The hash seed"): each load sets it to 64
// random bits from `crypto.getRandomValues`, so that keys chosen to collide
// cannot slow a page down; `run(source, { hashSeed })` fixes it, as
// `AYU_DEBUG_HASH_SEED` does on the command line. Nothing the program
// computes depends on it.
//
// A web app (a `main` that returns a `std/html` App) is started with `start`:
//
//   const app = await start("app.wasm", document.getElementById("app"));
//
// Its page is drawn into the element, and each event is handed back to the
// program, which draws the next page; only what changed is updated.
//
// An app's commands are carried out once the event is handled (or once it
// has started, for what `init` returns): `html.after` sets a timer, which
// hands the app its message when it runs out; `html.call` calls the page's
// own server with `fetch` (the `fetch` option, for a test), and hands the
// app the answer; and `html.to_js` hands a value, as JSON, to the
// `onEmit(message, app)` option. What an app's state listens to (`html.every`,
// `html.page_key`, `html.window_size`, and `html.events` with an
// `EventSource`, or the `EventSource` option for a test) runs while the state says so. An app given
// `.js(from_js)` also hears from the page's JavaScript: `app.send(message)`
// hands it a value that must read as its type, or `send` throws.

/** Whether `url` is a path of the page's own server, not another host. */
const ownPath = (url) => url.startsWith("/") && !url.startsWith("//") && !url.includes("\\");

/** A failure of the Ayu program, as opposed to a bug in the loader. */
export class AyuFailure extends Error {
  constructor(message) {
    super(message);
    this.name = "AyuFailure";
  }
}

/**
 * `assert_scales` in a host that does not count instructions: only `ayu
 * test` does. A test that reaches one is not run here, rather than failed.
 */
export class NotCounted extends Error {
  constructor() {
    super(
      "assert_scales counts the instructions a call runs, which only `ayu test` does: this host does not count them",
    );
    this.name = "NotCounted";
  }
}

const decoder = new TextDecoder();

/**
 * Runs `entry` (default `main`) of the module at `source`: a URL, a
 * `Response`, or the module's bytes. Integer arguments are passed as
 * BigInts. Returns the function's result, if it has one (an Int is a BigInt).
 */
export async function run(source, options = {}) {
  const {
    entry = "main",
    args = [],
    print = console.log,
    eprint = console.error,
    debug = false,
    hashSeed = randomHashSeed(),
  } = options;
  const { module, instance } = await load(source, print, null, eprint, debug, hashSeed);
  const fn = instance.exports[entry];
  if (typeof fn !== "function") {
    throw new Error(`no exported function named '${entry}' (did you mark it \`pub\`?)`);
  }
  try {
    return fn(...args.map((a) => BigInt(a)));
  } catch (e) {
    const failure = explain(module, instance);
    if (failure) {
      throw new AyuFailure(failure);
    }
    throw e;
  }
}

/**
 * Starts the web app at `source`: calls its `main`, which draws the first
 * page into `mount` (an element; or `null`, to keep only the description of
 * the page, as `app.tree`). Returns the running app: `app.dispatch(handler,
 * value)` handles an event as the page does, `app.send(message)` hands the
 * app what the JavaScript has to say, and `app.html()` describes the page
 * as HTML text. `onEmit(message, app)` gets what the app asks for.
 * `app.pick(handler, files)` hands a file input's handler the files picked
 * (each with `name`, `type` and `arrayBuffer()`), as the page does; and
 * `onDownload(name, type, bytes)` gets a file the app hands the browser to
 * save (`html.download`), saved by default.
 */
export async function start(source, mount, options = {}) {
  const {
    print = console.log,
    eprint = console.error,
    onFailure = (e) => console.error(e),
    onEmit = () => {},
    onDownload = saveFile,
    fetch: fetchFn = (...a) => globalThis.fetch(...a),
    EventSource: Source = globalThis.EventSource,
    kept,
  } = options;
  const view = { mount, tree: [], value: "", bytes: new Uint8Array(0), emitted: [] };
  const { module, instance } = await load(source, print, view, eprint);
  const { main, ayu_dispatch } = instance.exports;
  if (typeof ayu_dispatch !== "function") {
    throw new Error("not a web app: `main` must return a std/html App");
  }
  const guard = (f) => {
    try {
      return f();
    } catch (e) {
      const failure = explain(module, instance);
      throw failure ? new AyuFailure(failure) : e;
    }
  };
  // What the app asked for while it ran, handed on once it is done, so
  // that `onEmit` may send the app a message; then what it refused.
  const flush = () => {
    const emitted = view.emitted;
    view.emitted = [];
    let refused = null;
    for (const [kind, text, bytes] of emitted) {
      if (kind === "out") onEmit(JSON.parse(text), app);
      else if (kind === "give") {
        // "download\n<type>\n<name>": the name last, as it may hold anything.
        const [, type] = text.split("\n", 2);
        const name = text.slice(text.indexOf("\n", text.indexOf("\n") + 1) + 1);
        onDownload(name, type, bytes);
      }
      else if (kind === "after") {
        // A timer: its number, and its milliseconds. Handler -2 hands the
        // number back when it runs out.
        const [id, ms] = text.split(" ");
        setTimeout(() => view.dispatch(-2, id), Number(ms));
      } else if (kind === "call") call(text);
      else if (kind === "listen") listen(text);
      else if (kind === "unlisten") unlisten(text);
      else if (kind === "kept") view.kept = text;
      else refused = text;
    }
    if (refused !== null) throw new Error(`the app refused what was sent: ${refused}`);
  };
  // What the app listens to (`html.every`, `html.page_key`,
  // `html.window_size`, `html.events`), by what it is: "every <ms>", "key
  // <key>", "size" or "events <url>". Each starts when the app first says it
  // and stops when it no longer does; it hands back what it is as handler -3
  // ("size <width> <height>" for the window's size, said once at the start
  // and after each change; "events <url>", a line break and the data, for
  // each event from the server).
  const listening = new Map();
  const keys = new Set();
  let onKey = null;
  const listen = (what) => {
    if (listening.has(what)) return;
    const space = what.indexOf(" ");
    const kind = what.slice(0, space);
    const arg = what.slice(space + 1);
    if (kind === "every") {
      const timer = setInterval(() => view.dispatch(-3, what), Number(arg));
      listening.set(what, () => clearInterval(timer));
    } else if (kind === "key") {
      // One listener on the document for every key the app listens to.
      const doc = mount?.ownerDocument ?? globalThis.document;
      if (onKey === null && doc) {
        onKey = (e) => {
          if (keys.has(e.key)) view.dispatch(-3, `key ${e.key}`);
        };
        doc.addEventListener("keydown", onKey);
      }
      keys.add(arg);
      listening.set(what, () => keys.delete(arg));
    } else if (what === "size") {
      const win = mount?.ownerDocument?.defaultView ?? globalThis.window;
      if (!win?.addEventListener) return;
      const said = () => view.dispatch(-3, `size ${Math.round(win.innerWidth)} ${Math.round(win.innerHeight)}`);
      win.addEventListener("resize", said);
      // The size it starts in, once the event that asked is handled.
      const first = setTimeout(said, 0);
      listening.set(what, () => {
        clearTimeout(first);
        win.removeEventListener("resize", said);
      });
    } else if (kind === "events") {
      // Only the page's own server, as for a call. The browser connects
      // again by itself when the connection drops.
      if (!ownPath(arg) || typeof Source !== "function") return;
      const source = new Source(arg);
      source.onmessage = (e) => view.dispatch(-3, `${what}\n${e.data}`);
      listening.set(what, () => source.close());
    }
  };
  const unlisten = (what) => {
    listening.get(what)?.();
    listening.delete(what);
  };
  // A call to the page's own server (`html.call`): "<number> <METHOD>
  // <url>", then a line with the body as JSON if there is one. The answer is
  // handed back as handler -2: the number, its status (0 if the network
  // failed) and its body, a line each, the body last and whole. A body sent
  // as bytes (`application/octet-stream`: an endpoint that answers `Bytes`)
  // is handed back as they are, as handler -7: the number, the status and
  // how many bytes there are, which the module takes (`dom_take`).
  const call = (text) => {
    const line = text.indexOf("\n");
    const head = line < 0 ? text : text.slice(0, line);
    const body = line < 0 ? undefined : text.slice(line + 1);
    const [id, method, url] = head.split(" ");
    const answer = (status, said) => view.dispatch(-2, `${id}\n${status}\n${said}`);
    // Only the page's own server: a path, not another host.
    if (!ownPath(url)) {
      setTimeout(() => answer(0, `not a path of this page's server: ${url}`));
      return;
    }
    const init = { method, headers: { Accept: "application/json, application/octet-stream" } };
    if (body !== undefined) {
      init.body = body;
      init.headers["Content-Type"] = "application/json";
    }
    Promise.resolve()
      .then(() => fetchFn(url, init))
      .then(
        (res) =>
          /^application\/octet-stream\b/i.test(res.headers?.get?.("Content-Type") ?? "") && res.ok
            ? res.arrayBuffer().then((b) => {
                view.bytes = new Uint8Array(b);
                try {
                  view.dispatch(-7, `${id}\n${res.status}\n${view.bytes.length}`);
                } finally {
                  view.bytes = new Uint8Array(0);
                }
              })
            : res.text().then((said) => answer(res.status, said)),
        (e) => answer(0, String(e?.message ?? e)),
      );
  };
  let handle = guard(() => main());
  const app = {
    get tree() {
      return view.tree;
    },
    html: () => view.tree.map(toHtml).join(""),
    /**
     * The state as JSON, for an app given `.keep_on_reload()`, or `null`:
     * what `ayu dev` keeps across a reload and hands back as `kept`.
     */
    keep() {
      view.kept = null;
      app.dispatch(-5);
      return view.kept;
    },
    dispatch(handler, value = "") {
      if (handle === null) {
        return;
      }
      view.value = value;
      const current = handle;
      // The program owns the app it is given; if it fails, nothing is left.
      handle = null;
      try {
        handle = guard(() => ayu_dispatch(current, BigInt(handler)));
      } finally {
        view.value = "";
      }
      flush();
    },
    send(message) {
      // Handler -1 is what the JavaScript sends, as JSON, read as an
      // input's value is (SPEC §10.4).
      app.dispatch(-1, JSON.stringify(message));
    },
  };
  flush();
  view.dispatch = (handler, value) => {
    try {
      app.dispatch(handler, value);
    } catch (e) {
      onFailure(e);
    }
  };
  // The files picked in a file input (`onfile`), each read whole and handed
  // to its handler in order: how many bytes, its type and its name, a line
  // each, the name last; the module takes the bytes (`dom_take`).
  view.pick = async (handler, files) => {
    for (const file of files) {
      const bytes = new Uint8Array(await file.arrayBuffer());
      view.bytes = bytes;
      try {
        view.dispatch(handler, `${bytes.length}\n${file.type ?? ""}\n${file.name ?? ""}`);
      } finally {
        view.bytes = new Uint8Array(0);
      }
    }
  };
  app.pick = view.pick;
  // A state kept across a reload (`ayu dev`): handler -4 goes on from it, if
  // the app keeps its state and the text still reads as its type.
  if (typeof kept === "string") app.dispatch(-4, kept);
  return app;
}

/**
 * Instantiates the module at `source` with the Ayu host imports, in debug
 * mode if `debug`, with the hash seed `hashSeed` (a BigInt; random unless
 * given).
 */
export async function load(
  source,
  print = console.log,
  view = null,
  eprint = console.error,
  debug = false,
  hashSeed = randomHashSeed(),
) {
  const host = hostImports(print, view, eprint);
  const { module, instance } = await instantiate(source, host.imports);
  host.memory = instance.exports.memory;
  setDebug(instance, debug);
  setHashSeed(instance, hashSeed);
  return { module, instance };
}

/**
 * Sets an instance's hash seed (SPEC §4, "The hash seed"), if its module
 * has one (the global `ayu_hash_seed`, which a module has only if its code
 * reads the seed). Every instance of a run gets the same seed, before any
 * of its code runs.
 */
export function setHashSeed(instance, seed) {
  const global = instance.exports.ayu_hash_seed;
  if (global) {
    global.value = BigInt.asIntN(64, BigInt(seed));
  }
}

/** The last answer of `ayu:clock` `unique`. */
let lastUnique = 0n;

/** 64 random bits, as a BigInt: a run's hash seed. */
export function randomHashSeed() {
  const words = new BigInt64Array(1);
  crypto.getRandomValues(words);
  return words[0];
}

/**
 * The hash seed of a run under the deterministic scheduler with schedule
 * `seed`, as `ayu test --seed` has it (`test_hash_seed` in
 * src/runtime/mod.rs): fixed by the seed, so the run is the same every time.
 */
export function testHashSeed(seed) {
  const mask = (1n << 64n) - 1n;
  let z = (BigInt(seed) ^ 0x6a09e667f3bcc909n) & mask;
  z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & mask;
  z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & mask;
  return BigInt.asIntN(64, z ^ (z >> 31n));
}

/**
 * Puts an instance in debug mode, if `debug` and its code reads the switch
 * (the global `ayu_debug`, which a module has only if it writes a
 * `Detailed` value somewhere).
 */
export function setDebug(instance, debug) {
  const flag = instance.exports.ayu_debug;
  if (debug && flag) {
    flag.value = 1;
  }
}

/**
 * The Ayu host imports, as `host.imports`. They read the program's memory,
 * which the caller sets as `host.memory` once it has it. (For a host that
 * instantiates the module itself, as one that runs threads does.)
 */
export function hostImports(print = console.log, view = null, eprint = console.error) {
  const host = { memory: null, imports: null };
  const str = (ptr) => readString(host.memory, ptr);
  // The page being described: a stack of open elements.
  let stack = [{ children: [] }];
  const top = () => stack[stack.length - 1];
  const imports = {
    "ayu:stdio": {
      print: (v) => print(String(v)),
      print_str: (ptr) => print(str(ptr)),
      eprint: (ptr) => eprint(str(ptr)),
    },
    "ayu:dom": {
      open: (tag) => {
        const el = { tag: str(tag), attrs: {}, events: {}, children: [] };
        top().children.push(el);
        stack.push(el);
      },
      attr: (name, value) => {
        const n = str(name);
        // `ayu:key` is no attribute's name: it is the element's key.
        if (n === "ayu:key") top().key = str(value);
        else top().attrs[n] = str(value);
      },
      on: (event, handler) => {
        top().events[str(event)] = Number(handler);
      },
      text: (ptr) => {
        top().children.push({ text: str(ptr) });
      },
      close: () => {
        stack.pop();
      },
      commit: () => {
        const tree = stack[0].children;
        stack = [{ children: [] }];
        if (view) {
          if (view.mount) {
            patchChildren(view.mount, view.tree, tree, view);
          }
          view.tree = tree;
        }
      },
      // `kind` is "out", JSON for `onEmit`; "after", a timer's number and
      // milliseconds; "call", a call to the page's server; "listen" and
      // "unlisten", what the app listens to; or "refused", why what was sent
      // is not a message.
      emit: (kind, text) => {
        if (view) view.emitted?.push([str(kind), str(text)]);
      },
      // Bytes as they are, copied out (a `Bytes`: its length at offset 0,
      // the bytes from 8), with what to do with them: "download\n<type>\n
      // <name>", a file to save.
      give: (text, ptr) => {
        if (!view) return;
        const len = new DataView(host.memory.buffer).getUint32(ptr, true);
        const bytes = new Uint8Array(host.memory.buffer, ptr + 8, len).slice();
        view.emitted?.push(["give", str(text), bytes]);
      },
      // The value's length in bytes; written only if it fits in `cap`, or
      // the program asks again with room for all of it.
      value: (buf, cap) => {
        const bytes = new TextEncoder().encode(view ? view.value : "");
        if (bytes.length <= cap) new Uint8Array(host.memory.buffer, buf, bytes.length).set(bytes);
        return bytes.length;
      },
      // The bytes of a call's answer (handler -7) or of a file picked,
      // copied as they are.
      take: (buf, n) => {
        new Uint8Array(host.memory.buffer, buf, n).set(view.bytes.subarray(0, n));
      },
    },
    // RSA and ECDSA (SPEC §6.1, "Signatures") are not here: the browser has
    // no synchronous RSA or ECDSA. A signature does not verify, and signing
    // fails.
    "ayu:crypto": (() => {
      let left = new Uint8Array(0);
      return {
        rsa_verify_sha256: () => 0,
        ecdsa_p256_verify_sha256: () => 0,
        rsa_sign: () => {
          left = new TextEncoder().encode("RSA is not available in the browser");
          return BigInt(-1 - left.length);
        },
        crypto_take: (buf, n) => {
          new Uint8Array(host.memory.buffer, buf, Math.min(n, left.length)).set(
            left.subarray(0, Math.min(n, left.length)),
          );
          left = new Uint8Array(0);
        },
      };
    })(),
    "ayu:clock": {
      // Nanoseconds since 1970, which is what a Time holds.
      now: () => BigInt(Date.now()) * 1000000n,
      monotonic: () => BigInt(Math.round(performance.now() * 1e6)),
      // The time, after every reading it gave before (`Time.now_unique()`).
      unique: () => {
        const now = BigInt(Date.now()) * 1000000n;
        lastUnique = now > lastUnique ? now : lastUnique + 1n;
        return lastUnique;
      },
    },
    "ayu:random": {
      bits: () => {
        const words = new BigInt64Array(1);
        crypto.getRandomValues(words);
        return words[0];
      },
      secure_bits: () => {
        const words = new BigInt64Array(1);
        crypto.getRandomValues(words);
        return words[0];
      },
    },
    // A log line, as the command line writes it (SPEC §12.7), printed.
    "ayu:log": {
      write: (level, template, msg, attrs) => {
        const n = Number(level);
        if (n < 1) {
          return;
        }
        const names = ["debug", "info", "warn", "error"];
        const rest = str(attrs);
        print(
          `{"time":"${new Date().toISOString()}","level":"${names[Math.min(n, 3)]}",` +
            `"msg":${JSON.stringify(str(msg))},"template":${JSON.stringify(str(template))}` +
            `${rest ? "," + rest : ""}}`,
        );
      },
      // A page exports no spans, so `set_tracing` and `set_trace_sampling`
      // change nothing, and `tracing()` says it is not exporting.
      trace_enable: () => {},
      trace_sample: () => {},
      trace_flags: () => 0n,
      trace_ratio: () => 1,
    },
    "ayu:trace": {
      enter: () => {},
      exit: () => {},
    },
    // `assert_scales` counts the instructions a call runs, which only
    // `ayu test` does: a browser has no such count.
    "ayu:scale": {
      scale_counting: () => {
        throw new NotCounted();
      },
      scale_start: () => {},
      scale_stop: () => {},
    },
  };
  host.imports = imports;
  return host;
}

// ------------------------------------------------------------ the document

/**
 * Draws the page `tree` (an app's `app.tree`) into the element `mount`,
 * which shows the page `old` (`[]` at first); only what changed is updated.
 * `dispatch(handler, value)` gets the page's events. (For a host that runs
 * the app somewhere else, a worker for one, and draws it here.)
 */
export function draw(mount, old, tree, dispatch) {
  patchChildren(mount, old, tree, { dispatch });
}

/**
 * Updates the children of `parent` from the page `olds` to `news`. A child
 * with a key (`$for ... key k`) is matched with the old child of the same key,
 * wherever it was, and moved; one without, with the old child at its place
 * if that has no key either.
 */
function patchChildren(parent, olds, news, view) {
  const nodes = Array.from(parent.childNodes);
  const byKey = new Map();
  olds.forEach((o, i) => {
    if (o.key !== undefined && !byKey.has(o.key)) byKey.set(o.key, i);
  });
  const used = new Set();
  // For each new child, the place of the old child it reuses, or -1.
  const from = [];
  const placed = news.map((now, i) => {
    let j;
    if (now.key !== undefined) {
      j = byKey.get(now.key);
    } else if (i < olds.length && olds[i].key === undefined) {
      j = i;
    }
    if (j === undefined || used.has(j) || nodes[j] === undefined) {
      from.push(-1);
      return create(now, view);
    }
    used.add(j);
    from.push(j);
    return patch(parent, nodes[j], olds[j], now, view);
  });
  nodes.forEach((node, j) => {
    if (!used.has(j) && node.parentNode === parent) parent.removeChild(node);
  });
  // The longest run of reused children already in their order stays where
  // it is; only the others move. Swapping two rows of a thousand moves two,
  // where placing each in turn would shift all those between.
  const stays = inOrder(from);
  let after = null;
  for (let i = placed.length - 1; i >= 0; i--) {
    const node = placed[i];
    if (!stays.has(i) || node.parentNode !== parent) parent.insertBefore(node, after);
    after = node;
  }
}

/**
 * The indices of a longest increasing subsequence of `from`, skipping its
 * -1s: the new children whose old places are already in order.
 */
function inOrder(from) {
  // tails[k]: the index in `from` that ends the best run of length k + 1.
  const tails = [];
  const before = new Array(from.length).fill(-1);
  from.forEach((j, i) => {
    if (j < 0) return;
    let lo = 0;
    let hi = tails.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (from[tails[mid]] < j) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0) before[i] = tails[lo - 1];
    tails[lo] = i;
  });
  const out = new Set();
  for (let i = tails.length ? tails[tails.length - 1] : -1; i >= 0; i = before[i]) out.add(i);
  return out;
}

/** Updates `node` from `old` to `now`; returns the node that shows `now`. */
function patch(parent, node, old, now, view) {
  const isText = (n) => n.text !== undefined;
  if (isText(old) || isText(now) || old.tag !== now.tag) {
    if (isText(old) && isText(now)) {
      if (old.text !== now.text) {
        node.data = now.text;
      }
      return node;
    }
    const fresh = create(now, view);
    parent.replaceChild(fresh, node);
    return fresh;
  }
  for (const name of Object.keys(old.attrs)) {
    if (!(name in now.attrs)) {
      node.removeAttribute(name);
      if (name === "value" && /^(input|textarea|select)$/i.test(node.tagName ?? "")) node.value = "";
      if (name === "checked") node.checked = false;
    }
  }
  for (const [name, value] of Object.entries(now.attrs)) {
    if (name !== "value") setAttr(node, name, value, old.attrs[name]);
  }
  listen(node, now.events, view);
  patchChildren(node, old.children, now.children, view);
  if ("value" in now.attrs) setAttr(node, "value", now.attrs.value, old.attrs.value);
  return node;
}

function create(n, view) {
  if (n.text !== undefined) {
    return document.createTextNode(n.text);
  }
  const node = document.createElement(n.tag);
  for (const [name, value] of Object.entries(n.attrs)) {
    if (name !== "value") setAttr(node, name, value, undefined);
  }
  listen(node, n.events, view);
  for (const c of n.children) {
    node.appendChild(create(c, view));
  }
  if ("value" in n.attrs) setAttr(node, "value", n.attrs.value, undefined);
  return node;
}

/**
 * What the user edits, the `value` of an input, a textarea or a select, and
 * `checked`, are set as properties. `value` is set after the children, so
 * that a select has the option it names; elsewhere (an option, a button) it
 * is an attribute.
 */
function setAttr(node, name, value, old) {
  if (name === "value" && /^(input|textarea|select)$/i.test(node.tagName ?? "")) {
    if (node.value !== value) node.value = value;
  } else if (name === "checked") {
    node.checked = value !== "false";
  } else if (value !== old) {
    node.setAttribute(name, value);
  }
}

/** Points the element's events at their handlers, listening once per kind. */
function listen(node, events, view) {
  const state = (node.__ayu ??= { events: {}, listening: new Set() });
  state.events = events;
  for (const name of Object.keys(events)) {
    // A key's handler is `keydown:<key>`: one listener for `keydown`.
    const kind = name.split(":")[0];
    if (state.listening.has(kind)) continue;
    state.listening.add(kind);
    node.addEventListener(kind, (e) => {
      const now = node.__ayu.events;
      // A file input's files are read before its handler gets them.
      if (kind === "change" && now["change:files"] !== undefined) {
        view.pick(now["change:files"], [...(e.target?.files ?? [])]);
        return;
      }
      const handler = kind === "keydown" ? now[`keydown:${e.key}`] : now[kind];
      if (handler === undefined) return;
      if (kind === "submit") e.preventDefault();
      // What the event says: whether a checkbox is checked, the key, or
      // the value of what was edited.
      const target = e.target;
      const checkable = kind === "change" && /^(checkbox|radio)$/i.test(target?.type ?? "");
      const value = checkable
        ? String(Boolean(target.checked))
        : kind === "keydown"
          ? e.key
          : typeof target?.value === "string"
            ? target.value
            : "";
      view.dispatch(handler, value);
    });
  }
}

/**
 * Saves `bytes` as a file named `name` in a browser (`html.download`): a link
 * to them, clicked. Outside a browser there is nowhere to save it.
 */
function saveFile(name, type, bytes) {
  if (typeof document === "undefined") return;
  const url = URL.createObjectURL(new Blob([bytes], { type: type || "application/octet-stream" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url));
}

/** A page description as HTML text, for tests and debugging. */
export function toHtml(n) {
  const esc = (s) =>
    s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  if (n.text !== undefined) {
    return esc(n.text);
  }
  const attrs = Object.entries(n.attrs)
    .map(([k, v]) => ` ${k}="${esc(v)}"`)
    .join("");
  const events = Object.entries(n.events)
    .map(([k, v]) => ` on${k}="${v}"`)
    .join("");
  return `<${n.tag}${attrs}${events}>${n.children.map(toHtml).join("")}</${n.tag}>`;
}

async function instantiate(source, imports) {
  if (typeof source === "string" || source instanceof URL) {
    source = fetch(source);
  }
  if (source instanceof Promise || (typeof Response !== "undefined" && source instanceof Response)) {
    const response = await source;
    if (!response.ok) {
      throw new Error(`could not load ${response.url}: ${response.status}`);
    }
    if (WebAssembly.instantiateStreaming && response.headers.get("content-type") === "application/wasm") {
      return WebAssembly.instantiateStreaming(response, imports);
    }
    source = await response.arrayBuffer();
  }
  return WebAssembly.instantiate(source, imports);
}

/** A float as the command-line runner shows it: `2.0`, `inf`, `NaN`. */
function showFloat(x) {
  if (Number.isNaN(x)) return "NaN";
  if (!Number.isFinite(x)) return x > 0 ? "inf" : "-inf";
  return Number.isInteger(x) && Math.abs(x) < 1e16 ? x.toFixed(1) : String(x);
}

/** A string object: its length (u32) at offset 0, then its UTF-8 bytes. */
function readString(memory, ptr) {
  const len = new DataView(memory.buffer).getUint32(ptr, true);
  const bytes = new Uint8Array(memory.buffer, ptr + 4, len);
  // A shared memory (a program with threads) cannot be decoded in place.
  return decoder.decode(memory.buffer instanceof ArrayBuffer ? bytes : bytes.slice());
}

/** The message for the failed site the module recorded, if any. */
export function explain(module, instance) {
  const id = instance.exports.ayu_fail?.value ?? 0;
  if (id <= 0) {
    return null;
  }
  const section = WebAssembly.Module.customSections(module, "ayu:sites")[0];
  if (!section) {
    return `failed at site ${id}`;
  }
  const line = decoder.decode(section).split("\n")[id - 1];
  if (!line) {
    return `failed at site ${id}`;
  }
  const [kind, func, l, col, text] = line.split("\t");
  const at = `${l}:${col}`;
  const who = func.startsWith("test ") ? func : `'${func}'`;
  // A struct's invariant, which the function named for it requires.
  const bare = func.split(":").pop();
  if (kind === "requires" && bare.startsWith("invariant ")) {
    return `invariant failed at ${at}: a '${bare.slice(10)}' was built that breaks ${text}`;
  }
  switch (kind) {
    case "requires":
      return `precondition failed at ${at}: '${func}' requires ${text}; the caller passed arguments that break it`;
    case "ensures":
      return `postcondition failed at ${at}: ${who} ensures ${text}, but its result breaks it`;
    case "same":
      return `not the same at ${at}: ${who} gave another result than '${text}' does for its arguments`;
    case "assert":
      return `assertion failed at ${at} in ${who}`;
    case "divide":
      return `division by zero at ${at} in ${who}`;
    case "overflow":
      return `integer overflow in \`${text}\` at ${at} in ${who}`;
    case "shift":
      return `shift by ${instance.exports.ayu_fail_left.value} out of range in \`${text}\` at ${at} in ${who}`;
    case "invariant":
      return `loop invariant failed at ${at} in ${who}: ${text} does not hold`;
    case "decreases":
      return `loop measure failed at ${at} in ${who}: decreases ${text}, but it went below 0 or did not decrease`;
    case "assert_eq": {
      if (text === "unshown") {
        return `assertion failed at ${at} in ${who}: the two sides differ (implement Show for their type to see them)`;
      }
      const show = (v) => {
        switch (text) {
          case "shown":
            return readString(instance.exports.memory, Number(v));
          case "Bool":
            return String(v !== 0n);
          case "Float":
            return showFloat(new Float64Array(new BigInt64Array([v]).buffer)[0]);
          case "Char":
            return `'${String.fromCodePoint(Number(v))}'`;
          case "String":
            return JSON.stringify(readString(instance.exports.memory, Number(v)));
          default:
            return String(v);
        }
      };
      const left = show(instance.exports.ayu_fail_left.value);
      const right = show(instance.exports.ayu_fail_right.value);
      return `assertion failed at ${at} in ${who}: left = ${left}, right = ${right}`;
    }
    default:
      return `reached the unfinished hole ${text} in ${who} at ${at}; fill it in (\`ayu check\` shows what it needs)`;
  }
}
