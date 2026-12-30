<!-- Made by `ayu docs` from src/std/browser; edit the `///` comments there. -->

# std/browser

**Runs only in a browser:** what starts an app needs `Dom`, which only a page has.

std/browser: apps that run in a browser (SPEC §10.4). What they show is
std/html's.

```ayu fragment
import "std/browser"
import "std/html"

struct Counter derives With { n: Int }

impl Counter {
  fn add(self) -> Counter = self.with(n: self.n + 1)

  fn view(self) -> html.Html[Counter] =
    <button onclick=${self.add()}>${self.n}</button>
}

pub fn main() -> browser.App[Counter] with Dom =
  browser.page_app(Counter { n: 0 }, Counter.view, fn(c, _) { c })
```

An app is a value, a page made from it (`view`), and what makes the next
value when something happens: a function of the value (an operation), which
the page names where it happens. A part of a page is a value of its own
with its own page and operations, kept in a field.

`view` is pure: it asks nothing and changes nothing. An operation that needs
more than the value says `with Dom`, and calls it: `browser.fetch`, a call to
the page's server; `browser.after`, a timer; `browser.go`, another page. What
comes back comes to the part that asked. What a page hears for as long as it
is shown (`browser.every`, a clock) is placed in it.

An app starts only in a browser: what starts one needs `Dom`, which a
program run elsewhere does not have. `browser.trial` uses its page in a
test, without a browser.

## Types

### App

```ayu fragment
pub struct App[S] {
  state: S
  // The page as `view` drew it; nothing in an app whose page has code of its
  // own (`live`).
  page: html.Html[S]
  view: fn(S) -> html.Html[S]
  live: Option[Live[S]]
  // What is called when the address changes, with the address's text: parsed
  // here, so that a page that does not hear its address carries no parser.
  opened: Option[fn(S, String) -> Option[S] with Dom]
  // The next value from what the JavaScript sent, as JSON text, or why not.
  from_js: Option[fn(S, String) -> Result[(fn() -> S with Dom), String]]
  // What the app waits for, a timer or an answer. An entry goes once it is
  // answered or cancelled.
  waiting: Array[Awaited[S]]
  // The number of the next thing waited for.
  next_id: Int
  // How the value is written out and read back across a reload, for an app
  // that keeps it (`keep_on_reload`).
  keeper: Option[Keeper[S]]
}
```

An app that runs in the browser: its value `S`, and what it shows of it.
`page_app` makes one; it is what `main` returns with `Dom`. The page keeps
it and gives it back with each event, through `ayu_dispatch`, which the
compiler adds.

### Keeper

```ayu fragment
pub struct Keeper[S] {
  write: fn(S) -> String
  read: fn(String) -> Option[S]
}
```

A value written as JSON, and read back if it still reads.

### Storage

```ayu fragment
pub opaque struct Storage {}
```

What `local_storage` gives.

### Navigator

```ayu fragment
pub opaque struct Navigator {}
```

What `navigator` gives.

### Clipboard

```ayu fragment
pub opaque struct Clipboard {}
```

What `navigator().clipboard()` gives.

### Listener

```ayu fragment
pub opaque struct Listener[S]
```

Something a page listens to while it shows it: a clock's tick, a key
pressed anywhere, the window's size, the server's events. It is placed in
a page by a `${...}`, shows nothing, and stops when the page no longer
has it, so nothing goes on that the page does not say (SPEC §10.4,
"Listening"):

```ayu fragment
fn view(self) -> html.Html[Clock] =
  <div>
    <p>${self.seconds} s</p>
    $if self.running { ${browser.every(1000, Clock.tick)} }
  </div>
```

Its operation makes the next value of the part whose page has it, from the
value there is when it is heard.

### Job

```ayu fragment
pub opaque struct Job derives Eq
```

A job that `run` started. The part that started it keeps it, to stop it:

