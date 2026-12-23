//! `x/pgtables` against a real Postgres, when `AYU_DB_TEST_URL` names one: what it writes
//! compiles, is as `ayu fmt` leaves it, and names the constraints as the errors do. What
//! it writes of which table is tested beside it, in its `main.ayu`.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What `ayu <args>` says with `DATABASE_URL` set: whether it ended well, and both outputs.
fn ayu(args: &[&str], url: &str) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(args)
        .env("DATABASE_URL", url)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(text).unwrap())
}

fn run(dir: &Path, name: &str, url: &str, src: &str) -> (bool, String) {
    let file = dir.join(name);
    std::fs::write(&file, src).unwrap();
    ayu(&["run", file.to_str().unwrap()], url)
}

/// A program that does `body` on the pool `pool`.
fn program(imports: &str, body: &str) -> String {
    format!(
        r#"import "std/config"
import "std/db"
import "std/json"
{imports}
struct Settings derives FromJson {{ url: Secret[String] }}

fn go(url: Secret[String]) -> Result[(), db.Error] with Db, Stdio {{
  let pool = db.pool(url).max_connections(1).open()?
{body}
  Ok(())
}}

pub fn main() -> Int with Env, Db, Stdio {{
  let settings: Result[Settings, json.Error] = config.read_prefixed("DATABASE_")
  match settings {{
    Ok(s) => match go(s.url) {{
      Ok(_) => 0
      Err(e) => {{
        print("${{e}}")
        1
      }}
    }}
    Err(_) => 1
  }}
}}
"#
    )
}

const SCHEMA: &[&str] = &[
    "create table tenants (id bigint generated always as identity primary key, name text not null unique)",
    "create table customers (id bigint generated always as identity primary key, tenant_id bigint not null references tenants on delete restrict, email text not null, plan text not null default 'free' constraint \"Customers Plan\" check (plan in ('free', 'pro')), type text)",
    "create unique index customers_email on customers (tenant_id, lower(email))",
    "create table events (id bigint constraint events_key primary key) partition by range (id)",
    "create table events_1 partition of events for values from (0) to (100)",
    "create table notes (event_id bigint constraint notes_event references events)",
    "create schema billing",
    "create table billing.invoices (id uuid primary key, total numeric not null)",
];

/// A type of the program's for a column: one more plan than the database allows.
const PLAN: &str = r#"import "std/db"
import "std/json"

@json(names: "kebab-case")
pub enum Plan derives Json, Show, Eq { Free, Pro, Gold }

impl Hole[db.Part] for Plan {
  fn hole(self) -> db.Part = match self {
    Free => "free".hole()
    Pro => "pro".hole()
    Gold => "gold".hole()
  }
}
"#;

const USE: &str = r#"
  let (t, c) = (tables.Tenant.as("t"), tables.Customer.as("c"))
  let why = fn(r: Result[Int, db.Error]) -> String { match r {
    Ok(n) => "ok ${n}"
    Err(db.Unique(name)) if name == tables.tenants_name_key => "the name is taken"
    Err(db.Unique(name)) if name == tables.customers_email => "the email is taken"
    Err(db.ForeignKey(name)) if name == tables.customers_tenant_id_fkey => "a customer and a tenant"
    Err(db.Check(name)) if name == tables.customers_plan => "no such plan"
    Err(db.ForeignKey(name)) if name == tables.notes_event => "no such event"
    Err(e) => "other: ${e}"
  } }
  print(why(pg.insert(t).values([[t.name.to("acme")]]).run(pool)))
  print(why(pg.insert(t).values([[t.name.to("acme")]]).run(pool)))
  let id = pg.select(t.id).from(t).one(pool)?
  let add = fn(tenant: Int, email: String, of: plan.Plan) -> Result[Int, db.Error] with Db { pg.insert(c).values([[c.tenant_id.to(tenant), c.email.to(PII.new(email)), c.plan.to(of)]]).run(pool) }
  print(why(add(id, "a@example.com", plan.Pro)))
  print(why(add(id, "A@example.com", plan.Pro)))
  print(why(add(id + 100, "a@example.com", plan.Pro)))
  print(why(add(id, "b@example.com", plan.Gold)))
  print(why(pg.delete(t).every_row().run(pool)))
  let n = tables.Note.as("n")
  print(why(pg.insert(n).values([[n.event_id.to(Some(5))]]).run(pool)))
"#;

