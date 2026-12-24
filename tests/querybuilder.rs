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
        std::fs::create_dir_all(dir.join("pg")).unwrap();
        for file in [
            "pg/statements.ayu",
            "pg/functions.ayu",
            "pg/window.ayu",
            "pg/operators.ayu",
        ] {
            std::fs::copy(format!("x/querybuilder/{file}"), dir.join(file)).unwrap();
        }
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

const TABLES: &str = r#"import "pg"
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

@table("ayu_qb_departments")
struct Department derives Table, Row { id: Int, parent_id: Option[Int], name: String }

@table("ayu_qb_products")
struct Product derives Table, Row { id: Int, data: json.Value, more: Option[json.Value], tags: Array[String], sizes: Option[Array[Int]] }

struct Line = Order pick(id, total) + Customer pick(email) derives Row
struct Ordered = Order pick(total) partial
struct Activity = Customer pick(id) + Ordered derives Row
struct PerPlan derives Row { plan: String, orders: Int }
"#;

fn program(body: &str) -> String {
    format!("{}\n{body}", TABLES)
}

/// Each mistake is refused where it is, and the same program without it is not.
#[test]
fn mistakes_do_not_compile() {
    let of = |returns: &str, query: &str| {
        program(&format!(
            "fn f(pool: db.Pool[db.Main]) -> Result[{returns}, db.Error] with Db {{\n  let (o, c, i, p) = (Order.as(\"o\"), Customer.as(\"c\"), Invoice.as(\"i\"), Product.as(\"p\"))\n  {query}\n}}\npub fn main() {{}}\n"
        ))
    };
    let lines = |query: &str| of("Array[Line]", &format!("{query}.rows(pool)"));
    let plans = |columns: &str| {
        of(
            "Array[PerPlan]",
            &format!("pg.select(PerPlan.columns({columns})).from(o).rows(pool)"),
        )
    };
    let plans_of = |query: &str| {
        of(
            "Array[Int]",
            &format!(
                "let p = pg.select(PerPlan.columns(plan: c.plan, orders: pg.count())).from(c).group_by(c.plan).as(\"p\")\n  {query}"
            ),
        )
    };
    let changes = |change: &str| of("Int", &format!("{change}.run(pool)"));
    let line = "pg.select(Line.columns(o, c)).from(o)";
    let join = ".join(c, o.customer_id.same(c.id))";
    let fits = [
        lines(&format!("{line}{join}.where(o.total.gt(1))")),
        plans("plan: c.plan, orders: pg.count()"),
        changes("pg.update(o).set([o.total.to(1)]).where(o.id.eq(1))"),
        changes("pg.update(o).set([o.total.to(1)]).every_row()"),
        changes("pg.delete(o).every_row()"),
        of(
            "Array[(Int, Int)]",
            "pg.select((o.id, o.total)).from(o).rows(pool)",
        ),
        of("Array[Int]", "pg.select(o.id).from(o).rows(pool)"),
        of(
            "Array[Int]",
            "pg.select(o.id).from(o).union(pg.select(c.id).from(c)).rows(pool)",
        ),
        plans_of("pg.select(p.orders).from(p).rows(pool)"),
        plans_of("pg.with(p).select(c.id).from(c).join(p, p.plan.same(c.plan)).rows(pool)"),
        of(
            "Array[Int]",
            "pool.transaction(fn(tx) { pg.select(o.id).from(o).for_update().rows(tx) })",
        ),
        of(
            "Array[(Int, Option[Int], Int)]",
            "let by = pg.partition_by(o.customer_id).order_by(o.id.asc())\n  pg.select((pg.row_number().over(by), pg.lag(o.total).over(by), pg.lag((o.total, 1, 0)).over(by))).from(o).rows(pool)",
        ),
    ];
    for (i, src) in fits.iter().enumerate() {
        let (ok, _, err) = Program::new(&format!("fits{i}"), src).ayu("check");
        assert!(ok, "{src}\n{err}");
    }
    let refused = [
        (
            "the tables of a row in another order",
            lines("pg.select(Line.columns(c, o)).from(o)"),
            "type mismatch: expected OrderColumns, found CustomerColumns",
        ),
        (
            "rows read as another struct",
            lines("pg.select(Order.columns(o)).from(o)"),
            "type mismatch",
        ),
        (
            "a tuple read as one of other types",
            of(
                "Array[(Int, String)]",
                "pg.select((o.id, o.total)).from(o).rows(pool)",
            ),
            "(Int, String)",
        ),
        (
            "an optional column read as one that is not",
            of(
                "Array[(Int, Int)]",
                "pg.select((c.id, o.total.optional())).from(c).rows(pool)",
            ),
            "Option[Int]",
        ),
        (
            "a column in a query of another type",
            of(
                "Array[Int]",
                "pg.select(c.id).from(c).where(c.plan.in(pg.select(o.customer_id).from(o))).rows(pool)",
            ),
            "does not implement trait 'std/db.In[",
        ),
        (
            "a column a query does not give",
            plans_of("pg.select(p.total).from(p).rows(pool)"),
            "has no field 'total'",
        ),
        (
            "a query joined on a column of another type",
            plans_of("pg.select(c.id).from(c).join(p, p.plan.same(c.id)).rows(pool)"),
            "type mismatch: expected std/db.Expr[String], found std/db.Expr[Int]",
        ),
        (
            "a query of another database as a table",
            plans_of("pg.select(i.id).from(i).join(p, p.orders.same(i.id)).rows(pool)"),
            "does not implement trait 'std/db.Source[Billing]'",
        ),
        (
            "a query of a tuple as a table",
            of(
                "Array[Int]",
                "pg.select(pg.count()).from(pg.select((o.id, o.total)).from(o).as(\"x\")).rows(pool)",
            ),
            "type (Int, Int) does not implement trait 'std/db.AsTable[std/db.Main, _]'",
        ),
        (
            "a function of a window without one",
            of(
                "Array[(Int, Int)]",
                "pg.select((o.id, pg.row_number())).from(o).rows(pool)",
            ),
            "does not implement trait 'std/db.Choice[",
        ),
        (
            "a window ordered by a column without its direction",
            of(
                "Array[Int]",
                "pg.select(pg.rank().over(pg.order_by(o.id))).from(o).rows(pool)",
            ),
            "type mismatch: expected std/db.Order, found std/db.Expr[Int]",
        ),
        (
            "the row before read as never null",
            of(
                "Array[Int]",
                "pg.select(pg.lag(o.total).over(pg.order_by(o.id.asc()))).from(o).rows(pool)",
            ),
            "Option[Int]",
        ),
        (
            "another type where there is no row before",
            of(
                "Array[Int]",
                "pg.select(pg.lag((o.total, 1, \"none\")).over(pg.order_by(o.id.asc()))).from(o).rows(pool)",
            ),
            "type String does not implement trait 'pg.Arg[Int]'",
        ),
        (
            "the rows of an aggregate by a number",
            of(
                "Array[Int]",
                "pg.select(pg.count().filter(o.total)).from(o).rows(pool)",
            ),
            "type mismatch: expected std/db.Expr[Bool], found std/db.Expr[Int]",
        ),
        (
            "the place of a row in a search read as a number",
            of(
                "Array[Int]",
                "pg.select(pg.search_mark(o.id, \"place\")).from(o).rows(pool)",
            ),
            "SearchOrder",
        ),
        (
            "a column between values of another type",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).where(o.total.between(\"a\", \"b\")).rows(pool)",
            ),
            "type String does not implement trait 'pg.Arg[Int]'",
        ),
        (
            "text multiplied",
            of(
                "Array[String]",
                "pg.select(c.plan * c.plan).from(c).rows(pool)",
            ),
            "type String does not implement trait 'pg.Multiplied'",
        ),
        (
            "a number and a value that is no expression",
            of("Array[Int]", "pg.select(o.total * 2).from(o).rows(pool)"),
            "type mismatch",
        ),
        (
            "what may be null read as if it could not",
            of(
                "Array[String]",
                "pg.select(pg.coalesce(o.note, o.note)).from(o).rows(pool)",
            ),
            "Option[String]",
        ),
        (
            "a case whose values are of two types",
            of(
                "Array[String]",
                "pg.select(pg.case().when(o.id.eq(1), then: \"one\").else(2)).from(o).rows(pool)",
            ),
            "does not implement trait 'pg.Nul[String",
        ),
        (
            "a case without an else read as never null",
            of(
                "Array[String]",
                "pg.select(pg.case().when(o.id.eq(1), then: \"one\").end()).from(o).rows(pool)",
            ),
            "Option[String]",
        ),
        (
            "a case of no condition",
            of(
                "Array[Int]",
                "pg.select(pg.case().else(1)).from(o).rows(pool)",
            ),
            "has no method 'else'",
        ),
        (
            "a text asked what it contains, as an array is",
            of(
                "Array[Int]",
                "pg.select(c.id).from(c).where(c.plan.contains(\"pro\")).rows(pool)",
            ),
            "type String does not implement trait 'pg.OpContains[String, Bool]'",
        ),
        (
            "an array of texts beside one of numbers",
            of(
                "Array[Int]",
                "pg.select(p.id).from(p).where(p.tags.overlaps([1, 2])).rows(pool)",
            ),
            "type Array[String] does not implement trait 'pg.OpOverlaps[Array[Int], Bool]'",
        ),
        (
            "a field of what is not JSON",
            of(
                "Array[Option[String]]",
                "pg.select(p.tags.field_text(\"plan\")).from(p).rows(pool)",
            ),
            "type Array[String] does not implement trait 'pg.OpFieldText[String, String]'",
        ),
        (
            "a field of JSON read as if it were always there",
            of(
                "Array[String]",
                "pg.select(p.data.field_text(\"plan\")).from(p).rows(pool)",
            ),
            "found Result[Array[Option[String]], std/db.Error]",
        ),
        (
            "a percentile that does not say of what",
            of(
                "Array[Float]",
                "pg.select(pg.percentile_cont(0.5)).from(o).rows(pool)",
            ),
            "type pg.PercentileCont does not implement trait 'std/db.Choice[Float]'",
        ),
        (
            "a pattern of a number",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).where(o.total.matches(\"1\")).rows(pool)",
            ),
            "type Int does not implement trait 'pg.OpMatches[String, Bool]'",
        ),
        (
            "a date and a number of days",
            of(
                "Array[Time]",
                "pg.select(pg.now().plus(3)).from(o).rows(pool)",
            ),
            "type Time does not implement trait 'pg.OpPlus[Int, _]'",
        ),
        (
            "an array and one of another type",
            of(
                "Array[Int]",
                "pg.select(p.id).from(p).where(p.tags.contains([1])).rows(pool)",
            ),
            "type Array[String] does not implement trait 'pg.OpContains[Array[Int], Bool]'",
        ),
        (
            "a rollup of all rows",
            of(
                "Array[Int]",
                "pg.select(pg.count()).from(o).group_by(pg.rollup((o.id, ()))).rows(pool)",
            ),
            "type () does not implement trait 'pg.GroupingSet[pg.ColumnSet]'",
        ),
        (
            "a cube of a rollup",
            of(
                "Array[Int]",
                "pg.select(pg.count()).from(o).group_by(pg.cube(pg.rollup(o.id))).rows(pool)",
            ),
            "type pg.Groupings does not implement trait 'pg.GroupingSets[pg.ColumnSet]'",
        ),
        (
            "a merge that says nothing to do",
            changes("pg.merge(o).using(Order.as(\"n\"), o.id.eq(1))"),
            "found pg.Merging[std/db.Main, pg.Unsaid]",
        ),
        (
            "a merge that deletes a row that is not there",
            changes(
                "pg.merge(o).using(Order.as(\"n\"), o.id.eq(1)).when_not_matched().then_delete()",
            ),
            "found pg.MergeWhen[std/db.Main, pg.NotMatched]",
        ),
        (
            "a merge that inserts a row that is there",
            changes(
                "pg.merge(o).using(Order.as(\"n\"), o.id.eq(1)).when_matched().then_insert([])",
            ),
            "found pg.MergeWhen[std/db.Main, pg.Matched]",
        ),
        (
            "a merge with a table of another database",
            changes("pg.merge(o).using(i, o.id.eq(1)).when_matched().then_delete()"),
            "type InvoiceColumns does not implement trait 'std/db.Source[std/db.Main]'",
        ),
        (
            "the rows of what is no array",
            of(
                "Array[String]",
                "pg.select(pg.unnest(c.plan)).from(c).rows(pool)",
            ),
            "type String does not implement trait 'pg.OfUnnest[_]'",
        ),
        (
            "a number in a range of dates",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).where(pg.daterange((Date.of(2026, 1, 1), Date.of(2026, 1, 2))).contains(o.id)).rows(pool)",
            ),
            "type pg.Range[Date] does not implement trait 'pg.OpContains[Int, Bool]'",
        ),
        (
            "a whole number divided by a text",
            of(
                "Array[Int]",
                "pg.select(o.total.divided_by(\"2\")).from(o).rows(pool)",
            ),
            "type Int does not implement trait 'pg.OpDividedBy[String, _]'",
        ),
        (
            "a cast read as another type",
            of(
                "Array[Int]",
                "pg.select(o.total.cast(as: pg.text_type())).from(o).rows(pool)",
            ),
            "found Result[Array[String], std/db.Error]",
        ),
        (
            "a cast that Postgres does not have",
            of(
                "Array[Int]",
                "pg.select(pg.current_date().cast(as: pg.bigint_type())).from(o).rows(pool)",
            ),
            "type Date does not implement trait 'pg.CastTo[Int]'",
        ),
        (
            "two texts added",
            of(
                "Array[String]",
                "pg.select(c.plan + c.plan).from(c).rows(pool)",
            ),
            "type String does not implement trait 'pg.Added'",
        ),
        (
            "a number between two texts",
            of(
                "Array[Option[Float]]",
                "pg.select(pg.percentile_cont(0.5).within_group(c.plan)).from(c).rows(pool)",
            ),
            "type String does not implement trait 'pg.OfPercentileCont[Float]'",
        ),
        (
            "a condition of an insert that does nothing",
            changes(
                "pg.insert(o).values([[o.total.to(1)]]).on_conflict(o.id).do_nothing().where(o.id.eq(1))",
            ),
            "has no method 'where'",
        ),
        (
            "a text compared with a number's column",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).join(c, c.plan.lt_expr(o.total)).rows(pool)",
            ),
            "type mismatch: expected std/db.Expr[String], found std/db.Expr[Int]",
        ),
        (
            "a table of another database for each row",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).cross_join(pg.lateral(i)).rows(pool)",
            ),
            "type pg.Lateral[Billing] does not implement trait 'std/db.Source[std/db.Main]'",
        ),
        (
            "a delete from another table's rows by the word of an update",
            changes("pg.delete(o).from(c).where(o.customer_id.same(c.id))"),
            "expected pg.Unbounded[std/db.Main, pg.Updating], found pg.Unbounded[std/db.Main, pg.Deleting]",
        ),
        (
            "an update by a table of another database",
            changes("pg.update(o).set([o.total.to(1)]).from(i).where(o.id.same(i.id))"),
            "type InvoiceColumns does not implement trait 'std/db.Source[std/db.Main]'",
        ),
        (
            "an update by another table of no rows said",
            changes("pg.update(o).set([o.total.to(1)]).from(c)"),
            "has no method 'run'",
        ),
        (
            "queries of other rows put together",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).union(pg.select(c.plan).from(c)).rows(pool)",
            ),
            "'pg.Part[std/db.Main, Int]'",
        ),
        (
            "queries of two databases put together",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).union(pg.select(i.id).from(i)).rows(pool)",
            ),
            "'pg.Part[std/db.Main, Int]'",
        ),
        (
            "rows locked outside a transaction",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).for_update().rows(pool)",
            ),
            "type mismatch: expected std/db.Tx[std/db.Main], found std/db.Pool[std/db.Main]",
        ),
        (
            "a lock of queries put together",
            of(
                "Array[Int]",
                "pg.select(o.id).from(o).union(pg.select(c.id).from(c)).for_update().rows(pool)",
            ),
            "has no method 'for_update'",
        ),
        (
            "a conflict of a delete",
            changes("pg.delete(c).every_row().on_conflict(c.id).do_nothing()"),
            "has no method 'on_conflict'",
        ),
        (
            "a conflict that says nothing to do",
            changes("pg.insert(c).values([[c.plan.to(\"a\")]]).on_conflict(c.id)"),
            "has no method 'run'",
        ),
        (
            "a column set to one of another type",
            changes("pg.update(c).set([c.plan.to_expr(c.id)]).every_row()"),
            "type mismatch: expected std/db.Expr[String], found std/db.Expr[Int]",
        ),
        (
            "a field no column is said for",
            plans("plan: c.plan"),
            "`orders:` is required",
        ),
        (
            "a field given a column of another type",
            plans("plan: c.plan, orders: c.plan"),
            "type mismatch: expected std/db.Expr[Int], found std/db.Expr[String]",
        ),
        (
            "a join on columns of two types",
            lines(&format!("{line}.join(c, o.customer_id.same(c.plan))")),
            "type mismatch: expected std/db.Expr[Int], found std/db.Expr[String]",
        ),
        (
            "a column the table does not have",
            lines(&format!("{line}{join}.where(o.totl.gt(1))")),
            "struct 'OrderColumns' has no field 'totl'",
        ),
        (
            "a value of another type",
            lines(&format!("{line}{join}.where(o.total.gt(\"1\"))")),
            "type mismatch: expected Int, found String",
        ),
        (
            "a table of another database",
            lines(&format!("{line}.join(i, o.id.same(i.id))")),
            "type InvoiceColumns does not implement trait 'std/db.Source[std/db.Main]'",
        ),
        (
            "an update of no rows said",
            changes("pg.update(o).set([o.total.to(1)])"),
            "has no method 'run'",
        ),
        (
            "a delete of no rows said",
            changes("pg.delete(o)"),
            "has no method 'run'",
        ),
        (
            "a column set to a value of another type",
            changes("pg.insert(o).values([[o.total.to(\"1\")]])"),
            "type mismatch: expected Int, found String",
        ),
        (
            "an insert of a query whose columns are of other types",
            changes(
                "pg.insert(o).columns((o.customer_id, o.total)).select(pg.select((o.id, o.note)).from(o))",
            ),
            "type pg.Query[std/db.Main, (Int, Option[String])] does not implement trait 'pg.Part[std/db.Main, (Int, Int)]'",
        ),
        (
            "an insert of a query of fewer columns",
            changes(
                "pg.insert(o).columns((o.customer_id, o.total)).select(pg.select(o.id).from(o))",
            ),
            "type pg.Query[std/db.Main, Int] does not implement trait 'pg.Part[std/db.Main, (Int, Int)]'",
        ),
        (
            "a function of Postgres given a type it does not take",
            of(
                "Array[Decimal]",
                "pg.select(pg.round(c.plan)).from(c).rows(pool)",
            ),
            "`pg.round` takes one argument: `Decimal`, `Float` or `(Decimal, Int)`.",
        ),
        (
            "a pool of another database",
            program(
                "fn f(pool: db.Pool[Billing]) -> Result[Int, db.Error] with Db = pg.delete(Order.as(\"o\")).every_row().run(pool)\npub fn main() {}\n",
            ),
            "std/db.Connection[std/db.Main]",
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
            "left join as tuples [3], computed [11, 22]",
            "plans pro=3/70 free=1/5",
            "distinct 2",
            "null [1, 3, 4], not null [2]",
            "in [1, 3], [], like [2], not a pattern []",
            "email [1]",
            "chosen [3, 1]",
            "updated 1, nothing 0, returned pro",
            "in a transaction 0",
            "undone true, after it 4",
            "a table joined to itself 1<2 1<3 2<3",
            "tuples 1=1 2=1 3=1, gone (4, 5)",
            "exists [1], not [3], in [1, 2], most 1=40 2=5 3=none",
            "union [1, 2, 3, 4], all 6, intersect [1, 2], except [3, 4], except all [1, 3, 4]",
            "by what was selected 3:40 2:20, of 4, some [1, 2]",
            "locked 1, skipped to 2, at once true, shared [1]",
            "of the orders: customers free true, the order held true, a left join refused true, of its own table [1]",
            "copied [40]",
            "taken [1], undone true",
            "spent 1=3/40 2=1/5, the same with true, over the mean [1], dear [(3, \"pro\")], both 4",
            "newest 1:3 2:4",
            "numbers all 1 2 3 4, of one 1 2 3 1, halves 1 1 2 2, count 3 3 3 1",
            "equal rank 1 1 1 4, dense 1 1 1 2, percent 0.0 0.0 0.0 1.0, part 0.75 0.75 0.75 1.0",
            "sums so far 10 30 70 75, two 10 30 60 45, near 35 20 40 15, groups 75 75 75 5, all 75 75 75 75",
            "before none 10 20 40, two after 40 5 0 0, two before none none 10 20",
            "first 10 10 10 10, last 5 5 5 5, third none none 40 40, of no row none 10 10 10",
            "notes none none 50% off none, emails [false, true, true]",
            "customers by their sum [(1, 1), (2, 2)], not in a where true",
            "of all and over 10 [(1, 3, 2), (2, 1, 0)], over 10 so far none 20 60 60",
            "but this row 65 55 35 70, but its equals too 5 5 5 70, but its equals 15 25 45 75, no frame said 10 20 40 75, but none 75 75 75 75",
            "between [1, 2], in any case [2], distinct [1, 3, 4], not distinct [1, 3, 4]",
            "computed 21 42 83 14, negated -10 -20 -40 -5, large 30000000000, sum 76",
            "coalesce none 50% off none none, nullif 10 20 40 none, greatest 15 20 40 15, of six 15 20 40 15, least 10 15 15 5",
            "nulls last [2, 1, 3, 4], first [1, 3, 4, 2], of two queries [2, 1, 3, 4], customers 2",
            "in an order 1=none, 50% off, none/[40,20] 2=none/none, not an aggregate true, after a filter true",
            "right [(None, Some(1)), (None, Some(2)), (Some(1), Some(3)), (Some(2), Some(4))], full [(None, Some(1)), (None, Some(2)), (Some(1), Some(3)), (Some(2), Some(4)), (Some(3), None)], cross 12, unsaid true",
            "newest of each [(1, 3), (2, 4)], of 2, largest [(\"big\", 40), (\"middle\", 20), (\"small\", 5)], of two [2, 1, 4], another order true",
            "grouped the same true, distinct [\"small\", \"middle\", \"big\"], groups 3",
            "case middle middle big small, first [(3, 0), (1, 1), (2, 1), (4, 1)], not big 3, without else none 20 40 none, of each [(\"big\", 1), (\"middle\", 2), (\"small\", 1)]",
            "values (true, 1.5, 2.50, x, 2026-12-31, 2026-12-31T23:30:00Z)",
            "days 4, hour 2026-12-31T23:00:00Z",
            "json \"pro\" none none, text pro none none, last 2 none none, named 0 none \"zero\" none, at 0 none none \"plan\"",
            "pro [1] [1] [1], a key [1, 2, 3], from the other [1]",
            "tags all [1] [] [1, 2, 3], within [2, 3], any [1, 2] [], sizes [1]",
            "patterns [] [2] [2] [], a search [2]",
            "json Some(\"2\") {\"n\":1} {\"of\":[{\"n\":1},{\"n\":2}],\"plan\":\"pro\"} {\"of\":[{\"n\":2}],\"plan\":\"pro\"} [\"new\", \"sale\", \"x\"], last Some(\"7\"), any [1, 2], all [1], in [1]",
            "time 2027-01-02T00:00:00 3 2026-12-30T09:00:00, text ab None",
            "median Some(15.0), of each [(1, Some(20.0)), (2, Some(5.0))], of decimals Some(3.0), one of theirs Some(40) Some(5) Some(\"50% off\"), most have Some(1) Some(\"50% off\"), of none None, beyond 1 true",
            "rollup pro/1=70:0 pro/2=5:0 pro/all=75:1 all/all=75:3, by sets true, a cube pro/1=70:0 pro/2=5:0 pro/all=75:1 all/1=70:2 all/2=5:2 all/all=75:3, nested true, a tuple true",
            "notes [(Some(\"50% off\"), 0, 1), (None, 0, 3), (None, 1, 4)], sizes [(Some(\"big\"), 2), (Some(\"small\"), 2), (None, 4)], not optional true, in all 4",
            "merged 3: [10, 10, 5, 7]",
            "did [(1, \"UPDATE\", None), (7, \"INSERT\", Some(5)), (10, \"UPDATE\", Some(2)), (40, \"DELETE\", Some(3))]",
            "undone true true, twice true, none 0, orders 4",
            "old and new true",
            "seldom: twice 7, once [(Some(2), 1), (Some(1), 3), (None, 4)], ties 3, sampled 4 [], kept [1, 3] true",
            "over: [70] [true], there 0, changed [2]",
            "undone true, distinct Some(3) Some(\"[2,1]\"), cast 10.0 10.00 None true, any [1], all [3], first (Some(\"new\"), None), collated 4",
            "rows [1, 2, 3, 4, 5], [(1, 1), (2, 1), (3, 1), (4, 1), (5, 0)], [2026-12-30, 2026-12-31, 2027-01-01], tags [(1, \"new\", 1), (1, \"sale\", 2), (2, \"old\", 1)], in a select 3",
            "each [\"of=[{\\\"n\\\":1},{\\\"n\\\":2}]\", \"plan=\\\"pro\\\"\"] [(\"of\", Some(\"[{\\\"n\\\": 1}, {\\\"n\\\": 2}]\")), (\"plan\", Some(\"pro\"))], [None, Some(\"b\")]",
            "made {\"id\":1,\"in\":[1,\"a\",true],\"note\":null} 10 of x 1 1-z, all Some([5, 40, 20, 10]) Some(\"{\\\"1\\\":10,\\\"2\\\":20,\\\"3\\\":40,\\\"4\\\":5}\"), divided Some(13) Some(10.0)",
            "defaults (Some(2026-12-24), Some(2026-12-24T09:30:00Z), Some(0.5), Some(2.50), Some(true), Some(\"it's \\\\ '; --\"))",
            "json [(1, Some(\"a\"), Some(3), true), (2, None, None, false), (3, Some(\"-\"), Some(1), false)], [Some(3), Some(9), Some(1)], errors (true, true, 0, true), [Some(\"found\")], beside [(1, Some(1), true), (1, Some(2), true)]",
            "is json (true, true, false, false, false) (true, false, true, false, true) (true, false, false, true, true) (false, false, false, false, false)",
            "ranges [(Some(2026-12-01), Some(2026-12-05), false, false), (Some(2026-12-05), Some(2026-12-10), false, false)], on [2] [1], over [1, 2]",
            "open None Some(2026-12-03) true Some(2026-12-03) None, all Some(2026-12-10) Some(false) true Some(2026-12-10), parts [Some(2026-12-01)], false true false Some(9)",
            "refused by the exclusion",
            "forms (\"a-b-\", \"a1b-\", \"a-b22\", \"22\", \"1b\"), rank true true, Some(false) Some(true) Some(\"pro\") Some(3), words (true, true, true), next 2027-01-01",
            "some conflicts: [], [\"2=\\\"b\\\"\"], 0",
            "by an index of some: refused true, nothing 0, changed 1, with a value Ok(0), another true",
            "for each [(1, 3), (1, 2), (2, 4)], kept [(1, Some(40)), (1, Some(20)), (2, Some(5)), (3, None)], dear [(1, 3)], without lateral true, on the right true",
            "by others: noted [(3, Some(\"pro\"), 1)], counted 4 [(1, 3), (2, 3), (3, 3), (4, 1)], nothing [], deleted 1 and 3",
            "undone true, orders 4",
            "under 1 [1, 2, 3, 4], under 2 [2, 3], names a b c d",
            "a loop [6, 7], with where it stopped 3 [false, false, true]",
            "depth first [1, 2, 3, 4], breadth first [1, 2, 4, 3], in a loop [6, 7, 6]",
            "deleted [4], left 3",
            "every row 3",
            "there: nothing 0, updated 3=max, new 1",
            "missing a required column: true",
            "moved [40], the statement read none, after it seen",
        ],
        "{err}"
    );
}

