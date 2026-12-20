//! The articles in `site/blog`: each `<slug>.md` becomes `blog/<slug>.html`, a
//! page of its own outside the book (whose sidebar is the reference, and would
//! age with them), in the landing page's style and without script, and
//! `blog/index.html` lists them. `site/build.sh` runs this after mdBook and the
//! landing page: `cargo run -p ayu-site-gen -- blog book/blog`.
//!
//! An article's first heading is its title, and its first paragraph says what it
//! is about (the page's description). Its code blocks name their language the
//! way the rest of the site's do (`site_language`), and `tests/docs.rs` checks
//! them as it checks SPEC's. Ayu code is highlighted here, when the page is
//! made, with the compiler's keywords (the book's pages do it in the browser,
//! `theme/ayu-highlight.js`, and these pages have no script).
//!
//! An article starts with the day it came out, in a metadata block:
//!
//! ```text
//! ---
//! date: 2026-12-17
//! ---
//! ```
//!
//! The date is shown above the title and given to search engines
//! (`article:published_time` and schema.org's `BlogPosting`), the list puts the
//! newest first, and `blog/feed.xml` is an Atom feed of them. An article with a
//! card of its own, `<slug>.png` beside it (1200x630, made from `card.html`),
//! shows it in a link to it; one without shows the landing page's.

use crate::markdown::site_language;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::fs;
use std::io;
use std::path::Path;

pub struct Article {
    pub slug: String,
    pub title: String,
    pub description: String,
    /// The day it came out, `YYYY-MM-DD`.
    pub date: String,
    /// The article as HTML, its title included.
    pub body: String,
    /// Whether it has a card of its own (`<slug>.png`).
    pub card: bool,
}

/// Writes every article of `source` (`site/blog`), the list of them and the
/// articles' stylesheet into `out`.
pub fn build(source: &Path, out: &Path, keywords: &[String]) -> io::Result<()> {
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
        let mut article = render(&slug, &fs::read_to_string(&entry)?, keywords);
        if !is_date(&article.date) {
            return Err(io::Error::other(format!(
                "{}: an article starts with the day it came out: `---`, `date: YYYY-MM-DD`, `---`",
                entry.display()
            )));
        }
        let card = source.join(format!("{slug}.png"));
        if card.exists() {
            fs::copy(&card, out.join(format!("{slug}.png")))?;
            article.card = true;
        }
        fs::write(out.join(format!("{slug}.html")), page(&article))?;
        articles.push(article);
    }
    newest_first(&mut articles);
    fs::write(out.join("index.html"), index(&articles))?;
    fs::write(out.join("feed.xml"), feed(&articles))?;
    fs::copy(source.join("style.css"), out.join("style.css"))?;
    println!("blog: {} article(s)", articles.len());
    Ok(())
}

/// The newest first; articles of the same day by their address.
fn newest_first(articles: &mut [Article]) {
    articles.sort_by(|a, b| b.date.cmp(&a.date).then(a.slug.cmp(&b.slug)));
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
        && (1..=12).contains(&s[5..7].parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&s[8..10].parse::<u32>().unwrap_or(0))
}

/// `2026-12-17` as `17 December 2026`.
fn long_date(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    if !is_date(date) {
        return date.to_string();
    }
    let month = date[5..7].parse::<usize>().unwrap_or(1);
    let day = date[8..10].parse::<u32>().unwrap_or(1);
    format!("{day} {} {}", MONTHS[month - 1], &date[..4])
}

/// The article's metadata block, `---` lines around `key: value` lines, and
/// the Markdown after it.
fn metadata(markdown: &str) -> (Vec<(String, String)>, &str) {
    let Some(rest) = markdown.strip_prefix("---\n") else {
        return (Vec::new(), markdown);
    };
    let Some(end) = rest.find("\n---\n") else {
        return (Vec::new(), markdown);
    };
    let fields = rest[..end]
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    (fields, &rest[end + 5..])
}

fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn render(slug: &str, markdown: &str, keywords: &[String]) -> Article {
    let (fields, markdown) = metadata(markdown);
    let date = fields
        .into_iter()
        .find(|(k, _)| k == "date")
        .map(|(_, v)| v)
        .unwrap_or_default();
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
    pulldown_cmark::html::push_html(&mut body, highlight_blocks(events, keywords).into_iter());
    Article {
        slug: slug.to_string(),
        title,
        description,
        date,
        body,
        card: false,
    }
}

/// Each Ayu code block, as one piece of HTML with its words highlighted.
fn highlight_blocks<'a>(events: Vec<Event<'a>>, keywords: &[String]) -> Vec<Event<'a>> {
    let mut out = Vec::new();
    let mut code: Option<String> = None;
    for event in events {
        match (&mut code, event) {
            (None, Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))))
                if &*info == "ayu" =>
            {
                code = Some(String::new())
            }
            (Some(text), Event::Text(t)) => text.push_str(&t),
            (Some(text), Event::End(TagEnd::CodeBlock)) => {
                let html = format!(
                    "<pre><code class=\"language-ayu\">{}</code></pre>\n",
                    highlight_ayu(text, keywords)
                );
                out.push(Event::Html(CowStr::from(html)));
                code = None;
            }
            (_, event) => out.push(event),
        }
    }
    out
}

/// Ayu code as HTML, with the classes the landing page colors: `k` a keyword,
/// `t` a type (a name that starts with a capital), `s` a string or a character,
/// `n` a number or `true`/`false`, `c` a comment, `f` the name a `fn` declares and
/// `h` a typed hole (`?name`). Text in `${...}` stays in its string's color.
pub fn highlight_ayu(code: &str, keywords: &[String]) -> String {
    let cs: Vec<char> = code.chars().collect();
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::new();
    let span = |out: &mut String, class: &str, text: &[char]| {
        let text: String = text.iter().collect();
        out.push_str(&format!("<span class=\"{class}\">{}</span>", escape(&text)));
    };
    let (mut i, mut after_fn) = (0, false);
    while i < cs.len() {
        let c = cs[i];
        let next = cs.get(i + 1).copied();
        let after_ident = i > 0 && is_ident(cs[i - 1]);
        let start = i;
        if c == '/' && next == Some('/') {
            while i < cs.len() && cs[i] != '\n' {
                i += 1;
            }
            span(&mut out, "c", &cs[start..i]);
        } else if c == '"' || (c == 't' && next == Some('"') && !after_ident) {
            i += if c == 't' { 2 } else { 1 };
            while i < cs.len() && cs[i] != '"' && cs[i] != '\n' {
                i += if cs[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(cs.len());
            span(&mut out, "s", &cs[start..i]);
        } else if c == '\'' {
            // A character, `'a'`, `'\n'` or `'\u{1F41F}'`; a quote alone is text.
            let close = (i + 2..cs.len().min(i + 12)).find(|&j| cs[j] == '\'');
            match close {
                Some(j) if j == i + 2 || cs[i + 1] == '\\' => {
                    i = j + 1;
                    span(&mut out, "s", &cs[start..i]);
                }
                _ => {
                    out.push_str(&escape("'"));
                    i += 1;
                }
            }
        } else if c.is_ascii_digit() && !after_ident {
            while i < cs.len()
                && (is_ident(cs[i])
                    || (cs[i] == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())))
            {
                i += 1;
            }
            span(&mut out, "n", &cs[start..i]);
        } else if c == '?' && next.is_some_and(|n| n.is_ascii_lowercase() || n == '_') {
            i += 1;
            while i < cs.len() && is_ident(cs[i]) {
                i += 1;
            }
            span(&mut out, "h", &cs[start..i]);
        } else if c.is_alphabetic() || c == '_' {
            while i < cs.len() && is_ident(cs[i]) {
                i += 1;
            }
            let word: String = cs[start..i].iter().collect();
            let class = if word == "true" || word == "false" {
                Some("n")
            } else if keywords.contains(&word) {
                Some("k")
            } else if after_fn {
                Some("f")
            } else if c.is_uppercase() {
                Some("t")
            } else {
                None
            };
            match class {
                Some(class) => span(&mut out, class, &cs[start..i]),
                None => out.push_str(&escape(&word)),
            }
            after_fn = word == "fn";
            continue;
        } else {
            out.push_str(&escape(&c.to_string()));
            i += 1;
        }
        if !c.is_whitespace() {
            after_fn = false;
        }
    }
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The page around an article or the list: the landing page's fonts,
/// stylesheet, bar and footer, and the tags of the card a link to it shows
/// (`path` is where it is served, under the site, `image` its card's address,
/// and `head` more tags for the article's own).
fn frame(
    title: &str,
    description: &str,
    path: &str,
    image: &str,
    head: &str,
    main: &str,
) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{description}">
<meta property="og:type" content="article">
<meta property="og:site_name" content="Ayu">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:url" content="{site}{path}">
<meta property="og:image" content="{image}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta name="twitter:card" content="summary_large_image">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin="">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Inter+Tight:wght@600;700;800&family=Inter:wght@400;500;600&family=JetBrains+Mono:wght@400;600&display=swap">
<link rel="icon" href="../landing/ayu-mark.svg">
<link rel="stylesheet" href="../landing/style.css">
<link rel="stylesheet" href="style.css">
<link rel="alternate" type="application/atom+xml" title="Ayu lang blog" href="{site}blog/feed.xml">
{head}</head>
<body>
<nav>
<a class="home" href="../"><img src="../landing/ayu-mark-dark.svg" alt=""><b>Ayu</b></a>
<a class="x" href="../tour/01-hello.html">Tour</a>
<a class="x" href="../playground.html">Playground</a>
<a class="x" href="../introduction.html">Docs</a>
<a class="x" href="./">Blog</a>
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
        image = escape(image),
        site = crate::SITE,
        repo = crate::REPO,
    )
}

