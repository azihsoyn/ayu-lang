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
  waiting: Array[(Int, fn(Int, Came) -> M)]
  // The number of the next thing waited for.
  next_id: Int
  // What the app listens to in a state, and what it listens to now.
  listens_to: fn(S) -> Array[Sub[M]]
  listening: Array[Sub[M]]
  // How the state is written out and read back across a reload, for an app
  // that keeps it (`keep_on_reload`).
  keeper: Option[Keeper[S]]
  // The page as parts the compiler derived, when it did.
  derived: Option[Derived[S, M]]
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

### KeyValue

```ayu fragment
pub trait KeyValue {
  fn key_text(self) -> String
}
```

What a `$for`'s `key` may be: text or an `Int`.

### Part

```ayu fragment
pub struct Part[E, M] {
  reads: Int
  // Its number in the template, the last segment of its address ("" for a
  // loop, which has no element of its own).
  site: String
  // Draws the part, as `show` does. `at`: its address so far; `key`, the
  // key of the loop's element it is the body of, or "". It returns what the
  // page keeps (`Kept`), with its loops'.
  create: fn(E, String, String, Memo) -> Memo with Dom
  // Writes what changed between two environments, as operations. `changed`:
  // the bits that may differ; `parent`: the address of the element it is in.
  patch: fn(E, E, Int, String, String, Memo) -> Memo with Dom
  // The message of `event` at the address `segs` (the rest of it, from
  // `at`), with what the event says (an input's value, a key's name).
  message: fn(E, String, Array[String], String, String, Memo) -> Option[M]
  // When the part is an element whose shape does not change (fixed tags,
  // text and attributes that are values, no loops): its shape as HTML with
  // markers for what is worked out, and those values, each after a \u{0},
  // in the markers' order. A loop of such elements sends each as the shape
  // and its values, and ayu.js copies the shape: "" for any other part.
  template: String
  values: fn(E) -> String
}
```

A part of the page, in an environment `E`: the state, and the element of
each loop the part is in, `((state, a), b)`.

### Kept

```ayu fragment
pub struct Kept {
  keys: Array[String]
  at: Map[String, Int]
  looked: Int
}
```

What a keyed loop keeps between messages, by its address: its elements'
keys in order, and, from the second time elements are looked up by key
without the list changing, where each key is (empty until then: looking
through the keys once costs less than making it). Both are made again
when the list changes.

### Memo

```ayu fragment
pub struct Memo {
  kept: Map[String, Kept]
  hints: Array[Array[Int]]
}
```

What a derived page keeps between messages: what its loops kept, and,
for the time of one message, what `update` said it did to the lists.

### Derived

```ayu fragment
pub struct Derived[S, M] {
  live: Live[S, M]
  // `update`, also saying what each message did to the lists the page
  // follows (see `d_hinted`), when the compiler made one.
  hinted: Option[fn(S, M) -> ((S, Array[Cmd[M]]), (Array[Array[Int]], S))]
  changes: fn(M) -> Int
  // What the page keeps between messages.
  kept: Memo
}
```

What the compiler made of `view` and `update`: the page as parts, and the
bits each message may change.

### Live

```ayu fragment
pub struct Live[S, M] {
  draw: fn(S, Memo) -> (Live[S, M], Memo) with Dom
  // The new state, what changed, what `update` did to the lists and gave
  // of the old ones (see `d_hinted`).
  patch: fn(S, Int, Array[Array[Int]], S, Memo) -> (Live[S, M], Memo) with Dom
  message: fn(String, Array[String], String, String, Memo) -> Option[M]
}
```

