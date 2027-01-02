<!-- Made by `ayu docs` from src/std/html; edit the `///` comments there. -->

# std/html

**Runs only in a browser:** what starts an app needs `Dom`, which only a page has.

std/html: what a page shows, as values (SPEC §10.4).

```ayu fragment
import "std/html"

fn view(n: Int) -> html.Html[Int] =
  <button onclick=${n + 1}>${n}</button>
```

An element says what each of its events gives: `onclick=${n + 1}` gives
`n + 1`. In an app that is its next value: std/browser draws the page of
an app, and draws it again of what an event gave. `render` writes a page as
HTML text, which needs no browser.

## Types

### Html

```ayu fragment
pub enum Html[M] {
  Element(String, Array[Attr[M]], Array[Html[M]])
  Text(String)
}
```

What a page shows: an element, with its tag, attributes and children, or
text. `M` is what its events give. Text is escaped wherever it is
written, so a value never becomes markup.

### Attr

```ayu fragment
pub enum Attr[M] {
  // An attribute or property, such as `class` or `value`.
  Prop(String, String)
  // An event, and what it gives.
  On(String, M)
  // An `input` event: what it gives is made from the input's value.
  OnInput(fn(String) -> M)
  // A checkbox's (or a radio button's) `change`: what it gives is made
  // from whether it is now checked.
  OnCheck(fn(Bool) -> M)
  // A key pressed in the element: the key as the browser names it
  // (`"Enter"`, `"Escape"`, `"a"`), and what it gives.
  OnKey(String, M)
  // An event that says more than that it happened (`"keydown:event"`): what
  // it gives is made from what ayu.js says of it, as text.
  OnEvent(String, fn(String) -> M)
  // A file input's `change`: each file picked gives what is made of it,
  // in order (`<input type="file" ayu:onfile=${f}>`).
  OnFile(fn(File) -> M)
  // A form's `submit`: what it gives is made from what its inputs hold, as
  // the page writes it (see `form_of`).
  OnForm(fn(String) -> M)
  // An event whose value a function works out, as in markup's
  // `onclick=${t.without(id)}`: worked out when the event happens, not for
  // each element as the page is drawn.
  Late(String, fn() -> M)
  // An event whose markup uses `Dom` (it calls `browser.fetch`, say), so it
  // is run when the event happens, not when the page is drawn: the event,
  // the key it waits for (`""`, any), and what makes the next value from what
  // the event says (an input's text, `"true"` for a checked box, a form).
  Do(String, String, fn(String) -> M with Dom)
  // What tells this element apart from the others in its list, so that the
  // page keeps it when the list changes order: `$for t in xs key t.id`.
  Key(String)
}
```

An element's attribute (`Prop`), or what one of its events gives
(`On`, `Late`, `OnInput`, `OnCheck`, `OnKey`, `OnFile`, `OnForm`), or its `Key` in a list.

### File

```ayu fragment
pub struct File derives Eq, Show {
  name: String
  mime: String
  bytes: Bytes
}
```

A file the user picked: its name, its type as the browser says it
(`"text/csv"`, or `""` when it does not know), and its bytes, as they are.

### Pressed

```ayu fragment
pub struct Pressed[M] {
  key: String
  msg: M
}
```

A key and what it gives, for markup's `onkeydown`:
`<input onkeydown=${html.key("Enter", self.add())} />`. An element may have an
`onkeydown` for each key.

### KeyEvent

```ayu fragment
pub struct KeyEvent derives Eq {
  key: String
  ctrl: Bool
  shift: Bool
  alt: Bool
  meta: Bool
  repeat: Bool
}
```

A key pressed or let go, as markup's `onkeydown=${fn(e) { ... }}` and
`onkeyup` get it: `key` as the browser names it (`"Enter"`, `"a"`,
`"ArrowDown"`), and what was held with it. `meta` is the Mac's Command;
`repeat` says that the key is being held down.

### PointerEvent

```ayu fragment
pub struct PointerEvent derives Eq {
  x: Int
  y: Int
  pressed: Bool
  ctrl: Bool
  shift: Bool
  alt: Bool
  meta: Bool
}
```

Where a mouse, a finger or a pen is, as markup's `onpointerdown`,
`onpointermove` and `onpointerup` get it: `x` and `y` in CSS pixels from
the top left of the element that has the event, `pressed` whether a
button or a finger is down, and the keys held.