const RUN: &str = r#"struct Sums derives Row { plan: String, orders: Int, total: Option[Decimal] }
struct Plan = Customer pick(plan) derives Row
struct Spent derives Row { @column("who") customer_id: Int, orders: Int, most: Option[Int] }
struct Sized derives Row { size: String }
struct Ranked derives Row { id: Int, customer_id: Int, n: Int }
struct Two = Order pick(id) + Order pick(id as other) derives Row
struct Branch derives Row { id: Int, parent_id: Option[Int], name: String }
struct Moved = Order pick(id, customer_id, total, note) derives Row

fn ids(pool: db.Pool[db.Main], f: fn(OrderColumns) -> db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db {
  let o = Order.as("o")
  let found = pg.select(Order.columns(o)).from(o).where(f(o)).order_by(o.id.asc()).rows(pool)?
  Ok(found.map(fn(o: Order) -> Int { o.id }))
}

fn customers(pool: db.Pool[db.Main], condition: db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db {
  let c = Customer.as("c")
  pg.select(c.id).from(c).where(condition).order_by(c.id.asc()).rows(pool)
}

fn each(rows: Array[Line]) -> String = rows.map(fn(l: Line) -> String { "${l.id}:${l.total}" }).join(" ")

// One value of each order, in the order of their ids.
fn per_order[T: db.Row](pool: db.Pool[db.Main], e: db.Expr[T], shown: fn(T) -> String) -> Result[String, db.Error] with Db {
  let o = Order.as("o")
  Ok(pg.select(e).from(o).order_by(o.id.asc()).rows(pool)?.map(shown).join(" "))
}

// The departments under `root`, and itself, as a query that has itself as a table.
fn under(root: Int) -> (BranchColumns[db.Main], pg.Recursive) {
  let (d, c) = (Department.as("d"), Department.as("c"))
  let tree = Branch.as("tree")
  let first = pg.select(Branch.columns(id: d.id, parent_id: d.parent_id, name: d.name)).from(d).where(d.id.eq(root))
  let next = pg.select(Branch.columns(id: c.id, parent_id: c.parent_id, name: c.name)).from(c).join(tree, c.parent_id.same(tree.id.optional()))
  (tree, pg.with_recursive(tree, first.union_all(next)))
}

fn trees(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let _ = pool.run(t"drop table if exists ayu_qb_departments")?
  let _ = pool.run(t"create table ayu_qb_departments (id bigint primary key, parent_id bigint, name text not null)")?
  // Two trees, and two departments each under the other.
  let _ = pool.run(t"insert into ayu_qb_departments values (1, null, 'a'), (2, 1, 'b'), (3, 2, 'c'), (4, 1, 'd'), (5, null, 'e'), (6, 7, 'f'), (7, 6, 'g')")?
  let ids = fn(root: Int) -> Result[Array[Int], db.Error] with Db {
    let (tree, recursive) = under(root)
    recursive.select(tree.id).from(tree).order_by(tree.id.asc()).rows(pool)
  }
  let (tree, recursive) = under(1)
  let rows = recursive.select(Branch.columns(id: tree.id, parent_id: tree.parent_id, name: tree.name)).from(tree).order_by(tree.id.asc()).rows(pool)?
  print("under 1 ${ids(1)?}, under 2 ${ids(2)?}, names ${rows.map(fn(b: Branch) -> String { b.name }).join(" ")}")
  let (tree, recursive) = under(6)
  let looped = pg.cycle_mark(tree.id, "is_cycle")
  let stopped = recursive.cycle(tree.id, set: looped, using: "path")
  let kept = stopped.select(tree.id).from(tree).where(db.not(looped)).order_by(tree.id.asc()).rows(pool)?
  let marks = stopped.select(looped).from(tree).order_by(looped.asc()).rows(pool)?
  print("a loop ${kept}, with where it stopped ${marks.len()} ${marks}")
  // Each row before those under it, or each level before the next.
  let (tree, recursive) = under(1)
  let place = pg.search_mark(tree.id, "place")
  let deep = recursive.search_depth_first_by(tree.id, set: place).select(tree.id).from(tree).order_by(place.asc()).rows(pool)?
  let broad = recursive.search_breadth_first_by(tree.id, set: place).select(tree.id).from(tree).order_by(place.asc()).rows(pool)?
  let (tree, recursive) = under(6)
  let round = recursive.search_depth_first_by(tree.id, set: place).cycle(tree.id, set: looped, using: "path").select(tree.id).from(tree).order_by(place.asc()).rows(pool)?
  print("depth first ${deep}, breadth first ${broad}, in a loop ${round}")
  let _ = pool.run(t"drop table ayu_qb_departments")?
  Ok(())
}

fn windows(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let int = fn(e: db.Expr[Int]) -> Result[String, db.Error] with Db { per_order(pool, e, fn(n) { "${n}" }) }
  let float = fn(e: db.Expr[Float]) -> Result[String, db.Error] with Db { per_order(pool, e, fn(n) { "${n}" }) }
  let maybe = fn(e: db.Expr[Option[Int]]) -> Result[String, db.Error] with Db {
    per_order(pool, e, fn(n) { n.map(fn(n: Int) -> String { "${n}" }).unwrap_or("none") })
  }
  let sum = fn(w: pg.Window) -> Result[String, db.Error] with Db {
    per_order(pool, pg.sum(o.total).over(w), fn(n) { n.map(fn(n: Decimal) -> String { "${n}" }).unwrap_or("none") })
  }
  let by_id = pg.order_by(o.id.asc())
  let of_one = pg.partition_by(o.customer_id).order_by(o.id.asc())
  let by_one = pg.order_by(o.customer_id.asc())

  let ranked = pg.select(Ranked.columns(id: o.id, customer_id: o.customer_id, n: pg.row_number().over(pg.partition_by(o.customer_id).order_by(o.id.desc())))).from(o).as("ranked")
  let newest = pg.select((ranked.customer_id, ranked.id)).from(ranked).where(ranked.n.eq(1)).order_by(ranked.customer_id.asc()).rows(pool)?
  print("newest ${newest.map(fn((who, id)) -> String { "${who}:${id}" }).join(" ")}")

  print("numbers all ${int(pg.row_number().over(by_id))?}, of one ${int(pg.row_number().over(of_one))?}, halves ${int(pg.ntile(2).over(by_id))?}, count ${int(pg.count().over(pg.partition_by(o.customer_id)))?}")
  print("equal rank ${int(pg.rank().over(by_one))?}, dense ${int(pg.dense_rank().over(by_one))?}, percent ${float(pg.percent_rank().over(by_one))?}, part ${float(pg.cume_dist().over(by_one))?}")
  let two = by_id.rows_between(pg.preceding(1), pg.current_row())
  let near = pg.order_by(o.total.asc()).range_between(pg.preceding(5), pg.following(10))
  let groups = by_one.groups_between(pg.current_row(), pg.following(1))
  print("sums so far ${sum(by_id)?}, two ${sum(two)?}, near ${sum(near)?}, groups ${sum(groups)?}, all ${sum(pg.window())?}")
  let none_yet = by_id.rows_between(pg.unbounded_preceding(), pg.preceding(1))
  let whole = by_id.rows_between(pg.unbounded_preceding(), pg.unbounded_following())
  print("before ${maybe(pg.lag(o.total).over(by_id))?}, two after ${int(pg.lead((o.total, 2, 0)).over(by_id))?}, two before ${maybe(pg.lag((o.total, 2)).over(by_id))?}")
  print("first ${int(pg.first_value(o.total).over(by_id))?}, last ${int(pg.last_value(o.total).over(whole))?}, third ${maybe(pg.nth_value(o.total, 3).over(by_id))?}, of no row ${maybe(pg.first_value(o.total.optional()).over(none_yet))?}")
  let notes = per_order(pool, pg.lag(o.note).over(by_id), fn(n) { n.unwrap_or("none") })?
  let emails = pg.select(pg.lag(c.email.optional()).over(pg.order_by(c.id.asc()))).from(c).order_by(c.id.asc()).rows(pool)?
  print("notes ${notes}, emails ${emails.map(fn(e: Option[PII[String]]) -> Bool { e.is_some() })}")
  // Over an aggregate, and in what a query is ordered by.
  let place = pg.rank().over(pg.order_by(pg.sum(o.total).desc()))
  let best = pg.select((o.customer_id, place)).from(o).group_by(o.customer_id).order_by(place.asc()).rows(pool)?
  let refused = pg.select(o.id).from(o).where(pg.row_number().over(by_id).eq(1)).rows(pool).is_err()
  print("customers by their sum ${best}, not in a where ${refused}")
  let over_ten = o.total.gt(10)
  let counts = pg.select((o.customer_id, pg.count(), pg.count().filter(over_ten))).from(o).group_by(o.customer_id).order_by(o.customer_id.asc()).rows(pool)?
  let so_far = per_order(pool, pg.sum(o.total).filter(over_ten).over(by_id), fn(n) { n.map(fn(n: Decimal) -> String { "${n}" }).unwrap_or("none") })?
  print("of all and over 10 ${counts}, over 10 so far ${so_far}")
  let every = by_one.rows_between(pg.unbounded_preceding(), pg.unbounded_following())
  print("but this row ${sum(every.exclude_current_row())?}, but its equals too ${sum(every.exclude_group())?}, but its equals ${sum(every.exclude_ties())?}, no frame said ${sum(by_one.exclude_ties())?}, but none ${sum(every.exclude_no_others())?}")
  Ok(())
}

fn more_operators(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, p) = (Order.as("o"), Product.as("p"))
  let off = fn(e: db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db { ids(pool, fn(_) { e }) }
  print("patterns ${off(o.note.matches("^[0-9]+% OFF"))?} ${off(o.note.imatches("^[0-9]+% OFF"))?} ${off(o.note.not_matches("x"))?} ${off(o.note.not_imatches("OFF"))?}, a search ${off(pg.to_tsvector(o.note).matches_query(pg.plainto_tsquery("50")))?}")
  let which = fn(e: db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db { pg.select(p.id).from(p).where(e).order_by(p.id.asc()).rows(pool) }
  let first = pg.select((p.data.at_path_text(["of", "1", "n"]), p.data.at_path(["of", "0"]), p.more.concat(p.data.without("plan")), p.data.without_path(["of", "0"]), p.tags.concat(["x"]))).from(p).where(p.id.eq(1)).one(pool)?
  let (n, at, both, less, tags) = first
  let show = fn(j: Option[json.Value]) -> String { j.map(fn(v: json.Value) -> String { json.write(v) }).unwrap_or("none") }
  print("json ${n} ${show(at)} ${show(both)} ${json.write(less)} ${tags}, last ${pg.select(p.data.item_text(-1)).from(p).where(p.id.eq(3)).one(pool)?}, any ${which(p.data.has_any_key(["of", "0"]))?}, all ${which(p.data.has_all_keys(["of", "plan"]))?}, in ${which(p.more.contained_by(p.data))?}")
  let seconds: Float = 0.0
  let three = pg.make_interval(0, 0, 0, 3, 0, 0, seconds)
  let (then, days, before, joined, none) = pg.select((
    pg.value(Date.of(2026, 12, 30)).plus(three)
    pg.value(Date.of(2027, 1, 2)).minus(Date.of(2026, 12, 30))
    pg.value(Date.of(2027, 1, 2).at(9, 0)).minus(three)
    pg.lower("A").concat("b")
    pg.nullif("a", "a").concat("b")
  )).from(p).limit(1).one(pool)?
  print("time ${then} ${days} ${before}, text ${joined} ${none}")
  Ok(())
}

fn within_groups(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let o = Order.as("o")
  let median = pg.percentile_cont(0.5).within_group(o.total)
  let one = pg.select(median).from(o).one(pool)?
  let each = pg.select((o.customer_id, median)).from(o).group_by(o.customer_id).order_by(o.customer_id.asc()).rows(pool)?
  let decimal = pg.select(pg.percentile_cont(0.5).within_group(pg.value(Decimal.from(3)))).from(o).one(pool)?
  let (most, low, high) = pg.select((pg.percentile_disc(0.9).within_group(o.total), pg.percentile_disc(0.0).within_group(o.total), pg.percentile_disc(0.5).within_group(o.note))).from(o).one(pool)?
  let (who, note) = pg.select((pg.mode().within_group(o.customer_id), pg.mode().within_group(o.note))).from(o).one(pool)?
  let few = pg.select(median.filter(o.total.gt(1000))).from(o).one(pool)?
  let beyond = pg.select(pg.percentile_cont(1.5).within_group(o.total)).from(o).rows(pool).is_err()
  print("median ${one}, of each ${each}, of decimals ${decimal}, one of theirs ${most} ${low} ${high}, most have ${who} ${note}, of none ${few}, beyond 1 ${beyond}")
  Ok(())
}

fn several_groupings(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let (plan, who) = (c.plan.optional(), o.customer_id.optional())
  let of = pg.select((plan, who, pg.sum(o.total), pg.grouping((c.plan, o.customer_id)))).from(o).join(c, o.customer_id.same(c.id)).order_by(pg.grouping((c.plan, o.customer_id)).asc()).order_by(plan.asc()).order_by(who.asc())
  let show = fn(q: pg.Query[db.Main, (Option[String], Option[Int], Option[Decimal], Int)]) -> Result[String, db.Error] with Db {
    Ok(q.rows(pool)?.map(fn((p, w, sum, g)) -> String { "${p.unwrap_or("all")}/${w.map(fn(n: Int) -> String { "${n}" }).unwrap_or("all")}=${sum.unwrap_or(Decimal.from(0))}:${g}" }).join(" "))
  }
  let rolled = show(of.group_by(pg.rollup((c.plan, o.customer_id))))?
  let same = show(of.group_by(pg.grouping_sets(((c.plan, o.customer_id), c.plan, ()))))? == rolled
  let nested = show(of.group_by(pg.grouping_sets((pg.rollup((c.plan, o.customer_id)), o.customer_id))))? == show(of.group_by(pg.cube((c.plan, o.customer_id))))?
  let once = show(of.group_by((c.plan, o.customer_id)))? == show(of.group_by(c.plan).group_by(o.customer_id))?
  print("rollup ${rolled}, by sets ${same}, a cube ${show(of.group_by(pg.cube((c.plan, o.customer_id))))?}, nested ${nested}, a tuple ${once}")
  // A null of the column is told from that of a sum, and what has values in it is grouped by.
  let noted = pg.grouping(o.note)
  let notes = pg.select((o.note, noted, pg.count())).from(o).group_by(pg.rollup(o.note)).order_by(noted.asc()).order_by(o.note.asc()).rows(pool)?
  let size = pg.case().when(o.total.ge(15), then: "big").else("small")
  let sizes = pg.select((size.optional(), pg.count())).from(o).group_by(pg.rollup(size)).order_by(pg.count().asc()).order_by(size.asc()).rows(pool)?
  let unsaid = pg.select((o.customer_id, pg.count())).from(o).group_by(pg.rollup(o.customer_id)).rows(pool).is_err()
  let total = of.group_by(pg.rollup((c.plan, o.customer_id))).total(pool)?
  print("notes ${notes}, sizes ${sizes}, not optional ${unsaid}, in all ${total}")
  Ok(())
}

fn seldom(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, p) = (Order.as("o"), Product.as("p"))
  let both = pg.select((o.customer_id.optional(), pg.count())).from(o).order_by(pg.count().asc()).order_by(o.customer_id.asc())
  let twice = both.group_by(pg.rollup(o.customer_id)).group_by(pg.rollup(o.customer_id)).total(pool)?
  let once = both.group_by_distinct(pg.rollup(o.customer_id)).group_by(pg.rollup(o.customer_id)).rows(pool)?
  let ties = pg.select(o.id).from(o).order_by(o.customer_id.asc()).limit_with_ties(1).rows(pool)?.len()
  let sampled = pg.select(o.id).from(pg.tablesample_bernoulli(o, 100.0)).rows(pool)?.len()
  let none = pg.select(o.id).from(pg.tablesample_system(o, 0.0).repeatable(1.0)).rows(pool)?
  let spent = pg.select(Spent.columns(customer_id: o.customer_id, orders: pg.count(), most: pg.max(o.total))).from(o).group_by(o.customer_id).as("spent")
  let kept = pg.with_materialized(spent).select(spent.orders).from(spent).order_by(spent.orders.asc()).rows(pool)?
  let same = pg.with_not_materialized(spent).select(spent.orders).from(spent).order_by(spent.orders.asc()).rows(pool)? == kept
  print("seldom: twice ${twice}, once ${once}, ties ${ties}, sampled ${sampled} ${none}, kept ${kept} ${same}")
  let undone: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let row = [o.id.to(70), o.customer_id.to(1), o.total.to(1)]
    let own = pg.insert(o).overriding_system_value().values([row]).returning(o.id).rows(tx)?
    let next = pg.insert(o).overriding_user_value().values([row]).returning(o.id.ne(70)).rows(tx)?
    let there = pg.insert(o).overriding_system_value().values([row]).on_conflict_do_nothing().run(tx)?
    let changed = pg.insert(o).overriding_system_value().values([row]).on_conflict_on_constraint("ayu_qb_orders_pkey").do_update([o.total.to(2)]).returning(o.total).rows(tx)?
    print("over: ${own} ${next}, there ${there}, changed ${changed}")
    tx.one(t"select id from ayu_qb_orders").map(fn(_: Int) -> () { () })
  })
  let distinct = pg.select((pg.sum(o.customer_id).distinct(), pg.jsonb_agg(o.customer_id).distinct().order_by(o.customer_id.desc()))).from(o).one(pool)?
  let (real, low, no) = pg.select((o.total.cast(as: pg.double_precision_type()), o.total.cast(as: pg.numeric_type_of(5, 2)), o.note.cast(as: pg.bigint_type()))).from(o).where(o.id.eq(1)).one(pool)?
  let bad = pg.select(o.note.cast(as: pg.bigint_type())).from(o).rows(pool).is_err()
  let news = pg.select(p.id).from(p).where(pg.value("new").same(pg.any(p.tags))).order_by(p.id.asc()).rows(pool)?
  let every = pg.select(p.id).from(p).where(pg.value("new").same(pg.all(p.tags))).order_by(p.id.asc()).rows(pool)?
  let first = pg.select((p.tags.element(1), p.tags.element(9))).from(p).where(p.id.eq(1)).one(pool)?
  let words = pg.select(o.id).from(o).order_by(o.note.collate("C").asc()).rows(pool)?.len()
  print("undone ${undone.is_err()}, distinct ${distinct.0} ${distinct.1.map(json.write)}, cast ${real} ${low} ${no} ${bad}, any ${news}, all ${every}, first ${first}, collated ${words}")
  Ok(())
}

