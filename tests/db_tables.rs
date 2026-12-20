//! `derives Table` and `derives Row` (std/db, SPEC §13.6): what they write,
//! and what the compiler refuses. What a row is read as is run by the example
//! in std/db's own documentation.

mod common;

/// Three tables, one of another database, and rows picked from them.
const TABLES: &str = r#"import "std/db"

@database("billing")
struct Billing derives Database {}

@table("sales.orders")
struct Order derives Table, Row { id: Int, customer_id: Int, total: Int }

@table("customers")
struct Customer derives Table, Row { id: Int, email: PII[String], plan: String }

@table("events", in: Billing)
struct Event derives Table { id: Int }

struct Plain { note: String }

struct Line = Order pick(id, total) + Customer pick(email as who) derives Row
struct Maybe = Customer pick(email) partial
struct Wide = Order pick(id) + Maybe derives Row
struct Deep = Line pick(who) derives Row
struct Three = Order pick(id) + Customer pick(plan) + Order pick(total as other) derives Row
struct Mixed = Order pick(id) + Plain derives Row

fn readable[T: db.Row](row: Option[T]) -> Int = 1
fn joined[D, A, B](a: db.Table[D, A], b: db.Table[D, B]) -> Int = 1
fn none[T]() -> Option[T] = None
"#;

fn error(program: &str) -> Option<String> {
    ayu::check(program).err().map(|e| e.to_string())
}

fn compiles(body: &str) {
    assert_eq!(error(&format!("{TABLES}{body}\n")), None, "{body}");
}

fn refused(program: &str, what: &str) {
    let got = error(program).unwrap_or_else(|| panic!("compiled: {program}"));
    assert!(got.contains(what), "expected {what:?} in:\n{got}");
}

/// What a `select` takes for each row, given the tables its fields come from.
#[test]
fn a_row_takes_the_columns_of_its_own_tables() {
    for (row, columns) in [
        ("Order", "o: OrderColumns"),
        ("Line", "o: OrderColumns, c: CustomerColumns"),
        // What a left join gives is said by the fields, which are `Option`s.
        ("Wide", "o: OrderColumns, c: CustomerColumns"),
        // Through another picked struct, and only of the table it keeps.
        ("Deep", "c: CustomerColumns"),
        (
            "Three",
            "o: OrderColumns, c: CustomerColumns, p: OrderColumns",
        ),
        // A field that is of no table: each is said.
        ("Mixed", "id: db.Expr[Int], note: db.Expr[String]"),
    ] {
        let given: Vec<&str> = columns
            .split(", ")
            .map(|p| p.split_once(':').unwrap().0)
            .collect();
        let given = match row {
            "Mixed" => "id: id, note: note".to_string(),
            _ => given.join(", "),
        };
        compiles(&format!(
            "fn f({columns}) -> db.Selected[{row}] = {row}.columns({given})"
        ));
    }
}

#[test]
fn a_row_is_not_made_of_other_tables() {
    let refused = |call: &str, row: &str, what: &str| {
        refused(
            &format!(
                "{TABLES}fn f(o: OrderColumns, c: CustomerColumns) -> db.Selected[{row}] = {call}\n"
            ),
            what,
        );
    };
    refused("Line.columns(o)", "Line", "takes 2 argument(s)");
    refused(
        "Line.columns(c, o)",
        "Line",
        "expected OrderColumns, found CustomerColumns",
    );
    refused("Mixed.columns(id: o.id)", "Mixed", "`note:` is required");
    refused(
        "Mixed.columns(id: o.id, note: o.id)",
        "Mixed",
        "expected std/db.Expr[String], found std/db.Expr[Int]",
    );
    refused(
        "Order.columns(o)",
        "Line",
        "expected std/db.Selected[Line], found std/db.Selected[Order]",
    );
    // It can still be read, whatever statement gives it.
    compiles("fn f() -> Int {\n  let row: Option[Mixed] = none()\n  readable(row)\n}");
}

