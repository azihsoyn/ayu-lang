<!-- Made by `ayu docs` from src/std/browser; edit the `///` comments there. -->

# std/browser

**Runs only in a browser:** what starts an app needs `Dom`, which only a page has.

std/browser: apps that run in a browser, in the style of Elm (SPEC §10.4).
What they show is std/html's.

```ayu fragment
import "std/browser"
import "std/html"

pub fn main() -> browser.App[Model, Msg] with Dom = browser.app(init(), update, view)
```

An app is a state, a function `update` that makes the next state from the
state and a message, and a function `view` that describes the page for a
state as `html.Html`. Both are pure (their types say so): only this package
draws, and it calls them.

`update` may also return commands, what is to happen besides drawing:
`browser.after(ms, msg)`, a timer; `browser.call(endpoint, request, reply)`,
a call to the page's server. `browser.program(init, update, view)` makes
such an app.

An app starts only in a browser: what starts one needs `Dom`, which a
program run elsewhere does not have. `update` and `view` are tested by
`ayu test` without one.

The page keeps the `App` that `main` returns and gives it back with each
event, through `ayu_dispatch`, which the compiler adds for `main`'s types.
Each time the state changes, the new `Html` is drawn and the browser's
document is updated to match it, changing only what differs.

## Types

### App

```ayu fragment
pub struct App[S, M] {
  state: S
  page: html.Html[M]
  update: fn(S, M) -> (S, Array[Cmd[M]])
  view: fn(S) -> html.Html[M]
  // A message from what the JavaScript sent, as JSON text, or why not.
  from_js: fn(String) -> Result[M, String]
  // What the app waits for, a timer or an answer. An entry goes once it is
  // answered or cancelled.
  waiting: Array[Awaited[S, M]]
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
  // For an app whose events give its next value (`page_app`), where the
  // message is the state: the state as a message, and what is called when
  // the address changes.
  own: Option[Own[S, M]]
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
one, through `after`, `call`, `request` and the others, so what an app can ask for is
what they offer. Commands compare and show, so a test of `update` checks
them as values: `assert_eq(cmds, [browser.after(3000, Hide)])`.

### Request

```ayu fragment
pub opaque struct Request
```

Something an app asks for and waits for one at a time, such as a search
as one types: asked again, the one before is cancelled, so its answer
does not come last and stand for what was typed last.

```ayu fragment
fn searching() -> browser.Request = browser.request("search")

Typed(text) => (Model { text: text }, [searching().after(300, Search)])
Search => (m, [searching().call(api.search(), http.Query(By { text: m.text }), Found)])
Close => (m, [searching().cancel()])
```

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
  message: fn(E, String, Array[String], String, String, Memo) -> Option[M] with Dom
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
  // In a page of parts, what each part's `view` worked out before its
  // markup, by the part's address: a function that parks it (`g_had`), as
  // each is of a type of its own.
  lets: Map[String, fn() with Dom]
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
  message: fn(String, Array[String], String, String, Memo) -> Option[M] with Dom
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

## Functions

### after

```ayu fragment
fn browser.after[M](ms: Int, msg: M) -> browser.Cmd[M] requires ms >= 0
```

Requires `ms >= 0`.

A command that sends `msg` to `update` once `ms` milliseconds have passed.

### to_js

```ayu fragment
fn browser.to_js[M, Out: json.ToJson + PIIFree](value: Out) -> browser.Cmd[M]
```

A command that hands `value` to the page's JavaScript, as JSON: its
`onEmit` gets it (SPEC §10.4, "An app and the page's JavaScript"). A type
that holds a `PII` or a `Secret`, at any depth, is a type error: hand over
the fields the JavaScript needs, or `expose()` what is meant to leave.

### download

```ayu fragment
fn browser.download[M](name: String, mime: String, bytes: Bytes) -> browser.Cmd[M]
```

A command that hands the browser `bytes` to save as a file named `name`,
of type `mime` (`"text/csv"`): a file the page made, such as a report.
The bytes go to the browser as they are, without text or base64.

### go

```ayu fragment
fn browser.go[M](path: String) -> browser.Cmd[M]
```

A command that takes the page to `path`, a path of its own server
(`"/orders/7"`), as a `link` does: the address changes and the browser's
back goes to where it was, without loading a page. An app that hears its
address (`url`) hears the new one, and the page it draws is shown from its
top, or from the element a `#` in the path names. A path that is not the page's own
server's (another host, `//host`) is refused.

### replace

```ayu fragment
fn browser.replace[M](path: String) -> browser.Cmd[M]
```

`go`, but in place of where the page is: back does not come here again.
For an address that only says the same place another way (a search
typed into the address).

