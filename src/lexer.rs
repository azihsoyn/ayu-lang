//! Lexer with Go-style automatic statement termination.
//!
//! A newline ends a statement when the last token on the line could end an
//! expression (an identifier, a literal, `)`, `]`, `}`, `return`, ...).
//! Newlines inside `(...)` and `[...]` are ignored.

use crate::error::{CompileError, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(i64),
    /// `1.5`, `2.0`, `6.02e23`, `1e9`: digits on both sides of a point, or an exponent.
    Float(f64),
    /// `'a'`, `'\n'`, `'\u{1F41F}'`: one Unicode scalar value.
    Char(u32),
    /// `snake_case` name: values, functions, fields.
    Lower(String),
    /// `UpperCamel` name: types and constructors.
    Upper(String),
    // keywords
    Fn,
    Pub,
    Let,
    Var,
    If,
    Else,
    Match,
    While,
    Return,
    With,
    Requires,
    Ensures,
    Invariant,
    Decreases,
    Where,
    Spawn,
    School,
    Select,
    For,
    Break,
    Continue,
    In,
    /// `?name`: a typed hole.
    Hole(String),
    /// `"..."` without interpolation.
    Str(String),
    /// An interpolated string is split at each `${ ... }`: `"text${` starts it,
    /// `}text${` continues it and `}text"` ends it. The tokens of each
    /// interpolated expression come in between.
    StrStart(String),
    StrMid(String),
    StrEnd(String),
    /// `t` right before `"`: the string that follows is a template literal,
    /// `t"select ${x}"` (SPEC §5). Elsewhere `t` is a name.
    TemplateMark,
    True,
    False,
    Struct,
    Enum,
    Underscore,
    // punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    /// An explicit `;` or an automatically inserted statement terminator.
    Semi,
    Dot,
    /// `..`, between the ends of a range.
    DotDot,
    /// `..=`, before the last element of a range.
    DotDotEq,
    /// Postfix `?`: return early with an `Err` or `None`.
    Question,
    /// `@`, before an attribute: `@allow(unused_variable)`.
    At,
    Arrow,
    FatArrow,
    // operators
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    Assign,
    /// `+=`, `-=`, `*=`, `/=` or `%=`: `x += v` is `x = x + v`.
    AssignOp(crate::ast::BinOp),
    EqEq,
    NotEq,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    /// `|` between the alternatives of a pattern: `"a" | "b" => ...`.
    Bar,
    /// `|>`: `x |> f(a)` is `f(x, a)`.
    Pipe,
    // Markup (SPEC §10.4, a prototype): `<p class="x">${v}</p>`.
    /// `<name`: an element starts.
    MarkupOpen(String),
    /// An attribute's name inside an opening tag.
    AttrName(String),
    /// The `>` that ends an opening tag; the element's content follows.
    TagEnd,
    /// `/>`: an element without content.
    SelfClose,
    /// `</name>`.
    MarkupClose(String),
    /// Text in an element or a body, with its character references decoded.
    Text(String),
    /// `${` in markup: a value, up to the matching [`Tok::HoleClose`].
    HoleOpen,
    HoleClose,
    /// `$if`, `$for` and `$match` in markup.
    MarkupIf,
    MarkupFor,
    MarkupMatch,
    /// The braces around a control's body, which holds markup.
    BodyOpen,
    BodyClose,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// Byte range in the source.
    pub start: usize,
    pub end: usize,
}

pub(crate) fn ends_statement(tok: &Tok) -> bool {
    matches!(
        tok,
        Tok::Int(_)
            | Tok::Float(_)
            | Tok::Char(_)
            | Tok::Lower(_)
            | Tok::Upper(_)
            | Tok::True
            | Tok::False
            | Tok::Underscore
            | Tok::Return
            | Tok::Break
            | Tok::Continue
            | Tok::Hole(_)
            | Tok::Question
            | Tok::Str(_)
            | Tok::StrEnd(_)
            | Tok::RParen
            | Tok::RBracket
            | Tok::RBrace
            | Tok::MarkupClose(_)
            | Tok::SelfClose
            | Tok::BodyClose
    )
}

/// Elements that have no content and no closing tag.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// The elements of SVG whose names have capitals. (The HTML Standard's tables, "any other
/// start tag" in foreign content and "adjust SVG attributes", §13.2.6.)
const SVG_TAGS: &[&str] = &[
    "altGlyph",
    "altGlyphDef",
    "altGlyphItem",
    "animateColor",
    "animateMotion",
    "animateTransform",
    "clipPath",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "foreignObject",
    "glyphRef",
    "linearGradient",
    "radialGradient",
    "textPath",
];

/// The attributes of SVG whose names have capitals, from the same place.
const SVG_ATTRS: &[&str] = &[
    "attributeName",
    "attributeType",
    "baseFrequency",
    "baseProfile",
    "calcMode",
    "clipPathUnits",
    "diffuseConstant",
    "edgeMode",
    "filterUnits",
    "glyphRef",
    "gradientTransform",
    "gradientUnits",
    "kernelMatrix",
    "kernelUnitLength",
    "keyPoints",
    "keySplines",
    "keyTimes",
    "lengthAdjust",
    "limitingConeAngle",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "numOctaves",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "preserveAlpha",
    "preserveAspectRatio",
    "primitiveUnits",
    "refX",
    "refY",
    "repeatCount",
    "repeatDur",
    "requiredExtensions",
    "requiredFeatures",
    "specularConstant",
    "specularExponent",
    "spreadMethod",
    "startOffset",
    "stdDeviation",
    "stitchTiles",
    "surfaceScale",
    "systemLanguage",
    "tableValues",
    "targetX",
    "targetY",
    "textLength",
    "viewBox",
    "viewTarget",
    "xChannelSelector",
    "yChannelSelector",
    "zoomAndPan",
];

