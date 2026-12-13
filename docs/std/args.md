<!-- Made by `ayu docs` from src/std/args; edit the `///` comments there. -->

# std/args

std/args: a program's command-line arguments, read as a type (SPEC §13.6).

```ayu fragment
import "std/args"

struct Upload derives Args {
  @arg(positional, help: "the files to send")
  files: Array[String]
  @arg(help: "the bucket they go to")
  bucket: String            // --bucket NAME, which must be given
  dry_run: Bool             // --dry-run, a flag
  @arg(short: "j")
  jobs: Option[Int]         // --jobs 4, or -j 4, or not at all
  tag: Array[String]        // --tag a --tag b
}

pub fn main() -> Int with Env, Stdio = args.run(upload)
```

A field is the option of its name, with `-` for `_`. Its type says how it
is given: a `Bool` is a flag, with no value; an `Option` may be left out;
an `Array` may be given again and again; any other must be given once.
`--name value` and `--name=value` are the same, and after `--` every
argument is positional. Short letters may be written together, as getopt
reads them: `-xvf a.tar`, and `-j4` where `j` takes a value.

Options of the whole program come before its command (`tool -v upload`):
a field `@arg(command)`, of an enum that derives `Args`, beside them.

`--help` (and `-h`) is the help, made from the declaration: `run` writes it
and the program ends with 0. An argument that is wrong is written to
standard error and the program ends with 2, as getopt's and clap's do; a
function that returns `Err(why)` ends it with 1.

**An error never has a value in it**, only the option's name: an argument
may be a token (`--token ...`) that does not belong in a log.

Making the type from the arguments is pure: a test gives `args.parse` the
arguments it wants.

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