### focus

```ayu fragment
fn browser.focus[M](id: String) -> browser.Cmd[M]
```

A command that puts the focus on the element of the app whose `id` is
`id`, scrolling to it where it is out of sight. The page is drawn first,
so it may be an element that the same message brings:

```ayu fragment
Edit => (Model { editing: true }, [browser.focus("title")])
```

An `input`, a `button` or a link takes the focus; another element, such as
a heading, takes it with `tabindex="-1"`. Where there is no such element,
or it does not take the focus, nothing happens and the browser's console
says so.

### scroll_to

```ayu fragment
fn browser.scroll_to[M](id: String) -> browser.Cmd[M]
```

A command that scrolls the page, and whatever scrolls inside it, until the
element of the app whose `id` is `id` is in view, its top at the top where
there is room. The page is drawn first, as for `focus`:

```ayu fragment
Came(line) => (Model { lines: m.lines.push(line) }, [browser.scroll_to("last")])
```

It moves at once, unless the page's CSS says `scroll-behavior: smooth`.
Where there is no such element nothing happens, and the browser's console
says so.

### reset

```ayu fragment
fn browser.reset[M](id: String) -> browser.Cmd[M]
```

A command that puts the form of the app whose `id` is `id` back as `view`
draws it: what was typed, checked and picked in it is gone. An input with a
`value` has that again, and any other is empty. For a form read when it is
sent (`ayu:onform`), once what it held is saved:

```ayu fragment
Saved(Ok(_)) => (m, [browser.reset("new-user")])
```

Sending a form does not do it, so what was typed is still there when the
save fails. The page is drawn first, as for `focus`. Where there is no such
form nothing happens, and the browser's console says so.

### call

```ayu fragment
fn browser.call[M, Req: http.Asked, Res: json.FromJson](endpoint: http.Endpoint[Req, Res], req: Req, reply: fn(Result[Res, http.Error]) -> M) -> browser.Cmd[M]
```

A command that calls `endpoint` of the page's own server with `req`
(SPEC §10.6), and sends what `reply` makes of the answer: `Ok` with what
came back, or `Err` with why not. The network failing is status 0.

```ayu fragment
Add => (m, [browser.call(api.add_todo(), http.Body(NewTodo { text: m.draft }), Added)])
```

An endpoint that answers `Bytes` (a file, a picture) sends them as they
are, and they come as they are: no JSON, no base64.

### request

```ayu fragment
fn browser.request(name: String) -> browser.Request requires name != ""
```

Requires `name != ""`.

The request called `name`. Two of one name are the same request, wherever
they are made, so a name is written once, in a function of its own.

### Request.call

```ayu fragment
fn browser.Request.call[M, Req: http.Asked, Res: json.FromJson](self: browser.Request, endpoint: http.Endpoint[Req, Res], req: Req, reply: fn(Result[Res, http.Error]) -> M) -> browser.Cmd[M]
```

`browser.call`, in place of what this request waits for.

### Request.after

```ayu fragment
fn browser.Request.after[M](self: browser.Request, ms: Int, msg: M) -> browser.Cmd[M] requires ms >= 0
```

Requires `ms >= 0`.

`browser.after`, in place of what this request waits for: a call made once
nothing more was typed for `ms` milliseconds.

### Request.cancel

```ayu fragment
fn browser.Request.cancel[M](self: browser.Request) -> browser.Cmd[M]
```

A command that stops what this request waits for, whose message is then
never sent. Nothing, if it waits for nothing.

The browser gives up a call, and the server may have done what it asks
all the same: what saves or removes something is not undone by it.

### every

```ayu fragment
fn browser.every[M](ms: Int, msg: M) -> browser.Sub[M] requires ms > 0
```

Requires `ms > 0`.

`msg` every `ms` milliseconds, for as long as the state says so.

### page_key

```ayu fragment
fn browser.page_key[M](key: String, msg: M) -> browser.Sub[M]
```

`msg` when `key` (as the browser names it: "Escape", "ArrowUp", "k") is
pressed anywhere on the page.

### window_size

```ayu fragment
fn browser.window_size[M](resized: fn(Int, Int) -> M) -> browser.Sub[M]
```

The message `resized` makes of the window's width and height, in CSS
pixels: once when it starts, so a state can lay out for the window it is
in, and after each change. `browser.window_size(Resized)` with a
`Resized(Int, Int)` message.

### events

```ayu fragment
fn browser.events[M, Req: http.Asked, Ev: json.FromJson](endpoint: http.Events[Req, Ev], req: Req, got: fn(Ev) -> M) -> browser.Sub[M]
```