/// Where an article's card is.
fn image(article: &Article) -> String {
    if article.card {
        format!("{}blog/{}.png", crate::SITE, article.slug)
    } else {
        format!("{}landing/card.png", crate::SITE)
    }
}

fn page(article: &Article) -> String {
    let url = format!("{}blog/{}", crate::SITE, article.slug);
    let json = crate::head::json;
    let linked = format!(
        "<script type=\"application/ld+json\">\n{{\n  \"@context\": \"https://schema.org\",\n  \"@type\": \"BlogPosting\",\n  \"headline\": {},\n  \"description\": {},\n  \"datePublished\": {},\n  \"url\": {},\n  \"image\": {},\n  \"isPartOf\": {{\"@type\": \"WebSite\", \"name\": \"Ayu lang\", \"url\": {}}}\n}}\n</script>\n",
        json(&article.title),
        json(&article.description),
        json(&article.date),
        json(&url),
        json(&image(article)),
        json(crate::SITE),
    );
    let head = format!(
        "<meta property=\"article:published_time\" content=\"{}\">\n{linked}",
        escape(&article.date)
    );
    frame(
        &format!("{} · Ayu lang", article.title),
        &article.description,
        &format!("blog/{}", article.slug),
        &image(article),
        &head,
        &format!(
            "<article>\n<p class=\"date\"><time datetime=\"{}\">{}</time></p>\n{}</article>",
            escape(&article.date),
            long_date(&article.date),
            article.body
        ),
    )
}

