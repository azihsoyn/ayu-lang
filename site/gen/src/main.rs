//! Generates the book's sources (`site/src`) from the repository.
//!
//! Nothing under `site/src` is written by hand:
//!
//! | Pages | Made from |
//! | --- | --- |
//! | `introduction.md`, `installation.md`, `language.md`, `internals.md` | `README.md` |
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
//!
//! `ayu-site-gen blog <out>` writes the articles of `site/blog` into `<out>`
//! instead (`blog.rs`): pages outside the book, which `site/build.sh` makes after it.
//! `ayu-site-gen pages <site>` then finishes the built site from the pages in it:
//! their head tags (`head.rs`), `sitemap.xml` and `robots.txt` (`sitemap.rs`).

mod blog;
mod head;
mod links;
mod markdown;
mod sitemap;

use markdown::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const REPO: &str = "https://github.com/azihsoyn/ayu-lang";
/// Where the site is served: a link card (og:image, og:url) needs a whole URL.
const SITE: &str = "https://ayu-lang.org/";

const LOGO: &str = r#"<p align="center">
  <img class="logo logo-light" src="assets/ayu.svg" width="440" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu">
  <img class="logo logo-dark" src="assets/ayu-dark.svg" width="440" alt="Ayu logo: a sweetfish leaping over brushed waves, with the word ayu">
</p>"#;

