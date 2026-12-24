<!-- Made by `ayu docs` from src/std/db; edit the `///` comments there. -->

# std/db

**Not in a browser:** the functions that need `Db`, which a page does not have.

std/db: a SQL database: statements written as templates, rows read as
types (SPEC §13.6). It needs `Db`.

```ayu fragment
import "std/db"

struct Customer derives Row { id: Int, email: PII[String], plan: String }

let pool = db.open(settings.database_url)?                    // a Secret[String]
let found: Option[Customer] = pool.maybe(t"select id, email, plan from customers where id = ${id}")?
let page: Array[Customer] = pool.rows(t"select id, email, plan from customers order by id limit ${n}")?
let total: Int = pool.one(t"select count(*) from customers")?
let changed = pool.run(t"update customers set plan = ${plan} where id = ${id}")?
```

- **SQL is a template, and only a template** (`t"..."`, §4): a `db.Sql`. What is in a
`${...}` is sent beside the statement as a parameter and is never in its text, so a
value cannot be read as SQL. Text is not SQL: `pool.rows("select ...")` does not
compile, and neither does putting a `db.Sql` together by hand.
- A hole takes an `Int`, `Float`, `Bool`, `String` or `Bytes`; an `Option` of one
(`None` is null); an `Array` or a `List` of one, which is one parameter, an array
(`where id = any(${ids})`); a `PII` of one, stored as what it is. A `Secret` is
not a parameter until `expose()` says so, and the error says that.
- **SQL goes in SQL**: a hole takes a `db.Sql`, so a statement with a part that is
there or not is written without joining text.
`let only: db.Sql = if active { t" and active" } else { t"" }`, then
`t"select ... where tenant = ${tenant}${only}"`.
- **`db.join(parts, between: sql)`** is the parts as one, each with its own parameters,
with one text between them. (Slonik's `sql.join`.) No part is no SQL. It is the
general tool, which `ayu check --db` does not follow; the functions below are
for what a program builds most, and are checked.
- **`db.values(rows, row)`** is the rows of an `insert`, each made by the function
`row`: `($1, $2), ($3, $4)`. **`db.set(assignments)`** is what an `update` sets,
of the assignments that are there (`t""` is not), which is how a field that was
not given is left as it is: `plan = $1, note = $2`. Both give an
`Option[db.Sql]`: with no rows, or no assignment, there is no SQL to write
(`values` and `set` take at least one), so it is `None` and the program says what
happens then.

```text
match db.values(customers, fn(c: New) -> db.Sql { t"(${c.email}, ${c.plan})" }) {
  Some(rows) => pool.run(t"insert into customers (email, plan) values ${rows}")
  None => Ok(0)
}
```

- *Why an `Option`.* Other libraries take one of three ways with no rows: not
sending the statement and giving 0 (Django's `bulk_create`, Ecto's
`insert_all`, Prisma's `createMany`), an error when it is called (Rails'
`insert_all`, GORM, Drizzle), or sending SQL that does not parse (sqlx's
`push_values`, Kysely). The first does something the statement does not say,
and the others are found when the program runs. Here it is in the type, so
the case is written, and what is in `Some` is always SQL that can be sent.
- *The types they take are derived* (§4, derived structs) from the one a row is
read as, so the table's columns are written once (`examples/db.ayu`):

```ayu fragment
struct Customer derives Row { id: Int, email: PII[String], plan: String }
struct New = Customer omit(id)                 // what an insert takes
struct Patch = Customer omit(id) partial       // a change: each field there or not
struct Card = Customer pick(id, plan) derives Row  // what a list reads
// the row of a join: `select o.id, o.total, c.id as customer_id, c.email from ...`
struct Line = Order pick(id, total) + Customer pick(id as customer_id, email) derives Row

fn row(New { email, plan }: New) -> db.Sql = t"(${email}, ${plan})"

fn changes(patch: Patch) -> Option[db.Sql] {
  let Patch { email, plan } = patch
  let of_plan: db.Sql = match plan {
    Some(p) => t"plan = ${p}"
    None => t""
  }
  let of_email: db.Sql = match email {
    Some(e) => t"email = ${e}"
    None => t""
  }
  db.set([of_plan, of_email])
}
```

A column added to `Customer` is a field of `New` and of `Patch`. The statements
are still the program's: nothing writes `insert` or `set` from a struct's
fields. What keeps them in step is the struct pattern (§5), which names every
field: with a `note` added to `Customer`, `row` and `changes` do not compile
(`this pattern for 'Patch' does not name its field 'note'`) until each puts it in its SQL, or
says `note: _`. A function that reads `patch.plan` in place of the pattern
compiles without the new field; `ayu lint` then reports a field that nothing
reads at all (`unread_field`, §12.3).
- **`db.all_of(conditions)`** and **`db.any_of(conditions)`** are the conditions of
a `where` that are there or not: `(a) and (b)`, `(a) or (b)`. A condition that is
no SQL (`t""`) is not there, which is how a search leaves a filter out; with none
there, `all_of` is `true` and `any_of` is `false`. Each condition is in its own
parentheses, so an `or` inside one stays inside.

```ayu fragment
fn search(plan: Option[String], only_active: Bool) -> db.Sql {
  let of_plan: db.Sql = match plan {
    Some(p) => t"plan = ${p}"
    None => t""
  }
  let active: db.Sql = if only_active { t"active" } else { t"" }
  t"select id, plan from customers where ${db.all_of([of_plan, active])}"
}
```

They are the query builder for a `where`, and what they build is proved by
`ayu check --db` (below), which `db.join` over a list is not.
- **What a user typed is not a pattern**: `db.like_exact(text)` is `text` with its
`%`, `_` and `\` written to stand for themselves, so
`where name like ${db.like_exact(typed) + "%"}` finds what starts with what was
typed. A parameter cannot be read as SQL, but in a `like` it is still a pattern:
a `%` typed in matches every row. (Rails' `sanitize_sql_like`.)
- A statement has at most 65535 parameters (the protocol counts them in 16 bits):
one with more is an error before it is sent, which says to send the rows in
several statements. Making a statement takes time in proportion to its length.
- **A name that is not known until the program runs** is `db.ident(name)`: it is
written in quotes, so it is a name whatever it holds.
- `q.text()` is the statement as the database is sent it (`... where id = $1`). It
holds no value, so it may be printed and kept.
- `db.unsafe_sql(text)` is the one way around the template, for SQL that is made
elsewhere, such as a migration's file. `ayu lint` reports each call of it (`unsafe_sql`, §12.3).
- **What is wanted back chooses the function**, not the kind of statement:
`insert ... returning id` is read with `one`.

| | gives | no row | more than one |
| --- | --- | --- | --- |
| `pool.one(q)` | `T` | `Err(db.NoRow)` | `Err(db.ManyRows)` |
| `pool.maybe(q)` | `Option[T]` | `None` | `Err(db.ManyRows)` |
| `pool.rows(q)` | `Array[T]` | an empty array | all of them |
| `pool.run(q)` | how many rows it changed | `0` | (rows it returns are dropped) |

- **A row is read as a struct by the names of its columns**: `derives Row` is what
reads one. A column that the struct does not have is left, and one that it has and
the row does not is an error, for an `Option` too (`None` is null).
- **`@column("customer_id")`** before a field says the column's name where it is not
the field's. It is for rows and tables alone: `@json` says nothing of a column, and
`@column` nothing of JSON.
- A type that is not a struct reads a row of one column as that column's value:
`let id: Int = pool.one(t"insert ... returning id")?`. So are read the numbers, `Bool`,
`String`, dates and times, `uuid.Uuid`, `json.Value`, and an `Option`, a list or a
`PII` of what `FromJson` reads. For an enum of one's own,
`impl db.Row for Plan { fn read_row(row: db.Cells) -> Result[Plan, db.Error] = row.value() }`.
- A tuple of two to six values reads a row of as many columns, in their order:
`let rows: Array[(Int, String)] = pool.rows(t"select id, plan from customers")?`.
- A field is read from its column by its type's `FromJson`, so an enum or a struct
that derives it can be one (a struct from a `jsonb`).
- Columns come as the driver gives them (§6.1): `uuid`, `numeric`, dates and times
are text, `json` and `jsonb` nested JSON, arrays arrays.
- **`pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[T, db.Error] { ... })`** runs the
function in a transaction: what it does takes effect if it gives `Ok`, and none of
it if it gives `Err`. `tx` has `one`, `maybe`, `rows` and `run`, as a pool does.
None of it takes effect either if the task fails or is cancelled half way: the
host rolls back a transaction its task leaves open (§6.1). In a cancelled task a
statement gives `Cancelled`, and one running when the cancellation comes is
stopped.
- **`db.Error`** is an enum to match on: `Unique(constraint)`,
`ForeignKey(constraint)`, `NotNull(message)`, `Check(constraint)`, `Conflict` (a
serialization failure or a deadlock: the same statements may pass when run again),
`Timeout`, `Cancelled`, `TooManyRows`, `NoRow`, `ManyRows`, `Closed`, `Connect(message)`
(no connection was made, and nothing was sent), `Lost(message)` (below),
`Row(json.Error)` (a row is not what the type reads) and `Other(code, message)`.
- **An error does not say what a row or a parameter held.** The database's detail
(`Key (email)=(...) already exists`) is left out; a row that does not fit says
where and not what (`row[1].email: expected a String`); the message of a value
that does not fit is kept without the value, in the error itself and not only
where it is shown: what follows a colon and what is in quotes are left out of
the errors of data (class 22), so `invalid input syntax for type integer: "x"` is
`invalid input syntax for type integer (22P02)`, and `value "9999999999" is out
of range for type integer` is `value is out of range for type integer (22003)`.
- **Limits are on from the start**: `db.open(url)` is
`db.pool(url).open()`, with `.max_connections(10)`, `.connect_timeout(Duration.s(5))`,
`.statement_timeout(Duration.s(30))` and `.max_rows(10000)` to change them, each to more
than 0, and a time to a millisecond or more (a contract: there is no pool without limits). More rows
than that is `TooManyRows`, not a program out of memory. The URL is a
`Secret[String]`, as `std/config` reads one. A database on another machine is
connected to inside TLS, verified, unless the URL says `sslmode=disable`;
`.trust(pem)` names the authorities that issued its certificate when they are not
public ones (§6.1, `sslmode`).
- **A pool does not wait without end, or fail a statement for a connection that was
closed.** When every connection is in use, a call waits for one for as long as the
connect timeout and is then `Connect("no connection of the pool came free in 5000 ms:
all 10 are in use")`: a task that holds every connection and asks for one more (a
statement on the pool inside `pool.transaction`, with a pool of one) would wait for
itself. A connection that the server closed while it lay idle (a failover, a restart,
a proxy's idle timeout) is found before the next statement is run on it: it is dropped
and the statement goes to another connection. Only one that closed within a second of its
last use is found by a statement that was prepared on it before, whose call is `Lost`.
A statement that may have run is never run again, since it could change
the rows twice: if the connection is lost while it runs, or in a transaction, the call
is `Lost`, and the connection is not used again.
- **A statement is prepared once on a connection**, which keeps the last 100, so to run
it again is one round trip and not two. It is by the statement's text, in which values
are not, and nothing is written for it. `.statement_cache(n)` of the pool says another
number, and 0 none. A proxy that gives each statement another connection has to know
prepared statements, with either (PgBouncer 1.21, with `max_prepared_statements`). Where a table's columns change while the program runs, a statement that no
longer fits is prepared again, and run again if it took no effect; in a transaction its
error fails that. The types of its parameters are those of when it was prepared, for at
most 5 minutes: a migration that gives a column a type that reads the same text as
something else (`timestamp` to `timestamptz`) is followed by a restart of the program.
After five runs, Postgres may use one plan for all values: where that is a bad one,
`alter role ... set plan_cache_mode = force_custom_plan`.
- **After `Lost`, whether the statement took effect is not known**: the database may
have run it, and only its answer was lost. So it is not `Connect`, after which a
statement may be run again. What to do is the program's to say: read whether the row is
there, or write so that a second run changes nothing (`on conflict do nothing`, with a
key the program made). A transaction whose `commit` is lost is `Lost` too.
- **`db.ping(url)` says whether the database answers**: it connects, runs `select 1`
and closes, with 500 ms for connecting and 500 ms for the statement, and gives
`Result[(), db.Error]`. It is for a readiness check (`@health(ready)`, §12.9), which
takes nothing and so cannot ask the program's pool:

```ayu fragment
@health(ready)
fn ready() -> Result[(), String] with Db, Env {
  let settings: Settings = config.read().map_err(fn(e: json.Error) -> String { "${e}" })?
  db.ping(settings.database_url).map_err(fn(e: db.Error) -> String { "${e}" })
}
```

`db.pool(url).connect_timeout(Duration.ms(200)).ping()` is the same with the pool's own limits.
It opens a connection each time, so it says that the database is reachable and takes
the password, not that the program's pool has a connection free; the pool is asked
when a readiness check can be given it (§12.9, *later*). An error is as any other of
`std/db`, and does not say the URL.
- **One way to call any SQL database**, as Go's `database/sql` and Rust's sqlx are:
the SQL is the database's own, and nothing translates it. What connects it to a
database is a driver (below): the host has one, for Postgres, which `db.pool(url)`
uses.
- **Drivers.** A driver is a value, `db.Driver`, that a package gives, and a pool is
opened with it by `db.pool_with(driver, url)`: the same `Pool` and `Tx`, the same
statements, the same errors. `db.pool(url)` is `db.pool_with` with the host's.
- **What a driver is**: `Driver { open }`, a function from the URL (a `Secret`) and
the pool's `db.Settings` (`max_connections`, `connect_timeout` and
`statement_timeout` as `Duration`s, `max_rows`, `trust`) to its `db.Connections`: the functions
`query` (the rows, as JSON text: an array of objects by column name), `exec` (how
many rows changed), `begin` (a `db.Transaction`: `query`, `exec`, `commit`,
`rollback`) and `close`. The functions hold what the driver knows (its
connections), so nothing of a driver is kept by a number. The pool of connections
is the driver's: `std/db` asks for a statement to be run and does not say on which
connection. *(later)* A pool written in Ayu that a driver of single connections
is given.
- **How a statement is written is the driver's**: `db.statement_as(q, placeholder,
name)` gives a `db.Statement`, the text and the parameters (`db.Param`) in order,
writing each parameter as `placeholder` says for its number (`$1` for Postgres,
`?` for MySQL) and each `db.ident` as `name` says (`"a"`, or `` `a` ``). A
parameter's value is in `params` and never in the text, whichever driver writes
it.
- **What a driver keeps to**, which `std/db` cannot check for it: values go beside
the statement; an error (a `db.Error`, which the driver makes) does not say what a
row or a parameter held, nor the URL; a statement that may have run is not run
again; no more connections, time or rows than the settings say.
- The host's driver is the one `ayu check --db` asks (§12): a statement for another
driver is not checked before the program runs. Its reading of Postgres's error
codes and its limit of 65535 parameters are its own, not `std/db`'s.
- *(later)* A driver written in Ayu for a real database: it needs to connect out
(`Net`), which Ayu code cannot do yet, and to offer `Db` for what it does with
`Net`. Until then a driver's functions are written `with Db`, and one that calls
nothing of the host's is for a test:

```ayu run
import "std/db"
import "std/json"

