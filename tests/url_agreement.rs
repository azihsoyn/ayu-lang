//! The two readers of a URL agree (SPEC §13.6): `std/url`'s `url.parse`,
//! written in Ayu, and the HTTP client's, in the host. A program that checks
//! a URL with one (its host is allowed, its address is public) and calls
//! with the other must reach what it checked, so over the corpus in
//! `tests/data/urls.txt` both refuse a URL, or both read it into the same
//! scheme, host, port, path, query and fragment; a line marked `!` both
//! refuse, and one marked `+` both read. The client then calls only
//! `http` and `https` URLs without a fragment: its own rules, after the
//! reading.

use ayu::runtime::{RunOptions, Value, read_url, run_with};

/// What a line of the corpus says both readers must make of its URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// `!`: both refuse it.
    Refused,
    /// `+`: both read it.
    Read,
    /// No mark: they agree, whatever they make of it.
    Agree,
}

/// The corpus: each URL, with the line it is on and what is expected of it.
fn corpus() -> Vec<(usize, String, Expect)> {
    let text = include_str!("data/urls.txt");
    let mut urls = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        assert!(
            !line.contains([' ', '\t']),
            "urls.txt:{}: write a space or a tab as \\s or \\t",
            i + 1
        );
        let (expect, url) = if let Some(url) = line.strip_prefix('!') {
            (Expect::Refused, url)
        } else if let Some(url) = line.strip_prefix('+') {
            (Expect::Read, url)
        } else {
            (Expect::Agree, line)
        };
        urls.push((i + 1, unescape(url, i + 1), expect));
    }
    urls
}

/// A line of the corpus as the URL it stands for: `\\`, `\s`, `\t`, `\n`,
/// `\r`, `\0` and `\u{XXXX}`.
fn unescape(line: &str, at: usize) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('s') => out.push(' '),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('0') => out.push('\0'),
            Some('u') => {
                let rest: String = chars.by_ref().take_while(|&c| c != '}').collect();
                let hex = rest
                    .strip_prefix('{')
                    .unwrap_or_else(|| panic!("urls.txt:{at}: write \\u{{XXXX}}"));
                let code = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
                out.push(code.unwrap_or_else(|| panic!("urls.txt:{at}: no character {hex}")));
            }
            other => panic!("urls.txt:{at}: no escape \\{}", other.unwrap_or(' ')),
        }
    }
    out
}