fn rows_of_functions(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, p) = (Order.as("o"), Product.as("p"))
  let n = pg.generate_series((1, 5)).as("n")
  let numbers = pg.select(n.value).from(n).order_by(n.value.asc()).rows(pool)?
  // Every number, also where no order is of it.
  let count = pg.select((n.value, pg.count().filter(o.id.optional().is_not_null()))).from(n).left_join(o, o.id.same(n.value)).group_by(n.value).order_by(n.value.asc()).rows(pool)?
  let day: Float = 0.0
  let days = pg.generate_series((DateTime.parse("2026-12-30T00:00:00").unwrap_or(Date.of(2026, 1, 1).at(0, 0)), Date.of(2027, 1, 1).at(0, 0), pg.make_interval(0, 0, 0, 1, 0, 0, day))).as("day")
  let dates = pg.select(pg.date(days.value)).from(days).order_by(days.value.asc()).rows(pool)?
  let tag = pg.unnest(p.tags).as_with_ordinality("tag")
  let tags = pg.select((p.id, tag.value, tag.ordinality)).from(p).cross_join(tag).order_by(p.id.asc()).order_by(tag.ordinality.asc()).rows(pool)?
  print("rows ${numbers}, ${count}, ${dates}, tags ${tags}, in a select ${pg.select(pg.unnest(p.tags)).from(p).total(pool)?}")
  let each = pg.jsonb_each(p.data).as("each")
  let text = pg.jsonb_each_text(p.data).as("text")
  let keys = pg.select((each.key, each.value)).from(p).cross_join(each).where(p.id.eq(1)).order_by(each.key.asc()).rows(pool)?.map(fn((k, v)) -> String { "${k}=${json.write(v)}" })
  let texts = pg.select((text.key, text.value)).from(p).cross_join(text).where(p.id.eq(1)).order_by(text.key.asc()).rows(pool)?
  let nulls = pg.select(pg.jsonb_array_elements_text(pg.jsonb_build_array((pg.nullif("a", "a"), "b")))).from(o).where(o.id.eq(1)).rows(pool)?
  print("each ${keys} ${texts}, ${nulls}")
  let (made, said, none, joined) = pg.select((pg.jsonb_build_object((("id", o.id), ("note", o.note), ("in", pg.jsonb_build_array((1, "a", true))))), pg.format("%s of %s", (o.total, "x")), pg.num_nulls((o.note, o.id)), pg.concat_ws("-", (o.id, o.note, "z")))).from(o).where(o.id.eq(1)).one(pool)?
  let (all, by, half, part) = pg.select((pg.array_agg(o.total).order_by(o.id.desc()), pg.jsonb_object_agg(o.id, o.total), pg.max(o.total.divided_by(3)), pg.max(o.total.cast(as: pg.double_precision_type()).divided_by(pg.value(4).cast(as: pg.double_precision_type()))))).from(o).one(pool)?
  print("made ${json.write(made)} ${said} ${none} ${joined}, all ${all} ${by.map(json.write)}, divided ${half} ${part}")
  Ok(())
}

