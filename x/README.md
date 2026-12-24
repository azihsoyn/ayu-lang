# x

Tools that are built on Ayu and are not part of it, in the way of Go's `golang.org/x`.

- They are Ayu programs that use what the compiler writes out (`ayu endpoints`, for one)
  or what a project says of itself (`ayu.toml`), not the compiler itself: `ayu` knows nothing of them, and they are not in `SPEC.md`.
- They may change, or go, without the language changing. What they read is the language's
  and is kept: a tool here is also an example of how to write one elsewhere, in any
  language.
- CI formats, lints and tests them, so a change to the language that breaks one is seen.

| Tool | What it does |
| --- | --- |
| [openapi](openapi) | An OpenAPI 3.1 document from the list of `ayu endpoints` |
| [map](map) | A map of services, as a Mermaid flowchart, from the `[net]` of each one's `ayu.toml` |
| [matrix](matrix) | Dense matrices of `Float`, and linear systems solved by Cholesky, LU and least squares by QR |
| [ulid](ulid) | ULIDs: a package to make, read and order them, and a tool that does it from the command line |
| [jsonschema](jsonschema) | JSON Schemas of Ayu types, for a model asked to write values of them |
| [querybuilder](querybuilder) | SQL statements built from tables and structs, checked by their types: a package over `std/db` |
| [pggen](pggen) | Postgres's functions as a package for `querybuilder`, written from the catalogs in Postgres's source |
| [pgtables](pgtables) | The tables of a Postgres as structs, and the names of its constraints as constants |
| [otelview](otelview) | The runs of `ayu test` and `ayu bench`, sent over OpenTelemetry, in the terminal |

## openapi

```sh
ayu endpoints examples/api/main.ayu > endpoints.json
ayu run x/openapi/main.ayu -- endpoints.json "Todos" 1.0.0 > openapi.json
```

[openapi/example.json](openapi/example.json) is what it writes for `examples/api`.

| In the list | In the document |
| --- | --- |
| an endpoint | an operation: its name is the `operationId`, and `/todos/:id` is `/todos/{id}` |
| what its path and its query are read as (`http.Path[T]`, `http.Query[T]`) | parameters, one for each field of `T` |
| its body (`http.Body[T]`) | the `requestBody`, as `application/json` |
| what it gives, and its status | the response of that status; a 204 has no content |
| every other answer | the `default` response: a problem (RFC 9457), `application/problem+json` |
| a struct | an `object` schema in `components`; `additionalProperties: false` if it is strict |
| an enum of names | a `string` with an `enum` |
| an enum that holds values | a `oneOf` of objects with the name in `type` and what is held in `value` |
| an `Option` | `anyOf` the type and `null`; as a parameter, one that is not required |
| a type with type parameters | written out where it is used, with what they stand for: OpenAPI has no such types |
| `json.Value`, or a type whose JSON is written by hand | any value (`{}`) |

## map

```sh
ayu run x/map/main.ayu -- services/web/ayu.toml services/todos/ayu.toml services/billing/ayu.toml > map.mmd
```

Each argument is the `ayu.toml` of one service's project (or its directory, which is read
as the `ayu.toml` in it). A service is a project of its own, as `[net]` is a project's:

```text
services/
  web/      ayu.toml  main.ayu
  todos/    ayu.toml  main.ayu
  billing/  ayu.toml  main.ayu
```
 The service's name is its package's, and where it
listens and connects is the `[net]` of its `ayu.toml` (the list the host holds it to), so
there is nothing to build first. `todos@10.0.0.7` says the host the others reach it by,
when that is not its name. [map/example.mmd](map/example.mmd) is what it writes for
[map/example/web/ayu.toml](map/example/web/ayu.toml) and `examples/api/ayu.toml@127.0.0.1`:

```mermaid
flowchart LR
  svc_web["web<br/>listens on :443"]
  svc_api["api<br/>listens on 127.0.0.1:8080"]
  out_db_internal_5432[("db.internal:5432")]
  out_api_example_com_443(["api.example.com:443"])
  svc_web -->|"127.0.0.1:8080"| svc_api
  svc_web --> out_db_internal_5432
  svc_web --> out_api_example_com_443
```

| In `ayu.toml` | In the map |
| --- | --- |
| `[package]`'s `name` | the service's box, and the host the others reach it by unless `@host` says another |
| `[net]`'s `listen` | its box says where it listens |
| a peer of `[net]`'s `connect` whose host is another service's, or begins with it and a dot, and whose port that service listens on | an arrow to that service, with the peer on it |
| a peer with `*` (`*.internal:8080`) | a dotted arrow to every service that listens on that port |
| any other peer | a node outside the services: a database for the ports 5432 and 3306, a rounded box otherwise |
| no `[net]` | the box says it is not limited: where it goes is not known before it runs |

The arrows are what a service may do, not what it did. Which service a peer is, is read
from names and ports alone, so a peer reached through a load balancer or by another name
is drawn outside.

## ulid

```sh
ayu run x/ulid/main.ayu -- -n 3                        # three new ULIDs, each after the one before
ayu run x/ulid/main.ayu -- 01ARZ3NDEKTSV4RRFFQ69G5FAV  # its time, and the UUID of its bits
```

The package is [ulid/ulid.ayu](ulid/ulid.ayu), imported as
`"github.com/azihsoyn/ayu-lang/x/ulid/ulid"`. ULIDs are not an RFC, so they are not a
standard package: `std/uuid`'s `uuid.v7()` is the RFC's way to an ID that sorts by time.

