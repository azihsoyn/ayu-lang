//! What each built page tells a search engine and a link card, put in its
//! `<head>` once the site is built: its address (`rel="canonical"`), and for a
//! page of the book, which mdBook gives the book's own description, a
//! description of its own and the card tags the landing page and the articles
//! already have. mdBook's pages that repeat the others are kept out of search.
//! The landing page also says what Ayu is in schema.org's terms (JSON-LD).

/// The page `page` (its path in the site), with its tags.
pub fn fill(html: &str, page: &str, indexed: bool) -> String {
    let mut tags = String::new();
    if !indexed {
        if !html.contains(r#"name="robots""#) {
            tags.push_str("<meta name=\"robots\" content=\"noindex\">\n");
        }
        return insert(html, &tags);
    }
    let address = crate::sitemap::address(page);
    if !html.contains(r#"rel="canonical""#) {
        tags.push_str(&format!(
            "<link rel=\"canonical\" href=\"{}\">\n",
            escape(&address)
        ));
    }
    let mut html = html.to_string();
    if !html.contains(r#"property="og:title""#) {
        html = retitle(&html);
        let title = unescape(
            between(&html, "<title>", "</title>")
                .unwrap_or("Ayu")
                .trim(),
        );
        let own = first_paragraph(&html)
            .or_else(|| first_comment(&html))
            .or_else(|| first_item(&html));
        if let Some(text) = &own {
            html = describe(&html, text);
        }
        let description = own.or_else(|| meta_description(&html)).unwrap_or_default();
        tags.push_str(&format!(
            "<meta property=\"og:type\" content=\"website\">\n\
             <meta property=\"og:site_name\" content=\"Ayu\">\n\
             <meta property=\"og:title\" content=\"{title}\">\n\
             <meta property=\"og:description\" content=\"{description}\">\n\
             <meta property=\"og:url\" content=\"{url}\">\n\
             <meta property=\"og:image\" content=\"{site}landing/card.png\">\n\
             <meta property=\"og:image:width\" content=\"1200\">\n\
             <meta property=\"og:image:height\" content=\"630\">\n\
             <meta name=\"twitter:card\" content=\"summary_large_image\">\n",
            title = escape(&title),
            description = escape(&description),
            url = escape(&address),
            site = crate::SITE,
        ));
    }
    if page == "index.html" && !html.contains("application/ld+json") {
        let description = meta_description(&html).unwrap_or_default();
        tags.push_str(&linked_data(&description));
    }
    insert(&html, &tags)
}

/// What the landing page describes, for a search engine: the language's source
/// code, where it is, and its licenses (Cargo.toml's `MIT OR Apache-2.0`).
fn linked_data(description: &str) -> String {
    let fields = [
        ("@context", "\"https://schema.org\"".to_string()),
        ("@type", "\"SoftwareSourceCode\"".to_string()),
        ("name", "\"Ayu\"".to_string()),
        ("alternateName", "\"Ayu lang\"".to_string()),
        ("description", json(description)),
        ("url", json(crate::SITE)),
        ("codeRepository", json(crate::REPO)),
        ("runtimePlatform", "\"WebAssembly\"".to_string()),
        (
            "license",
            "[\"https://opensource.org/licenses/MIT\", \"https://opensource.org/licenses/Apache-2.0\"]"
                .to_string(),
        ),
    ];
    let body: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("  \"{key}\": {value}"))
        .collect();
    format!(
        "<script type=\"application/ld+json\">\n{{\n{}\n}}\n</script>\n",
        body.join(",\n")
    )
}

/// A JSON string. `<` is written `\u003c`, so the text cannot close the script.
pub fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The page with mdBook's "<page> - Ayu" title as "<page> - Ayu lang": "Ayu"
/// alone also names a colour theme and another language, and "Ayu lang" is
/// what a search finds.
pub fn retitle(html: &str) -> String {
    let Some(title) = between(html, "<title>", "</title>") else {
        return html.to_string();
    };
    match title.trim().strip_suffix(" - Ayu") {
        Some(page) => html.replacen(
            &format!("<title>{title}</title>"),
            &format!("<title>{page} - Ayu lang</title>"),
            1,
        ),
        None => html.to_string(),
    }
}

/// The longest a description is: what a search result shows.
const LONGEST: usize = 160;

/// The text of the first paragraph of the page's `<main>` that says something
/// (an example's page starts with a link to its file), cut at a word.
fn first_paragraph(html: &str) -> Option<String> {
    first_of(html, "<p>", "</p>")
}

/// For a page that starts with a list: its first item.
fn first_item(html: &str) -> Option<String> {
    first_of(html, "<li>", "</li>")
}

fn first_of(html: &str, open: &str, close: &str) -> Option<String> {
    let main = &html[html.find("<main")?..];
    let mut rest = main;
    while let Some(start) = rest.find(open) {
        let after = &rest[start + open.len()..];
        let end = after.find(close)?;
        let text = plain(&after[..end]);
        if text.chars().count() >= 40 {
            return Some(cut(&text));
        }
        rest = &after[end..];
    }
    None
}

