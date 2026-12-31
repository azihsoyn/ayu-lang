//! JavaScript from Ayu's code (SPEC §10.4): `import
//! "./vendor/chart.js"`, members and calls of a `js.Value` by the names
//! JavaScript has for them, `{ type: "bar" }` given to it, and
//! `ayu:mount=${draw}`. Each becomes a call of `std/js`'s functions, some
//! here, some once a value's type is known (`FnChecker`).

use std::path::{Path, PathBuf};

use crate::ast::{Expr, ExprKind, Item, TypeExpr};

/// What the import path of a JavaScript file starts with, once parsed.
pub const FILE: &str = "js:";
pub const PACKAGE: &str = "std/js";
/// A JavaScript file, as a value.
pub const MODULE: &str = "std/js.module";
/// A value given to JavaScript: how it is given depends on its type.
pub const GIVEN: &str = "std/js.given";
/// A value that a function of [`HOOKS`] reads, as what tells it from another.
pub const READ: &str = "std/js.read";
pub const OBJECT: &str = "std/js.object";
/// The attributes that give an element to JavaScript.
pub const HOOKS: [&str; 3] = ["ayu:mount", "ayu:update", "ayu:unmount"];
/// Called with the functions of [`HOOKS`] (`()` for one that is not there):
/// what they read, and the functions themselves, once `crate::tags` has said
/// of what they are.
pub const READS: &str = "std/js.reads";
pub const DRAWN: &str = "std/js.drawn";
/// An `ayu:update` that gives nothing, as one that gives what it was given.
pub const SAME: &str = "std/js.same";
/// The type of JavaScript's values, and those of its methods that are Ayu's.
pub const VALUE: &str = "std/js.Value";
pub const OWN_METHODS: [&str; 4] = ["to_int", "to_float", "to_bool", "to_text"];

/// Whether `e` is the attribute that says what `ayu:mount`'s functions read
/// ([`READS`]), an `Option[Attr[()]]`.
pub fn is_reads(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ctor(n, args) => match (n.as_str(), args.as_slice()) {
            ("Some", [x]) => is_reads(x),
            ("std/html.Prop", [_, x]) => is_reads(x),
            _ => false,
        },
        ExprKind::Call(n, _) => n == READS,
        _ => false,
    }
}

/// The function of `ayu:mount` where `e` is an element's ([`DRAWN`]) with no
/// `ayu:unmount`.
pub fn never_undone(e: &Expr) -> Option<&str> {
    let ExprKind::Call(n, args) = &e.kind else {
        return None;
    };
    let [_, mount, _, unmount] = args.as_slice() else {
        return None;
    };
    match (&mount.kind, &unmount.kind) {
        (ExprKind::Field(_, m), ExprKind::Ctor(none, _)) if n == DRAWN && none == "None" => Some(m),
        _ => None,
    }
}

/// Whether an import's path, as written, is of a JavaScript file.
pub fn is_file(path: &str) -> bool {
    path.ends_with(".js") || path.ends_with(".mjs")
}

/// `e` as JavaScript is given it.
pub fn given(e: Expr) -> Expr {
    let span = e.span;
    let call = |f: &str, args| Expr {
        kind: ExprKind::Call(f.into(), args),
        span,
    };
    match e.kind {
        ExprKind::List(xs) => {
            let xs = xs.into_iter().map(given).collect();
            call(
                "std/js.array",
                vec![Expr {
                    kind: ExprKind::List(xs),
                    span,
                }],
            )
        }
        // `{}`: an object with nothing in it.
        ExprKind::Block(b) if b.stmts.is_empty() && b.tail.is_none() => call(
            OBJECT,
            vec![Expr {
                kind: ExprKind::List(Vec::new()),
                span,
            }],
        ),
        ExprKind::Lambda {
            mut params,
            ret,
            effects,
            body,
        } => {
            // What JavaScript calls it with, after the component's value.
            for p in params.iter_mut().skip(1).filter(|p| p.1.is_none()) {
                p.1 = Some(TypeExpr::Named(VALUE.into(), Vec::new(), p.2));
            }
            let kind = ExprKind::Lambda {
                params,
                ret,
                effects,
                body,
            };
            call(GIVEN, vec![Expr { kind, span }])
        }
        kind => call(GIVEN, vec![Expr { kind, span }]),
    }
}

