//! `ayu docs`: the reference of the standard packages, written from their
//! code. What a package does is said once, in the `///` comments on its
//! public items and at the top of its first file; this makes the Markdown
//! of `docs/` from them and from the declarations themselves, and
//! `tests/std_docs.rs` checks that what is committed there is what it makes.

use crate::json::Value;

/// A standard package's reference, made: where it goes under `docs/std/`
/// (`http.md` for `std/http`), its Markdown, and the public items that have
/// no `///` comment.
pub struct Page {
    pub file: String,
    pub markdown: String,
    pub undocumented: Vec<String>,
}

/// The reference of every standard package, in the compiler's order.
pub fn std_pages() -> Result<Vec<Page>, String> {
    crate::package::std_paths().map(page).collect()
}

/// Every page `ayu docs` writes, with its path under `docs/`: the command
/// line's, the prelude's and each standard package's (`std/http.md`).
pub fn pages() -> Result<Vec<Page>, String> {
    let mut all = vec![cli_page(), prelude_page()?];
    for mut p in std_pages()? {
        p.file = format!("std/{}", p.file);
        all.push(p);
    }
    Ok(all)
}

/// The reference of the standard package `path` (`std/http`).
pub fn page(path: &str) -> Result<Page, String> {
    let api = crate::json::parse(&crate::mcp::package(Some(path), None)?)?;
    let name = path.strip_prefix("std/").unwrap_or(path);
    let mut out = format!(
        "<!-- Made by `ayu docs` from src/std/{name}; edit the `///` comments there. -->\n\n# {path}\n\n"
    );
    let mut undocumented = Vec::new();
    out += &where_it_runs(list(&api, "functions"));
    if let Some(doc) = text(&api, "doc").filter(|d| !d.is_empty()) {
        out += &prose(doc);
        out += "\n";
    }
    let types = list(&api, "types");
    if !types.is_empty() {
        out += "## Types\n\n";
        for t in types {
            let item = text(t, "name").unwrap_or_default();
            out += &format!("### {item}\n\n");
            out += &code(text(t, "declaration").unwrap_or_default());
            entry(&mut out, &mut undocumented, item, t);
        }
    }
    let impls = list(&api, "impls");
    if !impls.is_empty() {
        out += "## Traits implemented\n\n";
        for i in impls {
            out += &format!("- `{}`\n", i.as_str().unwrap_or_default());
        }
        out += "\n";
    }
    let functions = list(&api, "functions");
    if !functions.is_empty() {
        out += "## Functions\n\n";
        for f in functions {
            let item = text(f, "name").unwrap_or_default();
            out += &format!("### {item}\n\n");
            out += &code(text(f, "signature").unwrap_or_default());
            let caps: Vec<&str> = list(f, "capabilities")
                .iter()
                .filter_map(|c| c.as_str())
                .collect();
            if !caps.is_empty() {
                out += &format!("Needs {}.\n\n", ticked(&caps));
            }
            for (key, word) in [("requires", "Requires"), ("ensures", "Ensures")] {
                for clause in list(f, key).iter().filter_map(|c| c.as_str()) {
                    out += &format!("{word} `{clause}`.\n\n");
                }
            }
            entry(&mut out, &mut undocumented, item, f);
        }
    }
    Ok(Page {
        file: format!("{}.md", name.replace('/', "-")),
        markdown: tidy(&out),
        undocumented: undocumented
            .into_iter()
            .map(|i| format!("{path}.{i}"))
            .collect(),
    })
}

/// Where a package with `functions` does not run, as far as the capabilities
/// they need tell: `Dom` is a page's, and a page has few others.
fn where_it_runs(functions: &[Value]) -> String {
    use crate::effects::Effect;
    let mut needs: Vec<Effect> = Vec::new();
    for cap in functions.iter().flat_map(|f| list(f, "capabilities")) {
        let effect = Effect::ALL
            .iter()
            .find(|e| cap.as_str().is_some_and(|c| c.starts_with(e.name())));
        if let Some(e) = effect.filter(|e| !needs.contains(e)) {
            needs.push(*e);
        }
    }
    if needs.contains(&Effect::Dom) {
        return "**Runs only in a browser:** what starts an app needs `Dom`, which only a page has.\n\n"
            .into();
    }
    let lacking: Vec<&str> = Effect::ALL
        .iter()
        .filter(|e| needs.contains(e) && !crate::web::page_has(**e))
        .map(|e| e.name())
        .collect();
    if lacking.is_empty() {
        return String::new();
    }
    format!(
        "**Not in a browser:** the functions that need {}, which a page does not have.\n\n",
        ticked(&lacking)
    )
}

