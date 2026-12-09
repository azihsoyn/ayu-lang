# Memo: a grammar for markup in Ayu (draft)

> **This is a memo, not a specification.** It drafts the grammar that
> [web-framework.md](web-framework.md) section 5 asks for, answering the questions that
> writing the tour's pages raised (its 5.6). Nothing here is decided or built; the one
> choice that most needs a decision is marked **To confirm**. If it is accepted, it moves
> to SPEC.md as a *(later)* section, and this file goes.

## 1. In one example

The links to the previous and next lessons, which took 15 lines with today's `std/html`
([site-experiment/site.ayu](site-experiment/site.ayu), `pager`). The lesson before and
the one after are `Option`s: the first lesson has none before it, the last none after.

```ayu later
fn pager(prev: Option[Lesson], next: Option[Lesson]) -> Html[Never] =
  <nav class="pager" aria-label="Lesson">
    $match prev {
      Some(p) => <a href="${p.slug}.html" rel="prev">← ${p.title}</a>
      None => {}
    }
    $match next {
      Some(n) => <a href="${n.slug}.html" rel="next">${n.title} →</a>
      None => {}
    }
  </nav>

fn lesson_page(l: Lesson, lessons: Array[Lesson], at: Int) -> Html[Never] {
  let prev = if at > 0 { lessons.get(at - 1) } else { None }
  let next = lessons.get(at + 1)
  layout(l.title, lessons, l.slug, [
    <h1>${l.title}</h1>,
    <div class="lesson">${l.paragraphs.map(fn(p) { <p>${inline(p)}</p> })}</div>,
    <pre class="program"><code class="language-ayu">${l.program}</code></pre>,
    pager(prev, next),
  ])
}
```

And the to-do list of `examples/todo.ayu`, with a key and a condition:

```ayu later
fn view(m: Model) -> html.Html[Msg] =
  <main class="todo">
    <h1>To do</h1>
    <input value=${m.draft} oninput=${Typed} placeholder="What needs doing?" />
    <button type="button" onclick=${Add} disabled=${m.draft.trim() == ""}>Add</button>
    $if m.items.is_empty() {
      <p class="empty">Nothing to do.</p>
    } else {
      <ul>
        $for t in m.items key t.id {
          <li class="${if t.done { "done" } else { "" }}">
            <button type="button" onclick=${Toggle(t.id)}>${t.text}</button>
          </li>
        }
      </ul>
    }
    <p>${left(m)} left</p>
  </main>
```

## 2. The choices, and why

- **`$` marks Ayu inside markup, as `${` does inside strings (§3).** A value goes in
  `${...}`; Ayu's own `if`, `for` and `match` are written `$if`, `$for`, `$match`.
  Everything else in an element is text. lit-html writes holes the same way, so models
  know the shape.
- **So `{` and `}` in text are text.** Ayu's site shows Ayu code, full of braces; in JSX
  every one is written `{"{"}`. Here `<code>fn f() { 1 }</code>` is just that.
- **One closing brace for control flow, never `}}`.** With JSX-style holes, a list is
  `{for t in items { <li/> }}`: two unnamed closers, which models miscount
  (web-framework.md 5.4). `$for t in items { <li/> }` ends with one. Elements end with
  named closers (`</ul>`), so a wrong one is an error that says which. Code inside a
  hole keeps its own braces: `class="${if t.done { "done" } else { "" }}"` still ends in
  `}}`, as the same string does in Ayu today; a helper (`${row_class(t)}`) avoids it.
- **The same `if`, `for`, `match` as the rest of Ayu** (§2, one way), with the same
  patterns, guards and exhaustiveness. A branch's body is markup instead of code. An
  empty body `{}` draws nothing, so an `if` without `else`, or `None => {}`, needs no
  empty `Html` value (5.6, point 2).
