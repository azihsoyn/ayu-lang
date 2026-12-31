// The Ayu runtime for the web: loads a module built with
// `ayu build --target web` and runs one of its exported functions.
//
//   import { run } from "./ayu.js";
//   await run("app.wasm", { print: (line) => console.log(line) });
//
// It supplies the host imports the module may have: `ayu:stdio` (printing;
// `eprint`'s lines go to the `eprint` option, `console.error` unless given),
// `ayu:dom` (drawing a page, for `std/browser`), `ayu:random`, `ayu:crypto`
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
// A web app (a `main` that returns a `std/browser` App) is started with `start`:
//
//   const app = await start("app.wasm", document.getElementById("app"));
//
// Its page is drawn into the element, and each event is handed back to the
// program, which draws the next page; only what changed is updated.
//
// An app's commands are carried out once the event is handled (or once it
// has started, for what `init` returns): `browser.after` sets a timer, which
// hands the app its message when it runs out; `browser.call` calls the page's
// own server with `fetch` (the `fetch` option, for a test), and hands the
// app the answer; and `browser.to_js` hands a value, as JSON, to the
// `onEmit(message, app)` option. What an app's state listens to (`browser.every`,
// `browser.page_key`, `browser.window_size`, and `browser.events` with an
// `EventSource`, or the `EventSource` option for a test) runs while the state says so. An app given
// `.js(from_js)` also hears from the page's JavaScript: `app.send(message)`
// hands it a value that must read as its type, or `send` throws.

