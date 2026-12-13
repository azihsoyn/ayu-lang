<!-- Made by `ayu docs` from src/std/config; edit the `///` comments there. -->

# std/config

std/config: a program's settings, read from the environment as a type
(SPEC §13.6).

```ayu fragment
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
    Err(why) => print("cannot start: ${why}")      // PORT: expected an Int
  }
}
```

A field is the variable of its name in upper case: `database_url` is
`DATABASE_URL`. A variable does not say whether `8080` is a number or
text, and the field does (`json.from_texts`). A variable that is not set
is a field that is missing: an `Option` reads it as `None`. A field that
takes a list reads the items between commas: `HOSTS=a, b` is two. A field
that takes a struct reads the variables that start with its name: `db:
Database` reads `DB_URL` as the `url` of the database.

`config.load("settings.json")` reads the settings in a file, and the
environment over them: a variable that is set is read in place of what the
file has.

Reading the variables needs `Env`. Making the settings from them is pure:
a test gives `config.from` the variables it wants.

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
