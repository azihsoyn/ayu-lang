//! Generates the book's sources (`site/src`) from the repository.
//!
//! Nothing under `site/src` is written by hand:
//!
//! | Pages | Made from |
//! | --- | --- |
//! | `index.md`, `language.md`, `internals.md` | `README.md` |
//! | `spec/*.md`, one per section and subsection | `SPEC.md` |
//! | `tour/*.md`, one per lesson | `tour/`: a lesson's leading comment is its text |
//! | `examples/*.md`, one per program | `examples/` |
//! | `cli.md` | the usage text in `src/main.rs` |
//! | `std/*.md` | the `pub` items of `src/std/*/*.ayu` |
//! | `prelude.md` | `src/prelude/*.ayu` |
//! | `assets/`, the favicon | `assets/logo/` |
//!
//! | `playground.md`, `playground/` | `site/playground/`, `src/web/ayu.js`, `site/controls` (built) and the examples a page can run |
//!
//! It also writes `site/theme/ayu-keywords.js`, the words to highlight in Ayu
//! code, from `src/lexer.rs` and `src/parser.rs`.

mod markdown;

use markdown::*;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const REPO: &str = "https://github.com/azihsoyn/ayu-lang";

const LOGO: &str = r#"<p align="center">
  <img class="logo logo-light" src="assets/ayu.svg" width="440" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu">
  <img class="logo logo-dark" src="assets/ayu-dark.svg" width="440" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu">
</p>"#;

const PLAYGROUND: &str = r#"# Playground

Ayu in this page: edit the program and press **Run** (or Ctrl+Enter).

<div id="ayu-playground"></div>

The compiler here is the real one, built for WebAssembly, and the program runs in your
browser. Nothing is sent to a server, and the page's address holds the code, so a link to
this page is a link to your program.

A page has fewer capabilities than a terminal:

- `Stdio` (printing), `Log` (each line printed as JSON, from `info` up), `Random` and
  reading the `Clock` work.
- `Spawn` (threads and channels) works under the deterministic scheduler of `ayu test`:
  threads run one at a time, and a schedule seed decides who runs at each point where they
  meet. **Run** uses seed 1, so a program runs the same way every time, and a deadlock is
  reported, not waited for. **Test** tries each test with 20 schedules and names the seed
  of one that fails. This needs a browser that can pause a WebAssembly call (JavaScript
  Promise Integration): Chrome and Edge can.
- `Fs`, `Env` and `Net` do not work. A program that uses one is rejected when it is
  compiled, and the error names the capability.
- A web app (`import "std/html"`, and a `main` that returns an `html.App`) is drawn under
  the editor, and its buttons and inputs work.
- A program is one file: it can `import` the standard packages, and no others.
- Contracts are checked as the program runs. Proving them before it runs
  (`ayu check --verify`) needs the Z3 solver, which the page does not have.
- A program that runs for more than 5 seconds is stopped.
"#;

/// The capabilities a page supplies (`src/web.rs`), and `Spawn`, which the
/// playground adds (`site/playground/threads.js`).
const PAGE_CAPABILITIES: &[&str] = &["Stdio", "Log", "Random", "Clock", "Dom", "Spawn"];

struct Site {
    /// The repository.
    root: PathBuf,
    /// `site/src`.
    out: PathBuf,
    /// The lines of `SUMMARY.md`, the book's table of contents.
    summary: Vec<String>,
    /// Section number ("7" or "7.3") to the file of its page under `spec/`.
    sections: BTreeMap<String, String>,
}

fn main() -> io::Result<()> {
    let site_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("site/gen is inside site/")
        .to_path_buf();
    let root = site_dir
        .parent()
        .expect("site/ is inside the repository")
        .to_path_buf();
    let out = site_dir.join("src");
    if out.exists() {
        fs::remove_dir_all(&out)?;
    }
    let (preamble, pages) = split_spec(&fs::read_to_string(root.join("SPEC.md"))?);
    let sections = pages
        .iter()
        .map(|p| (p.number.clone(), p.file.clone()))
        .collect();
    let mut site = Site {
        root,
        out,
        summary: Vec::new(),
        sections,
    };
    site.readme()?;
    site.tour()?;
    site.examples()?;
    site.spec(&preamble, &pages)?;
    site.summary.push("\n# Reference\n".into());
    site.cli()?;
    site.std()?;
    site.prelude()?;
    site.assets(&site_dir)?;
    site.keywords(&site_dir)?;
    site.playground(&site_dir)?;
    let summary = format!("# Summary\n\n{}", site.summary.join("\n"));
    site.write("SUMMARY.md", &summary)?;
    println!("site/src: {} pages", count_pages(&site.out)? - 1);
    Ok(())
}

