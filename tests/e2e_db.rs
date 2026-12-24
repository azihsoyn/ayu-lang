// Databases, and the structs derived from their rows.
mod common;
use common::*;

/// The `Db` capability against a real Postgres, when `AYU_DB_TEST_URL` names
/// one (`postgres://user@host:port/db`; CI runs a service). Rows come back as
/// JSON keyed by column name, and errors as JSON with a kind and a code.
#[test]
fn db_runs_statements_against_postgres() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
fn take(n: Int) -> Result[String, String] with Db = if n >= 0 {{ Ok(db_take(n)) }} else {{ Err(db_take(-1 - n)) }}
fn handle(n: Int) -> Result[Int, String] with Db = if n >= 0 {{ Ok(n) }} else {{ Err(db_take(-1 - n)) }}
fn either(r: Result[String, String]) -> String = match r {{ Ok(t) => t, Err(e) => e }}

pub fn main() -> Result[(), String] with Db, Stdio {{
  let pool = handle(db_open("{url}", "{{\"pool_size\": 2, \"max_rows\": 3, \"statement_timeout_ms\": 1500}}"))?
  let _ = handle(db_exec(pool, "drop table if exists ayu_e2e", ""))?
  let _ = handle(db_exec(pool, "create table ayu_e2e (id uuid primary key, email text unique, balance numeric(10, 2), tags text[], meta jsonb, n bigint)", ""))?
  print(handle(db_exec(pool, "insert into ayu_e2e values ($1, $2, $3, $4, $5, $6)", "[{{\"text\":\"00000000-0000-0000-0000-000000000001\"}},{{\"text\":\"a@x.example\"}},{{\"int\":\"12\"}},{{\"text\":\"{{a,b}}\"}},{{\"text\":\"{{\\\"k\\\": 1}}\"}},{{\"int\":\"9007199254740993\"}}]"))?)
  print(take(db_query(pool, "select id, email, balance, tags, meta, n, null as none from ayu_e2e where id = $1", "[{{\"text\":\"00000000-0000-0000-0000-000000000001\"}}]"))?)
  print(either(take(db_query(pool, "insert into ayu_e2e (id, email) values (gen_random_uuid(), $1)", "[{{\"text\":\"a@x.example\"}}]"))))
  let tx = handle(db_begin(pool))?
  let _ = handle(db_exec(tx, "update ayu_e2e set email = 'b@x.example'", ""))?
  let _ = handle(db_rollback(tx))?
  print(take(db_query(pool, "select email from ayu_e2e", ""))?)
  print(either(take(db_query(tx, "select 1", ""))))
  print(either(take(db_query(pool, "select generate_series(1, 5)", ""))))
  print(either(take(db_query(pool, "select pg_sleep(5)", ""))))
  let _ = handle(db_exec(pool, "drop table ayu_e2e", ""))?
  let _ = handle(db_close(pool))?
  print(either(take(db_query(pool, "select 1", ""))))
  Ok(())
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[0], "1");
    assert_eq!(
        out[1],
        r#"[{"id":"00000000-0000-0000-0000-000000000001","email":"a@x.example","balance":"12.00","tags":["a","b"],"meta":{"k": 1},"n":9007199254740993,"none":null}]"#
    );
    assert!(
        out[2].starts_with(r#"{"kind":"constraint","code":"23505","#)
            && out[2].contains(r#""constraint":"ayu_e2e_email_key""#),
        "{}",
        out[2]
    );
    assert_eq!(out[3], r#"[{"email":"a@x.example"}]"#);
    let closed = r#"{"kind":"closed","message":"the handle is closed: its pool was closed, or its transaction ended"}"#;
    assert_eq!(out[4], closed);
    assert!(
        out[5].starts_with(r#"{"kind":"too_many_rows""#),
        "{}",
        out[5]
    );
    assert!(
        out[6].starts_with(r#"{"kind":"timeout","code":"57014""#),
        "{}",
        out[6]
    );
    assert_eq!(out[7], closed);
}

/// Cancellation and the `Db` capability, against a real Postgres when
/// `AYU_DB_TEST_URL` names one: a running statement stops when its task is
/// cancelled, and a transaction its task leaves open rolls back. The pool
/// has one connection, so one that was not given back would hang the test.
#[test]
fn db_statements_stop_and_transactions_roll_back_when_cancelled() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
fn take(n: Int) -> String with Db = if n >= 0 {{ db_take(n) }} else {{ db_take(-1 - n) }}
fn handle(n: Int) -> Result[Int, String] with Db = if n >= 0 {{ Ok(n) }} else {{ Err(db_take(-1 - n)) }}
fn waited(start: Instant) -> String with Clock {{
  let ms = start.elapsed().as_ms()
  if ms < 3000 {{ "promptly" }} else {{ "after ${{ms}} ms" }}
}}

fn sleeper(pool: Int) -> String with Db = take(db_query(pool, "select pg_sleep(10)", ""))

// Leaves its transaction open: `?` returns once the task is cancelled.
// It says when its row is in, so that it is cancelled waiting on `gate`
// and not before (on a slow machine, 300 ms may not see it there).
fn inserter(pool: Int, inserted: Chan[Int], gate: Chan[Int]) -> Result[Int, String] with Db, Spawn {{
  let tx = handle(db_begin(pool))?
  let _ = handle(db_exec(tx, "insert into ayu_cancel_raw values (1)", ""))?
  inserted.send(1)?
  let v = gate.recv()?
  let _ = handle(db_commit(tx))?
  Ok(v)
}}

pub fn main() -> Result[(), String] with Db, Spawn, Clock, Stdio {{
  let pool = handle(db_open("{url}", "{{\"pool_size\": 1}}"))?
  let _ = handle(db_exec(pool, "drop table if exists ayu_cancel_raw", ""))?
  let _ = handle(db_exec(pool, "create table ayu_cancel_raw (n int)", ""))?
  let t = spawn sleeper(pool)
  let _ = sleep(Duration.ms(300))
  let start = Instant.now()
  t.cancel()
  print(t.join().unwrap_or("?"))
  print(waited(start))
  let inserted: Chan[Int] = chan(1)
  let gate: Chan[Int] = chan(0)
  let u = spawn inserter(pool, inserted, gate)
  let _ = inserted.recv()
  u.cancel()
  print(match u.join() {{ Ok(Ok(_)) => "committed", Ok(Err(why)) => why, Err(why) => why }})
  print(take(db_query(pool, "select count(*) as n from ayu_cancel_raw", "")))
  let _ = handle(db_exec(pool, "drop table ayu_cancel_raw", ""))?
  let _ = handle(db_close(pool))?
  Ok(())
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            r#"{"kind":"cancelled","message":"cancelled"}"#,
            "promptly",
            "cancelled",
            r#"[{"n":0}]"#,
        ]
    );
}

/// The same through `std/db`: a cancelled statement is the error
/// `Cancelled`, and a transaction whose task fails rolls back.
#[test]
fn std_db_transactions_roll_back_when_their_task_fails() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Cancelled) => "Cancelled, shown as ${{db.Cancelled}}"
  Err(e) => "${{e}}"
}}

fn ratio(a: Int, b: Int) -> Int = a / b

fn slow(pool: db.Pool[db.Main]) -> String with Db = why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
  let _ = tx.run(t"insert into ayu_cancel_std values (1)")?
  tx.run(t"select pg_sleep(60)")
}}))

// Fails half way through its transaction.
fn failing(pool: db.Pool[db.Main], zero: Int) -> String with Db = why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
  let _ = tx.run(t"insert into ayu_cancel_std values (2)")?
  Ok(ratio(1, zero))
}}))

fn go() -> Result[(), db.Error] with Db, Spawn, Clock, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"drop table if exists ayu_cancel_std")?
  let _ = pool.run(t"create table ayu_cancel_std (n int)")?
  let t = spawn slow(pool)
  let _ = sleep(Duration.ms(300))
  t.cancel()
  print(t.join().unwrap_or("?"))
  let u = spawn failing(pool, 0)
  print(match u.try_join() {{ Ok(s) => s, Err(_) => "failed" }})
  let n: Int = pool.one(t"select count(*) from ayu_cancel_std")?
  print("${{n}} rows")
  let _ = pool.run(t"drop table ayu_cancel_std")?
  pool.close()
}}

pub fn main() with Db, Spawn, Clock, Stdio {{
  print(why(go()))
}}
"#
    );
    let start = std::time::Instant::now();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        ["Cancelled, shown as cancelled", "failed", "0 rows", "ok"]
    );
    // The cancelled statement did not run its minute out (with room for a
    // slow machine: the run also compiles and talks to the database).
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
}

/// `std/db` against a real Postgres, when `AYU_DB_TEST_URL` names one: a
/// template's holes are parameters, rows are read as types, and an error is
/// a value that does not say what a row held.
#[test]
fn std_db_runs_templates_against_postgres() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Customer derives Show, Row {{
  id: Int
  email: PII[String]
  plan: String
  tags: List[String]
  note: Option[String]
}}

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).max_rows(3).statement_timeout(Duration.ms(1500)).open()?
  let _ = pool.run(t"drop table if exists ayu_std_db")?
  let _ = pool.run(t"create table ayu_std_db (id bigserial primary key, email text unique not null, plan text not null, tags text[] not null, note text, data bytea)")?
  let email = PII.new("a@x.example")
  let plan = "free'; drop table ayu_std_db; --"
  let tags = ["a", "b \"q\" \\ c", ""].to_list()
  let note: Option[String] = None
  let id: Int = pool.one(t"insert into ayu_std_db (email, plan, tags, note, data) values (${{email}}, ${{plan}}, ${{tags}}, ${{note}}, ${{"hi".to_bytes()}}) returning id")?
  let found: Option[Customer] = pool.maybe(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id}}")?
  print("${{found}}")
  let data: String = pool.one(t"select encode(data, 'escape') from ayu_std_db where id = ${{id}}")?
  print(data)
  let none: Option[Customer] = pool.maybe(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id + 1}}")?
  print("${{none}}")
  let dup: Result[Int, db.Error] = pool.run(t"insert into ayu_std_db (email, plan, tags) values (${{email}}, 'x', '{{}}')")
  print(match dup {{
    Err(db.Unique(constraint)) => "unique ${{constraint}}"
    _ => "not a unique error"
  }})
  let missing: Result[Int, db.Error] = pool.run(t"insert into ayu_std_db (email, tags) values ('b@x.example', '{{}}')")
  print(match missing {{
    Err(db.NotNull(_)) => "not null"
    _ => "not a not-null error"
  }})
  let only: db.Sql = if id > 0 {{ t" and plan = ${{plan}}" }} else {{ t"" }}
  let ids = [id, 99].to_list()
  let page: Array[Customer] = pool.rows(t"select id, email, plan, tags, note from ayu_std_db where id = any(${{ids}})${{only}} order by ${{db.ident("id")}} limit ${{10}}")?
  print("${{page.len()}}")
  let rolled: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"update ayu_std_db set plan = 'pro'")?
    let n: Int = tx.one(t"select count(*) from ayu_std_db where plan = 'pro'")?
    Err(db.Other("", "pro: ${{n}}, and back"))
  }})
  print(why(rolled))
  let kept: Int = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    tx.run(t"update ayu_std_db set note = 'kept'")
  }})?
  let after: Customer = pool.one(t"select id, email, plan, tags, note from ayu_std_db where id = ${{id}}")?
  print("${{kept}} ${{after.plan == plan}} ${{after.note}}")
  let cast: Result[Int, db.Error] = pool.one(t"select ${{"secret-value"}}::int")
  print(why(cast))
  let shape: Result[Array[Customer], db.Error] = pool.rows(t"select id, plan, tags from ayu_std_db")
  print(why(shape))
  let no_row: Result[Int, db.Error] = pool.one(t"select id from ayu_std_db where id = 0")
  print(why(no_row))
  let many: Result[Array[Int], db.Error] = pool.rows(t"select generate_series(1, 5)")
  print(why(many))
  let slow: Result[Int, db.Error] = pool.run(t"select pg_sleep(5)")
  print(why(slow))
  let _ = pool.run(t"drop table ayu_std_db")?
  pool.close()?
  let closed: Result[Int, db.Error] = pool.one(t"select 1")
  print(why(closed))
  Ok(())
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            r#"Some(Customer { id: 1, email: ***, plan: "free'; drop table ayu_std_db; --", tags: ["a", "b \"q\" \\ c", ""], note: None })"#,
            "hi",
            "None",
            "unique ayu_std_db_email_key",
            "not null",
            "1",
            "pro: 1, and back",
            r#"1 true Some("kept")"#,
            "invalid input syntax for type integer (22P02)",
            "a row is not what is read: row[0].email: the field is missing",
            "expected a row, and there is none",
            "the statement gives more rows than it may",
            "the statement took too long",
            "the pool was closed, or the transaction ended",
            "ok",
        ]
    );
}

