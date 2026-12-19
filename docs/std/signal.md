<!-- Made by `ayu docs` from src/std/signal; edit the `///` comments there. -->

# std/signal

**Not in a browser:** the functions that need `Signal`, which a page does not have.

std/signal: signals a program takes itself (SPEC §8.2).

```ayu fragment
import "std/signal"

let hups = signal.listen([signal.Hup])?
loop {
  let _ = hups.next()?          // waits for SIGHUP; Err("cancelled") on shutdown
  reload()
}

signal.cancel_on_stop()          // ^C cancels every task, which then clean up
let t = spawn work()
t.join()?
```

A program that says nothing stops at the first ^C. One that takes a
signal gets it from `next()` instead; if it comes again before `next()`
took the last one, the program stops at once, so ^C always gets through.
A recording keeps each signal `next()` took, and a replay gives it back.

## Types

### Signal

```ayu fragment
pub enum Signal derives Eq {
  Hup
  Int
  Term
  Quit
  Usr1
  Usr2
  // The terminal's new size: for a full-screen tool.
  Winch
}
```

A signal the program can take, by its name without `SIG`: `Int` is
`SIGINT`, the ^C of a terminal.

### Signals

```ayu fragment
pub opaque struct Signals
```

The signals `listen` took, waiting until `next()` takes them.

## Traits implemented

- `impl Show for Signal`

## Functions

### listen

```ayu fragment
fn signal.listen(list: Array[signal.Signal]) -> Result[signal.Signals, String] with Signal
```

Needs `Signal`.

Takes the signals in `list` from now on: they no longer do what they do
by default, but wait for `next()`.

### cancel_on_stop

```ayu fragment
fn signal.cancel_on_stop() with Signal
```

Needs `Signal`.

From the first SIGINT, SIGTERM, SIGHUP or SIGQUIT that is not taken, every
task is cancelled instead of the program stopping at once: its waits give
`Err("cancelled")`, and it ends with 128 + the signal's number. It
cancels tasks, as the end of a grace period does: run the work in one
(`let t = spawn work()`, then `t.join()`); `main`'s own waits go on.

### Signals.next

```ayu fragment
fn signal.Signals.next(self: signal.Signals) -> Result[signal.Signal, String] with Signal
```

Needs `Signal`.

The next signal, the oldest first; `Err("cancelled")` when the task is
cancelled.

### Signals.close

```ayu fragment
fn signal.Signals.close(self: signal.Signals) with Signal
```

Needs `Signal`.

Gives its signals back to what they do by default.
