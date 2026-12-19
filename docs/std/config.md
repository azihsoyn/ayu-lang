<!-- Made by `ayu docs` from src/std/config; edit the `///` comments there. -->

# std/config

**Not in a browser:** the functions that need `Fs` and `Env`, which a page does not have.

std/config: a program's settings, read from the environment as a type
(SPEC §13.6).

```ayu
import "std/config"
import "std/json"

struct Settings derives Json {
  port: Int
  database_url: String
  debug: Option[Bool]
}

pub fn main() with Env, Stdio {
  let read: Result[Settings, json.Error] = config.read()
  match read {
    Ok(settings) => print("on port ${settings.port}")
    Err(why) => print("cannot start: ${why}")        // PORT: expected an Int
  }
}
```

**A field is the variable of its name in upper case**: `database_url` is
`DATABASE_URL`. A variable does not say whether `8080` is a number or
text, and the field does (`json.from_texts`). A variable that is not set
is a field that is missing: an `Option` reads it as `None`.

`config.read()` needs `Env` (it calls `env_vars()`). `config.from(vars)`
makes the settings from variables given as `Array[(String, String)]`, and
is pure: it is what a test calls. `config.read_prefixed("APP_")` and
`config.from_prefixed(vars, prefix: "APP_")` read only the variables whose
names start so, without the prefix: `port` is `APP_PORT`. A type with
`@json(strict)` then refuses a misspelled variable, which it cannot among
all of the environment's.

**An error names the variable, and not what it holds**: `PORT: expected
an Int`, `DATABASE_URL: is not set`. An error is printed and kept in
logs, and a variable may hold a secret, whether or not its field says so.
It is the first variable that does not fit, not all of them.

**A secret is a `Secret` from the start**: `db_password: Secret[String]`.
The settings then cannot be printed or sent. A secret that is set to
nothing is an error (`WEBHOOK_KEY: is empty`, for `WEBHOOK_KEY=` or
spaces): a key that is empty signs for anyone. One that may be left out is
an `Option[Secret[String]]`, and is left out. A field that is not a
`Secret` may be empty.

**What is nearly a value is not guessed at.** Two variables that differ
only in their case (`PORT` and `port`) are one setting, and an error. A
list with nothing between two commas, or after the last (`HOSTS=a,`), is
an error (`HOSTS[1]: is empty`). A number or a `Bool` is read without the
spaces and the line's end around it (a value from a file of secrets ends
with one), but `yes`, `1` and `TRUE` are not a `Bool`, nor `0x1F`, `08`
and `1e3` an `Int`, and a variable set to nothing is not a number.

**A length of time says its unit**: `timeout: Duration` reads
`TIMEOUT=30s`, `1h30m` or `PT30S`, and `TIMEOUT=30` is an error.

**A list is the items between commas**: `hosts: List[String]` reads
`HOSTS=a, b` as two, and `HOSTS=` as none. The field says so, not the
variable: `greeting: String` reads `GREETING=hello, world` as it is.

**A struct in a field is the variables that start with its name**: with
`db: Database`, `DB_URL` is the `url` of the database, and so on inwards;
`smtp: Option[Smtp]` is `None` when none of `SMTP_HOST`, `SMTP_PORT` is
set. The type says which variable is which field (`json.Shape`), so
nothing is guessed: `DB_URL` is `db.url` because `db` takes a struct that
has `url`. An error names the variable of whichever part (`SMTP_PORT:
expected an Int`); an optional part with one variable set and another
missing is an error, not `None`; a variable that two fields could mean
(`db_url` next to `db.url`) is an error that names both; and a part with
`@json(strict)` refuses a variable that starts with its name and is none
of its fields (`SMTP_PROT: not a field of Smtp`). A struct whose
`FromJson` is written by hand is read as one value.

**`config.load("settings.json")` reads a file, and the environment over
it** (`with Fs, Env`): a variable that is set is read in place of what the
file has, and the rest of the file stays. The file's fields are the
type's, as JSON names them (`db.url`); the variables are placed as without
a file (`DB_URL`). An error is the variable's or the file's, by the
field's path (`db.url: expected a String, in settings.json`), and what
neither has names both (`db.url: is not set: give it in settings.json, or
as DB_URL`). A file that is not there, or is not an object, is an error.
`config.load_prefixed(path, prefix: "APP_")` takes only the variables that
start so; `config.from_file(name, text: text, vars: vars)` and
`from_file_prefixed` are pure. The format is the name's ending: `.json`,
`.toml` (std/toml), or `.yaml` and `.yml` (std/yaml), each read into the
same `json.Value`.

`examples/config.ayu` tests each of the above.

## Functions

### read

```ayu fragment
fn config.read[T: json.FromJson]() -> Result[T, json.Error] with Env
```

Needs `Env`.

The environment as a `T`.

### read_prefixed

```ayu fragment
fn config.read_prefixed[T: json.FromJson](prefix: String) -> Result[T, json.Error] with Env
```

Needs `Env`.

As `read`, of the variables whose names start with `prefix`, without it:
with `"APP_"`, the field `port` is `APP_PORT`. A type that refuses the
fields it does not know (`@json(strict)`) then refuses a misspelled
variable too, which it cannot among all of the environment's.

### from

```ayu fragment
fn config.from[T: json.FromJson](vars: Array[(String, String)]) -> Result[T, json.Error]
```

Variables, each a name and its value, as a `T`: what `read` does with the
environment's.

### from_prefixed

```ayu fragment
fn config.from_prefixed[T: json.FromJson](vars: Array[(String, String)], *, prefix: String) -> Result[T, json.Error]
```

As `from`, of the variables whose names start with `prefix`.

### load

```ayu fragment
fn config.load[T: json.FromJson](path: String) -> Result[T, json.Error] with Fs, Env
```

Needs `Fs` and `Env`.

The settings in the file at `path`, and the environment over them: a
variable that is set is read in place of what the file has, so the file
holds what is the same everywhere and the environment what is not (and
what is secret). The file's format is its name's ending: `.json`, `.toml`, or `.yaml` (`.yml`).

### load_prefixed

```ayu fragment
fn config.load_prefixed[T: json.FromJson](path: String, *, prefix: String) -> Result[T, json.Error] with Fs, Env
```

Needs `Fs` and `Env`.

As `load`, of the variables whose names start with `prefix`.

### from_file

```ayu fragment
fn config.from_file[T: json.FromJson](name: String, *, text: String, vars: Array[(String, String)]) -> Result[T, json.Error]
```

What `load` does with the file's text and the environment's variables:
`config.from_file("settings.json", text: text, vars: vars)`. It is pure, for a test.

### from_file_prefixed

```ayu fragment
fn config.from_file_prefixed[T: json.FromJson](name: String, *, text: String, vars: Array[(String, String)], prefix: String) -> Result[T, json.Error]
```

As `from_file`, of the variables whose names start with `prefix`.