/// What is said of a kind of benchmark: its `kind` in `bench/results/index.json`,
/// its title, and what it measures. A kind that is not here has its name for a title.
const BENCHMARKS: &[(&str, &str, &str)] = &[
    (
        "json",
        "JSON",
        "How long Ayu takes to read and write JSON next to libraries of other languages, from the\n\
         programs in [bench/json](https://github.com/azihsoyn/ayu-lang/tree/main/bench/json).",
    ),
    (
        "programs",
        "Programs",
        "The same algorithms in Ayu and in other languages. Ayu runs as Wasm, and the others as\n\
         native programs. [bench/NOTES.md](https://github.com/azihsoyn/ayu-lang/blob/main/bench/NOTES.md)\n\
         says what each program does.",
    ),
    (
        "tasks",
        "Tasks and channels",
        "How long it takes to start tasks and to send between them. Ayu's tasks run on the\n\
         scheduler of [greent](https://github.com/azihsoyn/greent-wasmtime).",
    ),
    (
        "wasm",
        "Everything as Wasm",
        "The same programs with the other languages compiled to Wasm too.",
    ),
];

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
- A web app (`import "std/browser"`, and a `main` that returns a `browser.App`) is drawn under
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [command, out] = &args[..]
        && command == "blog"
    {
        let words = keywords(
            &fs::read_to_string(root.join("src/lexer.rs"))?,
            &fs::read_to_string(root.join("src/parser.rs"))?,
        );
        return blog::build(&site_dir.join("blog"), Path::new(out), &words);
    }
    if let [command, site] = &args[..]
        && command == "pages"
    {
        return sitemap::build(Path::new(site));
    }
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
    site.benchmarks()?;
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
            let line = repository_links(&line.replace("](SPEC.md)", "](spec/index.md)"));
            section_links(&line, &self.sections, "spec/")
        };

        // The README's own logo markup points at the repository's files.
        let mut index = replace_logo(section("").unwrap_or_default());
        if let Some(example) = section("Example") {
            index.push_str("\n\n## Example\n\n");
            index.push_str(example);
        }
        // Not index.md: the site's root is the landing page (site/landing),
        // written over the book's index.html once mdBook is done.
        self.write("introduction.md", &map_prose(&index, prose))?;
        let mut summary = vec!["[Introduction](introduction.md)".to_string()];
        if let Some(install) = section("Install") {
            self.write(
                "installation.md",
                &format!("# Installation\n\n{}", map_prose(install, prose)),
            )?;
            summary.push("[Installation](installation.md)".to_string());
        }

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
        // Its pages are in spec/; the reference made in docs/ (`docs/std/json.md`)
        // is one directory up on the site (`../std/json.md`).
        let links = |line: &str| {
            let line = repository_links(&line.replace("](docs/", "](../"));
            section_links(&line, &self.sections, "")
        };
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

    /// A page of the reference `ayu docs` makes, `docs/<from>` (committed,
    /// and checked to be current), as the site's `<to>`: its `§` links to
    /// the specification's pages, `prefix` up from where it is.
    fn reference(&self, from: &str, to: &str, prefix: &str) -> io::Result<bool> {
        let Ok(text) = self.read(&format!("docs/{from}")) else {
            return Ok(false);
        };
        // The note that the page is made, for the repository's readers.
        let text = match text.split_once('\n') {
            Some((first, rest)) if first.starts_with("<!--") => rest.trim_start(),
            _ => text.as_str(),
        };
        let links = |line: &str| section_links(line, &self.sections, prefix);
        self.write(to, &map_prose(text, links))?;
        Ok(true)
    }

    fn cli(&mut self) -> io::Result<()> {
        if self.reference("cli.md", "cli.md", "spec/")? {
            self.summary.push("- [Command line](cli.md)".into());
        }
        Ok(())
    }

    fn std(&mut self) -> io::Result<()> {
        let Ok(entries) = fs::read_dir(self.root.join("docs/std")) else {
            return Ok(());
        };
        let mut stems: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix(".md").map(str::to_string))
            .collect();
        stems.sort();
        for stem in stems {
            if self.reference(
                &format!("std/{stem}.md"),
                &format!("std/{stem}.md"),
                "../spec/",
            )? {
                self.summary.push(format!("- [std/{stem}](std/{stem}.md)"));
            }
        }
        Ok(())
    }

    fn prelude(&mut self) -> io::Result<()> {
        if self.reference("prelude.md", "prelude.md", "spec/")? {
            self.summary.push("- [The prelude](prelude.md)".into());
        }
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
        // The runtime, and the stand-in for the DOM it loads for an app
        // started without an element (the playground's tests).
        for name in ["ayu.js", "dom.js"] {
            fs::copy(self.root.join("src").join("web").join(name), dir.join(name))?;
        }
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

        // The benchmarks page's app, built by `site/build.sh`:
        // `ayu build site/bench --target web`.
        let bench = target.join("site-bench").join("bench.wasm");
        if bench.is_file() {
            fs::copy(&bench, dir.join("bench.wasm"))?;
        } else {
            println!(
                "site/src: no app for the benchmarks page at {} (site/build.sh builds it); \
                 the page will show nothing",
                bench.display()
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
        add_before_language(
            &mut self.summary,
            vec!["[Playground](playground.md)".to_string()],
        );
        Ok(())
    }

    /// A page for each kind of benchmark (`benchmarks/json`), the list of them, and
    /// the measurements they show: what `bench/json/run.sh --keep` kept in
    /// `bench/results`. No page without one.
    fn benchmarks(&mut self) -> io::Result<()> {
        let results = self.root.join("bench").join("results");
        if !results.join("index.json").is_file() {
            return Ok(());
        }
        let dir = self.out.join("bench-results");
        fs::create_dir_all(&dir)?;
        for path in sorted_entries(&results)? {
            if has_extension(&path, "json") {
                fs::copy(&path, dir.join(file_name(&path)))?;
            }
        }
        let mut list = "# Benchmarks\n\nHow long Ayu takes, next to other languages.\n".to_string();
        let mut summary = vec!["[Benchmarks](benchmarks/index.md)".to_string()];
        for kind in kinds(&self.read("bench/results/index.json")?) {
            let (title, what) = BENCHMARKS
                .iter()
                .find(|(of, ..)| *of == kind)
                .map_or((kind.as_str(), ""), |(_, title, what)| (*title, *what));
            self.write(
                &format!("benchmarks/{kind}.md"),
                &format!(
                    "# Benchmarks: {title}\n\n{what}\n\n\
                     <div id=\"ayu-bench\" data-kind=\"{kind}\"></div>\n"
                ),
            )?;
            list.push_str(&format!("\n## [{title}]({kind}.md)\n\n{what}\n"));
            summary.push(format!("[Benchmarks: {title}](benchmarks/{kind}.md)"));
        }
        self.write("benchmarks/index.md", &list)?;
        add_before_language(&mut self.summary, summary);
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

/// Adds `entries` to the table of contents after the pages that come first (the
/// introduction, the installation, and what was added before), which is before
/// the page on the language.
fn add_before_language(summary: &mut Vec<String>, entries: Vec<String>) {
    let at = summary
        .iter()
        .position(|line| line.ends_with("](language.md)"))
        .unwrap_or(summary.len());
    summary.splice(at..at, entries);
}

/// The kinds of benchmark in `bench/results/index.json`, each once, by name. A
/// kind is the end of an address, so it is lower-case letters, digits and `-`.
fn kinds(index: &str) -> BTreeSet<String> {
    index
        .split("\"kind\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').nth(1))
        .filter(|kind| {
            !kind.is_empty()
                && kind
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .map(str::to_string)
        .collect()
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

/// Links to what the site has no page for (`bench/README.md`, `x/querybuilder`)
/// go to the repository. GitHub sends a `blob` address of a folder on to it.
fn repository_links(line: &str) -> String {
    ["bench", "selfhost", "src", "tests", "tools", "x"]
        .iter()
        .fold(line.to_string(), |line, dir| {
            line.replace(&format!("]({dir}/"), &format!("]({REPO}/blob/main/{dir}/"))
        })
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
        // `RFC 4648 §5` is a section of the RFC, not of the specification.
        let words: Vec<&str> = out.split_whitespace().rev().take(2).collect();
        let elsewhere = words.len() == 2
            && words[1].trim_start_matches(['(', '[']) == "RFC"
            && words[0]
                .trim_end_matches(',')
                .chars()
                .all(|c| c.is_ascii_digit());
        match sections
            .get(number)
            .or_else(|| sections.get(major))
            .filter(|_| !elsewhere)
        {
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
            // print `false`; and no terminal for `std/term`.
            let path = code["import".len()..].trim_start();
            return path.starts_with("\"std/")
                && !path.starts_with("\"std/rsa\"")
                && !path.starts_with("\"std/auth\"")
                && !path.starts_with("\"std/term\"");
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
/// the lexer makes tokens of (its `KEYWORD_TOKENS`, `("fn", Tok::Fn)`), then
/// the parser's (`RESERVED`, the items' words, and `CONTEXTUAL`, the words
/// that are names elsewhere).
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
            .strip_prefix("(\"")
            .and_then(|rest| rest.split_once("\", Tok::"))
        {
            add(word);
        }
    }
    // The strings listed in `pub const RESERVED` and `pub const CONTEXTUAL`.
    let mut in_list = false;
    for line in parser.lines() {
        let mut line = line.trim();
        if line.starts_with("pub const RESERVED") || line.starts_with("pub const CONTEXTUAL") {
            in_list = true;
            line = line.split_once('=').map_or("", |(_, list)| list);
        }
        if !in_list {
            continue;
        }
        if let Some((list, _)) = line.split_once("];") {
            line = list;
            in_list = false;
        }
        for word in line.split([',', '[']) {
            if let Some(word) = word
                .trim()
                .strip_prefix('"')
                .and_then(|w| w.strip_suffix('"'))
            {
                add(word);
            }
        }
    }
    words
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
    fn an_rfc_s_sections_are_not_linked() {
        assert_eq!(
            section_links("(RFC 4648 §5) and §7", &sections(), "spec/"),
            "(RFC 4648 §5) and [§7](spec/07-contracts.md)"
        );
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
    fn links_to_files_without_a_page_go_to_the_repository() {
        assert_eq!(
            repository_links(
                "[a](bench/README.md#tasks), [b](x/querybuilder), [c](examples/x/y.md)"
            ),
            format!(
                "[a]({REPO}/blob/main/bench/README.md#tasks), \
                 [b]({REPO}/blob/main/x/querybuilder), [c](examples/x/y.md)"
            )
        );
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
    fn keywords_come_from_the_lexer_and_the_parser() {
        let lexer = "const KEYWORD_TOKENS: [(&str, Tok); 3] = [\n    (\"fn\", Tok::Fn),\n    (\"true\", Tok::True),\n    (\"_\", Tok::Underscore),\n];\nmatch t { (\"x\", y) => {} }";
        let parser = "pub const RESERVED: [&str; 2] = [\n    \"import\",\n    \"fn\",\n];\nif w == \"never\" {}\npub const CONTEXTUAL: [&str; 1] = [\"as\"];\nconst OTHER: [&str; 1] = [\n    \"no\",\n];";
        assert_eq!(keywords(lexer, parser), ["fn", "true", "import", "as"]);
    }

    #[test]
    fn the_compiler_s_own_keywords_are_found() {
        // If the lexer or the parser lists its words another way, this fails
        // instead of the site's highlighting going quietly blank.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |path: &str| fs::read_to_string(root.join(path)).unwrap();
        let words = keywords(&read("src/lexer.rs"), &read("src/parser.rs"));
        for word in ["fn", "let", "requires", "true", "import", "derives"] {
            assert!(
                words.iter().any(|w| w == word),
                "{word} is not among {words:?}"
            );
        }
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
        // Nor a terminal.
        assert!(!runs_in_a_page(
            "import \"std/term\"\npub fn main() with Stdio, Spawn {}"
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
    fn the_installation_stays_next_to_the_introduction() {
        let entries = |names: &[&str]| -> Vec<String> {
            names.iter().map(|n| format!("[{n}]({n}.md)")).collect()
        };
        let mut summary = entries(&["introduction", "installation", "language", "internals"]);
        add_before_language(&mut summary, entries(&["playground"]));
        add_before_language(&mut summary, entries(&["benchmarks", "json"]));
        let order = [
            "introduction",
            "installation",
            "playground",
            "benchmarks",
            "json",
            "language",
            "internals",
        ];
        assert_eq!(summary, entries(&order));
    }

    #[test]
    fn each_kind_of_benchmark_is_found_once() {
        let index = r#"{"files": [{"file": "b.json", "kind": "tasks"},
            {"file": "a.json", "kind":"json"}, {"file": "c.json", "kind": "json"},
            {"file": "d.json", "kind": "../up"}]}"#;
        assert_eq!(Vec::from_iter(kinds(index)), ["json", "tasks"]);
        assert!(kinds(r#"{"files": []}"#).is_empty());
    }

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(
            json_string("a \"b\"\n\t\\ </script>"),
            r#""a \"b\"\n\t\\ \u003c/script>""#
        );
    }
}
