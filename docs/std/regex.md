<!-- Made by `ayu docs` from src/std/regex; edit the `///` comments there. -->

# std/regex

std/regex: regular expressions, matched in time linear in the text
(SPEC §13.6). It is pure, and written in Ayu.

```ayu run
import "std/regex"

pub fn main() with Stdio {
  match regex.compile("(?<year>\\d{4})-(?<month>\\d{2})") {
    Ok(date) => {
      print("${date.is_whole("2026-12")} ${date.is_whole("2026-12!")} ${date.is_match("due 2026-12")}")
      for c in date.captures_all("from 2026-12 to 2027-03") {
        print("${c.get("year")} ${c.get("month")} at ${c.matched().start}")
      }
      print(date.replace_all("2026-12", "$1"))
    }
    Err(e) => print("${e}")
  }
  match regex.compile("(\\w+) \\1") {
    Ok(_) => print("compiled")
    Err(e) => print("${e}")
  }
}
```

```output
true false true
Some("2026") Some("12") at 5
Some("2027") Some("03") at 16
$1
the pattern is not one std/regex reads, at its byte 6: a back-reference, which cannot be matched in time linear in the text (SPEC §16)
```

`regex.compile(pattern)` is a `Result[Regex, regex.Error]`, and of a
`Regex`: `is_match(s)` (some of `s` matches), `is_whole(s)` (all of it
does: what a check of input asks), `find(s) -> Option[Match]`,
`find_all(s)`, `captures(s) -> Option[Captures]`, `captures_all(s)`,
`replace_all(s, replacement)`, `replace_all_by(s, f)`, `split(s)` and
`groups()`. A `Match` is `start`, `end` (bytes of the UTF-8, as
`substring` takes them; a match never starts or ends inside a character)
and `text`; a `Captures` gives `at(i)` (0 is the whole match), `get(name)`
and `matched()`.

**It never takes longer than the text is long.** Every way the pattern
could match goes forward at once, a character at a time (a Pike VM, as
RE2, Go and Rust do), so the time is at most the text's length times the
pattern's size, whatever the text. A pattern matched by trying one way
and going back to try another (JavaScript, Python, Java, .NET) can take
years on a few dozen characters someone chose (`(a+)+$` against
`aaaa...a!`): a server that matches what it is sent is stopped by one
request (ReDoS). So a back-reference (`\1`), which no engine matches in
linear time (it makes matching NP-hard), is an error (SPEC §16). A look
ahead or behind (`(?=`, `(?!`, `(?<=`, `(?<!`) can be matched in linear
time (Barrière and Pit-Claudel, PLDI 2024), but not by a Pike VM alone: it
is an error too, for now (*later*).

**What is read, and what is not.** The syntax is what Go and Rust share:
`.`, `[a-z]`, `[^...]`, `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}` (at most
1000), each with a `?` after it to take as little as it can, `|`, `( )`,
`(?: )`, `(?<name> )` (and `(?P<name> )`), `^`, `$`, `\b`, `\B`, `\A`,
`\z`, the flags `(?i)`, `(?m)` and `(?s)` (and `(?i: )`, `(?-i)`), and
the escapes `\d`, `\w`, `\s` (ASCII only, and their capitals), `\n`,
`\t`, `\r`, `\f`, `\v`, `\a`, `\x41`, `\x{1F41F}` and a backslash before
any ASCII punctuation. What another engine reads another way is an
error, not a guess: a `{` that does not start a repetition (write `\{`),
a `[` inside a class (write `\[`), a repetition of a repetition
(`a**`), an escape of a letter that means nothing.

**What it matches is Go's.** A match is the one that starts first, and
then the one the pattern says first (leftmost-first: `a|ab` finds `a` in
"ab"); a group repeated keeps its last turn; `x*` is compiled as Go and
Rust compile it, so which turn a group keeps is theirs.

**`$` is the end of the text**, not the end of a last line: `^\d+$` does
not match "123\n", as it does in Python and Perl. With `(?m)`, `^` and `$`
match at line breaks too, and `(?s)` makes `.` match a line break.

**`\d` is 0 to 9.** `\d`, `\w` and `\s` are ASCII, as in Go: a check of
digits does not let `１２３` (full-width) through, as it would where `\d`
is any digit Unicode has. `(?i)` makes ASCII letters match either case;
other letters match as they are written (*later*: Unicode's case folding,
and its classes, `\p{L}`).

**A `Regex` is a value.** It keeps nothing between calls (JavaScript's
`lastIndex` makes the same call give two answers), so it can be shared
between tasks as it is.

**What replaces a match is the text given**: `replace_all(s,
replacement)` puts `replacement` in as it is, `$` and all, so text that
came from someone else cannot name a group (`$1`, `$&`); `replace_all_by`
takes a function of the match, for a replacement made of its groups.
`find_all`, `replace_all` and `split` pass over a match of nothing right
where a match ended, as Go and Rust do; `split` keeps every piece, the
empty ones at the end too (Java drops them).

