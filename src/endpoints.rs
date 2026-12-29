//! `ayu endpoints`: a program's typed endpoints (`std/http`'s
//! `Endpoint[Req, Res]`) and the shape of their types in JSON, written out as
//! JSON for tools that make clients in other languages (SPEC §10.6, stage 1).
//!
//! An endpoint is a function without parameters that returns an
//! `http.Endpoint[Req, Res]`. Its method and path are read from its body,
//! which is to be `http.get("/path")` and no more: the program is not run.
//! `Req` says where what is sent is read from (`http.Path[T]`,
//! `http.Query[T]`, `http.Body[T]`), and the list has each apart.
//! The shape of a type is what its derived `Json` impl reads and writes, with
//! what `@json` says of it (see `derive`).

use crate::ast::{EnumDecl, Expr, ExprKind, FnDecl, Item, Program, StructDecl, TypeExpr};
use crate::error::{CompileError, Span};
use crate::json::quote;

const ENDPOINT: &str = "std/http.Endpoint";
const EVENTS: &str = "std/http.Events";
/// The types that say where what is sent is read from, and their names in
/// the list.
const SENT: [(&str, &str); 3] = [
    ("std/http.Path", "path"),
    ("std/http.Query", "query"),
    ("std/http.Body", "body"),
];
const METHODS: [(&str, &str); 5] = [
    ("std/http.get", "GET"),
    ("std/http.post", "POST"),
    ("std/http.put", "PUT"),
    ("std/http.patch", "PATCH"),
    ("std/http.delete", "DELETE"),
];

/// The functions that make an endpoint from its path: the methods' and
/// `std/http.events` (server-sent events).
pub const MAKERS: [(&str, &str); 6] = [
    ("std/http.get", "GET"),
    ("std/http.post", "POST"),
    ("std/http.put", "PUT"),
    ("std/http.patch", "PATCH"),
    ("std/http.delete", "DELETE"),
    ("std/http.events", "GET"),
];

/// Every endpoint's path is written out where it is made, and is a path of
/// the program's own server (SPEC §10.6): so `ayu caps` lists the endpoints
/// a page calls without running it, and a page cannot be made to call
/// another host. A path built as the program runs is an error at it.
pub fn check_paths(items: &[Item]) -> Result<(), CompileError> {
    for item in items {
        let Item::Fn(f) = item else { continue };
        let mut found: Option<CompileError> = None;
        crate::budget::walk(&f.body, &mut |e| {
            if found.is_some() {
                return;
            }
            let ExprKind::Call(name, args) = &e.kind else {
                return;
            };
            let Some((maker, _)) = MAKERS.iter().find(|(m, _)| m == name) else {
                return;
            };
            let short = maker.trim_start_matches("std/");
            let Some(arg) = args.first() else { return };
            found = match &arg.kind {
                ExprKind::Str(path) => (!own_path(path)).then(|| {
                    CompileError::new(
                        arg.span,
                        format!(
                            "an endpoint's path is on the program's own server: it starts with `/`, not `//`, and has no `\\` (not {})",
                            quote(path)
                        ),
                    )
                }),
                _ => Some(CompileError::new(
                    arg.span,
                    format!(
                        "an endpoint's path is written out, as `{short}(\"/todos\")`: `ayu caps` reads it from here to list what a page calls, without running the program"
                    ),
                )),
            };
        });
        if let Some(e) = found {
            return Err(e);
        }
        path_agrees(items, f)?;
    }
    Ok(())
}

/// The `:name` parts of an endpoint's path are what its `Req` reads there
/// (SPEC §10.6), for a function that says it gives an `http.Endpoint[Req,
/// Res]` or an `http.Events[Req, Ev]`: otherwise each call of it would fail
/// as the program runs. The paths are those of the calls whose endpoint the
/// function gives; one made elsewhere, whose type is not written beside it,
/// is not checked.
fn path_agrees(items: &[Item], f: &FnDecl) -> Result<(), CompileError> {
    let Some(TypeExpr::Named(name, args, _)) = &f.ret else {
        return Ok(());
    };
    let ([req, _], true) = (&args[..], name == ENDPOINT || name == EVENTS) else {
        return Ok(());
    };
    let mut paths = Vec::new();
    given_paths(&f.body, &mut paths);
    for (path, span) in paths {
        let names: Vec<&str> = path_names(path);
        let mut read = false;
        for part in sent_parts(req) {
            match part {
                TypeExpr::Named(from, args, _) if from == SENT[0].0 && args.len() == 1 => {
                    read = true;
                    path_fits(items, &args[0], f, &names, span)?;
                }
                TypeExpr::Named(from, _, _) if SENT.iter().any(|(ty, _)| ty == from) => {}
                TypeExpr::Unit(_) => {}
                // It reads the request its own way, the path too.
                _ => read = true,
            }
        }
        if !read && let Some(part) = names.first() {
            return Err(CompileError::new(
                span,
                format!(
                    "the path of the endpoint '{}' has ':{part}', and what is sent to it has no `http.Path[...]` to read it",
                    own(&f.name),
                ),
            ));
        }
    }
    Ok(())
}