- **No second way to call a component.** A component is a function, called in a hole:
  `${card(t)}`, `${layout("Tour", lessons, [<h1>A tour of Ayu</h1>])}`. Markup is an
  expression, so it can be an argument. No `<Card>` tags, no slots.
- **No fragments.** Several siblings are an `Array` of markup, and a hole takes an
  `Array` (5.6, point 3): `${l.paragraphs.map(fn(p) { <p>${inline(p)}</p> })}`.

**Chosen for now: A**, `${...}` and `$if` (this draft), over `{...}` with `{if ...}` (JSX,
"B") and `{...}` with `@if` ("C"). A trial with six agents
([syntax-trial/](syntax-trial/README.md)) found no difference in correctness, and side by
side the three read about the same; what is left of reading is the editor's job (section
7). A then wins on the rest: it is how Ayu's strings already write a value (§2, one way),
code with braces goes in text as it is, and the lexer's tracking of `${` in strings
carries over. Its weak spot, a JSX habit `{name}` shown as text, did not occur in the
trial, and highlighting and a lint warning can catch it. Pre-alpha, the choice can be
revisited if building it shows otherwise.

## 3. Grammar

```text
markup     = element
element    = "<" tag { attribute } ( "/>" | ">" content "</" tag ">" )
tag        = lower { lower | digit | "-" }           (* an HTML element's name *)
attribute  = attr_name [ "=" value ]
attr_name  = lower { lower | digit | "-" }           (* class, aria-current, data-id, onclick *)
value      = string                                  (* Ayu's "...", with ${...} holes *)
           | "${" expr "}"
content    = { text | reference | element | hole | control }
text       = one or more characters other than "<", "&",
             and "$" followed by "{" or by "if", "for", "match"
reference  = "&" ( "amp" | "lt" | "gt" | "quot" | "#" digit { digit } ) ";"
hole       = "${" expr "}"
control    = "$if" expr body { "else" "if" expr body } [ "else" body ]
           | "$for" pattern "in" expr [ "key" expr ] body
           | "$match" expr "{" { arm } "}"
arm        = pattern [ "if" expr ] "=>" ( element | body ) [ "," ]
body       = "{" content "}"
```

- **Where markup starts.** A `<` followed by a lowercase letter, where the token before it
  cannot end an expression (`=`, `(`, `[`, `,`, `=>`, `{`, an operator, the start of a
  line), or after `return`, begins an element. After a token that can end one (`a < b`), it is less-than.
  This is the predicate §3's line rule already uses, so the lexer decides it alone. Types
  use `[T]` (§2), so no `<` is a type's bracket.
- **A bare attribute** (`disabled`, as pasted from HTML) is present, as `="..."` is.
- **`$` alone, or before anything else, is text** (`$5`), as in strings.
- **`$if` is one token**: `$ if` with a space is the text `$ ` and the text `if`.
- **Whitespace.** Text is kept as written, except that whitespace containing a newline at
  the start or end of a run of text is dropped, as JSX does; so indenting markup changes
  nothing. Inside `<pre>`, `<code>` within it, and `<textarea>`, text is kept exactly.
- **`key`** is a contextual word after `$for`'s list, where an identifier cannot follow an
  expression, so it is LL(1) and takes no name from programs.
- `<script>` and `<style>` take raw text up to their closing tag, with no holes
  (web-framework.md 5.2).

## 4. Types

- An element is `Html[M]`. `M` is what its events carry; with no event, it is whatever
  the context wants.
- **A hole in content** takes a `String` (escaped), an `Html[M]`, an `Array[Html[M]]`, or
  any `Show` value, written as text, as in strings.
- **An attribute's value** has the attribute's type. Until attributes are typed per
  element (web-framework.md 5.5): `String` for most; `Bool` for boolean attributes
  (`disabled=${saving}`: present when true); `M` for events; and **`Option[...]` for an
  attribute that may be absent** (5.6, point 1):

  ```ayu later
  <a href="${l.slug}.html" aria-current=${if here { Some("page") } else { None }}>${l.title}</a>
  ```