/// `db.ping` against a real Postgres, when `AYU_DB_TEST_URL` names one: it
/// says whether the database answers, and an error does not say the URL.
#[test]
fn std_db_ping_says_whether_the_database_answers() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why(r: Result[(), db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Connect(_)) => "not reached"
  Err(e) => "${{e}}"
}}

pub fn main() with Db, Stdio {{
  print(why(db.ping(Secret.new("{url}"))))
  print(why(db.pool(Secret.new("{url}")).connect_timeout(Duration.ms(300)).ping()))
  print(why(db.ping(Secret.new("postgres://nobody:hunter2@127.0.0.1:1/none"))))
  print(match db.ping(Secret.new("postgres://nobody:hunter2@127.0.0.1:1/none")) {{
    Err(e) => "${{e}}"
    Ok(_) => "ok"
  }})
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out[..3], ["ok", "ok", "not reached"]);
    assert!(
        out[3].starts_with("the database could not be reached: ")
            && !out[3].contains("hunter2")
            && !out[3].contains("127.0.0.1"),
        "{}",
        out[3]
    );
}

/// What has gone wrong with SQL databases in other languages, against a
/// real Postgres (when `AYU_DB_TEST_URL` names one), and does not here.
#[test]
fn std_db_what_went_wrong_elsewhere() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Tagged derives Row {{
  id: Int
  tags: List[String]
}}

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).statement_timeout(Duration.s(5)).open()?
  let _ = pool.run(t"drop table if exists ayu_db_wrong")?
  let _ = pool.run(t"create table ayu_db_wrong (id bigint primary key, tags text[], small int, name varchar(5), day date)")?
  // A value is never a part of the statement, whatever it holds: quotes,
  // a comment, a second statement, a name in quotes.
  let _ = pool.run(t"insert into ayu_db_wrong (id, name) values (1, 'a')")?
  let nasty = "x'; drop table ayu_db_wrong; --"
  let found: Int = pool.one(t"select count(*) from ayu_db_wrong where name = ${{nasty}} or name = ${{"\" or 1=1 --"}}")?
  let named: Int = pool.one(t"select count(*) as ${{db.ident("n\"; drop table ayu_db_wrong; --")}} from ayu_db_wrong")?
  print("${{found}} ${{named}}")
  // Two statements in one are not sent, even as text that is not a template.
  let two: Result[Int, db.Error] = pool.run(db.unsafe_sql("select 1; drop table ayu_db_wrong"))
  print(why(two))
  // An array's items are items, whatever they hold.
  let items = ["a,b", "{{x}}", "NULL", "", "q\"q", "b\\s", "new\nline", " sp "].to_list()
  let _ = pool.run(t"insert into ayu_db_wrong (id, tags) values (2, ${{items}})")?
  let back: Tagged = pool.one(t"select id, tags from ayu_db_wrong where id = 2")?
  let none: List[Int] = [].to_list()
  let of_none: Int = pool.one(t"select count(*) from ayu_db_wrong where id = any(${{none}})")?
  print("${{back.tags == items}} ${{of_none}}")
  // What the database says of a value that does not fit does not hold the
  // value: an error is logged.
  let range: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, small) values (3, ${{9999999999}})")
  print(why(range))
  let long: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, name) values (3, ${{"secret-long-value"}})")
  print(why(long))
  let day: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, day) values (3, ${{"2026-99-99"}}::date)")
  print(why(day))
  let nul: Result[Int, db.Error] = pool.run(t"insert into ayu_db_wrong (id, name) values (3, ${{"a\u{{0}}b"}})")
  print(why(nul))
  print(match range {{
    Err(db.Other(code, message)) => "${{code}}: ${{message}}"
    _ => "not that"
  }})
  // The largest Int is itself there and back.
  let most: Int = pool.one(t"select ${{9223372036854775807}}::bigint")?
  print("${{most == 9223372036854775807}}")
  // What a user typed is not a pattern.
  let _ = pool.run(t"insert into ayu_db_wrong (id, name) values (4, '50%'), (5, '50x'), (6, 'a_b'), (7, 'axb')")?
  let typed = "50%"
  let as_pattern: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{typed}}")?
  let as_text: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{db.like_exact(typed)}}")?
  let under: Int = pool.one(t"select count(*) from ayu_db_wrong where name like ${{db.like_exact("a_b")}}")?
  print("${{as_pattern}} ${{as_text}} ${{under}}")
  // More parameters than the protocol counts are refused before they are
  // sent, and many are made in time.
  var many: Array[Int] = []
  for i in 0..70000 {{
    many = many.push(i)
  }}
  let over: Result[Int, db.Error] = match db.values(many, fn(i: Int) -> db.Sql {{ t"(${{i}})" }}) {{
    Some(rows) => pool.one(t"select count(*) from (values ${{rows}}) v")
    None => Ok(0)
  }}
  print(why(over))
  var some: Array[Int] = []
  for i in 0..60000 {{
    some = some.push(i)
  }}
  let under_it: Result[Int, db.Error] = match db.values(some, fn(i: Int) -> db.Sql {{ t"(${{i}})" }}) {{
    Some(rows) => pool.one(t"select count(*) from (values ${{rows}}) v")
    None => Ok(0)
  }}
  print("${{under_it.ok()}}")
  // A table that changes under a statement that was run before.
  let before: Array[Tagged] = pool.rows(t"select * from ayu_db_wrong where id = 2")?
  let _ = pool.run(t"alter table ayu_db_wrong add column more text")?
  let after: Array[Tagged] = pool.rows(t"select * from ayu_db_wrong where id = 2")?
  print("${{before.len()}} ${{after.len()}}")
  // A statement that fails in a transaction fails the transaction, and
  // the pool goes on.
  let failed: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_wrong (id) values (1)")
    tx.one(t"select 1")
  }})
  print(why(failed))
  let n: Int = pool.one(t"select count(*) from ayu_db_wrong")?
  print("${{n}}")
  let _ = pool.run(t"drop table ayu_db_wrong")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "0 1",
            "cannot insert multiple commands into a prepared statement (42601)",
            "true 0",
            "value is out of range for type integer (22003)",
            "value too long for type character varying(5) (22001)",
            "date/time field value out of range (22008)",
            "invalid byte sequence for encoding (22021)",
            "22003: value is out of range for type integer",
            "true",
            "2 1 1",
            "the statement has 70000 parameters, and one may have 65535: send the rows in several statements",
            "Some(60000)",
            "1 1",
            "current transaction is aborted, commands ignored until end of transaction block (25P02)",
            "6",
            "ok",
        ]
    );
}

/// A transaction says it was kept only if it was: Postgres answers the commit
/// of one that a statement failed by rolling it back, without an error. On a
/// real Postgres, when `AYU_DB_TEST_URL` names one.
#[test]
fn std_db_a_transaction_that_was_undone_is_an_error() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why[T: Show](r: Result[T, db.Error]) -> String = match r {{
  Ok(v) => "ok ${{v}}"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"drop table if exists ayu_db_undone")?
  let _ = pool.run(t"create table ayu_db_undone (id bigint constraint ayu_db_undone_key primary key)")?
  // The error of a statement is ignored, and the last one gives `Ok`.
  print(why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_undone values (1)")?
    let _ = tx.run(t"insert into ayu_db_undone values (1)")
    Ok(1)
  }})))
  // What failed it is given, not what was refused because it had failed.
  print(why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_undone values (2), (2)")
    let _ = tx.run(t"insert into ayu_db_undone values (3)")
    Ok(2)
  }})))
  // One that went back to a savepoint stands, and is kept.
  print(why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_undone values (4)")?
    let _ = tx.run(t"savepoint here")?
    let _ = tx.run(t"insert into ayu_db_undone values (4)")
    let _ = tx.run(t"rollback to here")?
    let _ = tx.run(t"insert into ayu_db_undone values (5)")?
    Ok(3)
  }})))
  // So is one whose error was not the database's: the rows were too many to read.
  print(why(pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _ = tx.run(t"insert into ayu_db_undone values (6)")?
    let _: Result[Array[Int], db.Error] = tx.rows(t"select * from generate_series(1, 20000)")
    Ok(4)
  }})))
  // The only connection is as good as new.
  let kept: Array[Int] = pool.rows(t"select id from ayu_db_undone order by id")?
  print("${{kept}}")
  let _ = pool.run(t"drop table ayu_db_undone")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "a value is there already (ayu_db_undone_key)",
            "a value is there already (ayu_db_undone_key)",
            "ok 3",
            "ok 4",
            "[4, 5, 6]",
            "ok ()",
        ]
    );
}

