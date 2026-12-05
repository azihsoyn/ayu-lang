//! `ayu endpoints`: a program's typed endpoints (`std/http`'s
//! `Endpoint[Req, Res]`) and the shape of their types in JSON, written out as
//! JSON for tools that make clients in other languages (SPEC §10.6, stage 1).
//!
//! An endpoint is a function without parameters that returns an
//! `http.Endpoint[Req, Res]`. Its method and path are read from its body,
//! which is to be `http.get("/path")` and no more: the program is not run.
//! The shape of a type is what its derived `Json` impl reads and writes, with
//! what `@json` says of it (see `derive`).

use crate::ast::{EnumDecl, Expr, ExprKind, FnDecl, Item, Program, StructDecl, TypeExpr};
use crate::error::CompileError;
use crate::json::quote;

const ENDPOINT: &str = "std/http.Endpoint";
const METHODS: [(&str, &str); 5] = [
    ("std/http.get", "GET"),
    ("std/http.post", "POST"),
    ("std/http.put", "PUT"),
    ("std/http.patch", "PATCH"),
    ("std/http.delete", "DELETE"),
];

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
        let (method, path) = method_and_path(f)?;
        let params: Vec<String> = path
            .split('/')
            .filter_map(|part| part.strip_prefix(':'))
            .map(quote)
            .collect();
        let request = list.shape(req, &f.package, &[])?;
        let response = list.shape(res, &f.package, &[])?;
        endpoints.push(format!(
            "    {{\n      \"name\": {},\n      \"package\": {},\n      \"method\": {},\n      \"path\": {},\n      \"params\": [{}],\n      \"request_in\": {},\n      \"request\": {request},\n      \"response\": {response}\n    }}",
            quote(own(&f.name)),
            quote(&f.package),
            quote(method),
            quote(&path),
            params.join(", "),
            // (As `std/http` reads it: a GET and a DELETE have no body.)
            quote(if method == "GET" || method == "DELETE" { "query" } else { "body" }),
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
fn method_and_path(f: &FnDecl) -> Result<(&'static str, String), CompileError> {
    let mut body = &f.body;
    // `{ http.get("/path") }` is the same as `= http.get("/path")`.
    while let ExprKind::Block(block) = &body.kind {
        match (&block.stmts[..], &block.tail) {
            ([], Some(tail)) => body = tail,
            _ => break,
        }
    }
    if let ExprKind::Call(name, args) = &body.kind {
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
            return Ok((method, path.clone()));
        }
    }
    Err(CompileError::new(
        body.span,
        format!(
            "the endpoint '{}' is to be `http.get(\"/path\")` (or `post`, `put`, `patch`, `delete`) with the path written out, and no more: its method and path are read here, without running the program",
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

impl<'a> Lister<'a> {
    /// The declaration that `name` means in a package: one of its own, or
    /// another package's by its path (`api.Todo`).
    fn find(&self, name: &str, package: &str) -> Option<Decl<'a>> {
        let wanted: Vec<String> = if name.contains('.') || package.is_empty() {
            vec![name.to_string()]
        } else {
            vec![format!("{package}.{name}"), format!("{package}:{name}")]
        };
        self.program.items.iter().find_map(|item| match item {
            Item::Struct(s) if wanted.contains(&s.name) => Some(Decl::Struct(s)),
            Item::Enum(e) if wanted.contains(&e.name) => Some(Decl::Enum(e)),
            _ => None,
        })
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
        if let Some(decl) = self.find(name, package) {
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
            "List" => format!("{{\"kind\": \"list\", \"items\": {}}}", of(0, self)?),
            "Option" => format!("{{\"kind\": \"option\", \"of\": {}}}", of(0, self)?),
            "Map" => format!("{{\"kind\": \"map\", \"values\": {}}}", of(1, self)?),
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
        if !s.derives.iter().any(|(d, _)| d == "Json") {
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
        if !e.derives.iter().any(|(d, _)| d == "Json") {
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
             fn colors() -> h.Endpoint[Option[Color], Page[Color]] { h.put(\"/colors/:id/of/:kind\") }\n\
             pub fn main() {}",
        );
        assert!(out.contains("\"method\": \"PUT\",\"path\": \"/colors/:id/of/:kind\",\"params\": [\"id\", \"kind\"]"), "{out}");
        assert!(out.contains("\"request\": {\"kind\": \"option\", \"of\": {\"kind\": \"ref\", \"name\": \"Color\", \"args\": []}}"), "{out}");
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
             struct Stamp { at: Int }\n\
             impl json.Json for Stamp {\n  fn to_json(self) -> json.Value = json.value(self.at)\n  fn from_json(v: json.Value) -> Result[Stamp, json.Error] = Ok(Stamp { at: 0 })\n}\n\
             fn shape() -> http.Endpoint[Shape, Tree] = http.post(\"/shape\")\n\
             fn stamp() -> http.Endpoint[(), Stamp] = http.delete(\"/stamp\")\n\
             pub fn main() {}",
        );
        assert!(out.contains("\"kind\": \"tagged\""), "{out}");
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
        assert!(out.contains("\"request\": {\"kind\": \"null\"}"), "{out}");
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
        assert!(
            e.message
                .starts_with("the endpoint 'bad' is to be `http.get(\"/path\")`"),
            "{}",
            e.message
        );
        assert_eq!((e.span.line, e.span.col), (3, 38));
    }
}
