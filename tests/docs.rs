//! The documents are checked like code, so that what they say cannot drift
//! from what the compiler does (AGENTS.md, "Status claims"):
//!
//! - every code block in SPEC.md, README.md, AGENTS.md, docs/ (the reference
//!   `ayu docs` makes included) and the site's articles (site/blog) has a
//!   language, and
//!   an Ayu block compiles, runs, fails or is marked as an excerpt or a plan,
//!   as its info string says (`site/gen/src/markdown.rs` lists the tags);
//! - the commands and flags of `ayu`'s usage text and the tools of `ayu mcp`
//!   are the ones SPEC §12 and §12.10 list;
//! - every `§N` and `§N.M` names a section that exists;
//! - `features.toml`, the registry of what is implemented, agrees with the
//!   status the documents give.

#[path = "../site/gen/src/markdown.rs"]
mod markdown;

use markdown::{AYU_WORDS, Block, code_blocks, fence_language, readme_sections, split_spec};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;

const DOCUMENTS: &[&str] = &[
    "SPEC.md",
    "README.md",
    "AGENTS.md",
    "docs/language.md",
    "docs/internals.md",
];

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Panics with every problem found, one per line.
fn report(what: &str, problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{} {what}:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ---------------------------------------------------------------- code blocks

/// What an Ayu block's info string asks for.
enum Check<'a> {
    Compiles,
    /// It runs, with these experimental features turned on in an `ayu.toml`
    /// beside it (`ayu run experimental=markup`).
    Runs(Vec<&'a str>),
    Fails(&'a str),
    Lexes,
    Nothing,
}

fn check_of(info: &str) -> Option<Check<'_>> {
    let rest = info.strip_prefix("ayu")?;
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let rest = rest.trim();
    Some(match rest.split_once(' ').unwrap_or((rest, "")) {
        ("", _) => Check::Compiles,
        ("run", "") => Check::Runs(Vec::new()),
        ("run", more) => match more.trim().strip_prefix("experimental=") {
            Some(names) => Check::Runs(names.split(',').collect()),
            None => panic!("unknown tag in ```{info}"),
        },
        ("error", text) => Check::Fails(text.trim()),
        ("fragment", "") => Check::Lexes,
        ("later", "") => Check::Nothing,
        _ => panic!("unknown tag in ```{info}"),
    })
}

/// A scratch file for a block's program. One that turns on experimental
/// features is a project of its own, with an `ayu.toml` that names them.
fn scratch(name: &str, source: &str, features: &[&str]) -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("docs");
    if !features.is_empty() {
        dir = dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let names: Vec<String> = features.iter().map(|f| format!("{f:?}")).collect();
        std::fs::write(
            dir.join("ayu.toml"),
            format!(
                "[package]\nname = \"docs\"\nversion = \"0.1.0\"\nayu = \"0.1\"\n\n[experimental]\nfeatures = [{}]\n",
                names.join(", ")
            ),
        )
        .unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.ayu"));
    std::fs::write(&path, source).unwrap();
    path
}

fn check_block(doc: &str, block: &Block, next: Option<&Block>, problems: &mut Vec<String>) -> bool {
    let at = format!("{doc}:{}", block.line);
    let lines: Vec<&str> = block.body.lines().collect();
    if block.info.is_empty() {
        problems.push(format!(
            "{at}: a code block without a language (```{})",
            fence_language(&lines)
        ));
        return false;
    }
    let Some(check) = check_of(&block.info) else {
        // Other languages are not checked, but Ayu code must say it is Ayu.
        let looks_like_ayu = block.info == "text"
            && lines.iter().any(|line| {
                let line = line.trim_start();
                ["fn ", "pub fn ", "struct ", "enum ", "impl "]
                    .iter()
                    .any(|w| line.starts_with(w))
            });
        if looks_like_ayu {
            problems.push(format!("{at}: Ayu code in a ```text block"));
        }
        if block.info == "output" {
            problems.push(format!("{at}: an ```output block not after ```ayu run"));
        }
        return false;
    };
    let compiled = || ayu::check_mode(&block.body, ayu::Mode::Test);
    match check {
        Check::Compiles => {
            if let Err(e) = compiled() {
                problems.push(format!("{at}: does not compile: {e}"));
            }
        }
        Check::Fails(text) => match compiled() {
            Ok(_) => problems.push(format!("{at}: ```ayu error compiles")),
            Err(e) if !e.to_string().contains(text) => {
                problems.push(format!("{at}: the error is `{e}`, not one with `{text}`"))
            }
            Err(_) => {}
        },
        Check::Lexes => {
            if let Err(e) = ayu::lexer::lex(&block.body) {
                problems.push(format!("{at}: does not lex: {e}"));
            }
        }
        Check::Nothing => {}
        Check::Runs(features) => {
            let Some(output) = next.filter(|b| b.info == "output") else {
                problems.push(format!(
                    "{at}: ```ayu run without an ```output block after it"
                ));
                return false;
            };
            let name = format!("{}-{}", doc.replace(['.', '/'], "_"), block.line);
            let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
                .arg("run")
                .arg(scratch(&name, &block.body, &features))
                .env("AYU_NO_CACHE", "1")
                .output()
                .unwrap();
            let printed = String::from_utf8_lossy(&out.stdout);
            if !out.status.success() {
                problems.push(format!(
                    "{at}: does not run: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            } else if printed.trim_end() != output.body.trim_end() {
                problems.push(format!(
                    "{at}: prints\n{}\ninstead of\n{}",
                    printed.trim_end(),
                    output.body.trim_end()
                ));
            }
            return true;
        }
    }
    false
}

/// The documents, and the reference `ayu docs` makes in docs/ (the
/// command line's, the prelude's and the standard packages').
fn documents() -> Vec<String> {
    let mut all: Vec<String> = DOCUMENTS.iter().map(|d| d.to_string()).collect();
    all.push("docs/cli.md".into());
    all.push("docs/prelude.md".into());
    let mut std: Vec<String> = std::fs::read_dir("docs/std")
        .unwrap()
        .map(|e| format!("docs/std/{}", e.unwrap().file_name().to_string_lossy()))
        .collect();
    std.sort();
    all.extend(std);
    all.extend(articles());
    all
}

/// The site's articles, `site/blog/*.md` (site/README.md).
fn articles() -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir("site/blog")
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .map(|name| format!("site/blog/{name}"))
        .collect();
    all.sort();
    all
}

#[test]
fn code_blocks_are_checked() {
    let mut problems = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for doc in &documents() {
        let blocks = code_blocks(&read(doc));
        let mut skip = false;
        for (i, block) in blocks.iter().enumerate() {
            if std::mem::take(&mut skip) {
                continue;
            }
            *counts.entry(block.info.clone()).or_default() += 1;
            skip = check_block(doc, block, blocks.get(i + 1), &mut problems);
        }
    }
    eprintln!("code blocks by info string: {counts:?}");
    report("code blocks are wrong", problems);
}

#[test]
fn the_tags_are_read() {
    let blocks = code_blocks(
        "a\n```ayu run\nfn main() {}\n```\n  ```output\n  1\n    2\n  ```\n```\nx\n```\n",
    );
    let infos: Vec<&str> = blocks.iter().map(|b| b.info.as_str()).collect();
    assert_eq!(infos, ["ayu run", "output", ""]);
    assert_eq!(blocks[1].body, "1\n  2");
    assert_eq!(blocks[0].line, 2);
    assert!(matches!(
        check_of("ayu error expected `)`"),
        Some(Check::Fails("expected `)`"))
    ));
    assert!(check_of("ayuml").is_none());
    assert!(AYU_WORDS.contains(&"fn"));
}

// ---------------------------------------------------------------- the CLI

/// The usage text, `ayu --help` (`src/cli.rs`).
fn usage() -> String {
    ayu::cli::USAGE.to_string()
}

/// The `--flags` in `text`.
fn flags(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("--") {
        let after = &rest[at + 2..];
        let len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(after.len());
        let name = &after[..len];
        let starts_word = !rest[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        if starts_word && name.starts_with(|c: char| c.is_ascii_lowercase()) {
            out.push(format!("--{name}"));
        }
        rest = &after[len..];
    }
    out
}

/// Each command of the usage text, with its flags. A command's synopsis is
/// its `ayu` line and the lines after that start with `[`; the explanations
/// in parentheses are not part of it.
fn usage_commands() -> BTreeMap<String, BTreeSet<String>> {
    let mut commands: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut current = None;
    for line in usage().lines() {
        let trimmed = line.trim_start();
        let synopsis = trimmed.split("  (").next().unwrap_or_default();
        if let Some(rest) = trimmed.strip_prefix("ayu ") {
            let name = rest.split_whitespace().next().unwrap().to_string();
            commands.entry(name.clone()).or_default();
            current = Some(name);
        } else if !trimmed.starts_with('[') {
            continue;
        }
        let name = current.clone().unwrap();
        commands.get_mut(&name).unwrap().extend(flags(synopsis));
    }
    commands
}

/// The text of SPEC section `number` ("12" or "12.10"), without its
/// subsections.
fn spec_section(number: &str) -> String {
    let (_, pages) = split_spec(&read("SPEC.md"));
    let page = pages
        .iter()
        .find(|p| p.number == number)
        .unwrap_or_else(|| panic!("no §{number}"));
    page.body.join("\n")
}

/// SPEC §6.2 lists the names of the builtins, which a program's function
/// may not have, as the compiler has them.
#[test]
fn the_builtins_are_listed() {
    let section = spec_section("6.2");
    let listed = section
        .split("```text\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("a ```text block of names in §6.2");
    let listed: Vec<&str> = listed.split_whitespace().collect();
    let names = ayu::typeck::builtin_names();
    assert_eq!(
        listed,
        names,
        "SPEC §6.2's list differs from the compiler's; it should be:\n{}",
        wrap(&names)
    );
}

/// Names, space-separated, in lines of at most 90 characters.
fn wrap(names: &[&str]) -> String {
    let mut lines = vec![String::new()];
    for n in names {
        let line = lines.last_mut().unwrap();
        if !line.is_empty() && line.len() + 1 + n.len() > 90 {
            lines.push(n.to_string());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(n);
        }
    }
    lines.join("\n")
}

/// The rows of the Markdown tables in `text`, as cells, without their
/// headers.
fn table_rows(text: &str) -> Vec<Vec<String>> {
    let lines: Vec<&str> = text.lines().collect();
    let separator = |l: &str| l.starts_with("| ---") || l.starts_with("|---");
    lines
        .iter()
        .enumerate()
        .filter(|(i, l)| {
            l.starts_with('|') && !separator(l) && !lines.get(i + 1).is_some_and(|n| separator(n))
        })
        .map(|(_, l)| {
            l.trim_matches('|')
                .split(" | ")
                .map(|c| c.trim().to_string())
                .collect()
        })
        .collect()
}

const NOT_YET: &[&str] = &["*(later)*", "*(planned)*", "*(stage 2)*"];

/// The flags of a table row that it says exist: those not followed by a
/// *(later)* before the next flag.
fn claimed_flags(row: &str) -> Vec<String> {
    let found = flags(row);
    let mut out = Vec::new();
    let mut rest = row;
    for (i, flag) in found.iter().enumerate() {
        let at = rest.find(flag.as_str()).unwrap();
        rest = &rest[at + flag.len()..];
        let until = found
            .get(i + 1)
            .and_then(|next| rest.find(next.as_str()))
            .unwrap_or(rest.len());
        if !NOT_YET.iter().any(|m| rest[..until].contains(m)) {
            out.push(flag.clone());
        }
    }
    out
}

#[test]
fn the_command_table_matches_the_usage_text() {
    let commands = usage_commands();
    let table = table_rows(&spec_section("12"));
    let mut problems = Vec::new();
    // Each row's command: `ayu run ...` is `run`.
    let rows: Vec<(String, &Vec<String>)> = table
        .iter()
        .filter_map(|row| {
            let cell = row.first()?.trim_matches('`');
            let name = cell.strip_prefix("ayu ")?.split([' ', '`']).next()?;
            Some((name.to_string(), row))
        })
        .collect();
    for (name, command_flags) in &commands {
        let mine: Vec<&&Vec<String>> = rows
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, r)| r)
            .collect();
        if mine.is_empty() {
            problems.push(format!("`ayu {name}` has no row in the table of SPEC §12"));
            continue;
        }
        let text = mine
            .iter()
            .map(|r| r.join(" "))
            .collect::<Vec<_>>()
            .join(" ");
        for flag in command_flags {
            if !flags(&text).contains(flag) {
                problems.push(format!(
                    "`ayu {name} {flag}` is not in the table of SPEC §12"
                ));
            }
        }
    }
    for (name, row) in &rows {
        let later = NOT_YET.iter().any(|m| row[0].contains(m));
        match commands.get(name) {
            None if !later => problems.push(format!(
                "SPEC §12 lists `ayu {name}`, which the usage text does not have; \
                 mark it *(later)*"
            )),
            Some(known) if !later => {
                for flag in claimed_flags(&row.join(" | ")) {
                    if !known.contains(&flag) {
                        problems.push(format!(
                            "SPEC §12 lists `ayu {name} {flag}`, which the usage text does \
                             not have; mark it *(later)*"
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    report("differences between `ayu`'s usage and SPEC §12", problems);
}

#[test]
fn help_prints_the_usage_and_succeeds() {
    for arg in ["help", "--help", "-h"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ayu"))
            .arg(arg)
            .output()
            .unwrap();
        assert!(out.status.success(), "ayu {arg} failed");
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("usage:"));
    }
    let wrong = Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("nonsense")
        .output()
        .unwrap();
    assert!(!wrong.status.success());
}

/// The tools `ayu mcp` lists, with their arguments.
fn mcp_tools() -> BTreeMap<String, BTreeSet<String>> {
    let answer = ayu::mcp::handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .expect("an answer to tools/list");
    let mut tools = BTreeMap::new();
    // Each tool is `{"name":"...","description":...,"inputSchema":{..."properties":{"a":...`.
    for part in answer.split(r#"{"name":""#).skip(1) {
        let name = part.split('"').next().unwrap().to_string();
        let props = part
            .split(r#""properties":{"#)
            .nth(1)
            .unwrap_or_default()
            .split(r#"},"required""#)
            .next()
            .unwrap_or_default();
        // Each chunk but the last ends with the name of the next argument.
        let chunks: Vec<&str> = props.split(r#":{"type""#).collect();
        let args = chunks[..chunks.len().saturating_sub(1)]
            .iter()
            .filter_map(|p| p.rsplit('"').nth(1))
            .map(str::to_string)
            .collect();
        tools.insert(name, args);
    }
    tools
}

#[test]
fn the_mcp_table_matches_the_server() {
    let tools = mcp_tools();
    assert!(tools.contains_key("check"), "{tools:?}");
    let mut problems = Vec::new();
    let mut listed = BTreeSet::new();
    for row in table_rows(&spec_section("12.10")) {
        let name = row[0].trim_matches('`').to_string();
        let args: BTreeSet<String> = row[1]
            .split(", ")
            .map(|a| a.trim_matches('`').to_string())
            .collect();
        match tools.get(&name) {
            None => problems.push(format!(
                "SPEC §12.10 lists a tool `{name}` that ayu mcp lacks"
            )),
            Some(known) if known != &args => problems.push(format!(
                "`{name}` takes {known:?} in ayu mcp, {args:?} in SPEC §12.10"
            )),
            _ => {}
        }
        listed.insert(name);
    }
    for name in tools.keys().filter(|t| !listed.contains(*t)) {
        problems.push(format!("ayu mcp's tool `{name}` is not in SPEC §12.10"));
    }
    // The usage text names every tool too.
    let usage = usage();
    let line: String = usage
        .split("ayu mcp")
        .nth(1)
        .unwrap()
        .split("ayu get")
        .next()
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for name in tools.keys() {
        if !line.contains(name.as_str()) {
            problems.push(format!(
                "the usage text of `ayu mcp` does not name `{name}`"
            ));
        }
    }
    report("differences between ayu mcp and SPEC §12.10", problems);
}

// ---------------------------------------------------------- cross-references

/// The section numbers `§N` and `§N.M` in `text`, with their lines.
fn references(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        for part in line.split('§').skip(1) {
            let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).count();
            let mut len = digits(part);
            if len == 0 {
                continue;
            }
            if part[len..].starts_with('.') {
                let minor = digits(&part[len + 1..]);
                if minor > 0 {
                    len += 1 + minor;
                }
            }
            out.push((i + 1, part[..len].to_string()));
        }
    }
    out
}

#[test]
fn section_references_exist() {
    let (_, pages) = split_spec(&read("SPEC.md"));
    let sections: BTreeSet<&str> = pages.iter().map(|p| p.number.as_str()).collect();
    let mut problems = Vec::new();
    let docs = DOCUMENTS.iter().map(|d| d.to_string()).chain(articles());
    for doc in docs {
        for (line, number) in references(&read(&doc)) {
            if !sections.contains(number.as_str()) {
                problems.push(format!(
                    "{doc}:{line}: §{number} is not a section of SPEC.md"
                ));
            }
        }
    }
    report("references to sections that do not exist", problems);
}

// ------------------------------------------------------------- the registry

/// A feature of `features.toml`.
#[derive(Debug, Default)]
struct Feature {
    id: String,
    status: String,
    spec: String,
    readme: String,
    against: String,
}

/// `features.toml`: `[[feature]]` tables of `key = "value"` lines.
fn features() -> Vec<Feature> {
    let mut out: Vec<Feature> = Vec::new();
    for (i, line) in read("features.toml").lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[feature]]" {
            out.push(Feature::default());
            continue;
        }
        let (key, value) = line
            .split_once(" = ")
            .unwrap_or_else(|| panic!("features.toml:{}: not `key = \"value\"`", i + 1));
        let value = value.trim_matches('"').to_string();
        let f = out.last_mut().expect("a key before the first [[feature]]");
        match key.trim() {
            "id" => f.id = value,
            "status" => f.status = value,
            "spec" => f.spec = value,
            "readme" => f.readme = value,
            "against" => f.against = value,
            other => panic!("features.toml:{}: unknown key {other}", i + 1),
        }
    }
    out
}

const STATUSES: &[&str] = &[
    "implemented",
    "partial",
    "planned",
    "later",
    "decided-against",
];

#[test]
fn the_registry_agrees_with_the_documents() {
    let spec = read("SPEC.md");
    let (_, pages) = split_spec(&spec);
    let readme = read("docs/language.md");
    // The lines of the language at a glance that say what is missing.
    let limitations: Vec<String> = readme_sections(&readme)
        .into_iter()
        .flat_map(|(_, text)| {
            // The heading line, then the list after it, up to a blank line.
            let mut lines = text
                .lines()
                .skip_while(|l| !(l.contains("Current limitations") || l.contains("Not yet")));
            let heading = lines.next().map(str::to_lowercase);
            heading
                .into_iter()
                .chain(
                    lines
                        .skip_while(|l| l.trim().is_empty())
                        .take_while(|l| !l.trim().is_empty())
                        .map(str::to_lowercase),
                )
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        !limitations.is_empty(),
        "docs/language.md has no \"Current limitations\""
    );
    let against = spec
        .split("**Decided against, and why**")
        .nth(1)
        .expect("SPEC.md's \"Decided against\" list");
    let mut problems = Vec::new();
    let mut ids = BTreeSet::new();
    for f in features() {
        if !ids.insert(f.id.clone()) {
            problems.push(format!("{}: listed twice", f.id));
        }
        if !STATUSES.contains(&f.status.as_str()) {
            problems.push(format!(
                "{}: status `{}` is not one of {STATUSES:?}",
                f.id, f.status
            ));
        }
        let page = pages.iter().find(|p| p.number == f.spec);
        let Some(page) = page else {
            problems.push(format!("{}: §{} is not a section", f.id, f.spec));
            continue;
        };
        let done = f.status == "implemented";
        if done && NOT_YET.iter().any(|m| page.title.contains(m)) {
            problems.push(format!(
                "{} is implemented, but its section's heading says `{}`",
                f.id, page.title
            ));
        }
        if !done && f.status != "decided-against" && f.status != "partial" {
            // A planned feature's section says so somewhere.
            let text = format!("{}\n{}", page.title, page.body.join("\n"));
            if ![
                "(later)",
                "(planned)",
                "later",
                "planned",
                "not yet",
                "Not yet",
            ]
            .iter()
            .any(|m| text.contains(m))
            {
                problems.push(format!(
                    "{} is {}, but §{} does not say so",
                    f.id, f.status, f.spec
                ));
            }
        }
        if !f.readme.is_empty() {
            let named = limitations
                .iter()
                .find(|l| l.contains(&f.readme.to_lowercase()));
            match (done, named) {
                (true, Some(line)) => problems.push(format!(
                    "{} is implemented, but docs/language.md's limitations say: {line}",
                    f.id
                )),
                (false, None) => problems.push(format!(
                    "{} is {}, but docs/language.md's limitations do not name `{}`",
                    f.id, f.status, f.readme
                )),
                _ => {}
            }
        }
        if f.status == "decided-against" {
            if f.against.is_empty() || !against.contains(&f.against) {
                problems.push(format!(
                    "{} is decided against, but SPEC.md's \"Decided against\" list does not \
                     name `{}`",
                    f.id, f.against
                ));
            }
        } else if !f.against.is_empty() {
            problems.push(format!(
                "{}: `against` is for decided-against features",
                f.id
            ));
        }
    }
    report(
        "disagreements between features.toml and the documents",
        problems,
    );
}

/// The first sentence of the comment at the top of an example: what it shows.
fn example_summary(source: &str) -> Option<String> {
    let mut text = String::new();
    for line in source.lines() {
        let Some(rest) = line.strip_prefix("//") else {
            break;
        };
        // A blank comment line, or an indented command, ends the paragraph.
        if rest.trim().is_empty() || rest.starts_with("   ") {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(rest.trim());
    }
    if text.is_empty() {
        return None;
    }
    let mut end = text.len();
    let bytes = text.as_bytes();
    let mut in_code = false;
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'`' {
            in_code = !in_code;
        }
        if !in_code && *b == b'.' && (i + 1 == bytes.len() || bytes[i + 1] == b' ') {
            end = i + 1;
            break;
        }
    }
    Some(text[..end].replace('|', "\\|"))
}

/// `examples/README.md` is made from the examples' own comments, so the list
/// cannot drift from them; `AYU_BLESS=1 cargo test --test docs` writes it.
#[test]
fn the_examples_list_is_made_from_their_comments() {
    let mut entries: Vec<(String, String, String)> = Vec::new();
    let mut missing = Vec::new();
    for entry in std::fs::read_dir("examples").unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let (link, file) = if path.extension().is_some_and(|e| e == "ayu") {
            (name.clone(), path.clone())
        } else if path.join("main.ayu").exists() {
            (format!("{name}/"), path.join("main.ayu"))
        } else {
            continue;
        };
        match example_summary(&read(file.to_str().unwrap())) {
            Some(s) => entries.push((name, link, s)),
            None => missing.push(file.display().to_string()),
        }
    }
    report(
        "examples without a comment at the top saying what they show",
        missing,
    );
    entries.sort();
    let mut out = String::from(
        "# Examples\n\n<!-- Made from the comment at the top of each example by \
         `AYU_BLESS=1 cargo test --test docs`: change the comments, not this file. -->\n\n\
         Run one with `ayu run examples/<name>` (or `cargo run -- run ...` from a checkout); \
         the comment at its top says what else to try.\n\n\
         | Example | What it shows |\n|---|---|\n",
    );
    for (name, link, summary) in &entries {
        out.push_str(&format!("| [{name}]({link}) | {summary} |\n"));
    }
    let path = "examples/README.md";
    if std::env::var_os("AYU_BLESS").is_some() {
        std::fs::write(path, &out).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(path).unwrap_or_default(),
        out,
        "{path} is out of date; rewrite it with `AYU_BLESS=1 cargo test --test docs`"
    );
}