fn count_pages(dir: &Path) -> io::Result<usize> {
    Ok(walk(dir)?
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .count())
}

/// Every file below `dir`, sorted.
fn walk(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in sorted_entries(dir)? {
        if entry.is_dir() {
            files.extend(walk(&entry)?);
        } else {
            files.push(entry);
        }
    }
    Ok(files)
}

fn sorted_entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut entries = fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

impl Site {
    fn read(&self, path: &str) -> io::Result<String> {
        fs::read_to_string(self.root.join(path))
    }

    fn write(&self, path: &str, text: &str) -> io::Result<()> {
        let target = self.out.join(path);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(target, format!("{}\n", text.trim_end_matches('\n')))
    }

    // ------------------------------------------------------------ README.md

    fn readme(&mut self) -> io::Result<()> {
        let sections = readme_sections(&self.read("README.md")?);
        let section = |name: &str| {
            sections
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, text)| text.as_str())
        };
        let prose = |line: &str| {
            let line = line.replace("](SPEC.md)", "](spec/index.md)");
            section_links(&line, &self.sections, "spec/")
        };

        // The README's own logo markup points at the repository's files.
        let mut index = replace_logo(section("").unwrap_or_default());
        if let Some(example) = section("Example") {
            index.push_str("\n\n## Example\n\n");
            index.push_str(example);
        }
        self.write("index.md", &map_prose(&index, prose))?;
        let mut summary = vec!["[Introduction](index.md)".to_string()];

        for (name, file, title) in [
            (
                "Language (current state)",
                "language.md",
                "The language at a glance",
            ),
            ("How it works", "internals.md", "How the compiler works"),
        ] {
            // A page of its own under docs/, which starts with its title;
            // or, where the README still holds it, the README's section.
            let own = format!("docs/{file}");
            if self.root.join(&own).is_file() {
                let (title, page) = own_page(&self.read(&own)?, title, prose);
                self.write(file, &page)?;
                summary.push(format!("[{title}]({file})"));
            } else if let Some(text) = section(name) {
                self.write(file, &format!("# {title}\n\n{}", map_prose(text, prose)))?;
                summary.push(format!("[{title}]({file})"));
            }
        }
        self.summary.extend(summary);
        Ok(())
    }

    // ----------------------------------------------------------------- tour

    /// The tour: a page for each program in `tour/`, in the order of their
    /// names. A lesson's leading comment is its text (its first line the
    /// title), and the rest is the program, in an editor.
    fn tour(&mut self) -> io::Result<()> {
        let dir = self.root.join("tour");
        if !dir.is_dir() {
            return Ok(());
        }
        let mut summary = vec!["\n# Tour\n".to_string()];
        // The lessons, for the tour's navigation (site/lessons).
        let mut listed = Vec::new();
        let lessons = sorted_entries(&dir)?
            .into_iter()
            .filter(|path| has_extension(path, "ayu"));
        for (i, path) in lessons.enumerate() {
            let source = fs::read_to_string(&path)?;
            let (name, stem) = (file_name(&path), file_stem(&path));
            let (title, text, program) = lesson(&source);
            let fence = if runs_in_a_page(program) {
                "ayu,run"
            } else {
                "ayu"
            };
            listed.push(format!(
                "{{\"title\":{},\"page\":{}}}",
                json_string(&title),
                json_string(&stem)
            ));
            let title = format!("{}. {title}", i + 1);
            // The blank lines let Markdown go on inside the element. The
            // navigation's app draws into the `div`.
            let page = format!(
                "# {title}\n\n<div class=\"tour-text\">\n\n\
                 <div class=\"ayu-tour-place\" data-page=\"{stem}\"></div>\n\n{text}\n\n\
                 <p class=\"tour-source\"><a href=\"{REPO}/blob/main/tour/{name}\">tour/{name}</a></p>\n\n\
                 </div>\n\n```{fence}\n{}\n```",
                program.trim_end()
            );
            self.write(&format!("tour/{stem}.md"), &page)?;
            summary.push(format!("- [{title}](tour/{stem}.md)"));
        }
        if summary.len() > 1 {
            self.summary.extend(summary);
        }
        let dir = self.out.join("playground");
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("lessons.json"),
            format!("[{}]\n", listed.join(",")),
        )?;
        Ok(())
    }

    // ------------------------------------------------------------- examples

    fn examples(&mut self) -> io::Result<()> {
        self.summary.push("\n# Examples\n".into());
        for path in sorted_entries(&self.root.join("examples"))? {
            let name = file_name(&path);
            if has_extension(&path, "ayu") {
                let source = fs::read_to_string(&path)?;
                let stem = file_stem(&path);
                // A program a page can run gets an editor and a Run button.
                let fence = if runs_in_a_page(&source) {
                    "ayu,run"
                } else {
                    "ayu"
                };
                let page = format!(
                    "# {name}\n\n[examples/{name}]({REPO}/blob/main/examples/{name})\n\n\
                     ```sh\nayu run examples/{name}\n```\n\n```{fence}\n{}\n```",
                    source.trim_end()
                );
                self.write(&format!("examples/{stem}.md"), &page)?;
                self.summary.push(format!("- [{stem}](examples/{stem}.md)"));
            } else if path.is_dir() {
                let files = walk(&path)?;
                if !files.iter().any(|f| has_extension(f, "ayu")) {
                    continue;
                }
                let mut page =
                    format!("# {name}/\n\n[examples/{name}]({REPO}/tree/main/examples/{name})\n");
                for file in files {
                    let language = if has_extension(&file, "ayu") {
                        "ayu"
                    } else if has_extension(&file, "toml") || has_extension(&file, "lock") {
                        "toml"
                    } else {
                        continue;
                    };
                    let relative = file.strip_prefix(&path).unwrap_or(&file).display();
                    let text = fs::read_to_string(&file)?;
                    page.push_str(&format!(
                        "\n## {relative}\n\n```{language}\n{}\n```\n",
                        text.trim_end()
                    ));
                }
                self.write(&format!("examples/{name}.md"), &page)?;
                self.summary
                    .push(format!("- [{name}/](examples/{name}.md)"));
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------- SPEC.md

    fn spec(&mut self, preamble: &str, pages: &[SpecPage]) -> io::Result<()> {
        let links = |line: &str| section_links(line, &self.sections, "");
        let (title, rest) = preamble.trim().split_once('\n').unwrap_or((preamble, ""));
        let contents: Vec<String> = pages
            .iter()
            .map(|p| format!("{}- [{}]({})", "  ".repeat(p.depth - 1), p.title, p.file))
            .collect();
        self.write(
            "spec/index.md",
            &format!(
                "{title}\n\n{}\n\nThe specification is one file, \
                 [SPEC.md]({REPO}/blob/main/SPEC.md), so that it can be searched as a \
                 whole. These pages are that file, cut at its headings.\n\n{}\n",
                map_prose(rest, links),
                contents.join("\n")
            ),
        )?;
        let mut summary = vec![
            "\n# Specification\n".to_string(),
            "- [Overview](spec/index.md)".to_string(),
        ];
        for p in pages {
            let body = map_prose(p.body.join("\n").trim_matches('\n'), links);
            self.write(
                &format!("spec/{}", p.file),
                &format!("# {}\n\n{body}", p.title),
            )?;
            summary.push(format!(
                "{}- [{}](spec/{})",
                "  ".repeat(p.depth - 1),
                p.title,
                p.file
            ));
        }
        self.summary.extend(summary);
        Ok(())
    }

    // ------------------------------------------------------------ reference

    fn cli(&mut self) -> io::Result<()> {
        let source = self.read("src/main.rs")?;
        let Some(usage) = usage_text(&source) else {
            return Ok(());
        };
        self.write(
            "cli.md",
            &format!(
                "# Command line\n\nWhat `ayu` prints when it is run without a command \
                 ([src/main.rs]({REPO}/blob/main/src/main.rs)).\n\n```text\n{}\n```",
                usage.trim_end()
            ),
        )?;
        self.summary.push("- [Command line](cli.md)".into());
        Ok(())
    }

    fn std(&mut self) -> io::Result<()> {
        let dir = self.root.join("src").join("std");
        if !dir.is_dir() {
            return Ok(());
        }
        for package in sorted_entries(&dir)? {
            // A package is a directory, `src/std/yaml/yaml.ayu`.
            let stem = file_name(&package);
            let path = package.join(format!("{stem}.ayu"));
            if !path.is_file() {
                continue;
            }
            let source = fs::read_to_string(&path)?;
            let name = format!("{stem}/{stem}.ayu");
            let links = |text: &str| section_links(text, &self.sections, "../spec/");
            let mut page = format!("# std/{stem}\n\n");
            let about = leading_comment(&source);
            if !about.is_empty() {
                page.push_str(&links(&comment_markdown(&about)));
                page.push_str("\n\n");
            }
            page.push_str(&format!(
                "`import \"std/{stem}\"` — [src/std/{name}]({REPO}/blob/main/src/std/{name})\n"
            ));
            let items = public_items(&source);
            for (heading, functions) in [("Types", false), ("Functions", true)] {
                let mut found = items
                    .iter()
                    .filter(|item| item.signature.starts_with("pub fn") == functions)
                    .peekable();
                if found.peek().is_none() {
                    continue;
                }
                page.push_str(&format!("\n## {heading}\n"));
                for item in found {
                    page.push_str(&format!("\n```ayu\n{}\n```\n", item.signature));
                    if !item.comment.is_empty() {
                        page.push_str(&format!("\n{}\n", links(&comment_markdown(&item.comment))));
                    }
                }
            }
            self.write(&format!("std/{stem}.md"), &page)?;
            self.summary.push(format!("- [std/{stem}](std/{stem}.md)"));
        }
        Ok(())
    }

    fn prelude(&mut self) -> io::Result<()> {
        // Its pieces, a blank line between two, as the compiler reads them.
        let mut names: Vec<String> = fs::read_dir(self.root.join("src/prelude"))?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.ends_with(".ayu"))
            .collect();
        names.sort();
        let mut source = String::new();
        for name in names {
            if !source.is_empty() {
                source.push('\n');
            }
            source += &self.read(&format!("src/prelude/{name}"))?;
        }
        self.write(
            "prelude.md",
            &format!(
                "# The prelude\n\nThe part of the standard library that is written in Ayu and \
                 added to every program ([src/prelude/]({REPO}/tree/main/src/prelude)). \
                 `xs.len()` on a `List` calls `list_len(xs)`: methods of built-in types are \
                 the functions named `<type>_<method>`.\n\n```ayu\n{}\n```",
                source.trim_end()
            ),
        )?;
        self.summary.push("- [The prelude](prelude.md)".into());
        Ok(())
    }

    fn assets(&self, site_dir: &Path) -> io::Result<()> {
        let logo = self.root.join("assets").join("logo");
        let target = self.out.join("assets");
        fs::create_dir_all(&target)?;
        for name in [
            "ayu.svg",
            "ayu-dark.svg",
            "ayu-mark.svg",
            "ayu-mark-dark.svg",
        ] {
            fs::copy(logo.join(name), target.join(name))?;
        }
        let theme = site_dir.join("theme");
        fs::create_dir_all(&theme)?;
        fs::copy(logo.join("ayu-mark.svg"), theme.join("favicon.svg"))?;
        Ok(())
    }

    /// The playground: the page, and under `playground/` what it loads.
    fn playground(&mut self, site_dir: &Path) -> io::Result<()> {
        let dir = self.out.join("playground");
        fs::create_dir_all(&dir)?;
        fs::copy(
            self.root.join("src").join("web").join("ayu.js"),
            dir.join("ayu.js"),
        )?;
        for name in ["compiler.js", "runner.js", "threads.js", "worker.js"] {
            fs::copy(site_dir.join("playground").join(name), dir.join(name))?;
        }
        // The compiler, built by `site/build.sh`:
        // `cargo build --release -p ayu-playground --target wasm32-unknown-unknown`.
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.root.join("target"));
        let compiler = target
            .join("wasm32-unknown-unknown")
            .join("release")
            .join("ayu_playground.wasm");
        if compiler.is_file() {
            fs::copy(&compiler, dir.join("compiler.wasm"))?;
        } else {
            println!(
                "site/src: no compiler for the playground at {} (site/build.sh builds it); \
                 the Run buttons will not work",
                compiler.display()
            );
        }

        // The bar under each editor, an Ayu app built by `site/build.sh`:
        // `ayu build site/controls --target web`.
        let controls = target.join("site-controls").join("controls.wasm");
        if controls.is_file() {
            fs::copy(&controls, dir.join("controls.wasm"))?;
        } else {
            println!(
                "site/src: no controls for the editors at {} (site/build.sh builds them); \
                 the editors will have no Run button",
                controls.display()
            );
        }

        // The tour's navigation, an Ayu app built by `site/build.sh`:
        // `ayu build site/lessons --target web`.
        let lessons = target.join("site-lessons").join("lessons.wasm");
        if lessons.is_file() {
            fs::copy(&lessons, dir.join("lessons.wasm"))?;
        } else {
            println!(
                "site/src: no navigation for the tour at {} (site/build.sh builds it); \
                 the lessons will have none",
                lessons.display()
            );
        }

        // The playground page's app, built by `site/build.sh`:
        // `ayu build site/play --target web`.
        let play = target.join("site-play").join("play.wasm");
        if play.is_file() {
            fs::copy(&play, dir.join("play.wasm"))?;
        } else {
            println!(
                "site/src: no app for the playground page at {} (site/build.sh builds it); \
                 its editor will stay empty",
                play.display()
            );
        }

        let mut examples = Vec::new();
        for path in sorted_entries(&self.root.join("examples"))? {
            if !has_extension(&path, "ayu") {
                continue;
            }
            let source = fs::read_to_string(&path)?;
            if runs_in_a_page(&source) {
                examples.push(format!(
                    "{{\"name\":{},\"source\":{}}}",
                    json_string(&file_stem(&path)),
                    json_string(&source)
                ));
            }
        }
        fs::write(
            dir.join("examples.json"),
            format!("[{}]\n", examples.join(",")),
        )?;

        self.write("playground.md", PLAYGROUND)?;
        self.summary
            .insert(1, "[Playground](playground.md)".to_string());
        Ok(())
    }

    /// The words `theme/ayu-highlight.js` highlights, so that a new keyword
    /// in the compiler is one on the site.
    fn keywords(&self, site_dir: &Path) -> io::Result<()> {
        let words = keywords(&self.read("src/lexer.rs")?, &self.read("src/parser.rs")?);
        let (literals, keywords): (Vec<&str>, Vec<&str>) = words
            .iter()
            .map(String::as_str)
            .partition(|word| matches!(*word, "true" | "false"));
        fs::write(
            site_dir.join("theme").join("ayu-keywords.js"),
            format!(
                "// Generated by site/gen from src/lexer.rs and src/parser.rs.\n\
                 window.ayuKeywords = {{\n  keyword: \"{}\",\n  literal: \"{}\",\n}};\n",
                keywords.join(" "),
                literals.join(" ")
            ),
        )
    }
}