/// An Atom feed of the articles, the newest first. Its `updated` is the newest
/// article's day, so that building the site again does not change it.
fn feed(articles: &[Article]) -> String {
    let x = crate::sitemap::escape;
    let site = crate::SITE;
    let updated = articles.first().map_or("2026-12-16", |a| a.date.as_str());
    let entries: String = articles
        .iter()
        .map(|a| {
            let url = format!("{site}blog/{}", a.slug);
            // An entry is known by its id: readers would show every article as new
            // if it lost the `.html` it came out with.
            let id = format!("{url}.html");
            format!(
                "<entry>\n<title>{}</title>\n<link href=\"{}\"/>\n<id>{}</id>\n<published>{}T00:00:00Z</published>\n<updated>{}T00:00:00Z</updated>\n<summary>{}</summary>\n</entry>\n",
                x(&a.title),
                x(&url),
                x(&id),
                a.date,
                a.date,
                x(&a.description)
            )
        })
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\">\n<title>Ayu lang blog</title>\n<link href=\"{blog}\"/>\n<link rel=\"self\" href=\"{blog}feed.xml\"/>\n<id>{blog}</id>\n<updated>{updated}T00:00:00Z</updated>\n<author><name>Ayu</name></author>\n{entries}</feed>\n",
        blog = x(&format!("{site}blog/"))
    )
}

