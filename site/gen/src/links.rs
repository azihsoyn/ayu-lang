//! Links between the site's pages, without `.html`: `tour/01-hello` in place of
//! `tour/01-hello.html`. GitHub Pages serves a page at both, so a link to the
//! old address goes on working. mdBook writes the files' names, and its own
//! server (`site/build.sh serve`) needs them, so this is done to the built site.

use std::collections::BTreeSet;

/// The address of the file `page` in the site: without `.html`, and a folder for
/// its `index.html`.
pub fn short(page: &str) -> &str {
    match page.strip_suffix("index.html") {
        Some(folder) if folder.is_empty() || folder.ends_with('/') => folder,
        _ => page.strip_suffix(".html").unwrap_or(page),
    }
}

/// `text`, with each `href="..."` that goes to one of `pages` shortened. `from` is
/// the page it is in, which its relative links start at.
pub fn shorten(text: &str, from: &str, pages: &BTreeSet<String>) -> String {
    const HREF: &str = "href=\"";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(HREF) {
        let (before, after) = rest.split_at(at + HREF.len());
        out.push_str(before);
        let end = after.find('"').unwrap_or(after.len());
        out.push_str(&link(&after[..end], from, pages));
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// The search index's `doc_urls`, shortened: JSON strings in a script, which
/// start at the site's root.
pub fn shorten_index(text: &str, pages: &BTreeSet<String>) -> String {
    const LIST: &str = "\"doc_urls\":[";
    let Some(start) = text.find(LIST).map(|i| i + LIST.len()) else {
        return text.to_string();
    };
    let Some(end) = text[start..].find(']').map(|i| start + i) else {
        return text.to_string();
    };
    let urls: Vec<String> = text[start..end]
        .split('"')
        .map(|url| link(url, "", pages))
        .collect();
    format!("{}{}{}", &text[..start], urls.join("\""), &text[end..])
}

/// One link, shortened if it goes to one of `pages`.
fn link(url: &str, from: &str, pages: &BTreeSet<String>) -> String {
    let cut = url.find(['#', '?']).unwrap_or(url.len());
    let (path, place) = url.split_at(cut);
    let target = match path.strip_prefix(crate::SITE) {
        Some(path) => resolve("", path),
        None if path.contains(':') || path.starts_with('/') => None,
        None => resolve(from, path),
    };
    if !target.is_some_and(|t| pages.contains(&t)) {
        return url.to_string();
    }
    // The folder a page is in is `./` from that page: an empty link would be
    // the page itself.
    match short(path) {
        "" => format!("./{place}"),
        path => format!("{path}{place}"),
    }
}

/// The file `path` names from the page `from`, or `None` above the site's root.
fn resolve(from: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in path.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> BTreeSet<String> {
        [
            "index.html",
            "playground.html",
            "tour/01-hello.html",
            "tour/02-values.html",
            "blog/index.html",
        ]
        .map(String::from)
        .into()
    }

    fn from(page: &str, url: &str) -> String {
        link(url, page, &pages())
    }

    #[test]
    fn a_page_s_address_has_no_html() {
        assert_eq!(short("tour/01-hello.html"), "tour/01-hello");
        assert_eq!(short("index.html"), "");
        assert_eq!(short("blog/index.html"), "blog/");
        assert_eq!(short("the-index.html"), "the-index");
    }

    #[test]
    fn links_between_pages_are_shortened() {
        let lesson = "tour/01-hello.html";
        assert_eq!(from(lesson, "02-values.html"), "02-values");
        assert_eq!(
            from(lesson, "../tour/02-values.html#a"),
            "../tour/02-values#a"
        );
        assert_eq!(from(lesson, "../playground.html?x=1"), "../playground?x=1");
        assert_eq!(from(lesson, "../index.html"), "../");
        assert_eq!(from("playground.html", "index.html"), "./");
        assert_eq!(from("index.html", "blog/index.html"), "blog/");
        assert_eq!(
            from("index.html", "https://ayu-lang.org/tour/01-hello.html"),
            "https://ayu-lang.org/tour/01-hello"
        );
    }

    #[test]
    fn other_links_stay() {
        for url in [
            "https://example.com/playground.html",
            "gone.html",
            "#playground.html",
            "/playground.html",
            "../../playground.html",
            "style.css",
            "",
        ] {
            assert_eq!(from("index.html", url), url);
        }
    }

    #[test]
    fn only_links_change_in_a_page() {
        let page = r#"<p>playground.html</p><a class="x" href="playground.html">a</a><img src="playground.html"><a href="b.html">b</a>"#;
        assert_eq!(
            shorten(page, "index.html", &pages()),
            r#"<p>playground.html</p><a class="x" href="playground">a</a><img src="playground.html"><a href="b.html">b</a>"#
        );
    }

    #[test]
    fn the_search_index_s_addresses_change_and_its_text_does_not() {
        let index = r#"JSON.parse('{"doc_urls":["playground.html#a","tour/01-hello.html"],"body":"playground.html"}')"#;
        assert_eq!(
            shorten_index(index, &pages()),
            r#"JSON.parse('{"doc_urls":["playground#a","tour/01-hello"],"body":"playground.html"}')"#
        );
        assert_eq!(shorten_index("no list", &pages()), "no list");
    }
}
