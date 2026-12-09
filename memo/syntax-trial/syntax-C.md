# Markup in Ayu: the syntax guide

Markup is an expression in Ayu code, in the shape of HTML. It is checked strictly:

- Every element is closed: `<p>...</p>`, or self-closing: `<input ... />`, `<br />`. Void
  elements (`input`, `img`, `meta`, `link`, `br`, `hr`) are always written self-closing.
  A closing tag must match: `<p>` is closed by `</p>`.
- Tag and attribute names are lowercase HTML: `class`, `for`, `onclick`, `aria-label`.
- A component is an ordinary Ayu function that returns `Html[M]`; it is called inside a
  value hole (below). There are no capitalized component tags.
- In text, `<` and `&` are written `&lt;` and `&amp;`. Also available: `&gt;`, `&quot;`
  and numeric references such as `&#123;`.
- Whitespace that includes a line break at the start or end of a run of text is dropped,
  so indentation does not matter.

## Values

A value goes into markup with `{...}`:

- In text: a `String` (escaped), a number, an `Html[M]`, or an `Array[Html[M]]` (several
  elements).
- As an attribute's value, instead of a quoted string. A quoted string is an Ayu string
  and may interpolate with `${...}`: `href="${l.slug}.html"`.
- An attribute whose value is a `Bool` is present when `true`, absent when `false`
  (`disabled`, `checked`). One whose value is an `Option[String]` is absent when `None`.
- An event attribute (`onclick`, `oninput`, `onsubmit`) takes a message; `oninput` takes a
  constructor that receives the input's text.

## Conditions, lists and matches

Ayu's own `if`, `for` and `match`, written with an `@` directly before the keyword: `@if`, `@for`, `@match`. Each body, between `{` and `}`, is
markup. An empty body `{}` shows nothing.

- `if`: with `else` and `else if` as in Ayu.
- `for pattern in list key expression { ... }`: `key` gives each item's identity (an id).
  Write it whenever the items have one.
- `match`: arms are `Pattern => <element ...>...</element>` or `Pattern => { markup }`.

## Writing literally

- `{` always opens a value. To show a brace, write it as a string value: `{"{"}` and
  `{"}"}`, or put the whole code in a string: `<code>{"fn f() { 1 }"}</code>`.
- `$` is plain text: `$5` shows as written. `${` in markup is an error (a value is
  `{...}`).
- `@` is plain text unless directly followed by `if`, `for` or `match`: `help@x.dev` and
  `@name` show as written. To show `@if` itself, write `&#64;if`.

## Example

```ayu
fn page(m: Model) -> Html[Msg] =
  <main class="todo">
    <h1>Shopping ({m.items.len()})</h1>
    <input value={m.draft} oninput={Typed} placeholder="What next?" />
    <button type="button" onclick={Add} disabled={m.draft == ""}>Add</button>
    @if m.items.is_empty() {
      <p class="empty">Nothing yet.</p>
    } else {
      <ul>
        @for t in m.items key t.id {
          <li class="${if t.done { "done" } else { "" }}">{t.text} {tag_list(t.tags)}</li>
        }
      </ul>
    }
    @match m.error {
      Some(e) => <p role="alert">{e}</p>
      None => {}
    }
    <a href="/help" aria-current={if m.on_help { Some("page") } else { None }}>Help</a>
  </main>

fn tag_list(tags: Array[String]) -> Array[Html[Msg]] = tags.map(fn(t) { <span class="tag">{t}</span> })
```
