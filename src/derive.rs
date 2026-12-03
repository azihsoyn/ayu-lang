//! `struct Card derives Eq, Ord, Show { ... }`: impls written for a type from
//! its fields (SPEC §4, "Deriving").
//!
//! Each impl is generated as Ayu source and parsed, with every span set to
//! the trait's name in the `derives` clause, so that an error in it (a field
//! whose type does not implement the trait) points there.

use crate::ast::{EnumDecl, Item, StructDecl};
use crate::error::{CompileError, Span};

/// The traits that can be derived.
pub const DERIVABLE: [&str; 3] = ["Eq", "Ord", "Show"];

/// The impls a struct's `derives` clause asks for.
pub fn for_struct(s: &StructDecl) -> Result<Vec<Item>, CompileError> {
    let fields: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
    expand(&s.name, &s.generics, &s.derives, |name| match name {
        "Eq" => {
            let same: Vec<String> = fields
                .iter()
                .map(|f| format!("self.{f} == other.{f}"))
                .collect();
            let body = if same.is_empty() {
                "true".to_string()
            } else {
                same.join(" && ")
            };
            format!("fn eq(self, other: Self) -> Bool = {body}")
        }
        "Ord" => {
            let pairs: Vec<(String, String)> = fields
                .iter()
                .map(|f| (format!("self.{f}"), format!("other.{f}")))
                .collect();
            format!(
                "fn compare(self, other: Self) -> Int {{\n{}\n}}",
                lexicographic(&pairs)
            )
        }
        _ => {
            let shown: Vec<String> = fields
                .iter()
                .map(|f| format!("{f}: ${{self.{f}}}"))
                .collect();
            let text = if shown.is_empty() {
                s.name.clone()
            } else {
                format!("{} {{ {} }}", s.name, shown.join(", "))
            };
            format!("fn to_string(self) -> String = \"{}\"", escape(&text))
        }
    })
}

/// The impls an enum's `derives` clause asks for.
pub fn for_enum(e: &EnumDecl) -> Result<Vec<Item>, CompileError> {
    // Each variant with its fields' count.
    let variants: Vec<(&str, usize)> = e
        .variants
        .iter()
        .map(|v| (v.name.as_str(), v.fields.len()))
        .collect();
    let pattern = |name: &str, n: usize, prefix: &str| {
        if n == 0 {
            name.to_string()
        } else {
            let vars: Vec<String> = (0..n).map(|i| format!("{prefix}{i}")).collect();
            format!("{name}({})", vars.join(", "))
        }
    };
    let several = variants.len() > 1;
    expand(&e.name, &e.generics, &e.derives, |name| match name {
        "Eq" => {
            let mut arms = String::new();
            for &(v, n) in &variants {
                let same: Vec<String> = (0..n).map(|i| format!("a{i} == b{i}")).collect();
                let same = if same.is_empty() {
                    "true".to_string()
                } else {
                    same.join(" && ")
                };
                let other = if several { ", _ => false" } else { "" };
                arms += &format!(
                    "    {} => match other {{ {} => {same}{other} }}\n",
                    pattern(v, n, "a"),
                    pattern(v, n, "b")
                );
            }
            format!("fn eq(self, other: Self) -> Bool = match self {{\n{arms}  }}")
        }
        "Ord" => {
            // By the variants' order, then by their fields.
            let index = |of: &str| {
                let arms: Vec<String> = variants
                    .iter()
                    .enumerate()
                    .map(|(i, &(v, n))| format!("{} => {i}", pattern(v, n, "_")))
                    .collect();
                format!("match {of} {{ {} }}", arms.join(", "))
            };
            let mut arms = String::new();
            for &(v, n) in &variants {
                let pairs: Vec<(String, String)> =
                    (0..n).map(|i| (format!("a{i}"), format!("b{i}"))).collect();
                let other = if several { ", _ => 0" } else { "" };
                arms += &format!(
                    "    {} => match other {{ {} => {{\n{}\n}}{other} }}\n",
                    pattern(v, n, "a"),
                    pattern(v, n, "b"),
                    lexicographic(&pairs)
                );
            }
            if several {
                format!(
                    "fn compare(self, other: Self) -> Int {{\n  let i = {}\n  let j = {}\n  if i != j {{ i - j }} else {{ match self {{\n{arms}  }} }}\n}}",
                    wild(&index("self")),
                    wild(&index("other"))
                )
            } else {
                format!("fn compare(self, other: Self) -> Int = match self {{\n{arms}  }}")
            }
        }
        _ => {
            let mut arms = String::new();
            for &(v, n) in &variants {
                let shown: Vec<String> = (0..n).map(|i| format!("${{a{i}}}")).collect();
                let text = if n == 0 {
                    v.to_string()
                } else {
                    format!("{v}({})", shown.join(", "))
                };
                arms += &format!("    {} => \"{}\"\n", pattern(v, n, "a"), escape(&text));
            }
            format!("fn to_string(self) -> String = match self {{\n{arms}  }}")
        }
    })
}

/// A pattern's numbered wildcards (`_0`) as plain `_`.
fn wild(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '_' {
            while chars.peek().is_some_and(|d| d.is_ascii_digit()) {
                chars.next();
            }
        }
    }
    out
}

/// Compares pairs in order: the first that differ decide.
fn lexicographic(pairs: &[(String, String)]) -> String {
    let mut out = String::from("  var c = 0\n");
    for (i, (a, b)) in pairs.iter().enumerate() {
        if i == 0 {
            out += &format!("  c = {a}.compare({b})\n");
        } else {
            out += &format!("  if c == 0 {{ c = {a}.compare({b}) }}\n");
        }
    }
    out + "  c"
}

/// A type's name in generated string literals: Ayu escapes `\` and `"`.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Parses the impl of each derived trait; `method` writes the trait's method.
fn expand(
    type_name: &str,
    generics: &[String],
    derives: &[(String, Span)],
    method: impl Fn(&str) -> String,
) -> Result<Vec<Item>, CompileError> {
    let mut items = Vec::new();
    for (i, (name, span)) in derives.iter().enumerate() {
        if !DERIVABLE.contains(&name.as_str()) {
            return Err(CompileError::new(
                *span,
                format!(
                    "cannot derive '{name}'; the traits that can be derived are Eq, Ord and Show"
                ),
            ));
        }
        if derives[..i].iter().any(|(n, _)| n == name) {
            return Err(CompileError::new(
                *span,
                format!("'{name}' is derived twice"),
            ));
        }
        let (params, ty) = if generics.is_empty() {
            (String::new(), type_name.to_string())
        } else {
            let bounded: Vec<String> = generics.iter().map(|g| format!("{g}: {name}")).collect();
            (
                format!("[{}]", bounded.join(", ")),
                format!("{type_name}[{}]", generics.join(", ")),
            )
        };
        let src = format!("impl{params} {name} for {ty} {{\n  {}\n}}\n", method(name));
        let mut tokens = crate::lexer::lex(&src).map_err(|e| internal(*span, &src, e))?;
        for t in &mut tokens {
            t.span = *span;
        }
        let program = crate::parser::parse(tokens, &src).map_err(|e| internal(*span, &src, e))?;
        items.extend(program.items);
    }
    Ok(items)
}

fn internal(at: Span, src: &str, e: CompileError) -> CompileError {
    CompileError::new(
        at,
        format!("internal error deriving: {} in\n{src}", e.message),
    )
}
