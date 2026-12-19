<!-- Made by `ayu docs` from src/std/process; edit the `///` comments there. -->

# std/process

**Not in a browser:** the functions that need `Process`, which a page does not have.

std/process: running other programs (SPEC §6.1, §12.5).

```ayu fragment
import "std/process"

let out = process.run(process.Command.new("git", ["log", "--oneline"]))?
out.status            // 0
out.stdout_text()     // Some("1a2b3c4 ...\n")
process.status(process.Command.new("vim", ["notes.txt"]))?   // the editor uses the terminal
```

A program runs only if `[process]` in ayu.toml lists it (`run = ["git"]`);
without the table, none runs. It runs as itself, never through a shell, so
an argument is passed as it is and cannot add a command. It gets `PATH`,
`HOME`, `USER`, `LANG`, `LC_*`, `TERM` and `TMPDIR` from the program's
environment, and what `env` sets: nothing else, so a key in the
environment reaches it only when the code hands it over.

`run` waits, and gives the status and what it wrote; `status` lets it use
the program's own standard input, output and error, and gives the status.
A status is the exit code, or 128 and the signal that ended it. A task
that is cancelled ends the child (SIGTERM, then SIGKILL) and gets
`Err("cancelled")`. A recording keeps each run, and a replay runs nothing.

## Types

### Command

```ayu fragment
pub struct Command {
  program: String
  args: Array[String]
  env: Array[(String, String)]
  dir: Option[String]
  input: Bytes
}
```

A program to run, with its arguments: `Command.new("git", ["status"])`.

### Output

```ayu fragment
pub struct Output {
  // The exit code, or 128 and the signal that ended it.
  status: Int
  stdout: Bytes
  stderr: Bytes
}
```

What a program that `run` ran ended with.

## Functions

### Command.new

```ayu fragment
fn process.Command.new(program: String, args: Array[String]) -> process.Command
```

`program` is a name, looked up in `PATH`, or an absolute path: as
`[process]` lists it.

### Command.env

```ayu fragment
fn process.Command.env(self: process.Command, key: String, value: String) -> process.Command
```

The variable `key` set to `value` in the child's environment.

### Command.dir

```ayu fragment
fn process.Command.dir(self: process.Command, dir: String) -> process.Command
```

Runs it in `dir` (which `[fs]`, if the program has it, must allow).

### Command.stdin

```ayu fragment
fn process.Command.stdin(self: process.Command, input: Bytes) -> process.Command
```

What `run` writes to its standard input.

### Output.success

```ayu fragment
fn process.Output.success(self: process.Output) -> Bool
```

Whether it exited with the status 0.

### Output.stdout_text

```ayu fragment
fn process.Output.stdout_text(self: process.Output) -> Option[String]
```

What it wrote, as text; `None` if that is not UTF-8.

### Output.stderr_text

```ayu fragment
fn process.Output.stderr_text(self: process.Output) -> Option[String]
```

What it wrote to its standard error, as text; `None` if that is not UTF-8.

### run

```ayu fragment
fn process.run(cmd: process.Command) -> Result[process.Output, String] with Process
```

Needs `Process`.

Runs `cmd` and waits for it, with its output captured.

### status

```ayu fragment
fn process.status(cmd: process.Command) -> Result[Int, String] with Process
```

Needs `Process`.

Runs `cmd` with the program's own standard input, output and error (an
editor, a pager), and gives its status.