The page as it is shown, holding the environment it was drawn from (the
state and what `view`'s lets worked out from it), so that a message works
out only the new one, and an event's message is found without any.

### Delta

```ayu fragment
pub struct Delta[T] {
  gone: Array[T]
  came: Array[T]
  whole: Bool
}
```

What changed in a list between two states, as the
elements that left and those that came (a multiset: their order is not
kept), so that what `view` works out from the list follows it without
going through the list again. `whole`: too much changed, work it all out.

### Sorted

```ayu fragment
pub struct Sorted[T] {
  runs: Array[Array[T]]
  // The list not sorted yet: it is sorted the first time a change needs
  // it (a page that only shows the first `k` needs no more than those).
  pending: Option[Array[T]]
  // While it is pending, the changes made to it since (see `d_top`).
  gone: Array[T]
  came: Array[T]
}
```

A sorted list kept as runs of at most 128 elements, so
that a change copies one run and the list of runs, not every element
(which the last environment still holds).

### Flags

```ayu fragment
pub struct Flags {
  on: Array[Bool]
  tree: Array[Int]
}
```

Which elements of a list a filter keeps, with how many it keeps before
each place (a Fenwick tree: `tree[i]` counts those in `(i - low(i), i]`,
counting from 1), so that a change at a place of the list is found in
the filtered list in O(log n).

## Traits implemented

- `impl[M: Eq] Eq for Cmd[M]`
- `impl[M: Show] Show for Cmd[M]`
- `impl[M: Eq] Eq for Sub[M]`
- `impl[M: Show] Show for Sub[M]`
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

### after

```ayu fragment
fn html.after[M](ms: Int, msg: M) -> html.Cmd[M] requires ms >= 0
```

Requires `ms >= 0`.

A command that sends `msg` to `update` once `ms` milliseconds have passed.

### to_js

```ayu fragment
fn html.to_js[M, Out: json.ToJson + PIIFree](value: Out) -> html.Cmd[M]
```

A command that hands `value` to the page's JavaScript, as JSON: its
`onEmit` gets it (SPEC §10.4, "An app and the page's JavaScript"). A type
that holds a `PII` or a `Secret`, at any depth, is a type error: hand over
the fields the JavaScript needs, or `expose()` what is meant to leave.

### download

```ayu fragment
fn html.download[M](name: String, mime: String, bytes: Bytes) -> html.Cmd[M]
```

A command that hands the browser `bytes` to save as a file named `name`,
of type `mime` (`"text/csv"`): a file the page made, such as a report.
The bytes go to the browser as they are, without text or base64.

### go

```ayu fragment
fn html.go[M](path: String) -> html.Cmd[M]
```

A command that takes the page to `path`, a path of its own server
(`"/orders/7"`), as a `link` does: the address changes and the browser's
back goes to where it was, without loading a page. An app that hears its
address (`url`) hears the new one. A path that is not the page's own
server's (another host, `//host`) is refused.

### replace

```ayu fragment
fn html.replace[M](path: String) -> html.Cmd[M]
```

`go`, but in place of where the page is: back does not come here again.
For an address that only says the same place another way (a search
typed into the address).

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

### App.url

```ayu fragment
fn html.App.url[S, M](self: html.App[S, M], at: fn(url.Url) -> M) -> html.App[S, M] with Dom
```

Needs `Dom`.

The app, hearing the page's address as the message `at` makes of it
(SPEC §10.4, "Addresses"): once when it starts, and after each change,
whether back or forward, a `link` or a `go` or `replace` command. The
state keeps where the page is, and `view` draws it.

```ayu fragment
html.program(init, update, view).url(fn(u: url.Url) -> Msg { Opened(u.path()) })
```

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

### dispatch_derived

```ayu fragment
fn html.dispatch_derived[S, M](app: html.App[S, M], handler: Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

`dispatch` for a derived page (see `program_derived`),
whose events come as -6: no handler is looked for in `app.page`, which is
not drawn.

### dispatch_lean

```ayu fragment
fn html.dispatch_lean[S, M](app: html.App[S, M], handler: Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

`dispatch_derived` for an app that gives no commands,
listens to nothing, hears nothing from JavaScript and keeps no state over
a reload (the compiler sees that it does not): only its page's events
come, and a message only changes the page.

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
bytes the host holds, which `dom_take` takes. -8 is the same for a body of
JSON, handed over as its bytes so that it is not made a string first.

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
is escaped when written. An address that says to run something
(`javascript:`) is refused, as `address_of` says: the attribute is then
`data-ayu-refused`, with the name of the one left out (`"href:"`). So are
an `on...` (`onclick`), whose text a browser runs (`on` gives an event a
message), and `srcdoc`, whose text is a page (markup takes it, sandboxed).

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

### pressed

```ayu fragment
fn html.pressed[M](p: html.Pressed[M], key: String) -> Option[M]
```

`p`'s message, if `key` is its key.

### on_keydown

```ayu fragment
fn html.on_keydown[M](p: html.Pressed[M]) -> html.Attr[M]
```

What markup's `onkeydown=${p}` is read into: `on_key` of what `p` says.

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

### key_of

```ayu fragment
fn html.key_of[K: html.KeyValue](k: K) -> String
```

The text of a `$for`'s key.

### g_open

```ayu fragment
fn html.g_open(tag: String, at: String, site: String, addressed: Bool, key: String) -> String with Dom
```

Needs `Dom`.

Opens an element of a derived page: its address, `at` and its site,
and its key when it is a loop's element. Returns the address.

### g_attr

```ayu fragment
fn html.g_attr[M](v: Option[html.Attr[M]], addr: String) with Dom
```

Needs `Dom`.

Writes an attribute worked out, of the element at `addr`.

### g_attr_patch

```ayu fragment
fn html.g_attr_patch[M](a: Option[html.Attr[M]], b: Option[html.Attr[M]], addr: String) with Dom
```

Needs `Dom`.

Writes what changed of an attribute worked out.

### g_nodes

```ayu fragment
fn html.g_nodes[M](nodes: Array[html.Html[M]]) with Dom
```

Needs `Dom`.

Draws a hole's nodes.

### g_str

```ayu fragment
fn html.g_str[H: html.MaybeText](x: H) -> String
```

A hole that is always text, as text.

### g_set_text

```ayu fragment
fn html.g_set_text[H: html.MaybeText + Eq](a: H, b: H, at: String, site: String, i: Int) with Dom
```

Needs `Dom`.

Sets child `i` of the element `site` under `at` to `b`'s text, if it is
not `a`'s: a hole that is always text, compared before it is made text.

### g_hole_patch

```ayu fragment
fn html.g_hole_patch[M](a: Array[html.Html[M]], b: Array[html.Html[M]], addr: String, i: Int) -> Bool with Dom
```

Needs `Dom`.

Writes the new text of child `i` of `addr`, if both are one text;
otherwise says the element is to be drawn again.

### g_text_patch

```ayu fragment
fn html.g_text_patch(a: Option[String], b: Option[String], addr: String, i: Int) -> Bool with Dom
```

Needs `Dom`.

The same for a text worked out.

### g_replace

```ayu fragment
fn html.g_replace(addr: String, at: String, memo: html.Memo) -> html.Memo with Dom
```

Needs `Dom`.

Opens the op that draws the element at `addr` again, and forgets what
the loops in it kept. The element's create follows, then `dom_close`.

### g_reopen

```ayu fragment
fn html.g_reopen(addr: String, _at: String, memo: html.Memo) -> html.Memo with Dom
```

Needs `Dom`.

`g_replace`, on a page whose loops keep nothing (all written out).

### g_costs

```ayu fragment
fn html.g_costs(k: Array[Int]) with Dom
```

Needs `Dom`.

What one message cost the lets of a page built to count it (`ayu build
--target web --debug`): three numbers for each operation the step went
through, which `ayu.js` keeps with the message's operations.

### g_key

```ayu fragment
fn html.g_key(at: String) -> String
```

The key of the loop element an address `at` is in, "" outside loops.

### g_value

```ayu fragment
fn html.g_value[M](v: Option[html.Attr[M]]) -> String
```

An attribute's value in a shape's values.

### g_text_value

```ayu fragment
fn html.g_text_value(t: Option[String]) -> Option[String]
```

A text's in a shape's values: None when it is not one text.

### g_here

```ayu fragment
fn html.g_here(segs: Array[String], site: String) -> Bool
```

Whether an event's address is the element `site`'s.

### g_from

```ayu fragment
fn html.g_from(old: Array[String], new: Array[String]) -> Array[Int]
```

Where each of the keys `new` was among `old`, -1 for one that was not:
those alike at the start and at the end are paired without looking.

### g_keys

```ayu fragment
fn html.g_keys(parent: String, keys: Array[String]) with Dom
```

Needs `Dom`.

Opens the op that makes a loop's elements those of `keys`, in order;
the new ones follow it, then `dom_close`.

### g_rest

```ayu fragment
fn html.g_rest(segs: Array[String], n: Int) -> Array[String]
```

The segments of an address after the first `n`.

### g_hint

```ayu fragment
fn html.g_hint(memo: html.Memo, at: Int) -> Array[Int]
```

What `update` said it did to the list numbered `at` (see `hint_of`).

### g_sets

```ayu fragment
fn html.g_sets(h: Array[Int], n: Int) -> Array[Int]
```

The places a hint of sets names, each once; [] when one is outside `n`.

### g_places

```ayu fragment
fn html.g_places(parent: String, from: Array[Int], n0: Int) -> Bool with Dom
```

Needs `Dom`.

Writes how a loop's elements trade places, when the list keeps its
length and at most 32 move, none coming or going (op `places`); says
whether it did, or the op `keys` is needed.

### g_moved

```ayu fragment
fn html.g_moved(from: Array[Int], n0: Int) -> Bool
```

Whether a loop's elements are not where they were, as `from` says.

### g_order

```ayu fragment
fn html.g_order(parent: String, from: Array[Int], n0: Int, keys: Array[String]) -> Bool with Dom
```

Needs `Dom`.

Opens the op that orders a loop's elements as `from` says (see
`g_from`), if one is needed and it takes the new elements, which follow
it, then `dom_close`: `splice` when the others keep their order, `keys`
otherwise. Elements that only trade places are moved by `g_places`.

### g_join

```ayu fragment
fn html.g_join(at: String, more: String) -> String
```

The address of a loop's element.

### g_row

```ayu fragment
fn html.g_row[E, M](batch: Array[String], body: html.Part[E, M], ex: E, at: String, k: String, memo: html.Memo) -> (Array[String], html.Memo) with Dom
```

Needs `Dom`.

Adds a loop's element to `batch` when it has a shape (its values, after
its address and key), or draws it.