struct Item derives Row { nr: Int, sku: Option[String], count: Option[Int], noted: Bool }
struct Kinds derives Row { day: Option[Date], at: Option[Time], half: Option[Float], sum: Option[Decimal], yes: Option[Bool], said: Option[String] }
struct Quoted derives Row { v: Option[String] }

fn json_as_a_table(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, p) = (Order.as("o"), Product.as("p"))
  let of = pg.value("{\"items\": [{\"sku\": \"a\", \"n\": 3, \"note\": null}, {\"sku\": null, \"n\": \"x\"}, {}], \"it's\": {\"b\\\\c\": \"found\"}}").cast(as: pg.jsonb_type())
  let count = pg.json_column(pg.bigint_type(), "$.n").default_on_empty(1)
  let columns = fn(count: db.Expr[Option[Int]]) -> db.Selected[Item] {
    Item.columns(nr: pg.for_ordinality(), sku: pg.json_column(pg.text_type(), "$.sku").default_on_empty("-"), count: count, noted: pg.exists_path("$.note"))
  }
  let item = pg.json_table(of, "$.items[*]", columns(count)).as("item")
  let items = pg.select(Item.columns(nr: item.nr, sku: item.sku, count: item.count, noted: item.noted)).from(item).order_by(item.nr.asc()).rows(pool)?
  let instead = pg.json_table(of, "$.items[*]", columns(count.default_on_error(9))).as("instead")
  let counts = pg.select(instead.count).from(instead).order_by(instead.nr.asc()).rows(pool)?
  // What is not of the type, a path that finds nothing, and one that cannot be followed.
  let wrong = pg.json_table(of, "$.items[*]", columns(count.error_on_error())).as("wrong")
  let absent = pg.json_table(of, "$.items[*]", columns(pg.json_column(pg.bigint_type(), "$.n").error_on_empty())).as("absent")
  let none = pg.json_table(of, "strict $.no[*]", columns(count)).as("none")
  let strict = pg.json_table(of, "strict $.no[*]", columns(count)).error_on_error().as("strict")
  let errors = (pg.select(wrong.nr).from(wrong).rows(pool).is_err(), pg.select(absent.nr).from(absent).rows(pool).is_err(), pg.select(none.nr).from(none).total(pool)?, pg.select(strict.nr).from(strict).rows(pool).is_err())
  // A path with a quote and a backslash is one text.
  let quoted = pg.json_table(of, "$.\"it's\"", Quoted.columns(v: pg.json_column(pg.text_type(), "$.\"b\\\\c\""))).as("quoted")
  let found = pg.select(quoted.v).from(quoted).rows(pool)?
  // A default of each type is a constant in the statement.
  let (day, half) = (Date.of(2026, 12, 24), 0.5)
  let kinds = pg.json_table(of, "$", Kinds.columns(
    day: pg.json_column(pg.date_type(), "$.no").default_on_empty(day),
    at: pg.json_column(pg.timestamptz_type(), "$.no").default_on_empty(day.at(9, 30).in_utc()),
    half: pg.json_column(pg.double_precision_type(), "$.no").default_on_empty(half),
    sum: pg.json_column(pg.numeric_type(), "$.no").default_on_empty(Decimal.parse("2.50").unwrap_or(Decimal.from(0))),
    yes: pg.json_column(pg.boolean_type(), "$.no").default_on_empty(true),
    said: pg.json_column(pg.text_type(), "$.no").default_on_empty("it's \\ '; --"),
  )).as("kinds")
  let of_each = pg.select((kinds.day, kinds.at, kinds.half, kinds.sum, kinds.yes, kinds.said)).from(kinds).one(pool)?
  print("defaults ${of_each}")
  // Of a table's column, beside its row.
  let each = pg.json_table(p.data, "$.of[*]", Item.columns(nr: pg.for_ordinality(), sku: pg.json_column(pg.text_type(), "$.sku"), count: pg.json_column(pg.bigint_type(), "$.n"), noted: pg.exists_path("$.n"))).as("each")
  let beside = pg.select((p.id, each.count, each.noted)).from(p).cross_join(each).order_by(each.nr.asc()).rows(pool)?
  print("json ${items.map(fn(i: Item) -> (Int, Option[String], Option[Int], Bool) { (i.nr, i.sku, i.count, i.noted) })}, ${counts}, errors ${errors}, ${found}, beside ${beside}")
  let is = fn(text: String) -> Result[(Bool, Bool, Bool, Bool, Bool), db.Error] with Db {
    let t = pg.value(text)
    pg.select((t.is_json(), t.is_json_object(), t.is_json_array(), t.is_json_scalar(), t.is_json_with_unique_keys())).from(o).limit(1).one(pool)
  }
  print("is json ${is("{\"a\": 1, \"a\": 2}")?} ${is("[1]")?} ${is("1")?} ${is("no")?}")
  Ok(())
}

