<!-- Made by `ayu docs` from src/std/html; edit the `///` comments there. -->

# std/html

std/html: web pages in the style of Elm (SPEC §10.4).

```ayu fragment
import "std/html"

pub fn main() -> html.App[Model, Msg] with Dom = html.app(init(), update, view)
```

A page is a state, a function `update` that makes the next state from the
state and a message, and a function `view` that describes the page for a
state as `Html`. Both are pure (their types say so): only this package
draws, and it calls them. Elements report events as messages: `on_click(Inc)`
sends `Inc` to `update`, and `on_input(Typed)` sends `Typed(text)`.

`update` may also return commands, what is to happen besides drawing:
`html.after(ms, msg)`, a timer; `html.to_js(value)`, a value for the page's
JavaScript. `html.program(init, update, view)` makes such an app.

The page keeps the `App` that `main` returns and gives it back with each
event, through `ayu_dispatch`, which the compiler adds for `main`'s types.
Each time the state changes, the new `Html` is drawn and the browser's
document is updated to match it, changing only what differs.

## Types

### Html

```ayu fragment
pub enum Html[M] {
  Element(String, Array[Attr[M]], Array[Html[M]])
  Text(String)
}
```

What a page shows: an element, with its tag, attributes and children, or
text. `M` is the message its events send. Text is escaped wherever it is
written, so a value never becomes markup.

### Attr

```ayu fragment
pub enum Attr[M] {
  // An attribute or property, such as `class` or `value`.
  Prop(String, String)
  // An event that sends a message.
  On(String, M)
  // An `input` event, whose message is made from the input's value.
  OnInput(fn(String) -> M)
  // A checkbox's (or a radio button's) `change`, whose message is made
  // from whether it is now checked.
  OnCheck(fn(Bool) -> M)
  // A key pressed in the element: the key as the browser names it
  // (`"Enter"`, `"Escape"`, `"a"`), and the message it sends.
  OnKey(String, M)
  // A file input's `change`: each file picked sends the message made of it,
  // in order (`<input type="file" onfile=${Picked}>`).
  OnFile(fn(File) -> M)
  // What tells this element apart from the others in its list, so that the
  // page keeps it when the list changes order: `$for t in xs key t.id`.
  Key(String)
}
```

An element's attribute (`Prop`), or what one of its events sends
(`On`, `OnInput`, `OnCheck`, `OnKey`, `OnFile`), or its `Key` in a list.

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

### App

```ayu fragment
pub struct App[S, M] {
  state: S
  page: Html[M]
  update: fn(S, M) -> (S, Array[Cmd[M]])
  view: fn(S) -> Html[M]
  // A message from what the JavaScript sent, as JSON text, or why not.
  from_js: fn(String) -> Result[M, String]
  // What the app waits for, a timer or an answer, each with its number and
  // what makes the message from what comes back. A number is never used
  // again, and an entry goes once it is answered.
  waiting: Array[(Int, fn(String, Option[Bytes]) -> M)]
  // The number of the next thing waited for.
  next_id: Int
  // What the app listens to in a state, and what it listens to now.
  listens_to: fn(S) -> Array[Sub[M]]
  listening: Array[Sub[M]]
  // How the state is written out and read back across a reload, for an app
  // that keeps it (`keep_on_reload`).
  keeper: Option[Keeper[S]]
}
```

An app that runs in the browser: its state `S`, what it shows of it, and
how a message `M` changes it. `program` makes one; it is what `main`
returns with `Dom`.

### Keeper

```ayu fragment
pub struct Keeper[S] {
  write: fn(S) -> String
  read: fn(String) -> Option[S]
}
```

A state written as JSON, and read back if it still reads.

### Cmd

```ayu fragment
pub opaque enum Cmd[M]
```

What `update` asks for besides the next state: a command (SPEC §10.4,
"Commands"). `update` stays pure: it returns commands as values, and this
package carries them out once the page is drawn. Only this package makes
one, through `after`, `to_js`, `call` and `download`, so what an app can ask for is
what they offer. Commands compare and show, so a test of `update` checks
them as values: `assert_eq(cmds, [html.after(3000, Hide)])`.