### Problem

```ayu fragment
pub enum Problem derives Eq {
  // Nothing was given, and the type needs something.
  Missing
  // An `Int`, or a number, is asked for, and the text is not one.
  NotWhole
  NotNumber
  // Not one of the names of an enum.
  NotChoice
  // Why the field's own type does not read the text.
  Refused(String)
  // The form has no input of the field's name: a mistake in the page.
  NoInput
  // The form has an input of this name, and the type no field: a mistake in
  // the page.
  NoField
}
```

Why a field of a form does not hold what its type asks (`FormError`). It
shows as a sentence for a developer; a page says it in its own words:

```ayu fragment
match e.at("age") {
  Some(html.Missing) => "Please give your age"
  Some(_) => "Your age is a number, such as 42"
  None => ""
}
```

### FormError

```ayu fragment
pub struct FormError derives Eq, Show {
  fields: Array[(String, Problem)]
}
```

The fields of a form that do not hold what its type asks, in the order of
the type's fields, each with why. What was typed is not in it.

### Nodes

```ayu fragment
pub trait Nodes[M] {
  fn to_nodes(self) -> Array[Html[M]]
}
```

What a `${...}` in content may hold: text, a number, an element, or an
array of elements.

### MaybeText

```ayu fragment
pub trait MaybeText {
  fn to_text(self) -> Option[String]
}
```

The text a `${...}` in content is, when it is one text: what a derived
page draws as a text node of a shape.

### AttrValue

```ayu fragment
pub trait AttrValue {
  fn attr_text(self) -> Option[String]
}
```

What an attribute's `${...}` may hold: text; a `Bool`, present when true;
or an `Option[String]`, absent when `None`.

### InputValue

```ayu fragment
pub trait InputValue {
  fn input_text(self) -> Option[String]
}
```

What the `value` of an element without a `name` may hold: what any
attribute may, or personal data. A form writes the value of an element
with a `name` into the URL, so there it is an `AttrValue`.

### Typed

```ayu fragment
pub trait Typed {
  fn of_text(text: String) -> Self
}
```

What the function of an `oninput` may take: the input's text, or the
text as personal data from the start.

### Page

```ayu fragment
pub struct Page[S] { whole: S, mark: fn() with Dom }
```

Which page is told, where a part calls what the page gave it
(`<Edit onsaved=${fn(o) { saved(o) }} />`): one for each time a part is
placed. (Made by the compiler, as `tell` and `placed_told` are used.)

### Css

```ayu fragment
pub opaque struct Css { text: String }
```

The style sheet of a component: what the function `style` beside its
`view` gives, written as `<style>`:

```ayu fragment
impl Card {
  pub fn view(self) -> html.Html[Card] =
    <section style="--accent: ${color}"><p>${title}</p></section>

  pub fn style() -> html.Css =
    <style>
      p { color: var(--accent) }
    </style>
}
```

`ayu build --target web` puts it in the page's `page.css`, once, and it holds
for what `Card` draws: neither around it nor in the components it shows. It
is ordinary CSS, the same for each `Card`; a value goes in as a CSS variable.

### Head

```ayu fragment
pub opaque struct Head {}
```

What a page has in its `<head>`: what the function `head` beside the page's
`main` gives, written as `<head>`:

```ayu fragment
fn head() -> html.Head =
  <head>
    <title>Rods</title>
    <link rel="icon" href="./favicon.svg" />
    <script src="./theme.js"></script>
  </head>
```

`ayu build --target web` writes it in `index.html`, so it is there before the
module has come: a script in it runs before the page is drawn. It holds
`<title>`, `<link>`, `<meta>` and `<script src>`, written out, with no `${...}`.

### KeyValue

```ayu fragment
pub trait KeyValue {
  fn key_text(self) -> String
}
```

What a `$for`'s `key` may be: text or an `Int`.

### Asked

```ayu fragment
pub struct Asked[S] {
  what: Want
  // What a newer one of the same name stands in for: a GET's place and
  // endpoint, a debounced operation's place and name, or `""`.
  name: String
  // The next value, from the value there is when the answer comes; `None`
  // when that place has gone.
  answer: fn(S, Reply) -> Option[S] with Dom
  // Whether the place that asked is still there: a GET whose place has gone
  // is cancelled.
  here: fn(S) -> Bool
}
```