// A range stays in the database, so the table is no `Row`.
@table("ayu_qb_stays")
struct Stay derives Table { id: Int, during: pg.Range[Date] }

fn ranges(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let undone: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let _ = tx.run(t"create table ayu_qb_stays (id bigint, during daterange not null, exclude using gist (during with &&))")?
    let (s, day) = (Stay.as("s"), fn(d: Int) -> Date { Date.of(2026, 12, d) })
    let _ = pg.insert(s).values([[s.id.to(1), s.during.to_expr(pg.daterange((day(1), day(5))))], [s.id.to(2), s.during.to_expr(pg.daterange((day(5), day(9), "[]")))]]).run(tx)?
    let ends = pg.select((pg.lower(s.during), pg.upper(s.during), pg.isempty(s.during), pg.upper_inc(s.during))).from(s).order_by(s.id.asc()).rows(tx)?
    let on = pg.select(s.id).from(s).where(s.during.contains(day(9))).rows(tx)?
    let by = pg.select(s.id).from(s).where(pg.value(day(4)).contained_by(s.during)).rows(tx)?
    let over = pg.select(s.id).from(s).where(s.during.overlaps(pg.daterange((day(4), day(6))))).order_by(s.id.asc()).rows(tx)?
    print("ranges ${ends}, on ${on} ${by}, over ${over}")
    let from: Option[Date] = None
    let open = pg.daterange((from, day(3)))
    let (low, high, inf, both, none) = pg.select((pg.lower(open), pg.upper(open), pg.lower_inf(open), pg.upper(open.intersection(s.during)), pg.lower(open.intersection(pg.daterange((day(8), day(9))))))).from(s).where(s.id.eq(1)).one(tx)?
    let (all, free, held, next) = pg.select((pg.upper(pg.range_merge(pg.range_agg(s.during))), pg.isempty(pg.datemultirange(pg.daterange((day(1), day(31)))).minus(pg.range_agg(s.during))), pg.range_agg(s.during).contains(day(7)), pg.max(pg.upper(s.during)))).from(s).one(tx)?
    let part = pg.unnest(pg.multirange(pg.daterange((day(1), day(3))))).as("part")
    let parts = pg.select(pg.lower(part.value)).from(part).rows(tx)?
    let (left, near, int, num) = pg.select((pg.daterange((day(1), day(2))).left_of(s.during), pg.daterange((day(5), day(6))).adjacent_to(s.during), pg.int8range((1, 10)).contains(10), pg.upper(pg.int8range((1, 5)).plus(pg.int8range((5, 9)))))).from(s).where(s.id.eq(1)).one(tx)?
    print("open ${low} ${high} ${inf} ${both} ${none}, all ${all} ${free} ${held} ${next}, parts ${parts}, ${left} ${near} ${int} ${num}")
    pg.insert(s).values([[s.id.to(3), s.during.to_expr(pg.daterange((day(9), day(10))))]]).run(tx).map(fn(_: Int) -> () { () })
  })
  match undone {
    Ok(_) => print("both are there")
    Err(_) => print("refused by the exclusion")
  }
  Ok(())
}

fn forms(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let said = pg.select((pg.regexp_replace(("a1b22", "[0-9]+", "-", "g")), pg.regexp_replace(("a1b22", "[0-9]+", "-", 3)), pg.regexp_replace(("a1b22", "[0-9]", "-")), pg.substring(("a1b22", "[0-9]{2}")), pg.substring(("a1b22", 2, 2)))).from(o).where(o.id.eq(1)).one(pool)?
  let day = pg.setweight((pg.to_tsvector("one two"), "A"))
  let (rank, kept) = pg.select((pg.ts_rank((day, pg.to_tsquery("one"), 0)), pg.ts_rank((day, pg.to_tsquery("one"))))).from(o).where(o.id.eq(1)).one(pool)?
  let (every, some, trimmed, count) = pg.select((pg.bool_and(o.id.gt(1)), pg.bool_or(o.id.gt(1)), pg.max(pg.btrim((c.plan, "x"))), pg.max(pg.char_length(c.plan)))).from(o).join(c, o.customer_id.same(c.id)).one(pool)?
  let same = pg.select((pg.current_timestamp().same(pg.now()), pg.current_date().same(pg.date(pg.localtimestamp())), pg.current_user().same(pg.session_user()))).from(o).where(o.id.eq(1)).one(pool)?
  let next = pg.select(pg.date(pg.value(Date.of(2026, 12, 31)).plus(pg.value("1 day").cast(as: pg.interval_type())))).from(o).where(o.id.eq(1)).one(pool)?
  print("forms ${said}, rank ${rank == kept} ${rank > 0.0}, ${every} ${some} ${trimmed} ${count}, words ${same}, next ${next}")
  Ok(())
}

struct Coming derives Row { id: Int, customer_id: Int, total: Int }

fn merges(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, n) = (Order.as("o"), Order.as("n"))
  // The four orders again, each with the id of the next: three are there, and one is not.
  let next = pg.select(Coming.columns(id: n.id + pg.value(1), customer_id: n.customer_id, total: n.total)).from(n).as("next")
  let of = pg.merge(o).using(next, o.id.same(next.id))
  let row = [o.customer_id.to_expr(next.customer_id), o.total.to(7)]
  let puts = of.when_matched().and(next.total.eq(20)).then_delete().when_matched().and(next.total.eq(40)).then_do_nothing().when_matched().then_update([o.total.to_expr(next.total)]).when_not_matched().then_insert(row)
  let undone: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let n_changed = puts.run(tx)?
    print("merged ${n_changed}: ${pg.select(o.total).from(o).order_by(o.id.asc()).rows(tx)?}")
    tx.one(t"select id from ayu_qb_orders").map(fn(_: Int) -> () { () })
  })
  // What only Postgres 17 has.
  let also: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let did = puts.when_not_matched_by_source().and(o.total.lt(100)).then_update([o.total.to(1)]).returning((o.total, pg.merge_action(), next.id.optional())).rows(tx)?
    print("did ${did.sort_by(fn(a, b) { a.0 - b.0 })}")
    tx.one(t"select id from ayu_qb_orders").map(fn(_: Int) -> () { () })
  })
  // Two rows for one that is there are refused.
  let twice = pg.merge(o).using(n, o.customer_id.same(n.customer_id)).when_matched().then_update([o.note.to(None)]).run(pool).is_err()
  let none = of.when_matched().and(o.id.eq(0)).then_delete().run(pool)?
  print("undone ${undone.is_err()} ${also.is_err()}, twice ${twice}, none ${none}, orders ${pg.select(pg.count()).from(o).one(pool)?}")
  Ok(())
}

// What only Postgres 18 has: a row as it was, beside what it became.
fn old_and_new(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let version: Int = pool.one(t"select cast(current_setting('server_version_num') as integer) / 10000")?
  let (o, old, new) = (Order.as("o"), Order.as("old"), Order.as("new"))
  let came = Order.as("excluded")
  let undone: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let as_told = version < 18 || {
      let changed = pg.update(o).set([o.total.to_expr(o.total + pg.value(1))]).where(o.id.eq(1)).returning((old.total, new.total)).rows(tx)?
      let row = fn(id: Int) -> Array[db.Assignment] { [o.id.to(id), o.customer_id.to(1), o.total.to(50)] }
      // A row that was not there has no `old`, and one that is gone has no `new`.
      let put = pg.insert(o).overriding_system_value().values([row(1), row(99)]).on_conflict(o.id).do_update([o.total.to_expr(came.total)]).returning((old.total.optional(), new.total)).rows(tx)?
      let gone = pg.delete(o).where(o.id.eq(99)).returning((old.total, new.total.optional())).rows(tx)?
      changed.map(fn(c: (Int, Int)) -> Int { c.1 - c.0 }) == [1] && put.map(fn(p: (Option[Int], Int)) -> (Bool, Int) { (p.0.is_some(), p.1) }) == [(true, 50), (false, 50)] && gone == [(50, None)]
    }
    print("old and new ${as_told}")
    // An error, so that the orders stay as they were.
    Err(db.ManyRows)
  })
  match undone {
    Err(db.ManyRows) => Ok(())
    other => other
  }
}

