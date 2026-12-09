//! The Markdown of `SPEC.md` and `README.md`: their code blocks, sections and
//! headings. The site generator uses it, and so does `tests/docs.rs`, which
//! includes this file (`#[path]`), so that both read the documents the same way.
//!
//! A code block's info string says what it holds and how CI checks it
//! (`tests/docs.rs`, and AGENTS.md):
//!
//! | Info string | Holds | Checked |
//! | --- | --- | --- |
//! | `ayu` | a whole program | it type-checks |
//! | `ayu run` | a program, followed by an `output` block | it runs and prints that output |
//! | `ayu run experimental=a,b` | the same, using experimental features (SPEC §13.9) | it runs with them turned on; the playground cannot |
//! | `ayu error <text>` | a program the compiler refuses | it fails to compile, with `<text>` in the message |
//! | `ayu fragment` | an excerpt: a signature, a few lines out of context | it lexes |
//! | `ayu later` | a planned feature | not checked |
//! | `output`, `sh`, `toml`, `text`, ... | anything else | not checked |
#![allow(dead_code)]

/// Words that start a line of Ayu code, to tell it from other untagged blocks.
pub const AYU_WORDS: &[&str] = &[
    "pub", "fn", "let", "var", "struct", "enum", "trait", "impl", "import", "test", "select",
    "spawn", "school", "type", "newtype", "extern", "theorem", "for",
];

pub fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}

/// Whether `line` starts with `word` as a whole word.
pub fn starts_with_word(line: &str, word: &str) -> bool {
    line.strip_prefix(word).is_some_and(|rest| {
        !rest
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// Guesses what an untagged code block holds.
pub fn fence_language(body: &[&str]) -> &'static str {
    if body.iter().any(|line| line.starts_with("$ ")) {
        "console"
    } else if body.iter().any(|line| line.contains("─▶")) {
        "text"
    } else if body.iter().any(|line| {
        let line = line.trim_start();
        AYU_WORDS.iter().any(|word| starts_with_word(line, word))
    }) {
        "ayu"
    } else {
        "text"
    }
}

pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !matches!(c, '`' | '*' | '"' | '\'' | '(' | ')') && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

pub struct SpecPage {
    /// "7" or "7.3".
    pub number: String,
    pub title: String,
    pub file: String,
    /// 1 for a section, 2 for a subsection.
    pub depth: usize,
    pub body: Vec<String>,
}

/// A heading `## 7. Title` or `### 7.3 Title`: its number and title.
pub fn spec_heading(line: &str) -> Option<(String, &str, usize)> {
    let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if let Some(rest) = line.strip_prefix("## ") {
        let (number, title) = rest.split_once(". ")?;
        all_digits(number).then(|| (number.to_string(), title, 1))
    } else if let Some(rest) = line.strip_prefix("### ") {
        let (number, title) = rest.split_once(' ')?;
        let (major, minor) = number.split_once('.')?;
        (all_digits(major) && all_digits(minor)).then(|| (number.to_string(), title, 2))
    } else {
        None
    }
}

/// Cuts SPEC.md at its `##` and `###` headings: the text before the first
/// section, and a page for each.
pub fn split_spec(spec: &str) -> (String, Vec<SpecPage>) {
    let mut preamble: Vec<&str> = Vec::new();
    let mut pages: Vec<SpecPage> = Vec::new();
    let mut in_block = false;
    for line in spec.split('\n') {
        if is_fence(line) {
            in_block = !in_block;
        }
        let heading = if in_block { None } else { spec_heading(line) };
        if let Some((number, title, depth)) = heading {
            let name: Vec<String> = number
                .split('.')
                .enumerate()
                .map(|(i, n)| if i == 0 { format!("{n:0>2}") } else { n.into() })
                .collect();
            let dot = if depth == 1 { "." } else { "" };
            pages.push(SpecPage {
                title: format!("{number}{dot} {title}"),
                file: format!("{}-{}.md", name.join("-"), slug(title)),
                number,
                depth,
                body: Vec::new(),
            });
        } else if let Some(page) = pages.last_mut() {
            page.body.push(line.to_string());
        } else {
            preamble.push(line);
        }
    }
    (preamble.join("\n"), pages)
}

/// The README cut at its `##` headings, in order. The text before the first
/// heading has the name "".
pub fn readme_sections(readme: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, Vec<&str>)> = vec![(String::new(), Vec::new())];
    let mut in_block = false;
    for line in readme.split('\n') {
        if is_fence(line) {
            in_block = !in_block;
        }
        match line.strip_prefix("## ") {
            Some(name) if !in_block => sections.push((name.to_string(), Vec::new())),
            _ => sections.last_mut().expect("never empty").1.push(line),
        }
    }
    sections
        .into_iter()
        .map(|(name, lines)| (name, lines.join("\n").trim_matches('\n').to_string()))
        .collect()
}

/// A fenced code block.
pub struct Block {
    /// The line of its opening fence, from 1.
    pub line: usize,
    /// The info string after the backticks, trimmed.
    pub info: String,
    /// Its lines, without the fence's indentation.
    pub body: String,
}

/// The fenced code blocks of `text`, in order.
pub fn code_blocks(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    // The indentation, opening line and info string of the block being read.
    let mut open: Option<(usize, usize, String, Vec<&str>)> = None;
    for (i, line) in text.split('\n').enumerate() {
        let stripped = line.trim_start();
        match open.take() {
            None if stripped.starts_with("```") => {
                let indent = line.len() - stripped.len();
                open = Some((indent, i + 1, stripped[3..].trim().to_string(), Vec::new()));
            }
            None => {}
            Some((_, line, info, body)) if stripped.starts_with("```") => blocks.push(Block {
                line,
                info,
                body: body.join("\n"),
            }),
            Some((indent, start, info, mut body)) => {
                let cut = line.len() - line.trim_start().len();
                body.push(&line[cut.min(indent)..]);
                open = Some((indent, start, info, body));
            }
        }
    }
    blocks
}

/// The language a block's info string names for the site's highlighter:
/// every `ayu ...` tag is Ayu, a program's output is text. An `ayu run`
/// block the playground can run (`runs`) gets its Run button.
pub fn site_language(info: &str, runs: impl FnOnce() -> bool) -> &str {
    match info.split_whitespace().collect::<Vec<_>>()[..] {
        ["ayu", "run"] if runs() => "ayu,run",
        ["ayu", ..] => "ayu",
        ["output"] => "text",
        _ => info,
    }
}