/// The paths of the endpoints that an expression may give: through its
/// blocks and branches, and the methods that give the endpoint they are of.
fn given_paths<'a>(e: &'a Expr, out: &mut Vec<(&'a str, Span)>) {
    match &e.kind {
        ExprKind::Block(block) => {
            if let Some(tail) = &block.tail {
                given_paths(tail, out);
            }
        }
        ExprKind::If(_, then, other) => {
            if let Some(tail) = &then.tail {
                given_paths(tail, out);
            }
            if let Some(other) = other {
                given_paths(other, out);
            }
        }
        ExprKind::Match(_, arms) => {
            for arm in arms {
                given_paths(&arm.body, out);
            }
        }
        ExprKind::Method(of, name, _) if name == "status" || name == "no_content" => {
            given_paths(of, out);
        }
        ExprKind::Call(name, args) if MAKERS.iter().any(|(m, _)| m == name) => {
            if let Some(Expr {
                kind: ExprKind::Str(path),
                span,
            }) = args.first()
            {
                out.push((path, *span));
            }
        }
        _ => {}
    }
}

/// The names of a path's `:name` parts.
fn path_names(path: &str) -> Vec<&str> {
    path.split('/')
        .filter_map(|part| part.strip_prefix(':'))
        .collect()
}

/// What an endpoint's `Req` is made of: itself, or a tuple's items.
fn sent_parts(req: &TypeExpr) -> Vec<&TypeExpr> {
    match req {
        TypeExpr::Unit(_) => Vec::new(),
        TypeExpr::Named(name, args, _) if name.starts_with("Tuple") => args.iter().collect(),
        one => vec![one],
    }
}

/// Whether `path` is a path of the page's own server, as `ayu.js` checks
/// it: it starts with `/`, does not start with `//`, and has no `\`.
pub fn own_path(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && !path.contains('\\')
}

/// The list, as JSON text, of a program that has been loaded (and that type
/// checks: this reads what it is given, and reports only what is its own).
pub fn report(program: &Program) -> Result<String, CompileError> {
    let mut list = Lister {
        program,
        types: Vec::new(),
    };
    let mut endpoints = Vec::new();
    for item in &program.items {
        let Item::Fn(f) = item else { continue };
        let Some((req, res)) = endpoint_types(f) else {
            continue;
        };
        let (method, path, status) = method_and_path(f)?;
        let params: Vec<String> = path_names(&path).iter().map(|name| quote(name)).collect();
        let request = list.request(req, f)?;
        let response = list.shape(res, &f.package, &[])?;
        endpoints.push(format!(
            "    {{\n      \"name\": {},\n      \"package\": {},\n      \"method\": {},\n      \"path\": {},\n      \"params\": [{}],\n      \"request\": {request},\n      \"status\": {status},\n      \"response\": {response}\n    }}",
            quote(own(&f.name)),
            quote(&f.package),
            quote(method),
            quote(&path),
            params.join(", "),
        ));
    }
    let types: Vec<String> = list
        .types
        .iter()
        .map(|(name, shape)| format!("    {}: {shape}", quote(name)))
        .collect();
    Ok(format!(
        "{{\n  \"endpoints\": [{}],\n  \"types\": {{{}}}\n}}\n",
        lines(&endpoints),
        lines(&types),
    ))
}

fn lines(items: &[String]) -> String {
    if items.is_empty() {
        String::new()
    } else {
        format!("\n{}\n  ", items.join(",\n"))
    }
}