/// The command line's reference (`docs/cli.md`), from `ayu --help`
/// (`crate::cli::USAGE`): a section for each command, with its lines.
pub fn cli_page() -> Page {
    let mut out = String::from(
        "<!-- Made by `ayu docs` from src/cli.rs; edit `USAGE` there. -->\n\n# The `ayu` command\n\n",
    );
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();
    let mut after = Vec::new();
    // The section the lines go to: a command's lines may come in more than
    // one place (`ayu replay` with a recording, and with `--list`).
    let mut current = None;
    for line in crate::cli::USAGE.lines().skip_while(|l| *l == "usage:") {
        let command = line
            .strip_prefix("  ayu ")
            .and_then(|rest| rest.split_whitespace().next());
        match (command, current) {
            (Some(c), _) => {
                let at = match sections.iter().position(|(name, _)| name == c) {
                    Some(at) => at,
                    None => {
                        sections.push((c.to_string(), Vec::new()));
                        sections.len() - 1
                    }
                };
                sections[at].1.push(line);
                current = Some(at);
            }
            (None, Some(at)) if line.starts_with("  ") => sections[at].1.push(line),
            _ => {
                current = None;
                after.push(line);
            }
        }
    }
    for (name, lines) in &sections {
        let indent = lines
            .iter()
            .map(|l| l.len() - l.trim_start().len())
            .min()
            .unwrap_or(0);
        let text: Vec<&str> = lines.iter().map(|l| &l[indent.min(l.len())..]).collect();
        out += &format!("## ayu {name}\n\n");
        out += &format!("```text\n{}\n```\n\n", text.join("\n"));
    }
    let rest = after.join("\n");
    if !rest.trim().is_empty() {
        out += &format!("{}\n", rest.trim());
    }
    Page {
        file: "cli.md".into(),
        markdown: tidy(&out),
        undocumented: Vec::new(),
    }
}

/// The prelude's reference (`docs/prelude.md`): what every program has
/// without an import. The methods of the built-in types, the prelude's
/// types with their methods, and its other `pub` functions, each with its
/// `///` comment.
pub fn prelude_page() -> Result<Page, String> {
    use crate::ast::{Item, TypeExpr};
    let program = crate::check("pub fn main() {}").map_err(|e| e.message)?;
    let tokens = crate::lexer::lex(crate::PRELUDE).map_err(|e| e.message)?;
    let items = crate::parser::parse(tokens, crate::PRELUDE)
        .map_err(|e| e.message)?
        .items;
    let lines: Vec<&str> = crate::PRELUDE.lines().collect();
    let doc = |line: usize| crate::mcp::comment_above(&lines, line);
    // A function's or a method's comment, by its name in the prelude
    // (`string_split`, `Map.get`).
    let docs: std::collections::HashMap<&str, String> = items
        .iter()
        .filter_map(|i| match i {
            Item::Fn(f) => Some((f.name.as_str(), doc(f.span.line))),
            _ => None,
        })
        .collect();
    let mut undocumented = Vec::new();
    let mut out = String::from(
        "<!-- Made by `ayu docs` from src/prelude; edit the `///` comments there. -->\n\n# The prelude\n\n",
    );
    let intro: Vec<&str> = lines
        .iter()
        .take_while(|l| l.starts_with("///"))
        .map(|l| uncomment(l))
        .collect();
    if !intro.is_empty() {
        out += &prose(&intro.join("\n"));
        out += "\n";
    }
    out += "## Built-in types\n\n";
    for (on, methods) in &program.builtin_methods {
        out += &format!("### {on:?}\n\n");
        for m in methods {
            out += &format!("#### {}\n\n", m.name);
            match &m.signature {
                Some(sig) => out += &code(sig),
                None => out += &format!("`{}`, built into the compiler.\n\n", m.call),
            }
            let key = on.prefix().map(|p| format!("{p}_{}", m.name));
            let text = key
                .as_deref()
                .and_then(|k| docs.get(k))
                .filter(|d| !d.is_empty());
            match text {
                Some(d) => out += &prose(d),
                // The compiler's own are described where it lists them.
                None if m.signature.is_none() || m.name == "to_string" => {}
                None => undocumented.push(format!("{on:?}.{}", m.name)),
            }
            out += "\n";
        }
    }
    out += "## Types\n\n";
    for item in &items {
        let (name, span, public) = match item {
            Item::Struct(s) => (&s.name, s.span, s.public),
            Item::Enum(e) => (&e.name, e.span, e.public),
            Item::Trait(t) => (&t.name, t.span, t.public),
            Item::Capability(c) => (&c.name, c.span, c.public),
            _ => continue,
        };
        if !public {
            continue;
        }
        out += &format!("### {name}\n\n");
        out += &code(&header(&lines, span.line));
        match doc(span.line) {
            d if d.is_empty() => undocumented.push(name.clone()),
            d => out += &prose(&d),
        }
        out += "\n";
        // Its methods, and the functions called on the type (`Duration.ms`).
        for f in items.iter().filter_map(|i| match i {
            Item::Fn(f) => Some(f),
            _ => None,
        }) {
            let Some(owner) = &f.owner else { continue };
            let of_it = matches!(&owner.self_ty, TypeExpr::Named(n, _, _) if n == name);
            if !of_it || owner.trait_name.is_some() || !owner.public {
                continue;
            }
            let called = if owner.has_self {
                format!("x.{}", owner.method)
            } else {
                format!("{name}.{}", owner.method)
            };
            out += &format!("#### {called}\n\n");
            out += &code(&header(&lines, f.span.line));
            match docs.get(f.name.as_str()).filter(|d| !d.is_empty()) {
                Some(d) => out += &prose(d),
                None => undocumented.push(format!("{name}.{}", owner.method)),
            }
            out += "\n";
        }
    }
    out += "## Functions\n\n";
    for f in &program.prelude_functions {
        out += &format!("### {}\n\n", f.name);
        out += &code(&f.signature);
        match docs.get(f.name.as_str()).filter(|d| !d.is_empty()) {
            Some(d) => out += &prose(d),
            None => undocumented.push(f.name.clone()),
        }
        out += "\n";
    }
    Ok(Page {
        file: "prelude.md".into(),
        markdown: tidy(&out),
        undocumented,
    })
}