The message `got` makes of each event that `endpoint` of the page's own
server sends for `req` (server-sent events, SPEC §10.6): the browser
connects when the state starts listening, connects again if the
connection drops, and closes it when the state stops. An event that does
not read as an `Ev` is dropped.

```ayu fragment
fn subs(m: Model) -> Array[browser.Sub[Msg]] = [browser.events(api.changes(), (), Changed)]
```

### app

```ayu fragment
fn browser.app[S, M](state: S, update: fn(S, M) -> S, view: fn(S) -> html.Html[M]) -> browser.App[S, M] with Dom
```

Needs `Dom`.

Starts a page with `state`, and shows it.

### program

```ayu fragment
fn browser.program[S, M](init: (S, Array[browser.Cmd[M]]), update: fn(S, M) -> (S, Array[browser.Cmd[M]]), view: fn(S) -> html.Html[M]) -> browser.App[S, M] with Dom
```

Needs `Dom`.

Starts a page whose `update` also returns commands, as does `init`, the
first state with what to do once it is shown. What else it does is added
by the app's methods, each returning the app with it: `subs` (what it
listens to) and `js` (what it hears from the page's JavaScript), as in
`browser.program(init, update, view).subs(listens)`.

### App.subs

```ayu fragment
fn browser.App.subs[S, M](self: browser.App[S, M], listens: fn(S) -> Array[browser.Sub[M]]) -> browser.App[S, M] with Dom
```

Needs `Dom`.

The app, listening in each state to what `listens` says (SPEC §10.4,
"Subscriptions"): `browser.every(1000, Tick)`, `browser.page_key("Escape", Stop)`.

### App.url

```ayu fragment
fn browser.App.url[S, M](self: browser.App[S, M], at: fn(url.Url) -> M) -> browser.App[S, M] with Dom
```

Needs `Dom`.

The app, hearing the page's address as the message `at` makes of it
(SPEC §10.4, "Addresses"): once when it starts, and after each change,
whether back or forward, a `link` or a `go` or `replace` command. The
state keeps where the page is, and `view` draws it.

```ayu fragment
browser.program(init, update, view).url(fn(u: url.Url) -> Msg { Opened(u.path()) })
```

### App.js

```ayu fragment
fn browser.App.js[S, M, In: json.FromJson](self: browser.App[S, M], from_js: fn(In) -> M) -> browser.App[S, M]
```

The app, also hearing from the page's JavaScript (SPEC §10.4, "An app
and the page's JavaScript") in a type of its own: `In`, what the
JavaScript sends (`app.send(...)`), which `from_js` makes a message. What
does not read as an `In` is refused: `send` throws. What the app has to
say to the JavaScript is a command, `to_js`.

### App.keep_on_reload

```ayu fragment
fn browser.App.keep_on_reload[S: json.ToJson + json.FromJson, M](self: browser.App[S, M]) -> browser.App[S, M]
```

The app, keeping its state when the page reloads under `ayu dev`
(SPEC §10.6): before the reload the state is written as JSON, and after
it the app starts in that state if it still reads as an `S` (the type
may have changed with the code; then it starts as `init` says). A form
stays filled in while the code under it changes. Outside `ayu dev` it
does nothing.

### dispatch_derived

```ayu fragment
fn browser.dispatch_derived[S, M](app: browser.App[S, M], handler: Int) -> browser.App[S, M] with Dom
```

Needs `Dom`.

`dispatch` for a derived page (see `program_derived`),
whose events come as -6: no handler is looked for in `app.page`, which is
not drawn.

### dispatch_lean

```ayu fragment
fn browser.dispatch_lean[S, M](app: browser.App[S, M], handler: Int) -> browser.App[S, M] with Dom
```

Needs `Dom`.

`dispatch_derived` for an app that gives no commands,
listens to nothing, hears nothing from JavaScript and keeps no state over
a reload (the compiler sees that it does not): only its page's events
come, and a message only changes the page.

### dispatch

```ayu fragment
fn browser.dispatch[S, M](app: browser.App[S, M], handler: Int) -> browser.App[S, M] with Dom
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
fn browser.state[S, M](app: browser.App[S, M]) -> S
```

The current state, for tests.

### page

```ayu fragment
fn browser.page[S, M](app: browser.App[S, M]) -> html.Html[M]
```

The current page, for tests.

### page_app

```ayu fragment
fn browser.page_app[S](first: S, view: fn(S) -> html.Html[S], opened: fn(S, url.Url) -> S with Dom) -> browser.App[S, S] with Dom
```

Needs `Dom`.

An app of parts: its value starts at `first`, `view` draws it, and an
event gives the next value (SPEC §10.4, "Parts with a value of their own").

### fetch

```ayu fragment
fn browser.fetch[S, Req: http.Asked, Res: json.FromJson](endpoint: http.Endpoint[Req, Res], req: Req, done: fn(S, Result[Res, http.Error]) -> S) with Dom
```

Needs `Dom`.

Asks `endpoint` of the page's own server for `req`, once the event that
calls it is over, and when the answer comes, `done` makes the next value
from the value there is then (not the one there was when it was asked:
what was typed in the meantime stays) and what came back. It is called
by an event of an app made with `page_app`, or by its `opened`: the event
runs when it happens, and the answer goes back to the part that asked,
where it was placed; if that place has gone, the answer is dropped.

```ayu fragment
fn load(c: Counter) -> Counter with Dom {
  browser.fetch(api.count(), (), fn(now: Counter, r: Result[Int, http.Error]) -> Counter {
    match r {
      Ok(n) => now.with_n(Loaded(n))
      Err(e) => now.with_n(Failed(e.message))
    }
  })
  c.with_n(Loading)
}
```

A GET of an endpoint from the same place as one still waited for stands
in for it: the older is cancelled, so its answer never comes last. Other
methods are never cancelled: the server may have done them already.

### page_app_of

```ayu fragment
fn browser.page_app_of[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom, opened: fn(S, url.Url) -> S with Dom) -> browser.App[S, S] with Dom
```

Needs `Dom`.

`page_app`, of a page with code of its own to draw it, to change what
differs between two values, and to find what an element listens to
(`src/parts.rs` writes them).

### page_app_here

```ayu fragment
fn browser.page_app_here[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom) -> browser.App[S, S] with Dom
```

Needs `Dom`.

`page_app_of`, where `opened` gives back what it is given: nothing reads
the address.

### page_app_still

```ayu fragment
fn browser.page_app_still[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom) -> browser.App[S, S] with Dom
```

Needs `Dom`.

`page_app_here`, where no event asks for anything either (see
`dispatch_lean`).

### g_same

```ayu fragment
fn browser.g_same[T](a: T, b: T) -> Bool
```

Whether two values are one, without reading them: the compiler's.

### g_child

```ayu fragment
fn browser.g_child(parent: String, i: Int) with Dom
```

Needs `Dom`.

Opens the op that puts what follows in the place of child `i` of `parent`.

### g_prop

```ayu fragment
fn browser.g_prop(v: Option[html.Attr[()]]) with Dom
```

Needs `Dom`.

Writes an attribute of markup.

### g_prop_patch

```ayu fragment
fn browser.g_prop_patch(a: Option[html.Attr[()]], b: Option[html.Attr[()]], addr: String) with Dom
```

Needs `Dom`.

Writes what changed of it.

### g_text

```ayu fragment
fn browser.g_text(a: String, b: String, addr: String, i: Int) with Dom
```

Needs `Dom`.

Sets child `i` of `addr` to the text `b`, if it is not `a`.

### g_among

```ayu fragment
fn browser.g_among(segs: Array[String], from: Int, to: Int) -> Bool
```

Whether the first of `segs` is a site from `from` to before `to`.

### g_tree

```ayu fragment
fn browser.g_tree[M](h: html.Html[M], at: String, key: String) with Dom
```

Needs `Dom`.

Draws `h` at `at`.

### g_trees

```ayu fragment
fn browser.g_trees[M](hs: Array[html.Html[M]], at: String) with Dom
```

Needs `Dom`.

Draws `hs` at `at`, one after another.

### g_tree_patch

```ayu fragment
fn browser.g_tree_patch[M](a: html.Html[M], b: html.Html[M], at: String, key: String, parent: String, i: Int) with Dom
```

Needs `Dom`.

Changes what differs between `a`, drawn at `at`, and `b`.

### g_tree_at

```ayu fragment
fn browser.g_tree_at[M](h: html.Html[M], segs: Array[String]) -> html.Html[M]
```

What the element at `segs` in `h` listens to.

### g_rows

```ayu fragment
fn browser.g_rows[T](xs: Array[T], key: fn(T, Int) -> String, draw: fn(T, String, String) with Dom, at: String, shape: String, values: fn(T) -> String) with Dom
```

Needs `Dom`.

Draws a loop's elements.

### g_rows_patch

```ayu fragment
fn browser.g_rows_patch[T](a: Array[T], b: Array[T], same: Bool, key0: fn(T, Int) -> String, key1: fn(T, Int) -> String, draw: fn(T, String, String) with Dom, fix: fn(T, T, String, String, String, Int) with Dom, at: String, parent: String, alone: Bool, touched: fn(T) -> Bool, shape: String, values: fn(T) -> String, gone: fn(String, Array[Int], Array[String]) with Dom) with Dom
```

Needs `Dom`.

Changes a loop's elements: `same` says that what they read beside the
element is as it was; `alone`, that a key reads its element alone;
`touched`, whether an element is drawn otherwise where they are not;
`gone` drops what the parts in the elements lost kept.

### g_lost

```ayu fragment
fn browser.g_lost(at: String, from: Array[Int], k0: Array[String]) with Dom
```

Needs `Dom`.

Drops what the parts in a loop's elements kept, for those whose places in
`k0`, the keys there were, are not in `from`.

### g_row_of

```ayu fragment
fn browser.g_row_of[T](xs: Array[T], key: fn(T, Int) -> String, segs: Array[String]) -> Option[T]
```

The element of a loop that `segs` goes through: its key is the second.

### screens

```ayu fragment
fn browser.screens[S, M](state: S, update: fn(S, M) -> S, view: fn(S) -> html.Html[M], texts: Array[String], depth: Int) -> Array[browser.Screen]
```

The pages an app reaches from `state`, each once, with the shortest way to
it: from each page, every handler on it is used (an `oninput` once for each
of `texts`), up to `depth` steps, without a browser. `update` and `view`
are pure, so this is what the app does, not what a test happened to try
(SPEC §10.8, a prototype).

### screens_cmds

```ayu fragment
fn browser.screens_cmds[S, M](init: (S, Array[browser.Cmd[M]]), update: fn(S, M) -> (S, Array[browser.Cmd[M]]), view: fn(S) -> html.Html[M], subs: Option[fn(S) -> Array[browser.Sub[M]]], texts: Array[String], depth: Int) -> Array[browser.Screen]
```

`screens` for an app made with `browser.program`: from what `init` starts
with, through its pages' handlers and what each state listens to (`subs`,
if the app has them; a timer once). Its commands are left aside, and what the
JavaScript might send is not tried.