### g_flush

```ayu fragment
fn html.g_flush(batch: Array[String], template: String) with Dom
```

Needs `Dom`.

Writes the elements of `batch` (see `g_row`).

### d_each

```ayu fragment
fn html.d_each[E, T, M](site: Int, hint_at: Int, list_reads: Int, items: Int, item: Int, equal: Option[fn(T, T) -> Bool], join_bits: Int, touched: Option[fn(E, E, T) -> Bool], join_key: Option[fn(E) -> String], let_hint: Option[fn(E) -> Array[Int]], list: fn(E) -> Array[T], key_of_item: Option[fn((E, T)) -> String], body: html.Part[(E, T), M]) -> html.Part[E, M]
```

`$for x in list key k { body }`, the only content of its element:
`list_reads`, what the list reads; `items`, the bit saying its elements
may have changed (not only which there are); `item`, the bit of its
element; `equal`, for a type with `Eq`, whether an element is as it was;
`touched`, for the fields `join_bits` the body reads as `x == state.field`,
whether an element's `x` is the field's old or new value; `join_key`, when
that `x` is the loop's key, the key the field's value makes, so the
elements are found by what the loop keeps.

### h_none

```ayu fragment
fn html.h_none() -> Array[Int]
```

A list's hint before it is set (see `ayu_update_h`): nothing set yet.