fn some_conflicts(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  // `sizes` is null for the rows in use, among which `tags` is one row's.
  let (p, new) = (Product.as("p"), Product.as("excluded"))
  let _ = pool.run(t"create unique index on ayu_qb_products (id, tags) where sizes is null")?
  let put = fn(id: Int, more: String) -> pg.Inserting[db.Main] { pg.insert(p).columns((p.id, p.data, p.tags)).select(pg.select((pg.value(id), pg.to_jsonb(pg.value(more)), p.tags)).from(p).where(p.id.eq(2))) }
  let text = p.data.to_expr(new.data)
  // By the primary key: a change only where the new one comes after.
  let older = put(2, "a").on_conflict(p.id).do_update([text]).where(new.id.gt_expr(p.id)).returning(p.id).rows(pool)?
  let same = put(2, "b").on_conflict(p.id).do_update([text]).where(new.id.ge_expr(p.id)).returning((p.id, p.data)).rows(pool)?
  let none = put(2, "c").on_conflict(p.id).do_update([text]).where(p.id.ne(2)).run(pool)?
  print("some conflicts: ${older}, ${same.map(fn((id, data)) -> String { "${id}=${json.write(data)}" })}, ${none}")
  // By the index of some rows.
  let of = put(2, "d").on_conflict((p.id, p.tags))
  let refused = of.do_nothing().run(pool).is_err()
  let kept = of.where(p.sizes.is_null()).do_nothing().run(pool)?
  let changed = of.where(p.sizes.is_null()).do_update([text]).run(pool)?
  // The condition of this one has a value, which is a parameter here.
  let _ = pool.run(t"create unique index on ayu_qb_products (tags) where id = 2")?
  let valued = put(2, "e").on_conflict(p.tags).where(p.id.eq(2)).do_nothing().run(pool)
  let another = put(2, "e").on_conflict(p.tags).where(p.id.eq(3)).do_nothing().run(pool).is_err()
  print("by an index of some: refused ${refused}, nothing ${kept}, changed ${changed}, with a value ${valued}, another ${another}")
  Ok(())
}

fn for_each(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let latest = pg.select(Moved.columns(o)).from(o).where(o.customer_id.same(c.id)).order_by(o.id.desc()).limit(2).as("latest")
  let two = pg.select((c.id, latest.id)).from(c).cross_join(pg.lateral(latest)).order_by(c.id.asc()).order_by(latest.id.desc()).rows(pool)?
  let kept = pg.select((c.id, latest.total.optional())).from(c).left_join(pg.lateral(latest), pg.value(true)).order_by(c.id.asc()).order_by(latest.id.desc()).rows(pool)?
  // Of one that has a condition of its own, and beside a table after it.
  let dear = pg.select((c.id, latest.id)).from(c).join(pg.lateral(latest), latest.total.gt(20)).join(o, o.id.same(latest.id)).rows(pool)?
  let forgotten = pg.select((c.id, latest.id)).from(c).cross_join(latest).rows(pool).is_err()
  let right = pg.select((c.id.optional(), latest.id)).from(c).right_join(pg.lateral(latest), pg.value(true)).rows(pool).is_err()
  print("for each ${two}, kept ${kept}, dear ${dear}, without lateral ${forgotten}, on the right ${right}")
  Ok(())
}

fn json_and_arrays(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let _ = pool.run(t"create table ayu_qb_products (id bigint primary key, data jsonb not null, more jsonb, tags text[] not null, sizes bigint[])")?
  let _ = pool.run(t"insert into ayu_qb_products values (1, '{\"plan\": \"pro\", \"of\": [{\"n\": 1}, {\"n\": 2}]}', '{\"plan\": \"pro\"}', '{new,sale}', '{1,2}'), (2, '{\"plan\": null, \"0\": \"zero\"}', null, '{old}', null), (3, '[\"plan\", 7]', '{}', '{}', '{}')")?
  let p = Product.as("p")
  let which = fn(e: db.Expr[Bool]) -> Result[Array[Int], db.Error] with Db { pg.select(p.id).from(p).where(e).order_by(p.id.asc()).rows(pool) }
  let all = fn(e: db.Expr[Option[json.Value]]) -> Result[String, db.Error] with Db {
    Ok(pg.select(e).from(p).order_by(p.id.asc()).rows(pool)?.map(fn(v: Option[json.Value]) -> String { v.map(fn(j: json.Value) -> String { json.write(j) }).unwrap_or("none") }).join(" "))
  }
  let plans = pg.select(p.data.field_text("plan")).from(p).order_by(p.id.asc()).rows(pool)?.map(fn(s: Option[String]) -> String { s.unwrap_or("none") }).join(" ")
  // A name that is a number is a name, and a place is a place.
  print("json ${all(p.data.field("plan"))?}, text ${plans}, last ${all(p.data.field("of").item(-1).field("n"))?}, named 0 ${all(p.data.field("0"))?}, at 0 ${all(p.data.item(0))?}")
  let pro = json.parse("{\"plan\": \"pro\"}").unwrap_or(json.Null)
  print("pro ${which(p.data.field_text("plan").eq(Some("pro")))?} ${which(p.data.contains(pro))?} ${which(p.data.contains(p.more))?}, a key ${which(p.data.has_key("plan"))?}, from the other ${which(p.data.field("plan").contains(p.more.field("plan")))?}")
  let none: Array[String] = []
  print("tags all ${which(p.tags.contains(["new", "sale"]))?} ${which(p.tags.contains(["new", "old"]))?} ${which(p.tags.contains(none))?}, within ${which(p.tags.contained_by(["old", "x"]))?}, any ${which(p.tags.overlaps(["new", "old"]))?} ${which(p.tags.overlaps(none))?}, sizes ${which(p.sizes.overlaps([2, 9]))?}")
  Ok(())
}

fn operators(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let int = fn(e: db.Expr[Int]) -> Result[String, db.Error] with Db { per_order(pool, e, fn(n) { "${n}" }) }
  let off = pg.value("50% off").optional()
  let nothing = pg.nullif(pg.value(""), "")
  print("between ${ids(pool, fn(o) { o.total.between(10, 20) })?}, in any case ${ids(pool, fn(o) { o.note.ilike("%" + db.like_exact("% OFF")) })?}, distinct ${ids(pool, fn(o) { o.note.is_distinct_from(off) })?}, not distinct ${ids(pool, fn(o) { o.note.is_not_distinct_from(nothing) })?}")
  let first = pg.select(o.total * pg.value(3000000000)).from(o).where(o.id.eq(1)).one(pool)?
  let sum = pg.select(pg.sum(o.total) + pg.value(Decimal.from(1)).optional()).from(o).one(pool)?
  print("computed ${int(o.total * pg.value(2) + o.id)?}, negated ${int(-o.total)?}, large ${first}, sum ${sum.unwrap_or(Decimal.from(0))}")
  let notes = per_order(pool, pg.coalesce(o.note, "none"), fn(n) { n })?
  let but_five = per_order(pool, pg.nullif(o.total, 5), fn(n) { n.map(fn(n: Int) -> String { "${n}" }).unwrap_or("none") })?
  print("coalesce ${notes}, nullif ${but_five}, greatest ${int(pg.greatest((o.total, 15)))?}, of six ${int(pg.greatest((o.total, 1, 2, 3, 4, 15)))?}, least ${int(pg.least((o.total, 15)))?}")
  let some = pg.select((o.id, o.note)).from(o)
  let firsts = fn(rows: Array[(Int, Option[String])]) -> Array[Int] { rows.map(fn((id, _)) -> Int { id }) }
  let last = firsts(some.order_by(o.note.desc().nulls_last()).order_by(o.id.asc()).rows(pool)?)
  let before = firsts(some.order_by(o.note.asc().nulls_first()).order_by(o.id.asc()).rows(pool)?)
  let both = firsts(some.where(o.id.le(2)).union(some.where(o.id.gt(2))).order_by(o.note.desc().nulls_last()).order_by(o.id.asc()).rows(pool)?)
  print("nulls last ${last}, first ${before}, of two queries ${both}, customers ${pg.select(pg.count_distinct(o.customer_id)).from(o).one(pool)?}")
  let size = pg.case().when(o.total.ge(40), then: "big").when(o.total.ge(10), then: "middle").else("small")
  let sizes = per_order(pool, size, fn(s) { s })?
  // Numbers and nothing else, which Postgres takes for text when it is not told.
  let rank = pg.case().when(o.total.ge(40), then: 0).else(1)
  let ranked = pg.select((o.id, rank)).from(o).order_by(rank.asc()).order_by(o.id.asc()).rows(pool)?
  let many = pg.select(pg.sum(rank)).from(o).one(pool)?.unwrap_or(Decimal.from(0))
  let only = per_order(pool, pg.case().when(o.total.ge(20), then: o.total).end(), fn(n) { n.map(fn(n: Int) -> String { "${n}" }).unwrap_or("none") })?
  let sized = pg.select(Sized.columns(size: size)).from(o).as("sized")
  let of_each = pg.select((sized.size, pg.count())).from(sized).group_by(sized.size).order_by(sized.size.asc()).rows(pool)?
  let same = pg.select((size, pg.count())).from(o).group_by(size).order_by(size.asc()).rows(pool)? == of_each
  let different = pg.select_distinct(size).from(o).order_by(size.desc()).rows(pool)?
  let page = pg.select((size, pg.count())).from(o).group_by(size).total(pool)?
  let newest = pg.select_distinct_on(o.customer_id, (o.customer_id, o.id)).from(o)
  let of_customers = newest.order_by(o.customer_id.asc()).order_by(o.id.desc())
  let largest = pg.select_distinct_on(size, (size, o.total)).from(o).order_by(size.asc()).order_by(o.total.desc()).rows(pool)?
  let by_two = pg.select_distinct_on((o.customer_id, o.note), o.id).from(o).order_by(o.customer_id.asc()).order_by(o.note.asc()).order_by(o.id.asc()).rows(pool)?
  // The order begins with another column.
  let refused = newest.order_by(o.id.desc()).rows(pool).is_err()
  // The notes and the totals of each customer's orders, in an order said by each.
  let named = pg.coalesce(o.note, pg.lower("NONE"))
  let joined = pg.select((o.customer_id, pg.string_agg(named, ", ").order_by(o.id.desc()), pg.jsonb_agg(o.total).order_by(o.total.desc()).filter(o.total.gt(10)))).from(o).group_by(o.customer_id).order_by(o.customer_id.asc()).rows(pool)?
  let shown = joined.map(fn((id, notes, totals)) -> String { "${id}=${notes.unwrap_or("none")}/${totals.map(fn(j) { json.write(j) }).unwrap_or("none")}" }).join(" ")
  let none = pg.select(pg.lower(c.plan).order_by(c.id.asc())).from(c).rows(pool).is_err()
  let late = pg.select(pg.sum(o.total).filter(o.total.gt(1)).order_by(o.id.asc())).from(o).rows(pool).is_err()
  print("in an order ${shown}, not an aggregate ${none}, after a filter ${late}")
  // The customers 1 to 3 beside the orders 3 to 5, of which there is no fifth.
  let two_on = o.id.same(c.id + pg.value(2))
  let sides = pg.select((c.id.optional(), o.id.optional())).from(c)
  let right = sides.right_join(o, two_on).order_by(o.id.asc()).rows(pool)?
  let full = sides.full_join(o, two_on).order_by(o.id.asc()).rows(pool)?
  let crossed = pg.select((c.id, o.id)).from(c).cross_join(o).total(pool)?
  // A column that is null and was not said to be is an error, and no value made up.
  let unsaid = pg.select(c.id).from(c).right_join(o, two_on).rows(pool).is_err()
  print("right ${right}, full ${full}, cross ${crossed}, unsaid ${unsaid}")
  print("newest of each ${of_customers.rows(pool)?}, of ${of_customers.total(pool)?}, largest ${largest}, of two ${by_two}, another order ${refused}")
  print("grouped the same ${same}, distinct ${different}, groups ${page}")
  print("case ${sizes}, first ${ranked}, not big ${many}, without else ${only}, of each ${of_each}")
  match (Date.parse("2026-12-31"), Time.parse_rfc3339("2026-12-31T23:30:00Z"), Decimal.parse("2.50")) {
    (Ok(day), Ok(at), Some(d)) => {
      let one = o.id.eq(1)
      let (a, b, c, x, e, f) = pg.select((pg.value(true), pg.value(1.5), pg.value(d), pg.value("x"), pg.value(day), pg.value(at))).from(o).where(one).one(pool)?
      print("values (${a}, ${b}, ${c}, ${x}, ${e}, ${f})")
      let days = pg.select(pg.count()).from(o).where(pg.value(day).between(day, day.add_days(1))).one(pool)?
      // Postgres has a `date_trunc` of each kind of time, and is told which this is.
      let hour = pg.select(pg.date_trunc(("hour", at))).from(o).where(one).one(pool)?
      print("days ${days}, hour ${hour}")
    }
    _ => print("not a time")
  }
  Ok(())
}