### g_keep

```ayu fragment
fn browser.g_keep[E](at: String, e: E) with Dom
```

Needs `Dom`.

Keeps `e`, what the part at `at` worked out before its markup.

### g_had

```ayu fragment
fn browser.g_had[E](at: String) -> Option[E] with Dom
```

Needs `Dom`.

What `g_keep` keeps at `at`.

### key_of

```ayu fragment
fn browser.key_of[K: html.KeyValue](k: K) -> String
```

The text of a `$for`'s key.

### g_open

```ayu fragment
fn browser.g_open(tag: String, at: String, site: String, addressed: Bool, key: String) -> String with Dom
```

Needs `Dom`.

Opens an element of a derived page: its address, `at` and its site,
and its key when it is a loop's element. Returns the address.

### g_attr

```ayu fragment
fn browser.g_attr[M](v: Option[html.Attr[M]], addr: String) with Dom
```

Needs `Dom`.

Writes an attribute worked out, of the element at `addr`.

### g_attr_patch

```ayu fragment
fn browser.g_attr_patch[M](a: Option[html.Attr[M]], b: Option[html.Attr[M]], addr: String) with Dom
```

Needs `Dom`.

Writes what changed of an attribute worked out.

### g_nodes

```ayu fragment
fn browser.g_nodes[M](nodes: Array[html.Html[M]]) with Dom
```

