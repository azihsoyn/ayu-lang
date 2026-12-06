// The clock for the `wasm` target (linear memory), from WASI preview 1, so
// that Wasmtime can run the module. There are no arguments there: it runs
// every benchmark 15 times.

///|
fn clock_time_get(id : Int, precision : Int64, out : Int) -> Int = "wasi_snapshot_preview1" "clock_time_get"

///|
extern "wasm" fn load64(at : Int) -> Int64 =
  #|(func (param i32) (result i64) (i64.load (local.get 0)))

///|
extern "wasm" fn store64(at : Int, value : Int64) =
  #|(func (param i32) (param i64) (i64.store (local.get 0) (local.get 1)))

///|
/// Microseconds on WASI's monotonic clock (id 1). WASI writes the time into
/// memory: into eight bytes at address 8, whose contents are put back.
fn clock_us() -> Double {
  let saved = load64(8)
  ignore(clock_time_get(1, 1, 8))
  let ns = load64(8)
  store64(8, saved)
  ns.to_double() / 1000.0
}

///|
fn arguments() -> Array[String] {
  ["benchmarks", "--runs", "15"]
}