/// A row that is still referred to is a `ForeignKey` with the constraint's name,
/// however the constraint refuses it: Postgres 18 has a code of its own for
/// `restrict` (23001). On a real Postgres, when `AYU_DB_TEST_URL` names one.
#[test]
fn std_db_a_restricted_row_is_a_foreign_key_error() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

fn why(r: Result[Int, db.Error]) -> String = match r {{
  Ok(n) => "ok ${{n}}"
  Err(db.ForeignKey(constraint)) => "foreign key ${{constraint}}"
  Err(e) => "other: ${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"drop table if exists ayu_db_kept_by, ayu_db_kept")?
  let _ = pool.run(t"create table ayu_db_kept (id bigint primary key)")?
  let _ = pool.run(t"create table ayu_db_kept_by (a bigint constraint ayu_db_restrict references ayu_db_kept on delete restrict on update restrict, b bigint constraint ayu_db_no_action references ayu_db_kept)")?
  let _ = pool.run(t"insert into ayu_db_kept values (1), (2), (3)")?
  let _ = pool.run(t"insert into ayu_db_kept_by values (1, null), (null, 2)")?
  print(why(pool.run(t"delete from ayu_db_kept where id = 1")))
  print(why(pool.run(t"update ayu_db_kept set id = 9 where id = 1")))
  print(why(pool.run(t"delete from ayu_db_kept where id = 2")))
  print(why(pool.run(t"insert into ayu_db_kept_by values (7, null)")))
  print(why(pool.run(t"delete from ayu_db_kept where id = 3")))
  let _ = pool.run(t"drop table ayu_db_kept_by, ayu_db_kept")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  match go() {{
    Ok(_) => ()
    Err(e) => print("failed: ${{e}}")
  }}
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "foreign key ayu_db_restrict",
            "foreign key ayu_db_restrict",
            "foreign key ayu_db_no_action",
            "foreign key ayu_db_restrict",
            "ok 1",
        ]
    );
}

/// Exact numbers to and from `numeric` columns of a real Postgres (when
/// `AYU_DB_TEST_URL` names one), and what money did elsewhere: an amount
/// that went through a float.
#[test]
fn std_db_exact_numbers_keep_every_digit() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"
import "std/json"

struct Line derives Eq, Show, Json, Row {{
  id: Int
  price: Decimal
  count: BigInt
  rate: Option[Decimal]
}}

fn dec(text: String) -> Decimal = Decimal.parse(text).unwrap_or(Decimal.from(0))

fn why[T: Show](r: Result[T, db.Error]) -> String = match r {{
  Ok(x) => "${{x}}"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(2).open()?
  let _ = pool.run(t"drop table if exists ayu_db_exact")?
  let _ = pool.run(t"create table ayu_db_exact (id bigint primary key, price numeric(20, 4) not null, count numeric not null, rate numeric, f double precision, small numeric(5, 2))")?
  let price = dec("12345678901234.5670")
  let count = BigInt.parse("123456789012345678901234567890").unwrap_or(BigInt.from(0))
  let none: Option[Decimal] = None
  let _ = pool.run(t"insert into ayu_db_exact (id, price, count, rate, f) values (1, ${{price}}, ${{count}}, ${{none}}, 0.1)")?
  let back: Line = pool.one(t"select id, price, count, rate from ayu_db_exact where id = 1")?
  print("${{back}}")
  print(json.write(back))
  print("${{back.price == price}} ${{back.count == count}}")
  // Sums in the database and in the program are the same number.
  let sum: Decimal = pool.one(t"select sum(price) + ${{dec("0.0001")}} from ayu_db_exact")?
  print("${{sum}} ${{sum == price + dec("0.0001")}}")
  let tenths: Decimal = pool.one(t"select ${{dec("0.1")}}::numeric + ${{dec("0.2")}}::numeric")?
  print("${{tenths}} ${{tenths == dec("0.3")}}")
  // A float column is not read as an exact number, nor a NaN, nor a
  // fraction as a whole number.
  let float: Result[Decimal, db.Error] = pool.one(t"select f from ayu_db_exact")
  print(why(float))
  let nan: Result[Decimal, db.Error] = pool.one(t"select 'NaN'::numeric")
  print(why(nan))
  let part: Result[BigInt, db.Error] = pool.one(t"select 1.5::numeric")
  print(why(part))
  // One with more digits than the column holds is the database's error,
  // without the number.
  let over: Result[Int, db.Error] = pool.run(t"update ayu_db_exact set small = ${{dec("12345.678")}}")
  print(why(over))
  // In a list, and as a bigint.
  let found: Array[Decimal] = pool.rows(t"select price from ayu_db_exact where price = any(${{[price, dec("1")].to_list()}})")?
  let id: BigInt = pool.one(t"select id from ayu_db_exact where id = ${{BigInt.from(1)}}")?
  print("${{found}} ${{id}}")
  let _ = pool.run(t"drop table ayu_db_exact")?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  match go() {{
    Ok(_) => print("ok")
    Err(e) => print("${{e}}")
  }}
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Line { id: 1, price: 12345678901234.5670, count: 123456789012345678901234567890, rate: None }",
            r#"{"id":1,"price":"12345678901234.5670","count":"123456789012345678901234567890","rate":null}"#,
            "true true",
            "12345678901234.5671 true",
            "0.3 true",
            r#"a row is not what is read: row[0]: expected a Decimal as a string (such as "12.30"): a JSON number with a fraction has lost its exact digits"#,
            r#"a row is not what is read: row[0]: expected a Decimal (such as "12.30"), found another String"#,
            "a row is not what is read: row[0]: expected a BigInt (decimal digits), found another String",
            "numeric field overflow (22003)",
            "[12345678901234.5670] 1",
            "ok",
        ]
    );
}

/// Dates and times as parameters, against a real Postgres (when
/// `AYU_DB_TEST_URL` names one), in a session whose time zone is not UTC: the
/// value read back is the one sent, which goes wrong elsewhere when a moment
/// is sent as a local time, or a date as a midnight that is the day before.
#[test]
fn std_db_dates_and_times_are_parameters() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = format!(
        r#"
import "std/db"

struct Times derives Eq, Show, Row {{
  at: Time
  day: Date
  local: DateTime
}}

fn go(at: Time, day: Date, local: DateTime) -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = pool.run(t"set time zone 'Asia/Tokyo'")?
  let _ = pool.run(t"create temporary table ayu_db_times (at timestamptz, day date, local timestamp)")?
  let _ = pool.run(t"insert into ayu_db_times values (${{at}}, ${{day}}, ${{local}})")?
  let back: Times = pool.one(t"select at, day, local from ayu_db_times")?
  print("${{back.at == at}} ${{back.day == day}} ${{back.local == local}} ${{back.day}} ${{back.local}}")
  let utc: String = pool.one(t"select to_char(at at time zone 'UTC', 'YYYY-MM-DD HH24:MI:SS.US') from ayu_db_times")?
  print(utc)
  let none: Option[Time] = None
  let same: Int = pool.one(t"select count(*) from ayu_db_times where at = any(${{[at]}}) and day between ${{day}} and ${{day}} and local <= ${{local}} and ${{none}}::timestamptz is null and day = ${{Some(day)}} and day = ${{PII.new(day)}}")?
  print("${{same}}")
  // Postgres has no year 10000 or more to lose here, and keeps the first year.
  let first: Date = pool.one(t"select ${{Date.parse("0001-01-01").unwrap_or(day)}}::date")?
  print("${{first}}")
  let _ = pool.run(t"reset time zone")?
  pool.close()
}}

pub fn main() with Db, Stdio = match (Time.parse_rfc3339("2026-12-31T23:30:00.123456Z"), Date.parse("2028-02-29"), DateTime.parse("2026-03-08T02:30:00")) {{
  (Ok(at), Ok(day), Ok(local)) => match go(at, day, local) {{
    Ok(_) => print("ok")
    Err(e) => print("${{e}}")
  }}
  _ => print("not a time")
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "true true true 2028-02-29 2026-03-08T02:30:00",
            "2026-12-31 23:30:00.123456",
            "1",
            "0001-01-01",
            "ok",
        ]
    );
}