### h_sets

```ayu fragment
fn html.h_sets(t: Array[Int]) -> Array[Int]
```

A list's hint as `update` set it: what it did to the list.

### h_gone

```ayu fragment
fn html.h_gone[T](_list: Array[T]) -> Array[T]
```

What `update` gives of a list before it sets any of it: nothing yet.

### h_gone_at

```ayu fragment
fn html.h_gone_at[T](gone: Array[T], list: Array[T], i: Int) -> Array[T]
```

What `update` gives of a list, `gone`, with what its place `i` holds
before it is set (nothing where there is no such place, which makes the
list worked out whole).

### program_derived

```ayu fragment
fn html.program_derived[S, M](init: (S, Array[html.Cmd[M]]), update: fn(S, M) -> (S, Array[html.Cmd[M]]), derive: fn(html.App[S, M]) -> html.App[S, M] with Dom) -> html.App[S, M] with Dom
```

Needs `Dom`.

`program` for an app whose page `derive` makes (what
`updates` makes of `html.program(init, update, view)`): the page is drawn
once, by `derive`, and `view` is not called, so it need not be in the
module.

### program_derived_lean

```ayu fragment
fn html.program_derived_lean[S, M](init: (S, Array[html.Cmd[M]]), update: fn(S, M) -> (S, Array[html.Cmd[M]]), derive: fn(html.App[S, M]) -> html.App[S, M] with Dom) -> html.App[S, M] with Dom
```