fn by_others(pool: db.Pool[db.Main]) -> Result[(), db.Error] with Db, Stdio {
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let theirs = o.customer_id.same(c.id)
  let spent = pg.select(Spent.columns(customer_id: o.customer_id, orders: pg.count(), most: pg.max(o.total))).from(o).group_by(o.customer_id).as("spent")
  let undone: Result[(), db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[(), db.Error] with Db, Stdio {
    let noted = pg.update(o).set([o.note.to_expr(c.plan.optional())]).from(c).where(theirs.and(o.total.ge(40))).returning((o.id, o.note, c.id)).rows(tx)?
    let counted = pg.update(o).set([o.total.to_expr(spent.orders)]).from(spent).where(o.customer_id.same(spent.customer_id)).run(tx)?
    let totals = pg.select((o.id, o.total)).from(o).order_by(o.id.asc()).rows(tx)?
    // Nothing is set, and the rows it would give are read of both tables.
    let nothing = pg.update(o).set([]).from(c).where(theirs).returning((o.id, c.plan)).rows(tx)?
    let one = pg.delete(o).using(c).where(theirs.and(c.id.eq(2))).run(tx)?
    let rest = pg.delete(o).using(c).using(spent).where(theirs.and(spent.customer_id.same(c.id)).and(spent.orders.eq(3))).run(tx)?
    print("by others: noted ${noted}, counted ${counted} ${totals}, nothing ${nothing}, deleted ${one} and ${rest}")
    tx.one(t"select id from ayu_qb_orders").map(fn(_: Int) -> () { () })
  })
  print("undone ${undone.is_err()}, orders ${pg.select(pg.count()).from(o).one(pool)?}")
  Ok(())
}

fn go() -> Result[(), db.Error] with Db, Stdio {
  let pool = db.pool(Secret.new("<url>")).open()?
  let (o, c) = (Order.as("o"), Customer.as("c"))
  let _ = pool.run(t"drop table if exists ayu_qb_orders")?
  let _ = pool.run(t"drop table if exists ayu_qb_customers")?
  let _ = pool.run(t"drop table if exists ayu_qb_products")?
  let _ = pool.run(t"create table ayu_qb_customers (id bigint generated always as identity primary key, email text not null, plan text not null default 'free')")?
  let _ = pool.run(t"create table ayu_qb_orders (id bigint generated always as identity primary key, customer_id bigint not null references ayu_qb_customers, total bigint not null, note text)")?

  let people = [("Ann@example.com", Some("pro")), ("bo@example.com", None), ("cy@example.com", None)]
  let made = pg.insert(c).values(people.map(fn((email, plan)) {
    match plan {
      Some(p) => [c.email.to(PII.new(email)), c.plan.to(p)]
      None => [c.email.to(PII.new(email))]
    }
  })).returning(Customer.columns(c)).rows(pool)?
  print("inserted ${made.map(fn(c: Customer) -> Int { c.id })}")
  let totals = [(1, 10, None), (1, 20, Some("50% off")), (1, 40, None), (2, 5, None)]
  let n = pg.insert(o).values(totals.map(fn((who, total, note)) { [o.customer_id.to(who), o.total.to(total), o.note.to(note)] })).run(pool)?
  let no_one: Array[Int] = []
  let none = pg.insert(o).values(no_one.map(fn(t) { [o.total.to(t)] })).run(pool)?
  print("orders ${n}, none ${none}")

  let lines = pg.select(Line.columns(o, c)).from(o).join(c, o.customer_id.same(c.id)).where(c.plan.eq("pro"))
  let pro = lines.order_by(o.total.desc())
  print("lines ${each(pro.rows(pool)?)}")
  print("page ${each(pro.limit(1).offset(1).rows(pool)?)}, of ${pro.limit(1).offset(1).total(pool)?}")
  let idle = pg.select(Activity.columns(c, o)).from(c).left_join(o, o.customer_id.same(c.id)).where(o.id.is_null()).rows(pool)?
  print("idle ${idle.filter(fn(a: Activity) -> Bool { a.total.is_none() }).map(fn(a: Activity) -> Int { a.id })}")
  let lefts: Array[(Int, Option[Int])] = pg.select((c.id, o.total.optional())).from(c).left_join(o, o.customer_id.same(c.id)).rows(pool)?
  let more: db.Expr[Int] = db.expr(t"${o.total.sql()} * 110 / 100")
  let taxed: Array[(Int, Int)] = pg.select((o.id, more)).from(o).where(o.id.le(2)).order_by(o.id.asc()).rows(pool)?
  print("left join as tuples ${lefts.filter(fn((_, t)) -> Bool { t.is_none() }).map(fn((id, _)) -> Int { id })}, computed ${taxed.map(fn((_, t)) -> Int { t })}")
  let plans = pg.select(Sums.columns(plan: c.plan, orders: pg.count(), total: pg.sum(o.total))).from(o).join(c, o.customer_id.same(c.id))
    .group_by(c.plan).having(pg.count().ge(1)).order_by(pg.count().desc()).rows(pool)?
  print("plans ${plans.map(fn(p: Sums) -> String { "${p.plan}=${p.orders}/${p.total.unwrap_or(Decimal.from(0))}" }).join(" ")}")
  let each_plan = pg.select_distinct(Plan.columns(c)).from(c).rows(pool)?
  print("distinct ${each_plan.filter(fn(p: Plan) -> Bool { p.plan != "" }).len()}")

  print("null ${ids(pool, fn(o) { o.note.eq(None) })?}, not null ${ids(pool, fn(o) { o.note.ne(None) })?}")
  print("in ${ids(pool, fn(o) { o.id.in([1, 3]) })?}, ${ids(pool, fn(o) { o.id.in([]) })?}, like ${ids(pool, fn(o) { o.note.like("%" + db.like_exact("50%") + "%") })?}, not a pattern ${ids(pool, fn(o) { o.note.like("%" + db.like_exact("5%f") + "%") })?}")
  let ann = pg.select(Customer.columns(c)).from(c).where(c.email.lower().starts_with("ann@")).rows(pool)?
  print("email ${ann.map(fn(c: Customer) -> Int { c.id })}")
  var chosen = lines
  for condition in [o.total.ge(10), o.note.is_null()] {
    chosen = chosen.where(condition)
  }
  print("chosen ${chosen.order_by(o.total.desc()).rows(pool)?.map(fn(l: Line) -> Int { l.id })}")

  let up = pg.update(c).set([c.plan.to("pro")]).where(c.id.eq(2))
  let changed = up.run(pool)?
  let nothing = pg.update(c).set([]).every_row().run(pool)?
  let after = up.returning(Customer.columns(c)).rows(pool)?
  print("updated ${changed}, nothing ${nothing}, returned ${after.map(fn(c: Customer) -> String { c.plan }).join(",")}")
  let undone: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] with Db, Stdio {
    let _ = pg.delete(o).every_row().run(tx)?
    let left = pg.select(Order.columns(o)).from(o).rows(tx)?
    // It fails, so the rows come back.
    print("in a transaction ${left.len()}")
    tx.one(t"select id from ayu_qb_orders")
  })
  print("undone ${undone.is_err()}, after it ${ids(pool, fn(o) { o.id.gt(0) })?.len()}")

  let (a, b) = (Order.as("a"), Order.as("b"))
  let twos = pg.select(Two.columns(a, b)).from(a).join(b, a.customer_id.same(b.customer_id)).where(db.expr(t"${a.id.sql()} < ${b.id.sql()}")).order_by(a.id.asc()).order_by(b.id.asc()).rows(pool)?
  print("a table joined to itself ${twos.map(fn(t: Two) -> String { "${t.id}<${t.other}" }).join(" ")}")
  let pairs: Array[(Int, Int)] = pg.select((o.id, c.id)).from(o).join(c, o.customer_id.same(c.id)).where(o.total.ge(10)).order_by(o.id.asc()).rows(pool)?
  let small: Option[(Int, Int)] = pg.select((o.id, o.total)).from(o).where(o.total.lt(10)).maybe(pool)?
  print("tuples ${pairs.map(fn((a, b)) -> String { "${a}=${b}" }).join(" ")}, gone ${match small { Some((a, b)) => "(${a}, ${b})", None => "none" }}")
  let theirs = pg.select(o.id).from(o).where(o.customer_id.same(c.id))
  let big = customers(pool, pg.exists(theirs.where(o.total.gt(30))))?
  let without = customers(pool, db.not(pg.exists(theirs)))?
  let with_some = customers(pool, c.id.in(pg.select(o.customer_id).from(o)))?
  let most = pg.select(pg.max(o.total)).from(o).where(o.customer_id.same(c.id))
  let mosts: Array[(Int, Option[Int])] = pg.select((c.id, most.value())).from(c).order_by(c.id.asc()).rows(pool)?
  let said = mosts.map(fn((id, m)) -> String { "${id}=${match m { Some(n) => "${n}", None => "none" }}" }).join(" ")
  print("exists ${big}, not ${without}, in ${with_some}, most ${said}")
  let (all, owners) = (pg.select(o.id).from(o), pg.select(o.customer_id).from(o))
  // The orders are 1 to 4, and their customers 1, 1, 1 and 2.
  let union = all.union(owners).order_by(o.id.asc()).rows(pool)?
  let union_all = all.where(o.id.le(2)).union_all(owners).total(pool)?
  let intersect = all.intersect(owners).order_by(o.id.asc()).rows(pool)?
  let except = all.except(owners).order_by(o.id.asc()).rows(pool)?
  let except_all = all.union_all(pg.select(o.id).from(o).where(o.id.eq(1))).except_all(pg.select(o.id).from(o).where(o.id.le(2))).order_by(o.id.asc()).rows(pool)?
  print("union ${union}, all ${union_all}, intersect ${intersect}, except ${except}, except all ${except_all}")
  let sized = pg.select((o.id, o.total)).from(o)
  let ranked = sized.where(o.total.gt(10)).union(sized.where(o.total.le(10))).order_by(o.total.desc()).limit(2)
  let top = ranked.rows(pool)?.map(fn((id, total)) -> String { "${id}:${total}" }).join(" ")
  let some = customers(pool, c.id.in(owners.union(all.where(o.id.eq(2)))))?
  print("by what was selected ${top}, of ${ranked.total(pool)?}, some ${some}")
  let next = pg.select(o.id).from(o).order_by(o.id.asc()).limit(1)
  let locks = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[String, db.Error] with Db {
    let mine = next.for_update().one(tx)?
    let other = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] with Db { next.for_update().skip_locked().one(tx) })?
    let waited: Result[Int, db.Error] = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Int, db.Error] with Db { next.for_update().nowait().one(tx) })
    Ok("locked ${mine}, skipped to ${other}, at once ${waited.is_err()}")
  })?
  let shared = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db {
    let _ = next.for_share().rows(tx)?
    pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db { next.for_share().nowait().rows(tx) })
  })?
  print("${locks}, shared ${shared}")
  // A lock of the orders alone leaves their customers free.
  let joined = pg.select((o.id, c.plan)).from(o).join(c, o.customer_id.same(c.id)).where(o.id.eq(1))
  let alone = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[String, db.Error] with Db {
    let _ = joined.for_update().of(o).rows(tx)?
    let theirs = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db { pg.select(c.id).from(c).for_update().nowait().rows(tx) })
    let mine = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db { pg.select(o.id).from(o).where(o.id.eq(1)).for_update().nowait().rows(tx) })
    Ok("of the orders: customers free ${theirs.is_ok()}, the order held ${mine.is_err()}")
  })?
  // The rows of a left join that may be null cannot be locked, and those of its own table can.
  let lefts = pg.select(o.id).from(o).left_join(c, o.customer_id.same(c.id)).where(o.id.eq(1))
  let refused = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db { lefts.for_update().rows(tx) }).is_err()
  let own = pool.transaction(fn(tx: db.Tx[db.Main]) -> Result[Array[Int], db.Error] with Db { lefts.for_update().of(o).rows(tx) })?
  print("${alone}, a left join refused ${refused}, of its own table ${own}")
  // Rows of a query inserted, as many as it gives.
  let copied = pg.insert(o).columns((o.customer_id, o.total, o.note)).select(pg.select((o.customer_id, o.total, o.note)).from(o).where(o.total.ge(40))).returning(o.total).rows(pool)?
  let _ = pg.delete(o).where(o.id.in(pg.select(o.id).from(o).order_by(o.id.desc()).limit(copied.len()))).run(pool)?
  print("copied ${copied}")
  let taken = pg.update(o).set([o.note.to(Some("taken"))]).where(o.id.in(next.for_update().skip_locked())).returning(o.id).rows(pool)?
  let back = pg.update(o).set([o.note.to(None)]).where(o.id.in(taken)).run(pool)?
  print("taken ${taken}, undone ${back == 1}")
  let spent = pg.select(Spent.columns(customer_id: o.customer_id, orders: pg.count(), most: pg.max(o.total))).from(o).where(o.total.gt(0)).group_by(o.customer_id).as("spent")
  let sums = fn(q: pg.Query[db.Main, (Int, Int, Option[Int])]) -> Result[String, db.Error] with Db {
    let rows = q.order_by(c.id.asc()).rows(pool)?
    Ok(rows.map(fn((id, n, most)) -> String { "${id}=${n}/${most.unwrap_or(0)}" }).join(" "))
  }
  let inline = sums(pg.select((c.id, spent.orders, spent.most)).from(c).join(spent, spent.customer_id.same(c.id)))?
  // Once before the statement, with a value in it, for a join and a query inside.
  let mean: db.Expr[Int] = db.expr(t"(select avg(${spent.orders.sql()}) from ${spent.source()})")
  let before = pg.with(spent).select((c.id, spent.orders, spent.most)).from(c).join(spent, spent.customer_id.same(c.id))
  let busy = before.where(db.expr(t"${spent.orders.sql()} > ${mean.sql()}")).rows(pool)?
  let dear = pg.select(Order.columns(o)).from(o).order_by(o.total.desc()).limit(1).as("dear")
  let top: Array[(Int, String)] = pg.with(spent).with(dear).select((dear.id, c.plan)).from(dear).join(c, dear.customer_id.same(c.id)).where(c.id.in(pg.select(spent.customer_id).from(spent))).rows(pool)?
  let whole = pg.select(Order.columns(o)).from(o)
  let both = whole.where(o.total.gt(10)).union(whole.where(o.total.le(10))).as("both")
  let n = pg.select(pg.count()).from(both).one(pool)?
  print("spent ${inline}, the same with ${sums(before)? == inline}, over the mean ${busy.map(fn((id, _, _)) -> Int { id })}, dear ${top}, both ${n}")
  windows(pool)?
  operators(pool)?
  json_and_arrays(pool)?
  more_operators(pool)?
  within_groups(pool)?
  several_groupings(pool)?
  merges(pool)?
  old_and_new(pool)?
  seldom(pool)?
  rows_of_functions(pool)?
  json_as_a_table(pool)?
  ranges(pool)?
  forms(pool)?
  some_conflicts(pool)?
  for_each(pool)?
  by_others(pool)?
  trees(pool)?
  let gone = pg.delete(o).where(o.total.lt(10)).returning(Order.columns(o)).rows(pool)?
  print("deleted ${gone.map(fn(o: Order) -> Int { o.id })}, left ${ids(pool, fn(o) { o.id.gt(0) })?.len()}")
  print("every row ${pg.delete(o).every_row().run(pool)?}")
  let _ = pool.run(t"create unique index on ayu_qb_customers (email)")?
  let new = Customer.as("excluded")
  let row = [c.email.to(PII.new("cy@example.com")), c.plan.to("max")]
  let kept = pg.insert(c).values([row]).on_conflict(c.email).do_nothing().run(pool)?
  let updated: Array[(Int, String)] = pg.insert(c).values([row]).on_conflict(c.email).do_update([c.plan.to_expr(new.plan)]).returning((c.id, c.plan)).rows(pool)?
  let added = pg.insert(c).values([[c.email.to(PII.new("di@example.com"))]]).on_conflict(c.email).do_nothing().run(pool)?
  print("there: nothing ${kept}, updated ${updated.map(fn((id, plan)) -> String { "${id}=${plan}" }).join(" ")}, new ${added}")
  let missing = pg.insert(o).values([[o.total.to(1)]]).run(pool)
  print("missing a required column: ${missing.is_err()}")
  // A change as a table of the statement: an order moved to a new row by one statement.
  let someone = pg.select(c.id).from(c).order_by(c.id.asc()).limit(1).one(pool)?
  let _ = pg.insert(o).values([[o.customer_id.to(someone), o.total.to(40)]]).run(pool)?
  let last = pg.select(o.id).from(o).order_by(o.id.desc()).limit(1)
  let gone = pg.delete(o).where(o.id.in(last)).returning(Moved.columns(o)).as("gone")
  let moved = pg.with(gone).insert(o).columns((o.customer_id, o.total, o.note)).select(pg.select((gone.customer_id, gone.total, gone.note)).from(gone)).returning(o.total).rows(pool)?
  // One in a query inside, not in `with`: it runs, and the statement reads the rows as they were.
  let noted = pg.update(o).set([o.note.to(Some("seen"))]).where(o.id.in(last)).returning(Moved.columns(o)).as("noted")
  let before = pg.select(o.note).from(o).where(o.id.in(pg.select(noted.id).from(noted))).rows(pool)?
  let after = pg.select(o.note).from(o).where(o.id.in(last)).rows(pool)?
  let _ = pg.update(o).set([o.note.to(before.get(0).unwrap_or(None))]).where(o.id.in(last)).run(pool)?
  let shown = fn(notes: Array[Option[String]]) -> String { notes.map(fn(n: Option[String]) -> String { n.unwrap_or("none") }).join(" ") }
  print("moved ${moved}, the statement read ${shown(before)}, after it ${shown(after)}")
  let _ = pool.run(t"drop table ayu_qb_orders")?
  let _ = pool.run(t"drop table ayu_qb_customers")?
  let _ = pool.run(t"drop table ayu_qb_products")?
  Ok(())
}