// ------------------------------------------------------------------ Markdown

/// Tags untagged code blocks, and applies `prose` to the lines outside them.
fn map_prose(text: &str, prose: impl Fn(&str) -> String) -> String {
    let mut out: Vec<String> = Vec::new();
    // The indentation and tag of the block being read, and its lines.
    let mut block: Option<(&str, &str, Vec<&str>)> = None;
    for line in text.split('\n') {
        let stripped = line.trim_start();
        match block.take() {
            None if stripped.starts_with("```") => {
                let indent = &line[..line.len() - stripped.len()];
                block = Some((indent, stripped[3..].trim(), Vec::new()));
            }
            None => out.push(prose(line)),
            Some((indent, tag, body)) if stripped.starts_with("```") => {
                let tag = if tag.is_empty() {
                    fence_language(&body)
                } else {
                    site_language(tag, || runs_in_a_page(&body.join("\n")))
                };
                out.push(format!("{indent}```{tag}"));
                out.extend(body.iter().map(|l| l.to_string()));
                out.push(format!("{indent}```"));
            }
            Some((indent, tag, mut body)) => {
                body.push(line);
                block = Some((indent, tag, body));
            }
        }
    }
    out.join("\n")
}

/// Turns `§7.3` into a link to that section's page.
/// A page kept in a file of its own under `docs/`: its title, from its
/// first heading (`default` when it has none), and its text for the site.
/// The file is one directory below the README, so its links to the
/// repository's files (`../SPEC.md`) are read as the README's are.
fn own_page(text: &str, default: &str, prose: impl Fn(&str) -> String) -> (String, String) {
    let title = text
        .lines()
        .find_map(|l| l.strip_prefix("# "))
        .unwrap_or(default)
        .trim()
        .to_string();
    let page = map_prose(text, |line| prose(&line.replace("](../", "](")));
    (title, page)
}