/// A name without the package a loader put before it (`api.Todo`, `api:x`).
fn own(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// `Req` and `Res`, if the function is an endpoint: one that takes nothing
/// and gives an `http.Endpoint[Req, Res]`, and that others can call.
fn endpoint_types(f: &FnDecl) -> Option<(&TypeExpr, &TypeExpr)> {
    if f.owner.is_some() || f.test.is_some() || !f.params.is_empty() || !f.generics.is_empty() {
        return None;
    }
    if !f.package.is_empty() && !f.public {
        return None;
    }
    match f.ret.as_ref()? {
        TypeExpr::Named(name, args, _) if name == ENDPOINT && args.len() == 2 => {
            Some((&args[0], &args[1]))
        }
        _ => None,
    }
}

/// The method and the path of an endpoint, from its body.
fn method_and_path(f: &FnDecl) -> Result<(&'static str, String, i64), CompileError> {
    let mut body = &f.body;
    // `{ http.get("/path") }` is the same as `= http.get("/path")`.
    while let ExprKind::Block(block) = &body.kind {
        match (&block.stmts[..], &block.tail) {
            ([], Some(tail)) => body = tail,
            _ => break,
        }
    }
    // `http.post("/path").status(201)`: the status of what it gives.
    let mut status = 200;
    let mut made = body;
    if let ExprKind::Method(of, name, args) = &body.kind
        && let (
            "status",
            [
                Expr {
                    kind: ExprKind::Int(n),
                    ..
                },
            ],
        ) = (name.as_str(), &args[..])
        && (200..300).contains(n)
        && ![204, 205].contains(n)
    {
        status = *n;
        made = of;
    } else if let ExprKind::Method(of, name, args) = &body.kind
        && name == "no_content"
        && args.is_empty()
    {
        status = 204;
        made = of;
    }
    if let ExprKind::Call(name, args) = &made.kind {
        let method = METHODS.iter().find(|(f, _)| f == name);
        if let (
            Some((_, method)),
            [
                Expr {
                    kind: ExprKind::Str(path),
                    ..
                },
            ],
        ) = (method, &args[..])
        {
            return Ok((method, path.clone(), status));
        }
    }
    Err(CompileError::new(
        body.span,
        format!(
            "the endpoint '{}' is to be `http.get(\"/path\")` (or `post`, `put`, `patch`, `delete`) with the path written out, then `.status(201)` or `.no_content()` if it is not 200, and no more: its method and path are read here, without running the program",
            own(&f.name)
        ),
    ))
}

struct Lister<'a> {
    program: &'a Program,
    /// The types met so far, by name, each with its shape (empty while it is
    /// being worked out, so that a type that holds itself ends).
    types: Vec<(String, String)>,
}

enum Decl<'a> {
    Struct(&'a StructDecl),
    Enum(&'a EnumDecl),
}

/// The declaration that `name` means in a package: one of its own, or
/// another package's by its path (`api.Todo`).
fn find<'a>(items: &'a [Item], name: &str, package: &str) -> Option<Decl<'a>> {
    let wanted: Vec<String> = if name.contains('.') || package.is_empty() {
        vec![name.to_string()]
    } else {
        vec![format!("{package}.{name}"), format!("{package}:{name}")]
    };
    items.iter().find_map(|item| match item {
        Item::Struct(s) if wanted.contains(&s.name) => Some(Decl::Struct(s)),
        Item::Enum(e) if wanted.contains(&e.name) => Some(Decl::Enum(e)),
        _ => None,
    })
}

/// A path's `:name` parts are the fields of the struct they are read as:
/// each part a field, and each field that must be there a part.
fn path_fits(
    items: &[Item],
    of: &TypeExpr,
    f: &FnDecl,
    names: &[&str],
    at: Span,
) -> Result<(), CompileError> {
    let TypeExpr::Named(name, _, _) = of else {
        return Ok(());
    };
    if f.generics.contains(name) {
        return Ok(());
    }
    let Some(Decl::Struct(s)) = find(items, name, &f.package) else {
        return Ok(());
    };
    if !s
        .derives
        .iter()
        .any(|(d, _)| crate::derive::JSON_DERIVES.contains(&d.as_str()))
    {
        return Ok(());
    }
    let (_, keys) = crate::derive::json_struct(s)?;
    let fields: Vec<(&str, bool)> = keys
        .iter()
        .zip(&s.fields)
        .map(|((key, _), field)| (key.as_str(), !crate::derive::may_be_missing(&field.ty)))
        .collect();
    let problem = if let Some(part) = names.iter().find(|n| !fields.iter().any(|(k, _)| k == *n)) {
        format!(
            "its path has ':{part}', which is not a field of {}",
            own(&s.name)
        )
    } else if let Some((field, _)) = fields
        .iter()
        .find(|(k, needed)| *needed && !names.contains(k))
    {
        format!(
            "{} has the field '{field}', and its path has no ':{field}'",
            own(&s.name)
        )
    } else {
        return Ok(());
    };
    Err(CompileError::new(
        at,
        format!("the endpoint '{}': {problem}", own(&f.name)),
    ))
}

