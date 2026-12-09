#!/usr/bin/env python3
"""Checks markup written in one of three candidate syntaxes for Ayu (an experiment).

usage: python3 -I check.py <A|B|C> <file.ayu>...

Only the markup is parsed. Ayu code outside markup and inside holes is scanned for
balanced brackets and strings, not type-checked. It reports:
  error   the parser refuses the file (what a compiler would refuse)
  habit   something that parses but is probably a habit from another language
          and would mean something else (shown as text, a "$" on the page, ...)
"""
import re
import sys

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta",
        "source", "track", "wbr"}
CONTROL = ("if", "for", "match")


class Fail(Exception):
    def __init__(self, pos, msg):
        self.pos, self.msg = pos, msg


class Parser:
    def __init__(self, syntax, src):
        self.s, self.src, self.i = syntax, src, 0
        self.habits = []
        self.stats = {"elements": 0, "holes": 0, "controls": 0}

    # -- helpers
    def peek(self, n=0):
        j = self.i + n
        return self.src[j] if j < len(self.src) else ""

    def starts(self, t):
        return self.src.startswith(t, self.i)

    def fail(self, msg, at=None):
        raise Fail(self.i if at is None else at, msg)

    def habit(self, msg, at=None):
        self.habits.append((self.i if at is None else at, msg))

    def ws(self):
        while self.peek() and self.peek() in " \t\r\n":
            self.i += 1

    def word(self):
        m = re.compile(r"[A-Za-z_][A-Za-z0-9_\-]*").match(self.src, self.i)
        return m.group(0) if m else ""

    # -- Ayu code: scanned for brackets and strings; markup inside is parsed
    def code_until(self, stops):
        """Scan Ayu code until a top-level character in `stops`. Returns the text."""
        start, depth, prev = self.i, 0, "("
        while True:
            c = self.peek()
            if not c:
                self.fail("unexpected end of file in Ayu code", start)
            if depth == 0 and c in stops:
                return self.src[start:self.i]
            if c == '"':
                self.string()
                prev = '"'
                continue
            if c == "'":
                m = re.compile(r"'(\\.|[^'\\])'").match(self.src, self.i)
                if m:
                    self.i = m.end()
                    prev = "'"
                    continue
                self.i += 1
                continue
            if c == "/" and self.peek(1) == "/":
                while self.peek() and self.peek() != "\n":
                    self.i += 1
                continue
            if c == "`":
                self.habit("loud: backquote string (JavaScript template literal) in Ayu code")
            if c == "<" and re.match(r"[a-z]", self.peek(1)) and (prev in "([{,=>+:|" or self.after_keyword()):
                self.element()
                prev = ">"
                continue
            if c in "([{":
                depth += 1
            elif c in ")]}":
                if depth == 0:
                    self.fail(f"unbalanced '{c}' in Ayu code")
                depth -= 1
            if not c.isspace():
                prev = c
            self.i += 1

    def after_keyword(self):
        before = self.src[:self.i].rstrip()
        return before.endswith(("return", "else", "=>"))

    def string(self):
        start = self.i
        self.i += 1
        while True:
            c = self.peek()
            if not c:
                self.fail("unterminated string", start)
            if c == "\\":
                self.i += 2
                continue
            if c == '"':
                self.i += 1
                return
            if self.starts("${"):
                self.i += 2
                self.code_until("}")
                self.i += 1
                continue
            self.i += 1

    def check_code(self, code, at):
        if re.search(r"&&\s*<|\|\|\s*<", code):
            self.habit("loud: `cond && <markup>` (JSX conditional)", at)
        if re.search(r"\.map\(\s*\(?\s*[a-z_]\w*\s*\)?\s*=>", code):
            self.habit("loud: `.map(x => ...)` (JavaScript arrow function)", at)
        if re.search(r"\?\s*<|\?[^?:]+:", code) and "?" in code and ":" in code and not re.search(r"\?[a-z_]", code):
            self.habit("loud: `c ? a : b` (ternary)", at)

    # -- markup
    def element(self):
        start = self.i
        self.i += 1
        tag = self.word()
        if not tag:
            self.fail("expected a tag name after '<'")
        if tag != tag.lower():
            self.fail(f"tag names are lowercase HTML: <{tag}> (a component is a function called in a hole)")
        self.i += len(tag)
        self.stats["elements"] += 1
        while True:
            self.ws()
            if self.starts("/>"):
                self.i += 2
                return
            if self.peek() == ">":
                self.i += 1
                break
            self.attribute(tag)
        if tag in VOID:
            return
        if tag in ("script", "style"):
            end = self.src.find(f"</{tag}>", self.i)
            if end < 0:
                self.fail(f"<{tag}> is not closed", start)
            self.i = end + len(tag) + 3
            return
        self.content(closing=tag)

    def attribute(self, tag):
        at = self.i
        name = self.word()
        if not name:
            self.fail(f"expected an attribute or '>' in <{tag}>, found {self.peek()!r}")
        self.i += len(name)
        if name != name.lower():
            hint = {"className": "class", "htmlFor": "for"}.get(name, name.lower())
            self.fail(f"attribute names are lowercase HTML: {name} (write {hint})", at)
        if name == "key":
            self.habit("loud: `key=` attribute (JSX); a key belongs to the loop", at)
        self.ws()
        if self.peek() != "=":
            return
        self.i += 1
        self.ws()
        if self.peek() == '"':
            self.string()
            return
        if self.s == "A":
            if self.starts("${"):
                self.hole(2)
                return
            if self.peek() == "{":
                self.fail("an attribute's value is \"text\" or ${expression} (found '{')")
        else:
            if self.peek() == "{":
                self.hole(1)
                return
            if self.starts("${"):
                self.fail("an attribute's value is \"text\" or {expression} (found '${')")
        self.fail(f"expected an attribute value, found {self.peek()!r}")

    def hole(self, open_len):
        at = self.i
        self.i += open_len
        if self.s in "BC" and self.peek() == "{":
            self.habit("harmless: `{{...}}` (Vue/Angular interpolation): the inner braces are an Ayu block", at)
        code = self.code_until("}")
        self.i += 1
        self.stats["holes"] += 1
        self.check_code(code, at)

    def content(self, closing):
        """Content up to `</closing>` (an element) or `}` (a control's body, closing=None)."""
        text_start = self.i
        while True:
            c = self.peek()
            if not c:
                self.fail(f"<{closing}> is not closed" if closing else "a body '{' is not closed")
            if self.starts("</"):
                self.text(text_start)
                m = re.compile(r"</([A-Za-z0-9\-]+)\s*>").match(self.src, self.i)
                if not m:
                    self.fail("malformed closing tag")
                if closing is None:
                    self.fail(f"</{m.group(1)}> inside a control's body, before its '}}'")
                if m.group(1) != closing:
                    self.fail(f"expected </{closing}>, found </{m.group(1)}>")
                self.i = m.end()
                return
            if c == "<":
                self.text(text_start)
                if self.starts("<!--"):
                    end = self.src.find("-->", self.i)
                    if end < 0:
                        self.fail("unclosed comment")
                    self.i = end + 3
                elif re.match(r"[A-Za-z]", self.peek(1)):
                    self.element()
                else:
                    self.fail("'<' in text: write &lt;")
                text_start = self.i
                continue
            if c == "}" and closing is None:
                self.text(text_start)
                return
            if self.syntax_item():
                text_start = self.i
                continue
            self.i += 1

    def syntax_item(self):
        """A hole or control at self.i, per syntax. Returns True if one was read."""
        s = self.s
        text_start = self.i
        if s == "A":
            if self.starts("${"):
                self.text_before(text_start)
                self.hole(2)
                return True
            if self.peek() == "$":
                w = self.word_at(self.i + 1)
                if w in CONTROL:
                    self.i += 1
                    self.control(w)
                    return True
            return False
        # B and C: { opens a hole
        if self.starts("${"):
            if s == "C":
                self.fail("'${' in markup: a value is written {expression}")
            self.habit("silent: `${...}` in markup (JavaScript template literal): shows a '$' before the value")
            self.i += 1
            self.hole(1)
            return True
        if self.peek() == "{":
            if s == "B":
                save = self.i
                self.i += 1
                self.ws()
                w = self.word()
                if w in CONTROL and not re.match(r"[A-Za-z0-9_]", self.peek(len(w))):
                    self.control(w)
                    self.ws()
                    if self.peek() != "}":
                        self.fail("expected '}' to close the control's hole")
                    self.i += 1
                    return True
                self.i = save
            self.hole(1)
            return True
        if self.peek() == "}":
            self.fail("'}' in text: write {\"}\"}")
        if s == "C" and self.peek() == "@":
            w = self.word_at(self.i + 1)
            if w in CONTROL:
                self.i += 1
                self.control(w)
                return True
        return False

    def word_at(self, j):
        m = re.compile(r"[a-z]+").match(self.src, j)
        return m.group(0) if m else ""

    def text_before(self, start):
        pass

    def text(self, start):
        t = self.src[start:self.i]
        if not t.strip():
            return
        if self.s == "A" and re.search(r"\{[A-Za-z_][\w.()\[\]]*\}", t):
            self.habit(f"silent: text contains {{...}}: shown as written, not a value: {t.strip()[:40]!r}", start)
        if "=>" in t or "&&" in t:
            self.habit(f"silent: code-like text in markup: {t.strip()[:40]!r}", start)

    def body(self):
        self.ws()
        if self.peek() != "{":
            self.fail(f"expected '{{' to open a body, found {self.peek()!r}")
        self.i += 1
        self.content(closing=None)
        self.i += 1  # the '}'

    def control(self, w):
        self.stats["controls"] += 1
        self.i += len(w)
        if w == "if":
            self.code_until("{")
            self.body()
            while True:
                save = self.i
                self.ws()
                if self.starts("else"):
                    self.i += 4
                    self.ws()
                    if self.starts("if") and not re.match(r"\w", self.peek(2)):
                        self.i += 2
                        self.code_until("{")
                    self.body()
                    if self.src[self.i - 1] == "}" and not self.src[save:self.i].strip().startswith("else if"):
                        pass
                    continue
                self.i = save
                return
        if w == "for":
            head = self.code_until("{")
            if not re.match(r"\s*\S.*\bin\b", head, re.S):
                self.fail("expected `for pattern in list`")
            self.body()
            return
        if w == "match":
            self.code_until("{")
            self.i += 1
            while True:
                self.ws()
                if self.peek() == "}":
                    self.i += 1
                    return
                self.code_until("=")
                if not self.starts("=>"):
                    self.fail("expected '=>' in a match arm")
                self.i += 2
                self.ws()
                if self.peek() == "<":
                    self.element()
                elif self.peek() == "{":
                    self.body()
                else:
                    self.fail("a match arm in markup is an element or a {body}")
                self.ws()
                if self.peek() == ",":
                    self.i += 1

    def run(self):
        """Find markup in a file of Ayu code and parse each piece."""
        n = len(self.src)
        prev = "\n"
        while self.i < n:
            c = self.peek()
            if c == '"':
                self.string()
                prev = '"'
                continue
            if c == "/" and self.peek(1) == "/":
                while self.peek() and self.peek() != "\n":
                    self.i += 1
                continue
            if c == "'":
                m = re.compile(r"'(\\.|[^'\\])'").match(self.src, self.i)
                if m:
                    self.i = m.end()
                    prev = "'"
                    continue
            if c == "<" and re.match(r"[A-Za-z]", self.peek(1)) and (prev in "\n([{,=>+:|" or self.after_keyword()):
                self.element()
                prev = ">"
                continue
            if not c.isspace() or c == "\n":
                prev = c
            self.i += 1


def line_col(src, pos):
    line = src.count("\n", 0, pos) + 1
    col = pos - (src.rfind("\n", 0, pos) + 1) + 1
    return line, col


def main():
    syntax, files = sys.argv[1], sys.argv[2:]
    total_errors = total_habits = 0
    for f in files:
        src = open(f, encoding="utf-8").read()
        p = Parser(syntax, src)
        try:
            p.run()
        except Fail as e:
            l, c = line_col(src, e.pos)
            print(f"{f}:{l}:{c}: error: {e.msg}")
            total_errors += 1
        for pos, msg in p.habits:
            l, c = line_col(src, pos)
            print(f"{f}:{l}:{c}: habit: {msg}")
            total_habits += 1
    print(f"{len(files)} files, {total_errors} errors, {total_habits} habits")
    sys.exit(1 if total_errors else 0)


if __name__ == "__main__":
    main()