Needs `Dom`.

Draws a hole's nodes.

### g_str

```ayu fragment
fn browser.g_str[H: html.MaybeText](x: H) -> String
```

A hole that is always text, as text.

### g_set_text

```ayu fragment
fn browser.g_set_text[H: html.MaybeText + Eq](a: H, b: H, at: String, site: String, i: Int) with Dom
```

Needs `Dom`.

Sets child `i` of the element `site` under `at` to `b`'s text, if it is
not `a`'s: a hole that is always text, compared before it is made text.

### g_hole_patch

```ayu fragment
fn browser.g_hole_patch[M](a: Array[html.Html[M]], b: Array[html.Html[M]], addr: String, i: Int) -> Bool with Dom
```

Needs `Dom`.

Writes the new text of child `i` of `addr`, if both are one text;
otherwise says the element is to be drawn again.

### g_text_patch

```ayu fragment
fn browser.g_text_patch(a: Option[String], b: Option[String], addr: String, i: Int) -> Bool with Dom
```

Needs `Dom`.

The same for a text worked out.

### g_replace

```ayu fragment
fn browser.g_replace(addr: String, at: String, memo: browser.Memo) -> browser.Memo with Dom
```

Needs `Dom`.

Opens the op that draws the element at `addr` again, and forgets what
the loops in it kept. The element's create follows, then `dom_close`.