/// `ayu check --db` lets a date or a time be a parameter only of a type that
/// keeps what it says: the others lose its offset, or are read in the
/// session's time zone, without an error.
#[test]
fn check_db_knows_dates_and_times() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let file = std::env::temp_dir().join(format!("ayu-check-times-{}.ayu", std::process::id()));
    let check = |conditions: &str| {
        std::fs::write(
            &file,
            format!(
                "import \"std/db\"\n\nfn go(pool: db.Pool[db.Main], t: Time, d: Date, l: DateTime, n: Int) -> Result[Array[Int], db.Error] with Db {{\n  pool.rows(t\"select 1 where {conditions}\")\n}}\n\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    let (ok, out, err) = check(
        "now() > ${t} and current_date = ${Some(d)} and localtimestamp > ${l} and localtimestamp > ${d} and now() = any(${[t]}) and current_date = ${PII.new(d)}",
    );
    assert!(ok, "{out}{err}");
    let (ok, _, err) = check(
        "localtimestamp > ${t} and now() > ${l} and now() > ${d} and current_date = ${t} and now() = any(${[d]}) and now() > ${n}",
    );
    assert!(!ok, "{err}");
    for wrong in [
        "parameter $1 is `timestamp` in the database, and its hole gives a Time",
        "parameter $2 is `timestamptz` in the database, and its hole gives a DateTime",
        "parameter $3 is `timestamptz` in the database, and its hole gives a Date",
        "parameter $4 is `date` in the database, and its hole gives a Time",
        "parameter $5 is `timestamptz[]` in the database, and its hole gives a list of a Date",
        "parameter $6 is `timestamptz` in the database, and its hole gives an Int",
    ] {
        assert!(err.contains(wrong), "missing `{wrong}` in:\n{err}");
    }
    let _ = std::fs::remove_file(&file);
}

/// Prepared statements that are kept, against a real Postgres (when
/// `AYU_DB_TEST_URL` names one), and what goes wrong with them elsewhere: a
/// table changed under one ("cached plan must not change result type"), one
/// the server no longer has, and one on a connection closed while it lay idle.
#[test]
fn std_db_keeps_prepared_statements() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let id = std::process::id();
    let name = format!("ayu_kept_{id}");
    let named = format!(
        "{url}{}application_name={name}",
        if url.contains('?') { '&' } else { '?' }
    );
    let src = format!(
        r#"
import "std/db"

fn why[T: Show](r: Result[T, db.Error]) -> String = match r {{
  Ok(x) => "${{x}}"
  Err(e) => "${{e}}"
}}

fn kept(pool: db.Pool[db.Main]) -> Result[Int, db.Error] with Db = pool.one(t"select count(*) from pg_prepared_statements")
fn value_of(pool: db.Pool[db.Main], id: Int) -> Result[String, db.Error] with Db = pool.one(t"select v from ayu_kept_{id} where id = ${{id}}")
fn put(pool: db.Pool[db.Main], id: Int, v: String) -> Result[Int, db.Error] with Db = pool.run(t"insert into ayu_kept_{id} (id, v) values (${{id}}, ${{v}})")

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let url = Secret.new("{named}")
  let other = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let _ = other.run(t"drop table if exists ayu_kept_{id}")?
  let _ = other.run(t"create table ayu_kept_{id} (id int unique, v text)")?

  // One statement, whatever its values: it and the count itself.
  let pool = db.pool(url).max_connections(1).open()?
  let _ = put(pool, 1, "1")?
  let _ = put(pool, 2, "2")?
  let _ = put(pool, 3, "3")?
  print("kept ${{kept(pool)?}}")

  // No more than the pool says, and the one used last stays.
  let few = db.pool(url).max_connections(1).statement_cache(2).open()?
  let _ = value_of(few, 1)?
  let _ = kept(few)?
  let _: Int = few.one(t"select 1")?
  let _: Int = few.one(t"select 2")?
  print("few ${{kept(few)? <= 3}}")
  few.close()?
  let none = db.pool(url).max_connections(1).statement_cache(0).open()?
  let _ = value_of(none, 1)?
  let _ = value_of(none, 1)?
  print("none ${{kept(none)? <= 2}}")
  none.close()?

  // The column's type changes: what is read has another type.
  print(value_of(pool, 1)?)
  let _ = other.run(t"alter table ayu_kept_{id} alter column v type varchar(9)")?
  print("same: ${{why(value_of(pool, 1))}}")
  let _ = other.run(t"alter table ayu_kept_{id} alter column v type uuid using '00000000-0000-0000-0000-000000000001'")?
  print("alone: ${{why(value_of(pool, 1))}}")
  let _ = other.run(t"alter table ayu_kept_{id} alter column v type text")?
  // In a transaction the error is the transaction's, and the next is well.
  let within: Result[String, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[String, db.Error] {{ tx.one(t"select v from ayu_kept_{id} where id = ${{1}}") }})
  print("within: ${{why(within)}}")
  print("after: ${{why(value_of(pool, 1))}}")

  // ...and what is sent: an `int` that has become a `bigint`.
  let _ = other.run(t"alter table ayu_kept_{id} alter column id type bigint")?
  print("wider: ${{why(put(pool, 5000000000, "x"))}}")

  // A statement that failed for what it was given is not run again.
  let _ = other.run(t"create sequence ayu_kept_seq_{id}")?
  let next = fn(by: Int) -> Result[Int, db.Error] with Db {{ pool.one(t"select nextval('ayu_kept_seq_{id}') / ${{by}}") }}
  print("counted ${{why(next(1))}}, ${{why(next(0))}}, ${{why(next(1))}}")
  print("twice: ${{put(pool, 1, "y").is_err()}}")

  // The server forgets them.
  let _ = pool.run(t"deallocate all")?
  print("forgotten: ${{why(value_of(pool, 5000000000))}}")

  // Closed while it lies idle, for longer than it is relied on.
  let _: Int = other.one(t"select count(pg_terminate_backend(pid)) from pg_stat_activity where application_name = '{name}'")?
  let _nap: Int = other.one(t"select 1 from pg_sleep(1.2)")?
  print("closed: ${{why(value_of(pool, 5000000000))}}")

  let _ = other.run(t"drop table ayu_kept_{id}")?
  let _ = other.run(t"drop sequence ayu_kept_seq_{id}")?
  other.close()?
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    let uuid = "00000000-0000-0000-0000-000000000001";
    assert_eq!(
        out,
        [
            "kept 2",
            "few true",
            "none true",
            "1",
            "same: 1",
            &format!("alone: {uuid}"),
            "within: cached plan must not change result type (0A000)",
            &format!("after: {uuid}"),
            "wider: 1",
            "counted 1, division by zero (22012), 3",
            "twice: true",
            "forgotten: x",
            "closed: x",
            "()",
        ]
    );
}

/// What goes wrong with a pool of connections in other languages, against a
/// real Postgres (when `AYU_DB_TEST_URL` names one): a wait without end for
/// a connection, and a connection the server closed given out again.
#[test]
fn std_db_pool_does_not_wait_without_end_or_give_out_a_dead_connection() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    // The pool whose connections another one closes, told apart by a name
    // of this run's own: the same test may run at once from another
    // checkout, against the same database.
    let name = format!("ayu_closed_under_{}", std::process::id());
    let named = format!(
        "{url}{}application_name={name}",
        if url.contains('?') { '&' } else { '?' }
    );
    let src = format!(
        r#"
import "std/db"

fn why[T](r: Result[T, db.Error]) -> String = match r {{
  Ok(_) => "ok"
  Err(db.Connect(m)) => "not reached: ${{m}}"
  Err(e) => "${{e}}"
}}

fn go() -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(Secret.new("{named}")).max_connections(2).connect_timeout(Duration.s(3)).open()?
  // A task that holds every connection and asks for one more would wait
  // for itself (Go's database/sql with SetMaxOpenConns): the wait ends.
  let held: Result[Int, db.Error] = pool.transaction(fn(_a: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    pool.transaction(fn(_b: db.Tx[db.Main]) -> Result[Int, db.Error] {{ pool.one(t"select 1") }})
  }})
  print(why(held))
  // ...and the connections come back.
  let again: Result[Int, db.Error] = pool.transaction(fn(a: db.Tx[db.Main]) -> Result[Int, db.Error] {{ a.one(t"select 2") }})
  print("${{again.ok()}}")
  // A statement that ends its own connection (the server shutting down):
  // the error is that statement's (what the server said, or that the
  // connection closed: which comes first is not decided), and the next
  // gets a new connection.
  let ended: Result[Int, db.Error] = pool.run(t"select pg_terminate_backend(pg_backend_pid())")
  print(match ended {{
    Err(db.Lost(_)) => "lost"
    _ => why(ended)
  }})
  let next: Result[Int, db.Error] = pool.one(t"select 3")
  print("${{next.ok()}}")
  // Connections closed while they lie idle (a failover, a proxy's idle
  // timeout): no statement fails for it.
  let both: Result[Int, db.Error] = pool.transaction(fn(a: db.Tx[db.Main]) -> Result[Int, db.Error] {{
    let _one: Int = pool.one(t"select 1")?
    a.one(t"select 1")
  }})
  print("${{both.ok()}}")
  let other = db.pool(Secret.new("{url}")).max_connections(1).open()?
  let closed: Int = other.one(t"select count(pg_terminate_backend(pid)) from pg_stat_activity where application_name = '{name}'")?
  // The server ends them a moment after it says so, and one that has not
  // ended yet may still take a statement and lose it (which is not run
  // again): the pool finds a connection closed once it is.
  var left = closed
  var tries = 0
  while left > 0 && tries < 500 {{
    let _nap: Int = other.one(t"select 1 from pg_sleep(0.01)")?
    left = other.one(t"select count(*) from pg_stat_activity where application_name = '{name}'")?
    tries = tries + 1
  }}
  other.close()?
  print("${{closed}}")
  let first: Result[Int, db.Error] = pool.one(t"select 4")
  let second: Result[Int, db.Error] = pool.one(t"select 5")
  print("${{first.ok()}} ${{second.ok()}}")
  pool.close()
}}

pub fn main() with Db, Stdio {{
  print(why(go()))
}}
"#
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "not reached: no connection of the pool came free in 3000 ms: all 2 are in use",
            "Some(2)",
            "lost",
            "Some(3)",
            "Some(1)",
            "2",
            "Some(4) Some(5)",
            "ok",
        ]
    );
}

#[test]
fn sql_is_made_by_a_template_only() {
    let with = |body: &str| {
        format!(
            "import \"std/db\"\n\nfn go(pool: db.Pool[db.Main], input: String, key: Secret[String]) with Db {{\n  {body}\n}}\n\npub fn main() {{}}\n"
        )
    };
    // Text is not SQL.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(\"select \" + input)",
    ));
    assert!(
        e.contains("a std/db.Sql is made by a t\"...\" literal, never from a String"),
        "{e}"
    );
    // A secret is not a parameter until `expose()` says so.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(t\"select ${key}\")",
    ));
    assert!(
        e.contains("Secret[String] does not implement trait 'Hole[std/db.Part]'"),
        "{e}"
    );
    assert!(e.contains(".expose()"), "{e}");
    // A template is not put together by hand.
    let e = compile_err(&with(
        "let n: Result[Int, db.Error] = pool.one(db.Sql.from_template([\"select \" + input], []))",
    ));
    assert!(e.contains("is made only by a t\"...\" literal"), "{e}");
    // The parts of a statement are the package's own.
    let e = compile_err(&with("let q = db.Sql { pieces: [input], parts: Nil }"));
    assert!(e.contains("opaque"), "{e}");
}

/// `ayu check --db` knows a newtype by its name: a `Time` is read from text,
/// though it holds an `Int`, and one that derives `FromJson` as what it wraps.
#[test]
fn check_db_reads_a_newtype_as_it_is_read() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let src = r#"import "std/db"
import "std/json"

newtype UserId = Int derives FromJson, Eq
impl db.Row for UserId {
  fn read_row(row: db.Cells) -> Result[UserId, db.Error] = row.value()
}
struct Fits derives Row { id: UserId, at: Time, day: Option[Date], local: Array[DateTime], n: Int }
struct Wrong derives Row { id: Time, at: UserId }