### Sub

```ayu fragment
pub opaque enum Sub[M]
```

What an app listens to while it is in a state: a subscription (SPEC
§10.4, "Subscriptions"). The app's `subs` method gives the function that
says, for each state, what it
listens to; once the state changes, what is no longer said stops and what
is new starts, so nothing goes on that the state does not ask for. Two
that hear the same thing (`every(1000, A)` and `every(1000, B)`) are one:
the first said.

### Screen

```ayu fragment
pub struct Screen {
  html: String
  steps: Array[String]
}
```

A page an app reaches (`screens`): its HTML, and what a person does from
the start to reach it, as `click button "add"` or `type "milk" into input
"What needs doing?"`.

### Pressed

```ayu fragment
pub struct Pressed[M] {
  key: String
  msg: M
}
```

A key and the message it sends, for markup's `onkeydown`:
`<input onkeydown=${html.key("Enter", Add)} />`. An element may have an
`onkeydown` for each key.

### Nodes

```ayu fragment
pub trait Nodes[M] {
  fn to_nodes(self) -> Array[Html[M]]
}
```

What a `${...}` in content may hold: text, a number, an element, or an
array of elements.

### AttrValue

```ayu fragment
pub trait AttrValue {
  fn attr_text(self) -> Option[String]
}
```

What an attribute's `${...}` may hold: text; a `Bool`, present when true;
or an `Option[String]`, absent when `None`.

### KeyValue

```ayu fragment
pub trait KeyValue {
  fn key_text(self) -> String
}
```

What a `$for`'s `key` may be: text or an `Int`.

## Traits implemented

- `impl[M: Eq] Eq for Cmd[M]`
- `impl[M: Show] Show for Cmd[M]`
- `impl[M: Eq] Eq for Sub[M]`
- `impl[M: Show] Show for Sub[M]`
- `impl[M] Nodes[M] for Html[M]`
- `impl[M] Nodes[M] for Array[Html[M]]`
- `impl[M] Nodes[M] for String`
- `impl[M] Nodes[M] for Int`
- `impl AttrValue for String`
- `impl AttrValue for Bool`
- `impl AttrValue for Option[String]`
- `impl AttrValue for Int`
- `impl KeyValue for String`
- `impl KeyValue for Int`

## Functions

### after

```ayu fragment
fn html.after[M](ms: Int, msg: M) -> html.Cmd[M] requires ms >= 0
```

Requires `ms >= 0`.

A command that sends `msg` to `update` once `ms` milliseconds have passed.

### to_js

```ayu fragment
fn html.to_js[M, Out: json.ToJson](value: Out) -> html.Cmd[M]
```

A command that hands `value` to the page's JavaScript, as JSON: its
`onEmit` gets it (SPEC §10.4, "An app and the page's JavaScript").

### download

```ayu fragment
fn html.download[M](name: String, mime: String, bytes: Bytes) -> html.Cmd[M]
```

A command that hands the browser `bytes` to save as a file named `name`,
of type `mime` (`"text/csv"`): a file the page made, such as a report.
The bytes go to the browser as they are, without text or base64.

### call

```ayu fragment
fn html.call[M, Req: http.Asked, Res: json.FromJson](endpoint: http.Endpoint[Req, Res], req: Req, reply: fn(Result[Res, http.Error]) -> M) -> html.Cmd[M]
```

A command that calls `endpoint` of the page's own server with `req`
(SPEC §10.6), and sends what `reply` makes of the answer: `Ok` with what
came back, or `Err` with why not. The network failing is status 0.

```ayu fragment
Add => (m, [html.call(api.add_todo(), http.Body(NewTodo { text: m.draft }), Added)])
```

An endpoint that answers `Bytes` (a file, a picture) sends them as they
are, and they come as they are: no JSON, no base64.

### every

```ayu fragment
fn html.every[M](ms: Int, msg: M) -> html.Sub[M] requires ms > 0
```

Requires `ms > 0`.