```ayu fragment
fn picked(self, file: html.File) -> Editor with Dom {
  let job = browser.run(fn() { upload(file) }, Editor.uploaded)
  self.with_sending(Some(job))
}

fn cancel(self) -> Editor with Dom {
  match self.sending {
    Some(job) => job.cancel()
    None => {}
  }
  self.with_sending(None)
}
```

### Trial

```ayu fragment
pub opaque struct Trial[S]
```

An app used in a test, without a browser: it finds what a person would on
its page, by the name they would read, does what they do, and waits
without waiting (SPEC §10.4, "Testing an app").

```ayu fragment
test "a search asks once the typing stops" with Dom {
  let t = browser.trial(App.new(), App.view, App.opened, "/")
    .fill("Search", "milk")
    .wait(300)
  assert_eq(t.asked(), ["GET /search?q=milk"])
  let t = t.answer(api.search(), Ok(["Milk"]))
  assert(t.text().contains("Milk"))
}
```

Each step gives the app after it, so two ways on from one page are two
uses of one value. A step for which the page has nothing (no button of that
name) fails the test, and says what the page has.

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

## Functions

### to_js

```ayu fragment
fn browser.to_js[Out: json.ToJson + PIIFree](value: Out) with Dom
```

Needs `Dom`.

Hands `value` to the page's JavaScript, as JSON, once the event that calls
this is over: its `onEmit` gets it (SPEC §10.4, "An app and the page's
JavaScript"). A type that holds a `PII` or a `Secret`, at any depth, is a
type error: hand over the fields the JavaScript needs, or `expose()` what
is meant to leave.

### download

```ayu fragment
fn browser.download(name: String, mime: String, bytes: Bytes) with Dom
```

Needs `Dom`.

Hands the browser `bytes` to save as a file named `name`, of type `mime`
(`"text/csv"`): a file the page made, such as a report. The bytes go to
the browser as they are, without text or base64.

### go

```ayu fragment
fn browser.go(path: String) with Dom
```

Needs `Dom`.

Takes the page to `path`, a path of its own server (`"/orders/7"`), as a
`link` does, once the event that calls this is over: the address changes
and the browser's back goes to where it was, without loading a page. The
app's `opened` hears the new one, and the page it draws is shown from its
top, or from the element a `#` in the path names. A path that is not the
page's own server's (another host, `//host`) is refused.

### replace

```ayu fragment
fn browser.replace(path: String) with Dom
```

Needs `Dom`.

`go`, but in place of where the page is: back does not come here again.
For an address that only says the same place another way (a search
typed into the address).

### focus

```ayu fragment
fn browser.focus(id: String) with Dom
```

Needs `Dom`.

Puts the focus on the element of the app whose `id` is `id`, scrolling to
it where it is out of sight. The page is drawn first, so it may be an
element that the same event brings:

```ayu fragment
fn edit(self) -> Title with Dom {
  browser.focus("title")
  self.with_editing(true)
}
```

An `input`, a `button` or a link takes the focus; another element, such as
a heading, takes it with `tabindex="-1"`. Where there is no such element,
or it does not take the focus, nothing happens and the browser's console
says so.

### scroll_to

```ayu fragment
fn browser.scroll_to(id: String) with Dom
```

Needs `Dom`.

Scrolls the page, and whatever scrolls inside it, until the element of the
app whose `id` is `id` is in view, its top at the top where there is room.
The page is drawn first, as for `focus`.

It moves at once, unless the page's CSS says `scroll-behavior: smooth`.
Where there is no such element nothing happens, and the browser's console
says so.

### reset

```ayu fragment
fn browser.reset(id: String) with Dom
```

Needs `Dom`.

Puts the form of the app whose `id` is `id` back as its page draws it:
what was typed, checked and picked in it is gone. An input with a `value`
has that again, and any other is empty. For a form read when it is sent
(`ayu:onform`), once what it held is saved.

Sending a form does not do it, so what was typed is still there when the
save fails. The page is drawn first, as for `focus`. Where there is no such
form nothing happens, and the browser's console says so.

### local_storage

```ayu fragment
fn browser.local_storage() -> browser.Storage
```

The browser's `localStorage`: texts kept by a key for this site, which are
there when the page is opened again. JavaScript of the same site reads and
writes the same ones.

```ayu fragment
fn dark(self) -> Page with Dom {
  browser.local_storage().set_item("theme", "dark")
  self.with(theme: "dark")
}

pub fn main() -> browser.App[Page] with Dom =
  browser.page_app(Page { theme: browser.local_storage().get_item("theme").unwrap_or("light") }, Page.view, Page.opened)
```

Whoever uses the browser can read and change it, so it is no place for a
secret, and what comes back may be anything. The value an app starts from
is made in `main`, so it is read there. Where the server draws the page (`pages`)
nothing is kept: `get_item` is `None` there, and the browser's own is read
once the app runs in it. A test begins with nothing kept.

### Storage.get_item

```ayu fragment
fn browser.Storage.get_item(self: browser.Storage, key: String) -> Option[String] with Dom
```

Needs `Dom`.

The text kept as `key`, if there is one. What `set_item` kept is there at once.

### Storage.set_item

```ayu fragment
fn browser.Storage.set_item(self: browser.Storage, key: String, value: String) with Dom
```

Needs `Dom`.

Keeps `value` as `key`, in place of what was. A browser that refuses (its
room is used up, or the person turned storage off) keeps nothing, and
its console says so.

### Storage.remove_item

```ayu fragment
fn browser.Storage.remove_item(self: browser.Storage, key: String) with Dom
```

Needs `Dom`.

Forgets what is kept as `key`.

### navigator

```ayu fragment
fn browser.navigator() -> browser.Navigator
```

The browser itself, JavaScript's `navigator`: its clipboard.

### Navigator.clipboard

```ayu fragment
fn browser.Navigator.clipboard(self: browser.Navigator) -> browser.Clipboard
```

The clipboard (`navigator.clipboard`).

### Clipboard.write_text

```ayu fragment
fn browser.Clipboard.write_text[S](self: browser.Clipboard, text: String, done: fn(S, Bool) -> S with Dom) with Dom
```

Needs `Dom`.

Puts `text` on the clipboard, and `done` makes the next value from the
value there is then and whether the browser did it:

```ayu fragment
fn copy(self) -> Invite with Dom {
  browser.navigator().clipboard().write_text(self.link, Invite.copied)
  self
}

fn copied(self, ok: Bool) -> Invite =
  self.with(note: if ok { "Copied" } else { "Could not copy" })
```

It is called where `fetch` is, and its answer comes back the same way.
Browsers do it on a page that came over HTTPS (or from `localhost`),
right after a click or a key; otherwise `done` hears `false`.

### after

```ayu fragment
fn browser.after[S](ms: Int, op: fn(S) -> S with Dom) with Dom requires ms >= 0
```

Needs `Dom`.

Requires `ms >= 0`.

Once `ms` milliseconds have passed, `op` makes the next value from the
value there is then. It is called where `fetch` is, and comes back the
same way: to the part that called it, unless that has gone.

```ayu fragment
fn saved(self) -> Editor with Dom {
  browser.after(3000, Editor.quiet)
  self.with_said("saved")
}
```

### debounce

```ayu fragment
fn browser.debounce[S](ms: Int, op: fn(S) -> S with Dom) with Dom requires ms >= 0
```

Needs `Dom`.

Requires `ms >= 0`.

`after`, but called again before the time is over, it starts again: `op`
runs once, when nothing called this for `ms` milliseconds. For a search
as one types:

```ayu fragment
fn typed(self, text: String) -> Search with Dom {
  browser.debounce(300, Search.load)
  self.with_text(text)
}
```

What starts again is the same operation of the same part: two parts, or
two operations of one, do not stop each other's.

### debounce_as

```ayu fragment
fn browser.debounce_as[S](ms: Int, op: fn(S) -> S with Dom, name: String) with Dom requires ms >= 0
```

Needs `Dom`.

Requires `ms >= 0`.

`debounce`, of the operation called `name`. (Written by the compiler,
which knows the name.)

### every

```ayu fragment
fn browser.every[S](ms: Int, op: fn(S) -> S with Dom) -> browser.Listener[S] requires ms > 0
```

Requires `ms > 0`.

Runs `op` every `ms` milliseconds.

### page_key

```ayu fragment
fn browser.page_key[S](key: String, op: fn(S) -> S with Dom) -> browser.Listener[S]
```

Runs `op` when `key` (as the browser names it: "Escape", "ArrowUp", "k")
is pressed, wherever the focus is on the page.

### window_size

```ayu fragment
fn browser.window_size[S](op: fn(S, Int, Int) -> S with Dom) -> browser.Listener[S]
```

Runs `op` with the window's width and height, in CSS pixels: once when it
starts, so a page can lay out for the window it is in, and after each
change.

### events

```ayu fragment
fn browser.events[S, Req: http.Asked, Ev: json.FromJson](endpoint: http.Events[Req, Ev], req: Req, op: fn(S, Ev) -> S with Dom) -> browser.Listener[S]
```

Runs `op` with each event that `endpoint` of the page's own server sends
for `req` (server-sent events, SPEC §10.6): the browser connects when it
starts, connects again if the connection drops, and closes it when it
stops. An event that does not read as an `Ev` is dropped.

```ayu fragment
<main>${browser.events(api.changes(), (), Board.changed)}</main>
```

### listening

```ayu fragment
fn browser.listening[S, M](l: browser.Listener[S], now: S, whole: fn(S) -> M) -> html.Html[M]
```

`l` where a page has it, whose value is `now` and which gives `whole` of
the next one. (Written by the compiler.) It is a `<template>`, which may be
anywhere in a page and shows nothing.

### listening_if

```ayu fragment
fn browser.listening_if[S, M](l: Option[browser.Listener[S]], now: S, whole: fn(S) -> M) -> html.Html[M]
```

`listening`, or a `<template>` that listens to nothing: one element either
way, so that what is beside it stays. (Written by the compiler.)

### page_app

```ayu fragment
fn browser.page_app[S](first: S, view: fn(S) -> html.Html[S], opened: fn(S, url.Url) -> S with Dom) -> browser.App[S] with Dom
```

Needs `Dom`.

An app: its value starts at `first`, `view` draws it, and an event gives
the next value (SPEC §10.4). `opened` gives the value for the page's
address: once when it starts, and each time it changes, whether by back or
forward, a `link`, or `go`. One that has a single page gives back what it is
given: `fn(a, _) { a }`.

### page_app_of

```ayu fragment
fn browser.page_app_of[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom, opened: fn(S, url.Url) -> S with Dom) -> browser.App[S] with Dom
```

Needs `Dom`.

`page_app`, of a page with code of its own to draw it, to change what
differs between two values, and to find what an element listens to
(`src/parts.rs` writes them).

### page_app_here

```ayu fragment
fn browser.page_app_here[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom) -> browser.App[S] with Dom
```

Needs `Dom`.

`page_app_of`, where `opened` gives back what it is given: nothing reads
the address.

### page_app_still

```ayu fragment
fn browser.page_app_still[S](first: S, draw: fn(S, String, String) with Dom, fix: fn(S, S, String, String, String, Int) with Dom, heard: fn(S, Array[String], String) -> html.Html[S] with Dom) -> browser.App[S] with Dom
```

Needs `Dom`.

`page_app_here`, where no event asks for anything either (see
`dispatch_lean`).

### App.js

```ayu fragment
fn browser.App.js[S, In: json.FromJson](self: browser.App[S], op: fn(S, In) -> S with Dom) -> browser.App[S]
```

The app, also hearing from the page's JavaScript (SPEC §10.4, "An app
and the page's JavaScript") in a type of its own: `In`, what the
JavaScript sends (`app.send(...)`), from which `op` makes the next value.
What does not read as an `In` is refused: `send` throws. What the app has
to say to the JavaScript is `to_js`.

### App.keep_on_reload

```ayu fragment
fn browser.App.keep_on_reload[S: json.ToJson + json.FromJson](self: browser.App[S]) -> browser.App[S]
```

The app, keeping its value when the page reloads under `ayu dev`
(SPEC §10.6): before the reload the value is written as JSON, and after
it the app starts from it if it still reads as an `S` (the type may have
changed with the code; then it starts from `first`). A form stays filled
in while the code under it changes. Outside `ayu dev` it does nothing.

### pages

```ayu fragment
fn browser.pages[P, S](routes: http.Routes[Clock, Spawn, e], parse: fn(url.Url) -> Option[P], page: String, app: fn() -> browser.App[S] with Dom) -> http.Routes[Clock, Spawn, e] requires page.contains("<div id=\"app\"></div>")
```

Requires `page.contains("<div id=\"app\"></div>")`.

`routes`, with the pages of the web app `app` as `Routes.pages` has them,
each drawn by the server: the HTML that comes first already shows what
the address is for, and the app goes on from it once its module has come.

`app` gives the app, as the page's own `main` does. The server starts it
at the address asked for, and answers what `opened` asks (`browser.fetch`
of a GET) from `routes`, with the cookies and the other headers of the
request. The answers are sent with the HTML, and in the browser they are
what the same `opened` gets, so nothing is asked twice. What else an app
does (`browser.run`, a timer, `every`, an event of the server) starts in
the browser.

What is asked together is answered at the same time, and a page waits a
second at most for all of it: a handler that takes longer is cancelled,
the page comes as it is before that answer ("Loading"), and the browser
asks. So it is with a handler that fails or answers a 5xx, and with an
answer that is no JSON.

```ayu fragment
pub fn shop() -> browser.App[Shop] with Dom = browser.page_app(first(), Shop.view, Shop.opened)

let site = browser.pages(routes, Place.parse, index, shop)
```

### fetch

```ayu fragment
fn browser.fetch[S, Req: http.Asked, Res: json.FromJson](endpoint: http.Endpoint[Req, Res], req: Req, done: fn(S, Result[Res, http.Error]) -> S with Dom) with Dom
```

Needs `Dom`.

Asks `endpoint` of the page's own server for `req`, once the event that
calls it is over, and when the answer comes, `done` makes the next value
from the value there is then (not the one there was when it was asked:
what was typed in the meantime stays) and what came back. It is called
by an event of an app made with `page_app`, or by its `opened`: the event
runs when it happens, and the answer goes back to the part that asked,
where it was placed. If that place goes first (the page left, the field now
another variant), a GET is cancelled at once, and another method's answer
is dropped.

```ayu fragment
fn load(c: Counter) -> Counter with Dom {
  browser.fetch(api.count(), (), fn(now: Counter, r: Result[Int, http.Error]) -> Counter {
    match r {
      Ok(n) => now.with(n: Loaded(n))
      Err(e) => now.with(n: Failed(e.message))
    }
  })
  c.with(n: Loading)
}
```

A GET of an endpoint from the same place as one still waited for stands
in for it: the older is cancelled, so its answer never comes last. Other
methods are never cancelled: the server may have done them already.

### run

```ayu fragment
fn browser.run[S, T](job: fn() -> T with Net, Clock, Spawn, done: fn(S, T) -> S with Dom) -> browser.Job with Dom
```

Needs `Dom`.

Starts `job`, once the event that calls this is over, and when it has
ended, `done` makes the next value from the value there is then and what
the job gave. For calls that follow one another, each using what the one
before gave: the job is written straight down, waits at each call (`call`,
or `http.client()` for another server), and the page goes on meanwhile.

```ayu fragment
fn picked(self, file: html.File) -> Editor with Dom {
  browser.run(fn() { upload(file) }, Editor.uploaded)
  self.with_saving(true)
}
```

Calls that do not need each other go at the same time with `spawn`, and
`http.join` waits for each; `sleep` and `school(deadline: d)` work, too:

```ayu fragment
fn load(id: Int) -> Result[Loaded, http.Error] with Net, Spawn {
  let c = spawn browser.call(customer(), http.Path(At { id: id }))
  let o = spawn browser.call(orders(), http.Path(At { id: id }))
  Ok(Loaded { customer: http.join(c)?, orders: http.join(o)? })
}
```

Tasks of a page take turns where they wait: what they compute is not done
at the same time. The job sees no value of the page, so what it was started with is all it
has. It is called where `fetch` is, and its answer comes back the same
way. A job goes on to its end when its place has gone; only `done` is not
called then. In a browser that cannot wait inside a page's module (no
JSPI), each call in it is an `Err`.