fn fits(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db {
  let a: Array[Fits] = pool.rows(t"select 1::int8 as id, now() as at, current_date as day, array[localtimestamp] as local, 1 as n")?
  let b: Time = pool.one(t"select now()")?
  let c: Option[Time] = pool.maybe(t"select now()")?
  let d: Array[Array[Date]] = pool.rows(t"select array[current_date]")?
  let e: UserId = pool.one(t"select 1::int8")?
  Ok(())
}

pub fn main() {}
"#;
    let wrong = r#"
fn wrong(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db {
  let a: Array[Wrong] = pool.rows(t"select 1::int8 as id, now() as at")?
  let b: Int = pool.one(t"select now()")?
  let c: Time = pool.one(t"select now()")?
  let d: Time = pool.one(t"select 1::int8")?
  let e: UserId = pool.one(t"select now()")?
  Ok(())
}
"#;
    let dir = std::env::temp_dir().join(format!("ayu-check-db-newtypes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let check = |name: &str, src: &str| {
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    let (ok, out, err) = check("fits.ayu", src);
    assert!(ok && out.contains("5 statement(s) checked"), "{out}{err}");
    let (ok, _, err) = check("wrong.ayu", &format!("{src}{wrong}"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!ok, "{err}");
    for expected in [
        ":23:35: the column `id` is `int8`, which a row gives as an Int, and it is read as a Time",
        ":23:35: the column `at` is `timestamptz`, which a row gives as text, and it is read as an Int",
        ":24:25: the column `now` is `timestamptz`, which a row gives as text, and it is read as an Int",
        ":26:26: the column `int8` is `int8`, which a row gives as an Int, and it is read as a Time",
        ":27:28: the column `now` is `timestamptz`, which a row gives as text, and it is read as an Int",
        "5 problem(s) between the program and the database",
    ] {
        assert!(err.contains(expected), "missing `{expected}` in:\n{err}");
    }
}

/// `ayu check --db`: the statements of `std/db` against a real Postgres
/// (`AYU_DB_TEST_URL`), without running them.
#[test]
fn check_db_compares_statements_with_the_database() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let table = |sql: &str| {
        let src = format!(
            "fn go() -> Int with Db {{\n  let pool = db_open(\"{url}\", \"\")\n  let done = db_exec(pool, \"{sql}\", \"\")\n  let _ = db_close(pool)\n  done\n}}\npub fn main() with Db, Stdio {{ print(go()) }}\n"
        );
        assert_eq!(printed(&src)[0].to_string(), "0", "{sql}");
    };
    table("drop table if exists ayu_check_db");
    table(
        "create table ayu_check_db (id bigserial primary key, email text not null, plan text not null, note text, balance numeric(10, 2) not null default 0, tags text[] not null default '{}', active bool not null default true, ref uuid)",
    );
    let dir = std::env::temp_dir().join(format!("ayu-check-db-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let types = "import \"std/db\"\nimport \"std/json\"\n\n\
        struct Customer derives Row {\n  id: Int\n  email: PII[String]\n  plan: String\n  note: Option[String]\n}\n\n\
        struct Wrong derives Row {\n  id: String\n  note: String\n  balance: Float\n  missing: Bool\n}\n\n\
        struct Renamed derives Row {\n  @column(\"isActive\")\n  is_active: Bool\n}\n\n";
    let check = |name: &str, body: &str| {
        let file = dir.join(name);
        std::fs::write(
            &file,
            format!(
                "{types}fn go(pool: db.Pool[db.Main], id: Int, ids: List[Int], plan: String) -> Result[(), db.Error] with Db {{\n{body}  Ok(())\n}}\n\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    // What fits: columns by name (and by the name JSON gives a field), one
    // column as a value, parameters as the columns need them.
    let (ok, out, err) = check(
        "fits.ayu",
        "  let a: Option[Customer] = pool.maybe(t\"select id, email, plan, note from ayu_check_db where id = ${id}\")?\n\
         \x20 let b: Array[Customer] = pool.rows(t\"select * from ayu_check_db where id = any(${ids}) and plan = ${plan}\")?\n\
         \x20 let c: Int = pool.one(t\"select count(*) from ayu_check_db\")?\n\
         \x20 let d: Int = pool.one(t\"insert into ayu_check_db (email, plan) values (${PII.new(\"a\")}, ${plan}) returning id\")?\n\
         \x20 let e: String = pool.one(t\"select coalesce(note, '') from ayu_check_db where ref = ${\"0000\"}\")?\n\
         \x20 let f: Array[Renamed] = pool.rows(t\"select active as \\\"isActive\\\" from ayu_check_db\")?\n\
         \x20 let g = pool.run(t\"update ayu_check_db set balance = ${10}, active = ${true} where id = ${id}\")?\n\
         \x20 let only: db.Sql = t\" where active\"\n\
         \x20 let h: Array[Int] = pool.rows(t\"select id from ayu_check_db${only}\")?\n\
         \x20 let i: Array[Int] = pool.rows(t\"select id from ayu_check_db order by ${db.ident(plan)}\")?\n",
    );
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("8 statement(s) checked against the database, 1 not checked"),
        "{out}"
    );
    // What does not: each is reported at its literal.
    let (ok, _, err) = check(
        "refused.ayu",
        "  let a: Array[Customer] = pool.rows(t\"select id, email, plan, note from ayu_check_dbs\")?\n\
         \x20 let b: Array[Customer] = pool.rows(t\"select id, emial, plan, note from ayu_check_db\")?\n\
         \x20 let c: Array[Wrong] = pool.rows(t\"select id, note, balance from ayu_check_db\")?\n\
         \x20 let d: Int = pool.one(t\"select id, plan from ayu_check_db\")?\n\
         \x20 let e = pool.run(t\"update ayu_check_db set active = ${id} where tags = ${plan}\")?\n\
         \x20 let f = pool.run(t\"selec 1\")?\n\
         \x20 let g: Array[Customer] = pool.rows(t\"select c.id, d.id, c.email, c.plan, c.note from ayu_check_db c join ayu_check_db d on true\")?\n",
    );
    assert!(!ok, "{err}");
    for expected in [
        ":24:38: relation \"ayu_check_dbs\" does not exist",
        ":25:38: column \"emial\" does not exist",
        ":26:35: the column `id` is `int8`, which a row gives as an Int, and it is read as a String",
        ":26:35: the column `note` may be null, and what reads it is not an `Option`",
        ":26:35: the column `balance` is `numeric`, which a row gives as text, and it is read as a Float",
        ":26:35: no column is named `missing`, which the rows are read with: the statement gives id, note, balance",
        ":27:25: the statement gives 2 columns, and the rows are read as one value",
        ":28:20: parameter $1 is `bool` in the database, and its hole gives an Int",
        ":28:20: parameter $2 is `text[]` in the database, and its hole gives a String",
        ":29:20: syntax error at or near \"selec\"",
        ":30:38: two columns are named `id`",
        "11 problem(s) between the program and the database",
    ] {
        assert!(err.contains(expected), "missing `{expected}` in:\n{err}");
    }
    // A statement made of parts: every statement it can be is prepared,
    // where the program says which those are.
    let parts = "fn by_id(id: Int) -> db.Sql = t\"select id, email, plan, note from ayu_check_db where id = ${id}\"\n\n\
        fn search(plan: Option[String], only: Bool) -> db.Sql {\n\
        \x20 let of_plan: db.Sql = match plan {\n    Some(p) => t\" and plan = ${p}\"\n    None => t\"\"\n  }\n\
        \x20 let active: db.Sql = if only { t\" and actve\" } else { t\"\" }\n\
        \x20 t\"select id, email, plan, note from ayu_check_db where true${of_plan}${active}\"\n}\n\n\
        fn paged(inner: db.Sql, most: Int) -> db.Sql = t\"${inner} limit ${most}\"\n\n\
        fn looped(ids: Array[Int]) -> db.Sql {\n  var q: db.Sql = t\"select id from ayu_check_db where false\"\n\
        \x20 for id in ids {\n    q = t\"${q} or id = ${id}\"\n  }\n  q\n}\n\n";
    let file = dir.join("parts.ayu");
    std::fs::write(
        &file,
        format!(
            "{types}{parts}fn go(pool: db.Pool[db.Main], id: Int, ids: Array[Int], plan: String) -> Result[(), db.Error] with Db {{\n\
             \x20 let a: Customer = pool.one(by_id(id))?\n\
             \x20 let b: Array[Customer] = pool.rows(paged(by_id(id), 10))?\n\
             \x20 let c: Array[Customer] = pool.rows(search(Some(plan), true))?\n\
             \x20 let d: Array[Int] = pool.rows(looped(ids))?\n\
             \x20 let e: Array[Customer] = pool.rows(db.join([by_id(1), by_id(2)], between: t\" union \"))?\n\
             \x20 let of_plan: db.Sql = if id > 0 {{ t\"plan = ${{plan}}\" }} else {{ t\"\" }}\n\
             \x20 let f: Array[Int] = pool.rows(t\"select id from ayu_check_db where ${{db.all_of([of_plan, t\"id = any(${{ids}})\", db.any_of([t\"active\", t\"note is null\"])])}}\")?\n\
             \x20 let g: Array[Int] = pool.rows(t\"select id from ayu_check_db where ${{db.all_of([of_plan, t\"ref = ${{id}}\"])}}\")?\n\
             \x20 let h = match db.values(ids, fn(n: Int) -> db.Sql {{ t\"(${{n}}, ${{plan}})\" }}) {{\n    Some(rows) => pool.run(t\"insert into ayu_check_db (email, plan) values ${{rows}}\")?\n    None => 0\n  }}\n\
             \x20 let i = match db.set([of_plan, t\"nope = ${{id}}\"]) {{\n    Some(to) => pool.run(t\"update ayu_check_db set ${{to}} where id = ${{id}}\")?\n    None => 0\n  }}\n\
             \x20 let j = pool.run(t\"delete from ayu_check_db where ${{db.all_of([of_plan])}}\")?\n\
             \x20 let k = pool.run(t\"delete from ayu_check_db where id = ${{id}} and ${{db.all_of([of_plan])}}\")?\n\
             \x20 Ok(())\n}}\n\npub fn main() {{}}\n"
        ),
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["check", file.to_str().unwrap(), "--db", &url]);
    assert!(!ok, "{out}{err}");
    assert!(
        out.contains("9 statement(s) checked against the database, 2 not checked"),
        "{out}"
    );
    assert!(
        err.contains(
            "column \"actve\" does not exist (Perhaps you meant to reference the column \"ayu_check_db.active\".), in `select id, email, plan, note from ayu_check_db where true and plan = $1 and actve`, and in 1 more of the statements this can be"
        ) && err.contains(
            "parameter $2 is `uuid` in the database, and its hole gives an Int, in `select id from ayu_check_db where ((plan = $1) and (ref = $2))`"
        ) && err.contains(
            "column \"nope\" of relation \"ayu_check_db\" does not exist, in `update ayu_check_db set plan = $1, nope = $2 where id = $3`"
        ) && err.contains(
            "this `delete` is of every row when none of the conditions of `db.all_of` is there (it is `where true` then): give the `where` a condition that is always there, in `delete from ayu_check_db where ((plan = $1))`"
        ) && err.contains("4 problem(s)"),
        "{err}"
    );
    // With `--json` the same is a member of the report, `db`: each problem
    // and each call that was not checked with its file, line and column.
    let (ok, out, err) = ayu_cli(&["check", file.to_str().unwrap(), "--db", &url, "--json"]);
    assert!(!ok && err.is_empty(), "{out}{err}");
    let name = file.to_str().unwrap();
    assert!(
        out.starts_with(&format!(
            "{{\"file\":\"{name}\",\"ok\":true,\"holes\":[],\"db\":{{\"checked\":9,\"skipped\":[{{\"file\":\"{name}\",\"line\":"
        )) && out.ends_with("}]}}\n"),
        "{out}"
    );
    assert_eq!(
        out.matches("\"why\":\"what the statement is depends on the run")
            .count(),
        2,
        "{out}"
    );
    assert_eq!(out.matches("\"message\":").count(), 4, "{out}");
    assert!(
        out.contains(&format!("{{\"file\":\"{name}\",\"line\":"))
            && out.contains("\"message\":\"column \\\"nope\\\" of relation \\\"ayu_check_db\\\" does not exist, in `update ayu_check_db set plan = $1, nope = $2 where id = $3`\"}"),
        "{out}"
    );
    // A program whose statements fit: no problem, and exit 0.
    let (ok, out, _) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--json",
        "--db",
        &url,
    ]);
    assert!(
        ok && out.contains("\"checked\":8,") && out.contains("\"problems\":[]}}"),
        "{out}"
    );
    // Without a database to reach, it says so, and not the URL: `db_error`
    // in the report.
    let (ok, out, err) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--db",
        "postgres://ayu:hunter2@127.0.0.1:1/none",
        "--json",
    ]);
    assert!(
        !ok && err.is_empty()
            && out.contains("\"ok\":true")
            && out.contains("\"db_error\":\"the database was not reached")
            && !out.contains("hunter2"),
        "{out}{err}"
    );
    let (ok, _, err) = ayu_cli(&[
        "check",
        dir.join("fits.ayu").to_str().unwrap(),
        "--db",
        "postgres://ayu:hunter2@127.0.0.1:1/none",
    ]);
    assert!(
        !ok && err.contains("the database was not reached") && !err.contains("hunter2"),
        "{err}"
    );
    table("drop table ayu_check_db");
}

/// `ayu check --db` with two databases and their tables: each statement and
/// each table is checked against its own. (Two schemas of the one server, each
/// connection seeing its own, hold tables of the same name.)
#[test]
fn check_db_asks_each_database_of_its_own() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let sql = |sql: &str| {
        let src = format!(
            "fn go() -> Int with Db {{\n  let pool = db_open(\"{url}\", \"\")\n  let done = db_exec(pool, \"{sql}\", \"\")\n  let _ = db_close(pool)\n  done\n}}\npub fn main() with Db, Stdio {{ print(go()) }}\n"
        );
        assert_eq!(printed(&src)[0].to_string(), "0", "{sql}");
    };
    for schema in ["ayu_two_a", "ayu_two_b"] {
        sql(&format!("drop schema if exists {schema} cascade"));
        sql(&format!("create schema {schema}"));
    }
    sql(
        "create table ayu_two_a.things (id bigint primary key, total bigint not null, note text, at timestamptz not null, extra int)",
    );
    sql("create table ayu_two_b.things (id bigint primary key, name text not null)");
    let dir = std::env::temp_dir().join(format!("ayu-db-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let seeing = |schema: &str| {
        let join = if url.contains('?') { '&' } else { '?' };
        format!("{url}{join}options=-csearch_path%3D{schema}")
    };
    let check = |name: &str, body: &str, json: bool| {
        let file = dir.join(name);
        std::fs::write(
            &file,
            format!(
                "import \"std/db\"\n\n@database(\"billing\")\nstruct Billing derives Database {{}}\n\n@database(\"analytics\")\nstruct Analytics derives Database {{}}\n\n{body}\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        let (a, b) = (
            format!("billing={}", seeing("ayu_two_a")),
            format!("analytics={}", seeing("ayu_two_b")),
        );
        let mut args = vec!["check", file.to_str().unwrap(), "--db", &a, "--db", &b];
        if json {
            args.push("--json");
        }
        ayu_cli(&args)
    };
    let fits = "@table(\"things\", in: Billing)\nstruct Bill derives Table, Row { @column(\"id\") key: Int, total: Int, note: Option[String], at: String }\n\n\
        @table(\"ayu_two_b.things\", in: Analytics)\nstruct Event derives Table { id: Int, name: PII[String] }\n\n\
        fn f(a: db.Pool[Billing], b: db.Pool[Analytics]) -> Result[Int, db.Error] with Db {\n\
        \x20 let total: Int = a.one(t\"select total from things\")?\n\
        \x20 let name: String = b.one(t\"select name from things\")?\n\
        \x20 b.transaction(fn(tx: db.Tx[Analytics]) -> Result[Int, db.Error] { tx.run(t\"update things set name = ''\") })\n}\n\n\
        fn any[D](pool: db.Pool[D]) -> Result[Int, db.Error] with Db = pool.one(t\"select id from things\")\n\n\
        fn both(a: db.Pool[Billing], b: db.Pool[Analytics]) -> Result[Int, db.Error] with Db = Ok(any(a)? + any(b)?)\n";
    let (ok, out, err) = check("fits.ayu", fits, false);
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("5 statement(s) and 2 table(s) checked against the database"),
        "{out}{err}"
    );
    let refused = "@table(\"things\", in: Billing)\nstruct Bill derives Table {\n  id: String\n  total: Int\n  note: String\n  name: String\n}\n\n\
        @table(\"nothing\", in: Analytics)\nstruct Event derives Table { id: Int }\n\n\
        fn f(a: db.Pool[Billing], b: db.Pool[Analytics]) -> Result[Int, db.Error] with Db {\n\
        \x20 let name: String = a.one(t\"select name from things\")?\n\
        \x20 let total: Int = b.one(t\"select total from things\")?\n\
        \x20 Ok(total)\n}\n";
    let (ok, out, err) = check("refused.ayu", refused, false);
    assert!(!ok, "{out}{err}");
    for expected in [
        ":11:3: billing: the column `id` of the table `things` is `int8`, which a row gives as an Int, and its field is read as a String",
        ":13:3: billing: the column `note` of the table `things` may be null, and its field is not an `Option`",
        ":14:3: billing: the table `things` has no column `name`",
        ":17:1: analytics: relation \"nothing\" does not exist",
        ":21:28: billing: column \"name\" does not exist",
        ":22:26: analytics: column \"total\" does not exist",
        "6 problem(s) between the program and the database",
    ] {
        assert!(err.contains(expected), "missing `{expected}` in:\n{err}");
    }
    let (_, out, _) = check("refused.ayu", refused, true);
    assert!(
        out.contains("\"db\":{\"checked\":2,\"skipped\":[],\"tables\":2,\"problems\":["),
        "{out}"
    );
    for schema in ["ayu_two_a", "ayu_two_b"] {
        sql(&format!("drop schema {schema} cascade"));
    }
}

// ------------------------------------------------------- derived structs

/// `struct NewUser = User omit(id)`: a struct whose fields are copied from
/// another, with `from` to narrow one and a `derives` clause of its own.
#[test]
fn derived_structs_copy_the_fields_their_rule_keeps() {
    let src = r#"
import "std/json"

struct User derives Json, Show {
  id: Int
  @json(name: "mail")
  email: PII[String]
  plan: String
  note: Option[String]
  created_at: String
}

struct NewUser = User omit(id, created_at) derives Json
struct UserCard = User pick(id, plan) derives Json, Eq, Show
struct UserPatch = User partial derives FromJson, Show
struct Change = User omit(id, created_at) partial derives FromJson, Show
struct Brief = User pick(plan, note) partial derives Show
struct Plan = UserCard pick(plan) derives Eq, Show

struct Paged[T] { items: List[T], total: Int, cursor: String }
struct Page[T] = Paged[T] pick(items, total) derives Eq, Show
struct Counts = Paged[Int] omit(cursor) partial derives Show

pub fn main() with Stdio {
  let u = User { id: 1, email: PII.new("a@x.example"), plan: "pro", note: None, created_at: "today" }
  print(json.write(json.exposed(NewUser.from(u))))
  print(json.write(UserCard.from(u)))
  print("${UserCard.from(u)}")
  print("${UserCard.from(u) == UserCard { id: 1, plan: "pro" }}")
  print("${UserPatch.from(u)}")
  print("${Brief.from(u)}")
  print("${Plan.from(UserCard.from(u))}")
  let p: Result[Change, json.Error] = json.read("{\"plan\": \"free\", \"mail\": \"b@x.example\"}")
  print("${p}")
  let q: Result[Change, json.Error] = json.read("{}")
  print("${q}")
  let page: Page[String] = Page.from(Paged { items: ["a", "b"].to_list(), total: 2, cursor: "c" })
  print("${page} ${page == Page { items: ["a", "b"].to_list(), total: 2 }}")
  print("${Counts.from(Paged { items: [1].to_list(), total: 1, cursor: "" })}")
  // Back to a `User` is a struct literal.
  let n = NewUser.from(u)
  let again = User { id: 2, email: n.email, plan: n.plan, note: n.note, created_at: "now" }
  print("${again}")
}
"#;
    assert_eq!(
        lines(src),
        [
            r#"{"mail":"a@x.example","plan":"pro","note":null}"#,
            r#"{"id":1,"plan":"pro"}"#,
            r#"UserCard { id: 1, plan: "pro" }"#,
            "true",
            r#"UserPatch { id: Some(1), email: Some(***), plan: Some("pro"), note: None, created_at: Some("today") }"#,
            r#"Brief { plan: Some("pro"), note: None }"#,
            r#"Plan { plan: "pro" }"#,
            r#"Ok(Change { email: Some(***), plan: Some("free"), note: None })"#,
            "Ok(Change { email: None, plan: None, note: None })",
            r#"Page { items: ["a", "b"], total: 2 } true"#,
            "Counts { items: Some([1]), total: Some(1) }",
            r#"User { id: 2, email: ***, plan: "pro", note: None, created_at: "now" }"#,
        ]
    );
    // A derived struct may come before the struct it is derived from.
    assert_eq!(
        lines(
            "struct A = B pick(x) derives Show\nstruct B = C omit(y) derives Show\nstruct C { x: Int, y: Int }\npub fn main() with Stdio { print(\"${A.from(B.from(C { x: 1, y: 2 }))}\") }"
        ),
        ["A { x: 1 }"]
    );
    // `derives` is not copied: a derived struct has what it says.
    let e = compile_err(
        "struct U derives Show { a: Int }\nstruct A = U pick(a)\npub fn main() with Stdio { print(\"${A { a: 1 }}\") }",
    );
    assert!(e.contains("it does not implement trait 'Show'"), "{e}");
    // A derived struct's `derives` checks its fields like any struct's.
    let e = compile_err(
        "struct U { s: Secret[String] }\nstruct A = U partial derives Show\npub fn main() {}",
    );
    assert!(e.contains("2:30:"), "{e}");
    // `omit`, `pick` and `partial` are names elsewhere.
    assert_eq!(
        call(
            "pub fn f(omit: Int, pick: Int, partial: Int) -> Int = omit + pick + partial",
            "f",
            &[1, 2, 3]
        ),
        Some(6)
    );
}

/// Each error of a derived struct, where it points.
#[test]
fn derived_structs_report_what_they_cannot_copy() {
    let user = "struct User { id: Int, name: String }\n";
    for (src, error) in [
        (
            "struct A = User\n",
            "2:16: expected `omit(...)`, `pick(...)`, `partial` or `+`",
        ),
        (
            "struct A = User omit(id, id)\n",
            "2:26: 'id' is named twice",
        ),
        (
            "struct A = User pick(id) omit(name)\n",
            "2:26: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = User partial omit(id)\n",
            "2:25: expected `derives` or a new line",
        ),
        (
            "struct A = User pick(id) { x: Int }\n",
            "2:26: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = User pick(nope)\n",
            "2:22: 'User' has no field 'nope'",
        ),
        (
            "struct A = User omit(id, name)\n",
            "2:1: 'A' would have no fields: a derived struct keeps at least one field of 'User'",
        ),
        (
            "struct E {}\nstruct A = E partial\n",
            "3:1: 'A' would have no fields",
        ),
        (
            "struct A = Nope pick(id)\n",
            "2:12: 'Nope' is not a struct of this program or of a package it imports, so 'A' cannot be derived from it",
        ),
        (
            "struct A = Int pick(id)\n",
            "2:12: 'Int' is not a struct of this program",
        ),
        (
            "struct A = List[Int] partial\n",
            "2:12: 'List' is not a struct of this program",
        ),
        (
            "enum E { X }\nstruct A = E partial\n",
            "3:12: 'E' is an enum: a struct is derived only from a struct",
        ),
        (
            "struct A = User[Int] partial\n",
            "2:12: type 'User' takes 0 type argument(s), but 1 were given",
        ),
        (
            "struct P[T] { x: T }\nstruct A = P partial\n",
            "3:12: type 'P' takes 1 type argument(s), but 0 were given",
        ),
        (
            "struct A = A pick(id)\n",
            "2:1: 'A' is derived from itself: A = A",
        ),
        (
            "struct A = B pick(id)\nstruct B = A pick(id)\n",
            "2:1: 'A' is derived from itself: A = B = A",
        ),
        (
            "struct A = User pick(id) derives Clone\n",
            "2:34: cannot derive 'Clone'",
        ),
        (
            "struct A = User pick(id) derives Json\n",
            "`Json` is the trait of the standard package: to derive it, add `import \"std/json\"`",
        ),
        (
            "@json(strict) struct A = User pick(id)\n",
            "`@json` is read by `derives Json`, which 'A' does not have",
        ),
        (
            "struct A = User pick(id)\nstruct A { b: Int }\n",
            "type 'A' is defined twice",
        ),
        // A `from` of the program's own is used in place of the derived one:
        // this one is called with a `User`, which it does not take.
        (
            "struct A = User pick(id)\nimpl A { fn from(x: Int) -> A = A { id: x } }\nfn f(u: User) -> A = A.from(u)\n",
            "4:29: type mismatch: expected Int, found User",
        ),
    ] {
        let e = compile_err(&format!("{user}{src}pub fn main() {{}}"));
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// Across packages a derived struct keeps only what it may see: no private
/// field, and nothing of an opaque struct. Its own package's keep `private`.
#[test]
fn derived_structs_keep_only_what_their_package_may_see() {
    let root = std::env::temp_dir().join(format!("ayu-derived-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "acct/acct.ayu",
        "pub enum Plan derives Show { Free, Pro }\nstruct Token derives Show { t: Int }\n\
         pub struct Account { id: Int, plan: Plan, private hash: String, token: Token }\n\
         pub opaque struct Admin { id: Int }\nstruct Hidden { x: Int }\n\
         pub struct View = Account omit(hash) derives Show\n\
         pub struct Mine = Account pick(id, hash)\n\
         pub fn account() -> Account = Account { id: 7, plan: Pro, hash: \"h\", token: Token { t: 1 } }\n\
         pub fn mine() -> Mine = Mine.from(account())\n\
         pub fn hash(m: Mine) -> String = m.hash\n",
    );
    // The main package's own `Plan` and `Token` are not the package's.
    write(
        "main.ayu",
        "import \"acct\"\nenum Plan { Mine }\nstruct Token { u: Int }\n\
         struct Card = acct.Account pick(id, plan, token) derives Show\n\
         struct Small = acct.View pick(plan) partial derives Show\n\
         pub fn main() with Stdio {\n  print(\"${Card.from(acct.account())}\")\n  print(\"${acct.View.from(acct.account())}\")\n  print(\"${Small.from(acct.View.from(acct.account()))}\")\n  print(acct.hash(acct.mine()))\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "Card { id: 7, plan: Pro, token: Token { t: 1 } }",
            "View { id: 7, plan: Pro, token: Token { t: 1 } }",
            "Small { plan: Some(Pro) }",
            "h",
        ]
    );
    for (body, error) in [
        (
            "struct C = acct.Account pick(id, hash)",
            "2:34: 'hash' is a private field of 'acct.Account', hidden outside its package \"acct\"",
        ),
        (
            "struct C = acct.Account omit(id)",
            "2:1: 'C' would keep 'hash', a private field of 'acct.Account', hidden outside its package \"acct\"; leave it out with `omit(hash)`",
        ),
        ("struct C = acct.Account partial", "'C' would keep 'hash'"),
        (
            "struct C = acct.Admin pick(id)",
            "2:17: 'acct.Admin' is opaque: its fields are hidden outside its package \"acct\", so no struct can be derived from it there",
        ),
        (
            "struct C = acct.Hidden pick(x)",
            "'acct.Hidden' is not a struct of this program or of a package it imports, so 'C' cannot be derived from it ('Hidden' is not `pub` in the package \"acct\")",
        ),
        (
            "fn f(m: acct.Mine) -> String = m.hash",
            "field 'hash' of 'acct.Mine' is private outside its package \"acct\"",
        ),
        (
            "fn f() -> acct.Mine = acct.Mine { id: 1, hash: \"x\" }",
            "its field 'hash' is private",
        ),
    ] {
        write(
            "main.ayu",
            &format!("import \"acct\"\n{body}\npub fn main() {{}}\n"),
        );
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `struct OrderLine = Order pick(id, total) + User pick(id as user_id)`:
/// the flat row of a join, its fields part by part, and `from` taking one
/// value of each part.
#[test]
fn derived_structs_join_several_parts() {
    let src = r#"
import "std/json"

struct Order derives Show { id: Int, total: Int, user_id: Int, note: Option[String] }

struct User derives Json {
  id: Int
  @json(name: "mail", omit_none)
  email: Option[PII[String]]
  @json(name: "n")
  name: String
}

struct Shop { id: Int, city: String }

struct OrderLine = Order pick(id, total) + User pick(email) derives Show
struct Named = Order pick(id, total) + User pick(id as buyer, email as contact, name) derives Json, Show
struct Row = Order omit(note) + User pick(id as uid, name) derives Eq, Show
struct Three = Order pick(id) + User pick(name) + Shop pick(id as shop_id, city) derives Show
struct Patch = Order pick(total) + User pick(name) partial derives FromJson, Show
struct Twice = Order pick(id) + Order pick(id as again) derives Show
@json(names: "camelCase")
struct Cased = Order pick(user_id) + User pick(email as contact_mail) derives Json
struct Narrow = Three pick(name, city) derives Show

struct Paged[T] { items: List[T], total: Int }
struct Page[T] = Paged[T] pick(items) + User pick(name) derives Show

pub fn main() with Stdio {
  let o = Order { id: 1, total: 30, user_id: 9, note: None }
  let u = User { id: 9, email: Some(PII.new("a@x.example")), name: "ayu" }
  let s = Shop { id: 4, city: "Gifu" }
  print("${OrderLine.from(o, u)}")
  print("${Named.from(o, u)}")
  print(json.write(json.exposed(Named.from(o, u))))
  print(json.write(json.exposed(Named.from(o, User { id: 9, email: None, name: "x" }))))
  print("${Row.from(o, u)} ${Row.from(o, u) == Row { id: 1, total: 30, user_id: 9, uid: 9, name: "ayu" }}")
  print("${Three.from(o, u, s)}")
  print("${Narrow.from(Three.from(o, u, s))}")
  print("${Patch.from(o, u)}")
  let p: Result[Patch, json.Error] = json.read("{\"n\": \"b\"}")
  print("${p}")
  print("${Twice.from(o, o)}")
  print(json.write(json.exposed(Cased.from(o, u))))
  print("${Page.from(Paged { items: [1, 2].to_list(), total: 2 }, u)}")
}
"#;
    assert_eq!(
        lines(src),
        [
            "OrderLine { id: 1, total: 30, email: Some(***) }",
            r#"Named { id: 1, total: 30, buyer: 9, contact: Some(***), name: "ayu" }"#,
            r#"{"id":1,"total":30,"buyer":9,"contact":"a@x.example","n":"ayu"}"#,
            r#"{"id":1,"total":30,"buyer":9,"n":"x"}"#,
            r#"Row { id: 1, total: 30, user_id: 9, uid: 9, name: "ayu" } true"#,
            r#"Three { id: 1, name: "ayu", shop_id: 4, city: "Gifu" }"#,
            r#"Narrow { name: "ayu", city: "Gifu" }"#,
            r#"Patch { total: Some(30), name: Some("ayu") }"#,
            r#"Ok(Patch { total: None, name: Some("b") })"#,
            "Twice { id: 1, again: 1 }",
            r#"{"userId":9,"contactMail":"a@x.example"}"#,
            r#"Page { items: [1, 2], name: "ayu" }"#,
        ]
    );
    // With several parts, `from` takes one value of each, in order.
    let e = compile_err(
        "struct O { id: Int }\nstruct U { uid: Int }\nstruct L = O + U\nfn f(o: O) -> L = L.from(o)\npub fn main() {}",
    );
    assert!(
        e.contains("'from' takes 2 argument(s), but 1 were given"),
        "{e}"
    );
    let e = compile_err(
        "struct O { id: Int }\nstruct U { uid: Int }\nstruct L = O + U\nfn f(o: O, u: U) -> L = L.from(u, o)\npub fn main() {}",
    );
    assert!(
        e.contains("4:32: type mismatch: expected O, found U"),
        "{e}"
    );
    // `as` is a name elsewhere.
    assert_eq!(
        call("pub fn f(as: Int) -> Int = as + 1", "f", &[1]),
        Some(2)
    );
}

/// Each error of a derived struct of several parts, where it points.
#[test]
fn derived_structs_of_several_parts_report_what_they_cannot_join() {
    let types = "struct O { id: Int, total: Int }\nstruct U { id: Int, name: String }\n";
    for (src, error) in [
        (
            "struct A = O + U\n",
            "3:16: 'A' would have two fields named 'id': 'O.id' and 'U.id'; rename one with `pick(id as ...)`",
        ),
        (
            "struct A = O pick(id) + U pick(name, id)\n",
            "3:38: 'A' would have two fields named 'id': 'O.id' and 'U.id'; rename one with `pick(id as ...)`",
        ),
        (
            "struct A = U pick(id as name, name)\n",
            "3:31: 'A' would have two fields named 'name': 'U.id' and 'U.name'; rename one with `pick(name as ...)`",
        ),
        (
            "struct A = O omit(id) + U pick(id as total)\n",
            "3:32: 'A' would have two fields named 'total': 'O.total' and 'U.id'",
        ),
        (
            "struct A = O + U omit(id, name)\n",
            "3:16: 'A' would keep no field of 'U': each part of a derived struct keeps at least one",
        ),
        (
            "struct A = O + Nope\n",
            "3:16: 'Nope' is not a struct of this program or of a package it imports, so 'A' cannot be derived from it",
        ),
        (
            "enum E { X }\nstruct A = O + E\n",
            "4:16: 'E' is an enum: a struct is derived only from a struct",
        ),
        (
            "struct A = O + U pick(nope as x)\n",
            "3:23: 'U' has no field 'nope'",
        ),
        (
            "struct P[T] { x: T }\nstruct A = O + P\n",
            "4:16: type 'P' takes 1 type argument(s), but 0 were given",
        ),
        (
            "struct A = O + B pick(id)\nstruct B = A pick(id)\n",
            "3:1: 'A' is derived from itself: A = B = A",
        ),
        (
            "struct A = O pick(id) + A pick(id as x)\n",
            "3:1: 'A' is derived from itself: A = A",
        ),
        (
            "struct A = O omit(id as x)\n",
            "3:22: a field is renamed only in `pick(...)`: `pick(x as y)`",
        ),
        (
            "struct A = O pick(id as id)\n",
            "3:25: 'id' is renamed to itself",
        ),
        (
            "struct A = O pick(id as)\n",
            "3:24: expected the field's new name",
        ),
        (
            "struct A = O pick(id as X)\n",
            "3:25: expected the field's new name",
        ),
        (
            "struct A = O pick(id as x, id)\n",
            "3:28: 'id' is named twice",
        ),
        (
            "struct A = O partial + U\n",
            "3:22: expected `derives` or a new line",
        ),
        (
            "struct A = O + U pick(name) x\n",
            "3:29: expected `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = O + U x\n",
            "3:18: expected `omit(...)`, `pick(...)`, `+`, `partial`, `derives` or a new line",
        ),
        (
            "struct A = O +\n",
            "4:1: expected the struct to derive from",
        ),
        (
            "struct A = O + pick(id)\n",
            "3:16: expected the struct to derive from",
        ),
        ("struct A = O pick(id)\n  + U pick(name)\n", "4:3: expected"),
        (
            "struct A = O pick(id) + U pick(name)\nimpl A { fn from(o: O) -> A = A { id: o.id, name: \"\" } }\nfn f(o: O, u: U) -> A = A.from(o, u)\n",
            "5:26: 'from' takes 1 argument(s), but 2 were given",
        ),
    ] {
        let e = compile_err(&format!("{types}{src}pub fn main() {{}}"));
        assert!(e.contains(error), "{src}: {e}");
    }
}

/// Parts from another package follow the rules of one part each: no
/// private field, nothing of an opaque struct, and their types as that
/// package names them.
#[test]
fn derived_structs_join_parts_of_other_packages() {
    let root = std::env::temp_dir().join(format!("ayu-derived-joins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("ayu.toml", "");
    write(
        "acct/acct.ayu",
        "pub enum Plan derives Show { Free, Pro }\n\
         pub struct Account { id: Int, plan: Plan, private hash: String }\n\
         pub opaque struct Admin { id: Int }\n\
         pub struct Pair = Account pick(id, hash as secret) + Account pick(plan) derives Show\n\
         pub fn account() -> Account = Account { id: 7, plan: Pro, hash: \"h\" }\n\
         pub fn pair() -> Pair = Pair.from(account(), account())\n",
    );
    write(
        "main.ayu",
        "import \"acct\"\nenum Plan { Mine }\nstruct Order { id: Int, total: Int }\n\
         struct Line = Order + acct.Account pick(id as account_id, plan) derives Show\n\
         pub fn main() with Stdio {\n  print(\"${Line.from(Order { id: 1, total: 2 }, acct.account())}\")\n  print(\"${acct.pair()}\")\n}\n",
    );
    let program = load(&root.join("main.ayu"), ayu::Mode::Build).unwrap();
    let out: Vec<String> = run(&ayu::generate(&program), "main", &[], false)
        .unwrap()
        .1
        .output
        .iter()
        .map(|v| v.to_string())
        .collect();
    assert_eq!(
        out,
        [
            "Line { id: 1, total: 2, account_id: 7, plan: Pro }",
            r#"Pair { id: 7, secret: "h", plan: Pro }"#,
        ]
    );
    for (body, error) in [
        (
            "struct O { id: Int }\nstruct C = O + acct.Account pick(hash as h)",
            "3:34: 'hash' is a private field of 'acct.Account', hidden outside its package \"acct\"",
        ),
        (
            "struct O { x: Int }\nstruct C = O + acct.Account",
            "3:1: 'C' would keep 'hash', a private field of 'acct.Account', hidden outside its package \"acct\"; leave it out with `omit(hash)`",
        ),
        (
            "struct O { x: Int }\nstruct C = O + acct.Admin",
            "3:21: 'acct.Admin' is opaque",
        ),
        (
            "fn f(p: acct.Pair) -> String = p.secret",
            "field 'secret' of 'acct.Pair' is private outside its package \"acct\"",
        ),
    ] {
        write(
            "main.ayu",
            &format!("import \"acct\"\n{body}\npub fn main() {{}}\n"),
        );
        let Err(e) = load(&root.join("main.ayu"), ayu::Mode::Build) else {
            panic!("{body}: expected an error")
        };
        assert!(e.contains(error), "{body}: {e}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The flat row of a join read into a derived struct of several parts, by
/// `std/db` against a real Postgres (`AYU_DB_TEST_URL`), and compared with
/// the statement by `ayu check --db`, which sees an ordinary struct.
#[test]
fn std_db_reads_a_join_into_a_derived_struct_of_several_parts() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    let types = "import \"std/db\"\nimport \"std/json\"\n\n\
        struct Order { id: Int, total: Int, user_id: Int }\n\
        struct User { id: Int, email: PII[String], plan: String }\n\
        struct OrderRow = Order pick(id, total) + User pick(id as buyer, email) derives Row, Show\n\n";
    let join = "select o.id, o.total, u.id as buyer, u.email from ayu_join_orders o join ayu_join_users u on u.id = o.user_id";
    let src = format!(
        "{types}fn go() -> Result[Array[OrderRow], db.Error] with Db {{\n\
         \x20 let pool = db.pool(Secret.new(\"{url}\")).open()?\n\
         \x20 let _ = pool.run(t\"drop table if exists ayu_join_orders\")?\n\
         \x20 let _ = pool.run(t\"drop table if exists ayu_join_users\")?\n\
         \x20 let _ = pool.run(t\"create table ayu_join_users (id bigint primary key, email text not null, plan text not null)\")?\n\
         \x20 let _ = pool.run(t\"create table ayu_join_orders (id bigint primary key, total bigint not null, user_id bigint not null references ayu_join_users)\")?\n\
         \x20 let _ = pool.run(t\"insert into ayu_join_users values (7, 'a@x.example', 'pro')\")?\n\
         \x20 let _ = pool.run(t\"insert into ayu_join_orders values (1, 30, 7), (2, 45, 7)\")?\n\
         \x20 let rows: Array[OrderRow] = pool.rows(t\"{join} order by o.id\")?\n\
         \x20 Ok(rows)\n}}\n\n\
         pub fn main() with Db, Stdio {{\n  print(\"${{go()}}\")\n}}\n"
    );
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            "Ok([OrderRow { id: 1, total: 30, buyer: 7, email: *** }, OrderRow { id: 2, total: 45, buyer: 7, email: *** }])"
        ]
    );
    let dir = std::env::temp_dir().join(format!("ayu-db-join-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let check = |name: &str, body: &str| {
        let file = dir.join(name);
        std::fs::write(
            &file,
            format!(
                "{types}fn go(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db {{\n{body}  Ok(())\n}}\n\npub fn main() {{}}\n"
            ),
        )
        .unwrap();
        ayu_cli(&["check", file.to_str().unwrap(), "--db", &url])
    };
    let (ok, out, err) = check(
        "fits.ayu",
        &format!("  let a: Array[OrderRow] = pool.rows(t\"{join}\")?\n"),
    );
    assert!(ok, "{out}{err}");
    assert!(
        out.contains("1 statement(s) checked against the database"),
        "{out}"
    );
    let (ok, _, err) = check(
        "refused.ayu",
        "  let a: Array[OrderRow] = pool.rows(t\"select o.id, o.total, u.id, u.email from ayu_join_orders o join ayu_join_users u on u.id = o.user_id\")?\n",
    );
    assert!(!ok && err.contains("two columns are named `id`"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
    let src = format!(
        "fn go() -> Result[Int, db.Error] with Db {{\n  let pool = db.pool(Secret.new(\"{url}\")).open()?\n  let _ = pool.run(t\"drop table ayu_join_orders\")?\n  pool.run(t\"drop table ayu_join_users\")\n}}\npub fn main() with Db, Stdio {{ print(\"${{go()}}\") }}\n"
    );
    assert_eq!(
        printed(&format!("import \"std/db\"\n{src}"))[0].to_string(),
        "Ok(0)"
    );
}

/// The reason struct patterns name every field: a derived struct gains a
/// field when its source does, and the code that takes it apart must then
/// say what to do with it.
#[test]
fn struct_patterns_of_derived_structs() {
    let program = |customer: &str| {
        format!(
            r#"
struct Customer {{
{customer}
}}

struct Patch = Customer omit(id) partial

fn set(column: String, value: Option[String]) -> List[String] = match value {{
  Some(v) => ["${{column}} = ${{v}}"].to_list(),
  None => [].to_list(),
}}

fn changes(patch: Patch) -> List[String] {{
  let Patch {{ plan, email }} = patch
  set("email", email).fold(set("plan", plan), fn(all: List[String], s: String) -> List[String] {{ all.append(s) }})
}}

pub fn main() with Stdio {{
  print("${{changes(Patch {{ plan: Some("pro"), email: None }})}}")
}}
"#
        )
    };
    let before = "  id: Int\n  plan: String\n  email: String";
    assert_eq!(lines(&program(before)), [r#"["plan = pro"]"#]);
    let after = "  id: Int\n  plan: String\n  email: String\n  phone: String";
    let e = compile_err(&program(after));
    assert!(
        e.contains("this pattern for 'Patch' does not name its field 'phone': a struct pattern names every field; write `phone: _` for one left out on purpose"),
        "{e}"
    );
}