/// `Order.as("o")` is the columns, and says the table, of its database.
#[test]
fn a_table_in_a_statement_is_of_its_database() {
    compiles(
        "fn from[D, C: db.Source[D]](_pool: Option[db.Pool[D]], table: C) -> db.Sql = table.source()\nfn f(pool: Option[db.Pool[db.Main]], billing: Option[db.Pool[Billing]]) -> Array[db.Sql] = [from(pool, Order.as(\"o\")), from(billing, Event.as(\"e\"))]",
    );
    refused(
        &format!(
            "{TABLES}fn from[D, C: db.Source[D]](_pool: Option[db.Pool[D]], table: C) -> db.Sql = table.source()\nfn f(pool: Option[db.Pool[db.Main]]) -> db.Sql = from(pool, Event.as(\"e\"))\n"
        ),
        "type EventColumns does not implement trait 'std/db.Source[std/db.Main]'",
    );
}

/// A row's struct has columns of its own, for a query that is a table of another: of
/// the database of that query. A table's struct has the ones it had.
#[test]
fn a_rows_struct_is_a_table_of_the_query_it_is_of() {
    let program = |body: &str| {
        format!(
            "{TABLES}struct Sum derives Row {{ plan: String, n: Option[Int] }}\nfn named[D, C, T: db.AsTable[D, C]](_of: Option[db.Pool[D]], _row: Option[T], q: db.Sql) -> C = T.as_table(None, db.queried(q, \"s\"))\nfn from[D, C: db.Source[D]](_pool: Option[db.Pool[D]], table: C) -> db.Sql = table.source()\n{body}\n"
        )
    };
    let main = "pool: Option[db.Pool[db.Main]], billing: Option[db.Pool[Billing]], sum: Option[Sum], order: Option[Order], event: Option[Event]";
    for body in [
        format!("fn f({main}) -> SumColumns[db.Main] = named(pool, sum, t\"\")"),
        format!("fn f({main}) -> SumColumns[Billing] = named(billing, sum, t\"\")"),
        format!("fn f({main}) -> db.Expr[Option[Int]] = named(pool, sum, t\"\").n"),
        format!("fn f({main}) -> OrderColumns = named(pool, order, t\"\")"),
        format!("fn f({main}) -> db.Sql = from(billing, named(billing, sum, t\"\"))"),
    ] {
        let source = program(&body);
        assert_eq!(
            ayu::check(&source).err().map(|e| e.to_string()),
            None,
            "{body}"
        );
    }
    refused(
        &program(&format!(
            "fn f({main}) -> db.Sql = from(pool, named(billing, sum, t\"\"))"
        )),
        "type SumColumns[Billing] does not implement trait 'std/db.Source[std/db.Main]'",
    );
    refused(
        "import \"std/db\"\n\nstruct AColumns { x: Int }\nstruct A derives Row { id: Int }\n",
        "'AColumns'",
    );
}

#[test]
fn a_column_has_its_fields_type() {
    compiles("fn f(c: CustomerColumns) -> db.Expr[PII[String]] = c.email");
    refused(
        &format!("{TABLES}fn f(c: CustomerColumns) -> db.Expr[String] = c.email\n"),
        "expected",
    );
    refused(
        &format!("{TABLES}fn f(c: CustomerColumns) -> db.Expr[String] = c.emial\n"),
        "no field 'emial'",
    );
}

#[test]
fn tables_of_two_databases_are_not_of_one() {
    compiles("fn f() -> Int = joined(Order.table(), Customer.table())");
    refused(
        &format!("{TABLES}fn f() -> Int = joined(Order.table(), Event.table())\n"),
        "expected std/db.Table[std/db.Main, _], found std/db.Table[Billing, EventColumns]",
    );
}