### g_fill

```ayu fragment
fn browser.g_fill(addr: String) with Dom
```

Needs `Dom`.

Opens the op that fills the element at `addr` again.

### g_reopen

```ayu fragment
fn browser.g_reopen(addr: String, _at: String, memo: browser.Memo) -> browser.Memo with Dom
```

Needs `Dom`.

`g_replace`, on a page whose loops keep nothing (all written out).

### g_costs

```ayu fragment
fn browser.g_costs(k: Array[Int]) with Dom
```

Needs `Dom`.

What one message cost the lets of a page built to count it (`ayu build
--target web --debug`): three numbers for each operation the step went
through, which `ayu.js` keeps with the message's operations.

### g_key

```ayu fragment
fn browser.g_key(at: String) -> String
```

The key of the loop element an address `at` is in, "" outside loops.

### g_value

```ayu fragment
fn browser.g_value[M](v: Option[html.Attr[M]]) -> String
```

An attribute's value in a shape's values.

### g_prop_value

```ayu fragment
fn browser.g_prop_value(v: Option[html.Attr[()]]) -> String
```

The value of an attribute of markup, in a shape's.

### g_text_value

```ayu fragment
fn browser.g_text_value(t: Option[String]) -> Option[String]
```

A text's in a shape's values: None when it is not one text.

### g_here

```ayu fragment
fn browser.g_here(segs: Array[String], site: String) -> Bool
```

Whether an event's address is the element `site`'s.

### g_from

```ayu fragment
fn browser.g_from(old: Array[String], new: Array[String]) -> Array[Int]
```

Where each of the keys `new` was among `old`, -1 for one that was not:
those alike at the start and at the end are paired without looking.

### g_keys

```ayu fragment
fn browser.g_keys(parent: String, keys: Array[String]) with Dom
```

Needs `Dom`.

Opens the op that makes a loop's elements those of `keys`, in order;
the new ones follow it, then `dom_close`.

### g_rest

```ayu fragment
fn browser.g_rest(segs: Array[String], n: Int) -> Array[String]
```

The segments of an address after the first `n`.

### g_hint

```ayu fragment
fn browser.g_hint(memo: browser.Memo, at: Int) -> Array[Int]
```

What `update` said it did to the list numbered `at` (see `hint_of`).

### g_sets

```ayu fragment
fn browser.g_sets(h: Array[Int], n: Int) -> Array[Int]
```

The places a hint of sets names, each once; [] when one is outside `n`.

### g_places

```ayu fragment
fn browser.g_places(parent: String, from: Array[Int], n0: Int) -> Bool with Dom
```

Needs `Dom`.

Writes how a loop's elements trade places, when the list keeps its
length and at most 32 move, none coming or going (op `places`); says
whether it did, or the op `keys` is needed.

### g_moved

```ayu fragment
fn browser.g_moved(from: Array[Int], n0: Int) -> Bool
```

Whether a loop's elements are not where they were, as `from` says.

### g_order

```ayu fragment
fn browser.g_order(parent: String, from: Array[Int], n0: Int, keys: Array[String]) -> Bool with Dom
```

Needs `Dom`.

Opens the op that orders a loop's elements as `from` says (see
`g_from`), if one is needed and it takes the new elements, which follow
it, then `dom_close`: `splice` when the others keep their order, `keys`
otherwise. Elements that only trade places are moved by `g_places`.

### g_join

```ayu fragment
fn browser.g_join(at: String, more: String) -> String
```

The address of a loop's element.

### g_row

```ayu fragment
fn browser.g_row[E, M](batch: Array[String], body: browser.Part[E, M], ex: E, at: String, k: String, memo: browser.Memo) -> (Array[String], browser.Memo) with Dom
```

Needs `Dom`.

Adds a loop's element to `batch` when it has a shape (its values, after
its address and key), or draws it.

### g_flush

```ayu fragment
fn browser.g_flush(batch: Array[String], template: String) with Dom
```

Needs `Dom`.

Writes the elements of `batch` (see `g_row`).

### d_each

```ayu fragment
fn browser.d_each[E, T, M](site: Int, hint_at: Int, list_reads: Int, items: Int, item: Int, equal: Option[fn(T, T) -> Bool], join_bits: Int, touched: Option[fn(E, E, T) -> Bool], join_key: Option[fn(E) -> String], let_hint: Option[fn(E) -> Array[Int]], list: fn(E) -> Array[T], key_of_item: Option[fn((E, T)) -> String], body: browser.Part[(E, T), M]) -> browser.Part[E, M]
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
fn browser.h_none() -> Array[Int]
```

A list's hint before it is set (see `ayu_update_h`): nothing set yet.