Needs `Dom`.

`program_derived` for an app that gives no commands
(see `dispatch_lean`).

### App.derived

```ayu fragment
fn html.App.derived[S, M](self: html.App[S, M], root: html.Part[S, M], changes: fn(M) -> Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

The app, updating the page from what each message
changes (`ayu.toml`'s experimental `updates` adds it).

### App.derived_inc

```ayu fragment
fn html.App.derived_inc[S, M, E](self: html.App[S, M], make: fn(S) -> E, step: fn(E, S, Int, Array[Array[Int]], S) -> E with Dom, hinted: Option[fn(S, M) -> ((S, Array[html.Cmd[M]]), (Array[Array[Int]], S))], root: html.Part[E, M], changes: fn(M) -> Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

The same, with the environment's next worked out from its last (the
lets of `view` following a list by its changes).

### App.hinted_by

```ayu fragment
fn html.App.hinted_by[S, M](self: html.App[S, M], hinted: fn(S, M) -> ((S, Array[html.Cmd[M]]), (Array[Array[Int]], S))) -> html.App[S, M]
```

The app, with `update` also saying what each message did to the lists
the page's loops go through.

### App.derived_env

```ayu fragment
fn html.App.derived_env[S, M, E](self: html.App[S, M], make: fn(S) -> E, root: html.Part[E, M], changes: fn(M) -> Int) -> html.App[S, M] with Dom
```

Needs `Dom`.