impl<'a> Lister<'a> {
    /// What an endpoint takes, by where it is read from: `Req` is `()`, an
    /// `http.Path[T]`, `http.Query[T]` or `http.Body[T]`, or a tuple of them.
    /// A type that is none of them reads the request its own way (`other`).
    fn request(&mut self, req: &TypeExpr, f: &FnDecl) -> Result<String, CompileError> {
        let mut found: [Option<String>; 3] = [None, None, None];
        let mut other = Vec::new();
        for part in sent_parts(req) {
            let from = match part {
                TypeExpr::Named(name, args, _) if args.len() == 1 => SENT
                    .iter()
                    .position(|(ty, _)| ty == name)
                    .map(|at| (at, &args[0])),
                _ => None,
            };
            let Some((at, of)) = from else {
                other.push(self.shape(part, &f.package, &[])?);
                continue;
            };
            if found[at].is_some() {
                return Err(CompileError::new(
                    part.span(),
                    format!(
                        "the endpoint '{}' takes the {} twice",
                        own(&f.name),
                        SENT[at].1
                    ),
                ));
            }
            found[at] = Some(self.shape(of, &f.package, &[])?);
        }
        let mut out: Vec<String> = SENT
            .iter()
            .zip(&found)
            .map(|((_, key), shape)| format!("\"{key}\": {}", shape.as_deref().unwrap_or("null")))
            .collect();
        if !other.is_empty() {
            out.push(format!("\"other\": [{}]", other.join(", ")));
        }
        Ok(format!("{{{}}}", out.join(", ")))
    }

    /// The shape of a type in JSON. `generics` are the type parameters of the
    /// declaration it is written in.
    fn shape(
        &mut self,
        ty: &TypeExpr,
        package: &str,
        generics: &[String],
    ) -> Result<String, CompileError> {
        let (name, args) = match ty {
            TypeExpr::Unit(_) => return Ok(kind("null")),
            TypeExpr::Fn { .. } => return Ok(kind("custom")),
            TypeExpr::Named(name, args, _) => (name.as_str(), args),
        };
        if generics.iter().any(|g| g == name) {
            return Ok(format!(
                "{{\"kind\": \"param\", \"name\": {}}}",
                quote(name)
            ));
        }
        if let Some(decl) = find(&self.program.items, name, package) {
            let (full, of_package) = match &decl {
                Decl::Struct(s) => (&s.name, &s.package),
                Decl::Enum(e) => (&e.name, &e.package),
            };
            if full == "std/json.Value" {
                return Ok(kind("any"));
            }
            let shown = if of_package.is_empty() {
                full.clone()
            } else {
                format!("{of_package}.{}", own(full))
            };
            self.declare(&shown, &decl)?;
            let mut inner = Vec::new();
            for arg in args {
                inner.push(self.shape(arg, package, generics)?);
            }
            return Ok(format!(
                "{{\"kind\": \"ref\", \"name\": {}, \"args\": [{}]}}",
                quote(&shown),
                inner.join(", ")
            ));
        }
        let of = |i: usize, me: &mut Self| match args.get(i) {
            Some(arg) => me.shape(arg, package, generics),
            None => Ok(kind("custom")),
        };
        Ok(match name {
            "Int" => kind("int"),
            "Float" => kind("float"),
            "Bool" => kind("bool"),
            "String" => kind("string"),
            // Base64 inside JSON; an answer that is bytes goes as it is.
            "Bytes" => kind("bytes"),
            "List" | "Array" => format!("{{\"kind\": \"list\", \"items\": {}}}", of(0, self)?),
            "Option" => format!("{{\"kind\": \"option\", \"of\": {}}}", of(0, self)?),
            "Map" => format!("{{\"kind\": \"map\", \"values\": {}}}", of(1, self)?),
            // Read and written as what they hold; a secret is only read.
            "PII" => format!("{{\"kind\": \"pii\", \"of\": {}}}", of(0, self)?),
            "Secret" => format!("{{\"kind\": \"secret\", \"of\": {}}}", of(0, self)?),
            // A type whose `Json` is written by hand, or one this does not know.
            _ => kind("custom"),
        })
    }

    /// Adds a declared type to the list, once.
    fn declare(&mut self, shown: &str, decl: &Decl<'a>) -> Result<(), CompileError> {
        if self.types.iter().any(|(name, _)| name == shown) {
            return Ok(());
        }
        let at = self.types.len();
        self.types.push((shown.to_string(), String::new()));
        let shape = match decl {
            Decl::Struct(s) => self.of_struct(s)?,
            Decl::Enum(e) => self.of_enum(e)?,
        };
        self.types[at].1 = shape;
        Ok(())
    }