fn section_links(text: &str, sections: &BTreeMap<String, String>, prefix: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('§') {
        out.push_str(&rest[..at]);
        let after = &rest[at + '§'.len_utf8()..];
        let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).count();
        let mut len = digits(after);
        if len > 0 && after[len..].starts_with('.') {
            let minor = digits(&after[len + 1..]);
            if minor > 0 {
                len += 1 + minor;
            }
        }
        let number = &after[..len];
        let major = number.split('.').next().unwrap_or_default();
        match sections.get(number).or_else(|| sections.get(major)) {
            Some(file) => out.push_str(&format!("[§{number}]({prefix}{file})")),
            None => {
                out.push('§');
                out.push_str(number);
            }
        }
        rest = &after[len..];
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------------- SPEC.md

// ----------------------------------------------------------------- README.md

/// Replaces the README's centered logo with one that follows the book's theme.
fn replace_logo(intro: &str) -> String {
    let open = "<p align=\"center\">";
    let close = "</p>";
    match intro.find(open) {
        Some(start) => match intro[start..].find(close) {
            Some(len) => format!(
                "{}{LOGO}{}",
                &intro[..start],
                &intro[start + len + close.len()..]
            ),
            None => intro.to_string(),
        },
        None => intro.to_string(),
    }
}

// ---------------------------------------------------------------- Ayu source

/// Whether the site's playground can run `source`: it imports only standard
/// packages, and every capability its functions declare (`with Stdio, Spawn`) is one a
/// page has. The compiler decides in the end; this only chooses which
/// examples get a Run button.
fn runs_in_a_page(source: &str) -> bool {
    source.lines().all(|line| {
        let code = line.split("//").next().unwrap_or_default();
        let code = code.trim_start();
        if starts_with_word(code, "import") {
            // A page has the standard packages, and no directory for others;
            // and no RSA, so a program of `std/rsa` or `std/auth` would only
            // print `false`.
            let path = code["import".len()..].trim_start();
            return path.starts_with("\"std/")
                && !path.starts_with("\"std/rsa\"")
                && !path.starts_with("\"std/auth\"");
        }
        let mut rest = code;
        while let Some(at) = rest.find("with ") {
            let whole = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            rest = &rest[at + "with ".len()..];
            if !whole {
                continue;
            }
            let list = rest.split(['{', '=', '(', ')']).next().unwrap_or_default();
            let known = list
                .split(',')
                .map(str::trim)
                .take_while(|name| name.starts_with(|c: char| c.is_ascii_uppercase()))
                .all(|name| PAGE_CAPABILITIES.contains(&name));
            if !known {
                return false;
            }
        }
        true
    })
}

/// `text` as a JSON string.
fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // `<` too, so that the text can sit inside a page.
            c if c < ' ' || c == '<' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The language's keywords, in the order the compiler lists them: the words
/// the lexer makes tokens of (`"fn" => Tok::Fn`), then the ones the parser
/// gives a meaning by their place (`w == "import"`).
fn keywords(lexer: &str, parser: &str) -> Vec<String> {
    let is_word = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase());
    let mut words: Vec<String> = Vec::new();
    let mut add = |word: &str| {
        if is_word(word) && !words.iter().any(|w| w == word) {
            words.push(word.to_string());
        }
    };
    for line in lexer.lines() {
        if let Some((word, _)) = line
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split_once("\" => Tok::"))
        {
            add(word);
        }
    }
    let test = "w == \"";
    let mut rest = parser;
    while let Some(at) = rest.find(test) {
        rest = &rest[at + test.len()..];
        // `w` is the whole name, not the end of another.
        let whole = !parser[..parser.len() - rest.len() - test.len()]
            .ends_with(|c: char| c.is_alphanumeric() || c == '_');
        if let (true, Some(end)) = (whole, rest.find('"')) {
            add(&rest[..end]);
        }
    }
    words
}