What it gives is the job, to stop it before its end (`Job`'s `cancel`).

### Job.cancel

```ayu fragment
fn browser.Job.cancel(self: browser.Job) with Dom
```

Needs `Dom`.

Stops the job, as `cancel` of a task does (SPEC §8.2): the call it waits
for is given up, every later wait in it is an `Err` that says
`cancelled`, and so in the tasks it started. Its `done` is not called,
even if the job gives something: what the page shows next is what the
event that stops it says. What the server was sent already is not taken
back. A job that has ended stays as it is.

### call

```ayu fragment
fn browser.call[Req: http.Asked, Res: json.FromJson](endpoint: http.Endpoint[Req, Res], req: Req) -> Result[Res, http.Error] with Net
```

Needs `Net`.

Asks `endpoint` of the page's own server for `req`, in a job (`run`), and
waits for the answer: `Ok` with what came back, or `Err` with why not. The
network failing is status 0.

### run_job

```ayu fragment
fn browser.run_job(job: fn() -> fn() with Dom with Net, Clock, Spawn) -> fn() with Dom with Net, Clock, Spawn
```

Needs `Net`, `Clock` and `Spawn`.

Runs a job for the page, which holds what it gives until the app takes
it. (Called by what the compiler writes, `ayu_job`.)

### run_job_apart

```ayu fragment
fn browser.run_job_apart(job: fn() -> fn() with Dom with Net, Clock, Spawn) -> fn() with Dom with Net, Clock, Spawn
```

Needs `Net`, `Clock` and `Spawn`.

`run_job`, in a task of its own, which the page can cancel: for an app
that stops jobs (`Job`'s `cancel`).

### dispatch

```ayu fragment
fn browser.dispatch[S](app: browser.App[S], handler: Int) -> browser.App[S] with Dom
```

Needs `Dom`.

Handles the event of handler `handler` (counted in the order `show` drew
them): makes the next value and shows its page. A handler below 0 is
`dispatch_derived`'s.

### dispatch_derived

```ayu fragment
fn browser.dispatch_derived[S](app: browser.App[S], handler: Int) -> browser.App[S] with Dom
```

Needs `Dom`.

`dispatch`, for a page with code of its own. -1 is what the JavaScript
sent; -2 what the app waited for: the number of a timer that ran out, or of
a call with `\n`, its status, `\n` and the body; -3 the page's address, as
`url <address>`; -4 a value kept across a reload, and -5 asks for the value
to keep; -6 an event, `event\naddress` and what it says. -7 is a call whose
body came as bytes: its number, `\n`, its status, `\n`, and how many bytes
the host holds, which `dom_take` takes. -8 is the same for a body of JSON,
handed over as its bytes so that it is not made a string first. -9 is a job
(`run`) that ended: its number. -10 is one that was stopped (`cancel`) and
has ended: what it gave goes nowhere.

### dispatch_lean

```ayu fragment
fn browser.dispatch_lean[S](app: browser.App[S], handler: Int) -> browser.App[S] with Dom
```

Needs `Dom`.

`dispatch_derived` for an app that asks for nothing, listens to nothing,
hears nothing from JavaScript and keeps no value over a reload (the
compiler sees that it does not): only its page's events come, and one only
changes the page.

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

### g_nodes_patch

```ayu fragment
fn browser.g_nodes_patch[M](a: Array[html.Html[M]], b: Array[html.Html[M]], at: String, parent: String, i: Int) with Dom
```

Needs `Dom`.

Changes what differs between `a`, drawn at `at` as children of `parent`
from the `i`th on, and `b`.

### g_tree_at

```ayu fragment
fn browser.g_tree_at[M](h: html.Html[M], segs: Array[String]) -> html.Html[M]
```

What the element at `segs` in `h` listens to.

### g_rows

```ayu fragment
fn browser.g_rows[T](xs: Array[T], key: fn(T, Int) -> String, draw: fn(T, String, String) with Dom, at: String, shape_of: fn(T) -> String, values: fn(T) -> String) with Dom
```

Needs `Dom`.

Draws a loop's elements.

### g_shaped

```ayu fragment
fn browser.g_shaped(pieces: Array[String]) -> String
```

A shape put together from `pieces`: none where one of them is empty, a
part's page that has no one shape.

### g_rows_patch

```ayu fragment
fn browser.g_rows_patch[T](a: Array[T], b: Array[T], same: Bool, key0: fn(T, Int) -> String, key1: fn(T, Int) -> String, draw: fn(T, String, String) with Dom, fix: fn(T, T, String, String, String, Int) with Dom, at: String, parent: String, alone: Bool, touched: fn(T) -> Bool, shape_of: fn(T) -> String, values: fn(T) -> String, gone: fn(String, Array[Int], Array[String]) with Dom) with Dom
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

### g_row_in

```ayu fragment
fn browser.g_row_in[T, K: html.KeyValue + Eq](xs: Array[T], key: fn(T, Int) -> String, segs: Array[String], all: Array[T], k: fn(T) -> K) -> Option[T] with Dom
```

Needs `Dom`.

`g_row_of`, of a loop whose elements are parts: `all` is the list that
holds them, and `k` gives an element's key there. Where two elements of
it have the key, an event of either changes nothing, and the console says
so.

### trial

```ayu fragment
fn browser.trial[S](first: S, view: fn(S) -> html.Html[S], opened: fn(S, url.Url) -> S with Dom, path: String) -> browser.Trial[S] with Dom
```

Needs `Dom`.

The app `page_app(first, view, opened)` makes, on the page at `path`.

### Trial.value

```ayu fragment
fn browser.Trial.value[S](self: browser.Trial[S]) -> S
```

The app's value.

### Trial.html

```ayu fragment
fn browser.Trial.html[S](self: browser.Trial[S]) -> String
```

Its page, as HTML text.

### Trial.text

```ayu fragment
fn browser.Trial.text[S](self: browser.Trial[S]) -> String
```

The text of its page, as one reads it: a space between elements.

### Trial.asked

```ayu fragment
fn browser.Trial.asked[S](self: browser.Trial[S]) -> Array[String]
```

The requests to the server not answered yet, in order: the method and
the address, and the body after a space where there is one.

### Trial.title

```ayu fragment
fn browser.Trial.title[S](self: browser.Trial[S]) -> String
```

The page's title, as its `<title>` says it; `""` where it has none.

### Trial.did

```ayu fragment
fn browser.Trial.did[S](self: browser.Trial[S]) -> Array[String]
```

What the app had the browser do besides (`browser.go`, `focus`, `to_js`),
in order: `go /orders`, `focus title`, `to_js {"id":1}`, `write_text
https://example.com/i/42`.

### Trial.act

```ayu fragment
fn browser.Trial.act[S](self: browser.Trial[S], op: fn(S) -> S with Dom) -> browser.Trial[S] with Dom
```

Needs `Dom`.

The app after `op`, an operation no button is for: what the page's
JavaScript sends, say.

```ayu fragment
page.act(fn(b) { b.heard(RunKey) })
```

### Trial.visit

```ayu fragment
fn browser.Trial.visit[S](self: browser.Trial[S], path: String) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Goes to `path`, as a link does.

### Trial.click

```ayu fragment
fn browser.Trial.click[S](self: browser.Trial[S], name: String) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Presses the button, or follows the link, named `name`: by its
`aria-label` or its text, or its `id`. A button that sends a form sends it.

### Trial.fill

```ayu fragment
fn browser.Trial.fill[S](self: browser.Trial[S], name: String, text: String) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Types `text` in the input named `name`, in place of what it held: by its
`<label>`, its `aria-label`, its `placeholder`, its `name` or its `id`.

### Trial.check

```ayu fragment
fn browser.Trial.check[S](self: browser.Trial[S], name: String, on: Bool) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Checks the box named `name` (as `fill` names one), or with `false`
clears it.

### Trial.press

```ayu fragment
fn browser.Trial.press[S](self: browser.Trial[S], key: String) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Presses `key` on the page: what the page listens to anywhere
(`page_key`), or else the first element that listens to it. One that
hears every key (`onkeydown=${fn(e) { ... }}`) is told what is held with
it, as `Ctrl+Enter`.

### Trial.drag

```ayu fragment
fn browser.Trial.drag[S](self: browser.Trial[S], name: String, from: (Int, Int), to: (Int, Int)) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Presses the pointer on the element named `name` (by its `aria-label`, its
text or its `id`) at `from`, moves it to `to` and lets it go. Both are
`(x, y)` from the element's top left; `to` may be outside it.

```ayu fragment
page.drag("Width", (50, 3), (300, 3))
```

### Trial.hover

```ayu fragment
fn browser.Trial.hover[S](self: browser.Trial[S], name: String, at: (Int, Int)) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Moves the pointer over the element named `name`, with nothing pressed, to
`at`, `(x, y)` from its top left.

### Trial.wait

```ayu fragment
fn browser.Trial.wait[S](self: browser.Trial[S], ms: Int) -> browser.Trial[S] with Dom requires ms >= 0
```

Needs `Dom`.

Requires `ms >= 0`.

Lets `ms` milliseconds pass: the timers that run out (`after`,
`debounce`) and the clocks the page listens to (`every`) are heard, each
at its time.

### Trial.answer

```ayu fragment
fn browser.Trial.answer[S, Req: http.Asked, Res: json.ToJson](self: browser.Trial[S], endpoint: http.Endpoint[Req, Res], with_: Result[Res, http.Error]) -> browser.Trial[S] with Dom
```

Needs `Dom`.

Answers the oldest request to `endpoint` not answered yet: with what it
gives, or with an error (`Err(http.error(503, "busy"))`; status 0 is the
network failing).

### screens

```ayu fragment
fn browser.screens[S](first: S, view: fn(S) -> html.Html[S], opened: fn(S, url.Url) -> S with Dom, texts: Array[String], depth: Int) -> Array[browser.Screen] with Dom
```

Needs `Dom`.

The pages an app reaches from `first` at the address `/`, each once, with
the shortest way to it: from each page, everything on it is used (an
`oninput` once for each of `texts`), its timers run out and what it listens
to is heard, up to `depth` steps, without a browser. This is what the app
does, not what a test happened to try (SPEC §10.8, a prototype). What the
server would answer is not known here, so what it is asked is left waiting.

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

### g_str

```ayu fragment
fn browser.g_str[H: html.MaybeText](x: H) -> String
```

A hole that is always text, as text.

### g_text_patch

```ayu fragment
fn browser.g_text_patch(a: Option[String], b: Option[String], addr: String, i: Int) -> Bool with Dom
```

Needs `Dom`.

The same for a text worked out.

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

### g_flush

```ayu fragment
fn browser.g_flush(batch: Array[String], template: String) with Dom
```

Needs `Dom`.

Writes the elements of `batch` (see `g_row`).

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