`msg` every `ms` milliseconds, for as long as the state says so.

### page_key

```ayu fragment
fn html.page_key[M](key: String, msg: M) -> html.Sub[M]
```

`msg` when `key` (as the browser names it: "Escape", "ArrowUp", "k") is
pressed anywhere on the page.

### window_size

```ayu fragment
fn html.window_size[M](resized: fn(Int, Int) -> M) -> html.Sub[M]
```

The message `resized` makes of the window's width and height, in CSS
pixels: once when it starts, so a state can lay out for the window it is
in, and after each change. `html.window_size(Resized)` with a
`Resized(Int, Int)` message.

### events

```ayu fragment
fn html.events[M, Req: http.Asked, Ev: json.FromJson](endpoint: http.Events[Req, Ev], req: Req, got: fn(Ev) -> M) -> html.Sub[M]
```

The message `got` makes of each event that `endpoint` of the page's own
server sends for `req` (server-sent events, SPEC §10.6): the browser
connects when the state starts listening, connects again if the
connection drops, and closes it when the state stops. An event that does
not read as an `Ev` is dropped.

```ayu fragment
fn subs(m: Model) -> Array[html.Sub[Msg]] = [html.events(api.changes(), (), Changed)]
```

### app

```ayu fragment
fn html.app[S, M](state: S, update: fn(S, M) -> S, view: fn(S) -> html.Html[M]) -> html.App[S, M] with Dom
```

Needs `Dom`.

Starts a page with `state`, and shows it.

### program

```ayu fragment
fn html.program[S, M](init: (S, Array[html.Cmd[M]]), update: fn(S, M) -> (S, Array[html.Cmd[M]]), view: fn(S) -> html.Html[M]) -> html.App[S, M] with Dom
```

Needs `Dom`.