What an event asked of the page's server, not sent yet: std/browser's
`fetch` makes one, and sends it once the event is over. (Made and read by
std/browser and by what the compiler writes.)

### Want

```ayu fragment
pub enum Want {
  // A request to the page's server: its method, its address and its body.
  Send(String, String, Option[String])
  // A job (`run`), by its number. It gives what hands over its result
  // (`dom_park`), whose type only `answer` knows.
  Job(Int, fn() -> (fn() with Dom) with Net, Spawn, Clock)
  // So many milliseconds.
  Wait(Int)
  // A text put on the clipboard (`write_text`); its answer's status is 1, or
  // 0 where the browser refused.
  Copy(String)
  // Nothing: what a part told the page that holds it (`tell`), and which
  // page. It is done as soon as the part's own next value is in that page's.
  Told(fn() with Dom, fn() with Dom)
}
```

What an `Asked` waits for. (Made by std/browser.)

### Reply

```ayu fragment
pub enum Reply {
  // A request's answer: its status, its body, and whether that is bytes as
  // they are (not JSON).
  Came(Int, Bytes, Bool)
  // A job that ended: hands over its result.
  Ran(fn() with Dom)
  // The time is over.
  Rang
}
```

What comes back for an `Asked`. (Made by std/browser.)

## Traits implemented

- `impl Show for Problem`
- `impl[M] MaybeText for Html[M]`
- `impl[M] MaybeText for Array[Html[M]]`
- `impl MaybeText for String`
- `impl MaybeText for Int`
- `impl MaybeText for PII[String]`
- `impl[M] Nodes[M] for PII[String]`
- `impl[M] Nodes[M] for Html[M]`
- `impl[M] Nodes[M] for Array[Html[M]]`
- `impl[M] Nodes[M] for String`
- `impl[M] Nodes[M] for Int`
- `impl AttrValue for String`
- `impl AttrValue for Bool`
- `impl AttrValue for Option[String]`
- `impl AttrValue for Int`
- `impl InputValue for String`
- `impl InputValue for Bool`
- `impl InputValue for Option[String]`
- `impl InputValue for Int`
- `impl InputValue for PII[String]`
- `impl Typed for String`
- `impl Typed for PII[String]`
- `impl KeyValue for String`
- `impl KeyValue for Int`

## Functions

### link

```ayu fragment
fn html.link[M](path: String, children: Array[html.Html[M]]) -> html.Html[M]
```

A link to `path`, a path of the page's own server, that in an app that
hears its address (`url`) changes the address without loading a page,
and that the app then hears. It is an `<a href>`, so it can be opened in
a new tab and its address read and copied; a click with a key held (to
open it elsewhere) is left to the browser. Only a link made by `link` is
taken over: an `<a href>` written in markup loads the page as it always
does.

### el

