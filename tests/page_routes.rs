//! `derives Route` (std/url, SPEC §10.4 "Routes"): what the compiler
//! refuses in a route table, before the program runs. What a table reads and
//! writes is tested by `examples/pages.ayu`.

/// The error a program with `body` after `import "std/url"` fails with.
fn refused(body: &str) -> String {
    let src = format!("import \"std/url\"\n\n{body}\n");
    match ayu::check(&src) {
        Ok(_) => panic!("compiled, but should not have:\n{src}"),
        Err(e) => e.to_string(),
    }
}

fn says(body: &str, what: &str) {
    let got = refused(body);
    assert!(got.contains(what), "expected {what:?} in:\n{got}");
}

#[test]
fn a_table_that_is_right_compiles() {
    let src = "import \"std/url\"\n\nenum Page derives Route {\n  @route(\"/\")\n  Home\n  @route(\"/a/:id\")\n  A(id: Int)\n  @route(\"/a/new\")\n  New\n  @route(\"/:name/b\")\n  B(name: String, page: Option[Int], on: Bool)\n}\n\nfn at(u: url.Url) -> Option[Page] = Page.parse(u)\n\nfn link() -> String = A(id: 1).href()\n";
    if let Err(e) = ayu::check(src) {
        panic!("{e}");
    }
}

#[test]
fn two_routes_at_one_address_are_refused() {
    // The same path twice.
    says(
        "enum P derives Route {\n  @route(\"/a\")\n  A\n  @route(\"/a\")\n  B\n}",
        "'A' (`/a`) and 'B' (`/a`) are both the page at `/a`",
    );
    // An Int and a String read the same segment: `/todos/0` is both.
    says(
        "enum P derives Route {\n  @route(\"/todos/:id\")\n  A(id: Int)\n  @route(\"/todos/:slug\")\n  B(slug: String)\n}",
        "are both the page at `/todos/0`",
    );
    // A fixed segment an Int parameter reads.
    says(
        "enum P derives Route {\n  @route(\"/:a/x\")\n  A(a: Int)\n  @route(\"/:b/x\")\n  B(b: Int)\n}",
        "are both the page at `/0/x`",
    );
    // The query does not tell two pages apart.
    says(
        "enum P derives Route {\n  @route(\"/s\")\n  A(q: String)\n  @route(\"/s\")\n  B(r: String)\n}",
        "are both the page at `/s`",
    );
}

#[test]
fn a_fixed_segment_tells_routes_apart() {
    let src = "import \"std/url\"\n\nenum P derives Route {\n  @route(\"/:a/x\")\n  A(a: String)\n  @route(\"/y/:b\")\n  B(b: String)\n  @route(\"/:c/:d\")\n  C(c: Int, d: Int)\n  @route(\"/z/x\")\n  D\n}\n";
    if let Err(e) = ayu::check(src) {
        panic!("{e}");
    }
}

#[test]
fn a_path_says_what_it_reads() {
    says(
        "enum P derives Route {\n  @route(\"/a/:id\")\n  A(key: Int)\n}",
        "`:id` is read into a field of 'A' of that name, which it does not have",
    );
    says(
        "enum P derives Route {\n  @route(\"/a/:id/:id\")\n  A(id: Int)\n}",
        "`:id` is in the path twice",
    );
    says(
        "enum P derives Route {\n  @route(\"/a/:on\")\n  A(on: Bool)\n}",
        "`:on` is a segment of the path: its field is an Int or a String",
    );
    says(
        "enum P derives Route {\n  @route(\"a\")\n  A\n}",
        "a route's path starts with `/`",
    );
    says(
        "enum P derives Route {\n  @route(\"/a/\")\n  A\n}",
        "no empty segment (`//`), and no `/` at its end",
    );
    says(
        "enum P derives Route {\n  @route(\"/a/../b\")\n  A\n}",
        "no `.` or `..` segment",
    );
    says(
        "enum P derives Route {\n  @route(\"/a b\")\n  A\n}",
        "a fixed segment of a route is letters, digits and `-._~`",
    );
    says(
        "enum P derives Route {\n  @route(\"/a?b=1\")\n  A\n}",
        "a fixed segment of a route is letters, digits and `-._~`",
    );
}