#[test]
fn what_is_written_wrong_says_so() {
    for (body, what) in [
        (
            "struct A derives Table { id: Int }",
            "'A' derives Table and does not say which: add `@table(\"...\")` before it",
        ),
        (
            "@table(\"a\")\nstruct A { id: Int }",
            "`@table` goes before a struct that derives Table",
        ),
        (
            "struct A {\n  @table(\"a\")\n  id: Int\n}",
            "`@table` goes before a struct that derives Table",
        ),
        (
            "@table(\"a\")\nfn f() {}",
            "`@table` goes before a struct that derives Table",
        ),
        (
            "@table(\"a\")\nenum A { B }",
            "`@table` goes before a struct that derives Table",
        ),
        (
            "@table(\"a\")\n@table(\"b\")\nstruct A derives Table { id: Int }",
            "a struct is one table: `@table` is given twice",
        ),
        (
            "@table(\"\")\nstruct A derives Table { id: Int }",
            "`@table` takes the table's name",
        ),
        (
            "@table(in: B)\nstruct A derives Table { id: Int }",
            "`@table` starts with the table's name",
        ),
        (
            "@table(\"a\", schema: \"s\")\nstruct A derives Table { id: Int }",
            "`@table` takes the table's name",
        ),
        (
            "@table(\"s..a\")\nstruct A derives Table { id: Int }",
            "`@table` takes the table's name",
        ),
        (
            "@table(\"a\", of: \"s\")\nstruct A derives Table { id: Int }",
            "`@table` takes the table's name as SQL has it, then `in`",
        ),
        (
            "@table(\"a\", in: \"s\")\nstruct A derives Table { id: Int }",
            "expected a type",
        ),
        (
            "@table(\"a\", in: Array[Int])\nstruct A derives Table { id: Int }",
            "`in` takes the type that marks the database",
        ),
        (
            "@table(\"a\", in: Nowhere)\nstruct A derives Table { id: Int }",
            "unknown type 'Nowhere'",
        ),
        (
            "struct B {}\n@table(\"a\", in: B)\nstruct A derives Table { id: Int }",
            "type B does not implement trait 'std/db.Database'",
        ),
        (
            "struct A {\n  @column(\"a\")\n  id: Int\n}",
            "`@column` is read by `derives Table` and `derives Row`, which 'A' does not have",
        ),
        (
            "@column(\"a\")\nfn f() {}",
            "`@column` goes before a field of a struct that derives Table or Row",
        ),
        (
            "@column(\"a\")\nstruct A derives Row { id: Int }",
            "`@column` goes before a field",
        ),
        (
            "struct A derives Row {\n  @column(\"\")\n  id: Int\n}",
            "`@column` takes the column's name alone",
        ),
        (
            "struct A derives Row {\n  @column(\"a\", of: 1)\n  id: Int\n}",
            "`@column` takes the column's name alone",
        ),
        (
            "struct A derives Row {\n  @column(\"a\")\n  @column(\"b\")\n  id: Int\n}",
            "a field is one column",
        ),
        (
            "struct A derives Row {\n  @column(\"b\")\n  a: Int\n  b: Int\n}",
            "the fields 'a' and 'b' are both the column \"b\"",
        ),
        (
            "struct B derives Database {}",
            "'B' derives Database and has no name: add `@database(\"...\")` before it",
        ),
        (
            "@database(\"b\")\nstruct B {}",
            "`@database` goes before a struct that derives Database",
        ),
        (
            "@database(\"b\")\nfn f() {}",
            "`@database` goes before a struct that derives Database",
        ),
        (
            "@database(\"b\")\nstruct B derives Database { x: Int }",
            "`Database` is derived for a struct without fields",
        ),
        (
            "enum B derives Database { C }",
            "`Database` is derived for a struct without fields",
        ),
        (
            "@database(\"b\")\n@database(\"c\")\nstruct B derives Database {}",
            "a database has one name",
        ),
        (
            "@database(\"Billing\")\nstruct B derives Database {}",
            "in small letters, digits and `_`",
        ),
        (
            "@database(\"b=c\")\nstruct B derives Database {}",
            "in small letters, digits and `_`",
        ),
        (
            "@database(\"\")\nstruct B derives Database {}",
            "`@database` takes the database's name alone",
        ),
        (
            "@database(\"b\", of: 1)\nstruct B derives Database {}",
            "`@database` takes the database's name alone",
        ),
        (
            "@database(\"b\")\nstruct B derives Database {}\n@database(\"b\")\nstruct C derives Database {}",
            "the databases 'B' and 'C' are both called \"b\"",
        ),
        (
            "@table(\"a\")\nstruct A[T] derives Table { id: T }",
            "`Table` is derived for a struct without type parameters",
        ),
        (
            "struct A[T] derives Row { id: T }",
            "`Row` is derived for a struct without type parameters",
        ),
        (
            "enum A derives Row { B }",
            "`Row` is derived for a struct, whose fields are the columns",
        ),
        (
            "struct AColumns { x: Int }\n@table(\"a\")\nstruct A derives Table { id: Int }",
            "'AColumns'",
        ),
        (
            "struct A derives Row { f: fn() -> Int }",
            "does not implement trait",
        ),
    ] {
        refused(&format!("import \"std/db\"\n\n{body}\n"), what);
    }
    for (before, name, fields) in [
        ("@table(\"a\")\n", "Table", "id: Int"),
        ("", "Row", "id: Int"),
        ("@database(\"a\")\n", "Database", ""),
    ] {
        refused(
            &format!("{before}struct A derives {name} {{ {fields} }}\n"),
            &format!("`{name}` is of the standard package: to derive it, add `import \"std/db\"`"),
        );
    }
}