/// A declaration's first lines as written, up to its body: those its
/// parentheses span, without the `{` or `=` that starts the body.
fn header(lines: &[&str], line: usize) -> String {
    let mut out = Vec::new();
    let mut depth = 0i32;
    for l in lines.iter().skip(line.saturating_sub(1)) {
        depth += l.matches('(').count() as i32 - l.matches(')').count() as i32;
        out.push(l.trim());
        if depth <= 0 {
            break;
        }
    }
    let text = out.join(" ").replace("( ", "(").replace(" )", ")");
    let text = text.split(" = ").next().unwrap_or(&text);
    text.trim_end_matches('{').trim_end().to_string()
}

fn uncomment(line: &str) -> &str {
    let text = line.trim_start().trim_start_matches('/');
    text.strip_prefix(' ').unwrap_or(text)
}

/// An item's comment, or a note that it has none.
fn entry(out: &mut String, undocumented: &mut Vec<String>, item: &str, v: &Value) {
    match text(v, "doc").filter(|d| !d.trim().is_empty()) {
        Some(doc) => *out += &prose(doc),
        None => undocumented.push(item.to_string()),
    }
    *out += "\n";
}

/// A comment's text as Markdown: its lines indented by two spaces or more
/// are code, the rest prose as written.
fn prose(doc: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    // Inside a fence written in the comment: its lines are copied as they
    // are, info string and all (```ayu run, then ```output).
    let mut fenced = false;
    // Blank lines, held until the next line says whether they are in code.
    let mut blank = 0;
    for line in doc.lines() {
        if fenced || line.starts_with("```") {
            if line.starts_with("```") {
                fenced = !fenced && line.len() > 3;
            }
            out += &"\n".repeat(std::mem::take(&mut blank));
            out += line;
            out += "\n";
            continue;
        }
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        // An indented line right after prose (no blank line between) goes on
        // with it, like a list item's second line; code starts after a blank.
        let continues = !in_code && blank == 0 && !out.is_empty() && !out.ends_with("```\n");
        let indented = line.starts_with("  ") && !continues;
        if in_code && !indented {
            out += "```\n";
            in_code = false;
        }
        out += &"\n".repeat(blank);
        blank = 0;
        if indented && !in_code {
            // An indented example is an excerpt: tests/docs.rs lexes it. A
            // whole program goes in a fence, ```ayu or ```ayu run, and is
            // compiled or run.
            out += "```ayu fragment\n";
            in_code = true;
        }
        out += if in_code {
            &line[2..]
        } else if continues {
            line.trim_start()
        } else {
            line
        };
        out += "\n";
    }
    if in_code {
        out += "```\n";
    }
    out
}

/// The page's end, and no more than one blank line in a row: an item
/// without a comment leaves one where its text would be.
fn tidy(out: &str) -> String {
    let mut text = out.trim_end().to_string() + "\n";
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text
}

/// A declaration, without its body: tests/docs.rs lexes it.
fn code(text: &str) -> String {
    format!("```ayu fragment\n{text}\n```\n\n")
}

fn ticked(words: &[&str]) -> String {
    let words: Vec<String> = words.iter().map(|w| format!("`{w}`")).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    match v.get(key) {
        Some(Value::Arr(items)) => items,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::prose;

    #[test]
    fn indented_lines_are_code() {
        assert_eq!(
            prose("Reads it:\n\n  let x = f()\n  g(x)\n\nThen more."),
            "Reads it:\n\n```ayu fragment\nlet x = f()\ng(x)\n```\n\nThen more.\n"
        );
        assert_eq!(
            prose("End:\n\n  f()"),
            "End:\n\n```ayu fragment\nf()\n```\n"
        );
    }

    #[test]
    fn a_list_item_goes_on() {
        assert_eq!(
            prose("- one, and\n  more of it;\n- two"),
            "- one, and\nmore of it;\n- two\n"
        );
    }

    #[test]
    fn fences_are_kept() {
        let doc =
            "A program:\n\n```ayu run\nfn main() {\n\n  print(1)\n}\n```\n```output\n1\n```\nDone.";
        assert_eq!(
            prose(doc),
            "A program:\n\n```ayu run\nfn main() {\n\n  print(1)\n}\n```\n```output\n1\n```\nDone.\n"
        );
    }
}