/// The JavaScript files that `items` import, each by the path the program is
/// given it by, which is relative to its root.
pub fn files(items: &[Item]) -> Vec<String> {
    let mut found = Vec::new();
    for item in items {
        if let Item::Fn(f) = item {
            f.body.clone().walk_mut(&mut |e| {
                if let ExprKind::Call(n, args) = &e.kind
                    && n == MODULE
                    && let [
                        Expr {
                            kind: ExprKind::Str(path),
                            ..
                        },
                    ] = &args[..]
                    && !found.contains(path)
                {
                    found.push(path.clone());
                }
            });
        }
    }
    found.sort();
    found
}

/// The path of the file `path` imported from a file in the directory `dir`
/// (empty for the program's root), from the program's root; `None` if it is outside.
pub fn from_root(dir: &str, path: &str) -> Option<String> {
    let mut at: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for s in path.split('/') {
        match s {
            "." => {}
            ".." => {
                at.pop()?;
            }
            s => at.push(s),
        }
    }
    Some(at.join("/"))
}

/// The JavaScript files the program at `input` imports, by the path each has
/// for it, and those they import in turn from beside them: `(from, to)`, `to`
/// in the page's directory.
#[derive(Debug, Default)]
pub struct Scripts {
    pub modules: Vec<String>,
    pub files: Vec<(PathBuf, String)>,
}

impl Scripts {
    pub fn of(input: &Path) -> Result<Scripts, String> {
        let mut sources = Vec::new();
        let program = crate::package::load(input, &mut sources)
            .map_err(|e| crate::package::describe(&sources, &e))?;
        let modules = files(&program.items);
        let dir = if input.is_dir() {
            input
        } else {
            input.parent().unwrap_or(Path::new(""))
        };
        let root = &crate::package::project_root(dir);
        let mut left: Vec<String> = modules.iter().filter_map(|m| from_root("", m)).collect();
        let mut found: Vec<(PathBuf, String)> = Vec::new();
        while let Some(to) = left.pop() {
            if found.iter().any(|(_, t)| *t == to) {
                continue;
            }
            let from = on_disk(root, &to);
            let text = std::fs::read_to_string(&from)
                .map_err(|e| format!("reading {}: {e}", from.display()))?;
            let dir = to.rsplit_once('/').map_or("", |d| d.0);
            for next in imported(&text) {
                // (What is not there is a comment's or a string's: the browser
                // says so of one that is meant.)
                if let Some(next) = from_root(dir, &next)
                    && on_disk(root, &next).is_file()
                {
                    left.push(next);
                }
            }
            found.push((from, to));
        }
        Ok(Scripts {
            modules,
            files: found,
        })
    }
}

/// The paths of the files beside it that a JavaScript file imports:
/// `import x from "./x.js"`, `export * from "./x.js"`, `import("./x.js")`.
fn imported(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for quote in ['"', '\''] {
        for part in [format!("{quote}./"), format!("{quote}../")] {
            for (i, _) in text.match_indices(&part) {
                let before = text[..i].trim_end().trim_end_matches('(').trim_end();
                if !(before.ends_with("from") || before.ends_with("import")) {
                    continue;
                }
                if let Some(path) = text[i + 1..].split(quote).next()
                    && !path.contains(['\n', '?', '#'])
                {
                    out.push(path.to_string());
                }
            }
        }
    }
    out
}

/// Where the file is, under `root`.
pub fn on_disk(root: &Path, path: &str) -> PathBuf {
    root.join(path)
}

#[cfg(test)]
mod tests {
    use super::{from_root, imported};

    #[test]
    fn a_path_stays_in_the_project() {
        assert_eq!(from_root("", "./a/b.js").as_deref(), Some("a/b.js"));
        assert_eq!(from_root("ui/x", "../b.js").as_deref(), Some("ui/b.js"));
        assert_eq!(from_root("ui", "../../b.js"), None);
    }

    #[test]
    fn files_beside_one_are_found() {
        let text = "import a from \"./a.js\";export*from'./b.js';const c=import(\"../c.js\");x(\"./no.js\");import d from \"d\"";
        let mut found = imported(text);
        found.sort();
        assert_eq!(found, ["../c.js", "./a.js", "./b.js"]);
    }
}
