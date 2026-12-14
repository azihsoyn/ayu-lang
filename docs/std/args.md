<!-- Made by `ayu docs` from src/std/args; edit the `///` comments there. -->

# std/args

std/args: a program's command-line arguments, read as a type, as
std/config reads its environment (SPEC §13.6).

```ayu run
import "std/args"

@arg(name: "upload", about: "Sends files to a bucket.")
struct Upload derives Args {
  @arg(positional, help: "the files to send")
  files: Array[String]
  @arg(help: "the bucket they go to")
  bucket: String
  dry_run: Bool
  @arg(short: "j")
  jobs: Option[Int]
  tag: Array[String]
}

fn shown(list: Array[String]) -> String {
  let p: args.Parsed[Upload] = args.parse(list)
  match p {
    args.Run(u) => "${u.files} to ${u.bucket}, dry run ${u.dry_run}, jobs ${u.jobs}, tags ${u.tag}"
    args.Help(text) => text
    args.Wrong(why) => "wrong: ${why}"
  }
}

pub fn main() with Stdio {
  print(shown(["a.csv", "b.csv", "--bucket", "exports", "-j", "4", "--tag=x", "--tag", "y"]))
  print(shown(["a.csv", "--jobs", "four", "--bucket", "exports"]))
  print(shown(["a.csv", "--bucket", "exports", "--dry-rn"]))
  print(shown(["a.csv"]))
  print(shown(["--help"]))
}
```

```output
["a.csv", "b.csv"] to exports, dry run false, jobs Some(4), tags ["x", "y"]
wrong: --jobs takes an integer
wrong: --dry-rn is not an option; did you mean --dry-run?
wrong: --bucket is required
Sends files to a bucket.

Usage: upload [OPTIONS] [<FILES>...]

Arguments:
  [<FILES>...]  the files to send

Options:
      --bucket <BUCKET>  the bucket they go to (required)
      --dry-run
  -j, --jobs <JOBS>
      --tag <TAG>        (may be given again)
  -h, --help             this help
```

**A field is an option** of its name with `-` for `_` (`dry_run` is
`--dry-run`), and its type says how it is given: a `Bool` is a flag, with
no value; an `Option` may be left out; an `Array` may be given again, or
not at all; any other is required, once. A value is `--name value` or
`--name=value`, or with a short letter `-j 4`, `-j=4` or `-j4`; one that
begins with `--` is not taken as a value, and after `--` every argument is
positional. Short letters may be written together, as getopt reads them:
`-xvf a.tar` is `-x -v -f a.tar`, and where a letter takes a value the
rest of the word is it (`-xfa.tar`). A field's type, or its items',
implements `args.Value`: `String`, `Int` and `Float` do, and a program's
own type may.

