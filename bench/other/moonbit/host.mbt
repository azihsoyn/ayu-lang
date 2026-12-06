// The clock and the arguments where `moon run` is the host.

///|
let started : @bench.Timestamp = @bench.monotonic_clock_start()

///|
/// Microseconds since the program started, on a monotonic clock.
fn clock_us() -> Double {
  @bench.monotonic_clock_end(started)
}

///|
/// The program's name, then its arguments.
fn arguments() -> Array[String] {
  @env.args()
}
