// The Ayu runtime for the web: loads a module built with
// `ayu build --target web` and runs one of its exported functions.
//
//   import { run } from "./ayu.js";
//   await run("app.wasm", { print: (line) => console.log(line) });
//
// It supplies the host imports the module may have: `ayu:stdio` (printing)
// and `ayu:trace` (tracing, left off). A failure of the program (a broken
// contract, an assertion, a hole) is thrown as an `AyuFailure` with the same
// message the command-line runner prints.

/** A failure of the Ayu program, as opposed to a bug in the loader. */
export class AyuFailure extends Error {
  constructor(message) {
    super(message);
    this.name = "AyuFailure";
  }
}

const decoder = new TextDecoder();

/**
 * Runs `entry` (default `main`) of the module at `source`: a URL, a
 * `Response`, or the module's bytes. Integer arguments are passed as
 * BigInts. Returns the function's result, if it has one (an Int is a BigInt).
 */
export async function run(source, options = {}) {
  const { entry = "main", args = [], print = console.log } = options;
  const { module, instance } = await load(source, print);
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

/** Instantiates the module at `source` with the Ayu host imports. */
export async function load(source, print = console.log) {
  let memory = null;
  const imports = {
    "ayu:stdio": {
      print: (v) => print(String(v)),
      print_str: (ptr) => print(readString(memory, ptr)),
    },
    "ayu:trace": {
      enter: () => {},
      exit: () => {},
    },
  };
  const { module, instance } = await instantiate(source, imports);
  memory = instance.exports.memory;
  return { module, instance };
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
  return decoder.decode(new Uint8Array(memory.buffer, ptr + 4, len));
}

/** The message for the failed site the module recorded, if any. */
function explain(module, instance) {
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
  switch (kind) {
    case "requires":
      return `precondition failed at ${at}: '${func}' requires ${text}; the caller passed arguments that break it`;
    case "ensures":
      return `postcondition failed at ${at}: ${who} ensures ${text}, but its result breaks it`;
    case "assert":
      return `assertion failed at ${at} in ${who}`;
    case "assert_eq": {
      const show = (v) => {
        switch (text) {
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