fn index(articles: &[Article]) -> String {
    let items: String = articles
        .iter()
        .map(|a| {
            format!(
                "<li><time datetime=\"{}\">{}</time><a href=\"{}.html\">{}</a><p>{}</p></li>\n",
                escape(&a.date),
                long_date(&a.date),
                a.slug,
                escape(&a.title),
                escape(&a.description)
            )
        })
        .collect();
    frame(
        "Articles · Ayu lang",
        "Articles about Ayu, a verified language for WebAssembly.",
        "blog/",
        &format!("{}landing/card.png", crate::SITE),
        "",
        &format!(
            "<article>\n<h1>Articles</h1>\n<p class=\"feed\"><a href=\"feed.xml\">Feed</a> (Atom)</p>\n<ul class=\"posts\">\n{items}</ul>\n</article>"
        ),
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
            &[],
        );
        assert_eq!(a.title, "Proofs pay");
        assert_eq!(a.description, "Ayu, for Wasm.");
        assert!(a.body.contains("<h1>Proofs <code>pay</code></h1>"));
    }

    #[test]
    fn a_link_to_a_page_shows_a_card() {
        let html = page(&render("proofs-pay", "# Proofs pay\n\nFor Wasm.", &[]));
        for tag in [
            r#"<meta property="og:title" content="Proofs pay · Ayu lang">"#,
            r#"<meta property="og:description" content="For Wasm.">"#,
            r#"<meta property="og:url" content="https://ayu-lang.org/blog/proofs-pay">"#,
            r#"<meta property="og:image" content="https://ayu-lang.org/landing/card.png">"#,
            r#"<meta name="twitter:card" content="summary_large_image">"#,
        ] {
            assert!(html.contains(tag), "{tag}");
        }
        assert!(index(&[]).contains(r#"content="https://ayu-lang.org/blog/""#));
    }

    #[test]
    fn code_blocks_name_their_language_as_the_site_does() {
        let a = render(
            "a",
            "```ayu run\npub fn main() with Stdio {}\n```\n```output\n1\n```\n```console\n$ ayu\n```",
            &[],
        );
        assert!(a.body.contains("<pre><code class=\"language-ayu\">"));
        assert!(a.body.contains("<pre><code class=\"language-text\">"));
        assert!(a.body.contains("<pre><code class=\"language-console\">"));
    }

    #[test]
    fn text_is_escaped() {
        let a = render("a", "# A & \"c\" < d\n\n`x < y`", &[]);
        assert!(a.body.contains("<code>x &lt; y</code>"));
        assert!(page(&a).contains("<title>A &amp; &quot;c&quot; &lt; d · Ayu lang</title>"));
    }

    fn words() -> Vec<String> {
        ["fn", "let", "requires", "ensures", "with", "true"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn ayu_code_is_highlighted_when_the_page_is_made() {
        let a = render(
            "a",
            "```ayu\nfn f(x: Int) -> Int\n  requires x < 10\n  = x\n```",
            &words(),
        );
        assert!(a.body.contains(
            "<pre><code class=\"language-ayu\"><span class=\"k\">fn</span> <span class=\"f\">f</span>(x: <span class=\"t\">Int</span>)"
        ));
        assert!(a.body.contains("x &lt; <span class=\"n\">10</span>"));
        // Other code is left to the page as it is.
        let b = render("b", "```console\n$ ayu run x.ayu\n```", &words());
        assert!(
            b.body
                .contains("<code class=\"language-console\">$ ayu run x.ayu")
        );
    }

    #[test]
    fn strings_comments_characters_and_holes() {
        let html = highlight_ayu(
            "let s = t\"a ${b} \\\" c\" // let \"x\"\nlet c = '\\n'\nlet h = ?todo\nlet ok = true\nlet v = x2",
            &words(),
        );
        assert!(html.contains("<span class=\"s\">t&quot;a ${b} \\&quot; c&quot;</span>"));
        assert!(html.contains("<span class=\"c\">// let &quot;x&quot;</span>"));
        assert!(html.contains("<span class=\"s\">'\\n'</span>"));
        assert!(html.contains("<span class=\"h\">?todo</span>"));
        assert!(html.contains("<span class=\"n\">true</span>"));
        assert!(html.ends_with("v = x2"));
    }

    const DATED: &str = "---\ndate: 2026-12-17\n---\n# Proofs & pay\n\nFor a < b.";

    #[test]
    fn an_article_starts_with_its_date() {
        let a = render("a", DATED, &[]);
        assert_eq!(a.date, "2026-12-17");
        assert_eq!(a.title, "Proofs & pay");
        assert!(!a.body.contains("date:"));
        let html = page(&a);
        assert!(html.contains(
            r#"<p class="date"><time datetime="2026-12-17">17 December 2026</time></p>"#
        ));
        assert!(html.contains(r#"<meta property="article:published_time" content="2026-12-17">"#));
        assert!(html.contains(r#""@type": "BlogPosting""#));
        assert!(html.contains(r#""headline": "Proofs & pay""#));
        assert!(html.contains(r#""description": "For a \u003c b.""#));
        assert!(html.contains(r#"<link rel="alternate" type="application/atom+xml""#));
        assert_eq!(render("b", "# B\n\nNo date.", &[]).date, "");
        assert!(is_date("2026-12-17"));
        for wrong in ["", "2026-13-01", "2026-12-32", "2026/12/17", "26-12-17"] {
            assert!(!is_date(wrong), "{wrong}");
        }
    }

    #[test]
    fn the_newest_comes_first_and_the_feed_says_so() {
        let mut articles = vec![
            render("old", "---\ndate: 2026-12-16\n---\n# Old\n\nFirst.", &[]),
            render("new", DATED, &[]),
        ];
        newest_first(&mut articles);
        assert_eq!(articles[0].slug, "new");
        let list = index(&articles);
        assert!(list.find("new.html").unwrap() < list.find("old.html").unwrap());
        assert!(list.contains("16 December 2026"));
        let xml = feed(&articles);
        assert!(xml.contains("<updated>2026-12-17T00:00:00Z</updated>\n<author>"));
        assert!(xml.contains("<id>https://ayu-lang.org/blog/new.html</id>"));
        assert!(xml.contains("<title>Proofs &amp; pay</title>"));
        assert!(xml.contains("<summary>For a &lt; b.</summary>"));
        assert!(xml.contains("<published>2026-12-16T00:00:00Z</published>"));
    }

    #[test]
    fn an_article_with_a_card_of_its_own_shows_it() {
        let mut a = render("a", DATED, &[]);
        assert!(page(&a).contains(
            r#"<meta property="og:image" content="https://ayu-lang.org/landing/card.png">"#
        ));
        a.card = true;
        let html = page(&a);
        assert!(
            html.contains(
                r#"<meta property="og:image" content="https://ayu-lang.org/blog/a.png">"#
            )
        );
        assert!(html.contains(r#""image": "https://ayu-lang.org/blog/a.png""#));
    }

    #[test]
    fn a_slug_is_an_address() {
        assert!(is_slug("proofs-pay-2"));
        assert!(!is_slug("Proofs pay"));
        assert!(!is_slug(""));
    }
}