### h_sets

```ayu fragment
fn browser.h_sets(t: Array[Int]) -> Array[Int]
```

A list's hint as `update` set it: what it did to the list.

### h_gone

```ayu fragment
fn browser.h_gone[T](_list: Array[T]) -> Array[T]
```

What `update` gives of a list before it sets any of it: nothing yet.

### h_gone_at

```ayu fragment
fn browser.h_gone_at[T](gone: Array[T], list: Array[T], i: Int) -> Array[T]
```

What `update` gives of a list, `gone`, with what its place `i` holds
before it is set (nothing where there is no such place, which makes the
list worked out whole).

### program_derived

```ayu fragment
fn browser.program_derived[S, M](init: (S, Array[browser.Cmd[M]]), update: fn(S, M) -> (S, Array[browser.Cmd[M]]), derive: fn(browser.App[S, M]) -> browser.App[S, M] with Dom) -> browser.App[S, M] with Dom
```

Needs `Dom`.

`program` for an app whose page `derive` makes (what
`updates` makes of `browser.program(init, update, view)`): the page is drawn
once, by `derive`, and `view` is not called, so it need not be in the
module.

### program_derived_lean

```ayu fragment
fn browser.program_derived_lean[S, M](init: (S, Array[browser.Cmd[M]]), update: fn(S, M) -> (S, Array[browser.Cmd[M]]), derive: fn(browser.App[S, M]) -> browser.App[S, M] with Dom) -> browser.App[S, M] with Dom
```

Needs `Dom`.

`program_derived` for an app that gives no commands
(see `dispatch_lean`).

### App.derived

```ayu fragment
fn browser.App.derived[S, M](self: browser.App[S, M], root: browser.Part[S, M], changes: fn(M) -> Int) -> browser.App[S, M] with Dom
```

Needs `Dom`.

The app, updating the page from what each message
changes (`ayu.toml`'s experimental `updates` adds it).

### App.derived_inc

```ayu fragment
fn browser.App.derived_inc[S, M, E](self: browser.App[S, M], make: fn(S) -> E, step: fn(E, S, Int, Array[Array[Int]], S) -> E with Dom, hinted: Option[fn(S, M) -> ((S, Array[browser.Cmd[M]]), (Array[Array[Int]], S))], root: browser.Part[E, M], changes: fn(M) -> Int) -> browser.App[S, M] with Dom
```

Needs `Dom`.

The same, with the environment's next worked out from its last (the
lets of `view` following a list by its changes).

### App.hinted_by

```ayu fragment
fn browser.App.hinted_by[S, M](self: browser.App[S, M], hinted: fn(S, M) -> ((S, Array[browser.Cmd[M]]), (Array[Array[Int]], S))) -> browser.App[S, M]
```

The app, with `update` also saying what each message did to the lists
the page's loops go through.

### App.derived_env

```ayu fragment
fn browser.App.derived_env[S, M, E](self: browser.App[S, M], make: fn(S) -> E, root: browser.Part[E, M], changes: fn(M) -> Int) -> browser.App[S, M] with Dom
```

Needs `Dom`.