/// `name` as SVG writes it, when it is in `names` but for its capitals.
fn svg_name(names: &[&'static str], name: &str) -> Option<&'static str> {
    names.iter().find(|n| n.eq_ignore_ascii_case(name)).copied()
}

/// The markers of `lex_file`'s stack of open brackets for markup. Inside a
/// tag or content the lexer reads markup; in the others, Ayu code.
mod mark {
    /// In an opening tag, among its attributes.
    pub const TAG: u8 = b'<';
    /// In an element's content.
    pub const CONTENT: u8 = b'c';
    /// In a `${ ... }` of markup.
    pub const HOLE: u8 = b'h';
    /// In the head of `$if` or `else if`, up to its body's `{`.
    pub const IF_HEAD: u8 = b'i';
    /// In the head of `$for`.
    pub const FOR_HEAD: u8 = b'f';
    /// In the head of `$match`, up to the `{` of its arms.
    pub const MATCH_HEAD: u8 = b'm';
    /// Among the arms of a `$match`.
    pub const ARMS: u8 = b'a';
    /// In the body of an `$if` or an `else`, which an `else` may follow.
    pub const IF_BODY: u8 = b'b';
    /// In the body of a `$for` or of a `$match` arm.
    pub const BODY: u8 = b'B';
}

/// Where the lexer is, for the markup functions below.
struct At<'a> {
    src: &'a str,
    i: usize,
    line: usize,
    col: usize,
    file: u32,
}

impl At<'_> {
    fn span(&self) -> Span {
        Span {
            line: self.line,
            col: self.col,
            file: self.file,
        }
    }

    fn rest(&self) -> &[u8] {
        &self.src.as_bytes()[self.i..]
    }

    /// Moves `n` bytes on, counting lines and columns.
    fn advance(&mut self, n: usize) {
        for ch in self.src[self.i..self.i + n].chars() {
            if ch == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        self.i += n;
    }

    fn push(&self, out: &mut Vec<Token>, tok: Tok, span: Span, start: usize) {
        out.push(Token {
            tok,
            span,
            start,
            end: self.i,
        });
    }

    fn error(&self, msg: impl Into<String>) -> CompileError {
        CompileError::new(self.span(), msg.into())
    }

    /// A markup name (a tag or an attribute) here, if one starts here.
    fn name(&self) -> Option<&str> {
        let rest = self.rest();
        if !rest.first().is_some_and(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        let n = rest
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b'-'))
            .unwrap_or(rest.len());
        Some(&self.src[self.i..self.i + n])
    }

    /// A tag's name here: a markup name, or a part's type (`Counter`), which
    /// may be a package's (`ui.Counter`).
    fn tag_name(&self) -> Option<&str> {
        let name = self.name()?;
        let part = |from: usize| {
            let rest = &self.src[from..];
            let n = rest
                .bytes()
                .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
                .unwrap_or(rest.len());
            rest.starts_with(|c: char| c.is_ascii_uppercase())
                .then_some(from + n)
        };
        let after = self.i + name.len();
        let end = part(self.i).or_else(|| {
            // (A package's name may have a `_`, which a markup name has not.)
            let rest = &self.src[self.i..];
            let n = rest
                .bytes()
                .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))?;
            rest[n..].starts_with('.').then(|| part(self.i + n + 1))?
        });
        Some(&self.src[self.i..end.unwrap_or(after)])
    }

    /// A name of a part's `view`'s parameter here, which an attribute of its
    /// tag gives.
    fn param_name(&self) -> Option<&str> {
        let rest = &self.src[self.i..];
        let n = rest
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
            .unwrap_or(rest.len());
        rest.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            .then_some(&rest[..n])
    }

    /// An attribute's name here: a markup name, after `ayu:` when it is a word
    /// of Ayu's own (`ayu:onform`).
    fn attr_name(&self) -> Option<&str> {
        let own = "ayu:";
        if !self.rest().starts_with(own.as_bytes()) {
            return self.name();
        }
        let from = self.i + own.len();
        let n = self.src.as_bytes()[from..]
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b'-'))
            .unwrap_or(self.src.len() - from);
        Some(&self.src[self.i..from + n])
    }

    /// Whether the keyword `word` is here, not followed by a name's character.
    fn keyword(&self, word: &str) -> bool {
        let rest = self.rest();
        rest.starts_with(word.as_bytes())
            && !rest
                .get(word.len())
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    }

    fn skip_space(&mut self) {
        let n = self
            .rest()
            .iter()
            .position(|b| !b.is_ascii_whitespace())
            .unwrap_or(self.rest().len());
        self.advance(n);
    }
}

/// Whether a tag names a part's type (`<Counter />`, `<ui.Counter />`), or
/// gives to those inside it (`<ayu:give>`): its attributes are Ayu's names.
pub fn is_component(tag: &str) -> bool {
    let named = tag
        .rsplit('.')
        .next()
        .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_uppercase()));
    named || tag == crate::given::TAG
}