/// A name with a quote, a backslash or a `$` is the name, in the program and
/// in the statement.
#[test]
fn a_tables_name_is_text() {
    let program = "import \"std/db\"\n\n@table(\"s\\\"t.a\\\"b\\\\c\\${d}\")\nstruct A derives Table { id: Int }\n\npub fn main() -> Int = if A.table().name().text() == \"\\\"s\\\"\\\"t\\\".\\\"a\\\"\\\"b\\\\c\\${d}\\\"\" { 1 } else { 0 }\n";
    assert_eq!(common::call(program, "main", &[]), Some(1));
}

/// A pool is of one database, and so is its transaction.
#[test]
fn a_pool_is_of_one_database() {
    compiles(
        "fn f(url: Secret[String]) -> Result[db.Pool[Billing], db.Error] with Db = Billing.pool(url).max_connections(2).open()",
    );
    compiles(
        "fn f(url: Secret[String]) -> Result[db.Pool[db.Main], db.Error] with Db = db.open(url)",
    );
    compiles(
        "fn f(pool: db.Pool[Billing]) -> Result[Int, db.Error] with Db = pool.transaction(fn(tx: db.Tx[Billing]) -> Result[Int, db.Error] { tx.run(t\"select 1\") })",
    );
    refused(
        &format!(
            "{TABLES}fn f(url: Secret[String]) -> Result[db.Pool[Billing], db.Error] with Db = db.open(url)\n"
        ),
        "expected",
    );
    refused(
        &format!(
            "{TABLES}fn f(pool: db.Pool[Billing]) -> Result[Int, db.Error] with Db = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] {{ tx.run(t\"select 1\") }})\n"
        ),
        "this parameter should have type std/db.Tx[Billing], not std/db.Tx[std/db.Main]",
    );
}