The same, of a page drawn from an environment `make` works out from the
state (with `view`'s lets), once for each state.

### d_diff

```ayu fragment
fn browser.d_diff[T: Eq](old: Array[T], new: Array[T]) -> browser.Delta[T]
```

The elements between the longest common start and end of `old` and `new`.

### d_seen

```ayu fragment
fn browser.d_seen[T: Eq](old: Array[T], new: Array[T]) -> (Array[Int], Array[T])
```

What became of the list `old`, now `new`, as a hint and what it gives of
the old list (see `d_hinted`): found by comparing their elements, most of
which are the same ones.

### d_hinted

```ayu fragment
fn browser.d_hinted[T: Eq](given: Array[T], new: Array[T], hints: Array[Array[Int]], at: Int) -> browser.Delta[T]
```

The change to a list, now `new`, from what `update` said it did to the
list `at` of `hints` and gave of the old one (`given`, see
`ayu_update_h`): `[0]` kept it; `[1, i, j, ...]` set elements `i`, `j`
..., `given` holding what each held before; `[2]` pushed one; `[4]` made
it anew; anything else, `given` is the old list, and the change is found
by `d_diff`.

### d_same

```ayu fragment
fn browser.d_same[T](list: Array[T]) -> browser.Delta[T]
```

No change, to a list like `list`.

### d_filter

```ayu fragment
fn browser.d_filter[T](d: browser.Delta[T], keep: fn(T) -> Bool with e) -> browser.Delta[T] with e
```

Needs `e`.

`filter(keep)` of a list, as a change to it.

### d_map

```ayu fragment
fn browser.d_map[T, U](d: browser.Delta[T], f: fn(T) -> U with e) -> browser.Delta[U] with e
```

Needs `e`.

`map(f)` of a list, as a change to it.

### sum_of

```ayu fragment
fn browser.sum_of[T](list: Array[T], h: fn(T) -> Int with e) -> Int with e
```

Needs `e`.

`sum_by(groups, key, value)` of a list, from what it was before a change.
The sum of `h` over `list`.

### d_sum

```ayu fragment
fn browser.d_sum[T](d: browser.Delta[T], h: fn(T) -> Int with e) -> Int with e
```

Needs `e`.

How a change moves a sum of `h`: `h` of what came, less `h` of what went.

### d_sum_by

```ayu fragment
fn browser.d_sum_by[T](sums: Array[Int], d: browser.Delta[T], key: fn(T) -> Int with e, value: fn(T) -> Int with e) -> Array[Int] with e
```

Needs `e`.

How a change moves the sums of `value` by `key`: each key's sum, with
what came added and what went taken away.

### s_lazy

```ayu fragment
fn browser.s_lazy[T](list: Array[T]) -> browser.Sorted[T]
```

`list`, to be sorted when a change first needs it.

### top_k

```ayu fragment
fn browser.top_k[T](list: Array[T], k: Int, cmp: fn(T, T) -> Int with e) -> Array[T] with e
```

Needs `e`.

The first `k` of `list` by `cmp`, as `list.sort_by(cmp).take(k)` gives
them (equal ones in the order of the list), going through it once.

### s_from

```ayu fragment
fn browser.s_from[T](sorted: Array[T]) -> browser.Sorted[T]
```

`sorted`, already in order, as runs of 64.

### d_top

```ayu fragment
fn browser.d_top[T: Eq](s: browser.Sorted[T], top: Array[T], d: browser.Delta[T], cmp: fn(T, T) -> Int with e, k: Int) -> Option[(browser.Sorted[T], Array[T])] with e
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
fn browser.s_window[T](s: browser.Sorted[T], from: Int, n: Int) -> Array[T]
```

The `n` elements from `from` on of a sorted list kept as runs, in order,
as `window` gives them: the runs before `from` are passed by their
lengths, so this costs the number of runs and `n`.

### s_take

```ayu fragment
fn browser.s_take[T](s: browser.Sorted[T], k: Int) -> Array[T]
```

The first `k` of a sorted list kept as runs, in order.

### d_sorted

```ayu fragment
fn browser.d_sorted[T: Eq](s: browser.Sorted[T], d: browser.Delta[T], cmp: fn(T, T) -> Int with e) -> Option[browser.Sorted[T]] with e
```

Needs `e`.

`sort_by(cmp)` of a list, from what it was before a change, as runs;
`None` when an element comes in equal by `cmp` to one there, whose order
only the list knows (sort_by keeps equal ones in the list's order).

### pos_make

```ayu fragment
fn browser.pos_make[T](list: Array[T], keep: fn(T) -> Bool with e) -> (Array[T], browser.Flags) with e
```

Needs `e`.

`list.filter(keep)`, kept with which elements it keeps.

### pos_step

```ayu fragment
fn browser.pos_step[T](kept: Array[T], flags: browser.Flags, new: Array[T], changed: Bool, hints: Array[Array[Int]], at: Int, keep: fn(T) -> Bool with e) -> Option[(Array[T], browser.Flags, Array[Int])] with e
```

Needs `e`.

The filtered list after what `update` said it did to the list (the hint
`at`), and what that did to the filtered list, by place: `[0]` nothing,
`[1, p, ...]` set places `p` ..., `[5, op, p, op, p, ...]` in order,
each op 0 to set place `p`, 1 to put an element in at `p`, 2 to take
the one at `p` out. None when it must be worked out whole.

### pos_make_runs

```ayu fragment
fn browser.pos_make_runs[T](list: Array[T], keep: fn(T) -> Bool with e) -> (browser.Sorted[T], browser.Flags) with e
```

Needs `e`.

`pos_make` for a filter only a window reads, kept as runs (see
`Sorted`), so that a change copies one run and the list of runs, not
the filter (which the last environment still holds).

### pos_step_runs

```ayu fragment
fn browser.pos_step_runs[T](kept: browser.Sorted[T], flags: browser.Flags, new: Array[T], changed: Bool, hints: Array[Array[Int]], at: Int, keep: fn(T) -> Bool with e) -> Option[(browser.Sorted[T], browser.Flags, Array[Int])] with e
```

Needs `e`.

`pos_step` for a filter kept as runs.