/// `<name` at `at`: pushes the element's start and enters its tag.
fn open_element(
    at: &mut At,
    out: &mut Vec<Token>,
    brackets: &mut Vec<u8>,
    tags: &mut Vec<String>,
) -> Result<(), CompileError> {
    let (span, start) = (at.span(), at.i);
    at.advance(1);
    let name = at.tag_name().unwrap_or_default().to_string();
    let own = at.rest().starts_with(b"ayu:").then(|| {
        let rest = &at.src[at.i..];
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '-'));
        rest[..end.unwrap_or(rest.len())].to_string()
    });
    let name = own.unwrap_or(name);
    if name.starts_with("ayu:") && name != crate::given::TAG {
        return Err(at.error(format!(
            "<{name}>: Ayu has no tag of this name; its own is <{}>",
            crate::given::TAG
        )));
    }
    if let Some(svg) = svg_name(SVG_TAGS, &name) {
        if svg != name {
            return Err(at.error(format!("<{name}>: SVG writes it <{svg}>")));
        }
    } else if !is_component(&name) && name.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(at.error(format!(
            "<{name}>: a tag is an HTML element's name, in lowercase, or a part's type, as in <Counter />"
        )));
    }
    at.advance(name.len());
    at.push(out, Tok::MarkupOpen(name.clone()), span, start);
    brackets.push(mark::TAG);
    tags.push(name);
    Ok(())
}

/// One step inside an opening tag: an attribute, its `=` and its value's
/// start, or the tag's end.
fn markup_tag(
    at: &mut At,
    out: &mut Vec<Token>,
    brackets: &mut Vec<u8>,
    tags: &mut Vec<String>,
) -> Result<(), CompileError> {
    at.skip_space();
    let (span, start) = (at.span(), at.i);
    let tag = tags.last().cloned().unwrap_or_default();
    let rest = at.rest();
    if rest.starts_with(b"/>") {
        at.advance(2);
        at.push(out, Tok::SelfClose, span, start);
        brackets.pop();
        tags.pop();
        return Ok(());
    }
    let component = is_component(&tag);
    if rest.first() == Some(&b'>') {
        if VOID_ELEMENTS.contains(&tag.as_str()) {
            return Err(at.error(format!("<{tag}> has no content: write it <{tag} ... />")));
        }
        at.advance(1);
        at.push(out, Tok::TagEnd, span, start);
        *brackets.last_mut().unwrap() = mark::CONTENT;
        if tag == "script" || tag == "style" {
            raw_text(at, out, &tag)?;
        }
        return Ok(());
    }
    // `<Row ${r} />`: which one it shows.
    if component && rest.starts_with(b"${") {
        at.advance(2);
        at.push(out, Tok::HoleOpen, span, start);
        brackets.push(mark::HOLE);
        return Ok(());
    }
    let name = if component {
        at.param_name()
    } else {
        at.attr_name()
    };
    let Some(name) = name.map(str::to_string) else {
        return Err(match rest.first() {
            None => at.error(format!("<{tag}> is not closed")),
            Some(_) => at.error(format!("expected an attribute, '>' or '/>' in <{tag}>")),
        });
    };
    if component {
        // (A parameter's name, which is Ayu's.)
    } else if let Some(svg) = svg_name(SVG_ATTRS, &name) {
        if svg != name {
            return Err(at.error(format!("{name}: SVG writes it {svg}")));
        }
    } else if name.bytes().any(|b| b.is_ascii_uppercase()) {
        let fix = match name.as_str() {
            "className" => "class".to_string(),
            "htmlFor" => "for".to_string(),
            other => other.to_lowercase(),
        };
        return Err(at.error(format!(
            "{name}: an attribute's name is HTML's, in lowercase: {fix}"
        )));
    }
    at.advance(name.len());
    at.push(out, Tok::AttrName(name.clone()), span, start);
    let save = (at.i, at.line, at.col);
    at.skip_space();
    if at.rest().first() != Some(&b'=') {
        (at.i, at.line, at.col) = save;
        return Ok(());
    }
    let (span, start) = (at.span(), at.i);
    at.advance(1);
    at.push(out, Tok::Assign, span, start);
    at.skip_space();
    let (span, start) = (at.span(), at.i);
    let rest = at.rest();
    if rest.first() == Some(&b'"') {
        let (text, next, interp) = scan_string(at.src, at.i + 1, span)?;
        let n = next - at.i;
        at.advance(n);
        let tok = if interp {
            brackets.push(b'$');
            Tok::StrStart(text)
        } else {
            Tok::Str(text)
        };
        at.push(out, tok, span, start);
        return Ok(());
    }
    if rest.starts_with(b"${") {
        at.advance(2);
        at.push(out, Tok::HoleOpen, span, start);
        brackets.push(mark::HOLE);
        return Ok(());
    }
    Err(at.error(format!("{name}= takes \"text\" or ${{expression}}")))
}

/// The text of a `<script>` or `<style>`, up to its closing tag, as it is.
fn raw_text(at: &mut At, out: &mut Vec<Token>, tag: &str) -> Result<(), CompileError> {
    let close = format!("</{tag}>");
    let Some(n) = at.src[at.i..].find(&close) else {
        return Err(at.error(format!("<{tag}> is not closed")));
    };
    if n > 0 {
        let (span, start) = (at.span(), at.i);
        let text = at.src[at.i..at.i + n].to_string();
        at.advance(n);
        at.push(out, Tok::Text(text), span, start);
    }
    Ok(())
}