#[test]
fn the_fields_are_named_and_of_types_an_address_holds() {
    says(
        "enum P derives Route {\n  @route(\"/a\")\n  A(Int)\n}",
        "the fields of 'A' are named",
    );
    says(
        "enum P derives Route {\n  @route(\"/a\")\n  A(xs: Array[Int])\n}",
        "'xs' is not in the path, so it is read from the query (an Int, a Bool or a String, or an Option of one), or is a table that derives Route",
    );
}

#[test]
fn each_page_has_one_route() {
    says(
        "enum P derives Route {\n  @route(\"/a\")\n  A\n  B\n}",
        "'B' has no `@route`",
    );
    says(
        "enum P derives Route {\n  @route(\"/a\")\n  @route(\"/b\")\n  A\n}",
        "'A' has one `@route`",
    );
    says(
        "enum P derives Route {\n  @route(path: \"/a\", other: 1)\n  A\n}",
        "`@route` takes the path",
    );
}

#[test]
fn route_is_for_an_enum_that_derives_it() {
    says(
        "struct S derives Route {\n  x: Int\n}",
        "`Route` is derived for an enum",
    );
    says(
        "enum P {\n  @route(\"/a\")\n  A\n}",
        "`@route` is for a constructor of an enum that derives Route",
    );
    says(
        "enum P[T] derives Route {\n  @route(\"/a\")\n  A\n}",
        "`Route` is derived for an enum without type parameters",
    );
    says(
        "@route(\"/a\")\nfn f() {}",
        "`@route` goes before a constructor of an enum that derives Route",
    );
    let Err(e) = ayu::check("enum P derives Route {\n  @route(\"/a\")\n  A\n}\n") else {
        panic!("compiled without std/url");
    };
    assert!(
        e.to_string()
            .contains("to derive it, add `import \"std/url\"`"),
        "{e}"
    );
}

/// A constructor's field of another table's type, which takes the rest of
/// the path.
const TABLE: &str = "enum Sub derives Route {\n  @route(\"/\")\n  Top\n  @route(\"/x\")\n  X\n}\n";

#[test]
fn a_table_in_a_field_takes_the_rest_of_the_path() {
    let ok = format!(
        "import \"std/url\"\n\n{TABLE}\nenum P derives Route {{\n  @route(\"/a\")\n  A(sub: Sub)\n  @route(\"/a/x\")\n  AX\n  @route(\"/b/:id\")\n  B(id: Int, sub: Sub)\n  @route(\"/:c\")\n  C(c: String, sub: Sub)\n}}\n"
    );
    if let Err(e) = ayu::check(&ok) {
        panic!("{e}");
    }
    says(
        &format!("{TABLE}enum P derives Route {{\n  @route(\"/a\")\n  A(one: Sub, two: Sub)\n}}"),
        "'one' and 'two' would both take the rest of the path: a page holds one table",
    );
    says(
        &format!("{TABLE}enum P derives Route {{\n  @route(\"/a\")\n  A(sub: Sub, q: String)\n}}"),
        "'sub' takes the rest of the path and its query, so 'q' cannot be read from the query",
    );
    // At `/`, a table that holds itself would read the same path forever.
    says(
        "enum P derives Route {\n  @route(\"/\")\n  Again(page: P)\n}",
        "'page' takes the rest of the path, so its page is under a segment of its own",
    );
    says(
        &format!(
            "{TABLE}enum P derives Route {{\n  @route(\"/a\")\n  A(sub: Sub)\n  @route(\"/a\")\n  B(sub: Sub)\n}}"
        ),
        "'A' (`/a`) and 'B' (`/a`) both take the rest of the path after `/a`",
    );
    // A field of a type that is no table.
    says(
        "struct S { x: Int }\nenum P derives Route {\n  @route(\"/a\")\n  A(s: S)\n}",
        "type S does not implement trait 'std/url.Route'",
    );
}