```ayu fragment
fn html.el[M](tag: String, attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

The element `tag` (`el("section", [], kids)`), for a tag that has no
function of its own.

### text

```ayu fragment
fn html.text[M](s: String) -> html.Html[M]
```

Text, shown as it is: `<` is written as `&lt;`, never read as a tag.

### div

```ayu fragment
fn html.div[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<div>` with these attributes and children.

### span

```ayu fragment
fn html.span[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<span>` with these attributes and children.

### p

```ayu fragment
fn html.p[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<p>` with these attributes and children.

### h1

```ayu fragment
fn html.h1[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<h1>` with these attributes and children.

### h2

```ayu fragment
fn html.h2[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<h2>` with these attributes and children.

### ul

```ayu fragment
fn html.ul[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<ul>` with these attributes and children.

### li

```ayu fragment
fn html.li[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<li>` with these attributes and children.

### button

```ayu fragment
fn html.button[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<button>` with these attributes and children.

### label

```ayu fragment
fn html.label[M](attrs: Array[html.Attr[M]], children: Array[html.Html[M]]) -> html.Html[M]
```

A `<label>` with these attributes and children.

### input

```ayu fragment
fn html.input[M](attrs: Array[html.Attr[M]]) -> html.Html[M]
```

An `<input>`, which has no children.

### attr

```ayu fragment
fn html.attr[M](name: String, value: String) -> html.Attr[M]
```

The attribute `name` with `value` (`attr("type", "email")`). The value
is escaped when written. An address that says to run something
(`javascript:`) is refused, as `address_of` says: the attribute is then
`data-ayu-refused`, with the name of the one left out (`"href:"`). So are
an `on...` (`onclick`), whose text a browser runs (`on` says what an
event gives), and `srcdoc`, whose text is a page (markup takes it, sandboxed).

### class

```ayu fragment
fn html.class[M](name: String) -> html.Attr[M]
```

The `class` attribute: one class name, or several separated by spaces.

### id

```ayu fragment
fn html.id[M](name: String) -> html.Attr[M]
```

The `id` attribute.

### value

```ayu fragment
fn html.value[M](v: String) -> html.Attr[M]
```

The `value` attribute, an input's text.

### placeholder

```ayu fragment
fn html.placeholder[M](v: String) -> html.Attr[M]
```

The `placeholder` attribute: what an empty input shows.

### on

```ayu fragment
fn html.on[M](event: String, msg: M) -> html.Attr[M]
```

What the element gives on the event `event` (`"click"`,
`"submit"`).

### on_click

```ayu fragment
fn html.on_click[M](msg: M) -> html.Attr[M]
```

What the element gives when it is clicked.

### on_input

```ayu fragment
fn html.on_input[M](make: fn(String) -> M) -> html.Attr[M]
```

What the input gives each time its text changes, made from the
new text; of a `<select>`, the value chosen. In markup, `oninput`:

```ayu
import "std/html"

struct Search derives With { size: String }

impl Search {
  fn view(self) -> html.Html[Search] =
    <select aria-label="Size" oninput=${fn(s) { with(size: s) }}>
      $for s in ["S", "M", "L"] {
        <option value=${s} selected=${s == size}>${s}</option>
      }
    </select>
}
```

### on_check

```ayu fragment
fn html.on_check[M](make: fn(Bool) -> M) -> html.Attr[M]
```

A checkbox's change: `html.on_check(f)` gives `f(true)` when it is
checked and `f(false)` when it is not: markup's `ayu:oncheck=${f}`.

### on_file

```ayu fragment
fn html.on_file[M](make: fn(html.File) -> M) -> html.Attr[M]
```

What is made of each file picked in a file input, in order: markup's
`ayu:onfile=${f}`.

### on_key

```ayu fragment
fn html.on_key[M](key: String, msg: M) -> html.Attr[M]
```

A key pressed in the element: `html.on_key("Enter", m)` gives `m`. `key` is the
key's name as the browser gives it (`KeyboardEvent.key`). An element may
have one for each key.

### key

```ayu fragment
fn html.key[M](key: String, msg: M) -> html.Pressed[M]
```

`key` (as the browser names it) pressed in the element gives `msg`.

### pressed

```ayu fragment
fn html.pressed[M](p: html.Pressed[M], key: String) -> Option[M]
```

What `p` gives, if `key` is its key.

### on_keydown

```ayu fragment
fn html.on_keydown[M](p: html.Pressed[M]) -> html.Attr[M]
```

What markup's `onkeydown=${p}` is read into: `on_key` of what `p` says.

### key_event

```ayu fragment
fn html.key_event(said: String) -> html.KeyEvent
```

`said`, which ayu.js says of a key, as a `KeyEvent`: the letters of what
was held (`c`, `s`, `a`, `m`, and `r` for a repeat), a line end, the key.

### pointer_event

```ayu fragment
fn html.pointer_event(said: String) -> html.PointerEvent
```

`said`, which ayu.js says of a pointer, as a `PointerEvent`: the letters
of what was held (`p` for pressed), a line end, `x`, a space, `y`.

### on_key_event

```ayu fragment
fn html.on_key_event[M](event: String, make: fn(html.KeyEvent) -> M) -> html.Attr[M]
```

What markup's `onkeydown=${fn(e) { ... }}` is read into.

### on_pointer_event

```ayu fragment
fn html.on_pointer_event[M](event: String, make: fn(html.PointerEvent) -> M) -> html.Attr[M]
```

What markup's `onpointermove=${fn(e) { ... }}` is read into.

### FormError.at

```ayu fragment
fn html.FormError.at(self: html.FormError, name: String) -> Option[html.Problem]
```

What is wrong with the field `name`, if anything.

### FormError.first

```ayu fragment
fn html.FormError.first(self: html.FormError) -> String
```

The name of the first field with something wrong, to put the focus on
(`browser.focus(e.first())`, where an input's `id` is its name).

### on_form

```ayu fragment
fn html.on_form[M, T: json.FromJson](make: fn(Result[T, html.FormError]) -> M) -> html.Attr[M]
```

A form's `submit`: `make` gets what its inputs hold, read as the type it
takes, or which fields do not hold what the type asks. Markup's
`ayu:onform=${Sent}`:

```ayu fragment
struct NewUser derives Json { name: String, age: Int }
enum Msg { Sent(Result[NewUser, html.FormError]) }

<form ayu:onform=${Sent}>
  <input name="name" aria-label="Name" />
  <input name="age" aria-label="Age" />
  <button>Add</button>
</form>
```

An input is read as the field of its `name`: text as it is, a number
without the spaces around it, a checkbox as whether it is checked (or, for
an array, the `value`s of those checked), and an `Option` as `None` when it
is empty. An empty text is a `String`, so whether one may be empty is for
`update` to say. `address.city` is the field `city` of the field `address`.
The browser does not send the form. Files are `on_file`'s.

### form_of

```ayu fragment
fn html.form_of[T: json.FromJson](sent: String) -> Result[T, html.FormError]
```

What a form holds, read as a `T` (see `on_form`). `sent` is what the page
says of it: a JSON array of each input's name with its value, or with
`null` where it gives none (an unchecked box), as
`[["name", "Ada"], ["news", null]]`.

### typed

```ayu fragment
fn html.typed[T: html.Typed](text: String) -> T
```

An input's text, as what its `oninput` takes.

### on_typed

```ayu fragment
fn html.on_typed[M, T: html.Typed](make: fn(T) -> M) -> html.Attr[M]
```

What markup's `oninput=${make}` is read into.

### typed_by

```ayu fragment
fn html.typed_by[M, T: html.Typed](make: fn(T) -> M) -> html.Attr[M]
```

`on_typed`, of a function already checked.

### placed

```ayu fragment
fn html.placed[S, C](whole: S, page: html.Html[C], set: fn(S, C) -> S) -> html.Html[S]
```

The page of a part in the page of what holds it, which `set` gives with
the part's new value in it.

### placed_at

```ayu fragment
fn html.placed_at[S, C](whole: S, page: html.Html[C], get: fn(S) -> Option[C], set: fn(S, C) -> S, at: String) -> html.Html[S]
```

`placed`, where `get` finds the part again when an answer to what its
events asked comes, at the place named `at` (see `Asked`).

### page_of

```ayu fragment
fn html.page_of[S](whole: S) -> html.Page[S]
```

The page whose value is `whole`.

### tell

```ayu fragment
fn html.tell[S](p: html.Page[S], op: fn(S) -> S with Dom) with Dom
```

Needs `Dom`.

Has `p`'s value be what `op` gives of it, once the part's own next value
is in it.

### placed_told

```ayu fragment
fn html.placed_told[S, C](p: html.Page[S], page: html.Html[C], get: fn(S) -> Option[C], set: fn(S, C) -> S, at: String) -> html.Html[S]
```

`placed_at`, where the part may tell the page `p` something.

### content

```ayu fragment
fn html.content[S, C](p: html.Page[S], now: C, nodes: Array[html.Html[S]]) -> Array[html.Html[C]]
```

`nodes`, markup of the page `p`, as what the part `now` shows in its own
(`<Card>...</Card>`): an event of it leaves the part as it is, and has the
page be what it gives. (Written by the compiler, as those below.)

### content_one

```ayu fragment
fn html.content_one[S, C](p: html.Page[S], now: C, nodes: Array[html.Html[S]]) -> html.Html[C]
```

`content`, of one.

### still

```ayu fragment
fn html.still[S, C](now: C, nodes: Array[html.Html[S]]) -> Array[html.Html[C]]
```

`content`, where it is only drawn.

### still_one

```ayu fragment
fn html.still_one[S, C](now: C, nodes: Array[html.Html[S]]) -> html.Html[C]
```

`still`, of one.

### held

```ayu fragment
fn html.held[M](h: html.Html[M]) -> Array[html.Html[M]]
```

What an element holds, and nothing for a text.

### unit

```ayu fragment
fn html.unit[C](page: html.Html[C]) -> html.Html[()]
```

A part's page in one that hears nothing.

### first_of

```ayu fragment
fn html.first_of[C](nodes: Array[html.Html[C]]) -> html.Html[C]
```

The first of `nodes`, an empty text where there is none.

### if_key

```ayu fragment
fn html.if_key[C, K: html.KeyValue + Eq](x: Option[C], key: fn(C) -> K, k: K) -> Option[C]
```

`x`, where its key is `k`. (Used by the compiler, for a part's `key`.)

### typed_in

```ayu fragment
fn html.typed_in[A, S, T: html.Typed](make: fn(T) -> A, whole: fn(A) -> S) -> html.Attr[S]
```

`on_typed`, where `whole` puts what `make` gives in the page's value.

### do_typed

```ayu fragment
fn html.do_typed[M, T: html.Typed](make: fn(T) -> M with Dom) -> html.Attr[M]
```

`oninput=${f}` where `f` needs `Dom`: it runs when the input changes.
(Written by the compiler.)

### do_check

```ayu fragment
fn html.do_check[M](make: fn(Bool) -> M with Dom) -> html.Attr[M]
```

`ayu:oncheck=${f}` where `f` needs `Dom`. (Written by the compiler.)

### do_form

```ayu fragment
fn html.do_form[M, T: json.FromJson](make: fn(Result[T, html.FormError]) -> M with Dom) -> html.Attr[M]
```

`ayu:onform=${f}` where `f` needs `Dom`. (Written by the compiler.)

### do_file

```ayu fragment
fn html.do_file[M](make: fn(html.File) -> M with Dom) -> html.Attr[M]
```

`ayu:onfile=${f}` where `f` needs `Dom`. (Written by the compiler.)

### do_key_event

```ayu fragment
fn html.do_key_event[M](event: String, make: fn(html.KeyEvent) -> M with Dom) -> html.Attr[M]
```

`on_key_event`, of an operation that may ask the server.

### do_pointer_event

```ayu fragment
fn html.do_pointer_event[M](event: String, make: fn(html.PointerEvent) -> M with Dom) -> html.Attr[M]
```

`on_pointer_event`, of an operation that may ask the server.

### of_file

```ayu fragment
fn html.of_file[M](said: String, make: fn(html.File) -> M with Dom) -> M with Dom
```

Needs `Dom`.

What `make` gives for the file picked, whose bytes the page's host holds:
`said` is how many, its type and its name, a line each (the name last, as
it may hold anything). (Called by std/browser.)

### form_text

```ayu fragment
fn html.form_text[T: PIIFree](x: T) -> T
```

A hole in a `<textarea>` or an `<option>`, whose text a form writes into
the URL: it holds no personal data.

### nodes

```ayu fragment
fn html.nodes[M, H: html.Nodes[M]](x: H) -> Array[html.Html[M]]
```

A hole in content.

### text_of

```ayu fragment
fn html.text_of[H: html.MaybeText](x: H) -> Option[String]
```

A hole in content, as text when it is one.

### attr_of

```ayu fragment
fn html.attr_of[M, V: html.AttrValue](name: String, v: V) -> Option[html.Attr[M]]
```

An attribute whose value is a hole: absent for `false` and `None`.

### address_of

```ayu fragment
fn html.address_of[M, V: html.AttrValue](name: String, v: V) -> Option[html.Attr[M]]
```

An attribute that holds an address (`href`, `src`, `action`, ...), whose
value is a hole or has one. It is written only when it goes
where a page's address may: a path, or `http:`, `https:`, `mailto:` or
`tel:` (and for `src`, a picture's `data:image/` or a `blob:`). With any
other scheme the attribute is absent, as a `javascript:` address runs as
the page's own code.

### value_of

```ayu fragment
fn html.value_of[M, V: html.InputValue](v: V) -> Option[html.Attr[M]]
```

The `value` of an element without a `name`, when it is a hole.

### css

```ayu fragment
fn html.css(text: String) -> html.Css
```

What `<style>` in a component's `style` becomes.

### head

```ayu fragment
fn html.head() -> html.Head
```

What `<head>` in a page's `head` becomes.

### element

```ayu fragment
fn html.element[M](tag: String, attrs: Array[Option[html.Attr[M]]], parts: Array[Array[html.Html[M]]]) -> html.Html[M]
```

An element, from its attributes (`None` for one that is absent) and the
parts of its content.

### children

```ayu fragment
fn html.children[M](parts: Array[Array[html.Html[M]]]) -> Array[html.Html[M]]
```

The parts of a body, one after another.

### places

```ayu fragment
fn html.places[M](parts: Array[Array[html.Html[M]]]) -> Array[html.Html[M]]
```

What is between a part's tags, one after another. One that is not there
now (`$if`) keeps its place with an empty text, so that those after it are
not taken for others.

### each

```ayu fragment
fn html.each[T, M](xs: Array[T], body: fn(T) -> Array[html.Html[M]]) -> Array[html.Html[M]]
```

`$for x in xs { ... }`: the body for each element, one after another.

### row_at

```ayu fragment
fn html.row_at[T, K: html.KeyValue + Eq](xs: Array[T], key: fn(T) -> K, k: K) -> Option[T]
```

The element of `xs` whose key is `k`, for a part in a `$for`'s body: none
where two have it, as either might be meant. (Called by what the compiler
writes.)

### row_put

```ayu fragment
fn html.row_put[T, K: html.KeyValue + Eq](xs: Array[T], key: fn(T) -> K, k: K, put: fn(T) -> T) -> Array[T]
```

`xs` with what `put` makes of the element whose key is `k` in its place,
or as it is where `row_at` finds none. (Called by what the compiler
writes.)

### row_place

```ayu fragment
fn html.row_place[T, K: html.KeyValue + Eq](xs: Array[T], key: fn(T) -> K, k: K) -> Option[Int]
```

Where the one element of `xs` whose key is `k` is.

### key_text_of

```ayu fragment
fn html.key_text_of[K: html.KeyValue](k: K) -> String
```

A key as text. (Called by what the compiler writes.)

### keyed

```ayu fragment
fn html.keyed[M, K: html.KeyValue](k: K, nodes: Array[html.Html[M]]) -> Array[html.Html[M]]
```

`$for x in xs key k { ... }`: the body for one element, its elements keyed
by `k` (and, after the first, by their place in the body as well).

### Html.map

```ayu fragment
fn html.Html.map[M, N](self: html.Html[M], f: fn(M) -> N) -> html.Html[N]
```

The same page, whose events give what `f` makes of what they gave. What its
events ask of the server is not sent: `f` gives no way back for the
answer (a part placed by its field has one, `placed`).

### asked_in

```ayu fragment
fn html.asked_in[S, C](a: html.Asked[C], get: fn(S) -> Option[C], set: fn(S, C) -> S, at: String) -> html.Asked[S]
```

`a`, from a part to the value that holds it: `get` finds the part in it
when the answer comes, and `set` puts the part's next value back; `at`
names the place.

### asking_apart

```ayu fragment
fn html.asking_apart[R, M, N](make: fn() -> R with Dom, lift: fn(Array[html.Asked[M]]) -> Array[html.Asked[N]]) -> R with Dom
```

Needs `Dom`.

Runs `make` with what it asks of the server kept apart from what was
asked before (a part's `Asked[M]`, not its holder's `Asked[N]`), and puts
back what `lift` makes of it.

### asked_on

```ayu fragment
fn html.asked_on[S, C](whole: S, make: fn() -> C with Dom, get: fn(S) -> Option[C], set: fn(S, C) -> S, at: String) -> C with Dom
```

Needs `Dom`.

`make`, which asks the server, gives the field of `whole` that `get` and
`set` read and write, named `at`: what it asks comes back there. (Written
by the compiler for `x.with_f(x.f.load())`.)

### render

```ayu fragment
fn html.render[M](h: html.Html[M]) -> String
```

`h` as HTML text: text and attribute values escaped, events left out, and
elements that have no content written without a closing tag. A page whose
root is `<html>` starts with `<!DOCTYPE html>`. The CSS in a `<style>` is
written as it is, as a browser reads it, with `</` as `<\/`, so that no value
in it ends the element.