/// `&name;` or `&#digits;` at `at`: the character it stands for.
fn reference(at: &mut At) -> Result<char, CompileError> {
    let rest = &at.src[at.i..];
    let Some(end) = rest.find(';').filter(|&n| n <= 10) else {
        return Err(at.error("'&' in text: write &amp;"));
    };
    let name = &rest[1..end];
    let ch = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "nbsp" => Some('\u{a0}'),
        _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    };
    let Some(ch) = ch else {
        return Err(at.error(format!(
            "&{name}; is not a reference markup knows: use &amp; &lt; &gt; &quot; &nbsp; or &#digits;"
        )));
    };
    at.advance(end + 1);
    Ok(ch)
}

/// Whether text is kept exactly as written here: inside `<pre>` or `<textarea>`.
fn preformatted(tags: &[String]) -> bool {
    tags.iter().any(|t| t == "pre" || t == "textarea")
}

/// Text as markup shows it: whitespace that holds a line break at either
/// end is dropped, so indenting markup changes nothing, and so is any right
/// inside the braces of a body (`first` after its `{`, `last` before its
/// `}`), so writing a body on one line changes nothing either.
fn trim_text(text: &str, exact: bool, first: bool, last: bool) -> &str {
    if exact {
        return text;
    }
    // ASCII whitespace only: `&nbsp;` is content.
    let space = |c: char| c.is_ascii_whitespace();
    let mut t = text;
    let lead = t.len() - t.trim_start_matches(space).len();
    if first || t[..lead].contains('\n') {
        t = &t[lead..];
    }
    let trail = t.len() - t.trim_end_matches(space).len();
    if last || t[t.len() - trail..].contains('\n') {
        t = &t[..t.len() - trail];
    }
    t
}

/// One step in content: a run of text, a tag, a hole, a control, or the
/// end of the element or body.
fn markup_content(
    at: &mut At,
    out: &mut Vec<Token>,
    brackets: &mut Vec<u8>,
    tags: &mut Vec<String>,
) -> Result<(), CompileError> {
    let here = *brackets.last().unwrap();
    let (span, start) = (at.span(), at.i);
    let mut text = String::new();
    loop {
        let rest = at.rest();
        let stop = match rest.first() {
            None => true,
            Some(b'<') => true,
            Some(b'$') => {
                rest.get(1) == Some(&b'{')
                    || ["if", "for", "match"].iter().any(|w| {
                        rest[1..].starts_with(w.as_bytes())
                            && !rest
                                .get(1 + w.len())
                                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    })
            }
            Some(b'}') => here != mark::CONTENT,
            _ => false,
        };
        if stop {
            break;
        }
        if rest[0] == b'&' {
            text.push(reference(at)?);
            continue;
        }
        let ch = at.src[at.i..].chars().next().unwrap();
        text.push(ch);
        at.advance(ch.len_utf8());
    }
    let first = matches!(out.last(), Some(t) if t.tok == Tok::BodyOpen);
    let last = here != mark::CONTENT && at.rest().first() == Some(&b'}');
    let shown = trim_text(&text, preformatted(tags), first, last);
    if !shown.is_empty() {
        let shown = shown.to_string();
        at.push(out, Tok::Text(shown), span, start);
        return Ok(());
    }
    let (span, start) = (at.span(), at.i);
    let rest = at.rest();
    match rest.first() {
        None => {
            let tag = tags.last().cloned().unwrap_or_default();
            Err(if here == mark::CONTENT {
                at.error(format!("<{tag}> is not closed"))
            } else {
                at.error("a markup body's '{' is not closed")
            })
        }
        Some(b'<') if rest.starts_with(b"<!--") => {
            let Some(n) = at.src[at.i..].find("-->") else {
                return Err(at.error("a comment <!-- is not closed"));
            };
            at.advance(n + 3);
            Ok(())
        }
        Some(b'<') if rest.get(1) == Some(&b'/') => {
            let after = &at.src[at.i + 2..];
            let n = after
                // (`</card.Card>`, a component of a package.)
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | ':')))
                .unwrap_or(after.len());
            let name = after[..n].to_string();
            let tail = &after[n..];
            let gt = tail.len()
                - tail
                    .trim_start_matches(|c: char| c.is_ascii_whitespace())
                    .len();
            if !tail[gt..].starts_with('>') {
                return Err(at.error(format!("expected '>' after </{name}")));
            }
            if here != mark::CONTENT {
                return Err(at.error(format!("</{name}> inside a body: its '}}' comes first")));
            }
            let open = tags.last().cloned().unwrap_or_default();
            if name != open {
                return Err(at.error(format!("expected </{open}>, found </{name}>")));
            }
            at.advance(2 + n + gt + 1);
            at.push(out, Tok::MarkupClose(name), span, start);
            brackets.pop();
            tags.pop();
            Ok(())
        }
        Some(b'<') if rest.get(1).is_some_and(|b| b.is_ascii_alphabetic()) => {
            open_element(at, out, brackets, tags)
        }
        Some(b'<') => Err(at.error("'<' in text: write &lt;")),
        Some(b'$') if rest.get(1) == Some(&b'{') => {
            at.advance(2);
            at.push(out, Tok::HoleOpen, span, start);
            brackets.push(mark::HOLE);
            Ok(())
        }
        Some(b'$') => {
            at.advance(1);
            let (tok, mark, len) = if at.keyword("if") {
                (Tok::MarkupIf, mark::IF_HEAD, 2)
            } else if at.keyword("for") {
                (Tok::MarkupFor, mark::FOR_HEAD, 3)
            } else {
                (Tok::MarkupMatch, mark::MATCH_HEAD, 5)
            };
            at.advance(len);
            at.push(out, tok, span, start);
            brackets.push(mark);
            Ok(())
        }
        _ => {
            // `}`, the end of a body.
            at.advance(1);
            at.push(out, Tok::BodyClose, span, start);
            brackets.pop();
            if here != mark::IF_BODY {
                return Ok(());
            }
            let save = (at.i, at.line, at.col);
            at.skip_space();
            if !at.keyword("else") {
                (at.i, at.line, at.col) = save;
                return Ok(());
            }
            let (span, start) = (at.span(), at.i);
            at.advance(4);
            at.push(out, Tok::Else, span, start);
            at.skip_space();
            let (span, start) = (at.span(), at.i);
            if at.keyword("if") {
                at.advance(2);
                at.push(out, Tok::If, span, start);
                brackets.push(mark::IF_HEAD);
                return Ok(());
            }
            if at.rest().first() != Some(&b'{') {
                return Err(at.error("expected '{' or `if` after `else`"));
            }
            at.advance(1);
            at.push(out, Tok::BodyOpen, span, start);
            brackets.push(mark::IF_BODY);
            Ok(())
        }
    }
}