    fn of_struct(&mut self, s: &StructDecl) -> Result<String, CompileError> {
        let params = params(&s.generics);
        if !s
            .derives
            .iter()
            .any(|(d, _)| crate::derive::JSON_DERIVES.contains(&d.as_str()))
        {
            return Ok(format!("{{\"kind\": \"custom\", \"params\": {params}}}"));
        }
        let (strict, keys) = crate::derive::json_struct(s)?;
        let mut fields = Vec::new();
        for (f, (key, omitted)) in s.fields.iter().zip(keys) {
            fields.push(format!(
                "\n        {}",
                self.field(&key, &f.ty, omitted, &s.package, &s.generics)?
            ));
        }
        Ok(format!(
            "{{\n      \"kind\": \"object\",\n      \"params\": {params},\n      \"strict\": {strict},\n      \"fields\": [{}{}]\n    }}",
            fields.join(","),
            if fields.is_empty() { "" } else { "\n      " },
        ))
    }

    /// A field of an object: its name in the JSON, its type, whether it must
    /// be there when read, and whether it is left out when written as `None`.
    fn field(
        &mut self,
        key: &str,
        ty: &TypeExpr,
        omitted: bool,
        package: &str,
        generics: &[String],
    ) -> Result<String, CompileError> {
        Ok(format!(
            "{{\"name\": {}, \"type\": {}, \"required\": {}, \"omitted_when_none\": {omitted}}}",
            quote(key),
            self.shape(ty, package, generics)?,
            !crate::derive::may_be_missing(ty),
        ))
    }

    fn of_enum(&mut self, e: &EnumDecl) -> Result<String, CompileError> {
        let params = params(&e.generics);
        if !e
            .derives
            .iter()
            .any(|(d, _)| crate::derive::JSON_DERIVES.contains(&d.as_str()))
        {
            return Ok(format!("{{\"kind\": \"custom\", \"params\": {params}}}"));
        }
        let owns: Vec<&str> = e.variants.iter().map(|v| own(&v.name)).collect();
        let names = crate::derive::json_constructors(e, &owns)?;
        // None holds a value: each is a string.
        if e.variants.iter().all(|v| v.fields.is_empty()) {
            let values: Vec<String> = names.iter().map(|n| quote(n)).collect();
            return Ok(format!(
                "{{\"kind\": \"strings\", \"params\": {params}, \"values\": [{}]}}",
                values.join(", ")
            ));
        }
        // Otherwise an object: the name in "type", what is held in "value".
        let mut cases = Vec::new();
        for (v, name) in e.variants.iter().zip(&names) {
            let named: Option<Vec<&str>> = v.fields.iter().map(|(f, _)| f.as_deref()).collect();
            let value = match (&v.fields[..], named) {
                ([], _) => None,
                (fields, Some(named)) => {
                    let mut inner = Vec::new();
                    for ((_, ty), key) in fields.iter().zip(named) {
                        inner.push(self.field(key, ty, false, &e.package, &e.generics)?);
                    }
                    Some(format!(
                        "{{\"kind\": \"object\", \"fields\": [{}]}}",
                        inner.join(", ")
                    ))
                }
                ([(_, ty)], None) => Some(self.shape(ty, &e.package, &e.generics)?),
                (fields, None) => {
                    let mut inner = Vec::new();
                    for (_, ty) in fields {
                        inner.push(self.shape(ty, &e.package, &e.generics)?);
                    }
                    Some(format!(
                        "{{\"kind\": \"tuple\", \"items\": [{}]}}",
                        inner.join(", ")
                    ))
                }
            };
            cases.push(match value {
                None => format!("\n        {{\"type\": {}}}", quote(name)),
                Some(value) => format!(
                    "\n        {{\"type\": {}, \"value\": {value}}}",
                    quote(name)
                ),
            });
        }
        Ok(format!(
            "{{\n      \"kind\": \"tagged\",\n      \"params\": {params},\n      \"cases\": [{}\n      ]\n    }}",
            cases.join(","),
        ))
    }
}

fn kind(name: &str) -> String {
    format!("{{\"kind\": \"{name}\"}}")
}