Starts a page whose `update` also returns commands, as does `init`, the
first state with what to do once it is shown. What else it does is added
by the app's methods, each returning the app with it: `subs` (what it
listens to) and `js` (what it hears from the page's JavaScript), as in
`html.program(init, update, view).subs(listens)`.

### App.subs

```ayu fragment
fn html.App.subs[S, M](self: html.App[S, M], listens: fn(S) -> Array[html.Sub[M]]) -> html.App[S, M] with Dom
```

Needs `Dom`.

The app, listening in each state to what `listens` says (SPEC §10.4,
"Subscriptions"): `html.every(1000, Tick)`, `html.page_key("Escape", Stop)`.

### App.js

```ayu fragment
fn html.App.js[S, M, In: json.FromJson](self: html.App[S, M], from_js: fn(In) -> M) -> html.App[S, M]
```

The app, also hearing from the page's JavaScript (SPEC §10.4, "An app
and the page's JavaScript") in a type of its own: `In`, what the
JavaScript sends (`app.send(...)`), which `from_js` makes a message. What
does not read as an `In` is refused: `send` throws. What the app has to
say to the JavaScript is a command, `to_js`.

### App.keep_on_reload

```ayu fragment
fn html.App.keep_on_reload[S: json.ToJson + json.FromJson, M](self: html.App[S, M]) -> html.App[S, M]
```

The app, keeping its state when the page reloads under `ayu dev`
(SPEC §10.6): before the reload the state is written as JSON, and after
it the app starts in that state if it still reads as an `S` (the type
may have changed with the code; then it starts as `init` says). A form
stays filled in while the code under it changes. Outside `ayu dev` it
does nothing.

### dispatch

```ayu fragment
fn html.dispatch[S, M](app: html.App[S, M], handler: Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

Handles the event of handler `handler` (counted in the order `show` drew
them): updates the state with its message and shows the new page. Handler
-1 is what the JavaScript sent, -2 what the app waited for: the
number of a timer that ran out, or of a call with `\n`, its status, `\n`
and the body; -3 what it listens to, as `listen` told the host; -4 a state
kept across a reload, and -5 asks for the state to keep. -7 is a call
whose body came as bytes: its number, `\n`, its status, `\n`, and how many
bytes the host holds, which `dom_take` takes.

### state

```ayu fragment
fn html.state[S, M](app: html.App[S, M]) -> S
```

The current state, for tests.

### page

```ayu fragment
fn html.page[S, M](app: html.App[S, M]) -> html.Html[M]
```

The current page, for tests.

### screens

```ayu fragment
fn html.screens[S, M](state: S, update: fn(S, M) -> S, view: fn(S) -> html.Html[M], texts: Array[String], depth: Int) -> Array[html.Screen]
```

The pages an app reaches from `state`, each once, with the shortest way to
it: from each page, every handler on it is used (an `oninput` once for each
of `texts`), up to `depth` steps, without a browser. `update` and `view`
are pure, so this is what the app does, not what a test happened to try
(SPEC §10.8, a prototype).

### screens_cmds

```ayu fragment
fn html.screens_cmds[S, M](init: (S, Array[html.Cmd[M]]), update: fn(S, M) -> (S, Array[html.Cmd[M]]), view: fn(S) -> html.Html[M], subs: Option[fn(S) -> Array[html.Sub[M]]], texts: Array[String], depth: Int) -> Array[html.Screen]
```

`screens` for an app made with `html.program`: from what `init` starts
with, through its pages' handlers and what each state listens to (`subs`,
if the app has them; a timer once). Its commands are left aside, and what the
JavaScript might send is not tried.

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
is escaped when written.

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

The message the element sends on the event `event` (`"click"`,
`"submit"`).

### on_click

```ayu fragment
fn html.on_click[M](msg: M) -> html.Attr[M]
```

The message the element sends when it is clicked.

### on_input

```ayu fragment
fn html.on_input[M](make: fn(String) -> M) -> html.Attr[M]
```

The message the input sends each time its text changes, made from the
new text.

### on_check

```ayu fragment
fn html.on_check[M](make: fn(Bool) -> M) -> html.Attr[M]
```

A checkbox's change: `html.on_check(Toggled)` sends `Toggled(true)` when
it is checked and `Toggled(false)` when it is not.

### on_file

```ayu fragment
fn html.on_file[M](make: fn(html.File) -> M) -> html.Attr[M]
```

The message made of each file picked in a file input, in order: markup's
`onfile=${Picked}`.

### on_key

```ayu fragment
fn html.on_key[M](key: String, msg: M) -> html.Attr[M]
```

A key pressed in the element: `html.on_key("Enter", Add)`. `key` is the
key's name as the browser gives it (`KeyboardEvent.key`). An element may
have one for each key.

### key

```ayu fragment
fn html.key[M](key: String, msg: M) -> html.Pressed[M]
```

`key` (as the browser names it) pressed in the element sends `msg`.

### on_keydown

```ayu fragment
fn html.on_keydown[M](p: html.Pressed[M]) -> html.Attr[M]
```

What markup's `onkeydown=${p}` is read into: `on_key` of what `p` says.

### nodes

```ayu fragment
fn html.nodes[M, H: html.Nodes[M]](x: H) -> Array[html.Html[M]]
```

A hole in content.

### attr_of

```ayu fragment
fn html.attr_of[M, V: html.AttrValue](name: String, v: V) -> Option[html.Attr[M]]
```

An attribute whose value is a hole: absent for `false` and `None`.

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

### each

```ayu fragment
fn html.each[T, M](xs: Array[T], body: fn(T) -> Array[html.Html[M]]) -> Array[html.Html[M]]
```

`$for x in xs { ... }`: the body for each element, one after another.

### keyed

```ayu fragment
fn html.keyed[M, K: html.KeyValue](k: K, nodes: Array[html.Html[M]]) -> Array[html.Html[M]]
```

`$for x in xs key k { ... }`: the body for one element, its elements keyed
by `k` (and, after the first, by their place in the body as well).

### render

```ayu fragment
fn html.render[M](h: html.Html[M]) -> String
```

`h` as HTML text: text and attribute values escaped, events left out, and
elements that have no content written without a closing tag. A page whose
root is `<html>` starts with `<!DOCTYPE html>`.