/// Scans string text from byte `i` (just after `"` or the `}` of an
/// interpolation) up to the closing `"` or the next `${`. Returns the text,
/// the index after what was consumed, and whether an interpolation follows.
fn scan_string(src: &str, mut i: usize, span: Span) -> Result<(String, usize, bool), CompileError> {
    let bytes = src.as_bytes();
    let mut text = String::new();
    loop {
        match bytes.get(i) {
            None | Some(b'\n') => {
                return Err(CompileError::new(span, "unterminated string literal"));
            }
            Some(b'"') => return Ok((text, i + 1, false)),
            Some(b'$') if bytes.get(i + 1) == Some(&b'{') => return Ok((text, i + 2, true)),
            Some(b'\\') => {
                let esc = match bytes.get(i + 1) {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'n') => '\n',
                    Some(b't') => '\t',
                    Some(b'r') => '\r',
                    Some(b'0') => '\0',
                    Some(b'$') => '$',
                    Some(b'u') if bytes.get(i + 2) == Some(&b'{') => {
                        let (ch, next) = unicode_escape(src, i, span)?;
                        text.push(ch);
                        i = next;
                        continue;
                    }
                    _ => {
                        return Err(CompileError::new(
                            span,
                            "unknown escape in string literal; use \\\", \\\\, \\n, \\r, \\t, \\0, \\$ or \\u{hex}",
                        ));
                    }
                };
                text.push(esc);
                i += 2;
            }
            Some(_) => {
                let ch = src[i..].chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
            }
        }
    }
}

/// `\\u{1F41F}` at byte `i` (its backslash), in a string or a character
/// literal: the character, and the index after the `}`.
fn unicode_escape(src: &str, i: usize, span: Span) -> Result<(char, usize), CompileError> {
    let bad = |msg: &str| Err(CompileError::new(span, msg.to_string()));
    let Some(close) = src[i + 3..].find('}') else {
        return bad("unterminated \\u{...} escape");
    };
    let hex = &src[i + 3..i + 3 + close];
    let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
    match ch {
        Some(ch) if !hex.is_empty() && hex.len() <= 6 => Ok((ch, i + 4 + close)),
        _ => bad("\\u{...} needs 1 to 6 hex digits naming a Unicode scalar value"),
    }
}

/// Scans a character literal from byte `i` (just after the opening `'`).
/// Returns the character and the index after the closing `'`.
fn scan_char(src: &str, i: usize, span: Span) -> Result<(char, usize), CompileError> {
    let bytes = src.as_bytes();
    let bad = |msg: &str| Err(CompileError::new(span, msg.to_string()));
    let (ch, next) = match bytes.get(i) {
        None | Some(b'\n') | Some(b'\'') => {
            return bad("a character literal holds one character, as in 'a'");
        }
        Some(b'\\') => match bytes.get(i + 1) {
            Some(b'n') => ('\n', i + 2),
            Some(b't') => ('\t', i + 2),
            Some(b'r') => ('\r', i + 2),
            Some(b'0') => ('\0', i + 2),
            Some(b'\\') => ('\\', i + 2),
            Some(b'\'') => ('\'', i + 2),
            Some(b'"') => ('"', i + 2),
            Some(b'u') if bytes.get(i + 2) == Some(&b'{') => unicode_escape(src, i, span)?,
            _ => {
                return bad(
                    "unknown escape in character literal; use \\n, \\r, \\t, \\0, \\\\, \\', \\\" or \\u{hex}",
                );
            }
        },
        Some(_) => {
            let ch = src[i..].chars().next().unwrap();
            (ch, i + ch.len_utf8())
        }
    };
    if bytes.get(next) != Some(&b'\'') {
        return bad("a character literal holds one character, as in 'a'; use \"...\" for text");
    }
    Ok((ch, next + 1))
}

