//! `ayu docs`: the reference of the standard packages, written from their
//! code. What a package does is said once, in the `///` comments on its
//! public items and at the top of its first file; this makes the Markdown
//! of `docs/std/` from them and from the declarations themselves, and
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

/// The reference of the standard package `path` (`std/http`).
pub fn page(path: &str) -> Result<Page, String> {
    let api = crate::json::parse(&crate::mcp::package(Some(path), None)?)?;
    let name = path.strip_prefix("std/").unwrap_or(path);
    let mut out = format!(
        "<!-- Made by `ayu docs` from src/std/{name}; edit the `///` comments there. -->\n\n# {path}\n\n"
    );
    let mut undocumented = Vec::new();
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
        markdown: out.trim_end().to_string() + "\n",
        undocumented: undocumented
            .into_iter()
            .map(|i| format!("{path}.{i}"))
            .collect(),
    })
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
    // Blank lines, held until the next line says whether they are in code.
    let mut blank = 0;
    for line in doc.lines() {
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        let indented = line.starts_with("  ");
        if in_code && !indented {
            out += "```\n";
            in_code = false;
        }
        out += &"\n".repeat(blank);
        blank = 0;
        if indented && !in_code {
            out += "```ayu\n";
            in_code = true;
        }
        out += if in_code { &line[2..] } else { line };
        out += "\n";
    }
    if in_code {
        out += "```\n";
    }
    out
}

fn code(text: &str) -> String {
    format!("```ayu\n{text}\n```\n\n")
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
            "Reads it:\n\n```ayu\nlet x = f()\ng(x)\n```\n\nThen more.\n"
        );
        assert_eq!(prose("End:\n  f()"), "End:\n```ayu\nf()\n```\n");
    }
}