/// `ayu check --db` on `program`, with no URL in the environment but `env`.
fn check_db(name: &str, program: &str, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
    let file = std::env::temp_dir().join(format!("ayu-tables-{}-{name}.ayu", std::process::id()));
    std::fs::write(&file, program).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    command.arg("check").arg(&file).args(args);
    for name in [
        "DATABASE_URL",
        "BILLING_DATABASE_URL",
        "ANALYTICS_DATABASE_URL",
    ] {
        command.env_remove(name);
    }
    let out = command.envs(env.iter().copied()).output().unwrap();
    let _ = std::fs::remove_file(&file);
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

/// Which URL is of which database, before any is asked. (What each says is
/// checked against a real one in tests/e2e_db.rs.)
#[test]
fn each_database_needs_its_url() {
    let two = r#"import "std/db"

@database("billing")
struct Billing derives Database {}

@database("analytics")
struct Analytics derives Database {}

@table("invoices", in: Billing)
struct Invoice derives Table { id: Int }

fn f(pool: db.Pool[Analytics]) -> Result[Int, db.Error] with Db = pool.run(t"delete from events")

pub fn main() {}
"#;
    // A port nobody listens on, so that a database asked says it is not there.
    const NOWHERE: &str = "postgres://ayu:hunter2@127.0.0.1:1/none";
    let says = |args: &[&str], env: &[(&str, &str)], what: &[&str]| {
        let (ok, out) = check_db("two", two, args, env);
        assert!(!ok, "{out}");
        for what in what {
            assert!(out.contains(what), "expected {what:?} in:\n{out}");
        }
        assert!(!out.contains("hunter2"), "{out}");
    };
    // Each one missing is named, at once.
    says(
        &["--db"],
        &[("DATABASE_URL", NOWHERE)],
        &[
            "it needs the database `analytics`: give its URL as `--db analytics=<url>`, or set ANALYTICS_DATABASE_URL",
            "it needs the database `billing`: give its URL as `--db billing=<url>`, or set BILLING_DATABASE_URL",
        ],
    );
    let billing = format!("billing={NOWHERE}");
    let analytics = format!("analytics={NOWHERE}");
    let (_, out) = check_db("two", two, &["--db", &billing], &[]);
    assert!(
        out.contains("`analytics`") && !out.contains("`billing`"),
        "{out}"
    );
    // With both, by either way, they are asked.
    let asked = ["the database `analytics` was not reached"];
    says(&["--db", &billing, "--db", &analytics], &[], &asked);
    says(
        &["--db", &billing],
        &[("ANALYTICS_DATABASE_URL", NOWHERE)],
        &asked,
    );
    // A statement in a function of any database is of the one it is called with.
    let generic = "import \"std/db\"\n\n@database(\"billing\")\nstruct Billing derives Database {}\n\nfn any[D](pool: db.Pool[D]) -> Result[Int, db.Error] with Db = pool.one(t\"select 1\")\n\nfn f(a: db.Pool[Billing], b: db.Pool[db.Main]) -> Result[Int, db.Error] with Db = Ok(any(a)? + any(b)?)\n\npub fn main() {}\n";
    let (ok, out) = check_db("generic", generic, &["--db"], &[]);
    assert!(
        !ok && out.contains("or set DATABASE_URL; it needs the database `billing`"),
        "{out}"
    );
    // A URL that is of none of them.
    says(
        &["--db", NOWHERE],
        &[],
        &["so say which the URL is of: `--db analytics=<url>`"],
    );
    says(
        &["--db", "biling=postgres://x"],
        &[],
        &["`biling` is not a database of the program, whose databases are analytics, billing"],
    );
    says(
        &["--db", &billing, "--db", &billing],
        &[],
        &["--db gives the database `billing` twice"],
    );
    says(
        &["--db", "billing=hunter2"],
        &[],
        &["--db billing= has no URL after it"],
    );
    // One database, without a name, is as it was.
    let one = "import \"std/db\"\n\n@table(\"t\")\nstruct T derives Table { id: Int }\n\npub fn main() {}\n";
    let (ok, out) = check_db("one", one, &["--db"], &[]);
    assert!(
        !ok && out.contains("give its URL after --db, or set DATABASE_URL"),
        "{out}"
    );
    for (args, env) in [
        (vec!["--db", NOWHERE], vec![]),
        (vec!["--db"], vec![("DATABASE_URL", NOWHERE)]),
    ] {
        let (ok, out) = check_db("one", one, &args, &env);
        assert!(
            !ok && out.contains("the database was not reached") && !out.contains("hunter2"),
            "{out}"
        );
    }
}

/// `pool.rows` reads what has `Row`, which is not how JSON is read.
#[test]
fn a_row_is_read_by_its_own_trait() {
    refused(
        "import \"std/db\"\nimport \"std/json\"\nstruct A derives FromJson { id: Int }\nfn f(pool: db.Pool[db.Main]) -> Result[Array[A], db.Error] with Db = pool.rows(t\"select 1 as id\")\npub fn main() {}\n",
        "type A does not implement trait 'std/db.Row'",
    );
}

/// What each type reads of a row, with `@column` in a table, in a struct picked
/// from it, and left behind by a rename.
#[test]
fn rows_are_read_by_column() {
    let out = common::printed(
        r#"import "std/db"
import "std/json"
import "std/uuid"

enum Plan derives Show, FromJson { Free, Pro }

impl db.Row for Plan {
  fn read_row(row: db.Cells) -> Result[Plan, db.Error] = row.value()
}

@table("customers")
struct Customer derives Table, Row, Show {
  @column("customer_id")
  id: Int
  @column("the \"plan\" \${x}")
  plan: Plan
  note: Option[String]
}

struct Card = Customer pick(id, plan) derives Row, Show
struct Other = Customer pick(id as other) derives Row, Show

fn shown[T: db.Row + Show](of: Option[T], text: String) -> String {
  let rows: Result[Array[T], db.Error] = db.read_rows(text)
  match rows {
    Ok(all) => "${all}"
    Err(e) => "${e}"
  }
}

fn none[T]() -> Option[T] = None

fn columns[T](of: db.Selected[T]) -> String = db.join(of.columns(), between: t", ").text()

pub fn main() with Stdio {
  let customer: Option[Customer] = none()
  let card: Option[Card] = none()
  let other: Option[Other] = none()
  let c = Customer.as("c")
  print(columns(Customer.columns(c)))
  print(columns(Card.columns(c)))
  print(columns(Other.columns(c)))
  let whole = "[{\"customer_id\": 1, \"the \\\"plan\\\" \${x}\": \"Pro\", \"note\": null, \"more\": 1}]"
  print(shown(customer, whole))
  print(shown(card, whole))
  print(shown(other, "[{\"other\": 3}]"))
  // An `Option` is a column that may be null, not one that may be missing.
  print(shown(customer, "[{\"customer_id\": 1, \"the \\\"plan\\\" \${x}\": \"Pro\"}]"))
  print(shown(other, "[{\"other\": 3}, {\"other\": \"hunter2\"}]"))
  let int: Option[Int] = none()
  let maybe: Option[Option[String]] = none()
  let many: Option[Array[Int]] = none()
  let id: Option[uuid.Uuid] = none()
  let price: Option[Decimal] = none()
  let plan: Option[Plan] = none()
  print(shown(int, "[{\"count\": 2}]"))
  print(shown(maybe, "[{\"a\": null}, {\"a\": \"x\"}]"))
  print(shown(many, "[{\"a\": [1, 2]}]"))
  print(shown(id, "[{\"a\": \"67e55044-10b1-426f-9247-bb680e5fe0c8\"}]"))
  print(shown(price, "[{\"a\": \"1.50\"}]"))
  print(shown(plan, "[{\"a\": \"Free\"}]"))
  print(shown(int, "[{\"a\": 1, \"b\": 2}]"))
  print(shown(int, "[{}]"))
  print(shown(int, "[{\"a\": 1}, {\"a\": \"hunter2\"}]"))
}
"#,
    );
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    assert_eq!(
        out,
        [
            r#""c"."customer_id" as "customer_id", "c"."the ""plan"" ${x}" as "the ""plan"" ${x}", "c"."note" as "note""#,
            r#""c"."customer_id" as "customer_id", "c"."the ""plan"" ${x}" as "the ""plan"" ${x}""#,
            r#""c"."customer_id" as "other""#,
            "[Customer { id: 1, plan: Pro, note: None }]",
            "[Card { id: 1, plan: Pro }]",
            "[Other { other: 3 }]",
            "a row is not what is read: row[0].note: the field is missing",
            "a row is not what is read: row[1].other: expected an Int, found a String",
            "[2]",
            r#"[None, Some("x")]"#,
            "[[1, 2]]",
            "[67e55044-10b1-426f-9247-bb680e5fe0c8]",
            "[1.50]",
            "[Free]",
            "a row is not what is read: row[0]: expected a row of one column: a type that is not a struct reads one",
            "a row is not what is read: row[0]: expected a row of one column: a type that is not a struct reads one",
            "a row is not what is read: row[1]: expected an Int, found a String",
        ]
    );
}

/// A tuple is a row's columns in their order, whatever they are called. An
/// error says the column and what was expected, and nothing of the row's value.
#[test]
fn a_tuple_is_read_by_place() {
    let src = r#"import "std/db"

fn shown[T: db.Row + Show](_of: Option[T], text: String) -> String {
  let rows: Result[Array[T], db.Error] = db.read_rows(text)
  match rows {
    Ok(all) => "${all}"
    Err(e) => "${e}"
  }
}

pub fn main() with Stdio {
  let two: Option[(Int, Int)] = None
  let three: Option[(Int, Option[String], String)] = None
  let six: Option[(Int, Int, Int, Int, Int, Int)] = None
  print(shown(two, "[{\"b\": 1, \"a\": 2}, {\"b\": 3, \"a\": 4}]"))
  print(shown(three, "[{\"z\": 1, \"y\": null, \"x\": \"t\"}]"))
  print(shown(six, "[{\"a\": 1, \"b\": 2, \"c\": 3, \"d\": 4, \"e\": 5, \"f\": 6}]"))
  print(shown(two, "[{\"b\": 1, \"a\": \"hidden\"}]"))
  print(shown(two, "[{\"b\": 1}]"))
  print(shown(two, "[{\"a\": 1, \"b\": 2, \"c\": 3}]"))
}
"#;
    let out = common::printed(src);
    let out: Vec<String> = out.iter().map(|v| v.to_string()).collect();
    let expected = [
        "[(1, 2), (3, 4)]",
        r#"[(1, None, "t")]"#,
        "[(1, 2, 3, 4, 5, 6)]",
        "a row is not what is read: row[0].a: expected an Int, found a String",
        "a row is not what is read: row[0]: expected a row of 2 columns: a tuple reads one for each of its values",
        "a row is not what is read: row[0]: expected a row of 2 columns: a tuple reads one for each of its values",
    ];
    assert_eq!(out, expected);
}