| | |
| --- | --- |
| `ulid.new()` | a ULID of now, `with Random, Clock`: every one a process makes is after the ones before, from any task (the rest of the millisecond is in the first 20 of the 80 random bits, from `Time.now_unique()`, as `uuid.v7()` does) |
| `ulid.parse(text)` | 26 characters of Crockford's base32 in either case, the first `0` to `7`; `I`, `L`, `O` and `U` are errors, not read as digits, so one ULID has one text |
| `"${id}"`, `id.time()`, `id.to_bytes()` | in capitals; its milliseconds as a `Time`; its 16 bytes |
| `id.to_uuid()`, `ulid.from_uuid(u)` | the same 128 bits as a `uuid.Uuid`, for a `uuid` column of Postgres, which orders them the same |
| `==`, `<`, JSON | by the bits, which is the order of the text and the times; read and written as text |

Every text of 302 values (random ones, all zeros, all ones) is what a reference
encoder in JavaScript writes, and reads back to the same bits.

## matrix

```sh
ayu run x/matrix/main.ayu      # a parabola fitted to points by least squares
```

The package is [matrix/matrix.ayu](matrix/matrix.ayu), imported as
`"github.com/azihsoyn/ayu-lang/x/matrix/matrix"`. A vector is an `Array[Float]`; a
matrix is a value, changed in place where nothing else refers to it.

