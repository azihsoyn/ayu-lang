<!-- Made by `ayu docs` from src/std/db; edit the `///` comments there. -->

# std/db

std/db: a SQL database (SPEC §13.6).

```ayu fragment
import "std/db"

struct Customer derives FromJson { id: Int, email: PII[String], plan: String }

let pool = db.open(settings.database_url)?
let found: Option[Customer] = pool.maybe(t"select id, email, plan from customers where id = ${id}")?
let page: Array[Customer] = pool.rows(t"select id, email, plan from customers order by id limit ${n}")?
let total: Int = pool.one(t"select count(*) from customers")?
let changed = pool.run(t"update customers set plan = ${plan} where id = ${id}")?
```

SQL is written as a template, `t"..."`, and only so: what is in a `${...}`
is sent beside the statement as a parameter, never in its text, so a value
cannot be read as SQL. Text is not SQL: `pool.rows("select ...")` does not
compile.

A row is read as a type by the names of its columns, as JSON is by its
fields (`derives FromJson`), and a row of one column as that column's
value (`Int`, `String`).

It is one way to call any SQL database, as Go's `database/sql` is: the
SQL is the database's own. The driver is in the host; Postgres is the
first.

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
  // The database could not be reached.
  Connect(String)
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
pub opaque struct Options
```

How a pool is opened: `db.pool(url).max_connections(4).open()`.

### Settings

```ayu fragment
pub struct Settings {
  max_connections: Int
  connect_timeout: Duration
  statement_timeout: Duration
  max_rows: Int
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
  commit: fn() -> Result[(), Error] with Db
  rollback: fn() -> Result[(), Error] with Db
}
```

A driver's transaction: what a `Tx` is made of.

### Pool

```ayu fragment
pub opaque struct Pool
```

Connections to a database. A statement takes one and gives it back.

### Tx

```ayu fragment
pub opaque struct Tx
```

A transaction: statements that take effect together or not at all.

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
- `impl[T: Hole[Part]] Hole[Part] for Option[T]`
- `impl[T: Hole[Part]] Hole[Part] for PII[T]`
- `impl[T: Hole[Part]] Hole[Part] for Array[T]`
- `impl[T: Hole[Part]] Hole[Part] for List[T]`
- `impl Hole[Part] for Sql`
- `impl Hole[Part] for Ident`
- `impl Show for Error`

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
fn db.pool(url: Secret[String]) -> db.Options
```

A pool to open, for the database at `url` (`postgres://user:password@host:5432/name`).
The URL holds a password, so it is a `Secret`: `std/config` reads one as a
field of that type.

### pool_with

```ayu fragment
fn db.pool_with(driver: db.Driver, url: Secret[String]) -> db.Options
```

A pool to open with a driver that is not the host's: a package's own, for
another database (`db.pool_with(mysql.driver(), url)`). What `url` is, is
the driver's to read.

### open

```ayu fragment
fn db.open(url: Secret[String]) -> Result[db.Pool, db.Error] with Db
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
fn db.Options.max_connections(self: db.Options, n: Int) -> db.Options requires n > 0
```

Requires `n > 0`.

How many connections the pool may hold at once: 10.

### Options.connect_timeout

```ayu fragment
fn db.Options.connect_timeout(self: db.Options, d: Duration) -> db.Options requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long connecting may take: 5 seconds. At least a millisecond.

### Options.statement_timeout

```ayu fragment
fn db.Options.statement_timeout(self: db.Options, d: Duration) -> db.Options requires d.as_ms() > 0
```

Requires `d.as_ms() > 0`.

How long a statement may take: 30 seconds. There is no statement
without a limit. At least a millisecond.

### Options.max_rows

```ayu fragment
fn db.Options.max_rows(self: db.Options, n: Int) -> db.Options requires n > 0
```

Requires `n > 0`.

How many rows a statement may give: 10000. More is an error, not a
program out of memory.

### Options.trust

```ayu fragment
fn db.Options.trust(self: db.Options, pem: String) -> db.Options
```

For a connection inside TLS (SPEC §6.1, `sslmode`): trusts the
certificate authorities in `pem` (PEM certificates) instead of the
public ones the runner carries, for a database whose certificate a
private authority issued (a cloud's own, or a test's). Given again, it
trusts those too.

### Options.ping

```ayu fragment
fn db.Options.ping(self: db.Options) -> Result[(), db.Error] with Db
```

Needs `Db`.

Whether the database answers: one connection, opened, asked `select 1`
and closed, within the options' timeouts.

### Options.open

```ayu fragment
fn db.Options.open(self: db.Options) -> Result[db.Pool, db.Error] with Db
```

Needs `Db`.

Opens the pool. It connects once, so a wrong URL or password fails here.

### Pool.one

```ayu fragment
fn db.Pool.one[T: json.FromJson](self: db.Pool, q: db.Sql) -> Result[T, db.Error] with Db
```

Needs `Db`.

The one row of `q`. No row and more than one are errors.

### Pool.maybe

```ayu fragment
fn db.Pool.maybe[T: json.FromJson](self: db.Pool, q: db.Sql) -> Result[Option[T], db.Error] with Db
```

Needs `Db`.

The row of `q`, or `None` if there is none. More than one is an error.

### Pool.rows

```ayu fragment
fn db.Pool.rows[T: json.FromJson](self: db.Pool, q: db.Sql) -> Result[Array[T], db.Error] with Db
```

Needs `Db`.

The rows of `q`.

### Pool.run

```ayu fragment
fn db.Pool.run(self: db.Pool, q: db.Sql) -> Result[Int, db.Error] with Db
```

Needs `Db`.

Runs `q`, and says how many rows it changed.

### Pool.transaction

```ayu fragment
fn db.Pool.transaction[T](self: db.Pool, body: fn(db.Tx) -> Result[T, db.Error] with e) -> Result[T, db.Error] with Db, e
```

Needs `Db` and `e`.

Runs `body` in a transaction: what it does takes effect if it gives
`Ok`, and none of it if it gives `Err`.

### Pool.close

```ayu fragment
fn db.Pool.close(self: db.Pool) -> Result[(), db.Error] with Db
```

Needs `Db`.

Closes the pool's connections. A statement on it afterwards is `Closed`.

### Tx.one

```ayu fragment
fn db.Tx.one[T: json.FromJson](self: db.Tx, q: db.Sql) -> Result[T, db.Error] with Db
```

Needs `Db`.

As a pool's, in the transaction.

### Tx.maybe

```ayu fragment
fn db.Tx.maybe[T: json.FromJson](self: db.Tx, q: db.Sql) -> Result[Option[T], db.Error] with Db
```

Needs `Db`.

### Tx.rows

```ayu fragment
fn db.Tx.rows[T: json.FromJson](self: db.Tx, q: db.Sql) -> Result[Array[T], db.Error] with Db
```

Needs `Db`.

### Tx.run

```ayu fragment
fn db.Tx.run(self: db.Tx, q: db.Sql) -> Result[Int, db.Error] with Db
```

Needs `Db`.

### read_rows

```ayu fragment
fn db.read_rows[T: json.FromJson](text: String) -> Result[Array[T], db.Error]
```

The driver's rows, a JSON array of objects by column name, as `T`s. It is
pure: a test gives it rows as text.