- **A page with no messages** (5.6, point 4) is `Html[Never]`. `Never` exists in the type
  checker (`break` has it) and would become writable. `html.render(page: Html[Never]) ->
  String` writes a static page; an `onclick` in it needs a `Never` and cannot be written,
  so an event on a static page is a type error instead of being dropped.
- **The whole document** (5.6, point 5) is an element like any other, `<html>` at the
  root; `html.render` writes `<!DOCTYPE html>` before it.

- **Transitions** (web-framework.md 5.7) are attributes whose values come from the design
  system: `transition=${Fade}` on an element that `$if`, `$match` or `$for` adds and
  removes, `animate=${Move}` on an element of a keyed `$for`. They are not HTML
  attributes: they are lowered to classes, `@starting-style` and `view-transition-name`,
  and are allowed only where an element can enter, leave or move.

## 5. The tour's layout, as it would read

```ayu later
fn layout(title: String, lessons: Array[Lesson], current: String, content: Array[Html[Never]]) -> Html[Never] =
  <html lang="en">
    <head>
      <meta charset="utf-8" />
      <title>${title} - Ayu</title>
      <link rel="stylesheet" href="site.css" />
    </head>
    <body>
      <header class="top"><a href="index.html" class="logo">Ayu</a></header>
      <nav class="sidebar" aria-label="Lessons">
        <ol>
          $for l in lessons key l.slug {
            <li>
              <a href="${l.slug}.html" aria-current=${if l.slug == current { Some("page") } else { None }}>${l.title}</a>
            </li>
          }
        </ol>
      </nav>
      <main>${content}</main>
    </body>
  </html>
```

The same function today ends in `]), ]), ])`; here every element closes by name, and
there is no `}}`.

## 6. Building it

1. **Lexer.** The stack that tracks `${` in strings gains three modes: inside a tag
   (names, `=`, strings, `${`, `>`, `/>`), content (text, references, `<`, `</`, `${`,
   `$if`/`$for`/`$match`), and the head of a control (code, up to the `{` that opens a
   body). In a `$match`, the `{` after `=>` opens a body; its braces at depth zero are
   code. `selfhost/lexer` changes the same way, and `tests/selfhost.rs` compares them.
2. **Parser and tree.** A `Markup` expression in `src/ast.rs` (element, attributes,
   content), mirrored in `selfhost/parser/ast.ayu` and both tree printers.
3. **First lowering: to today's `std/html`.** An element becomes `html.Element(tag, [...],
   [...])`, `$if` and `$match` become expressions giving an `Array`, `$for` a `map`, and
   holes are converted by type. Nothing in the runtime changes, so the syntax can be
   tried, and measured with models, before stage 1 rendering (web-framework.md 6).
4. Then `html.render`, `Never` as a type, `Option` attributes, and `ayu fmt` for markup.
5. Later: static parts and holes kept apart (stage 1), typed attributes per element, and
   the content rules (`li` only in a list).

## 7. Still open

- **What the editor must do for markup** (`ayu lsp` is *(later)*, §12.6): a label after a
  closing `}` naming what it closes (as Dart's closing labels), text and code in different
  colors (semantic tokens), opening and closing tags renamed together (linked editing),
  folding, and the type of a hole on hover. Reviews on GitHub have none of this, so the
  plain text must stay readable too.
- A lint warning for text that looks like a forgotten hole (`{name}`), with the fix
  `${name}`.
- From the trial's agents: an index in `$for`; `key` for items without an id (strings);
  `$if` without `else` and `None => {}` shown in the documentation.
- Whether a `$for` without `key` is an error in an app and allowed on a static page,
  where nothing is kept between renders.
- Comments inside markup: `<!-- -->` dropped from the output, or none.
- How `ayu fmt` breaks long elements and attributes.
- Events that carry data (`oninput=${Typed}` needs a constructor used as a function,
  which §10.4 lists as not yet built).