The same, of a page drawn from an environment `make` works out from the
state (with `view`'s lets), once for each state.

### d_diff

```ayu fragment
fn html.d_diff[T: Eq](old: Array[T], new: Array[T]) -> html.Delta[T]
```

The elements between the longest common start and end of `old` and `new`.

### d_hinted

```ayu fragment
fn html.d_hinted[T: Eq](given: Array[T], new: Array[T], hints: Array[Array[Int]], at: Int) -> html.Delta[T]
```

The change to a list, now `new`, from what `update` said it did to the
list `at` of `hints` and gave of the old one (`given`, see
`ayu_update_h`): `[0]` kept it; `[1, i, j, ...]` set elements `i`, `j`
..., `given` holding what each held before; `[2]` pushed one; `[4]` made
it anew; anything else, `given` is the old list, and the change is found
by `d_diff`.

### d_same

```ayu fragment
fn html.d_same[T](list: Array[T]) -> html.Delta[T]
```

No change, to a list like `list`.

### d_filter

```ayu fragment
fn html.d_filter[T](d: html.Delta[T], keep: fn(T) -> Bool with e) -> html.Delta[T] with e
```

Needs `e`.

`filter(keep)` of a list, as a change to it.

### d_map

```ayu fragment
fn html.d_map[T, U](d: html.Delta[T], f: fn(T) -> U with e) -> html.Delta[U] with e
```

Needs `e`.

`map(f)` of a list, as a change to it.

### sum_of

```ayu fragment
fn html.sum_of[T](list: Array[T], h: fn(T) -> Int with e) -> Int with e
```

Needs `e`.

`sum_by(groups, key, value)` of a list, from what it was before a change.
The sum of `h` over `list`.

### d_sum

```ayu fragment
fn html.d_sum[T](d: html.Delta[T], h: fn(T) -> Int with e) -> Int with e
```

Needs `e`.

How a change moves a sum of `h`: `h` of what came, less `h` of what went.

### d_sum_by

```ayu fragment
fn html.d_sum_by[T](sums: Array[Int], d: html.Delta[T], key: fn(T) -> Int with e, value: fn(T) -> Int with e) -> Array[Int] with e
```

Needs `e`.

How a change moves the sums of `value` by `key`: each key's sum, with
what came added and what went taken away.

### s_lazy

```ayu fragment
fn html.s_lazy[T](list: Array[T]) -> html.Sorted[T]
```

`list`, to be sorted when a change first needs it.

### top_k

```ayu fragment
fn html.top_k[T](list: Array[T], k: Int, cmp: fn(T, T) -> Int with e) -> Array[T] with e
```

Needs `e`.

The first `k` of `list` by `cmp`, as `list.sort_by(cmp).take(k)` gives
them (equal ones in the order of the list), going through it once.

### s_from

```ayu fragment
fn html.s_from[T](sorted: Array[T]) -> html.Sorted[T]
```

`sorted`, already in order, as runs of 64.

### d_top

```ayu fragment
fn html.d_top[T: Eq](s: html.Sorted[T], top: Array[T], d: html.Delta[T], cmp: fn(T, T) -> Int with e, k: Int) -> Option[(html.Sorted[T], Array[T])] with e
```

Needs `e`.

The first `k` elements.
The sorted list `s` after the change `d`, and its first `k`, from `top`
its first `k` before. Where the list is not sorted yet and every element
that came or left goes after the last of `top` (not equal to it), the
first `k` stay and the list is not sorted: the change is kept for when
it is. None where only the list knows the order (see `d_sorted`).

### s_window

```ayu fragment
fn html.s_window[T](s: html.Sorted[T], from: Int, n: Int) -> Array[T]
```

The `n` elements from `from` on of a sorted list kept as runs, in order,
as `window` gives them: the runs before `from` are passed by their
lengths, so this costs the number of runs and `n`.

### s_take

```ayu fragment
fn html.s_take[T](s: html.Sorted[T], k: Int) -> Array[T]
```

The first `k` of a sorted list kept as runs, in order.

### d_sorted

```ayu fragment
fn html.d_sorted[T: Eq](s: html.Sorted[T], d: html.Delta[T], cmp: fn(T, T) -> Int with e) -> Option[html.Sorted[T]] with e
```

Needs `e`.

`sort_by(cmp)` of a list, from what it was before a change, as runs;
`None` when an element comes in equal by `cmp` to one there, whose order
only the list knows (sort_by keeps equal ones in the list's order).

### pos_make

```ayu fragment
fn html.pos_make[T](list: Array[T], keep: fn(T) -> Bool with e) -> (Array[T], html.Flags) with e
```

Needs `e`.

`list.filter(keep)`, kept with which elements it keeps.

### pos_step

```ayu fragment
fn html.pos_step[T](kept: Array[T], flags: html.Flags, new: Array[T], changed: Bool, hints: Array[Array[Int]], at: Int, keep: fn(T) -> Bool with e) -> Option[(Array[T], html.Flags, Array[Int])] with e
```

Needs `e`.

The filtered list after what `update` said it did to the list (the hint
`at`), and what that did to the filtered list, by place: `[0]` nothing,
`[1, p, ...]` set places `p` ..., `[5, op, p, op, p, ...]` in order,
each op 0 to set place `p`, 1 to put an element in at `p`, 2 to take
the one at `p` out. None when it must be worked out whole.

### pos_make_runs

```ayu fragment
fn html.pos_make_runs[T](list: Array[T], keep: fn(T) -> Bool with e) -> (html.Sorted[T], html.Flags) with e
```

Needs `e`.

`pos_make` for a filter only a window reads, kept as runs (see
`Sorted`), so that a change copies one run and the list of runs, not
the filter (which the last environment still holds).

### pos_step_runs

```ayu fragment
fn html.pos_step_runs[T](kept: html.Sorted[T], flags: html.Flags, new: Array[T], changed: Bool, hints: Array[Array[Int]], at: Int, keep: fn(T) -> Bool with e) -> Option[(html.Sorted[T], html.Flags, Array[Int])] with e
```

Needs `e`.

`pos_step` for a filter kept as runs.