pub fn main() with Db, Stdio = match go() {
  Ok(_) => {}
  Err(e) => print("${e}")
}
"#;

/// The functions that x/pggen writes, in statements: what they give is known
/// without a type written, also inside another one, and is an `Option` where an
/// argument may be null.
#[test]
fn functions_of_postgres_in_statements() {
    let program = Program::new("pg", FUNCTIONS);
    let (ok, out, err) = program.ayu("run");
    assert!(ok, "{out}{err}");
    let said: Vec<&str> = out.lines().collect();
    assert_eq!(
        said,
        [
            r#"left("c"."email", cast($1 as integer)), strpos("c"."note", $2)"#,
            r#"round(avg("c"."id")), mod("c"."id", $1)"#,
            r#"length(lower("c"."email"))"#,
            r#"round(avg("c"."id"), cast($1 as integer)), substring("c"."email", cast($2 as integer), cast($3 as integer)), substring("c"."note", cast($4 as integer))"#,
            r#"select "c"."id" as "c0" from "customers" as "c" where ((length(lower("c"."email")) > $1))"#,
        ],
        "{err}"
    );
    for (wrong, says) in [
        (
            r#"pg.lower(c.id).eq("a")"#,
            "type Int does not implement trait",
        ),
        (
            "pg.sqrt(c.email).gt(1.0)",
            "type String does not implement trait",
        ),
        (r#"pg.left(c.email).eq("a")"#, "takes 2 argument(s)"),
    ] {
        let main = FUNCTIONS.replace("pg.length(pg.lower(c.email)).gt(3)", wrong);
        let (ok, _, err) = Program::new("pg-wrong", &main).ayu("check");
        assert!(!ok && err.contains(says), "{wrong}: {err}");
    }
}

const FUNCTIONS: &str = r#"import "pg"
import "std/db"

@table("customers")
struct Customer derives Table, Row { id: Int, email: String, note: Option[String] }

fn shown[T](q: pg.Query[db.Main, T]) -> String {
  let text = q.sql().text()
  let list = text.split(" from ").get(0).unwrap_or("").replace("select ", "")
  (0..3).to_list().fold(list, fn(t: String, i: Int) -> String { t.replace(" as \"c${i}\"", "") })
}

pub fn main() with Stdio {
  let c = Customer.as("c")
  let cut: pg.Query[db.Main, (String, Option[Int])] = pg.select((pg.left(c.email, 3), pg.strpos(c.note, "@"))).from(c)
  print(shown(cut))
  print(shown(pg.select((pg.round(pg.avg(c.id)), pg.mod(c.id, 2))).from(c)))
  print(shown(pg.select(pg.length(pg.lower(c.email))).from(c)))
  let cents: pg.Query[db.Main, (Option[Decimal], String, Option[String])] = pg.select((pg.round((pg.avg(c.id), 2)), pg.substring((c.email, 1, 3)), pg.substring((c.note, 2)))).from(c)
  print(shown(cents))
  print(pg.select(c.id).from(c).where(pg.length(pg.lower(c.email)).gt(3)).sql().text())
}
"#;

/// Every function that x/pggen writes is one that Postgres has, for the types
/// Ayu sends, and gives the type that is written, when `AYU_DB_TEST_URL` names
/// a Postgres. Those of a newer version than its own are left out.
#[test]
fn functions_are_those_of_postgres() {
    let url = std::env::var("AYU_DB_TEST_URL").ok();
    let main = EACH_FUNCTION.replace("<url>", url.as_deref().unwrap_or("postgres://none"));
    let program = Program::new("each", &main);
    std::fs::copy(
        "x/querybuilder/pg/functions.tsv",
        program.0.join("functions.tsv"),
    )
    .unwrap();
    let (ok, _, err) = program.ayu("check");
    assert!(ok, "{err}");
    if url.is_none() {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    }
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg("main.ayu")
        .current_dir(&program.0)
        .output()
        .unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    let (last, wrong) = said
        .trim_end()
        .rsplit_once('\n')
        .map_or((said.trim_end(), ""), |(w, l)| (l, w));
    assert_eq!(wrong, "", "{err}");
    let asked: usize = last
        .strip_prefix("asked ")
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{said}{err}"));
    assert!(asked > 400, "{said}");
}

const EACH_FUNCTION: &str = r#"import "std/db"

fn each(pool: db.Pool[db.Main], lines: Array[String]) -> Result[Int, db.Error] with Db, Stdio {
  let version: Int = pool.one(t"select cast(current_setting('server_version_num') as integer) / 10000")?
  var asked = 0
  for line in lines {
    match line.split("\t") {
      [since, call, gives] => if since.to_int().unwrap_or(0) <= version {
        asked = asked + 1
        let sql = db.unsafe_sql("select cast(pg_typeof((select ${call} where false)) as text) || ' ' || cast(cast('${gives}' as regtype) as text)")
        let types: Result[String, db.Error] = pool.one(sql)
        match types {
          Ok(t) => match t.split_once(" ") {
            Some(_) => if t != t.substring(0, t.len() / 2) + " " + t.substring(0, t.len() / 2) { print("${call}: ${t}") }
            None => print("${call}: ${t}")
          }
          Err(e) => print("${call}: ${e}")
        }
      }
      _ => {}
    }
  }
  Ok(asked)
}

pub fn main() with Db, Fs, Stdio {
  let lines = match read_file("functions.tsv") {
    Ok(text) => text.lines()
    Err(e) => {
      print("${e}")
      []
    }
  }
  match db.pool(Secret.new("<url>")).open().and_then(fn(pool) { each(pool, lines) }) {
    Ok(n) => print("asked ${n}")
    Err(e) => print("${e}")
  }
}
"#;