**Limits**: a pattern of more than 100,000 steps (`(?:a{1000}){1000}`) is
`TooLarge`, and groups more than 1000 deep are an error. `Error`'s text
says where in the pattern, never the pattern or a text. A pattern written
in the program is checked before it runs: `ayu lint` reports one that
`regex.compile` refuses (`regex_pattern`).

**Where a match is, two DFAs find** (`Dfas`), made when the pattern is
compiled, as RE2 and Rust find it: one reads forward to where the first
match ends, the other back from there to where it starts, a look in a
table for each character. The program runs only for the groups, from
where the match starts. An assertion (`^`, `$`, `\b`) asks what is on
both sides of where it is: a state knows the side it came from, and the
next character tells the other. A pattern whose DFAs would have more than
1000 states is matched by the program alone; it is linear either way, and
the matches are the same. And a match is looked for only where its first
bytes are (`prefix`): the bytes every match starts with (`fish` of
`fish\d+`, `鮎の` of `鮎の(\w+)`) are found as bytes are, and matching
starts there.

## Types

### Error

```ayu fragment
pub enum Error derives Eq {
  // The pattern is not written as std/regex reads it: the byte of the
  // pattern where it is not, and why.
  Syntax(Int, String)
  // The pattern stands for a program of more steps than `most_steps()`:
  // repetitions of repetitions (`(a{1000}){1000}`), say.
  TooLarge
}
```

Why a pattern is not compiled. Its text says where in the pattern, never
what the pattern or a text matched against it is.

### Regex

```ayu fragment
pub opaque struct Regex
```

A compiled pattern: `regex.compile(pattern)`.

### Match

```ayu fragment
pub struct Match derives Eq, Show {
  start: Int
  end: Int
  text: String
}
```

Where a match is in the text, in bytes, and what it is.

### Captures

```ayu fragment
pub opaque struct Captures
```

What a match's groups matched: `c.at(1)`, `c.get("year")`.

## Traits implemented

- `impl Show for Error`

## Functions

### most_steps

```ayu fragment
fn regex.most_steps() -> Int
```

The most steps a pattern's program may have.

### compile

```ayu fragment
fn regex.compile(pattern: String) -> Result[regex.Regex, regex.Error]
```

`pattern` compiled, or why it is not.

### Regex.is_match

```ayu fragment
fn regex.Regex.is_match(self: regex.Regex, s: String) -> Bool
```

Whether some of `s` matches.

### Regex.is_whole

```ayu fragment
fn regex.Regex.is_whole(self: regex.Regex, s: String) -> Bool
```

Whether all of `s` matches, from its start to its end: what a check of
what someone typed asks (`\d+` is in "abc123", and is not all of it).

### Regex.find

```ayu fragment
fn regex.Regex.find(self: regex.Regex, s: String) -> Option[regex.Match]
```

The first match in `s`.

### Regex.find_all

```ayu fragment
fn regex.Regex.find_all(self: regex.Regex, s: String) -> Array[regex.Match]
```

Each match in `s`, one after another, none inside another. A match of
nothing right where the one before it ended is passed over, as Go and
Rust do: `a*` finds "" and "aaa" in "baaa".

### Regex.captures

```ayu fragment
fn regex.Regex.captures(self: regex.Regex, s: String) -> Option[regex.Captures]
```

The groups of the first match in `s`.

### Regex.captures_all

```ayu fragment
fn regex.Regex.captures_all(self: regex.Regex, s: String) -> Array[regex.Captures]
```

The groups of each match in `s`, as `find_all` finds them.

### Regex.replace_all

```ayu fragment
fn regex.Regex.replace_all(self: regex.Regex, s: String, replacement: String) -> String
```

`s` with each match (`find_all`) replaced by `replacement`, as it is: a `$` in
it is a `$`.

### Regex.replace_all_by

```ayu fragment
fn regex.Regex.replace_all_by(self: regex.Regex, s: String, f: fn(regex.Captures) -> String with e) -> String with e
```

Needs `e`.

`s` with each match replaced by what `f` makes of its groups.

### Regex.split

```ayu fragment
fn regex.Regex.split(self: regex.Regex, s: String) -> Array[String]
```

The pieces of `s` between the matches: as many as the matches and one,
an empty one kept wherever it is (`,` splits "a,b," into "a", "b" and
"").

### Regex.groups

```ayu fragment
fn regex.Regex.groups(self: regex.Regex) -> Int
```

How many groups the pattern has, the whole match not counted.

### Captures.at

```ayu fragment
fn regex.Captures.at(self: regex.Captures, i: Int) -> Option[String] requires 0 <= i && i < self.slots.len() / 2
```

Requires `0 <= i && i < self.slots.len() / 2`.

What group `i` matched (0 is the whole match), or `None` if it took no
part in the match (`(a)|b` matching "b").

### Captures.get

```ayu fragment
fn regex.Captures.get(self: regex.Captures, name: String) -> Option[String] requires name != "" && self.names.contains(name)
```

Requires `name != "" && self.names.contains(name)`.

What the group named `name` matched, or `None` if it took no part. A
name the pattern does not have is a mistake, not a `None`.

### Captures.matched

```ayu fragment
fn regex.Captures.matched(self: regex.Captures) -> regex.Match
```

Where the whole match is, and what it is.
