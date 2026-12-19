//! `x/querybuilder`: what its types refuse, and its statements run by a real
//! Postgres. What it writes is tested beside it, in its `main.ayu`.

use std::path::PathBuf;
use std::process::Command;

/// A program that imports the package, in a directory of its own.
struct Program(PathBuf);

impl Program {
    fn new(name: &str, main: &str) -> Program {
        let dir = std::env::temp_dir().join(format!("ayu-qb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("qb")).unwrap();
        std::fs::copy("x/querybuilder/qb/qb.ayu", dir.join("qb/qb.ayu")).unwrap();
        std::fs::write(dir.join("ayu.toml"), "").unwrap();
        std::fs::write(dir.join("main.ayu"), main).unwrap();
        Program(dir)
    }
    /// What `ayu <command>` says of it: whether it ended well, and both outputs.
    fn ayu(&self, command: &str) -> (bool, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg(command)
            .arg(self.0.join("main.ayu"))
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TABLES: &str = r#"import "qb"
import "std/db"
import "std/json"

@database("billing")
struct Billing derives Database {}

@table("ayu_qb_orders")
struct Order derives Table, Row { id: Int, customer_id: Int, total: Int, note: Option[String] }

@table("ayu_qb_customers")
struct Customer derives Table, Row { id: Int, email: PII[String], plan: String }

@table("invoices", in: Billing)
struct Invoice derives Table, Row { id: Int }

struct Line = Order pick(id, total) + Customer pick(email) derives Row
struct Ordered = Order pick(total) partial
struct Activity = Customer pick(id) + Ordered derives Row
"#;

fn program(body: &str) -> String {
    format!("{}\n{body}", TABLES)
}

/// Each mistake is refused where it is, and the same program without it is not.
#[test]
fn mistakes_do_not_compile() {
    let lines = |rest: &str| {
        program(&format!(
            "fn f(pool: db.Pool[db.Main]) -> Result[Array[Line], db.Error] with Db =\n  qb.select().from(Order.table()){rest}.rows(pool)\npub fn main() {{}}\n"
        ))
    };
    let changes = |change: &str| {
        program(&format!(
            "fn f(pool: db.Pool[db.Main]) -> Result[Int, db.Error] with Db =\n  {change}.run(pool)\npub fn main() {{}}\n"
        ))
    };
    let join = ".join(Customer.table(), fn(o, c) { o.customer_id.same(c.id) })";
    let fits = [
        lines(&format!("{join}.where(fn((o, _)) {{ o.total.gt(1) }})")),
        changes(
            "qb.update(Order.table()).set(fn(o) { [o.total.to(1)] }).where(fn(o) { o.id.eq(1) })",
        ),
        changes("qb.update(Order.table()).set(fn(o) { [o.total.to(1)] }).every_row()"),
        changes("qb.delete(Order.table()).every_row()"),
    ];
    for (i, src) in fits.iter().enumerate() {
        let (ok, _, err) = Program::new(&format!("fits{i}"), src).ayu("check");
        assert!(ok, "{src}\n{err}");
    }
    let refused = [
        (
            "a forgotten join",
            lines(""),
            "type Line does not implement trait 'std/db.RowOf[OrderColumns]'",
        ),
        (
            "a left join whose nulls the struct has no place for",
            lines(&join.replace(".join", ".left_join")),
            "type Line does not implement trait 'std/db.RowOf[(OrderColumns, std/db.Left[CustomerColumns])]'",
        ),
        (
            "a join on columns of two types",
            lines(".join(Customer.table(), fn(o, c) { o.customer_id.same(c.plan) })"),
            "type mismatch: expected std/db.Expr[Int], found std/db.Expr[String]",
        ),
        (
            "a column the table does not have",
            lines(&format!("{join}.where(fn((o, _)) {{ o.totl.gt(1) }})")),
            "struct 'OrderColumns' has no field 'totl'",
        ),
        (
            "a value of another type",
            lines(&format!("{join}.where(fn((o, _)) {{ o.total.gt(\"1\") }})")),
            "type mismatch: expected Int, found String",
        ),
        (
            "a table of another database",
            lines(".join(Invoice.table(), fn(o, i) { o.id.same(i.id) })"),
            "type mismatch",
        ),
        (
            "an update of no rows said",
            changes("qb.update(Order.table()).set(fn(o) { [o.total.to(1)] })"),
            "has no method 'run'",
        ),
        (
            "a delete of no rows said",
            changes("qb.delete(Order.table())"),
            "has no method 'run'",
        ),
        (
            "a column set to a value of another type",
            changes("qb.insert(Order.table()).values(fn(o) { [o.total.to(\"1\")] })"),
            "type mismatch: expected Int, found String",
        ),
        (
            "a pool of another database",
            program(
                "fn f(pool: db.Pool[Billing]) -> Result[Int, db.Error] with Db = qb.delete(Order.table()).every_row().run(pool)\npub fn main() {}\n",
            ),
            "qb.Connection[std/db.Main]",
        ),
    ];
    for (i, (what, src, error)) in refused.iter().enumerate() {
        let (ok, _, err) = Program::new(&format!("refused{i}"), src).ayu("check");
        assert!(!ok && err.contains(error), "{what}: {err}");
    }
}

/// Every kind of statement, when `AYU_DB_TEST_URL` names a Postgres.
#[test]
fn statements_run_by_postgres() {
    // It is built without a database too, so a machine that has none still
    // finds a program that does not compile.
    let url = std::env::var("AYU_DB_TEST_URL").ok();
    let main = program(&RUN.replace("<url>", url.as_deref().unwrap_or("postgres://none")));
    let program = Program::new("run", &main);
    let (ok, _, err) = program.ayu("check");
    assert!(ok, "{err}");
    if url.is_none() {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    }
    let (ok, out, err) = program.ayu("run");
    assert!(ok, "{out}{err}");
    let said: Vec<&str> = out.lines().collect();
    assert_eq!(
        said,
        [
            "inserted [1, 2, 3]",
            "orders 4, none 0",
            "lines 3:40 2:20 1:10",
            "page 2:20, of 3",
            "idle [3]",
            "plans pro=3/70 free=1/5",
            "distinct 2",
            "null [1, 3, 4], not null [2]",
            "among [1, 3], [], contains [2], not a pattern []",
            "email [1]",
            "search [3, 2]",
            "updated 1, nothing 0, returned pro",
            "in a transaction 0",
            "undone true, after it 4",
            "deleted [4], left 3",
            "every row 3",
            "missing a required column: true",
        ],
        "{err}"
    );
}

const RUN: &str = r#"struct PerPlan derives Row { plan: String, orders: Int, total: Option[Int] }
impl db.RowOf[(OrderColumns, CustomerColumns)] for PerPlan {
  fn columns(_of: Option[PerPlan], from: (OrderColumns, CustomerColumns)) -> Array[db.Sql] =
    [from.1.plan.named("plan"), qb.count().named("orders"), qb.sum(from.0.total).named("total")]
}
struct Plan = Customer pick(plan) derives Row

fn ids(pool: db.Pool[db.Main], f: fn(OrderColumns) -> db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db {
  let found: Array[Order] = qb.select().from(Order.table()).where(f).order_by(fn(o) { o.id.asc() }).rows(pool)?
  Ok(found.map(fn(o: Order) -> Int { o.id }))
}

fn lines() -> qb.Query[db.Main, Line, (OrderColumns, CustomerColumns)] =
  qb.select().from(Order.table()).join(Customer.table(), fn(o, c) { o.customer_id.same(c.id) }).where(fn((_, c)) { c.plan.eq("pro") })

fn each(rows: Array[Line]) -> String = rows.map(fn(l: Line) -> String { "${l.id}:${l.total}" }).join(" ")

fn go() -> Result[(), db.Error] with Db, Stdio {
  let pool = db.pool(Secret.new("<url>")).open()?
  let _ = pool.run(t"drop table if exists ayu_qb_orders")?
  let _ = pool.run(t"drop table if exists ayu_qb_customers")?
  let _ = pool.run(t"create table ayu_qb_customers (id bigint generated always as identity primary key, email text not null, plan text not null default 'free')")?
  let _ = pool.run(t"create table ayu_qb_orders (id bigint generated always as identity primary key, customer_id bigint not null references ayu_qb_customers, total bigint not null, note text)")?

  let people = [("Ann@example.com", Some("pro")), ("bo@example.com", None), ("cy@example.com", None)]
  let made: Array[Customer] = qb.insert(Customer.table()).each(people, fn(c, (email, plan)) {
    match plan {
      Some(p) => [c.email.to(PII.new(email)), c.plan.to(p)]
      None => [c.email.to(PII.new(email))]
    }
  }).rows(pool)?
  print("inserted ${made.map(fn(c: Customer) -> Int { c.id })}")
  let totals = [(1, 10, None), (1, 20, Some("50% off")), (1, 40, None), (2, 5, None)]
  let n = qb.insert(Order.table()).each(totals, fn(o, (who, total, note)) { [o.customer_id.to(who), o.total.to(total), o.note.to(note)] }).run(pool)?
  let no_one: Array[Int] = []
  let none = qb.insert(Order.table()).each(no_one, fn(o, t) { [o.total.to(t)] }).run(pool)?
  print("orders ${n}, none ${none}")

  let pro = lines().order_by(fn((o, _)) { o.total.desc() })
  print("lines ${each(pro.rows(pool)?)}")
  print("page ${each(pro.limit(1).offset(1).rows(pool)?)}, of ${pro.limit(1).offset(1).total(pool)?}")
  let idle: Array[Activity] = qb.select().from(Customer.table()).left_join(Order.table(), fn(c, o) { o.customer_id.same(c.id) }).where(fn((_, o)) { o.of.id.is_null() }).rows(pool)?
  print("idle ${idle.filter(fn(a: Activity) -> Bool { a.total.is_none() }).map(fn(a: Activity) -> Int { a.id })}")
  let plans: Array[PerPlan] = qb.select().from(Order.table()).join(Customer.table(), fn(o, c) { o.customer_id.same(c.id) })
    .group_by(fn((_, c)) { c.plan }).having(fn(_) { qb.count().ge(1) }).order_by(fn(_) { qb.count().desc() }).rows(pool)?
  print("plans ${plans.map(fn(p: PerPlan) -> String { "${p.plan}=${p.orders}/${p.total.unwrap_or(0)}" }).join(" ")}")
  let each_plan: Array[Plan] = qb.select().from(Customer.table()).distinct().rows(pool)?
  print("distinct ${each_plan.filter(fn(p: Plan) -> Bool { p.plan != "" }).len()}")

  print("null ${ids(pool, fn(o) { o.note.eq(None) })?}, not null ${ids(pool, fn(o) { o.note.ne(None) })?}")
  print("among ${ids(pool, fn(o) { o.id.among([1, 3]) })?}, ${ids(pool, fn(o) { o.id.among([]) })?}, contains ${ids(pool, fn(o) { o.note.contains("50%") })?}, not a pattern ${ids(pool, fn(o) { o.note.contains("5%f") })?}")
  let ann: Array[Customer] = qb.select().from(Customer.table()).where(fn(c) { c.email.lower().starts_with("ann@") }).rows(pool)?
  print("email ${ann.map(fn(c: Customer) -> Int { c.id })}")
  let asked: Result[qb.Search, json.Error] = json.read("{\"filter\": {\"any\": [{\"field\": \"total\", \"op\": \"gt\", \"value\": 30}, {\"field\": \"note\", \"op\": \"contains\", \"value\": \"OFF\"}, {\"field\": \"total\", \"op\": \"in\", \"value\": [5]}]}, \"sort\": [{\"field\": \"total\", \"desc\": true}]}")
  match asked {
    Ok(search) => match lines().search(search, fn((o, _)) { [qb.field("total", o.total), qb.text_field("note", o.note)] }) {
      Ok(q) => print("search ${q.rows(pool)?.map(fn(l: Line) -> Int { l.id })}")
      Err(e) => print("${e}")
    }
    Err(e) => print("${e}")
  }

  let up = qb.update(Customer.table()).set(fn(c) { [c.plan.to("pro")] }).where(fn(c) { c.id.eq(2) })
  let changed = up.run(pool)?
  let nothing = qb.update(Customer.table()).set(fn(_) { [] }).every_row().run(pool)?
  let after: Array[Customer] = up.rows(pool)?
  print("updated ${changed}, nothing ${nothing}, returned ${after.map(fn(c: Customer) -> String { c.plan }).join(",")}")
  let undone: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] with Db, Stdio {
    let _ = qb.delete(Order.table()).every_row().run(tx)?
    let left: Array[Order] = qb.select().from(Order.table()).rows(tx)?
    // It fails, so the rows come back.
    print("in a transaction ${left.len()}")
    tx.one(t"select id from ayu_qb_orders")
  })
  print("undone ${undone.is_err()}, after it ${ids(pool, fn(o) { o.id.gt(0) })?.len()}")

  let gone: Array[Order] = qb.delete(Order.table()).where(fn(o) { o.total.lt(10) }).rows(pool)?
  print("deleted ${gone.map(fn(o: Order) -> Int { o.id })}, left ${ids(pool, fn(o) { o.id.gt(0) })?.len()}")
  print("every row ${qb.delete(Order.table()).every_row().run(pool)?}")
  let missing = qb.insert(Order.table()).values(fn(o) { [o.total.to(1)] }).run(pool)
  print("missing a required column: ${missing.is_err()}")
  let _ = pool.run(t"drop table ayu_qb_orders")?
  let _ = pool.run(t"drop table ayu_qb_customers")?
  Ok(())
}

pub fn main() with Db, Stdio = match go() {
  Ok(_) => {}
  Err(e) => print("${e}")
}
"#;