fn params(generics: &[String]) -> String {
    let names: Vec<String> = generics.iter().map(|g| quote(g)).collect();
    format!("[{}]", names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(src: &str) -> Result<String, CompileError> {
        report(&crate::package::load_text(src)?)
    }

    /// The list without its line breaks and indentation.
    fn flat(src: &str) -> String {
        let text = list(src).unwrap_or_else(|e| panic!("{}", e.message));
        text.split('\n').map(str::trim).collect::<Vec<_>>().join("")
    }

    #[test]
    fn the_example_is_listed_as_its_file_says() {
        let mut files = Vec::new();
        let program =
            crate::package::load(std::path::Path::new("examples/api/main.ayu"), &mut files)
                .unwrap_or_else(|e| panic!("{}", e.message));
        let wanted = std::fs::read_to_string("examples/api/endpoints.json").unwrap();
        // (`ayu endpoints examples/api/main.ayu > examples/api/endpoints.json` writes it.)
        assert_eq!(
            report(&program).unwrap_or_else(|e| panic!("{}", e.message)),
            wanted
        );
    }

    #[test]
    fn a_program_without_endpoints_has_an_empty_list() {
        assert_eq!(
            flat("pub fn main() {}"),
            "{\"endpoints\": [],\"types\": {}}"
        );
    }

    #[test]
    fn names_follow_the_json_attributes() {
        let out = flat(
            "import \"std/http\" as h\nimport \"std/json\"\n\
             @json(names: \"camelCase\", omit_none)\n\
             struct Page[T] derives Json {\n  items: List[T]\n  next_page: Option[Int]\n  @json(name: \"total\")\n  total_count: Int\n}\n\
             enum Color derives Json {\n  @json(name: \"r\")\n  Red\n  Green\n}\n\
             struct At derives Json { id: Int, kind: String }\n\
             fn colors() -> h.Endpoint[(h.Path[At], h.Body[Option[Color]]), Page[Color]] { h.put(\"/colors/:id/of/:kind\") }\n\
             pub fn main() {}",
        );
        assert!(out.contains("\"method\": \"PUT\",\"path\": \"/colors/:id/of/:kind\",\"params\": [\"id\", \"kind\"]"), "{out}");
        assert!(out.contains("\"request\": {\"path\": {\"kind\": \"ref\", \"name\": \"At\", \"args\": []}, \"query\": null, \"body\": {\"kind\": \"option\", \"of\": {\"kind\": \"ref\", \"name\": \"Color\", \"args\": []}}}"), "{out}");
        assert!(out.contains("\"response\": {\"kind\": \"ref\", \"name\": \"Page\", \"args\": [{\"kind\": \"ref\", \"name\": \"Color\", \"args\": []}]}"), "{out}");
        assert!(
            out.contains(
                "\"Color\": {\"kind\": \"strings\", \"params\": [], \"values\": [\"r\", \"Green\"]}"
            ),
            "{out}"
        );
        assert!(
            out.contains("\"params\": [\"T\"],\"strict\": false"),
            "{out}"
        );
        assert!(out.contains("{\"name\": \"items\", \"type\": {\"kind\": \"list\", \"items\": {\"kind\": \"param\", \"name\": \"T\"}}, \"required\": true, \"omitted_when_none\": false}"), "{out}");
        assert!(out.contains("{\"name\": \"nextPage\", \"type\": {\"kind\": \"option\", \"of\": {\"kind\": \"int\"}}, \"required\": false, \"omitted_when_none\": true}"), "{out}");
        assert!(
            out.contains("{\"name\": \"total\", \"type\": {\"kind\": \"int\"}"),
            "{out}"
        );
    }

    #[test]
    fn an_enum_that_holds_values_is_tagged() {
        let out = flat(
            "import \"std/http\"\nimport \"std/json\"\n\
             @json(names: \"kebab-case\")\n\
             enum Shape derives Json {\n  Dot\n  Circle(Float)\n  Rect(Float, Float)\n  Label(text: String, size: Option[Int])\n  BigOne(Shape)\n}\n\
             struct Tree derives Json { children: List[Tree], extra: Map[String, json.Value] }\n\
             struct Login derives FromJson { email: PII[String], password: Secret[String] }\n\
             fn login() -> http.Endpoint[http.Body[Login], ()] = http.post(\"/login\")\n\
             struct Stamp { at: Int }\n\
             impl json.ToJson for Stamp {\n  fn to_json(self) -> json.Value = json.value(self.at)\n}\n\
             fn shape() -> http.Endpoint[http.Body[Shape], Tree] = http.post(\"/shape\")\n\
             fn stamp() -> http.Endpoint[(), Stamp] = http.delete(\"/stamp\")\n\
             pub fn main() {}",
        );
        assert!(out.contains("\"kind\": \"tagged\""), "{out}");
        // Personal data and a secret are what they hold, and say which they are.
        assert!(out.contains("{\"name\": \"email\", \"type\": {\"kind\": \"pii\", \"of\": {\"kind\": \"string\"}}, \"required\": true"), "{out}");
        assert!(out.contains("{\"name\": \"password\", \"type\": {\"kind\": \"secret\", \"of\": {\"kind\": \"string\"}}, \"required\": true"), "{out}");
        assert!(out.contains("{\"type\": \"dot\"},"), "{out}");
        assert!(
            out.contains("{\"type\": \"circle\", \"value\": {\"kind\": \"float\"}}"),
            "{out}"
        );
        assert!(out.contains("{\"type\": \"rect\", \"value\": {\"kind\": \"tuple\", \"items\": [{\"kind\": \"float\"}, {\"kind\": \"float\"}]}}"), "{out}");
        assert!(out.contains("{\"type\": \"label\", \"value\": {\"kind\": \"object\", \"fields\": [{\"name\": \"text\""), "{out}");
        // A type that holds itself is listed once.
        assert!(out.contains("{\"type\": \"big-one\", \"value\": {\"kind\": \"ref\", \"name\": \"Shape\", \"args\": []}}"), "{out}");
        assert!(out.contains("{\"name\": \"children\", \"type\": {\"kind\": \"list\", \"items\": {\"kind\": \"ref\", \"name\": \"Tree\", \"args\": []}}"), "{out}");
        assert!(out.contains("{\"name\": \"extra\", \"type\": {\"kind\": \"map\", \"values\": {\"kind\": \"any\"}}"), "{out}");
        // `Json` written by hand: its shape is the program's to say.
        assert!(
            out.contains("\"request\": {\"path\": null, \"query\": null, \"body\": null}"),
            "{out}"
        );
        assert!(
            out.contains("\"Stamp\": {\"kind\": \"custom\", \"params\": []}"),
            "{out}"
        );
    }

    #[test]
    fn an_endpoint_whose_path_is_not_written_out_is_an_error() {
        let e = list(
            "import \"std/http\"\nfn path() -> String = \"/x\"\n\
             fn bad() -> http.Endpoint[(), Int] = http.get(path())\npub fn main() {}",
        )
        .unwrap_err();
        // Refused where the program is loaded, at the path (`check_paths`).
        assert!(
            e.message
                .starts_with("an endpoint's path is written out, as `http.get(\"/todos\")`"),
            "{}",
            e.message
        );
        assert_eq!((e.span.line, e.span.col), (3, 47)); // at `path()`
    }

    #[test]
    fn an_endpoint_says_the_status_of_what_it_gives() {
        let out = flat(
            "import \"std/http\"\n\
             fn made() -> http.Endpoint[(), Int] = http.post(\"/x\").status(201)\n\
             fn plain() -> http.Endpoint[(), Int] = http.get(\"/x\")\npub fn main() {}",
        );
        assert!(out.contains("\"name\": \"made\",\"package\": \"\",\"method\": \"POST\",\"path\": \"/x\",\"params\": [],\"request\": {\"path\": null, \"query\": null, \"body\": null},\"status\": 201,"), "{out}");
        assert!(out.contains("\"status\": 200,"), "{out}");
        assert!(
            flat("import \"std/http\"\nfn gone() -> http.Endpoint[(), ()] = http.delete(\"/x\").no_content()\npub fn main() {}")
                .contains("\"status\": 204,")
        );
        // A status that is not a success's is not an endpoint's to give; nor
        // is 204 by `status`, which would drop what the handler gives.
        for status in [404, 204] {
            let src = format!(
                "import \"std/http\"\nfn bad() -> http.Endpoint[(), Int] = http.get(\"/x\").status({status})\npub fn main() {{}}"
            );
            assert!(
                list(&src)
                    .unwrap_err()
                    .message
                    .starts_with("the endpoint 'bad' is to be")
            );
        }
        let e = list(
            "import \"std/http\"\nfn bad() -> http.Endpoint[(), Int] = http.get(\"/x\").status(404)\npub fn main() {}",
        )
        .unwrap_err();
        assert!(
            e.message.starts_with("the endpoint 'bad' is to be"),
            "{}",
            e.message
        );
    }

    /// The message for a program whose endpoint `bad` takes `req` at `path`.
    fn refused(types: &str, req: &str, path: &str) -> String {
        let src = format!(
            "import \"std/http\"\nimport \"std/json\"\n{types}\n\
             fn bad() -> http.Endpoint[{req}, Int] = http.get(\"{path}\")\npub fn main() {{}}"
        );
        list(&src).unwrap_err().message
    }

    #[test]
    fn a_path_and_what_reads_it_agree() {
        let at = "struct At derives Json { id: Int, page: Option[Int] }";
        assert_eq!(
            refused(at, "http.Path[At]", "/x/:di"),
            "the endpoint 'bad': its path has ':di', which is not a field of At"
        );
        assert_eq!(
            refused(at, "http.Path[At]", "/x"),
            "the endpoint 'bad': At has the field 'id', and its path has no ':id'"
        );
        assert_eq!(
            refused(at, "http.Query[At]", "/x/:id"),
            "the path of the endpoint 'bad' has ':id', and what is sent to it has no `http.Path[...]` to read it"
        );
        assert_eq!(
            refused(at, "(http.Query[At], http.Query[At])", "/x"),
            "the endpoint 'bad' takes the query twice"
        );
        // A field that may be missing need not be in the path.
        assert!(list(&format!("import \"std/http\"\nimport \"std/json\"\n{at}\nfn ok() -> http.Endpoint[http.Path[At], Int] = http.get(\"/x/:id\")\npub fn main() {{}}")).is_ok());
    }

    /// What loading a program says, without its endpoints being listed.
    fn loaded(src: &str) -> Result<(), String> {
        crate::package::load_text(&format!(
            "import \"std/http\"\nimport \"std/json\"\n\
             struct At derives Json {{ id: Int }}\n{src}\npub fn main() {{}}"
        ))
        .map(|_| ())
        .map_err(|e| format!("{}:{} {}", e.span.line, e.span.col, e.message))
    }

    #[test]
    fn a_path_is_checked_whatever_command_loads_the_program() {
        let wrong = "the endpoint 'e': its path has ':item', which is not a field of At";
        for (src, at) in [
            // The error is at the path.
            (
                "fn e() -> http.Endpoint[http.Path[At], Int] = http.get(\"/x/:item\")",
                "4:56",
            ),
            (
                "fn e() -> http.Endpoint[(http.Path[At], http.Body[Int]), Int] = http.put(\"/x/:item\").status(201)",
                "4:74",
            ),
            (
                "fn e() -> http.Endpoint[http.Path[At], ()] { http.delete(\"/x/:item\").no_content() }",
                "4:58",
            ),
            (
                "fn e() -> http.Events[http.Path[At], Int] = http.events(\"/x/:item\")",
                "4:57",
            ),
            // A branch that is wrong beside one that is right, and one made from
            // a parameter, neither of which `ayu endpoints` lists.
            (
                "fn e(old: Bool) -> http.Endpoint[http.Path[At], Int] = if old { http.get(\"/x/:id\") } else { http.get(\"/x/:item\") }",
                "4:102",
            ),
            (
                "fn e(n: Int) -> http.Endpoint[http.Path[At], Int] = match n {\n  0 => http.get(\"/x/:id\")\n  _ => http.get(\"/x/:item\")\n}",
                "6:17",
            ),
        ] {
            assert_eq!(loaded(src), Err(format!("{at} {wrong}")), "{src}");
        }
        assert_eq!(
            loaded("fn e() -> http.Endpoint[(), Int] = http.get(\"/x/:id\")"),
            Err("4:45 the path of the endpoint 'e' has ':id', and what is sent to it has no `http.Path[...]` to read it".to_string())
        );
    }

    #[test]
    fn a_path_that_something_else_may_read_is_let_be() {
        for src in [
            // A type of the program that reads the request its own way.
            "struct Key { id: String }\n\
             impl http.Sent for Key {\n  fn read(req: http.Request, at: http.Route) -> Result[Key, http.Error] = Ok(Key { id: \"\" })\n}\n\
             fn e() -> http.Endpoint[Key, Int] = http.get(\"/x/:id\")",
            // `FromJson` by hand: which names it reads is the program's to say.
            "struct By { n: Int }\n\
             impl json.FromJson for By {\n  fn from_json(v: json.Value) -> Result[By, json.Error] = Ok(By { n: 0 })\n}\n\
             fn e() -> http.Endpoint[http.Path[By], Int] = http.get(\"/x/:id\")",
            // Any `T`, even one named as a struct of the program is.
            "fn e[At: json.FromJson]() -> http.Endpoint[http.Path[At], Int] = http.get(\"/x/:other\")",
            // Named in the JSON, and so in the path.
            "struct Of derives Json { @json(name: \"item-id\") id: Int }\n\
             fn e() -> http.Endpoint[http.Path[Of], Int] = http.get(\"/x/:item-id\")",
        ] {
            assert_eq!(loaded(src), Ok(()), "{src}");
        }
    }
}
