//! The last step of a build, once everything is written (the book, the landing
//! page and the articles): each page's head tags (`head.rs`), its links without
//! `.html` (`links.rs`), and
//! `sitemap.xml` and `robots.txt`, every page a search engine should find.

use crate::links;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

/// mdBook's pages that repeat or frame the others: the whole book on one page,
/// its table of contents and the page for a missing address.
const LEFT_OUT: [&str; 3] = ["print.html", "toc.html", "404.html"];

/// Fills each page's head in `site`, the built site, and writes `sitemap.xml` and
/// `robots.txt` into it.
pub fn build(site: &Path) -> io::Result<()> {
    let mut pages = Vec::new();
    collect(site, site, &mut pages)?;
    let known: BTreeSet<String> = pages.iter().cloned().collect();
    for page in &pages {
        let path = site.join(page);
        let html = fs::read_to_string(&path)?;
        let html = if page == "404.html" {
            crate::head::retitle(&html)
        } else {
            crate::head::fill(&html, page, !LEFT_OUT.contains(&page.as_str()))
        };
        fs::write(&path, links::shorten(&html, page, &known))?;
    }
    // mdBook's sidebar and search are scripts that hold the pages' addresses.
    for entry in fs::read_dir(site)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let shorten = match name.ends_with(".js") {
            true if name.starts_with("toc") => {
                |text: &str, known: &_| links::shorten(text, "", known)
            }
            true if name.starts_with("searchindex") => links::shorten_index,
            _ => continue,
        };
        fs::write(&path, shorten(&fs::read_to_string(&path)?, &known))?;
    }
    pages.retain(|p| !LEFT_OUT.contains(&p.as_str()));
    pages.sort();
    fs::write(site.join("sitemap.xml"), sitemap(&pages))?;
    fs::write(site.join("robots.txt"), robots())?;
    println!("sitemap: {} page(s)", pages.len());
    Ok(())
}

/// The paths of the HTML pages under `dir`, relative to `site`, with `/` between
/// folders.
fn collect(site: &Path, dir: &Path, pages: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(site, &path, pages)?;
        } else if path.extension().is_some_and(|e| e == "html") {
            let relative = path.strip_prefix(site).expect("under the site");
            let parts: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            pages.push(parts.join("/"));
        }
    }
    Ok(())
}

/// Where a page is served: without `.html`, and a folder's `index.html` is the
/// folder.
pub fn address(page: &str) -> String {
    format!("{}{}", crate::SITE, links::short(page))
}

fn sitemap(pages: &[String]) -> String {
    let urls: String = pages
        .iter()
        .filter(|p| !LEFT_OUT.contains(&p.as_str()))
        .map(|p| format!("  <url><loc>{}</loc></url>\n", escape(&address(p))))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n{urls}</urlset>\n"
    )
}

fn robots() -> String {
    format!(
        "User-agent: *\nAllow: /\n\nSitemap: {}sitemap.xml\n",
        crate::SITE
    )
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_but_mdbook_s_own_is_listed() {
        let pages = [
            "404.html",
            "blog/index.html",
            "blog/introducing-ayu.html",
            "index.html",
            "print.html",
            "toc.html",
            "tour/01-hello.html",
        ]
        .map(String::from);
        let xml = sitemap(&pages);
        let locs: Vec<&str> = xml
            .lines()
            .filter_map(|l| l.trim().strip_prefix("<url><loc>"))
            .filter_map(|l| l.strip_suffix("</loc></url>"))
            .collect();
        assert_eq!(
            locs,
            [
                "https://ayu-lang.org/blog/",
                "https://ayu-lang.org/blog/introducing-ayu",
                "https://ayu-lang.org/",
                "https://ayu-lang.org/tour/01-hello",
            ]
        );
        assert!(robots().contains("Sitemap: https://ayu-lang.org/sitemap.xml"));
        assert!(sitemap(&["a&b'c\".html".to_string()]).contains("a&amp;b&apos;c&quot;<"));
    }

    #[test]
    fn pages_are_found_in_folders() {
        let dir = std::env::temp_dir().join(format!("ayu-sitemap-{}", std::process::id()));
        fs::create_dir_all(dir.join("blog")).unwrap();
        fs::write(dir.join("index.html"), "").unwrap();
        fs::write(dir.join("a.html"), r#"<a href="blog/index.html">"#).unwrap();
        fs::write(dir.join("toc-1.js"), r#"'<a href="a.html">'"#).unwrap();
        fs::write(dir.join("blog/index.html"), "").unwrap();
        fs::write(dir.join("style.css"), "").unwrap();
        build(&dir).unwrap();
        let xml = fs::read_to_string(dir.join("sitemap.xml")).unwrap();
        let page = fs::read_to_string(dir.join("a.html")).unwrap();
        let sidebar = fs::read_to_string(dir.join("toc-1.js")).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(xml.contains("<loc>https://ayu-lang.org/</loc>"));
        assert!(xml.contains("<loc>https://ayu-lang.org/blog/</loc>"));
        assert!(!xml.contains("style.css"));
        assert!(page.contains(r#"<a href="blog/">"#));
        assert_eq!(sidebar, r#"'<a href="a">'"#);
    }
}