// ayu:full {
/** The elements that came to listen to something since a page last looked. */
const listeners = new Set();
// ayu:full }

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
 * `sites` is the URL of the module's `ayu:sites`, for a module without
 * them (a page's: see `explained`), fetched with `fetch`.
 */
export async function run(source, options = {}) {
  const {
    entry = "main",
    args = [],
    print = console.log,
    eprint = console.error,
    debug = false,
    hashSeed = randomHashSeed(),
    sites,
    fetch: fetchFn,
  } = options;
  const { module, instance } = await load(source, print, null, eprint, debug, hashSeed);
  const fn = instance.exports[entry];
  if (typeof fn !== "function") {
    throw new Error(`no exported function named '${entry}' (did you mark it \`pub\`?)`);
  }
  try {
    return fn(...args.map((a) => BigInt(a)));
  } catch (e) {
    const failure = await explained(module, instance, sites, fetchFn);
    if (failure) {
      throw new AyuFailure(failure);
    }
    throw e;
  }
}

/**
 * Starts the web app at `source`: calls its `main`, which draws the first
 * page into `mount` (an element; or `null`, to keep only the description of
 * the page, as `app.tree`, which a page whose updates are compiled keeps
 * in a stand-in for the DOM, dom.js, beside this file). Returns the running app: `app.dispatch(handler,
 * value)` handles an event as the page does, `app.send(message)` hands the
 * app what the JavaScript has to say, and `app.html()` describes the page
 * as HTML text. `onEmit(message, app)` gets what the app asks for.
 * `app.pick(handler, files)` hands a file input's handler the files picked
 * (each with `name`, `type` and `arrayBuffer()`), as the page does; and
 * `onDownload(name, type, bytes)` gets a file the app hands the browser to
 * save (`browser.download`), saved by default. `sites` is as for `run`.
 */
/**
 * What a page's elements are made with: the document, or the stand-in of an
 * app started without an element (dom.js, see `start`).
 */
const docOf = (view) => view?.doc ?? globalThis.document;
const SVG = "http://www.w3.org/2000/svg";
/**
 * Whether what is made in `parent` is SVG: a browser draws an `<svg>`'s
 * elements only when they are made as SVG's, as reading HTML does.
 */
const drawsSvg = (parent) => parent?.namespaceURI === SVG && parent.localName !== "foreignObject";
/** The element `tag`, to go in `parent`. */
const elementIn = (parent, tag, doc) => {
  if (tag === "svg" || drawsSvg(parent)) return doc.createElementNS(SVG, tag);
  if (tag === "title") titles = true;
  return doc.createElement(tag);
};
/** Whether an app has drawn a `<title>`: only then is one looked for. */
let titles = false;

export async function start(source, mount, options = {}) {
  const {
    print = console.log,
    eprint = console.error,
    onFailure = (e) => console.error(e),
    onEmit = () => {},
    // ayu:full {
    onDownload = saveFile,
    // ayu:full }
    fetch: fetchFn = (...a) => globalThis.fetch(...a),
    EventSource: Source = globalThis.EventSource,
    kept,
    sites,
    modules = {},
    // ayu:full {
    answers = [],
    // ayu:full }
  } = options;
  const view = { mount, tree: [], value: "", bytes: new Uint8Array(0), emitted: [], fetch: fetchFn };
  // Started without an element (a test under Node): a page whose updates
  // are compiled changes its elements, so it is drawn into a stand-in for
  // them (dom.js, beside this file), made when it draws its first. A page
  // drawn by `view` is described as before.
  if (!mount) {
    view.standIn = await import("./dom.js").catch(() => null);
    view.doc = view.standIn?.document;
  }
  const { module, instance } = await load(source, print, view, eprint);
  const { main, ayu_dispatch } = instance.exports;
  if (typeof ayu_dispatch !== "function") {
    throw new Error("not a web app: `main` must return a std/browser App");
  }
  const guard = (f) => {
    try {
      return f();
    } catch (e) {
      const failure = explain(module, instance);
      throw failure ? new AyuFailure(failure) : e;
    }
  };
  // A failure as `onFailure` gets it: explained with the sites fetched,
  // for a module without them. (The app is gone once it fails, so what
  // explains it stays as it was.)
  const told = async (e) => {
    if (!(e instanceof AyuFailure) || sites === undefined || hasSites(module)) return e;
    return new AyuFailure((await explained(module, instance, sites, fetchFn)) ?? e.message);
  };
  // Shows the app's `<title>` as the page's: its first, as a browser takes the
  // first of a page. Without one the page has its own again, which a page
  // that the server drew says beside the app's.
  const doc = mount?.ownerDocument;
  let own = doc?.head?.querySelector("title")?.dataset?.page;
  let shown;
  const entitle = () => {
    if (!doc || (!titles && own === undefined)) return;
    own ??= doc.title;
    const title = [...mount.getElementsByTagName("title")].find((t) => t.namespaceURI !== SVG);
    const text = title ? title.textContent : own;
    if (text !== shown) doc.title = shown = text;
  };
  // What the app asked for while it ran, handed on once it is done, so
  // that `onEmit` may send the app a message; then what it refused.
  const flush = () => {
    entitle();
    // ayu:full {
    if (listeners.size > 0 || heardBy.size > 0) relisten();
    // Before the commands, so that a `browser.scroll_to` given with the new
    // page is what counts.
    if (arrived !== null) {
      const at = arrived;
      arrived = null;
      showFrom(at);
    }
    // ayu:full }
    const emitted = view.emitted;
    view.emitted = [];
    let refused = null;
    for (const [kind, text, bytes] of emitted) {
      // (Lines between `ayu:full` marks are left out of a page whose app
      // gives no commands and listens to nothing: see `web::lean`.)
      // ayu:full {
      if (kind === "out") {
        onEmit(JSON.parse(text), app);
        continue;
      }
      if (kind === "give") {
        // "download\n<type>\n<name>": the name last, as it may hold anything.
        const [, type] = text.split("\n", 2);
        const name = text.slice(text.indexOf("\n", text.indexOf("\n") + 1) + 1);
        onDownload(name, type, bytes);
        continue;
      }
      if (kind === "after") {
        // A timer: its number, and its milliseconds. Handler -2 hands the
        // number back when it runs out.
        const [id, ms] = text.split(" ");
        const timer = setTimeout(() => {
          waits.delete(id);
          view.dispatch(-2, id);
        }, Number(ms));
        waits.set(id, () => clearTimeout(timer));
        continue;
      }
      if (kind === "copy") {
        // A text for the clipboard, after its number: asked for here and now,
        // since a browser does it only right after a click or a key. Handler -2
        // hands back 1, or 0 where it is refused.
        const space = text.indexOf(" ");
        copyText(text.slice(space + 1)).then(
          () => view.dispatch(-2, `${text.slice(0, space)}\n1`),
          (e) => {
            console.warn(`navigator.clipboard: ${e?.message ?? e}`);
            view.dispatch(-2, `${text.slice(0, space)}\n0`);
          },
        );
        continue;
      }
      // ayu:jobs {
      if (kind === "run") {
        run(text, bytes);
        // (Started and stopped by the same event.)
        const number = text.split(" ")[1];
        if (emitted.some(([k, n]) => k === "stop" && n === number)) stop(number);
        continue;
      }
      if (kind === "stop") {
        stop(text);
        continue;
      }
      // ayu:jobs }
      if (kind === "cancel") {
        waits.get(text)?.();
        waits.delete(text);
        continue;
      }
      if (kind === "call" || kind === "listen" || kind === "unlisten") {
        ({ call, listen, unlisten })[kind](text);
        continue;
      }
      if (kind === "go" || kind === "replace") {
        go(text, kind === "replace");
        continue;
      }
      if (kind === "focus" || kind === "scroll" || kind === "reset") {
        reach(kind, text);
        continue;
      }
      if (kind === "twice") {
        console.error(`$for: two elements of the list have the key ${JSON.stringify(text)}, so an event of either changes nothing`);
        continue;
      }
      if (kind === "kept") {
        view.kept = text;
        continue;
      }
      // ayu:full }
      refused = text;
    }
    if (refused !== null) throw new Error(`the app refused what was sent: ${refused}`);
  };
  // ayu:full {
  // ayu:jobs {
  // Runs a job (`browser.run`), the function value at `job`, which waits at
  // each call it makes, while the page goes on. What it gives is handed back
  // as handler -9, its number, with `unpark` (-10 if it was stopped). Where
  // the browser cannot wait inside a module, its calls are refused and it runs
  // to its end at once.
  const run = (text, job) => {
    const { ayu_job } = instance.exports;
    // `number` is the job's (`browser.Job`), `id` what the app waits for.
    const [id, number] = text.split(" ");
    const it = { task: 0, stopped: false };
    jobs.set(number, it);
    view.host.starting = it;
    const go = canWait() ? WebAssembly.promising(ayu_job) : async (p) => ayu_job(p);
    const ended = go(job);
    view.host.starting = null;
    ended.then(
      (gave) => {
        jobs.delete(number);
        if (handle === null) return;
        view.park(gave);
        view.dispatch(it.stopped ? -10 : -9, id);
      },
      (e) => (e instanceof Stuck ? console.error(e.message) : view.failed(e)),
    );
  };
  // The jobs that have not ended, by their numbers.
  const jobs = new Map();
  // Stops the job `number` (`cancel`), if it has not ended.
  const stop = (number) => {
    const it = jobs.get(number);
    if (!it) return;
    it.stopped = true;
    view.host.cancel(it);
  };
  // A job or a task of one failed (a broken contract, an assertion): so does
  // the app, as when an event fails.
  view.failed = (e) => {
    handle = null;
    const failure = explain(module, instance);
    told(failure ? new AyuFailure(failure) : e).then(onFailure);
  };
  // ayu:jobs }
  // How to stop each timer and call the app waits for (`browser.Request`), by
  // its number.
  const waits = new Map();
  const copyText = async (text) => {
    const { clipboard } = (win() ?? globalThis).navigator ?? {};
    if (!clipboard) throw new Error("this page has none: it takes HTTPS, or localhost");
    await clipboard.writeText(text);
  };
  // What the app itself listens to: "url", the page's address.
  const listening = new Map();
  const win = () => mount?.ownerDocument?.defaultView ?? globalThis.window;
  const address = () => {
    // (Outside a page, in a test say, an app starts at `/`.)
    if (listening.has("url")) view.dispatch(-3, `url ${win()?.location?.href ?? "http://localhost/"}`);
  };
  // A path of the page's own server, put in the page's address (`browser.go`,
  // `browser.replace`, a click on an `html.link`) without loading a page.
  const go = (path, instead) => {
    const w = win();
    if (!ownPath(path) || !w?.history) return;
    w.history[instead ? "replaceState" : "pushState"](null, "", path);
    if (!instead && listening.has("url")) arrived = path;
    address();
  };
  // The path just gone to, until its page is drawn and shown from its top,
  // as a browser shows a page it loads; or `null`. Back and forward are not
  // such: the browser puts the page back where it was. Nor is `replace`,
  // which says the same place another way.
  let arrived = null;
  const showFrom = (path) => {
    const w = win();
    const hash = path.indexOf("#");
    let part = null;
    if (hash >= 0) {
      const id = path.slice(hash + 1);
      try {
        part = w.document?.getElementById(decodeURIComponent(id));
      } catch {
        // Not an encoded name: no element has it.
      }
    }
    if (part) part.scrollIntoView();
    else w.scrollTo?.({ top: 0, left: 0, behavior: "instant" });
  };
  // Puts the focus on the app's element with this `id` (`browser.focus`),
  // scrolls to it (`browser.scroll_to`), or puts the form it is back as drawn
  // (`browser.reset`). Only an element of the app is looked for, so the rest
  // of the page is left alone.
  const reach = (kind, id) => {
    if (!mount) return;
    const el = mount.querySelector(`[id="${CSS.escape(id)}"]`);
    if (!el) {
      console.warn(`browser.${kind === "scroll" ? "scroll_to" : kind}: the app shows no element with the id ${JSON.stringify(id)}`);
    } else if (kind === "scroll") {
      el.scrollIntoView();
    } else if (kind === "reset") {
      const Form = win()?.HTMLFormElement;
      if (!Form || !(el instanceof Form)) {
        console.warn(`browser.reset: the element with the id ${JSON.stringify(id)} is not a form`);
        return;
      }
      // Asked of the prototype: an input named "reset" or "elements" hides
      // the form's own.
      Form.prototype.reset.call(el);
      // The browser puts back what attributes say; what the app drew as a
      // property (`setAttr`) it does not know.
      for (const n of Reflect.get(Form.prototype, "elements", el)) {
        if (n.__ayuValue !== undefined) n.value = n.__ayuValue;
        if (n.__ayuChecked !== undefined) n.checked = n.__ayuChecked;
      }
    } else {
      el.focus();
      if (!el.matches(":focus") && el.getRootNode().activeElement !== el) {
        console.warn(`browser.focus: the element with the id ${JSON.stringify(id)} does not take the focus (is it disabled or hidden, or does it need a tabindex?)`);
      }
    }
  };
  // Starts listening to `what`, handing `said` what comes; gives how to stop.
  const hear = (what, said, node) => {
    const space = what.indexOf(" ");
    const kind = what.slice(0, space);
    const arg = what.slice(space + 1);
    const w = win();
    if (kind === "every") {
      const timer = setInterval(() => said(""), Number(arg));
      return () => clearInterval(timer);
    }
    if (kind === "key") {
      const doc = mount?.ownerDocument ?? globalThis.document;
      const onKey = (e) => {
        if (e.key === arg && !composing("keydown", e)) said("");
      };
      doc?.addEventListener?.("keydown", onKey);
      return () => doc?.removeEventListener?.("keydown", onKey);
    }
    if (kind === "mount") {
      const at = mounted(node, said);
      return Object.assign(() => at.stop(), { again: at.again });
    }
    if (what === "size" && w?.addEventListener) {
      const size = () => said(`${Math.round(w.innerWidth)} ${Math.round(w.innerHeight)}`);
      w.addEventListener("resize", size);
      // The size it starts in, once the event that asked is handled.
      const first = setTimeout(size, 0);
      return () => {
        clearTimeout(first);
        w.removeEventListener("resize", size);
      };
    }
    // Only the page's own server, as for a call. The browser connects
    // again by itself when the connection drops.
    if (kind === "events" && ownPath(arg) && typeof Source === "function") {
      const source = new Source(arg);
      source.onmessage = (e) => said(e.data);
      return () => source.close();
    }
    return () => {};
  };
  // What std/js holds of JavaScript's for an element (`ayu:mount`), by number:
  // its values, and the app's functions JavaScript may call.
  let held = null;
  // A function that JavaScript let go of is let go of here too.
  const finals = typeof FinalizationRegistry === "function" && new FinalizationRegistry(([it, n]) => it.forget(n));
  const mounted = (node, said) => {
    const it = { values: new Map([[1, node]]), next: 2, owned: new Map(), functions: [], given: [], kept: 0, undo: 0, gone: false, called: null };
    it.hold = (x) => (it.values.set(it.next, x), it.next++);
    // `said` runs the app, whose calls of std/js are about `it`.
    it.say = (text) => {
      if (it.gone) return;
      held = it;
      try {
        said(text);
      } finally {
        held = null;
      }
    };
    // A value is let go of once only the page has its number: what a function
    // made on the way, and what the one after it no longer keeps.
    it.sweep = () => queueMicrotask(() => {
      const alone = [];
      for (const [n, p] of it.owned) {
        if (view.holders(p) !== 1) continue;
        alone.push(p);
        it.owned.delete(n);
        it.values.delete(n);
      }
      if (!alone.length || handle === null) return;
      view.alone = alone;
      view.dispatch(-13, String(alone.length));
    });
    const run = (what) => queueMicrotask(() => {
      if (it.gone || it.broken) return;
      it.say(what);
      it.sweep();
    });
    queueMicrotask(() => {
      it.say("mount\n1");
      it.sweep();
    });
    // What the functions of `node` read has changed, from `was` to `now`:
    // whether that is seen to without making it again.
    it.again = (was, now) => {
      const [updates, main, undo] = JSON.parse(now.slice(6));
      const [, main0, undo0] = JSON.parse(was.slice(6));
      if (main !== main0 && !updates) return false;
      if (main !== main0) run("update");
      else if (undo !== undo0) run("keep");
      return true;
    };
    const drop = (p, handler) => {
      if (!p || handle === null) return;
      view.park(p);
      const was = held;
      held = it;
      try {
        view.dispatch(handler, "");
      } finally {
        held = was;
      }
    };
    it.drop = (p) => queueMicrotask(() => drop(p, -12));
    it.forget = (n) => {
      if (--it.given[n] || it.gone) return;
      drop(it.functions[n], -12);
      it.functions[n] = 0;
      it.sweep();
    };
    it.stop = () => {
      queueMicrotask(() => {
        if (it.gone) return;
        // (After an error, what there is to undo is what it made, if it did.)
        it.undoing = true;
        const made = [...it.owned].some(([n, p]) => view.holders(p) > 1 && it.values.get(n) != null);
        drop(it.undo, it.broken && !made ? -12 : -11);
        it.gone = true;
        for (const p of [it.kept, ...it.functions]) drop(p, -12);
        it.sweep();
      });
    };
    return it;
  };
  const hold = (x) => String(held.hold(x));
  view.own = (n, p) => held.owned.set(n, p);
  // An `Arg` of std/js.
  const given = (a) => {
    if ("$js" in a) return held.values.get(a.$js);
    if ("$data" in a) return a.$data;
    if ("$array" in a) return a.$array.map(given);
    if ("$object" in a) return Object.fromEntries(a.$object.map(([k, v]) => [k, given(v)]));
    const it = held;
    const n = a.$function;
    // (Not in the middle of what the app does: once that is over.)
    const f = (...args) => {
      const call = () => {
        if (it.gone || it.broken) return;
        const ids = args.map(it.hold);
        it.called = n;
        it.say(`call\n${ids.join(" ")}`);
        it.sweep();
      };
      if (held || handle === null) queueMicrotask(call);
      else call();
    };
    it.given[n] = (it.given[n] ?? 0) + 1;
    if (finals) finals.register(f, [it, n]);
    return f;
  };
  // An error of JavaScript's ends what `held` does with it, not the app: it is
  // said once, and from then on each value asked for is `undefined`, but for
  // what undoes it. (The app's code cannot be left in the middle: it goes on
  // with that, and std/js drops what it gives.)
  view.js = (op, args, parked) => {
    const it = held;
    const calls = op === "import" || op === "get" || op === "call" || op === "new" || op === "of";
    if (op === "broken") return it.broken ? "1" : "";
    if (!calls) return asked(op, args, parked);
    if (it.broken && !it.undoing) return hold(undefined);
    try {
      return asked(op, args, parked);
    } catch (e) {
      if (!it.broken) Promise.resolve(op === "import" || op === "of" ? e : placed(e, args.at(-1))).then(onFailure);
      it.broken = true;
      return hold(undefined);
    }
  };
  // `e`, saying where in the program the call is: `at`. (A new one: the text
  // of an error's stack, which the console shows, is made with the error.)
  const placed = (e, at) => {
    const said = new Error(`${e?.message ?? e} (at ${at})`, { cause: e });
    if (e?.name) said.name = e.name;
    return said;
  };
  const asked = (op, args, parked) => {
    const [id, ...rest] = args;
    if (op === "import") return hold(modules[id]);
    if (op === "of") return hold(given(id));
    if (op === "bytes") return hold(id);
    if (op === "floats") return hold(Array.from(new Float64Array(id.buffer)));
    if (op === "get") return hold(held.values.get(id)?.[rest[0]]);
    // (Said by the name the program has: this code's own says nothing.)
    const callable = (f, name) => {
      if (typeof f !== "function") throw new TypeError(`${name} is not a function of the JavaScript value it is called on`);
      return f;
    };
    if (op === "call") {
      const on = held.values.get(id);
      return hold(callable(on?.[rest[0]], rest[0]).apply(on, given(rest[1])));
    }
    if (op === "new") return hold(new (callable(held.values.get(id), "new"))(...given(rest[0])));
    const v = held.values.get(id);
    if (op === "int") return Number.isSafeInteger(v) ? `=${v}` : "";
    if (op === "float") return Number.isFinite(v) ? `=${v}` : "";
    if (op === "bool") return typeof v === "boolean" ? `=${v}` : "";
    if (op === "text") return typeof v === "string" ? `=${v}` : "";
    if (op === "function") return String(held.functions.push(parked) - 1);
    if (op === "made") held.kept = parked;
    if (op === "kept") {
      view.park(held.kept);
      held.kept = 0;
    }
    if (op === "undo") {
      if (held.undo) held.drop(held.undo);
      held.undo = parked;
    }
    if (op === "keep") held.functions[held.called] = parked;
    if (op === "take") {
      view.park(held.functions[held.called]);
      held.functions[held.called] = 0;
    }
    return "";
  };
  // The page's `Listener`s (`browser.every` and the like), the elements that
  // stand for them: each with what it listens to and how to stop. One starts
  // when its element comes to the page and stops when the element has gone,
  // or says something else.
  const heardBy = new Map();
  const relisten = () => {
    for (const [node, had] of heardBy) {
      const here = within(node, mount ?? view.mount);
      const what = node.__ayuListen;
      if (here && what !== had.what && what?.startsWith("mount ") && had.stop.again?.(had.what, what)) {
        had.what = what;
        continue;
      }
      if (!here || what !== had.what) {
        had.stop();
        heardBy.delete(node);
      }
    }
    for (const node of listeners) {
      if (heardBy.has(node) || node.__ayuListen === undefined || !within(node, mount ?? view.mount)) continue;
      const what = node.__ayuListen;
      const said = (text) => {
        const n = node.__ayu?.events["ayu:heard"];
        if (n !== undefined) view.dispatch(n, text);
        else view.dispatch(-6, `ayu:heard\n${node.__ayuAt ?? shapeEvents(node).at}\n${text}`);
      };
      heardBy.set(node, { what, stop: hear(what, said, node) });
    }
    listeners.clear();
  };
  // The page's address, for an app whose `opened` hears it: handler -3, "url
  // <address>", once at the start and after each change.
  const listen = (what) => {
    if (listening.has(what)) return;
    const w = win();
    // A click on a link `html.link` made, without a key held or another
    // button (which open it elsewhere), stays on the page.
    const click = (e) => {
      const a = e.target?.closest?.("a[data-ayu-go]");
      if (!a || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const path = a.getAttribute("href") ?? "";
      if (!ownPath(path)) return;
      e.preventDefault();
      go(path, false);
    };
    w?.addEventListener?.("popstate", address);
    w?.document?.addEventListener("click", click);
    // Where the page is as it starts, once what asked is handled and
    // before the page is painted.
    let first = true;
    queueMicrotask(() => first && address());
    listening.set(what, () => {
      first = false;
      w?.removeEventListener?.("popstate", address);
      w?.document?.removeEventListener("click", click);
    });
  };
  const unlisten = (what) => {
    listening.get(what)?.();
    listening.delete(what);
  };
  // A call to the page's own server (`browser.call`): "<number> <METHOD>
  // <url>", then a line with the body as JSON if there is one. The answer is
  // handed back as handler -2: the number, its status (0 if the network
  // failed) and its body, a line each, the body last and whole. A body sent
  // as bytes (`application/octet-stream`: an endpoint that answers `Bytes`)
  // is handed back as they are, as handler -7: the number, the status and
  // how many bytes there are, which the module takes (`dom_take`). A
  // success's body of JSON comes the same way, as handler -8: as its bytes,
  // which the module reads as they are, so that it is never made a string
  // here and encoded again there. One that is cancelled hands back nothing.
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
    const stop = new AbortController();
    const init = { method, headers: { Accept: "application/json, application/octet-stream" }, signal: stop.signal };
    waits.set(id, () => stop.abort());
    if (body !== undefined) {
      init.body = body;
      init.headers["Content-Type"] = "application/json";
    }
    // What the server answered already, as it drew the page (`browser.pages`):
    // given at once, before the page is painted.
    const known = method === "GET" ? ready.findIndex((a) => a.url === url) : -1;
    if (known >= 0) {
      const [{ status, json, body: said }] = ready.splice(known, 1);
      waits.delete(id);
      if (!json) return answer(status, said);
      view.bytes = new TextEncoder().encode(said);
      try {
        view.dispatch(-8, `${id}\n${status}\n${view.bytes.length}`);
      } finally {
        view.bytes = new Uint8Array(0);
      }
      return;
    }
    Promise.resolve()
      .then(() => fetchFn(url, init))
      .then(
        async (res) => {
          const type = res.headers?.get?.("Content-Type") ?? "";
          const handler = !res.ok || !res.arrayBuffer
            ? 0
            : /^application\/octet-stream\b/i.test(type)
              ? -7
              : /^application\/json\b/i.test(type)
                ? -8
                : 0;
          if (!handler) {
            const said = await res.text();
            return () => answer(res.status, said);
          }
          const bytes = new Uint8Array(await res.arrayBuffer());
          return () => {
            view.bytes = bytes;
            try {
              view.dispatch(handler, `${id}\n${res.status}\n${bytes.length}`);
            } finally {
              view.bytes = new Uint8Array(0);
            }
          };
        },
      )
      // The connection may fail with the body half come, too.
      .catch((e) => () => answer(0, String(e?.message ?? e)))
      .then((hand) => {
        if (waits.delete(id)) hand();
      });
  };
  // A page the server drew is there before its app: what was done in it
  // meanwhile goes on in the page the app draws in its place.
  let ready = [...answers];
  const resume = mount?.firstChild ? leftIn(mount) : null;
  // ayu:full }
  let handle;
  try {
    handle = guard(() => main());
  } catch (e) {
    throw await told(e);
  }
  const app = {
    // (A page drawn into the stand-in is described from it, its events
    // numbered in order, as `view` numbers them.)
    get tree() {
      return view.standIn && view.mount ? view.standIn.describe(view.mount, shapeEvents).tree : view.tree;
    },
    html: () => app.tree.map(toHtml).join(""),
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
      // An event of a page drawn into the stand-in: the element's, as the
      // page's listener sends it.
      if (handler >= 0 && view.standIn && view.mount) {
        const [n, kind] = view.standIn.describe(view.mount, shapeEvents).events[handler] ?? [];
        if (!n) return;
        value = `${kind}\n${n.__ayuAt ?? shapeEvents(n).at}\n${value}`;
        handler = -6;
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
      told(e).then(onFailure);
    }
  };
  // ayu:full {
  // Once the app is at the page's address (see `listen`), in the same turn,
  // so that nothing half drawn is painted.
  if (resume) queueMicrotask(resume);
  queueMicrotask(() => {
    ready = [];
  });
  // ayu:full }
  // The files picked in a file input (`ayu:onfile`), each read whole and handed
  // to its handler in order: how many bytes, its type and its name, a line
  // each, the name last; the module takes the bytes (`dom_take`).
  view.pick = async (handler, files, before = "") => {
    for (const file of files) {
      const bytes = new Uint8Array(await file.arrayBuffer());
      view.bytes = bytes;
      try {
        view.dispatch(handler, `${before}${bytes.length}\n${file.type ?? ""}\n${file.name ?? ""}`);
      } finally {
        view.bytes = new Uint8Array(0);
      }
    }
  };
  app.pick = (handler, files) => {
    // As `app.dispatch`: an event of a page drawn into the stand-in is its
    // element's.
    const [n, kind] = view.standIn && view.mount ? (view.standIn.describe(view.mount, shapeEvents).events[handler] ?? []) : [];
    return n ? view.pick(-6, files, `${kind}\n${n.__ayuAt ?? shapeEvents(n).at}\n`) : view.pick(handler, files);
  };
  // A state kept across a reload (`ayu dev`): handler -4 goes on from it, if
  // the app keeps its state and the text still reads as its type.
  if (typeof kept === "string") {
    try {
      app.dispatch(-4, kept);
    } catch (e) {
      throw await told(e);
    }
  }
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
  // ayu:jobs {
  host.exports = instance.exports;
  host.failed = (e) => view?.failed?.(e);
  host.ready();
  // ayu:jobs }
  // A page built with `--debug` counts the elements it copies.
  if (view && instance.exports.ayu_copied) view.copied = instance.exports.ayu_copied;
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
// The CRC-32 table of gzip, zip and PNG (polynomial 0xEDB88320).
const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

export function hostImports(print = console.log, view = null, eprint = console.error) {
  const host = { memory: null, imports: null, fetch: (...a) => (view?.fetch ?? globalThis.fetch)(...a) };
  // A string literal (its reference count, before it, is negative) never
  // changes and is never freed: it is read once.
  const literals = new Map();
  let view32 = null;
  const str = (ptr) => {
    const buffer = host.memory.buffer;
    if (view32?.buffer !== buffer) view32 = new DataView(buffer);
    if (ptr >= 4 && view32.getInt32(ptr - 4, true) < 0) {
      let s = literals.get(ptr);
      if (s === undefined) {
        s = readString(host.memory, ptr);
        literals.set(ptr, s);
      }
      return s;
    }
    return readString(host.memory, ptr);
  };
  // The shapes of list elements, by where their text is; those of elements
  // in an `<svg>` apart, as the same text makes other elements there.
  const shapes = new Map();
  const svgShapes = new Map();
  // The element that what an operation draws goes in.
  const into = (op) => (op.attrs?.do === "replace" ? op.target?.parentNode : op.target);
  // The page being described: a stack of open elements.
  let stack = [{ children: [] }];
  // What `dom_park` holds (see `park`).
  let parked = 0;
  let before = 0;
  // ayu:jobs {
  let jobsMade = 0;
  // ayu:jobs }
  const top = () => stack[stack.length - 1];
  const imports = {
    "ayu:stdio": {
      print: (v) => print(String(v)),
      print_str: (ptr) => print(str(ptr)),
      eprint: (ptr) => eprint(str(ptr)),
    },
    "ayu:dom": {
      open: (tag) => {
        const t = str(tag);
        const parent = top();
        // An element of a list that has a shape: the shape,
        // copied, and its values (see `rowOf`).
        if (t === "ayu:row" || t === "ayu:rows") {
          stack.push({ tag: t, row: true, tpl: null, values: "" });
          return;
        }
        // A text operation in one attribute (`text_op`).
        if (t === "ayu:t") {
          const op = { tag: "ayu:op", attrs: { do: "text" }, events: {}, children: [], packed: true };
          parent.children.push(op);
          stack.push(op);
          return;
        }
        // What an operation of a derived page draws is
        // made as elements at once: nothing compares it with a description.
        if (
          (parent.real || (parent.tag === "ayu:op" && t !== "ayu:op")) &&
          (view?.mount || (view?.standIn && (view.mount = view.standIn.mount())))
        ) {
          const node = elementIn(parent.real ?? into(parent), t, docOf(view));
          const el = { tag: t, real: node, events: {}, value: undefined, children: [] };
          if (parent.real) parent.real.appendChild(node);
          else parent.children.push(el);
          stack.push(el);
          return;
        }
        const el = { tag: t, attrs: {}, events: {}, children: [] };
        parent.children.push(el);
        stack.push(el);
      },
      attr: (name, value) => {
        const n = str(name);
        if (top().packed) {
          const v = str(value);
          const a = v.indexOf("\0");
          const b = v.indexOf("\0", a + 1);
          const op = top();
          op.attrs.at = v.slice(0, a);
          op.attrs.index = v.slice(a + 1, b);
          op.attrs.value = v.slice(b + 1);
          op.target = view ? addressed(view, op.attrs.at) : undefined;
          return;
        }
        if (top().row) {
          // A shape is the same string each time: read and made once.
          if (n === "tpl") {
            const op = stack[stack.length - 2];
            const parent = op.real ?? into(op);
            const made = drawsSvg(parent) ? svgShapes : shapes;
            let tpl = made.get(value);
            if (tpl === undefined) made.set(value, (tpl = shapeOf(str(value), docOf(view), parent)));
            top().tpl = tpl;
          } else top().values = str(value);
          return;
        }
        const real = top().real;
        if (real) {
          if (n === "ayu:key") real.__ayuKey = str(value);
          else if (n === "ayu:at") {
            real.__ayuAt = str(value);
            (view.at ??= new Map()).set(real.__ayuAt, real);
          } else if (n.startsWith("ayu:on:")) top().events[n.slice(7)] = "@";
          else if (n === "value") top().value = str(value);
          else setAttr(real, n, str(value));
          return;
        }
        // `ayu:key` is no attribute's name: it is the element's key.
        if (n === "ayu:key") top().key = str(value);
        // A derived page's address of an element, and its
        // events, sent back with the address.
        else if (n === "ayu:at") top().at = str(value);
        else if (n.startsWith("ayu:on:")) top().events[n.slice(7)] = "@";
        else {
          top().attrs[n] = str(value);
          // An operation's element, found now: what the operation draws may
          // take its address.
          if (n === "at" && top().tag === "ayu:op") top().target = view ? addressed(view, top().attrs.at) : undefined;
        }
      },
      on: (event, handler) => {
        top().events[str(event)] = Number(handler);
      },
      // What std/browser holds while an event runs (`dom_park`): a value of
      // its own, as a pointer, with a reference that `unpark` gives back.
      park: (p) => {
        before = parked;
        parked = p;
      },
      // Nothing held: `browser.fetch` was called by neither an event nor
      // `opened` of an app made with `browser.page_app`.
      unpark: () => {
        if (view?.alone?.length) return view.alone.pop();
        if (parked === 0) throw new Error("browser.fetch is called by an event, or by `opened`, of an app made with browser.page_app");
        const p = parked;
        parked = 0;
        return p;
      },
      text: (ptr) => {
        const real = top().real;
        if (real) real.appendChild(docOf(view).createTextNode(str(ptr)));
        else top().children.push({ text: str(ptr) });
      },
      close: () => {
        const el = stack.pop();
        if (el.row) {
          const parent = top();
          // One or more elements: each one's address, key and values, all
          // after one another.
          const vs = el.values.split("\0");
          const width = 2 + el.tpl.width;
          for (let off = 0; off < vs.length; off += width) {
            const node = rowOf(el.tpl, vs, off, view);
            if (parent.real) parent.real.appendChild(node);
            else parent.children.push({ tag: el.tpl.tag, real: node, events: {}, children: [] });
          }
          if (parent.real) rowsIn(view, parent.real);
          return;
        }
        if (el.real) {
          if (Object.keys(el.events).length) delegate(el.real, el.events, view);
          if (el.value !== undefined) setAttr(el.real, "value", el.value);
        }
      },
      commit: () => {
        const tree = stack[0].children;
        stack = [{ children: [] }];
        if (view) {
          // A derived page sends what changed, as operations.
          if (tree[0]?.tag === "ayu:op") {
            if (view.mount) applyOps(view.mount, tree, view);
            return;
          }
          // ayu:full {
          if (view.mount) {
            patchChildren(view.mount, view.tree, tree, view);
          }
          view.tree = tree;
          // ayu:full }
        }
      },
      // `kind` is "out", JSON for `onEmit`; "after", a timer's number and
      // milliseconds; "call", a call to the page's server; "cancel", the
      // number of one of these, to stop it; "go" and "replace", a path;
      // "focus" and "scroll", an element's `id`; "listen" and "unlisten", what the
      // app listens to; or "refused", why what was sent is not a message.
      emit: (kind, text) => {
        const what = str(kind);
        // ayu:full {
        // The site's storage, at once: what is read is the value next, with a
        // mark before it, so that an empty text is told from none. (What the
        // event said has been read by then.)
        if (/^(get_item$|remove_item$|set_item )/.test(what)) {
          const kept = stored(view, what, str(text));
          if (view && what === "get_item") view.value = kept == null ? "" : `=${kept}`;
          return;
        }
        // ayu:full }
        // ayu:full {
        // A value of JavaScript's, asked for by std/js: the answer is the
        // value next. The function that `park` holds goes with some of them.
        if (what === "js") {
          const [op, ...args] = JSON.parse(str(text));
          if (view) view.value = view.js(op, args, parked);
          if (op === "function" || op === "undo" || op === "keep" || op === "made") parked = 0;
          return;
        }
        // The text of a value's number, which `park` holds until the program
        // has it no more. (What was held before it is as it was.)
        if (what === "own") {
          view?.own(Number(str(text)), parked);
          parked = before;
          return;
        }
        // ayu:full }
        // ayu:jobs {
        // A number for the job that `browser.run` makes, read as the value.
        // (What the event said has been read by then.)
        if (what === "job") {
          jobsMade += 1;
          if (view) view.value = String(jobsMade);
          return;
        }
        // A job to run, which `park` holds.
        if (what === "run") {
          view?.emitted?.push([what, str(text), parked]);
          parked = 0;
          return;
        }
        // ayu:jobs }
        if (view) view.emitted?.push([what, str(text)]);
      },
      // Bytes as they are, copied out (a `Bytes`: its length at offset 0,
      // the bytes from 8), with what to do with them: "download\n<type>\n
      // <name>", a file to save.
      give: (text, ptr) => {
        if (!view) return;
        const len = new DataView(host.memory.buffer).getUint32(ptr, true);
        const bytes = new Uint8Array(host.memory.buffer, ptr + 8, len).slice();
        // ayu:full {
        // For std/js: the number it is held by is the value next.
        if (str(text).startsWith("js ")) {
          view.value = view.js(str(text).slice(3), [bytes]);
          return;
        }
        // ayu:full }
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
        // std/gzip's CRC-32 (`c` inverted, as it keeps it), over the
        // bytes of the `Bytes` at `data` from `from` up to `to`.
        crc32_update: (c, data, from, to) => {
          const view = new DataView(host.memory.buffer);
          const len = view.getUint32(data, true);
          const bytes = new Uint8Array(host.memory.buffer, data + 8, len);
          const end = Math.min(Number(to), len);
          let sum = Number(BigInt.asUintN(32, c)) >>> 0;
          for (let i = Math.max(Number(from), 0); i < end; i++) {
            sum = CRC_TABLE[(sum ^ bytes[i]) & 255] ^ (sum >>> 8);
          }
          return BigInt(sum >>> 0);
        },
        // Where a JSON value that std/json skips ends: not decided here, so
        // std/json checks it in Wasm, as it does without the host's vectors.
        json_value_end: () => -2n,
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
  // ayu:full {
  if (view) {
    view.park = imports["ayu:dom"].park;
    // How many hold what is at `p` in the program's memory (its header).
    view.holders = (p) => new DataView(host.memory.buffer).getInt32(p - 4, true);
  }
  // ayu:full }
  // ayu:jobs {
  if (view) view.host = host;
  taskImports(host, imports);
  imports["ayu:net"] = netImports(host);
  // ayu:jobs }
  host.imports = imports;
  return host;
}

// ayu:jobs {
/** Whether this browser can wait for a promise inside a module (JSPI). */
const canWait = () => typeof WebAssembly.Suspending === "function" && typeof WebAssembly.promising === "function";

/**
 * The tasks of a page's jobs (`spawn` in `browser.run`). They run one at a
 * time in the page's one instance, and change places where one waits: for a
 * task, for a channel, for the time (`sleep`) or for a server. What waits is
 * in `host.waiting`, each with where it waits (an address of the memory, or
 * -1) and `wake`, which lets it look again at what it waits for.
 *
 * As a wait starts, the globals of the running task get their first values
 * (`leave`), for the event or the task that runs next; the module puts the
 * task's own back when it goes on (`page_wait_function` in src/codegen.rs).
 *
 * A browser that cannot wait inside a module runs each task to its end where
 * something would wait for it: its calls are refused at once.
 */
function taskImports(host, imports) {
  const waiting = (host.waiting = new Set());
  const wakeAll = () => {
    for (const w of [...waiting]) w.wake();
  };
  // Tasks started and not yet running.
  const started = [];
  let first = null;
  const leave = () => {
    const { ayu_task, ayu_task_deadline, ayu_task_log } = host.exports;
    const task = ayu_task?.value ?? 0;
    if (ayu_task) ayu_task.value = 0;
    if (ayu_task_deadline) ayu_task_deadline.value = 0n;
    if (ayu_task_log) ayu_task_log.value = first;
    return task;
  };
  host.leave = leave;
  host.ready = () => {
    first = host.exports.ayu_task_log?.value;
  };
  // Whether `task` or one above it is cancelled, or its deadline has passed
  // (`ayu.cancelled`; the offsets are src/codegen.rs's TASK_...).
  host.cancelled = (task) => {
    const memory = new DataView(host.memory.buffer);
    const deadline = task ? memory.getBigInt64(task + 56, true) : 0n;
    if (deadline !== 0n && passed(deadline)) return true;
    for (let t = task; t; t = memory.getUint32(t + 44, true)) {
      if (memory.getInt32(t + 40, true)) return true;
    }
    return false;
  };
  // The jobs of an app that stops them, by the task each runs in: the first
  // task started as the job starts (`run_job_apart`). `host.starting` is the
  // job being started, if one is.
  const own = new Map();
  // Cancels the task of the job `it`, as `task.cancel()` does. (Its record is
  // the module's to free once it has ended: `it.task` is 0 from then on.)
  host.cancel = (it) => {
    if (!it.task) return;
    new DataView(host.memory.buffer).setInt32(it.task + 40, 1, true);
    wakeAll();
  };
  // Waits at `addr` until it is woken, or `ms` have passed.
  const park = (addr, ms) =>
    new Promise((resolve) => {
      // (A browser's timer takes no more than 2^31 - 1 ms.)
      const timer = ms === undefined ? 0 : setTimeout(() => w.wake(), Math.min(Math.ceil(ms), 0x7fffffff));
      const w = {
        addr,
        wake: () => {
          clearTimeout(timer);
          if (waiting.delete(w)) resolve();
        },
      };
      waiting.add(w);
    });
  const same = (at, wide, expected) => {
    const memory = new DataView(host.memory.buffer);
    return (wide ? memory.getBigInt64(at, true) : BigInt(memory.getUint32(at, true))) === expected;
  };
  const clock = () => BigInt(Math.round(performance.now() * 1e6));
  const passed = (at) => clock() >= at;
  const can = canWait();
  const runNext = () => {
    const task = started.shift();
    if (task === undefined) throw new Stuck("a job waits for what only another task can do, and this browser cannot wait inside a page's module (it has no JSPI)");
    host.exports.wasi_thread_start(1, task);
  };
  const waits = (f) => (can ? new WebAssembly.Suspending(f) : f);
  imports["ayu:sched"] = {
    wait: waits(
      can
        ? (addr, expected, offset, wide) => {
            leave();
            const at = (addr + offset) >>> 0;
            return same(at, wide, expected) ? park(at) : undefined;
          }
        : (addr, expected, offset, wide) => {
            leave();
            while (same((addr + offset) >>> 0, wide, expected)) runNext();
          },
    ),
    // (At address -1, from `task.cancel()`: every task that waits.)
    notify: (addr, offset) => {
      const at = (addr + offset) >>> 0;
      // (A task that has ended wakes who waits at its record's start.)
      if (own.has(at)) {
        own.get(at).task = 0;
        own.delete(at);
      }
      for (const w of [...waiting]) if (w.addr === at || at === 0xffffffff) w.wake();
    },
    // A loop that asks whether it is cancelled lets the page go on.
    idle: waits(() => {
      leave();
      if (can) return park(-1, 0);
      if (started.length) runNext();
    }),
  };
  imports.wasi = {
    "thread-spawn": (task) => {
      if (host.starting) {
        host.starting.task = task;
        own.set(task, host.starting);
        host.starting = null;
      }
      if (can) {
        // Once the task that started it waits or ends.
        queueMicrotask(() => WebAssembly.promising(host.exports.wasi_thread_start)(1, task).catch((e) => host.failed(e)));
      } else {
        started.push(task);
      }
      return 1;
    },
  };
  Object.assign(imports["ayu:clock"], {
    sleep: waits((ns) => {
      const task = leave();
      if (!can) return;
      const until = performance.now() + Number(ns) / 1e6;
      const on = () => {
        const left = until - performance.now();
        return left <= 0 || host.cancelled(task) ? undefined : park(-1, left).then(on);
      };
      return on();
    }),
    // `school(deadline: d)`: when it is, and those who wait look again then.
    deadline: (ns) => {
      const at = clock() + (ns > 0n ? ns : 0n);
      const ring = () => {
        const left = Number(at - clock()) / 1e6;
        if (left > 0) setTimeout(ring, Math.min(Math.ceil(left), 0x7fffffff));
        else wakeAll();
      };
      ring();
      return at > 0n ? at : 1n;
    },
    passed: (at) => (passed(at) ? 1 : 0),
  });
}

/** Thrown into a job that can never go on, where the browser has no JSPI. */
class Stuck extends Error {}

/**
 * `http.client()`'s calls in a page: `http_send` takes the request as
 * std/http writes it (netstrings: the settings, the headers; then the body)
 * and gives how many bytes the answer is, or `-1` less how many the error
 * is; `take` then copies them. A call waits where a job runs it
 * (`browser.run`). Only what a page can do is taken: a setting it cannot
 * keep to (whom to trust, public addresses only) is an error.
 */
function netImports(host) {
  // The answer whose module is about to take it, and who waits to be next:
  // two jobs' answers may come at once, and each is taken before the next.
  let held = null;
  const next = [];
  const free = () => {
    held = null;
    next.shift()?.();
  };
  const read = (ptr) => {
    const memory = host.memory.buffer;
    const len = new DataView(memory).getUint32(ptr, true);
    // Copied: the module goes on, and its memory changes, while it is sent.
    const b = new Uint8Array(memory, ptr + 8, len).slice();
    let at = 0;
    const field = () => {
      const colon = b.indexOf(58, at);
      const start = colon + 1;
      at = start + Number(new TextDecoder().decode(b.subarray(at, colon)));
      return new TextDecoder().decode(b.subarray(start, at));
    };
    const [method, url, timeout, most, redirects, publicOnly, trust, cert] = [field(), field(), field(), field(), field(), field(), field(), field()];
    field(); // the certificate, its key, and whether to keep the connection
    field();
    field();
    const headers = [];
    for (let n = Number(field()); n > 0; n--) {
      field();
      headers.push([field(), field()]);
    }
    return { method, url, timeout: Number(timeout), most: Number(most), redirects: Number(redirects), own: publicOnly === "1" || trust !== "" || cert === "1", headers, body: b.subarray(at) };
  };
  const refused = (kind, why) => ({ error: new TextEncoder().encode(`${kind}\n${why}`) });
  const netstring = (s) => `${new TextEncoder().encode(s).length}:${s}`;
  // What a page cannot say, and a browser leaves out without a word.
  const unsaid = /^(cookie|host|origin|referer|connection|content-length|transfer-encoding|date|expect|te|trailer|upgrade|via|keep-alive|proxy-.*|sec-.*)$/i;
  const send = async (r, task) => {
    if (r.own) return refused("unsupported", "a page cannot choose which certificates or addresses to trust: the browser does");
    if (!ownPath(r.url) && !/^https?:\/\/[^/\\]/i.test(r.url)) return refused("invalid", "the URL is neither a path of the page's server nor a whole http:// or https:// one");
    const headers = new Headers();
    for (const [name, value] of r.headers) {
      // The browser asks for gzip itself, and reads it.
      if (/^accept-encoding$/i.test(name)) continue;
      if (unsaid.test(name)) return refused("unsupported", `a page cannot send the header ${name}`);
      try {
        headers.append(name, value);
      } catch {
        return refused("invalid", `the header ${name} is not as RFC 9110 writes one`);
      }
    }
    if (r.body.length && /^(get|head)$/i.test(r.method)) return refused("unsupported", "a page cannot send a body with a GET or a HEAD");
    const stop = new AbortController();
    let late = false;
    const timer = setTimeout(() => {
      late = true;
      stop.abort();
    }, r.timeout);
    // A task that is cancelled, or whose deadline passes, stops its call.
    if (host.cancelled(task)) return clearTimeout(timer), refused("cancelled", "");
    const w = { addr: -1, wake: () => host.cancelled(task) && stop.abort() };
    host.waiting.add(w);
    try {
      const res = await host.fetch(r.url, {
        method: r.method,
        headers,
        body: r.body.length ? r.body : undefined,
        redirect: r.redirects > 0 ? "follow" : "manual",
        signal: stop.signal,
      });
      if (res.type === "opaqueredirect") return refused("redirect", "the server sent a redirect, which the client was not told to follow");
      const pieces = [];
      let size = 0;
      const reader = res.body?.getReader();
      while (reader) {
        const { done, value } = await reader.read();
        if (done) break;
        size += value.length;
        if (size > r.most) {
          stop.abort();
          return refused("too_large", `the response's body is larger than ${r.most} bytes`);
        }
        pieces.push(value);
      }
      // The body is as read, so what its bytes were in is left out.
      const kept = [...res.headers].filter(([name]) => !/^content-(encoding|length)$/i.test(name));
      const head = new TextEncoder().encode(netstring(String(res.status)) + netstring(String(kept.length)) + kept.map(([n, v]) => netstring(n) + netstring(v)).join(""));
      const answer = new Uint8Array(head.length + size);
      answer.set(head);
      let at = head.length;
      for (const p of pieces) {
        answer.set(p, at);
        at += p.length;
      }
      return { answer };
    } catch {
      if (host.cancelled(task)) return refused("cancelled", "");
      if (late) return refused("timeout", "");
      return refused("io", "no response: the network failed, or the server does not let this page call it (CORS)");
    } finally {
      clearTimeout(timer);
      host.waiting.delete(w);
    }
  };
  const hand = ({ answer, error }) => {
    held = answer ?? error;
    return BigInt(answer ? answer.length : -1 - error.length);
  };
  const waiting = async (ptr) => {
    const got = await send(read(ptr), host.leave());
    while (held !== null) await new Promise((r) => next.push(r));
    return hand(got);
  };
  return {
    http_send: canWait()
      ? new WebAssembly.Suspending(waiting)
      : () => hand(refused("unsupported", "this browser cannot wait for a call inside a page's module (it has no JSPI)")),
    take: (buf, n) => {
      new Uint8Array(host.memory.buffer, buf, n).set(held.subarray(0, n));
      free();
    },
  };
}
// ayu:jobs }

// ------------------------------------------------------------ the document

// ayu:full {
/**
 * Draws the page `tree` (an app's `app.tree`) into the element `mount`,
 * which shows the page `old` (`[]` at first); only what changed is updated.
 * `dispatch(handler, value)` gets the page's events. (For a host that runs
 * the app somewhere else, a worker for one, and draws it here.)
 */
export function draw(mount, old, tree, dispatch) {
  patchChildren(mount, old, tree, { dispatch });
}
// ayu:full }

// ayu:full {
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
      return create(now, view, parent);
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
    if (!stays.has(i) || node.parentNode !== parent) put(parent, node, after);
    after = node;
  }
}
// ayu:full }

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

/**
 * A list element's shape: HTML whose markers say what is
 * worked out. `ayu-at` is an element's site (its address is the row's and
 * the site), `ayu-on` the kinds of event it has, `ayu-aN` an attribute
 * worked out, and a comment a text worked out. Returns the element to copy
 * and its slots, in the order of the values.
 */
function shapeOf(html, doc, parent) {
  // The shape is HTML that a derived page's `template` holds, so a few lines
  // read it: elements, attributes in double quotes, the markers, and text.
  const slots = [];
  const plain = (t) => t.replace(/&(lt|gt|quot|amp);/g, (_, e) => ({ lt: "<", gt: ">", quot: '"', amp: "&" })[e]);
  let i = 0;
  const element = (path, parent) => {
    i++;
    let j = i;
    while (html[i] !== " " && html[i] !== ">") i++;
    const node = elementIn(parent, html.slice(j, i), doc);
    while (html[i] === " ") {
      i++;
      j = i;
      while (html[i] !== "=" && html[i] !== " " && html[i] !== ">") i++;
      const name = html.slice(j, i);
      let value = null;
      if (html[i] === "=") {
        i += 2;
        j = i;
        i = html.indexOf('"', i);
        value = plain(html.slice(j, i));
        i++;
      }
      if (name === "ayu-at") slots.push({ kind: "at", path, site: value });
      else if (name === "ayu-on") {
        const events = {};
        for (const k of value.split(" ")) events[k] = "@";
        slots.push({ kind: "on", path, events });
      } else if (name.startsWith("ayu-a")) slots.push({ kind: "attr", path });
      else putAttr(node, name, value);
    }
    i++;
    let k = 0;
    while (!html.startsWith("</", i)) {
      if (html.startsWith("<!--t-->", i)) {
        node.appendChild(doc.createTextNode(""));
        slots.push({ kind: "text", path: path.concat([k]) });
        i += 8;
      } else if (html[i] === "<") node.appendChild(element(path.concat([k]), node));
      else {
        j = i;
        i = html.indexOf("<", i);
        node.appendChild(doc.createTextNode(plain(html.slice(j, i))));
      }
      k++;
    }
    i = html.indexOf(">", i) + 1;
    return node;
  };
  const root = element([], parent);
  // The way through a copy to each value, from the one before it: to the
  // first child, the next sibling or the parent, then a text or an attribute
  // set. (Not a function made from text, which a content security policy
  // without 'unsafe-eval' refuses.)
  const way = [];
  let from = [];
  let v = 0;
  const go = (to) => {
    let same = 0;
    while (same < from.length && same < to.length && from[same] === to[same]) same++;
    let next = to[same];
    if (same < from.length) {
      for (let i = from.length - 1; i > same; i--) way.push(PARENT);
      next -= from[same];
    } else if (same < to.length) way.push(FIRST);
    for (let k = same; k < to.length; k++) {
      if (k > same) {
        way.push(FIRST);
        next = to[k];
      }
      for (; next > 0; next--) way.push(NEXT);
    }
    from = to;
  };
  const sites = new Map();
  const events = new Map();
  for (const sl of slots) {
    if (sl.kind === "at") sites.set(sl.site, sl.path);
    // An element's events are found from the shape when one happens.
    else if (sl.kind === "on") events.set(sl.path.join("."), sl.events);
    else {
      go(sl.path);
      way.push(sl.kind === "text" ? TEXT : ATTR);
      v++;
    }
  }
  // A slot's site, by its path, for an event.
  const siteAt = new Map();
  for (const [site, path] of sites) siteAt.set(path.join("."), site);
  return { tag: html.slice(1).split(/[ >]/)[0], root, slots, sites, events, siteAt, width: v, way: Uint8Array.from(way) };
}

/**
 * The element at address `a`: noted when it was made, or
 * in a list element made from a shape, found from the element's address
 * and the shape (only the element itself is noted).
 */
function addressed(view, a) {
  const n = view.at?.get(a);
  if (n !== undefined || !view.rowParents) return n;
  // (Its site in the shape is one step, or more in the page of a part there.)
  for (let cut = a.lastIndexOf("\t"); cut > 0; cut = a.lastIndexOf("\t", cut - 1)) {
    const row = view.rows?.get(a.slice(0, cut));
    if (!row) continue;
    const path = row.__ayuTpl.sites.get(a.slice(cut + 1));
    if (!path) return undefined;
    let x = row;
    for (const i of path) x = x.childNodes[i];
    return x;
  }
  return undefined;
}

/**
 * A copy of `tpl` with `values`: the row's address, its key, then a value
 * for each attribute and text, each after a \0 (an attribute's is its name,
 * \1, and its value, or nothing when it has none).
 */
function rowOf(tpl, vs, off, view) {
  const node = tpl.root.cloneNode(true);
  node.__ayuRowAt = vs[off];
  node.__ayuKey = vs[off + 1];
  node.__ayuTpl = tpl;
  // Noted by address as it is made: the first address looked for after
  // many rows are made does not look through them all.
  (view.rows ??= new Map()).set(vs[off], node);
  if (!tpl.listening) {
    tpl.listening = true;
    for (const events of tpl.events.values()) listenFor(events, view);
  }
  fillRow(node, tpl.way, vs, off + 2);
  return node;
}

// The steps of a shape's `way`.
const FIRST = 0;
const NEXT = 1;
const PARENT = 2;
const TEXT = 3;
const ATTR = 4;

/** Sets the values of a shape's copy `n`: those of `vs` from `o`, along `way`. */
function fillRow(n, way, vs, o) {
  for (let i = 0; i < way.length; i++) {
    const step = way[i];
    if (step === NEXT) n = n.nextSibling;
    else if (step === FIRST) n = n.firstChild;
    else if (step === PARENT) n = n.parentNode;
    else {
      const x = vs[o++];
      if (step === TEXT) n.data = x;
      else if (x !== "") {
        const c = x.indexOf("\x01");
        putAttr(n, x.slice(0, c), x.slice(c + 1));
      }
    }
  }
}

/**
 * Sets an attribute. A `style` is set as the element's style: a content
 * security policy without 'unsafe-inline' refuses the attribute.
 */
function putAttr(node, name, value) {
  if (name === "style" && node.style) node.style.cssText = value;
  else node.setAttribute(name, value);
}

/** Notes that `parent` has rows made from a shape (each noted by address as it is made). */
function rowsIn(view, parent) {
  (view.rowParents ??= new Set()).add(parent);
}

/** Of a derived page's element, its events, from the shape it is in, if any. */
export function shapeEvents(n) {
  const up = [];
  let r = n;
  while (r && !r.__ayuTpl) {
    up.push(r);
    r = r.parentNode;
  }
  if (!r) return undefined;
  const path = [];
  let at = r;
  for (let k = up.length - 1; k >= 0; k--) {
    path.push(Array.prototype.indexOf.call(at.childNodes, up[k]));
    at = up[k];
  }
  const key = path.join(".");
  return { events: r.__ayuTpl.events.get(key), at: `${r.__ayuRowAt}\t${r.__ayuTpl.siteAt.get(key)}` };
}

/**
 * Applies the operations of a derived page: each names the
 * element it changes by its address (`ayu:at`).
 */
function applyOps(mount, ops, view) {
  const at = (view.at ??= new Map());
  // (Kept on the page too, for tests to see what is left in it.)
  mount.__ayuAddresses = at;
  for (const op of ops) {
    const { do: what, at: where } = op.attrs;
    // A page built with `--debug` keeps what each event cost on the page: how
    // many operations changed it, and how many elements were copied.
    if (what === "begin" && view.copied) {
      const copied = view.copied.value;
      view.counted = { dom: 0, copied: copied - (view.copiedSeen ?? 0) };
      view.copiedSeen = copied;
      (mount.__ayuCosts ??= []).push(view.counted);
    } else if (view.counted) view.counted.dom++;
    const node = op.target ?? addressed(view, where);
    switch (what) {
      case "begin":
        break;
      case "reset": {
        // The new elements' addresses were noted as they were made; an old
        // one's is replaced by the new element's.
        mount.textContent = "";
        for (const c of op.children) mount.appendChild(c.real ?? create(c, view, mount));
        if (op.children.some((c) => c.real?.__ayuRowAt !== undefined)) rowsIn(view, mount);
        view.tree = op.children;
        break;
      }
      case "attr":
        setAttr(node, op.attrs.name, op.attrs.value);
        break;
      case "unattr":
        unsetAttr(node, op.attrs.name);
        break;
      case "text":
        node.childNodes[Number(op.attrs.index)].data = op.attrs.value;
        break;
      case "replace": {
        const real = op.children[0].real ?? create(op.children[0], view, node.parentNode);
        node.replaceWith(real);
        break;
      }
      case "child": {
        // What is drawn, in the place of the node at `index`.
        const parent = where === "" ? mount : node;
        const c = op.children[0];
        parent.replaceChild(c.real ?? create(c, view, parent), parent.childNodes[Number(op.attrs.index)]);
        break;
      }
      case "append": {
        const made = [];
        for (const c of op.children) {
          const real = c.real ?? create(c, view, node);
          node.appendChild(real);
          made.push(real);
        }
        if (made[0]?.__ayuRowAt !== undefined) rowsIn(view, node);
        break;
      }
      case "fill":
        node.textContent = "";
        for (const c of op.children) node.appendChild(c.real ?? create(c, view, node));
        if (op.children[0]?.real?.__ayuRowAt !== undefined) rowsIn(view, node);
        break;
      case "moves": {
        // Elements by address: those gone, then each move (an element, and
        // what it goes before, "" for the end), from the last.
        if (op.attrs.removed !== "") {
          for (const a of op.attrs.removed.split("\n")) {
            const gone = addressed(view, a);
            if (gone?.parentNode) gone.parentNode.removeChild(gone);
            at.delete(a);
            // (Only its own: a row made in this message may have its address.)
            if (gone?.__ayuRowAt !== undefined && view.rows?.get(gone.__ayuRowAt) === gone) view.rows.delete(gone.__ayuRowAt);
          }
        }
        const fresh = op.children.map((c) => c.real ?? create(c, view, node));
        if (fresh[0]?.__ayuRowAt !== undefined) rowsIn(view, node);
        if (op.attrs.moves !== "") {
          const m = op.attrs.moves.split("\n");
          for (let i = 0; i < m.length; i += 2) {
            put(node, addressed(view, m[i]), m[i + 1] === "" ? null : addressed(view, m[i + 1]));
          }
        }
        // (New elements are among the moves; any left go at the end.)
        for (const c of fresh) if (c.parentNode !== node) node.appendChild(c);
        break;
      }
      case "places": {
        // The elements at these places trade places, no element
        // coming or going: pairs of a new place and the old place of what
        // goes there.
        const p = op.attrs.places.split(" ").map(Number);
        const kids = node.childNodes;
        const was = new Map();
        for (let i = 1; i < p.length; i += 2) was.set(p[i], kids[p[i]]);
        // (The nodes at the new places, taken before anything moves.)
        const there = [];
        for (let i = 0; i < p.length; i += 2) there.push(kids[p[i]]);
        const marks = there.map((t) => node.insertBefore(docOf(view).createTextNode(""), t));
        for (let i = 0; i < p.length; i += 2) put(node, was.get(p[i + 1]), marks[i >> 1]);
        for (const m of marks) node.removeChild(m);
        break;
      }
      case "splice": {
        // Elements taken out (their old places) and put in (their
        // new places, with the operation), the others keeping their order.
        const kids = node.childNodes;
        const gone = op.attrs.removed === "" ? [] : op.attrs.removed.split(" ").map(Number);
        const goneNodes = gone.map((i) => kids[i]);
        for (const n of goneNodes) {
          node.removeChild(n);
          if (n.__ayuRowAt !== undefined && view.rows?.get(n.__ayuRowAt) === n) view.rows.delete(n.__ayuRowAt);
        }
        const added = op.attrs.added === "" ? [] : op.attrs.added.split(" ").map(Number);
        const fresh = op.children.map((c) => c.real ?? create(c, view, node));
        if (fresh[0]?.__ayuRowAt !== undefined) rowsIn(view, node);
        for (let i = 0; i < added.length; i++) node.insertBefore(fresh[i], kids[added[i]] ?? null);
        break;
      }
      case "keys": {
        // A loop's elements are now those of `keys`, in that
        // order: the old ones are found by their keys, the new ones come
        // with the operation, and only those not already in order move.
        const keys = op.attrs.keys === "" ? [] : op.attrs.keys.split("\n");
        const fresh = new Map();
        for (const c of op.children) {
          const r = c.real ?? create(c, view, node);
          fresh.set(r.__ayuKey, r);
        }
        if (fresh.size > 0 && fresh.values().next().value.__ayuRowAt !== undefined) rowsIn(view, node);
        const old = new Map();
        let i = 0;
        for (const c of node.childNodes) if (c.__ayuKey !== undefined) old.set(c.__ayuKey, [c, i++]);
        const want = new Set(keys);
        let kept = 0;
        for (const [k, [n]] of old) {
          if (!want.has(k) || fresh.has(k)) {
            node.removeChild(n);
            if (n.__ayuRowAt !== undefined && view.rows?.get(n.__ayuRowAt) === n) view.rows.delete(n.__ayuRowAt);
          } else kept++;
        }
        if (kept === 0) {
          for (const k of keys) node.appendChild(fresh.get(k));
          break;
        }
        const seq = keys.map((k) => fresh.get(k) ?? old.get(k)[0]);
        const from = keys.map((k) => (fresh.has(k) ? -1 : old.get(k)[1]));
        const stays = inOrder(from);
        let next = null;
        for (let j = seq.length - 1; j >= 0; j--) {
          if (!stays.has(j)) put(node, seq[j], next);
          next = seq[j];
        }
        break;
      }
      default:
        throw new Error(`ayu: no operation ${what}`);
    }
  }
  // The addresses of elements no longer on the page (gone with an element
  // replaced, removed or emptied) are dropped now and then: when there are
  // twice as many as after the last time, so it costs little per operation.
  if (at.size + (view.rows?.size ?? 0) > 2 * (view.atAfterSweep ?? 16)) {
    for (const [a, n] of at) if (!within(n, mount)) at.delete(a);
    if (view.rows) for (const [a, n] of view.rows) if (!within(n, mount)) view.rows.delete(a);
    view.atAfterSweep = Math.max(16, at.size + (view.rows?.size ?? 0));
  }
}

/**
 * Puts `node` in `parent`, before `next` (or last, for `null`). One that is
 * there already is moved without being taken out, where the browser can: what
 * is typed in goes on, and a frame or a video in it does not start again.
 */
function put(parent, node, next) {
  if (parent.moveBefore && node.parentNode === parent) parent.moveBefore(node, next);
  else parent.insertBefore(node, next);
}

/** Whether `node` is in `root`. */
function within(node, root) {
  for (let n = node; n; n = n.parentNode) if (n === root) return true;
  return false;
}

// ayu:full {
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
    const fresh = create(now, view, parent);
    parent.replaceChild(fresh, node);
    return fresh;
  }
  for (const name of Object.keys(old.attrs)) {
    if (!(name in now.attrs)) {
      unsetAttr(node, name);
    }
  }
  // Only what changed, as a page whose updates are compiled does: what the
  // user typed in an input the app does not follow stays.
  for (const [name, value] of Object.entries(now.attrs)) {
    if (name !== "value" && value !== old.attrs[name]) setAttr(node, name, value);
  }
  listen(node, now.events, view);
  const drawn = now.attrs.value;
  const shown = drawn !== undefined && drawn === old.attrs.value && now.tag === "select" ? node.value : undefined;
  const has = (value) => [...(node.options ?? [])].some((o) => o.value === value);
  const had = shown !== undefined && has(drawn);
  patchChildren(node, old.children, now.children, view);
  if (drawn !== undefined && drawn !== old.attrs.value) setAttr(node, "value", drawn);
  // A select whose options are others loses what it showed.
  else if (shown !== undefined) {
    const kept = had && has(shown) ? shown : drawn;
    if (node.value !== kept) node.value = kept;
  }
  return node;
}
// ayu:full }

/** Makes what `n` describes, to go in `parent`. */
function create(n, view, parent) {
  if (n.text !== undefined) {
    return docOf(view).createTextNode(n.text);
  }
  const node = elementIn(parent, n.tag, docOf(view));
  if (n.at !== undefined) {
    node.__ayuAt = n.at;
    (view.at ??= new Map()).set(n.at, node);
  }
  if (n.key !== undefined) node.__ayuKey = n.key;
  for (const [name, value] of Object.entries(n.attrs)) {
    if (name !== "value") setAttr(node, name, value);
  }
  if (Object.values(n.events).some((h) => typeof h === "string")) delegate(node, n.events, view);
  else listen(node, n.events, view);
  for (const c of n.children) {
    node.appendChild(create(c, view, node));
  }
  if ("value" in n.attrs) setAttr(node, "value", n.attrs.value);
  return node;
}

/**
 * What the user edits, the `value` of an input, a textarea or a select, and
 * `checked`, are set as properties. `value` is set after the children, so
 * that a select has the option it names; elsewhere (an option, a button) it
 * is an attribute. What was drawn is kept beside each, for `follow` and
 * `browser.reset`.
 */
function setAttr(node, name, value) {
  if (name === "value" && /^(input|textarea|select)$/i.test(node.tagName ?? "")) {
    if (node.value !== value) node.value = value;
    node.__ayuValue = value;
  } else if (name === "checked") {
    node.checked = value !== "false";
    node.__ayuChecked = value !== "false";
  // ayu:full {
  } else if (name === "ayu:listen") {
    node.__ayuListen = value;
    listeners.add(node);
  // ayu:full }
  } else {
    putAttr(node, name, value);
  }
}

// ayu:full {
/**
 * What `browser.local_storage` asks, done. A browser may refuse even to
 * give its storage (it is turned off, or has no room left), which stops
 * nothing: what is read is then none.
 */
function stored(view, what, text) {
  try {
    const { localStorage } = view?.mount?.ownerDocument?.defaultView ?? globalThis.window ?? globalThis;
    if (what === "get_item") return localStorage.getItem(text);
    if (what === "remove_item") localStorage.removeItem(text);
    else localStorage.setItem(what.slice("set_item ".length), text);
  } catch (e) {
    console.warn(`browser.local_storage: ${e?.message ?? e}`);
  }
  return null;
}
// ayu:full }

/** Takes an attribute away, and what `setAttr` set as a property for it. */
function unsetAttr(node, name) {
  if (name === "value" && /^(input|textarea|select)$/i.test(node.tagName ?? "")) node.value = "";
  if (name === "checked") node.checked = false;
  if (name === "value") node.__ayuValue = undefined;
  if (name === "checked") node.__ayuChecked = undefined;
  // ayu:full {
  if (name === "ayu:listen") node.__ayuListen = undefined;
  // ayu:full }
  node.removeAttribute(name);
}

/**
 * Once the app was told what the user did in `node`, the element that has the
 * handler: an input whose `value` the app draws and whose `oninput` it hears
 * shows what the app draws, and a box its `checked`, so text or a check that
 * `update` did not take does not stay. Text still being composed (Japanese,
 * Chinese, Korean) is left until it is done: to set it would end that.
 */
function follow(node, kind, e) {
  if (kind === "input" && node.__ayuValue !== undefined) {
    if (e.isComposing) {
      node.__ayuComposed ??= () => follow(node, "input", {});
      node.addEventListener("compositionend", node.__ayuComposed, { once: true });
    } else if (node.value !== node.__ayuValue) node.value = node.__ayuValue;
  }
  if (kind === "change" && node.__ayuChecked !== undefined) {
    // A radio button picked unchecks the others of its name.
    const group =
      node.type === "radio" && node.name
        ? [...node.getRootNode().querySelectorAll("input")].filter((n) => n.type === "radio" && n.name === node.name && n.form === node.form)
        : [node];
    for (const n of group) {
      if (n.__ayuChecked !== undefined && n.checked !== n.__ayuChecked) n.checked = n.__ayuChecked;
    }
  }
}

/**
 * A derived page's events: the element notes their kinds,
 * and one listener on the page for each kind sends the event of the nearest
 * element that has it, with that element's address.
 */
function delegate(node, events, view) {
  node.__ayuOn = events;
  listenFor(events, view);
}

function listenFor(events, view) {
  const mount = view.mount;
  const kinds = (mount.__ayuDelegated ??= new Set());
  for (const kind of Object.keys(events)) {
    if (kinds.has(kind) || kind === "ayu:heard") continue;
    kinds.add(kind);
    // A file input's files are read before its handler gets them.
    if (kind === "change:files") {
      mount.addEventListener("change", (e) => {
        const n = e.target;
        const shaped = n.__ayuOn ? { events: n.__ayuOn, at: n.__ayuAt } : shapeEvents(n);
        if (shaped?.events?.[kind] !== undefined) view.pick(-6, [...(n.files ?? [])], `${kind}\n${shaped.at}\n`);
      });
      continue;
    }
    mount.addEventListener(kind.split(":")[0], (e) => {
      if (composing(kind, e)) return;
      for (let n = e.target; n && n !== mount; n = n.parentNode) {
        if (n.__ayuOn?.[kind] !== undefined) {
          if (owned(kind, n, e)) e.preventDefault();
          hold(kind, e, n, n.__ayuOn);
          view.dispatch(-6, `${kind}\n${n.__ayuAt}\n${said(kind, e, n)}`);
          follow(n, kind, e);
          return;
        }
        if (n.__ayuAt === undefined) {
          const shaped = shapeEvents(n);
          if (shaped?.events?.[kind] !== undefined) {
            if (owned(kind, n, e)) e.preventDefault();
            hold(kind, e, n, shaped.events);
            view.dispatch(-6, `${kind}\n${shaped.at}\n${said(kind, e, n)}`);
            follow(n, kind, e);
            return;
          }
        }
      }
    });
  }
}


/**
 * Whether the page's handler takes the place of what the browser would do:
 * a form is not sent, and a link with a click handler does not navigate
 * (`<a href="#" onclick=...>` would otherwise jump to the top). A key does what
 * it does in the browser too, unless `ayu:prevent` names it.
 */
function owned(kind, node, e) {
  if (kind.startsWith("keydown")) return prevents(node.getAttribute?.("ayu:prevent"), e);
  return kind === "submit" || (kind === "click" && /^a$/i.test(node.tagName));
}

/**
 * Whether `keys` (`"ArrowUp Ctrl+K"`) has the key of `e`. What is held is as it
 * says, but for Shift with a character (`?` needs it on some keyboards).
 */
function prevents(keys, e) {
  return (keys ?? "").split(/\s+/).some((written) => {
    if (!written) return false;
    const held = written.split("+");
    let key = held.pop();
    if (key === "" && held.length) key = (held.pop(), "+");
    if (key === "Space") key = " ";
    return (
      key.toLowerCase() === e.key.toLowerCase() &&
      held.includes("Ctrl") === Boolean(e.ctrlKey) &&
      held.includes("Alt") === Boolean(e.altKey) &&
      held.includes("Meta") === Boolean(e.metaKey) &&
      (key.length === 1 || held.includes("Shift") === Boolean(e.shiftKey))
    );
  });
}

/**
 * An element that hears where a pointer is pressed and moved hears it until it
 * is let go, outside the element too: that is how a thing is dragged. One
 * pressed on a button or an input in it is that one's.
 */
function hold(kind, e, node, events) {
  if (kind !== "pointerdown:event" || events["pointermove:event"] === undefined) return;
  const control = e.target.closest?.("a,button,input,select,textarea,label,summary");
  if (control && control !== node && node.contains(control)) return;
  try {
    node.setPointerCapture(e.pointerId);
  } catch {
    // Let go already.
  }
}

/** What a key's or a pointer's event says (`html.key_event`, `html.pointer_event`). */
function wholeSaid(e, node) {
  const held = (e.ctrlKey ? "c" : "") + (e.shiftKey ? "s" : "") + (e.altKey ? "a" : "") + (e.metaKey ? "m" : "");
  if (e.type.startsWith("key")) return `${held}${e.repeat ? "r" : ""}\n${e.key}`;
  const box = node.getBoundingClientRect();
  return `${held}${e.buttons ? "p" : ""}\n${Math.round(e.clientX - box.left)} ${Math.round(e.clientY - box.top)}`;
}

/**
 * Whether a key is for the input method (Japanese, Chinese, Korean), not the
 * page: the Enter that accepts a conversion is not one that sends a form.
 * Safari ends the composition before that Enter, and says so by `keyCode`.
 */
function composing(kind, e) {
  return kind.startsWith("key") && (e.isComposing === true || e.keyCode === 229);
}

/**
 * What an event says: whether a checkbox is checked, the key, or the value
 * of what was edited.
 */
function said(kind, e, node) {
  if (kind.endsWith(":event")) return wholeSaid(e, node);
  const target = e.target;
  if (kind === "submit") return formSaid(target, e.submitter);
  const checkable = kind === "change" && /^(checkbox|radio)$/i.test(target?.type ?? "");
  return checkable
    ? String(Boolean(target.checked))
    : kind === "keydown"
      ? e.key
      : typeof target?.value === "string"
        ? target.value
        : "";
}

/**
 * What a form holds, for `html.form_of`: each input's name with its value, as
 * the browser would send it, and with `null` one it would leave out (a box
 * not checked), so that the app can tell it from an input the form has not.
 * Files are `ayu:onfile`'s.
 */
function formSaid(form, button) {
  if (typeof FormData !== "function" || typeof HTMLFormElement !== "function") return "[]";
  const said = [...new FormData(form, button)].filter(([, v]) => typeof v === "string");
  const names = new Set(said.map(([n]) => n));
  // Asked of the prototype: an input named "elements" hides the form's own.
  for (const { name, type } of Reflect.get(HTMLFormElement.prototype, "elements", form)) {
    if (!name || names.has(name) || /^(submit|button|reset|image|file|fieldset)$/.test(type)) continue;
    names.add(name);
    said.push([name, null]);
  }
  return JSON.stringify(said);
}

/** Points the element's events at their handlers, listening once per kind. */
function listen(node, events, view) {
  const state = (node.__ayu ??= { events: {}, listening: new Set() });
  state.events = events;
  for (const name of Object.keys(events)) {
    // A key's handler is `keydown:<key>`: one listener for `keydown`. One that
    // hears what the event says (`keydown:event`) has its own.
    const kind = name.endsWith(":event") ? name : name.split(":")[0];
    if (state.listening.has(kind)) continue;
    state.listening.add(kind);
    node.addEventListener(kind.split(":")[0], (e) => {
      if (composing(kind, e)) return;
      const now = node.__ayu.events;
      // A file input's files are read before its handler gets them.
      if (kind === "change" && now["change:files"] !== undefined) {
        view.pick(now["change:files"], [...(e.target?.files ?? [])]);
        return;
      }
      const handler = kind === "keydown" ? now[`keydown:${e.key}`] : now[kind];
      // (`ayu:prevent` may name a key that none of `keydown:<key>` is for.)
      if ((handler !== undefined || kind === "keydown") && owned(kind, node, e)) e.preventDefault();
      if (handler === undefined) return;
      hold(kind, e, node, now);
      // What the event says: whether a checkbox is checked, the key, or
      // the value of what was edited.
      view.dispatch(handler, said(kind, e, node));
      follow(node, kind, e);
    });
  }
}

/**
 * Saves `bytes` as a file named `name` in a browser (`browser.download`): a link
 * to them, clicked. Outside a browser there is nowhere to save it.
 */
// ayu:full {
/**
 * What a person did in the page the server drew, before its app started:
 * what they typed and checked, where the focus and the selection are, and how
 * far it is scrolled. Gives what does the same in the page there is then. A
 * control is found by its `id`, or by its name and place among those alike.
 */
function leftIn(mount) {
  const doc = mount.ownerDocument;
  const w = doc.defaultView;
  const nodes = () => [...mount.querySelectorAll("input, textarea, select, button, a[href]")];
  const nameOf = (n) => `${n.localName} ${n.type ?? ""} ${n.id || n.name || n.getAttribute("aria-label") || ""}`;
  const named = (all) => {
    const seen = new Map();
    const out = new Map();
    for (const n of all) {
      const k = nameOf(n);
      const i = seen.get(k) ?? 0;
      seen.set(k, i + 1);
      out.set(n.id ? k : `${k} ${i}`, n);
    }
    return out;
  };
  const changed = [];
  let focused = null;
  for (const [k, n] of named(nodes())) {
    if (n === doc.activeElement) focused = [k, n.selectionStart, n.selectionEnd];
    if (n.type === "file") continue;
    if (n.type === "checkbox" || n.type === "radio") {
      if (n.checked !== n.defaultChecked) changed.push([k, "checked", n.checked]);
    } else if (n.localName === "select") {
      if ([...n.options].some((o) => o.selected !== o.defaultSelected)) changed.push([k, "value", n.value]);
    } else if (n.defaultValue !== undefined && n.value !== n.defaultValue) changed.push([k, "value", n.value]);
  }
  const [x, y] = [w?.scrollX ?? 0, w?.scrollY ?? 0];
  return () => {
    for (const [k, prop, value] of changed) {
      // (Each may draw the page again, and an app may show other controls.)
      const n = named(nodes()).get(k);
      if (!n || n[prop] === value) continue;
      n[prop] = value;
      for (const kind of ["input", "change"]) n.dispatchEvent(new w.Event(kind, { bubbles: true }));
    }
    if (focused) {
      const n = named(nodes()).get(focused[0]);
      n?.focus({ preventScroll: true });
      if (focused[1] != null) n?.setSelectionRange?.(focused[1], focused[2]);
    }
    if (x || y) w.scrollTo(x, y);
  };
}

function saveFile(name, type, bytes) {
  if (typeof document === "undefined") return;
  const url = URL.createObjectURL(new Blob([bytes], { type: type || "application/octet-stream" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url));
}
// ayu:full }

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

/** Whether the module has its `ayu:sites`. */
const hasSites = (module) => WebAssembly.Module.customSections(module, "ayu:sites").length > 0;

/**
 * `explain`, for a module that may be without its `ayu:sites`: a page's
 * module leaves them out, since they only explain a failure, and they are
 * fetched from `sites`, a URL, when there is one to explain.
 */
async function explained(module, instance, sites, fetchFn = (...a) => globalThis.fetch(...a)) {
  if (sites === undefined || hasSites(module) || !(instance.exports.ayu_fail?.value > 0)) {
    return explain(module, instance);
  }
  try {
    const res = await fetchFn(sites);
    return explain(module, instance, res.ok ? await res.text() : undefined);
  } catch {
    return explain(module, instance);
  }
}

/**
 * The message for the failed site the module recorded, if any, from its
 * `ayu:sites`, or from `sites`, their text, if given.
 */
export function explain(module, instance, sites) {
  const id = instance.exports.ayu_fail?.value ?? 0;
  if (id <= 0) {
    return null;
  }
  const section = sites ?? WebAssembly.Module.customSections(module, "ayu:sites")[0];
  if (section === undefined) {
    return `failed at site ${id}`;
  }
  const lines = typeof section === "string" ? section : decoder.decode(section);
  const line = lines.split("\n")[id - 1];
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