/// Whether the next line continues the expression: it starts with `|>`,
/// with `.name` (a method call), or with `&&` or `||`, which cannot start
/// an expression, as in
/// ```text
/// let names = lines
///   |> parse
///   .map(name_of)
/// let ok = name != ""
///   && name.len() < 64
/// ```
///
/// A line that holds only a comment is passed over: a comment may stand
/// between the steps.
fn continues(rest: &[u8]) -> bool {
    let mut rest = rest;
    loop {
        let start = rest
            .iter()
            .position(|b| !matches!(b, b' ' | b'\t' | b'\r'))
            .unwrap_or(rest.len());
        rest = &rest[start..];
        if !rest.starts_with(b"//") {
            break;
        }
        match rest.iter().position(|&b| b == b'\n') {
            Some(end) => rest = &rest[end + 1..],
            None => return false,
        }
    }
    rest.starts_with(b"|>")
        || rest.starts_with(b"&&")
        || rest.starts_with(b"||")
        || (rest.first() == Some(&b'.')
            && rest
                .get(1)
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_'))
}

/// Whether the next line that is not blank or a comment starts with `)` or `]`.
fn closes(rest: &[u8]) -> bool {
    let mut rest = rest;
    loop {
        let start = rest
            .iter()
            .position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(rest.len());
        rest = &rest[start..];
        if !rest.starts_with(b"//") {
            break;
        }
        match rest.iter().position(|&b| b == b'\n') {
            Some(end) => rest = &rest[end + 1..],
            None => return false,
        }
    }
    matches!(rest.first(), Some(b')' | b']'))
}

/// The words the lexer keeps, and the token each is: a program cannot name
/// anything with one. With the parser's (`parser::RESERVED`, the items'
/// words, and `parser::CONTEXTUAL`, the words that are names elsewhere),
/// they are every word with a meaning of its own, for an editor to color.
const KEYWORD_TOKENS: [(&str, Tok); 26] = [
    ("fn", Tok::Fn),
    ("pub", Tok::Pub),
    ("let", Tok::Let),
    ("var", Tok::Var),
    ("if", Tok::If),
    ("else", Tok::Else),
    ("match", Tok::Match),
    ("while", Tok::While),
    ("return", Tok::Return),
    ("with", Tok::With),
    ("requires", Tok::Requires),
    ("ensures", Tok::Ensures),
    ("invariant", Tok::Invariant),
    ("decreases", Tok::Decreases),
    ("where", Tok::Where),
    ("spawn", Tok::Spawn),
    ("school", Tok::School),
    ("select", Tok::Select),
    ("for", Tok::For),
    ("break", Tok::Break),
    ("continue", Tok::Continue),
    ("in", Tok::In),
    ("true", Tok::True),
    ("false", Tok::False),
    ("struct", Tok::Struct),
    ("enum", Tok::Enum),
];

/// The words the lexer keeps (see `KEYWORD_TOKENS`), `true` and `false`
/// among them.
pub const KEYWORDS: [&str; 26] = {
    let mut out = [""; 26];
    let mut i = 0;
    while i < 26 {
        out[i] = KEYWORD_TOKENS[i].0;
        i += 1;
    }
    out
};

/// The keywords that are names right after a `.` or `fn` on the same line
/// (SPEC §3): `db.select(...)`, `fn where(self, ...)`, `id.in(...)`. None stands
/// there as itself. Only these five, and on that line alone: after the `x.` of a line
/// still being written, the `select {` of the next is not taken for its name.
pub const NAMES_AFTER: [&str; 5] = ["select", "where", "in", "with", "else"];

/// Whether a word at `span` is right after a `.` or `fn` of its own line.
fn names_follow(before: Option<&Token>, span: Span) -> bool {
    before.is_some_and(|t| matches!(t.tok, Tok::Dot | Tok::Fn) && t.span.line == span.line)
}

fn keyword_token(word: &str) -> Tok {
    KEYWORD_TOKENS
        .iter()
        .find(|(w, _)| *w == word)
        .map(|(_, t)| t.clone())
        .expect("a keyword")
}

/// The operator that `c` before a `=` does on what is assigned.
fn assign_op(c: u8) -> Option<crate::ast::BinOp> {
    use crate::ast::BinOp;
    Some(match c {
        b'+' => BinOp::Add,
        b'-' => BinOp::Sub,
        b'*' => BinOp::Mul,
        b'/' => BinOp::Div,
        b'%' => BinOp::Rem,
        _ => return None,
    })
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    lex_file(src, 0)
}

/// Splits `src`, the source file with index `file`, into tokens.
pub fn lex_file(src: &str, file: u32) -> Result<Vec<Token>, CompileError> {
    let bytes = src.as_bytes();
    let mut out: Vec<Token> = Vec::new();
    // Stack of open brackets: b'(' , b'[' or b'{', and b'$' for `${`; in
    // markup, the markers of `mark`, with the open elements' names in `tags`.
    let mut brackets: Vec<u8> = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut col = 1;

    let newline_significant = |brackets: &Vec<u8>| {
        !matches!(
            brackets.last().copied(),
            Some(b'$' | mark::HOLE | mark::IF_HEAD | mark::FOR_HEAD | mark::MATCH_HEAD)
        )
    };

    while i < bytes.len() {
        if let Some(&m) = brackets.last()
            && matches!(m, mark::TAG | mark::CONTENT | mark::IF_BODY | mark::BODY)
        {
            let mut at = At {
                src,
                i,
                line,
                col,
                file,
            };
            if m == mark::TAG {
                markup_tag(&mut at, &mut out, &mut brackets, &mut tags)?;
            } else {
                markup_content(&mut at, &mut out, &mut brackets, &mut tags)?;
            }
            (i, line, col) = (at.i, at.line, at.col);
            continue;
        }
        let c = bytes[i];
        let span = Span { line, col, file };

        if c == b'\n' {
            if newline_significant(&brackets)
                && out.last().is_some_and(|t| ends_statement(&t.tok))
                && !continues(&bytes[i + 1..])
                // In `( )` and `[ ]`, a line that closes the list ends it.
                && !(matches!(brackets.last(), Some(b'(' | b'['))
                    && closes(&bytes[i + 1..]))
            {
                out.push(Token {
                    tok: Tok::Semi,
                    span,
                    start: i,
                    end: i,
                });
            }
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            // A point followed by a digit (`1.5`) or an exponent (`1e9`) makes a
            // float; `5.to_string()` stays an Int.
            let point =
                bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
            let exponent = |j: usize| {
                matches!(bytes.get(j), Some(b'e' | b'E'))
                    && (bytes.get(j + 1).is_some_and(u8::is_ascii_digit)
                        || matches!(bytes.get(j + 1), Some(b'+' | b'-'))
                            && bytes.get(j + 2).is_some_and(u8::is_ascii_digit))
            };
            if point || exponent(i) {
                if point {
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                    }
                }
                if exponent(i) {
                    let mut j = i + 1;
                    if matches!(bytes.get(j), Some(b'+' | b'-')) {
                        j += 1;
                    }
                    if bytes.get(j).is_some_and(u8::is_ascii_digit) {
                        i = j;
                        while i < bytes.len() && bytes[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                let text: String = src[start..i].chars().filter(|&c| c != '_').collect();
                let x = text.parse::<f64>().map_err(|_| {
                    CompileError::new(span, format!("invalid float literal: {text}"))
                })?;
                if x.is_infinite() {
                    return Err(CompileError::new(
                        span,
                        format!("float literal out of range: {text}"),
                    ));
                }
                col += i - start;
                out.push(Token {
                    tok: Tok::Float(x),
                    span,
                    start,
                    end: i,
                });
                continue;
            }
            let text: String = src[start..i].chars().filter(|&c| c != '_').collect();
            let n = text.parse::<i64>().map_err(|_| {
                CompileError::new(span, format!("integer literal out of range: {text}"))
            })?;
            col += i - start;
            out.push(Token {
                tok: Tok::Int(n),
                span,
                start,
                end: i,
            });
            continue;
        }

        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            // `c.toString()`, `{ xAxisKey: ... }`: JavaScript's names, as it has
            // them.
            let of_js = |out: &[Token]| {
                let member = matches!(out.last(), Some(t) if t.tok == Tok::Dot);
                (member || src[i..].trim_start_matches([' ', '\t']).starts_with(':'))
                    && imports_js(out)
            };
            if let Some(message) = mixed_case(word)
                && !of_js(&out)
            {
                return Err(CompileError::new(span, message));
            }
            col += i - start;
            let tok = match word {
                "t" if bytes.get(i) == Some(&b'"') => Tok::TemplateMark,
                "_" => Tok::Underscore,
                w if NAMES_AFTER.contains(&w) && names_follow(out.last(), span) => {
                    Tok::Lower(w.to_string())
                }
                w if KEYWORDS.contains(&w) => keyword_token(w),
                w if w.as_bytes()[0].is_ascii_uppercase() => Tok::Upper(w.to_string()),
                w => Tok::Lower(w.to_string()),
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        if c == b'\'' {
            let start = i;
            let (ch, next) = scan_char(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            out.push(Token {
                tok: Tok::Char(ch as u32),
                span,
                start,
                end: i,
            });
            continue;
        }

        if c == b'"' {
            let start = i;
            let (text, next, interp) = scan_string(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            let tok = if interp {
                brackets.push(b'$');
                Tok::StrStart(text)
            } else {
                Tok::Str(text)
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        // The `}` that ends an interpolation continues the string.
        if c == b'}' && brackets.last() == Some(&b'$') {
            brackets.pop();
            let start = i;
            let (text, next, interp) = scan_string(src, i + 1, span)?;
            i = next;
            col += src[start..i].chars().count();
            let tok = if interp {
                brackets.push(b'$');
                Tok::StrMid(text)
            } else {
                Tok::StrEnd(text)
            };
            out.push(Token {
                tok,
                span,
                start,
                end: i,
            });
            continue;
        }

        // Typed hole: `?name`
        if c == b'?'
            && bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'_')
        {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            col += i - start;
            out.push(Token {
                tok: Tok::Hole(src[start + 1..i].to_string()),
                span,
                start,
                end: i,
            });
            continue;
        }

        // `<` and a letter where an expression starts: an element.
        if c == b'<'
            && bytes.get(i + 1).is_some_and(u8::is_ascii_alphabetic)
            && out
                .last()
                .is_none_or(|t| !ends_statement(&t.tok) || t.tok == Tok::Return)
        {
            let mut at = At {
                src,
                i,
                line,
                col,
                file,
            };
            open_element(&mut at, &mut out, &mut brackets, &mut tags)?;
            (i, line, col) = (at.i, at.line, at.col);
            continue;
        }
        let markup_tok = match (c, brackets.last().copied()) {
            (b'}', Some(mark::HOLE)) => Some((Tok::HoleClose, None)),
            (b'}', Some(mark::ARMS)) => Some((Tok::RBrace, None)),
            (b'{', Some(mark::IF_HEAD)) => Some((Tok::BodyOpen, Some(mark::IF_BODY))),
            (b'{', Some(mark::FOR_HEAD)) => Some((Tok::BodyOpen, Some(mark::BODY))),
            (b'{', Some(mark::MATCH_HEAD)) => Some((Tok::LBrace, Some(mark::ARMS))),
            (b'{', Some(mark::ARMS)) if out.last().is_some_and(|t| t.tok == Tok::FatArrow) => {
                brackets.push(mark::ARMS);
                Some((Tok::BodyOpen, Some(mark::BODY)))
            }
            _ => None,
        };
        if let Some((tok, next)) = markup_tok {
            brackets.pop();
            if let Some(m) = next {
                brackets.push(m);
            }
            out.push(Token {
                tok,
                span,
                start: i,
                end: i + 1,
            });
            i += 1;
            col += 1;
            continue;
        }

        let two = |a: u8, b: u8| c == a && bytes.get(i + 1) == Some(&b);
        let (tok, len) = if two(b'-', b'>') {
            (Tok::Arrow, 2)
        } else if two(b'=', b'>') {
            (Tok::FatArrow, 2)
        } else if two(b'=', b'=') {
            (Tok::EqEq, 2)
        } else if two(b'!', b'=') {
            (Tok::NotEq, 2)
        } else if two(b'<', b'=') {
            (Tok::Le, 2)
        } else if two(b'>', b'=') {
            (Tok::Ge, 2)
        } else if two(b'&', b'&') {
            (Tok::AndAnd, 2)
        } else if two(b'|', b'>') {
            (Tok::Pipe, 2)
        } else if two(b'|', b'|') {
            (Tok::OrOr, 2)
        } else if two(b'.', b'.') && bytes.get(i + 2) == Some(&b'=') {
            (Tok::DotDotEq, 3)
        } else if two(b'.', b'.') {
            (Tok::DotDot, 2)
        } else if let Some(op) = assign_op(c).filter(|_| two(c, b'=')) {
            (Tok::AssignOp(op), 2)
        } else {
            let t = match c {
                b'(' => Tok::LParen,
                b')' => Tok::RParen,
                b'{' => Tok::LBrace,
                b'}' => Tok::RBrace,
                b'[' => Tok::LBracket,
                b']' => Tok::RBracket,
                b',' => Tok::Comma,
                b':' => Tok::Colon,
                b';' => Tok::Semi,
                b'.' => Tok::Dot,
                b'?' => Tok::Question,
                b'@' => Tok::At,
                b'+' => Tok::Plus,
                b'-' => Tok::Minus,
                b'*' => Tok::Star,
                b'/' => Tok::Slash,
                b'%' => Tok::Percent,
                b'!' => Tok::Bang,
                b'=' => Tok::Assign,
                b'<' => Tok::Lt,
                b'>' => Tok::Gt,
                b'|' => Tok::Bar,
                _ => {
                    let ch = src[i..].chars().next().unwrap();
                    return Err(CompileError::new(
                        span,
                        format!("unexpected character '{ch}'"),
                    ));
                }
            };
            (t, 1)
        };
        match tok {
            Tok::LParen => brackets.push(b'('),
            Tok::LBracket => brackets.push(b'['),
            Tok::LBrace => brackets.push(b'{'),
            Tok::RParen | Tok::RBracket | Tok::RBrace => {
                brackets.pop();
            }
            _ => {}
        }
        out.push(Token {
            tok,
            span,
            start: i,
            end: i + len,
        });
        i += len;
        col += len;
    }

    let span = Span { line, col, file };
    if out.last().is_some_and(|t| ends_statement(&t.tok)) {
        out.push(Token {
            tok: Tok::Semi,
            span,
            start: src.len(),
            end: src.len(),
        });
    }
    out.push(Token {
        tok: Tok::Eof,
        span,
        start: src.len(),
        end: src.len(),
    });
    Ok(out)
}

/// Whether the file has JavaScript's values, as its imports say, which are
/// before anything else in it.
fn imports_js(tokens: &[Token]) -> bool {
    tokens.windows(2).any(|t| {
        matches!(&t[0].tok, Tok::Lower(w) if w == "import")
            && matches!(&t[1].tok, Tok::Str(p) if p == crate::js::PACKAGE || crate::js::is_file(p))
    })
}

/// Why `word` is not a name: the case of its first letter is the kind of
/// name (SPEC §3), and the rest follows it. `None` for a good one.
pub(crate) fn mixed_case(word: &str) -> Option<String> {
    let first = word.as_bytes()[0];
    if first.is_ascii_uppercase() {
        word.contains('_').then(|| {
            // `PER_PAGE`, a constant in many languages.
            if !word.bytes().any(|b| b.is_ascii_lowercase()) {
                let snake = snake_case(word);
                return format!(
                    "`{word}` is not a name: a constant is written in snake_case, `{snake}`, and a type or a variant in UpperCamelCase, `{}`",
                    upper_camel_case(&snake)
                );
            }
            format!(
                "`{word}` is not a name: one that starts with an upper-case letter is written in UpperCamelCase, without `_`: `{}`",
                upper_camel_case(word)
            )
        })
    } else {
        word.bytes().any(|b| b.is_ascii_uppercase()).then(|| {
            format!(
                "`{word}` is not a name: one that starts with a lower-case letter is written in snake_case: `{}`",
                snake_case(word)
            )
        })
    }
}

/// `HTTPServer` as `http_server`.
pub(crate) fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            // A new word: after a lower-case letter or a digit, or before
            // one in a run of capitals (`HTTPServer`).
            let after_lower =
                i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
            let ends_run = i > 0
                && chars[i - 1].is_ascii_uppercase()
                && chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if after_lower || ends_run {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `lower_struct` as `LowerStruct`.
pub(crate) fn upper_camel_case(name: &str) -> String {
    name.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            cs.next()
                .map(|c| c.to_ascii_uppercase().to_string() + cs.as_str())
                .unwrap_or_default()
        })
        .collect()
}
