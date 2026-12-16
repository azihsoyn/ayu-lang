//! The articles in `site/blog`: each `<slug>.md` becomes `blog/<slug>.html`, a
//! page of its own outside the book (whose sidebar is the reference, and would
//! age with them), in the landing page's style and without script, and
//! `blog/index.html` lists them. `site/build.sh` runs this after mdBook and the
//! landing page: `cargo run -p ayu-site-gen -- blog book/blog`.
//!
//! An article's first heading is its title, and its first paragraph says what it
//! is about (the page's description). Its code blocks name their language the
//! way the rest of the site's do (`site_language`), and `tests/docs.rs` checks
//! them as it checks SPEC's.

use crate::markdown::site_language;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::fs;
use std::io;
use std::path::Path;

pub struct Article {
    pub slug: String,
    pub title: String,
    pub description: String,
    /// The article as HTML, its title included.
    pub body: String,
}

/// Writes every article of `source` (`site/blog`), the list of them and the
/// articles' stylesheet into `out`.
pub fn build(source: &Path, out: &Path) -> io::Result<()> {
    fs::create_dir_all(out)?;
    let mut articles = Vec::new();
    for entry in crate::sorted_entries(source)? {
        if !crate::has_extension(&entry, "md") || crate::file_name(&entry) == "README.md" {
            continue;
        }
        let slug = crate::file_stem(&entry);
        if !is_slug(&slug) {
            return Err(io::Error::other(format!(
                "{}: an article's file name is its address, in lowercase letters, digits and `-`",
                entry.display()
            )));
        }
        let article = render(&slug, &fs::read_to_string(&entry)?);
        fs::write(out.join(format!("{slug}.html")), page(&article))?;
        articles.push(article);
    }
    fs::write(out.join("index.html"), index(&articles))?;
    fs::copy(source.join("style.css"), out.join("style.css"))?;
    println!("blog: {} article(s)", articles.len());
    Ok(())
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn render(slug: &str, markdown: &str) -> Article {
    let mut title = String::new();
    let mut description = String::new();
    let (mut in_title, mut in_first_paragraph, mut seen_paragraph) = (false, false, false);
    let events: Vec<Event> = Parser::new_ext(markdown, Options::ENABLE_TABLES)
        .map(|event| {
            match &event {
                Event::Start(Tag::Heading {
                    level: HeadingLevel::H1,
                    ..
                }) if title.is_empty() => in_title = true,
                Event::End(TagEnd::Heading(HeadingLevel::H1)) => in_title = false,
                Event::Start(Tag::Paragraph) if !seen_paragraph => {
                    (in_first_paragraph, seen_paragraph) = (true, true)
                }
                Event::End(TagEnd::Paragraph) => in_first_paragraph = false,
                Event::Text(text) | Event::Code(text) => {
                    if in_title {
                        title.push_str(text);
                    } else if in_first_paragraph {
                        description.push_str(text);
                    }
                }
                Event::SoftBreak if in_first_paragraph => description.push(' '),
                _ => {}
            }
            match event {
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                    let language = site_language(&info, || false).to_string();
                    Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(CowStr::from(
                        language,
                    ))))
                }
                event => event,
            }
        })
        .collect();
    let mut body = String::new();
    pulldown_cmark::html::push_html(&mut body, events.into_iter());
    Article {
        slug: slug.to_string(),
        title,
        description,
        body,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The page around an article or the list: the landing page's fonts,
/// stylesheet, bar and footer.
fn frame(title: &str, description: &str, main: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{description}">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Inter+Tight:wght@600;700;800&family=Inter:wght@400;500;600&family=JetBrains+Mono:wght@400;600&display=swap">
<link rel="stylesheet" href="../landing/style.css">
<link rel="stylesheet" href="style.css">
</head>
<body>
<nav>
<a class="home" href="../"><img src="../landing/ayu-mark-dark.svg" alt=""><b>Ayu</b></a>
<a class="x" href="../tour/01-hello.html">Tour</a>
<a class="x" href="../playground.html">Playground</a>
<a class="x" href="../introduction.html">Docs</a>
<a href="{repo}">GitHub</a>
</nav>
<main class="band post">
{main}
</main>
<footer>
<div class="wrap">
<img src="../landing/ayu-dark.svg" alt="Ayu">
<span>鮎, the sweetfish: its kanji holds 魚, fish, and 占, divination.</span>
<span>MIT or Apache-2.0.</span>
</div>
</footer>
</body>
</html>
"#,
        title = escape(title),
        description = escape(description),
        repo = crate::REPO,
    )
}

fn page(article: &Article) -> String {
    frame(
        &format!("{} · Ayu", article.title),
        &article.description,
        &format!("<article>\n{}</article>", article.body),
    )
}

fn index(articles: &[Article]) -> String {
    let items: String = articles
        .iter()
        .map(|a| {
            format!(
                "<li><a href=\"{}.html\">{}</a><p>{}</p></li>\n",
                a.slug,
                escape(&a.title),
                escape(&a.description)
            )
        })
        .collect();
    frame(
        "Articles · Ayu",
        "Articles about Ayu, a verified language for WebAssembly.",
        &format!("<article>\n<h1>Articles</h1>\n<ul class=\"posts\">\n{items}</ul>\n</article>"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_heading_is_the_title_and_the_first_paragraph_the_description() {
        let a = render(
            "a",
            "# Proofs `pay`\n\n*Ayu, for\nWasm.*\n\n## More\n\nNot this.",
        );
        assert_eq!(a.title, "Proofs pay");
        assert_eq!(a.description, "Ayu, for Wasm.");
        assert!(a.body.contains("<h1>Proofs <code>pay</code></h1>"));
    }

    #[test]
    fn code_blocks_name_their_language_as_the_site_does() {
        let a = render(
            "a",
            "```ayu run\npub fn main() with Stdio {}\n```\n```output\n1\n```\n```console\n$ ayu\n```",
        );
        assert!(a.body.contains("<pre><code class=\"language-ayu\">"));
        assert!(a.body.contains("<pre><code class=\"language-text\">"));
        assert!(a.body.contains("<pre><code class=\"language-console\">"));
    }

    #[test]
    fn text_is_escaped() {
        let a = render("a", "# A & \"c\" < d\n\n`x < y`");
        assert!(a.body.contains("<code>x &lt; y</code>"));
        assert!(page(&a).contains("<title>A &amp; &quot;c&quot; &lt; d · Ayu</title>"));
    }

    #[test]
    fn a_slug_is_an_address() {
        assert!(is_slug("proofs-pay-2"));
        assert!(!is_slug("Proofs pay"));
        assert!(!is_slug(""));
    }
}