| | |
| --- | --- |
| `matrix.from_rows(rows)`, `zeros`, `identity` | rows of one length, or `Err(Shape(...))` |
| `a.at(i, j)`, `set`, `row`, `col`, `transpose`, `scale` | an index out of range fails the `requires`, as `Array.at` does |
| `a.add(b)`, `sub`, `mul`, `mul_vec` | `Err(Shape(...))` when the shapes do not agree |
| `g.add_outer(x, y)` | `g + x yᵀ`: the normal equations of a fit, a row at a time |
| `matrix.cholesky(g)`, `c.solve(b)`, `c.det()` | a symmetric positive definite matrix, or `Err(NotPositiveDefinite)` |
| `matrix.lu(a)`, `f.solve(b)`, `f.det()` | partial pivoting; `Err(Singular)` for a pivot no larger than rounding, where LAPACK and NumPy refuse only an exact 0 |
| `matrix.least_squares(x, y)` | Householder QR, which keeps the digits the normal equations lose (Hilbert's matrix of 8 is one the tests solve) |

200 random problems (Cholesky, LU and least squares, up to 8 unknowns) give what
gonum gives to within 1e-13, and the same determinants.

## jsonschema

```sh
ayu run x/jsonschema/main.ayu      # the schema of a catalog of parts a model may draw
```

The package is [jsonschema/jsonschema.ayu](jsonschema/jsonschema.ayu), imported as
`"github.com/azihsoyn/ayu-lang/x/jsonschema/jsonschema"`. It writes what `derives Json`
says a type is made of (`json.Shape`) as a JSON Schema, for a model asked to write a
value of the type: a structured output, or the parts a generated page may use. What the
model writes is read with `json.read`, whose error says where it went wrong, to be sent
back; with `@json(strict)` on the types, a field the model made up is one such error. JSON Schema has many versions, and each model's API takes a part of one, so it is
not a standard package.

| | |
| --- | --- |
| `jsonschema.of_type(fn(x: Widget) -> () {})`, `jsonschema.of(shape)` | draft 2020-12, in the part the APIs below share |
| `jsonschema.openai(shape)` | OpenAI's Structured Outputs: every field required, the whole an object (an enum goes in a field of a struct), or `Err` saying so |
| `jsonschema.claude(shape)` | Claude's structured outputs: no type that holds itself, or `Err` saying which does |
| `jsonschema.gemini(shape)` | Gemini's `responseJsonSchema`: every field required, as its guide asks |
| `jsonschema.order_notes(shape)` | where a type's order keeps a streamed answer from showing as it comes, and what to move (below) |
| a struct or enum without type parameters | one of `$defs`, by its name, so a tree of them refers to itself; for an API, the whole is the type itself, not a `$ref` |
| a struct | an `object` that takes no other keys; a field of `Option` is not required, except where every field is |
| an enum of names | a `string` with an `enum` of them |
| an enum that holds values | an `anyOf` (not `oneOf`, which Claude refuses) of objects with the name in `type`, an `enum` of one, and what is held in `value` |
| an `Option` | `anyOf` the type and `null` |
| a type with type parameters, `json.Value`, or one whose JSON is written by hand | as it is used, or any value (`{}`) |

A model writes the fields in the schema's order (OpenAI's and Gemini's APIs keep it), and
`json.read_partial` shows a part of a streamed answer once its required fields have all
come. So `Note(body: String, tone: Tone)` shows nothing until its body is whole, and
`Note(tone: Tone, body: String)` shows at once, its body growing. `order_notes` names the
first kind: a required field after a list, or after text when the field does not grow (a
choice, a number, a part). Which of two texts is the long one, a type does not say, so
text before text or a list is not noted.

## querybuilder

```sh
ayu run x/querybuilder/main.ayu      # some statements, and what they are in SQL
```

Each database has a package of its own, as each has its own SQL. There is one so far,
[querybuilder/pg](querybuilder/pg) for Postgres, imported as
`"github.com/azihsoyn/ayu-lang/x/querybuilder/pg"`. `std/db` has what every database has:
`derives Table`, `derives Row`, a pool and its statements as templates, and what is said of
a column (`eq`, `in`, `and`, `desc`). This writes statements with them, in SQL's words and
SQL's order.

```ayu fragment
struct Line = Order pick(id, total) + Customer pick(email) derives Row

fn lines(pool: db.Pool[db.Main], plan: String) -> Result[Array[Line], db.Error] with Db {
  let o = Order.as("o")
  let c = Customer.as("c")
  pg.select(Line.columns(o, c))
    .from(o)
    .join(c, o.customer_id.same(c.id))
    .where(c.plan.eq(plan).and(o.total.gt(100)))
    .order_by(o.total.desc())
    .limit(20)
    .rows(pool)
}
```

What is selected is the fields of `Line`, from the tables given. Where a field is not a
column, the query says what each is:

```ayu fragment
struct PerPlan derives Row { plan: String, orders: Int, total: Option[Decimal] }

pg.select(PerPlan.columns(plan: c.plan, orders: pg.count(), total: pg.sum(o.total)))
  .from(o)
  .join(c, o.customer_id.same(c.id))
  .group_by(c.plan)
  .rows(pool)
```

A few columns need no struct: a tuple of two to six is read as a tuple of their values, in
that order, and one column as its value.

```ayu fragment
fn totals(pool: db.Pool[db.Main]) -> Result[Array[(Int, Int)], db.Error] with Db {
  let o = Order.as("o")
  pg.select((o.id, o.total)).from(o).rows(pool)
}
```

Nothing tells two columns of one type apart in a tuple; a struct's names do. A column of
a left join may be null, and is said to be: `(c.id, o.total.optional())` is an
`(Int, Option[Int])`, and a struct takes it from a part that is `partial`. In a
`right_join` those are the tables before it, and in a `full_join` both sides.

A column that is not there, a field left out, a value of another type, and a table or a
pool of another database do not compile.

What SQL has a word for is called that word. Only what it writes as a sign has a name of
its own (`eq`, `same` and `to` for `=`, `gt` for `>`), and what is not SQL.

| | |
| --- | --- |
| `select`, `select_distinct`, `from`, `join`, `left_join`, `right_join`, `full_join`, `cross_join`, `where`, `group_by`, `having`, `order_by`, `limit`, `offset` | as in SQL. `where` and `having` add a condition, `order_by` and `group_by` a column |
| `.group_by(pg.rollup((c.plan, o.customer_id)))`, `pg.cube(...)`, `pg.grouping_sets(((a, b), a, ()))` | sums of several kinds in one query: here of each customer, of each plan, and of all. A column that a row is not of is null, so it is selected as `c.plan.optional()`; `pg.grouping(c.plan)` is 1 in such a row, and 0 where a null is the column's own |
| `.rows(pool)`, `.one(pool)`, `.maybe(pool)`, `.total(pool)` | run it, on a `db.Pool` or in a transaction on a `db.Tx`; `total` is how many rows there are without the page. `.sql()` is the statement, a `db.Sql` |
| `eq`, `ne`, `lt`, `le`, `gt`, `ge`, `in` | a column and a value, always a parameter. `eq(None)` is `is null`; `in([])` is no row |
| `ne_expr`, `lt_expr`, `le_expr`, `gt_expr`, `ge_expr` | `<>`, `<`... of two columns, as `same` is their `=`: `c.updated_at.lt_expr(new.updated_at)` |
| `same`, `is_null`, `is_not_null`, `and`, `or`, `db.not(...)` | a column and a column; conditions |
| `like`, `starts_with`, `lower` | text, also a `PII`. What a person typed stands for itself in a pattern by `db.like_exact`: `c.email.like("%" + db.like_exact(typed) + "%")`; `starts_with` does so by itself |
| `between`, `ilike`, `is_distinct_from`, `is_not_distinct_from` | `o.total.between(10, 20)`, of numbers, texts, dates and times; `ilike` is `like` in any case; to be distinct is `<>` where a null is a value like the others |
| `p.data.field("plan")`, `.item(0)`, `.at_path(["of", "0"])`, and `.field_text`, `.item_text`, `.at_path_text` | `->`, `#>`, and as text `->>`, `#>>`, of a `jsonb`: a column whose type is `json.Value`. What is taken from it is an `Option`, and may be asked again: `p.data.field("of").item(0)` |
| `p.data.has_key("plan")`, `.has_any_key([...])`, `.has_all_keys([...])`, `.without("plan")`, `.without_path([...])` | `?`, `?\|`, `?&`, `-` and `#-` of a `jsonb` |
| `p.tags.contains(["new"])`, `.contained_by(...)`, `.overlaps(...)` | `@>`, `<@` and `&&` of an array, with another of the same type, a value or an expression; the first two are of a `jsonb` too. They are operators, not functions, so that a GIN index of the column can serve them |
| `p.tags.concat(["new"])` | `\|\|`: two arrays, texts or `jsonb`, one after the other |
| `o.note.matches("^[0-9]+")`, `.imatches`, `.not_matches`, `.not_imatches` | `~`, `~*`, `!~` and `!~*`: a regular expression of Postgres. What a person typed is not one: search for it with `like` |
| `pg.to_tsvector(o.note).matches_query(pg.plainto_tsquery(typed))` | `@@`: a search in a text |
| `o.at.plus(interval)`, `.minus(interval)`, `a.minus(b)` | `+` and `-` of dates, times and intervals, whose two sides are of different types |
| `a.within(net)`, `.within_or_same(net)` | `<<` and `<<=` of an `inet` |
| `o.total.cast(as: pg.double_precision_type())` | `cast(... as double precision)`. The types are `pg.bigint_type()`, `pg.numeric_type()`, `pg.text_type()` and so on |
| `pg.value("new").same(pg.any(p.tags))`, `pg.all(...)`, `p.tags.element(1)` | `any` and `all` of an array, and the value at a place of it, from 1, as an `Option` |
| `c.plan.collate("C")` | `collate`: in the order of a language, or of the bytes |
| `pg.sum(o.total).distinct()` | `sum(distinct ...)`: an aggregate of values that are different |
| `+`, `-`, `*` | two expressions of one type, `o.price * o.quantity`. A value is one by `pg.value`: `o.price * pg.value(2)`. Division is `o.total.divided_by(2)`, which of whole numbers is one, without the rest; `pg.mod` is the rest |
| `pg.coalesce(o.note, "")`, `pg.nullif(o.total, 0)`, `pg.greatest((a, b))`, `pg.least((a, b))` of two to six | with whether the result may be null: the first here is a `String`, and the second an `Option[Int]` |
| `pg.select_distinct_on(o.customer_id, (o.customer_id, o.id))` | `select distinct on`: the first row of each customer, in the order of the query, which begins with the same: `.order_by(o.customer_id.asc()).order_by(o.id.desc())` |
| `pg.case().when(o.total.ge(100), then: "big").else("small")` | the first condition that holds; the values are of one type. `.end()` in place of `.else(...)` gives an `Option`: null where none holds. The same one in `select` and `group_by` counts the rows of each |
| `o.note.desc().nulls_last()`, `nulls_first()` | where the nulls are in an order |
| `pg.count()`, `pg.count_distinct(o.customer_id)`, `pg.sum(o.total)`, `pg.round((x, 2))` | Postgres's functions, with the types it gives: the `sum` of an `Int` is a `Decimal` ([pggen](#pggen)) |
| `db.expr(t"...")` | anything else SQL has, in any of these places, such as an operator that is not here: `let coded: db.Expr[Bool] = db.expr(t"${o.note.sql()} ~ ${pattern}")`. Its type is what you say, and is not checked |
| `.cross_join(pg.lateral(latest))`, `.left_join(pg.lateral(latest), pg.value(true))` | a query as a table, run for each row of those before it, whose columns it may have: the last three orders of each customer. The second keeps a customer without any |
| `insert(c).values([[c.plan.to("pro")]])` | the rows, each the columns it sets; a column that is not set has its default. Many are `values(plans.map(fn(p) { [c.plan.to(p)] }))` |
| `insert(a).columns((a.id, a.total)).select(q)` | the rows of a query, whose types are the columns', in their order: `q` gives `(Int, Int)` rows here, or it does not compile. A column, or a tuple of two to six |
| `update(c).set([c.plan.to("pro")])`, `delete(c)` | do not run until they say their rows: without `.where(...)` or `.every_row()` there is no `.run` |
| `update(o).set([o.note.to_expr(c.plan.optional())]).from(c)`, `delete(o).using(c)` | another table, or a query by its name, for the `where`, the `set` and the `returning`. Where several of its rows match one that is updated, Postgres takes any of them |
| `.run(pool)`, `.returning(Customer.columns(c)).rows(pool)` | how many rows; or the rows themselves |

**A query in a query.** Its conditions may name the tables of the one it is in:

```ayu fragment
let theirs = pg.select(o.id).from(o).where(o.customer_id.same(c.id)).where(o.total.gt(100))
pg.select(Customer.columns(c)).from(c).where(pg.exists(theirs))

pg.select(c.id).from(c).where(c.id.in(pg.select(o.customer_id).from(o)))

// As a value: one column, and at most one row.
let most = pg.select(pg.max(o.total)).from(o).where(o.customer_id.same(c.id))
pg.select((c.id, most.value())).from(c)      // (Int, Option[Int])
```

**Queries put together**, whose rows are of one type: `union`, `union_all`, `intersect`,
`intersect_all`, `except` and `except_all`, in the order they are written.

```ayu fragment
let sizes = pg.select((o.id, o.total)).from(o)
sizes.where(o.total.lt(10))
  .union(sizes.where(o.total.gt(90)))
  .order_by(o.total.desc())                // order by 2 desc
  .limit(20)
  .rows(pool)
```

What they are ordered by is something the first query selects, and is written as its place
there, since SQL knows no table's name at that point. One with a parameter is not found so,
and is the database's error.

**A query as a table** of another is named with `as`, as a table is. Its columns are the
fields of the struct its rows are, so a column it does not give, or one of another type,
does not compile:

```ayu fragment
struct Spent derives Row { customer_id: Int, orders: Int }

let spent = pg.select(Spent.columns(customer_id: o.customer_id, orders: pg.count()))
  .from(o)
  .group_by(o.customer_id)
  .as("spent")
pg.select((c.plan, spent.orders)).from(c).join(spent, spent.customer_id.same(c.id))
```

It is written out where it is used. `with` writes it once, before the statement, for all
the places that have it, a query inside the statement too:

```ayu fragment
pg.with(spent).select((c.plan, spent.orders)).from(c).join(spent, spent.customer_id.same(c.id))
// with "spent" as (select ...) select ... from "customers" as "c" join "spent" on ...
```

`pg.with(a).with(b)` writes both, and `b` may have `a` as a table. The rows of such a query
are a struct's: the columns of a tuple have no names. A function that takes or gives one
says `SpentColumns[db.Main]`. Its name must not be that of a table the statement has.

**A query that has itself as a table** is a `with recursive`, as for the departments under
one, in a tree. `Branch.as("tree")` is its name and its columns before it is said, and the
query after `union_all` has it as a table:

```ayu fragment
struct Branch derives Row { id: Int, parent_id: Option[Int], name: String }

let tree = Branch.as("tree")
let first = pg.select(Branch.columns(id: d.id, parent_id: d.parent_id, name: d.name))
  .from(d)
  .where(d.id.eq(root))
let next = pg.select(Branch.columns(id: c.id, parent_id: c.parent_id, name: c.name))
  .from(c)
  .join(tree, c.parent_id.same(tree.id.optional()))
pg.with_recursive(tree, first.union_all(next)).select(tree.name).from(tree)
// with recursive "tree" as ((select ...) union all (select ... join "tree" on ...)) select ...
```

Both queries' rows are `Branch`es, or it does not compile. Data with a loop in it, two
departments each under the other, would never end, and `cycle` stops it where a row comes
again. That row is there once more, marked:

```ayu fragment
let looped = pg.cycle_mark(tree.id, "is_cycle")
pg.with_recursive(tree, first.union_all(next))
  .cycle(tree.id, set: looped, using: "path")
  .select(tree.name)
  .from(tree)
  .where(db.not(looped))
// ... cycle "id" set "is_cycle" using "path" select ... where not ("tree"."is_cycle")
```

The rows of such a query are in no order that can be relied on. `search` adds a column to
order them by, as they are on a walk down the tree: `depth first`, each department before
those under it, or `breadth first`, each level before the next:

```ayu fragment
let place = pg.search_mark(tree.id, "place")
pg.with_recursive(tree, first.union_all(next))
  .search_depth_first_by(tree.name, set: place)
  .select(tree.name)
  .from(tree)
  .order_by(place.asc())
// ... search depth first by "name" set "place" select ... order by "tree"."place"
```

`cycle` may follow it.

`with` and `with_recursive` follow each other, in any order: SQL says `recursive` once, for
them all. A table's own struct, which derives `Table`, has the table's `as`; a query of its
rows needs a struct that derives `Row` alone.

**A change as a table**: an `insert`, an `update` or a `delete` with `returning` has `as`
too, and `with` may come before any of them, as rows are moved from one table to another:

```ayu fragment
let gone = pg.delete(o).where(o.total.lt(10)).returning(Moved.columns(o)).as("gone")
pg.with(gone).insert(a).columns((a.id, a.total)).select(pg.select((gone.id, gone.total)).from(gone))
// with "gone" as (delete from ... returning ...) insert into "archive" as "a" ("id", "total") select ...
```

Postgres takes a change only in the `with` of the statement itself, so it is written
there wherever the statement has it: not in `with`, or in a query inside, it is there
all the same, and it runs once. The statement reads the rows as they were before the
change, as Postgres does. A change that has nothing to do (an update that sets nothing)
is a query of no rows.

**Functions over a window** give each row something of the rows beside it, which `over`
says. The newest order of each customer is the one numbered 1, and a query is a table to
choose by that:

```ayu fragment
struct Ranked derives Row { id: Int, customer_id: Int, n: Int }

let newest = pg.partition_by(o.customer_id).order_by(o.id.desc())
let ranked = pg.select(Ranked.columns(id: o.id, customer_id: o.customer_id, n: pg.row_number().over(newest)))
  .from(o)
  .as("ranked")
pg.select((ranked.customer_id, ranked.id)).from(ranked).where(ranked.n.eq(1))

// An aggregate is one too. A window is a value, for several to have the same.
let by_id = pg.order_by(o.id.asc())
pg.sum(o.total).over(by_id)                                                  // the sum so far
pg.avg(o.total).over(by_id.rows_between(pg.preceding(6), pg.current_row()))  // of seven rows
pg.lag(o.total).over(by_id)                                                  // the row before's
pg.lag((o.total, 1, 0)).over(by_id)                                          // 0 where there is none

// The mean of the customer's other orders.
let others = pg.partition_by(o.customer_id)
  .rows_between(pg.unbounded_preceding(), pg.unbounded_following())
  .exclude_current_row()
pg.avg(o.total).over(others)
```

They are all that Postgres has: `row_number`, `rank`, `dense_rank`, `percent_rank`,
`cume_dist`, `ntile`, `lag`, `lead`, `first_value`, `last_value` and `nth_value`. One
without its `over` does not compile. `pg.window()` is every row of the query, and a frame
is `rows_between`, `range_between` or `groups_between`, without some of its rows by
`exclude_current_row`, `exclude_group` or `exclude_ties`. What `lag` and `lead` give is an
`Option`, unless they are told what it is where there is no such row.

**An aggregate of some rows** says which by `filter`, beside others that are of them all,
with a window or without one:

```ayu fragment
pg.select((o.customer_id, pg.count(), pg.count().filter(o.total.gt(100)))).from(o).group_by(o.customer_id)
// count(*) filter (where "o"."total" > $1)
```

**An aggregate of rows in an order**, as one that puts them together has them, says it by
`order_by`, before its `filter`:

```ayu fragment
pg.string_agg(o.note, ", ").order_by(o.id.asc())
// string_agg("o"."note", $1 order by "o"."id")
```

**A median, or what most rows have**, is an aggregate `within_group` of a column:

```ayu fragment
pg.percentile_cont(0.5).within_group(o.total)     // an Option[Float], between two rows if it falls there
pg.percentile_disc(0.9).within_group(o.total)     // the value of a row: an Option of the column's type
pg.mode().within_group(c.plan)                    // what most have
```

**Rows that are locked** stay so until the transaction ends, so such a query runs on a
`db.Tx`, and not on a pool:

```ayu fragment
pool.transaction(fn(tx) {
  let owed = pg.select(o.total).from(o).where(o.id.eq(id)).for_update().one(tx)?
  pg.update(o).set([o.total.to(owed - paid)]).where(o.id.eq(id)).run(tx)
})

// One statement is a transaction of its own: a worker takes the next job.
let next = pg.select(j.id).from(j).where(j.state.eq("new")).order_by(j.id.asc()).limit(1)
pg.update(j)
  .set([j.state.to("taken")])
  .where(j.id.in(next.for_update().skip_locked()))
  .returning(Job.columns(j))
  .maybe(pool)
```

There are `for_update`, `for_no_key_update`, `for_share` and `for_key_share`, each alone or
with `skip_locked` or `nowait`. A lock is of the rows of every table the query has, unless
`of` says which:

```ayu fragment
pg.select((o.id, c.plan)).from(o).join(c, o.customer_id.same(c.id)).for_update().of(o)
// ... for update of "o": the customers are not locked

// Each table as strongly as it needs, and one after another.
both.for_update().of(o).skip_locked().for_share().of(c)
// ... for update of "o" skip locked for share of "c"
```

So a `left_join`'s table, whose rows may be null and which Postgres does not lock, is left
out of it.

**A row that may be there.** `Customer.as("excluded")` is what was to be inserted, as SQL
calls it:

```ayu fragment
let new = Customer.as("excluded")
pg.insert(c)
  .values([[c.email.to(email), c.plan.to("pro")]])
  .on_conflict(c.email)
  .do_update([c.plan.to_expr(new.plan)])     // or .do_nothing()
  .run(pool)
```

The key is a column or a tuple of two to six, `on_conflict((c.tenant_id, c.email))`. That the
database has a unique index of it is the database's to say.

A condition stands where SQL has it. After the key it is the index's, for a key that is
unique among some rows, and after `do_update` it says which rows are changed:

```ayu fragment
.on_conflict(c.email).where(c.deleted_at.is_null())     // the index is `where deleted_at is null`
.do_update([c.plan.to_expr(new.plan), c.updated_at.to_expr(new.updated_at)])
.where(c.updated_at.lt_expr(new.updated_at))            // what is there is older
```

A row that is not changed is not counted, nor in what `returning` gives.

**A row as it was, beside what it became**, since Postgres 18: `old` and `new` are the table by
those names in a `returning`, as SQL calls them:

```ayu fragment
let (old, new) = (Order.as("old"), Order.as("new"))
pg.update(o).set([o.total.to(0)]).where(o.id.eq(id)).returning((old.total, new.total)).rows(pool)
```

A row that was inserted has no `old`, and one that was deleted no `new`: there a column is
selected as `old.total.optional()`. An older Postgres says that it has no such table.

**Rows of a table or a query put into another**, by `merge`:

```ayu fragment
pg.merge(o).using(next, o.id.same(next.id))
  .when_matched().and(next.total.eq(0)).then_delete()
  .when_matched().then_update([o.total.to_expr(next.total)])
  .when_not_matched().then_insert([o.customer_id.to_expr(next.customer_id), o.total.to_expr(next.total)])
  .run(pool)
```

The first `when` that holds for a row is done, `then_do_nothing()` too. One that says none
does not compile, nor does deleting a row that is not there. `when_not_matched_by_source()`,
`returning` and `pg.merge_action()` are of Postgres 17 and later. Where others insert the
same keys at the same time, `on_conflict` is the one to use.

**Rows of a function** are a table by `as`, as in SQL, and may name the tables before them:

```ayu fragment
let tag = pg.unnest(p.tags).as("tag")
pg.select((p.id, tag.value)).from(p).cross_join(tag)
```

So are those of `pg.generate_series((1, 10))`, `pg.jsonb_array_elements(p.data)` and the
others; `as_with_ordinality` adds which row each is, `tag.ordinality`. The rows of
`pg.jsonb_each(p.data)` have a `key` and a `value`. A function of any number of arguments
takes a tuple, whose pairs may be tuples: `pg.jsonb_build_object((("id", o.id), ("note", o.note)))`.

**JSON as a table** is `pg.json_table`, whose columns are the fields of a struct that derives
`Row`, each with its type and where it is:

```ayu fragment
struct Item derives Row { nr: Int, sku: Option[String], count: Option[Int], noted: Bool }

let item = pg.json_table(o.data, "$.items[*]", Item.columns(
  nr: pg.for_ordinality(),
  sku: pg.json_column(pg.text_type(), "$.sku"),
  count: pg.json_column(pg.bigint_type(), "$.n").default_on_empty(1),
  noted: pg.exists_path("$.note"),
)).as("item")
pg.select((o.id, item.sku, item.count)).from(o).cross_join(item)
```

A `json_column` is an `Option`, as a JSON `null` is null whatever its default. As in SQL, what is
not of the type is null too, and a path that cannot be followed gives no rows: `error_on_error()`,
of a column and of the table, makes each an error. The paths and the defaults are constants
in the statement, since Postgres takes no parameters there; each is quoted, so it stays one
text, but is seen where statements are logged. A value of a request is better compared in a
`where`, or given to `pg.coalesce(item.count, n)`. It is of Postgres 17 and later.

`o.note.is_json()` is `is json`, and `is_json_object`, `is_json_array`, `is_json_scalar` and
`is_json_with_unique_keys` are its others (Postgres 16 and later).

**Ranges** are `pg.Range[Date]` for a `daterange`, and so for the others. They stay in the
database: a table with such a column has no `Row`, and `pg.lower` and `pg.upper` read the ends,
`None` where there is none. `Range[Int]` is an `int8range`; an `int4range` is not there.

```ayu fragment
pg.select(s.id).from(s).where(s.during.overlaps(pg.daterange((from, to))))
```

`contains`, `contained_by`, `left_of`, `right_of`, `not_left_of`, `not_right_of`, `adjacent_to`,
`plus`, `minus` and `intersection` are their operators, and `pg.range_agg(s.during)` is a
`pg.Multirange[Date]`.

**Seldom needed**, and there as SQL has them: `group_by_distinct`, `limit_with_ties(n)`
(`fetch first ... with ties`), `pg.with_materialized(spent)` and `with_not_materialized`,
`from(pg.tablesample_bernoulli(o, 1.0))` and `tablesample_system`, and of an insert
`overriding_system_value()`, `overriding_user_value()`, `on_conflict_do_nothing()` and
`on_conflict_on_constraint("name")`.

**Conditions a person chose** are added one by one, as each `where` gives a query:

```ayu fragment
var found = pg.select(Line.columns(o, c)).from(o).join(c, o.customer_id.same(c.id))
match plan {
  Some(p) => { found = found.where(c.plan.eq(p)) }
  None => {}
}
found.order_by(o.id.asc()).rows(pool)
```

**What its types do not find**, and the database does: a table whose columns are used and
which is not joined, a required column an `insert` does not set, and a column that is
neither grouped nor aggregated, a function of a window in a `where`, `over` after what
is not an aggregate, a `with recursive` whose query has itself as a table other than once
after its `union`, and a lock `of` a table the query does not have. A null of a left join that is not read as an `Option` is
an error when the row is read. `ayu check --db` compares the tables with the database's,
but not the statements built here, which are not written out in the program.

Not there yet: other databases' packages. Of Postgres itself, what is left out, and what to
write for it:

- `extract`, `position` and `interval '1 day'`: `pg.date_part("year", o.at)` (a `Float`),
  `pg.strpos(o.note, "a")`, and `pg.make_interval(...)` or `pg.value("1 day").cast(as: pg.interval_type())`.
- Several fractions in one `percentile_cont` or `percentile_disc`: a call for each.
- `rank`, `dense_rank`, `percent_rank` and `cume_dist` of a row that is not there
  (`within group`): they are there as functions of a window.
- `random(1, 6)` and `uuidv7(interval)`, beside `pg.random()` and `pg.uuidv7()`.
- `make_timestamptz` and `regexp_instr` with seven arguments, which are more than a tuple has.
- What takes or gives a whole row (`row_to_json`, `jsonb_to_recordset`, `jsonb_populate_record`):
  `pg.jsonb_build_object` names the columns, and `pg.jsonb_array_elements` gives the rows.
- `nested path` in a `json_table`, and its `passing`: another `json_table` of a `jsonb` column of
  the first, by `cross_join`, and a `where`.
- `json_value`, `json_query` and `json_exists`: `pg.jsonb_path_query_first` and
  `pg.jsonb_path_exists`. The constructors `json_object`, `json_array`, `json_objectagg` and
  `json_arrayagg`: `pg.jsonb_build_object`, `pg.jsonb_build_array`, `pg.jsonb_object_agg` and
  `pg.jsonb_agg`.
- `xmltable`, `xmlserialize`, `system_user` and `at local`.
- `array_agg` of arrays, `array_fill`, `width_bucket` by an array, and a multirange of several
  ranges at once, which `pg.range_agg` makes.
- What takes an enum, an `oid`, a `timetz`, an `int4range`, a `macaddr8` or a `varbit`, and the
  functions of the server itself (`pg_...`, `has_...`, `txid_...`, `lo_...`).

Any of them can be written by hand: `db.expr(t"random(1, 6)")` is a `db.Expr` of the type it is
given, which the compiler takes at its word.

## pggen

Postgres says which functions it has in its own source: `pg_proc.dat` lists each with the
types it takes and gives. This writes them as Ayu, for the query builder:
[querybuilder/pg/functions.ayu](querybuilder/pg/functions.ayu).

```ayu fragment
pg.select((pg.lower(c.email), pg.round(pg.avg(o.total))))
  .from(c)
  .join(o, o.customer_id.same(c.id))
  .where(pg.starts_with(c.email, "a").and(pg.strpos(c.email, "@").gt(3)))
```

- An argument is an expression or a value, and the type of what a function gives follows
  from its arguments: where one may be null, it is an `Option`.
- Ayu has no overloading, so a function that Postgres has with several numbers of arguments
  takes them as a tuple: `pg.round(o.total)`, and `pg.round((o.total, 2))`.
- The error for an argument of another type says which the function takes.
- An aggregate with a `within group` (`percentile_cont`, `mode`) gives a value that has only
  that, so one without it does not compile.
- Its operators (`->`, `@>`, `~`) are methods. The catalog has only their signs, so their names
  are a list in `pggen/main.ayu`; what each is of, and what it gives, is the catalog's.
- `+`, `-` and `*` of two expressions are for the types that Postgres has them of, and a
  `cast` is to what it can cast to: of another type neither compiles. Any type is cast to
  text and from it. A `Bool` is cast to an `integer` and not to a `bigint`, which are both an
  `Int` here, so that one is still the database's error.
- A function newer than Postgres 15 says so in its comment.
- A type Ayu has none for (`interval`, `tsvector`) is a type of the package: it goes from one
  function to another, and cannot be read by the program.

To write it again, put `pg_proc.dat`, `pg_operator.dat`, `pg_aggregate.dat`, `pg_type.dat` and
`pg_cast.dat` of each version (`src/include/catalog` of github.com/postgres/postgres) in a
directory named after it:

```sh
ayu run x/pggen/main.ayu -- 15 16 17 18 > x/querybuilder/pg/functions.ayu
ayu run x/pggen/main.ayu -- --check 15 16 17 18 > x/querybuilder/pg/functions.tsv
ayu fmt x/querybuilder
```

The first says on its error output what it leaves out, and why: a function of any number of
arguments, one that gives rows, and one with a type the package does not know, above all. The second is
what CI asks a Postgres of each function: that it is there, for the types Ayu sends, and
gives the type that is written. That a function may give null for arguments that are not is
not in the catalogs: the list of those is in `pggen/main.ayu`, found by calling each.

A new version of Postgres is looked at first, with `gram.y` (`src/backend/parser`) and `kwlist.h`
(`src/include/parser`) of both beside their catalogs:

```sh
ayu run x/pggen/main.ayu -- --diff 17 18
```

It says which functions, operators, types and casts are new, and of each function whether it is
written, left out or hidden. The syntax of a query is written by hand in `querybuilder/pg`, since
a grammar has the order of the words and not the types: of that it says which rules have a new
way to be written, such as `RETURNING returning_with_clause target_list` in 18. A word that means
something new where the rules are as before is not found by it.

## pgtables

```sh
DATABASE_URL=... ayu run x/pgtables/main.ayu              # writes the file
DATABASE_URL=... ayu run x/pgtables/main.ayu -- --check   # fails if it would change
```

What a program says twice, once to the database and once in Ayu, is written from the
database: each table as a struct for `std/db` and the [query builder](#querybuilder), and
the names of its unique, foreign key and check constraints.

```ayu fragment
@table("customers")
pub struct Customer derives Table, Row {
  id: Int
  email: PII[String]
  plan: plan.Plan
}

// customers: unique (email)
pub const customers_email: String = "customers_email"
```

An error of the database is matched as any `db.Error` is. The name in it is compared with
the constant, so a name mistyped, or of a constraint that is gone, does not compile:

```ayu fragment
match signup(pool, form) {
  Ok(id) => Done(id)
  Err(db.Unique(name)) if name == tables.customers_email => EmailTaken
  Err(e) => Failed(e)
}
```

What a person decides is in the project's `ayu.toml` (`--config` names another), and the
file is not edited:

```toml
[tool.pgtables]
file = "tables/tables.ayu"     # the file to write, from the directory of the ayu.toml

[tool.pgtables.types]          # for every column of a type of the database
citext = "String"

[tool.pgtables.tables.customers]
struct = "Customer"            # where the name made from the table's is not the one wanted
pii = ["email"]                # the type that the column has, as a PII
types = { plan = "app/plan.Plan" }
```

- A type of a package is written with the package's path, and is imported. The package
  cannot import the tables itself. The type is read from a column by its `FromJson`, and is
  a value of a statement if it implements `Hole[db.Part]`, with the text the database has:
  `fn hole(self) -> db.Part = match self { Free => "free".hole(), Pro => "pro".hole() }`.
- A table in a schema other than `public` is `[tool.pgtables.tables."billing.invoices"]`.
- A table, a column or a type that the database does not have is an error, as is a key
  that is not one of these: a column mistyped under `pii` is not written without it.
- A column under `pii` follows the type it has in the database. One under `types` is what
  you say it is: `ayu check --db` compares it with the column, and `--check` does not.
- A name Ayu does not allow is changed to one it does: `"Customers Plan"` is
  `customers_plan`. Where two would be the same, or nothing is left, a comment says so and
  there is no constant.
- A unique constraint of a partitioned table has no constant: Postgres's error names the
  index of the partition. So does the error of deleting a row of a partitioned table that
  is still referred to, which a comment at that foreign key says.
- `not null` has no constant, as its error does not name one (`db.NotNull`), nor has an
  exclusion constraint, whose error is a `db.Other`.
- One database, so far: a program of several ([`@database`](../SPEC.md)) writes the others'
  tables by hand.

## otelview

```sh
ayu run x/otelview                     # in one terminal: listens on 127.0.0.1:4318
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318 ayu test             # in another
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318 ayu bench examples/fib.ayu
```

A viewer for what `ayu test` and `ayu bench` send over OTLP/HTTP (JSON, SPEC §12.7 and
§12.11), with nothing else to run: no collector, no Grafana. It is built on `std/term`,
and listens on this machine alone (`--port` for another port than OTLP's 4318); what it
is sent is kept in memory, until it ends.

| On the screen | What it is |
| --- | --- |
| the runs, on the left | each `ayu test` of a package and each `ayu bench`, the newest first, with how many tests failed |
| a run's tests | the failed first, then the rest as they ran, with how long each took |
| a test's waterfall (Enter) | its spans, indented by depth, with a bar of when each ran: where the time went, and the call a failure stopped in |
| a bench's table | time, instructions, objects and bytes per run of `measure`, the spread of the samples, and how the time changed since the last `ayu bench` of the same service it was sent; a change larger than the spread is colored |

↑↓ move, Enter opens, Esc goes back, Tab moves between the runs and the run, `f` shows
the failed tests alone, `/` finds tests by name, `q` quits. The package is
[otelview/](otelview/otelview): reading OTLP's JSON, and what is drawn, as functions
that the tests in [main.ayu](otelview/main.ayu) call without a terminal.