#[test]
fn a_database_as_ayu() {
    let Ok(url) = std::env::var("AYU_DB_TEST_URL") else {
        eprintln!("skipped: AYU_DB_TEST_URL is not set");
        return;
    };
    // A database of its own: the tables of other tests are not in it.
    let name = format!("ayu_pgtables_{}", std::process::id());
    let own = format!("{}/{name}", url.rsplit_once('/').unwrap().0);
    let dir = Dir(std::env::temp_dir().join(&name));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(dir.0.join("pg")).unwrap();
    std::fs::create_dir_all(dir.0.join("tables")).unwrap();
    std::fs::create_dir_all(dir.0.join("app/plan")).unwrap();
    std::fs::write(dir.0.join("app/plan/plan.ayu"), PLAN).unwrap();
    for file in [
        "pg/statements.ayu",
        "pg/functions.ayu",
        "pg/window.ayu",
        "pg/operators.ayu",
    ] {
        std::fs::copy(format!("x/querybuilder/{file}"), dir.0.join(file)).unwrap();
    }
    std::fs::write(
        dir.0.join("ayu.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[standards]\notel = \"1.45\"\n\n[tool.pgtables]\nfile = \"tables/tables.ayu\"\n\n[tool.pgtables.tables.customers]\npii = [\"email\"]\ntypes = { plan = \"app/plan.Plan\" }\n",
    )
    .unwrap();
    let statements = |all: &[&str]| {
        let lines: Vec<String> = all
            .iter()
            .map(|s| format!("  let _ = pool.run(t\"{}\")?", s.replace('"', "\\\"")))
            .collect();
        program("", &lines.join("\n"))
    };
    let create = format!("create database {name}");
    let (ok, said) = run(&dir.0, "create.ayu", &url, &statements(&[&create]));
    assert!(ok, "{said}");

    // Asserted once the database is dropped again.
    let result =
        std::panic::catch_unwind(|| pulled(&dir.0, &own, &statements(SCHEMA), &statements));
    let drop = format!("drop database {name} with (force)");
    let (ok, said) = run(&dir.0, "drop.ayu", &url, &statements(&[&drop]));
    if let Err(e) = result {
        std::panic::resume_unwind(e);
    }
    assert!(ok, "{said}");
}

fn pulled(dir: &Path, url: &str, schema: &str, statements: &dyn Fn(&[&str]) -> String) {
    let (ok, said) = run(dir, "schema.ayu", url, schema);
    assert!(ok, "{said}");
    let file = dir.join("tables/tables.ayu");
    let tables = file.to_str().unwrap();
    let config = dir.join("ayu.toml");
    let config = config.to_str().unwrap();
    let pull = ["run", "x/pgtables/main.ayu", "--", "--config", config];
    let check = [
        "run",
        "x/pgtables/main.ayu",
        "--",
        "--check",
        "--config",
        config,
    ];
    let (ok, _) = ayu(&check, url);
    assert!(!ok, "there is no file yet");
    let (ok, said) = ayu(&pull, url);
    assert!(ok, "{said}");
    let text = std::fs::read_to_string(&file).unwrap();
    for part in [
        "@table(\"billing.invoices\")\npub struct Invoice derives Table, Row {\n  id: uuid.Uuid\n  total: Decimal\n}\n",
        "  email: PII[String]\n  plan: plan.Plan\n",
        "// customers: check\npub const customers_plan: String = \"Customers Plan\"\n",
        "// customers: unique\npub const customers_email: String = \"customers_email\"\n",
        "// events: unique (id), without a constant",
    ] {
        assert!(text.contains(part), "no {part}\nin {text}");
    }
    assert!(!text.contains("events_1"), "{text}");
    let (ok, said) = ayu(&["fmt", "--check", tables], url);
    assert!(ok, "{said}\n{text}");
    let (ok, said) = ayu(&check, url);
    assert!(ok, "{said}");

    let uses = program(
        "import \"app/plan\"\nimport \"pg\"\nimport \"tables\"\n",
        USE,
    );
    let (ok, said) = run(dir, "use.ayu", url, &uses);
    assert!(ok, "{said}\n{text}");
    assert_eq!(
        said.lines().collect::<Vec<_>>(),
        [
            "ok 1",
            "the name is taken",
            "ok 1",
            "the email is taken",
            "a customer and a tenant",
            "no such plan",
            "a customer and a tenant",
            "no such event",
        ]
    );
    // A name mistyped, or of a constraint that is gone, does not compile.
    let typo = uses.replace("tables.customers_email ", "tables.customers_emial ");
    assert_ne!(typo, uses);
    let (ok, said) = run(dir, "typo.ayu", url, &typo);
    assert!(!ok && said.contains("customers_emial"), "{said}");
    let gone = statements(&["drop index customers_email"]);
    let (ok, said) = run(dir, "gone.ayu", url, &gone);
    assert!(ok, "{said}");
    let (ok, said) = ayu(&check, url);
    assert!(!ok && said.contains("write it again"), "{said}");
    let (ok, said) = ayu(&pull, url);
    assert!(ok, "{said}");
    let (ok, said) = run(dir, "use.ayu", url, &uses);
    assert!(!ok && said.contains("customers_email"), "{said}");
}