// A driver for a database that is not there: every query gives one row,
// the statement as this driver would send it.
fn mark(_n: Int) -> String = "?"

fn backticks(name: String) -> String = "`" + name.split("`").join("``") + "`"

fn echo(q: db.Sql) -> Result[String, db.Error] with Db {
  let s = db.statement_as(q, mark, backticks)
  Ok("[{\"text\":${json.write(s.text)},\"params\":${s.params.len()}}]")
}

fn count(q: db.Sql) -> Result[Int, db.Error] with Db = Ok(db.statement_as(q, mark, backticks).params.len())

fn done() -> Result[(), db.Error] with Db = Ok(())

fn begin() -> Result[db.Transaction, db.Error] with Db = Ok(db.Transaction { query: echo, exec: count, commit: done, rollback: done })

fn open(_url: Secret[String], s: db.Settings) -> Result[db.Connections, db.Error] with Db {
  if s.max_connections > 4 {
    return Err(db.Connect("this driver has 4 connections"))
  }
  Ok(db.Connections { query: echo, exec: count, begin: begin, close: done })
}

struct Sent derives Row { text: String, params: Int }

fn go(url: Secret[String]) -> Result[(), db.Error] with Db, Stdio {
  let pool = db.pool_with(db.Driver { open: open }, url).max_connections(2).open()?
  let sent: Sent = pool.one(t"select ${db.ident("na`me")} from t where id = ${7} and plan = ${"pro"}")?
  print("${sent.text} / ${sent.params}")
  let changed = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] { tx.run(t"update t set a = ${1}, b = ${2}") })?
  print("${changed}")
  pool.close()
}

@allow(secret_in_source)
pub fn main() with Db, Stdio {
  let url = Secret.new("fake://nowhere")
  match go(url) {
    Ok(_) => print("ok")
    Err(e) => print("${e}")
  }
  match db.pool_with(db.Driver { open: open }, url).open() {
    Ok(_) => print("opened")
    Err(e) => print("${e}")
  }
}
```

```output
select `na``me` from t where id = ? and plan = ? / 2
2
ok
the database could not be reached: this driver has 4 connections
```

- **More than one database**: each has a name, and a type that stands for it
(SPEC §13.6, "Databases"). `Billing.pool(url)` is `db.pool(url)` for that one, and
gives a `db.Pool[Billing]`, so a connection to another is not taken for it. With one
database there is nothing to say, and a pool is a `db.Pool[db.Main]`.

```ayu fragment
@database("billing")
struct Billing derives Database {}

@table("invoices", in: Billing)
struct Invoice derives Table, Row { id: Int, total: Int }

let billing = Billing.pool(settings.billing_url).open()?      // a db.Pool[Billing]
```

`ayu check --db billing=<url>` checks its statements and its tables against it;
without a URL there, it is the one in `BILLING_DATABASE_URL`.
- **A table is a struct** that `derives Table`, and a row one that `derives Row`
(SPEC §13.6, "Tables and rows"). They are for a library that builds statements:
`Order.as("o")` is the table's columns in a statement, each with its type, and a row
picked from tables knows which of their columns it takes: `Line.columns(o, c)`. `std/db` itself builds no
statement of them.

```ayu run
import "std/db"

@table("sales.orders")
struct Order derives Table, Row { id: Int, customer_id: Int, total: Int }

@table("customers")
struct Customer derives Table, Row { id: Int, email: PII[String], plan: String }

struct Line = Order pick(id, total) + Customer pick(email as who) derives Row

pub fn main() with Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let columns = db.join(Line.columns(o, c).columns(), between: t", ")
  let on: db.Sql = t"${o.customer_id.sql()} = ${c.id.sql()}"
  let q: db.Sql = t"select ${columns} from ${o.source()} join ${c.source()} on ${on}"
  print(q.text())

  // What a driver would give for it.
  let rows: Result[Array[Line], db.Error] = db.read_rows("[{\"id\":1,\"total\":20,\"who\":\"ann@example.com\"}]")
  for row in rows.unwrap_or([]) {
    print("${row.id}: ${row.total}")
  }
  let bad: Result[Array[Line], db.Error] = db.read_rows("[{\"id\":1,\"total\":\"20\",\"who\":\"ann@example.com\"}]")
  match bad {
    Ok(_) => print("read")
    Err(e) => print("${e}")
  }
}
```

```output
select "o"."id" as "id", "o"."total" as "total", "c"."email" as "who" from "sales"."orders" as "o" join "customers" as "c" on "o"."customer_id" = "c"."id"
1: 20
a row is not what is read: row[0].total: expected an Int, found a String
```

- There is no context to pass, as Go has: cancelling and deadlines belong to the task
(§8.2), as in Kotlin and Swift.
- Other languages, for how SQL is written: a tag on a template in TypeScript
(postgres.js, Slonik, which takes no text at all), a template that is its own type
in Python 3.14 (`t"..."`), string interpolation that is not a string in C# (EF Core,
after its method that took both was misused) and Scala (doobie). For what is
wanted back: sqlx's `fetch_one` / `fetch_optional` / `fetch_all` / `execute` and

- **Not yet**: `begin` and `commit` apart from one function (a
`db.Tx` is passed to other functions as it is; a transaction that outlives the
function that began it would be a linear value (§4), which a statement cannot yet
borrow, so each would have to give it back); rows read one at a time; client
certificates for TLS; other databases.

`ayu check <program> --db` checks the statements against a database
before the program runs (SPEC §13.6).

## Types

### Sql

```ayu fragment
pub opaque struct Sql
```

A statement, or a part of one: SQL with its parameters beside it. It is
made by a template (`t"select ..."`), and one goes in another's `${...}`.

### Part

```ayu fragment
pub opaque struct Part
```

What a `${...}` of SQL holds.

### Param

```ayu fragment
pub enum Param {
  Null
  Bool(Bool)
  Int(Int)
  Float(Float)
  Text(String)
  Bytes(Bytes)
  Array(Array[Param])
}
```

A parameter's value, as a driver is given it.

### Ident

```ayu fragment
pub opaque struct Ident
```

The name of a table or a column that is not known until the program
runs: `t"select ${db.ident(column)} from t"`. It is written in quotes, so
it is a name whatever it holds.

### Statement

```ayu fragment
pub struct Statement {
  text: String
  params: Array[Param]
}
```

A statement as a driver sends it: its text, with what the database
writes where a parameter is (`$1`, `$2` for Postgres), and the
parameters in that order.

### Error

```ayu fragment
pub enum Error derives Eq {
  // A value that must be the only one is there already: the constraint.
  Unique(String)
  // A row that another row needs, or that is not there: the constraint.
  ForeignKey(String)
  // A column that must have a value was given none: what the database says.
  NotNull(String)
  // A check the table has was not met: the constraint.
  Check(String)
  // Another transaction was in the way; the same statements may pass when
  // they are run again.
  Conflict
  // The statement took longer than it may.
  Timeout
  // The task was cancelled: the statement was not run, or was stopped.
  Cancelled
  // There are more rows than a statement may give.
  TooManyRows
  // `one` found no row; `one` or `maybe` found more than one.
  NoRow
  ManyRows
  // The pool was closed, or the transaction ended.
  Closed
  // No connection could be made, or none of the pool's came free: nothing
  // was sent.
  Connect(String)
  // The connection was lost after it was made, or the server shut down: the
  // database may have run the statement, or committed the transaction.
  Lost(String)
  // A row is not what the type reads: where, and why.
  Row(json.Error)
  // Anything else: the database's code for it, and what it says, without
  // the value it says it of (see `unsaid`).
  Other(String, String)
}
```

Why a statement failed.

### Options

```ayu fragment
pub opaque struct Options[D]
```

How a pool is opened: `db.pool(url).max_connections(4).open()`.

### Settings

```ayu fragment
pub struct Settings {
  max_connections: Int
  connect_timeout: Duration
  statement_timeout: Duration
  max_rows: Int
  // How many prepared statements a connection keeps; 0 is none. A driver that
  // prepares none has nothing to keep.
  statement_cache: Int
  // PEM: the authorities TLS trusts instead of the public ones (`.trust`);
  // "" for the public ones.
  trust: String
}
```

What `db.pool(url)`'s options say, for the driver to keep to.

### Driver

```ayu fragment
pub struct Driver {
  // Opens connections to the database at the URL, connecting once, so that
  // a wrong URL or password fails here.
  open: fn(Secret[String], Settings) -> Result[Connections, Error] with Db
}
```

A driver: how connections to a database are opened.

### Connections

```ayu fragment
pub struct Connections {
  // The rows of a statement, as JSON.
  query: fn(Sql) -> Result[String, Error] with Db
  // Runs a statement: how many rows it changed.
  exec: fn(Sql) -> Result[Int, Error] with Db
  // Begins a transaction, on a connection of its own.
  begin: fn() -> Result[Transaction, Error] with Db
  // Closes them: a statement afterwards is `Closed`.
  close: fn() -> Result[(), Error] with Db
}
```

A driver's connections to one database: what a `Pool` is made of.

### Transaction

```ayu fragment
pub struct Transaction {
  query: fn(Sql) -> Result[String, Error] with Db
  exec: fn(Sql) -> Result[Int, Error] with Db
  // `Ok` only if what it did is kept: where the database rolls back instead,
  // because a statement failed, that statement's error.
  commit: fn() -> Result[(), Error] with Db
  rollback: fn() -> Result[(), Error] with Db
}
```

A driver's transaction: what a `Tx` is made of.

### Pool

```ayu fragment
pub opaque struct Pool[D]
```

Connections to the database `D` marks (`db.Main` when a program has one). A
statement takes one and gives it back.

### Tx

```ayu fragment
pub opaque struct Tx[D]
```

A transaction of the database `D`: statements that take effect together or not at all.

### Expr

```ayu fragment
pub opaque struct Expr[V]
```

An expression of a statement whose value is a `V`: a column of a table, or
what is made of some. It is SQL, and holds no value of its own.

### Alias

```ayu fragment
pub opaque struct Alias
```

A table, or a query used as one, and what a statement calls it. (For `derives
Table` and `derives Row`, which make the columns of one.)

### Database

```ayu fragment
pub trait Database {
  /// The database's name, for `ayu check --db billing=<url>`.
  fn name(_of: Option[Self]) -> String
}
```

A database a program connects to, marked by a type: `@database("billing")`
before `struct Billing derives Database {}`. The derive writes this, and
`Billing.pool(url)` and `Billing.pool_with(driver, url)`, which are
`db.pool` and `db.pool_with` for that database.

### Main

```ayu fragment
pub struct Main {}
```

The database that is not marked: the one database of most programs, which
`db.pool(url)` connects to and a `@table` without an `in` is of.

### Table

```ayu fragment
pub opaque struct Table[D, C]
```

A table of the database `D`, whose columns in a statement are the struct
`C`. `derives Table` makes it: `Order.table()`.

### Source

```ayu fragment
pub trait Source[D] {
  /// The table and what the statement calls it: `"orders" as "o"`.
  fn source(self) -> Sql
}
```

The columns of a table of the database `D` in a statement, as `Order.as("o")`
gives them: they say which table they are of. `derives Table` writes it for
the struct of the columns.

### AsTable

```ayu fragment
pub trait AsTable[D, C] {
  /// The columns, of the query that `of` is.
  fn as_table(_of: Option[Self], of: Alias) -> C
}
```

A type that a row is read as, whose rows can be a table of another statement: `C` is
its columns there. `derives Row` writes it, with the struct of the columns:
`SpentColumns` for `Spent`, of the database its query is of.

### Selected

```ayu fragment
pub opaque struct Selected[T]
```

What a `select` takes for a row that is read as a `T`. `derives Row` writes a
function of the struct that gives it, `columns`: `Line.columns(o, c)` for one
picked from tables, each given as `Order.as("o")`, and
`PerPlan.columns(plan: c.plan, orders: ...)` for one with a field that is not
a column, each field an expression of its type.

### Choice

```ayu fragment
pub trait Choice[T] {
  /// Its columns. Those of a tuple are called by their places, so two may be
  /// columns of one name.
  fn selected(self) -> Selected[T]
}
```

What can be given to a `select`, and what a row of it is read as: a
`Selected[T]` is a `T`, an expression is its value, and a tuple of two to six
expressions is the tuple of theirs, in that order: `(o.id, o.total)` is an
`(Int, Int)`.

### Compare

```ayu fragment
pub trait Compare[V] {
  /// `=`; with `None`, `is null`.
  fn eq(self, value: V) -> Expr[Bool]
  /// `<>`; with `None`, `is not null`. As in SQL, a null is not `<>` a value.
  fn ne(self, value: V) -> Expr[Bool]
  /// `<`
  fn lt(self, value: V) -> Expr[Bool]
  /// `<=`
  fn le(self, value: V) -> Expr[Bool]
  /// `>`
  fn gt(self, value: V) -> Expr[Bool]
  /// `>=`
  fn ge(self, value: V) -> Expr[Bool]
  /// The column set to a value, for an `insert` or an `update`.
  fn to(self, value: V) -> Assignment
}
```

What a column, or any `Expr[V]`, is compared with: a value of its type.

### In

```ayu fragment
pub trait In[L] {
  /// `in`
  fn in(self, of: L) -> Expr[Bool]
}
```

`in`: one of the values of a list, `c.id.in([1, 2])`. None is in an empty list.
A library that writes queries has it for those of one column.

### Column

```ayu fragment
pub trait Column[V] {
  /// `=` another expression of the same type: the `on` of a join.
  fn same(self, other: Expr[V]) -> Expr[Bool]
  /// `is null`
  fn is_null(self) -> Expr[Bool]
  /// `is not null`
  fn is_not_null(self) -> Expr[Bool]
  /// The same SQL, read as an `Option`: for a column of a table that is joined by
  /// a left join, which is null where no row matches.
  fn optional(self) -> Expr[Option[V]]
  /// The column set to another expression, for an `insert` or an `update`:
  /// `c.plan.to_expr(new.plan)`.
  fn to_expr(self, value: Expr[V]) -> Assignment
  /// The smallest first, for `order_by`.
  fn asc(self) -> Order
  /// The largest first, for `order_by`.
  fn desc(self) -> Order
}
```

What every `Expr[V]` has, whatever `V` is.

### Order

```ayu fragment
pub opaque struct Order
```

Which rows come first.

### Logic

```ayu fragment
pub trait Logic {
  /// Both hold.
  fn and(self, other: Expr[Bool]) -> Expr[Bool]
  /// One of them holds.
  fn or(self, other: Expr[Bool]) -> Expr[Bool]
}
```

Conditions put together.

### OfText

```ayu fragment
pub trait OfText[V] {
  /// `like`: a `%` in the pattern is any text and a `_` any character. What a
  /// person typed goes through `db.like_exact`, so that it stands for itself:
  /// `c.email.like("%" + db.like_exact(typed) + "%")`.
  fn like(self, pattern: String) -> Expr[Bool]
  /// It begins with `text`, each character standing for itself.
  fn starts_with(self, text: String) -> Expr[Bool]
  /// In small letters, to compare without regard to case. It is of the column's type:
  /// that of a `PII` is one too.
  fn lower(self) -> Expr[V]
}
```

Text, which is also searched in.

### Textual

```ayu fragment
pub trait Textual {}
```

A type whose values are text in the database.

### Assignment

```ayu fragment
pub opaque struct Assignment
```

A column and what it is set to: `c.plan.to("pro")`.

### On

```ayu fragment
pub enum On[D] {
  Pool(Pool[D])
  Tx(Tx[D])
}
```

Where a statement runs: a pool, or a transaction.

### Connection

```ayu fragment
pub trait Connection[D] {
  /// Which of the two it is.
  fn on(self) -> On[D]
}
```

What a statement is run on: a `Pool[D]`, or a `Tx[D]` in a transaction.

### Cells

```ayu fragment
pub opaque struct Cells
```

One row as the database gives it, its columns by name.

### Row

```ayu fragment
pub trait Row {
  /// The row as a value.
  fn read_row(row: Cells) -> Result[Self, Error]
}
```

What a row can be read as: `pool.rows`, `one` and `maybe` give it.
`derives Row` writes it for a struct, whose fields are read from the columns
of the same names, or of those that `@column("...")` gives. A value (an `Int`,
a `String`, an `Option` of one) is read from a row of one column, and a tuple
of two to six values from a row of as many, in their order.

## Traits implemented

- `impl Template[Part] for Sql`
- `impl Hole[Part] for Int`
- `impl Hole[Part] for Float`
- `impl Hole[Part] for Bool`
- `impl Hole[Part] for String`
- `impl Hole[Part] for Bytes`
- `impl Hole[Part] for Decimal`
- `impl Hole[Part] for BigInt`
- `impl Hole[Part] for uuid.Uuid`
- `impl Hole[Part] for Time`
- `impl Hole[Part] for Date`
- `impl Hole[Part] for DateTime`
- `impl[T: Hole[Part]] Hole[Part] for Option[T]`
- `impl[T: Hole[Part]] Hole[Part] for PII[T]`
- `impl[T: Hole[Part]] Hole[Part] for Array[T]`
- `impl[T: Hole[Part]] Hole[Part] for List[T]`
- `impl Hole[Part] for Sql`
- `impl Hole[Part] for Ident`
- `impl Show for Error`
- `impl Database for Main`
- `impl[T] Choice[T] for Selected[T]`
- `impl[V] Choice[V] for Expr[V]`
- `impl[A, B] Choice[(A, B)] for (Expr[A], Expr[B])`
- `impl[A, B, C] Choice[(A, B, C)] for (Expr[A], Expr[B], Expr[C])`
- `impl[A, B, C, D] Choice[(A, B, C, D)] for (Expr[A], Expr[B], Expr[C], Expr[D])`
- `impl[A, B, C, D, E] Choice[(A, B, C, D, E)] for (Expr[A], Expr[B], Expr[C], Expr[D], Expr[E])`
- `impl[A, B, C, D, E, F] Choice[(A, B, C, D, E, F)] for (Expr[A], Expr[B], Expr[C], Expr[D], Expr[E], Expr[F])`
- `impl[V: Hole[Part]] Compare[V] for Expr[V]`
- `impl[V: Hole[Part]] In[Array[V]] for Expr[V]`
- `impl[V] Column[V] for Expr[V]`
- `impl Logic for Expr[Bool]`
- `impl Textual for String {}`
- `impl Textual for PII[String] {}`
- `impl[T: Textual] Textual for Option[T] {}`
- `impl[V: Textual] OfText[V] for Expr[V]`
- `impl[D] Connection[D] for Pool[D]`
- `impl[D] Connection[D] for Tx[D]`
- `impl Row for Int`
- `impl Row for Float`
- `impl Row for Float32`
- `impl Row for Bool`
- `impl Row for String`
- `impl Row for Bytes`
- `impl Row for BigInt`
- `impl Row for Decimal`
- `impl Row for Duration`
- `impl Row for Time`
- `impl Row for Date`
- `impl Row for DateTime`
- `impl Row for Zone`
- `impl Row for Zoned`
- `impl Row for uuid.Uuid`
- `impl Row for json.Value`
- `impl[T: json.FromJson] Row for Option[T]`
- `impl[T: json.FromJson] Row for PII[T]`
- `impl[T: json.FromJson] Row for Secret[T]`
- `impl[T: json.FromJson] Row for Array[T]`
- `impl[T: json.FromJson] Row for List[T]`
- `impl[T: json.FromJson] Row for Map[String, T]`
- `impl[A: json.FromJson, B: json.FromJson] Row for (A, B)`
- `impl[A: json.FromJson, B: json.FromJson, C: json.FromJson] Row for (A, B, C)`
- `impl[A: json.FromJson, B: json.FromJson, C: json.FromJson, D: json.FromJson] Row for (A, B, C, D)`
- `impl[A: json.FromJson, B: json.FromJson, C: json.FromJson, D: json.FromJson, E: json.FromJson] Row for (A, B, C, D, E)`
- `impl[A: json.FromJson, B: json.FromJson, C: json.FromJson, D: json.FromJson, E: json.FromJson, F: json.FromJson] Row for (A, B, C, D, E, F)`

## Functions

### Sql.text

```ayu fragment
fn db.Sql.text(self: db.Sql) -> String
```

The statement's text as the database is sent it, with `$1`, `$2` where
its parameters are. It holds no value, so it may be printed and kept.

### ident

```ayu fragment
fn db.ident(name: String) -> db.Ident
```

`name` as the name of a table or a column, as `Ident` says.

### join

```ayu fragment
fn db.join(parts: Array[db.Sql], *, between: db.Sql) -> db.Sql
```

The parts with `between` between them, as one: many rows for an `insert`,

```ayu fragment
let rows = customers.map(fn(c: New) -> db.Sql { t"(${c.email}, ${c.plan})" })
pool.run(t"insert into customers (email, plan) values ${db.join(rows, between: t", ")}")
```

or the conditions of a `where` that are there or not (`t" and "`). Each
part keeps its own parameters. No part is no SQL: the caller says what a
statement is then.

### all_of

```ayu fragment
fn db.all_of(conditions: Array[db.Sql]) -> db.Sql
```

The conditions that are there, all of which must hold: `(a) and (b)`. A
condition that is no SQL (`t""`) is not there, which is how a filter is
left out, and with none there it is `true`:

```ayu fragment
let of_plan: db.Sql = match plan {
  Some(p) => t"plan = ${p}"
  None => t""
}
t"select id from customers where ${db.all_of([of_plan, t"active"])}"
```

`ayu check --db` checks each condition where the list is written out, and
refuses an `update` or a `delete` whose `where` is only this with every
condition one that may be left out: that is every row.

### any_of

```ayu fragment
fn db.any_of(conditions: Array[db.Sql]) -> db.Sql
```

The conditions that are there, one of which must hold: `(a) or (b)`. With
none there it is `false`.

### values

```ayu fragment
fn db.values[R](rows: Array[R], row: fn(R) -> db.Sql) -> Option[db.Sql]
```

The rows of an `insert`, each made by `row`: `(a, b), (c, d)`. With no
rows there is no SQL to write, so it is `None`, and what happens then is
what the program says:

```ayu fragment
match db.values(customers, fn(c: New) -> db.Sql { t"(${c.email}, ${c.plan})" }) {
  Some(rows) => pool.run(t"insert into customers (email, plan) values ${rows}")
  None => Ok(0)
}
```

`ayu check --db` checks the statement with one row: more rows are more of
the same.

### set

```ayu fragment
fn db.set(assignments: Array[db.Sql]) -> Option[db.Sql]
```

What an `update` sets, of the assignments that are there: `a = $1, b = $2`.
One that is no SQL (`t""`) is not there, which is how a field that was not
given is left as it is. With none there it is `None`, as for `values`.

```ayu fragment
let name: db.Sql = match change.name {
  Some(n) => t"name = ${n}"
  None => t""
}
match db.set([name, plan]) {
  Some(changes) => pool.run(t"update customers set ${changes} where id = ${id}")
  None => Ok(0)
}
```

### like_exact

```ayu fragment
fn db.like_exact(text: String) -> String
```

`text` as a `like` pattern that matches only itself: its `%`, `_` and
`\` are written so that they stand for themselves. A search for what a
user typed is `where name like ${db.like_exact(typed) + "%"}`; without
it, a `%` typed in is a pattern, which finds rows it should not and can
make the database read every row.

### unsafe_sql

```ayu fragment
fn db.unsafe_sql(text: String) -> db.Sql
```

SQL from text, as it is: nothing in it is a parameter. It is the one way
around the template, for SQL that is made elsewhere (a migration's file);
text that a request gave must not come here.

### statement_as

```ayu fragment
fn db.statement_as(q: db.Sql, placeholder: fn(Int) -> String, name: fn(String) -> String) -> db.Statement
```

`q` as a driver sends it. `placeholder` writes what stands for the
parameter of a number, from 1 (`$1` for Postgres, `?` for MySQL), and
`name` writes a name (`db.ident`) as the database quotes one. A value is
never in the text: it is in `params`.

### pool

```ayu fragment
fn db.pool(url: Secret[String]) -> db.Options[db.Main]
```

A pool to open, for the database at `url` (`postgres://user:password@host:5432/name`).
The URL holds a password, so it is a `Secret`: `std/config` reads one as a
field of that type.

### pool_with

```ayu fragment
fn db.pool_with(driver: db.Driver, url: Secret[String]) -> db.Options[db.Main]
```

A pool to open with a driver that is not the host's: a package's own, for
another database (`db.pool_with(mysql.driver(), url)`). What `url` is, is
the driver's to read.

### pool_of

```ayu fragment
fn db.pool_of[D](url: Secret[String]) -> db.Options[D]
```

`db.pool`, for the database that the type `D` marks. (For `derives
Database`, whose `Billing.pool(url)` it is.)

### pool_of_with

```ayu fragment
fn db.pool_of_with[D](driver: db.Driver, url: Secret[String]) -> db.Options[D]
```

`db.pool_with`, for the database that the type `D` marks. (For `derives
Database`.)

### open

```ayu fragment
fn db.open(url: Secret[String]) -> Result[db.Pool[db.Main], db.Error] with Db
```

Needs `Db`.

A pool for the database at `url`, as `db.pool(url).open()`.

### ping

```ayu fragment
fn db.ping(url: Secret[String]) -> Result[(), db.Error] with Db
```

Needs `Db`.

Whether the database at `url` answers, for a readiness check
(`@health(ready)`), which has no pool of the program's to ask: it connects,
runs `select 1` and closes. Connecting and the statement have 500 ms each,
as `db.pool(url).connect_timeout(Duration.ms(500)).statement_timeout(Duration.ms(500)).ping()`.

### Options.max_connections

```ayu fragment
fn db.Options.max_connections[D](self: db.Options[D], n: Int) -> db.Options[D] requires n > 0
```

Requires `n > 0`.

How many connections the pool may hold at once: 10.

### Options.connect_timeout

```ayu fragment
fn db.Options.connect_timeout[D](self: db.Options[D], d: Duration) -> db.Options[D] requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long connecting may take: 5 seconds. At least a millisecond.

### Options.statement_timeout

```ayu fragment
fn db.Options.statement_timeout[D](self: db.Options[D], d: Duration) -> db.Options[D] requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a statement may take: 30 seconds. There is no statement
without a limit. At least a millisecond.

### Options.max_rows

```ayu fragment
fn db.Options.max_rows[D](self: db.Options[D], n: Int) -> db.Options[D] requires n > 0
```

Requires `n > 0`.

How many rows a statement may give: 10000. More is an error, not a
program out of memory.

### Options.statement_cache

```ayu fragment
fn db.Options.statement_cache[D](self: db.Options[D], n: Int) -> db.Options[D] requires n >= 0
```

Requires `n >= 0`.

How many prepared statements each connection keeps, to run one again without
preparing it again: 100. With 0 each is prepared every time.

### Options.trust

```ayu fragment
fn db.Options.trust[D](self: db.Options[D], pem: String) -> db.Options[D]
```

For a connection inside TLS (SPEC §6.1, `sslmode`): trusts the
certificate authorities in `pem` (PEM certificates) instead of the
public ones the runner carries, for a database whose certificate a
private authority issued (a cloud's own, or a test's). Given again, it
trusts those too.

### Options.ping

```ayu fragment
fn db.Options.ping[D](self: db.Options[D]) -> Result[(), db.Error] with Db
```

Needs `Db`.

Whether the database answers: one connection, opened, asked `select 1`
and closed, within the options' timeouts.

### Options.open

```ayu fragment
fn db.Options.open[D](self: db.Options[D]) -> Result[db.Pool[D], db.Error] with Db
```

Needs `Db`.

Opens the pool. It connects once, so a wrong URL or password fails here.

### Pool.one

```ayu fragment
fn db.Pool.one[D, T: db.Row](self: db.Pool[D], q: db.Sql) -> Result[T, db.Error] with Db
```

Needs `Db`.

The one row of `q`. No row and more than one are errors.

### Pool.maybe

```ayu fragment
fn db.Pool.maybe[D, T: db.Row](self: db.Pool[D], q: db.Sql) -> Result[Option[T], db.Error] with Db
```

Needs `Db`.

The row of `q`, or `None` if there is none. More than one is an error.

### Pool.rows

```ayu fragment
fn db.Pool.rows[D, T: db.Row](self: db.Pool[D], q: db.Sql) -> Result[Array[T], db.Error] with Db
```

Needs `Db`.

The rows of `q`.

### Pool.run

```ayu fragment
fn db.Pool.run[D](self: db.Pool[D], q: db.Sql) -> Result[Int, db.Error] with Db
```

Needs `Db`.

Runs `q`, and says how many rows it changed.

### Pool.transaction

```ayu fragment
fn db.Pool.transaction[D, T](self: db.Pool[D], body: fn(db.Tx[D]) -> Result[T, db.Error] with e) -> Result[T, db.Error] with Db, e
```

Needs `Db` and `e`.

Runs `body` in a transaction: what it does takes effect if it gives
`Ok`, and none of it if it gives `Err`. A statement that the database
refuses fails the whole transaction: if `body` goes on and gives `Ok`,
none of it takes effect, and that statement's error is given.

### Pool.close

```ayu fragment
fn db.Pool.close[D](self: db.Pool[D]) -> Result[(), db.Error] with Db
```

Needs `Db`.

Closes the pool's connections. A statement on it afterwards is `Closed`.

### Tx.one

```ayu fragment
fn db.Tx.one[D, T: db.Row](self: db.Tx[D], q: db.Sql) -> Result[T, db.Error] with Db
```

Needs `Db`.

As a pool's, in the transaction.

### Tx.maybe

```ayu fragment
fn db.Tx.maybe[D, T: db.Row](self: db.Tx[D], q: db.Sql) -> Result[Option[T], db.Error] with Db
```

Needs `Db`.

As a pool's, in the transaction.

### Tx.rows

```ayu fragment
fn db.Tx.rows[D, T: db.Row](self: db.Tx[D], q: db.Sql) -> Result[Array[T], db.Error] with Db
```

Needs `Db`.

As a pool's, in the transaction.

### Tx.run

```ayu fragment
fn db.Tx.run[D](self: db.Tx[D], q: db.Sql) -> Result[Int, db.Error] with Db
```

Needs `Db`.

As a pool's, in the transaction.

### expr

```ayu fragment
fn db.expr[V](sql: db.Sql) -> db.Expr[V]
```

`sql` as an expression whose value is a `V`, which nothing checks: for a
library that writes statements.

### aggregate

```ayu fragment
fn db.aggregate[V](name: db.Sql, args: db.Sql) -> db.Expr[V]
```

A call of the aggregate `name`, `string_agg(...)`, whose value is a `V`: as
`expr(t"${name}(${args})")`, and `ordered` can say the order of its rows. (For a library
that writes statements.)

### ordered

```ayu fragment
fn db.ordered[V](of: db.Expr[V], by: db.Order) -> db.Expr[V]
```

The aggregate `of` with its rows in an order, `string_agg("o"."note", $1 order by
"o"."id")`, after what was said before. What is not made by `aggregate`, or has
something after it, has the order after it too, which the database refuses. (For a
library that writes statements.)

### distinct_in

```ayu fragment
fn db.distinct_in[V](of: db.Expr[V]) -> db.Expr[V]
```

The aggregate `of` of values that are different, `sum(distinct "o"."total")`. What is not
made by `aggregate`, or has something after it, has the word before it, which the
database refuses. (For a library that writes statements.)

### Expr.sql

```ayu fragment
fn db.Expr.sql[V](self: db.Expr[V]) -> db.Sql
```

The expression's SQL.

### Expr.named

```ayu fragment
fn db.Expr.named[V](self: db.Expr[V], name: String) -> db.Sql
```

The expression as a column of the result called `name`: `... as "name"`.

### Expr.column_name

```ayu fragment
fn db.Expr.column_name[V](self: db.Expr[V]) -> Option[db.Ident]
```

The column's name without its table's, as an `insert` and the `set` of an
`update` write it: `"plan"` for `"t0"."plan"`. `None` for an expression
that is not a column of a table.

### Table.name

```ayu fragment
fn db.Table.name[D, C](self: db.Table[D, C]) -> db.Sql
```

The table's name as SQL: `"sales"."orders"`.

### Table.columns

```ayu fragment
fn db.Table.columns[D, C](self: db.Table[D, C], alias: String) -> C
```

The table's columns, where a statement calls the table `alias`.

### table_of

```ayu fragment
fn db.table_of[D: db.Database, C](path: Array[String], columns: fn(db.Alias) -> C) -> db.Table[D, C]
```

The table whose name is `path`, each part in quotes and a `.` between.
(For `derives Table`.)

### column

```ayu fragment
fn db.column[V](of: db.Alias, name: String) -> db.Expr[V]
```

The column `name` of the table `of`. (For `derives Table`.)

### called_in

```ayu fragment
fn db.called_in(source: db.Sql) -> db.Sql
```

What a statement calls the table that `source` gives: `"o"` of `"orders" as "o"`, and
`"spent"` of a query as a table. (For a library that writes statements, as `for update
of "o"` does.)

### source_of

```ayu fragment
fn db.source_of[V](column: db.Expr[V]) -> db.Sql
```

The table that `column` is of, with what the statement calls it. (For `derives
Table`.)

### queried

```ayu fragment
fn db.queried(q: db.Sql, alias: String) -> db.Alias
```

A query as a table that a statement calls `alias`: `(select ...) as "spent"`. (For a
library that writes statements: `T.as_table(None, db.queried(q, alias))` is its
columns, for rows that are `T`s.)

### changing

```ayu fragment
fn db.changing(q: db.Sql, alias: String) -> db.Alias
```

An `insert`, an `update` or a `delete` with `returning`, as a table that a statement
calls `alias`: `"gone"` of `with "gone" as (delete ... returning ...)`. Postgres takes
it only in the `with` of the statement, not of a query inside, so it is written
there, wherever the statement has it, and runs once. (For a library that writes
statements: `T.as_table(None, db.changing(q, alias))` is its columns, for rows that
are `T`s.)

### source_as

```ayu fragment
fn db.source_as(source: db.Sql, alias: String) -> db.Alias
```

What `source` gives, as a table that a statement calls `alias`: a call of a function
whose rows have columns, `json_table(...) as "item"`. (For a library that writes
statements: `T.as_table(None, db.source_as(source, alias))` is its columns, for rows that
are `T`s.)

### named

```ayu fragment
fn db.named(alias: String) -> db.Alias
```

A table of the name `alias` alone, which a statement has not said yet: the
query of `with recursive "tree" as (...)`, which names itself.
`T.as_table(None, db.named("tree"))` is its columns, for rows that are `T`s; `derives
Row` writes that as `Branch.as("tree")`.

### recursive

```ayu fragment
fn db.recursive(table: db.Sql, q: db.Sql, after: db.Sql) -> db.Sql
```

The query `q` as the table `table`, which `q` may have as a table itself:
`"tree" as (select ...)` of a `with recursive`, with `after` after it (`cycle ...`,
or nothing). `table` is what `source()` gives for the columns `db.named` made. (For a
library that writes statements: `with_queries` writes it, and `recursive` before
them all.)

### materialized

```ayu fragment
fn db.materialized(table: db.Sql, kept: Bool) -> db.Sql
```

A table for `with_queries` whose query is written after `materialized` (its rows are
kept, and read as often as the statement has it) or after `not materialized` (it is made
one with the statement). Without it the database chooses. (For a library that writes
statements.)

### next_to

```ayu fragment
fn db.next_to[V, W](beside: db.Expr[V], name: String) -> db.Expr[W]
```

The column `name` of the table that `beside` is of, which the struct of its columns
does not have: what Postgres's `cycle ... set "is_cycle"` adds to a query. An
expression that is no table's column gives `name` alone.

### with_queries

```ayu fragment
fn db.with_queries(tables: Array[db.Sql], q: db.Sql) -> db.Sql
```

`q` after the queries of `tables`, each written once: `with "spent" as (select ...)
select ...`. Where `q` has one of them as a table, also in a query inside it, there is
its name; and so in those after it in `tables`. Each is what `source()` gives for the
columns of a query; one that is a table's is left out, as it has no query to write.
One that `db.recursive` made is written as it is, and makes it `with recursive`.
One that `db.changing` made is not written here: the statement's outermost `with`
has it, as `statement_as` writes it.
(For a library that writes statements.)

### Selected.columns

```ayu fragment
fn db.Selected.columns[T](self: db.Selected[T]) -> Array[db.Sql]
```

Each column, with its name: `"o"."id" as "id"`.

### selected

```ayu fragment
fn db.selected[T](columns: Array[db.Sql]) -> db.Selected[T]
```

What a `select` takes for a `T`, which nothing checks. (For `derives Row`.)

### name_first

```ayu fragment
fn db.name_first(column: db.Sql) -> db.Sql
```

A column of a `Selected` with its name before it, `"sku" text`, as where a statement
says what the columns of a table are: `column` is one of `columns()`, `text as "sku"`.
(For a library that writes statements.)

### bare

```ayu fragment
fn db.bare[V](e: db.Expr[V]) -> db.Sql
```

A column's name without its table's, as an `insert` and `on conflict` write it.
What is not a column is written as it is, which the database refuses. (For a
library that writes statements.)

### Order.sql

```ayu fragment
fn db.Order.sql(self: db.Order) -> db.Sql
```

Its SQL: `"o"."total" desc`.

### not

```ayu fragment
fn db.not(condition: db.Expr[Bool]) -> db.Expr[Bool]
```

`not`: the condition does not hold.

### Assignment.column

```ayu fragment
fn db.Assignment.column(self: db.Assignment) -> db.Sql
```

The column's name, without its table's.

### Assignment.value

```ayu fragment
fn db.Assignment.value(self: db.Assignment) -> db.Sql
```

What it is set to.

### On.rows

```ayu fragment
fn db.On.rows[D, T: db.Row](self: db.On[D], q: db.Sql) -> Result[Array[T], db.Error] with Db
```

Needs `Db`.

As the pool's, or the transaction's.

### On.one

```ayu fragment
fn db.On.one[D, T: db.Row](self: db.On[D], q: db.Sql) -> Result[T, db.Error] with Db
```

Needs `Db`.

As the pool's, or the transaction's.

### On.maybe

```ayu fragment
fn db.On.maybe[D, T: db.Row](self: db.On[D], q: db.Sql) -> Result[Option[T], db.Error] with Db
```

Needs `Db`.

As the pool's, or the transaction's.

### On.run

```ayu fragment
fn db.On.run[D](self: db.On[D], q: db.Sql) -> Result[Int, db.Error] with Db
```

Needs `Db`.

As the pool's, or the transaction's.

### Cells.get

```ayu fragment
fn db.Cells.get[T: json.FromJson](self: db.Cells, name: String) -> Result[T, db.Error]
```

The column `name` as a `T`; an error, which does not say what was found,
if the row does not have it or it is not one.

### Cells.value

```ayu fragment
fn db.Cells.value[T: json.FromJson](self: db.Cells) -> Result[T, db.Error]
```

The row's one column as a `T`, whatever it is called; an error if the
row has another number of them. It is how a type of one's own that is a
value, such as an enum, is read:
`impl db.Row for Plan { fn read_row(row: db.Cells) -> Result[Plan, db.Error] = row.value() }`.

### read_rows

```ayu fragment
fn db.read_rows[T: db.Row](text: String) -> Result[Array[T], db.Error]
```

The driver's rows, a JSON array of objects by column name, as `T`s. It is
pure: a test gives it rows as text.