/// The leading `//` lines of the page's first Ayu program: what an example's page
/// says first, where its first paragraph is a link to its file.
fn first_comment(html: &str) -> Option<String> {
    let main = &html[html.find("<main")?..];
    let start = main.find(r#"<code class="language-ayu"#)?;
    let code = &main[start..];
    let code = &code[code.find('>')? + 1..];
    let lines: Vec<&str> = code
        .lines()
        .map_while(|l| l.trim().strip_prefix("//"))
        .map(str::trim)
        .take_while(|l| !l.is_empty() && !l.starts_with("cargo ") && !l.starts_with("ayu "))
        .collect();
    let text = plain(&lines.join(" "));
    (text.chars().count() >= 15).then(|| cut(&text))
}

/// HTML as plain text: tags dropped, entities read, spaces made one.
fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    unescape(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn cut(text: &str) -> String {
    if text.chars().count() <= LONGEST {
        return text.to_string();
    }
    let head: String = text.chars().take(LONGEST - 1).collect();
    let at = head.rfind(' ').unwrap_or(head.len());
    format!("{}…", head[..at].trim_end_matches([',', ';', ':', '.']))
}

/// The page with its `<meta name="description">` saying `text`.
fn describe(html: &str, text: &str) -> String {
    let tag = r#"<meta name="description" content=""#;
    let Some(start) = html.find(tag) else {
        return html.to_string();
    };
    let from = start + tag.len();
    let Some(len) = html[from..].find('"') else {
        return html.to_string();
    };
    format!("{}{}{}", &html[..from], escape(text), &html[from + len..])
}

fn meta_description(html: &str) -> Option<String> {
    between(html, r#"<meta name="description" content=""#, "\"").map(unescape)
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let from = text.find(open)? + open.len();
    let len = text[from..].find(close)?;
    Some(&text[from..from + len])
}

/// The tags, put just before `</head>`.
fn insert(html: &str, tags: &str) -> String {
    match html.find("</head>") {
        Some(at) if !tags.is_empty() => format!("{}{tags}{}", &html[..at], &html[at..]),
        _ => html.to_string(),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = r#"<html><head>
<title>9. Contracts - Ayu</title>
<meta name="description" content="Ayu: the book">
</head><body><main>
<p><a href="x.ayu">x.ayu</a></p>
<p><code>requires</code> says what a function needs from its caller, &amp; <code>ensures</code>
what it promises.</p>
</main></body></html>"#;

    #[test]
    fn a_book_page_gets_its_own_description_an_address_and_a_card() {
        let html = fill(BOOK, "tour/09-contracts.html", true);
        let says =
            "requires says what a function needs from its caller, &amp; ensures what it promises.";
        for tag in [
            format!(r#"<meta name="description" content="{says}">"#),
            r#"<link rel="canonical" href="https://ayu-lang.org/tour/09-contracts.html">"#.into(),
            r#"<meta property="og:title" content="9. Contracts - Ayu lang">"#.into(),
            "<title>9. Contracts - Ayu lang</title>".into(),
            format!(r#"<meta property="og:description" content="{says}">"#),
            r#"<meta property="og:image" content="https://ayu-lang.org/landing/card.png">"#.into(),
            r#"<meta name="twitter:card" content="summary_large_image">"#.into(),
        ] {
            assert!(html.contains(&tag), "{tag}\n{html}");
        }
        assert!(!html.contains("Ayu: the book"));
        assert_eq!(html.matches("</head>").count(), 1);
    }

    #[test]
    fn a_page_with_a_card_keeps_it_and_gets_an_address() {
        let page = r#"<head><meta property="og:title" content="A"><meta name="description" content="B"></head><main><p>Not this description, which is long enough to count.</p></main>"#;
        let html = fill(page, "blog/index.html", true);
        assert!(html.contains(r#"<link rel="canonical" href="https://ayu-lang.org/blog/">"#));
        assert!(html.contains(r#"content="B""#));
        assert_eq!(html.matches("og:title").count(), 1);
    }

    #[test]
    fn the_landing_page_says_what_ayu_is() {
        let page = r#"<head><meta property="og:title" content="A"><meta name="description" content="Proves &quot;x&quot; &lt;/script&gt;"></head>"#;
        let html = fill(page, "index.html", true);
        assert!(html.contains(r#"<script type="application/ld+json">"#));
        assert!(html.contains(r#""@type": "SoftwareSourceCode""#));
        assert!(html.contains(r#""codeRepository": "https://github.com/azihsoyn/ayu-lang""#));
        assert!(html.contains(r#""description": "Proves \"x\" \u003c/script>""#));
        assert_eq!(html.matches("</script>").count(), 1);
        assert!(!fill(page, "blog/index.html", true).contains("ld+json"));
        assert_eq!(
            fill(&html, "index.html", true).matches("ld+json").count(),
            1
        );
    }

    #[test]
    fn mdbook_s_repeating_pages_are_kept_out_of_search() {
        let html = fill(BOOK, "print.html", false);
        assert!(html.contains(r#"<meta name="robots" content="noindex">"#));
        assert!(!html.contains("canonical"));
    }

    #[test]
    fn an_example_s_page_is_described_by_its_program_s_first_comment() {
        let page = r#"<main><h1>json.ayu</h1>
<p><a href="x">examples/json.ayu</a></p>
<pre><code class="language-ayu run">// JSON with std/json: writing values, and reading text
// into typed values.
//   cargo run -- run examples/json.ayu

import "std/json"
</code></pre></main>"#;
        assert_eq!(
            first_paragraph(page)
                .or_else(|| first_comment(page))
                .unwrap(),
            "JSON with std/json: writing values, and reading text into typed values."
        );
    }

    #[test]
    fn a_long_paragraph_is_cut_at_a_word() {
        let long = format!("<main><p>{}</p></main>", "word ".repeat(60));
        let text = first_paragraph(&long).unwrap();
        assert!(text.chars().count() <= LONGEST);
        assert!(text.ends_with("word…"));
    }
}
