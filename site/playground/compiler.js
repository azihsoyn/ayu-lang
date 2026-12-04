// The Ayu compiler in the page: `site/playground` built for WebAssembly.
//
//   const compile = await loadCompiler(new URL("./compiler.wasm", import.meta.url));
//   const { wasm, error } = compile(source);
//
// `wasm` is the module `ayu build --target web` would make, which `ayu.js`
// runs. `error` is the compiler's message, starting with `line:col:`.

/** Loads the compiler from a URL, or from its bytes. */
export async function loadCompiler(source) {
  let bytes = source;
  if (typeof source === "string" || source instanceof URL) {
    const response = await fetch(source);
    if (!response.ok) {
      throw new Error(`could not load the compiler: ${response.status}`);
    }
    bytes = await response.arrayBuffer();
  }
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const compiler = instance.exports;
  return function compile(text) {
    const source = new TextEncoder().encode(text);
    const ptr = compiler.alloc(source.length);
    new Uint8Array(compiler.memory.buffer, ptr, source.length).set(source);
    const failed = compiler.compile(ptr, source.length);
    // A copy: the next `compile` reuses the memory.
    const result = new Uint8Array(
      compiler.memory.buffer,
      compiler.result_ptr(),
      compiler.result_len(),
    ).slice();
    return failed ? { error: new TextDecoder().decode(result) } : { wasm: result };
  };
}