/// The usage text: the string constant `USAGE` of `src/main.rs`.
fn usage_text(source: &str) -> Option<String> {
    let open = "const USAGE: &str = \"\\\n";
    let start = source.find(open)? + open.len();
    let len = source[start..].find("\";")?;
    Some(
        source[start..start + len]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\"),
    )
}

/// The comment a file starts with, without its `//`.
fn leading_comment(source: &str) -> String {
    let lines: Vec<&str> = source
        .split('\n')
        .map_while(|line| line.strip_prefix("//"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect();
    lines.join("\n").trim().to_string()
}

/// A tour lesson: the title and the text of its leading comment, and the
/// program after it.
fn lesson(source: &str) -> (String, String, &str) {
    let comment = leading_comment(source);
    let (title, text) = comment.split_once('\n').unwrap_or((&comment, ""));
    let lines = source
        .split_inclusive('\n')
        .take_while(|line| line.starts_with("//"));
    let program = &source[lines.map(str::len).sum::<usize>()..];
    (
        title.trim().to_string(),
        text.trim().to_string(),
        program.trim_start_matches('\n'),
    )
}

/// A comment as Markdown: its indented lines are code.
fn comment_markdown(comment: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut in_code = false;
    for line in comment.split('\n') {
        let blank = line.trim().is_empty();
        let indented = line.starts_with("  ") && !blank;
        if indented && !in_code {
            out.extend(["", "```ayu"]);
            in_code = true;
        } else if in_code && !indented && !blank {
            while out.last() == Some(&"") {
                out.pop();
            }
            out.extend(["```", ""]);
            in_code = false;
        }
        out.push(if in_code && !blank { &line[2..] } else { line });
    }
    if in_code {
        while out.last() == Some(&"") {
            out.pop();
        }
        out.push("```");
    }
    out.join("\n")
}

struct Item {
    comment: String,
    signature: String,
}

/// Where a function's body starts in `text`: its `{`, or the `=` of
/// `fn f() -> Int = expr`, outside any brackets.
fn body_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b'{' if depth == 0 => return Some(i),
            b'=' if depth == 0 => {
                let before = i.checked_sub(1).map(|j| bytes[j]);
                let after = bytes.get(i + 1);
                let operator = matches!(before, Some(b'<' | b'>' | b'=' | b'!'))
                    || matches!(after, Some(b'=' | b'>'));
                if !operator {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The `pub` items of a file: their comments and signatures.
fn public_items(source: &str) -> Vec<Item> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut items = Vec::new();
    let mut comment: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(text) = line.strip_prefix("//") {
            comment.push(text.strip_prefix(' ').unwrap_or(text));
        } else if line.starts_with("pub ") {
            let mut text = line.to_string();
            let is_type = ["pub struct", "pub enum", "pub trait"]
                .iter()
                .any(|word| starts_with_word(line, word));
            let signature = if is_type {
                // A type's body is part of what it is.
                while !text.trim_end().ends_with('}') && i + 1 < lines.len() {
                    i += 1;
                    text.push('\n');
                    text.push_str(lines[i]);
                }
                text
            } else {
                // A function's is not.
                while body_start(&text).is_none() && i + 1 < lines.len() {
                    i += 1;
                    text.push('\n');
                    text.push_str(lines[i]);
                }
                let end = body_start(&text).unwrap_or(text.len());
                text[..end].trim_end().to_string()
            };
            items.push(Item {
                comment: comment.join("\n").trim().to_string(),
                signature,
            });
            comment.clear();
        } else {
            comment.clear();
        }
        i += 1;
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections() -> BTreeMap<String, String> {
        [("7", "07-contracts.md"), ("7.3", "07-3-holes.md")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn section_references_become_links() {
        let s = sections();
        assert_eq!(
            section_links("see §7.3).", &s, ""),
            "see [§7.3](07-3-holes.md))."
        );
        // An unknown subsection links to its section; a period ends a number.
        assert_eq!(
            section_links("(§7.9, §7.)", &s, "spec/"),
            "([§7.9](spec/07-contracts.md), [§7](spec/07-contracts.md).)"
        );
        assert_eq!(section_links("§99 and §", &s, ""), "§99 and §");
    }

    #[test]
    fn a_page_of_its_own_keeps_its_title_and_its_links_are_the_readme_s() {
        let sections = BTreeMap::from([("7".to_string(), "07-contracts.md".to_string())]);
        // As `readme` reads the README's prose.
        let prose = |line: &str| {
            let line = line.replace("](SPEC.md)", "](spec/index.md)");
            section_links(&line, &sections, "spec/")
        };
        let text =
            "# The language\n\nSee [the SPEC](../SPEC.md), §7.\n\n```sh\ncat ../SPEC.md §7\n```\n";
        let (title, page) = own_page(text, "A default", prose);
        assert_eq!(title, "The language");
        assert_eq!(
            page,
            "# The language\n\nSee [the SPEC](spec/index.md), [§7](spec/07-contracts.md).\n\n```sh\ncat ../SPEC.md §7\n```\n"
        );
        // A page without a heading is named as the README's section was.
        assert_eq!(own_page("text", "A default", prose).0, "A default");
    }

    #[test]
    fn spec_is_cut_at_headings_outside_code() {
        let spec = "# Spec\n\nintro\n\n## 1. Goals\n\ngoal\n\n```\n## 2. not a heading\n```\n\n\
                    ## 12. Tooling\n\n### 12.1 `fmt`\n\nbody";
        let (preamble, pages) = split_spec(spec);
        assert_eq!(preamble.trim(), "# Spec\n\nintro");
        let files: Vec<&str> = pages.iter().map(|p| p.file.as_str()).collect();
        assert_eq!(files, ["01-goals.md", "12-tooling.md", "12-1-fmt.md"]);
        assert_eq!(pages[2].title, "12.1 `fmt`");
        assert!(pages[0].body.join("\n").contains("## 2. not a heading"));
    }

    #[test]
    fn untagged_blocks_get_a_language() {
        let text = "a §7\n```\nfn f() -> Int = 1\n```\n```\n$ ayu run §7\n```\n```js\nlet x\n```";
        let out = map_prose(text, |line| line.replace('§', "S"));
        assert_eq!(
            out,
            "a S7\n```ayu\nfn f() -> Int = 1\n```\n```console\n$ ayu run §7\n```\n```js\nlet x\n```"
        );
        assert_eq!(fence_language(&["format: a, b"]), "text");
    }

    #[test]
    fn checked_tags_render_as_ayu() {
        let text = "```ayu later\ntype A = Int\n```\n```ayu run\npub fn main() with Stdio {}\n```\n\
                    ```output\n1\n```\n```ayu run\nimport \"util\"\n```\n```ayu error expected\nx\n```";
        assert_eq!(
            map_prose(text, str::to_string),
            "```ayu\ntype A = Int\n```\n```ayu,run\npub fn main() with Stdio {}\n```\n\
             ```text\n1\n```\n```ayu\nimport \"util\"\n```\n```ayu\nx\n```"
        );
    }

    #[test]
    fn signatures_stop_at_the_body() {
        let source = "// Not attached.\n\n// Doubles `x`.\npub fn double(x: Int where x >= 0) -> Int = x * 2\n\
                      fn private() {}\n\
                      pub fn app[S](\n  update: fn(S) -> S,\n) -> App[S] with Dom {\n  body\n}\n\
                      pub enum Html {\n  Text(String)\n}\n";
        let items = public_items(source);
        let signatures: Vec<&str> = items.iter().map(|i| i.signature.as_str()).collect();
        assert_eq!(
            signatures,
            [
                "pub fn double(x: Int where x >= 0) -> Int",
                "pub fn app[S](\n  update: fn(S) -> S,\n) -> App[S] with Dom",
                "pub enum Html {\n  Text(String)\n}",
            ]
        );
        assert_eq!(items[0].comment, "Doubles `x`.");
    }

    #[test]
    fn indented_comment_lines_are_code() {
        assert_eq!(
            comment_markdown("Use it:\n\n  import \"std/html\"\n\n  main()\n\nThen run."),
            "Use it:\n\n\n```ayu\nimport \"std/html\"\n\nmain()\n```\n\nThen run."
        );
    }

    #[test]
    fn keywords_come_from_the_lexer_and_the_parser() {
        let lexer = "match word {\n    \"fn\" => Tok::Fn,\n    \"true\" => Tok::True,\n    \"_\" => Tok::Underscore,\n    w => Tok::Lower(w),\n}";
        let parser = "Tok::Lower(w) if w == \"import\" => {}\nif w == \"import\" {}\nif now == \"never\" {}\nif w == \"fn\" {}";
        assert_eq!(keywords(lexer, parser), ["fn", "true", "import"]);
    }

    #[test]
    fn a_page_runs_programs_within_its_capabilities() {
        assert!(runs_in_a_page("pub fn main() with Stdio {\n  print(1)\n}"));
        assert!(runs_in_a_page("fn roll() -> Int with Random, Clock = 1"));
        assert!(runs_in_a_page(
            "fn map[e](f: fn(Int) -> Int with e) -> Int with e = 1"
        ));
        assert!(runs_in_a_page(
            "// starts tasks with Spawn\nfn pure() -> Int = 1"
        ));
        assert!(runs_in_a_page("pub fn main() with Stdio, Spawn {\n}"));
        assert!(!runs_in_a_page("test \"reads\" with Fs {\n}"));
        assert!(runs_in_a_page(
            "import \"std/html\"\npub fn main() with Dom {}"
        ));
        assert!(!runs_in_a_page(
            "import \"util\"\npub fn main() with Stdio {}"
        ));
        // A page has no RSA.
        assert!(!runs_in_a_page(
            "import \"std/rsa\"\npub fn main() with Stdio {}"
        ));
    }

    #[test]
    fn a_lesson_is_a_comment_and_a_program() {
        let source =
            "// Hello\n//\n// Say `hi`.\n//\n//     ayu run x\n\n// Greets.\nfn main() {}\n";
        let (title, text, program) = lesson(source);
        assert_eq!(title, "Hello");
        assert_eq!(text, "Say `hi`.\n\n    ayu run x");
        assert_eq!(program, "// Greets.\nfn main() {}\n");
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(
            json_string("a \"b\"\n\t\\ </script>"),
            r#""a \"b\"\n\t\\ \u003c/script>""#
        );
    }

    #[test]
    fn usage_is_read_from_the_constant() {
        let source = "const USAGE: &str = \"\\\nusage:\n  ayu run \\\"x\\\"\";\nfn main() {}";
        assert_eq!(
            usage_text(source).as_deref(),
            Some("usage:\n  ayu run \"x\"")
        );
    }
}