**`@arg(...)`** says what the type cannot: before a field, `positional`
(in order: those given once, then one that may be left out, then one
`Array` that takes the rest), `short: "j"`, `help: "..."` and `command`
(below); before the struct, `name` (the program's name in the help; the
struct's in kebab case without it) and `about`. An `@arg` that says
anything else, a short letter twice or `h`, a field named `help`, and a
`Bool` that is positional are errors at compile time.

**`args.run(f)` is `main`'s exit status**: `pub fn main() -> Int with Env,
Stdio = args.run(upload)`. The help (`--help`, `-h`) is written to standard
output and is 0; a wrong argument is written to standard error with where
the help is, and is 2, as getopt's and clap's are; `f` returning
`Err(why)` writes `why` to standard error and is 1. `args.parse(list)` is
pure: it gives `Run(t)`, `Help(text)` or `Wrong(why)`, for a test or a
program that answers otherwise.

**An error never has a value in it**, only the option's name: an argument
may be a token (`--token ...`) that does not belong in a log. An unknown
option names the nearest one.

**Commands**, as `git commit` and `git push` are: an enum that derives
`Args` is a program of commands, each constructor one by its name in kebab
case, holding a value of a type that derives `Args` (its own options) or
none (`tool version`). The first argument chooses the command, and the
rest are the command's: `tool --help` lists the commands with each
constructor's `@arg(help: "...")`, and `tool upload --help` is the
command's own help, under the name `tool upload`. A command that holds
another enum that derives `Args` has commands of its own.

```ayu
import "std/args"

struct Upload derives Args {
  @arg(positional)
  files: Array[String]
  bucket: String
}

@arg(name: "tool", about: "Moves files.")
enum Tool derives Args {
  @arg(help: "sends files to a bucket")
  Upload(Upload)
  Version
}

pub fn main() -> Int with Env, Stdio = args.run(run)

fn run(t: Tool) -> Result[(), String] with Stdio {
  match t {
    Upload(u) => print("${u.files.len()} files to ${u.bucket}")
    Version => print("tool 1.0")
  }
  Ok(())
}
```

**Options of the whole program** come before its command, as `git -C dir
status` and `docker --host h ps` take them: a struct that derives `Args`
with a field `@arg(command)`, of an enum of commands, beside its options.
The first argument that is not an option (nor an option's value), or the
one after `--`, is the command, and the rest are the command's: `tool -v
--config c.toml upload a.csv`. `tool --help` lists the program's options
and its commands; `tool upload --help` is the command's. An option of the
program written after the command is an error that says where it goes
(`--config is an option of tool, and comes before the command: tool
--config ...`). Such a struct has no positional arguments, and one field
of commands.

```ayu
import "std/args"

struct Upload derives Args {
  @arg(positional)
  files: Array[String]
}

enum Command derives Args {
  Upload(Upload)
  Version
}

@arg(name: "tool")
struct Tool derives Args {
  @arg(short: "v", help: "says more")
  verbose: Bool
  config: Option[String]
  @arg(command)
  command: Command
}
```

`examples/args.ayu` tests each of the above.

## Types

### Args

```ayu fragment
pub trait Args {
  fn parse_args(list: Array[String], program: String) -> Parsed[Self]
}
```

What `derives Args` implements: the arguments `list` as the type.
`program` is the program's name in the help, "" for the type's own: a
command's is the program's and its own (`tool upload`).

### Command

```ayu fragment
pub struct Command {
  name: String
  about: String
  options: Array[Opt]
}
```

A program's options and positional arguments, in the order of its fields.

### Opt

```ayu fragment
pub struct Opt {
  field: String
  name: String
  short: String
  help: String
  kind: Kind
  positional: Bool
}
```

An option, or a positional argument: its field, its name on the command
line (without `--`), a letter (`-j`) or "", its help, and how it is given.

### Kind

```ayu fragment
pub enum Kind derives Eq {
  // A `Bool`: there or not, with no value.
  Flag
  // Given once.
  One
  // An `Option`: once or not at all.
  Maybe
  // An `Array`: as many times as wanted, or none.
  Many
}
```

How many times an option is given, as its field's type says.

### Value

```ayu fragment
pub trait Value {
  fn from_arg(text: String) -> Result[Self, String]
}
```

A type an argument is read as: a field's, or an `Option`'s or an
`Array`'s items. Its error is what the argument should have been ("an
integer"), never the argument.

### Found

```ayu fragment
pub opaque struct Found
```

What was found for each field: the arguments given for it, in order.

### Parsed

```ayu fragment
pub enum Parsed[T] {
  Run(T)
  Help(String)
  Wrong(String)
}
```

What the arguments are: the type, the help that was asked for, or why
they are wrong.

### Sub

```ayu fragment
pub struct Sub {
  name: String
  help: String
}
```

A command of an enum that derives `Args`: its name and its help.

### Choice

```ayu fragment
pub enum Choice {
  Chose(Int, Array[String])
  Stop(String, Bool)
}
```

Which command the first argument is, and the arguments after it; or the
help (`true`) or why the arguments are wrong (`false`).

## Traits implemented

- `impl Value for String`
- `impl Value for Int`
- `impl Value for Float`

## Functions

### Found.flag

```ayu fragment
fn args.Found.flag(self: args.Found, field: String) -> Bool
```

Whether the flag `field` was given.

### Found.one

```ayu fragment
fn args.Found.one[T: args.Value](self: args.Found, field: String) -> Result[T, String]
```

The value of `field`, which was given once.

### Found.maybe

```ayu fragment
fn args.Found.maybe[T: args.Value](self: args.Found, field: String) -> Result[Option[T], String]
```

The value of `field`, if it was given.

### Found.many

```ayu fragment
fn args.Found.many[T: args.Value](self: args.Found, field: String) -> Result[Array[T], String]
```

Every value of `field`, in the order they were given.

### Found.name_of

```ayu fragment
fn args.Found.name_of(self: args.Found, field: String) -> String
```

The option that `field` is read from, as the command line writes it
(`--dry-run`), for an error; the field's name if it has none.

### parse

```ayu fragment
fn args.parse[T: args.Args](list: Array[String]) -> args.Parsed[T]
```

The arguments `list` (`args()`, without the program's name) as a `T`.

### parse_as

```ayu fragment
fn args.parse_as[T: args.Args](list: Array[String], *, program: String) -> args.Parsed[T]
```

As `parse`, with the program named `program` in the help: what the
`Args` of an enum calls for the type of the command chosen.

### parse_struct

```ayu fragment
fn args.parse_struct[T](list: Array[String], program: String, c: args.Command, made: fn(args.Found) -> Result[T, String]) -> args.Parsed[T]
```

What `derives Args` writes for a struct: the arguments `list` by the
options and positional arguments of `c`, and the struct `made` of what
was found.

### parse_commanded

```ayu fragment
fn args.parse_commanded[T, C: args.Args](list: Array[String], program: String, c: args.Command, made: fn(args.Found, C) -> Result[T, String]) -> args.Parsed[T]
```

What `derives Args` writes for a struct with a field `@arg(command)`:
the options of `c`, which come before the command (`tool -v upload`, as
`git -C dir status`), then the command of type `C` and the arguments
after it, which are the command's. `made` makes the struct of both.
`--help` before the command is the program's help: its options and its
commands; after it, the command's.

### choose

```ayu fragment
fn args.choose(list: Array[String], program: String, about: String, subs: Array[args.Sub]) -> args.Choice
```

What `derives Args` writes for an enum: which of `subs` the first of
`list` names. `program` and `about` are for the help.

### alone

```ayu fragment
fn args.alone[T](rest: Array[String], program: String, about: String) -> Option[args.Parsed[T]]
```

What `derives Args` writes for a command with nothing in it
(`tool version`): `None` when nothing follows it, and otherwise its
help or why that is wrong.

### run

```ayu fragment
fn args.run[T: args.Args](f: fn(T) -> Result[(), String] with e) -> Int with Stdio, Env, e
```

Needs `Stdio`, `Env` and `e`.

Runs `f` on the program's arguments as a `T`, and gives the program's exit
status: 0 when it is `Ok` or the help was asked for, 1 when it is
`Err(why)` (written to standard error), and 2 when the arguments are
wrong (written to standard error, with how to see the help).