/// A URL as the corpus writes it, for a table.
fn escaped(url: &str) -> String {
    let mut out = String::new();
    for c in url.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ' ' => out.push_str("\\s"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            c if c.is_control()
                || c.is_whitespace()
                || matches!(c, '\u{ad}' | '\u{200b}' | '\u{feff}') =>
            {
                out.push_str(&format!("\\u{{{:X}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

/// What a reader made of a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Reading {
    Refused(String),
    Read(Parts),
}

/// What the two readers are held to agree on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Parts {
    /// In lower case.
    scheme: String,
    /// In lower case; an IPv6 address in its brackets.
    host: String,
    /// The port a connection goes to: the URL's, or its scheme's (`None` for
    /// a scheme other than `http` and `https` that writes none).
    port: Option<u16>,
    /// The path (`/` if it is empty) and the query, as written; a `?` with
    /// nothing after it is no query, as `std/url` gives it.
    target: String,
    /// Without its `#`; an empty one is none, as `std/url` gives it.
    fragment: Option<String>,
}

impl Parts {
    fn new(
        scheme: &str,
        host: &str,
        port: Option<u16>,
        path: &str,
        query: &str,
        fragment: Option<&str>,
    ) -> Parts {
        let path = if path.is_empty() { "/" } else { path };
        Parts {
            scheme: scheme.to_string(),
            host: host.to_string(),
            port: port.or(match scheme {
                "http" => Some(80),
                "https" => Some(443),
                _ => None,
            }),
            target: if query.is_empty() {
                path.to_string()
            } else {
                format!("{path}?{query}")
            },
            fragment: fragment.filter(|f| !f.is_empty()).map(str::to_string),
        }
    }
}

impl std::fmt::Display for Reading {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Reading::Refused(why) => write!(f, "refused: {why}"),
            Reading::Read(p) => {
                let port = p.port.map_or("-".to_string(), |p| p.to_string());
                write!(f, "{} {} {} {}", p.scheme, p.host, port, p.target)?;
                match &p.fragment {
                    Some(fragment) => write!(f, " #{fragment}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// A string as an Ayu string literal: all but letters and digits as
/// `\u{...}`.
fn ayu_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        }
    }
    out.push('"');
    out
}

/// What `url.parse` makes of each of `urls`, from one program, compiled once
/// and run once: a line each, its parts between tabs (a URL it reads has
/// neither a tab nor a line end).
fn std_readings(urls: &[String]) -> Vec<Reading> {
    let list: Vec<String> = urls.iter().map(|u| ayu_literal(u)).collect();
    let src = format!(
        "import \"std/url\"\n\
         \n\
         fn shown(text: String) -> String = match url.parse(text) {{\n  \
           Ok(u) => {{\n    \
             let port = match u.port() {{\n      \
               Some(p) => \"${{p}}\"\n      \
               None => \"\"\n    \
             }}\n    \
             let whole = u.text()\n    \
             let fragment = match whole.find(\"#\") {{\n      \
               Some(i) => \"#\" + whole.substring(i + 1, whole.len())\n      \
               None => \"\"\n    \
             }}\n    \
             \"ok\\t\" + u.scheme() + \"\\t\" + u.host() + \"\\t\" + port + \"\\t\" + u.path() + \"\\t\" + u.query() + \"\\t\" + fragment\n  \
           }}\n  \
           Err(e) => \"err\\t${{e}}\"\n\
         }}\n\
         \n\
         pub fn main() with Stdio {{\n  \
           for text in [{}] {{\n    \
             print(shown(text))\n  \
           }}\n\
         }}\n",
        list.join(", ")
    );
    let wasm = ayu::compile(&src).unwrap_or_else(|e| panic!("compile error: {e}"));
    let (_, host) = run_with(&wasm, "main", &[], RunOptions::default()).unwrap();
    let lines: Vec<String> = host
        .output
        .iter()
        .map(|v| match v {
            Value::Str(s) | Value::Stderr(s) => s.clone(),
            Value::Int(n) => n.to_string(),
        })
        .collect();
    assert_eq!(lines.len(), urls.len(), "a line for each URL");
    lines
        .iter()
        .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            ["err", why] => Reading::Refused(why.to_string()),
            ["ok", scheme, host, port, path, query, fragment] => Reading::Read(Parts::new(
                scheme,
                host,
                (!port.is_empty()).then(|| port.parse().unwrap()),
                path,
                query,
                fragment.strip_prefix('#'),
            )),
            _ => panic!("the program printed {line:?}"),
        })
        .collect()
}

/// What the client's reader makes of `url`, and whether the client calls it.
fn client_reading(url: &str) -> (Reading, Result<(), String>) {
    match read_url(url) {
        Err(why) => (Reading::Refused(why.clone()), Err(why)),
        Ok(p) => {
            let (path, query) = p.target.split_once('?').unwrap_or((&p.target, ""));
            let parts = Parts::new(
                &p.scheme,
                &p.host,
                p.port,
                path,
                query,
                p.fragment.as_deref(),
            );
            (Reading::Read(parts), p.called)
        }
    }
}

#[test]
fn std_url_and_the_client_read_urls_the_same_way() {
    let corpus = corpus();
    assert!(corpus.len() >= 300, "the corpus has {} URLs", corpus.len());
    let mut seen = std::collections::HashMap::new();
    for (line, url, _) in &corpus {
        if let Some(first) = seen.insert(url, line) {
            panic!("urls.txt:{line}: the URL of line {first} again");
        }
    }
    let urls: Vec<String> = corpus.iter().map(|(_, u, _)| u.clone()).collect();
    let std = std_readings(&urls);
    let mut differ = Vec::new();
    let mut unexpected = Vec::new();
    let mut calls = Vec::new();
    for ((line, url, expect), s) in corpus.iter().zip(&std) {
        let (c, called) = client_reading(url);
        let same = match (s, &c) {
            (Reading::Refused(_), Reading::Refused(_)) => true,
            (Reading::Read(a), Reading::Read(b)) => a == b,
            _ => false,
        };
        if !same {
            differ.push(format!(
                "urls.txt:{line}  {}\n    std/url: {s}\n    client:  {c}",
                escaped(url)
            ));
        }
        // A marked line holds each reader to its answer, not only to the
        // other's.
        for (who, r) in [("std/url", s), ("client", &c)] {
            let wrong = match (expect, r) {
                (Expect::Refused, Reading::Read(_)) => "refuse",
                (Expect::Read, Reading::Refused(_)) => "read",
                _ => continue,
            };
            unexpected.push(format!(
                "urls.txt:{line}  {}\n    {who} should {wrong} it: {r}",
                escaped(url)
            ));
        }
        // What the client calls, of what it reads: `http` and `https`, without
        // a fragment (even an empty one).
        if let Ok(p) = read_url(url) {
            let callable = matches!(p.scheme.as_str(), "http" | "https") && p.fragment.is_none();
            if callable != called.is_ok() {
                calls.push(format!("urls.txt:{line}  {}: {called:?}", escaped(url)));
            }
        }
    }
    assert!(
        differ.is_empty(),
        "{} of the {} URLs are read differently:\n{}",
        differ.len(),
        corpus.len(),
        differ.join("\n")
    );
    assert!(
        unexpected.is_empty(),
        "{} answers are not what urls.txt marks (`!` refused, `+` read):\n{}",
        unexpected.len(),
        unexpected.join("\n")
    );
    assert!(
        calls.is_empty(),
        "the client calls a URL it should not, or does not call one it should:\n{}",
        calls.join("\n")
    );
    // The corpus tries both answers, many times each.
    let read = std.iter().filter(|r| matches!(r, Reading::Read(_))).count();
    assert!(
        read >= 50 && corpus.len() - read >= 50,
        "the corpus has {read} URLs that are read and {} that are refused",
        corpus.len() - read
    );
}
