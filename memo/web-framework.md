# Memo: a web framework whose behavior is known before it runs

> **This is a memo, not a specification.** It records ideas under discussion: none of it
> is decided, and none of it is part of the language unless it says it was tried with
> today's compiler. [SPEC.md](../SPEC.md) is the specification. What is settled here
> moves into SPEC §10.4 and §10.6 when it is built, and this memo may then be removed.

It collects a discussion of how web apps, and the markup in them, should be written in
Ayu.

## 1. The idea in one line

**Know what an app will do before it runs**: every screen it can reach, the data each
screen needs, where each line runs, and which orders of events break it, all from the
compiler, not from running the app.

This is SPEC §1's first aim applied to the user interface. The second aim, speed, follows
from the same knowledge: what the compiler knows about a page is work the page does not
do at run time.

## 2. Why now, and why in Ayu

**What changed.** Models write most of the code now; people read and check it. Writing
got cheap, and reading and checking did not. Frameworks so far were built to make writing
fast: short notations, implicit behavior, many ways to do one thing. A framework for this
time should make checking fast instead: explicit, local, verifiable, and stable, so that a
model does not write last year's API.

**What frameworks could not know.** Most of what web frameworks do at run time stands in
for facts the language does not give them:

- JavaScript cannot say that a function is pure or that a value is not changed elsewhere,
  so a framework observes, while the app runs, which values a piece of the page reads
  (signals) or re-runs everything and compares the results (a virtual DOM).
- It cannot say where code may run, so the split between server and page is written by
  hand, as an API layer and a client for it.
- It cannot say what a template's text means, so escaping is a convention with an escape
  hatch (`dangerouslySetInnerHTML`, `|safe`, `v-html`).

Ayu has these facts as types: `view` and `update` are pure (no capabilities, §6), state is
an immutable value, every effect is in a signature, the whole program is compiled at once
(§9), and contracts are proved by an SMT solver (§7.1). A framework built on them can do
at compile time what others do at run time, and some things others cannot do at all.

**The division of labor.** Let a model write in the shapes it writes well, and let the
framework check what models get wrong:

| Models write well | Models get wrong |
| --- | --- |
| shapes common in what they learned from: HTML, JSX, SQL | implicit rules and distant dependencies: effect dependency lists, hook order, stale closures, shared mutable state |
| explicit code whose facts are all in view: pure functions, every field written, exhaustive `match` | edge cases: empty, last, at the boundary, at the same time |
| repetition (a `Msg` enum, the arms of `update`) | long runs of unnamed closers (`}}`, `])`); a named end tag (`</ul>`) says what it closes |
| fixes from an error that says where, why and how, or from a counterexample | rare syntax and APIs that do not exist; mixing versions of a framework; two ways to do one thing |
| contracts | proofs (Lean proofs written with a model cost ten to twenty times the code, section 8) |

So the syntax takes the left column (markup in the shape of HTML, pure `view` and
`update`, one way, a closed vocabulary of tags and typed attributes), and the framework
takes the right one (contracts proved by SMT, no run-time signals, errors that name the
fix). The experiment in 4.1 is this loop: code written the obvious way, stopped by a
counterexample, fixed with a guard, proved.

## 3. What it should do

Three pillars. Each says what is new.

### 3.1 Every screen, known before it runs

- **Contracts on the app** (section 4): invariants of the state and of the commands,
  proved for every reachable state. Nothing else found does this for an app's own
  behavior (section 8).
- **Every reachable screen, listed.** `update` is pure and messages are an enum, so the
  states an app can reach from `init` can be explored, as §8.5 explores interleavings.
  The result is a catalog of the screens the app really reaches, including those no one
  wrote a story for (an empty list with a delete button, a form being saved twice).
- **What a change does to the screens.** `ayu diff` for the UI: "this change alters the
  screen when the cart is empty; the other 37 states render the same". This is what a
  person reviewing a model's change wants to see first.

### 3.2 One program, split by the compiler

- **Where code runs follows its capabilities.** A function `with Fs` or `with Db` runs on
  the server, one `with Dom` on the page, and the calls between them are generated.
  Tierless languages did this before (Links, Ur/Web, Eliom), and React Server Components
  do part of it; they did not become mainstream partly because the split was invisible
  and its cost hard to predict. Ayu shows the split before it runs, as `ayu caps` shows
  capabilities. A `Secret` or `PII` value on a path to the page is a compile error.
- **The data a screen needs comes from what it reads.** The compiler knows which fields
  `view` reads (section 6), so the server sends those and no others. GraphQL and Relay ask
  people to write this down as fragments; here it is derived. With `std/db` the query
  itself can follow: a list that reads `t.author.name` gets the join, and N+1 queries,
  over-fetching and missing fields cannot happen.

### 3.3 What happened can be replayed

- **A session is a list of messages.** State is one value, `update` is pure, and answers
  from the server are recorded (§12.8), so a bug report is a recording that replays
  exactly, and becomes a test.
- **Orders of answers are explored.** "The second answer came back first" and "Save was
  pressed again while saving" are explored by the deterministic scheduler (§8.5), not
  reproduced by hand.

### 3.4 Across the pillars

- A dependency's components are held by capabilities: a widget from a package cannot call
  out (no `Fetch`), and cannot read a value it was not given.
- Accessibility and translations as compile errors: an `img` without `alt`, an `input`
  without a label, a message missing in one language.
- Generated UI: a model that produces a screen at run time produces `Html[M]` as data,
  checked by its type before it is drawn, never HTML or JavaScript as text.

## 4. Contracts on the app

The app's logic is pure functions, so the contracts of §7.1 apply to it as they are. An
invariant that `init` establishes and every message keeps is **inductive**: it holds after
any sequence of messages, of any length, with no exploration. And the proof is about
`update` itself, so "the button is disabled while saving" is not enough: a message can
come from an old page, a keyboard shortcut or a test, and `update` must guard it.

### 4.1 Tried with today's verifier

The two functions below, written the obvious way, were refuted by `ayu check --verify` one
counterexample at a time, each of them a bug real apps have:

| Counterexample from Z3 | The bug |
| --- | --- |
| `m = Model { items: [], selected: -1 }, msg = Select(-2)` | a row out of range can be selected |
| `m = Model { items: (30613 items), selected: 30612 }, msg = DeleteLast` | deleting the selected last row leaves the selection past the end |
| `m = Form { draft: "A", saving: true }, msg = Submit` | pressing Submit while saving sends the form twice |

With the guards below, both contracts are proved, with nothing added to the language:

```ayu
struct Model { items: Array[String], selected: Int }

enum Msg { Select(Int), DeleteLast, Add(String) }

fn update(m: Model, msg: Msg) -> Model
  requires m.selected >= -1 && m.selected < m.items.len()
  ensures result.selected >= -1 && result.selected < result.items.len()
{
  match msg {
    Select(i) if i >= -1 && i < m.items.len() => Model { items: m.items, selected: i },
    Select(_) => m,
    DeleteLast => {
      let items = m.items.pop()
      Model { items: items, selected: if m.selected < items.len() { m.selected } else { items.len() - 1 } }
    },
    Add(s) => Model { items: m.items.push(s), selected: m.selected },
  }
}

struct Form { draft: String, saving: Bool }

enum FormMsg { Typed(String), Submit, Saved }

enum Cmd { Nothing, Save(String) }

fn update_form(m: Form, msg: FormMsg) -> (Form, Cmd)
  // never sends an empty draft, and never sends while a save is in flight
  ensures match result {
    (_, Save(text)) => text != "" && !m.saving,
    (_, Nothing) => true,
  }
{
  match msg {
    Typed(s) => (Form { draft: s, saving: m.saving }, Nothing),
    Submit if m.draft != "" && !m.saving => (Form { draft: m.draft, saving: true }, Save(m.draft)),
    Submit => (m, Nothing),
    Saved => (Form { draft: "", saving: false }, Nothing),
  }
}

pub fn main() {}
```

### 4.2 The layers

| Layer | Example | Checked by | Today |
| --- | --- | --- | --- |
| State | the selection is in range; a total is not negative | Z3, for every reachable state | works (4.1) |
| Commands | no save while one is in flight; at most one request waiting | Z3 | works (4.1) |
| The boundary | `NewTodo { text } where text.trim().len() > 0`: the page never sends a request the server would refuse | Z3, at the call that builds it | needs `where` on types *(later, §7.1)* |
| The screen | while saving, the submit button is disabled; an error is shown when there is one | exploring states and rendering them | needs a way to name parts of a view |
| Orders of events | answers in any order leave the state valid | the deterministic scheduler (§8.5) | needs commands (§10.6, stage 2) |

The boundary row is the strongest: the page and the server share the type, so validation
written once is proved to agree on both sides, and forms cannot drift from the API.

### 4.3 What the language needs for it

1. **`where` on a type** (§7.1, *(later)*), so that `struct Model { ... } where ...` states
   the invariant once and the framework checks that `init` establishes it and `update`
   keeps it, without `requires` and `ensures` on every function.
2. **A way for a contract to name a part of a view**, by something the type checker knows
   rather than an id string. This ties the contracts to the template syntax (section 5).
3. **Verifying functions with closures.** Today a function that uses closures is reported
   as not checked (§7.1), and `update` often maps and filters arrays. The prelude's
   higher-order array functions need contracts the verifier can use.

## 5. The template syntax

### 5.1 Direction: markup as an expression

Markup is an expression in an Ayu source file, in the shape of HTML, with Ayu's own `if`,
`match` and `for` inside it:

```ayu later
fn view(m: Model) -> Html[Msg] =
  <main class="todos">
    <h1>Todos ({m.items.len()})</h1>
    <input value={m.draft} oninput={Typed} placeholder="What next?" />
    <button onclick={Add} disabled={m.draft == ""}>Add</button>
    {if m.items.is_empty() {
      <p class="empty">Nothing to do.</p>
    } else {
      <ul>
        {for t in m.items key t.id {
          <li class={if t.done { "done" } else { "" }}>
            <a href={item_url(t.id)}>{t.text}</a>
            {toggle(t)}
          </li>
        }}
      </ul>
    }}
  </main>
```

The test that chose it: people rarely write Ayu now, models do, and people read it. The
syntax is judged by how easily a person understands it in review. This shape shows the
page's structure as it will appear, uses the same `if` and `for` as the rest of the
program, accepts HTML pasted from a design, and is the shape models write most reliably
(JSX).

A `<` where an expression starts is always a tag: generics use `[T]` (§2), so the
ambiguity of TypeScript's `.tsx` (`<T>(x) => x`) does not arise.

### 5.2 Strict going in, standard coming out

- **Input: a well-formed subset of HTML.** Every element is closed or self-closing
  (`<input ... />`); an attribute's value is `"text"` or `{expression}`; no end tag is
  implied and no element is moved (HTML5's error recovery, such as a `<p>` closing the one
  before it, is not in the grammar); characters are written as UTF-8, with at most a few
  named references. A mistake is a compile error, not a page the browser repairs. It is
  read in one pass, left to right, without backtracking, as §2 asks.
- **Content rules are checked**: a `div` inside a `p`, an `li` outside a list, an `img`
  without `alt`.
- **Output: standard HTML5** (no end tag for `input`, and so on).
- `<script>` and `<style>` take raw text and have no holes.

### 5.3 Static parts and holes

The meaning is fixed so that a template is **a tree of a fixed shape with typed holes**,
never a chain of function calls (what React's JSX compiles to). The shape is guaranteed by
the grammar, not found by an optimizer: with function calls (`html.div([...], [...])`
today), a helper or an `Array` built by `concat` makes the shape a run-time value, and the
page falls back to comparing trees without the author being able to see that it did.

| Hole | Example | Takes | Updated by |
| --- | --- | --- | --- |
| text | `{t.text}` | `Show` or `String` | setting a text node |
| attribute | `class={c}`, `disabled={b}` | a type per attribute: `String`, `Bool`, `Url` for `href` and `src` | setting the attribute |
| event | `onclick={Add}` | `M`, or `fn(String) -> M` for input | nothing to draw |
| choice | `{if ...}`, `{match ...}` | a template in each branch | replacing the subtree when the branch changes |
| list | `{for t in xs key t.id {...}}` | a template per element | matching elements by key |
| part | `{toggle(t)}`, `{body}` | `Html[M]` | the part's own template |

Not in the grammar, since each would make the shape a run-time value: a tag name from an
expression, spreading a set of attributes, and text inserted as HTML (only a named escape
hatch, `html.unsafe_raw`, as `db.unsafe_sql` is for SQL).

Escaping follows the hole's type and place, never a convention: text is escaped as text,
an attribute as an attribute, a URL attribute takes only a `Url` (so `javascript:` cannot
reach an `href` from a `String`), and a condition is a `Bool` (no `{n && <x/>}` drawing
`0`).

### 5.4 To decide

- Holes: `{...}` everywhere, as above, or `${...}` as in strings.
- Fewer closing braces: `{if ...}` and `{for ...}` end in `}}`, the run of unnamed
  closers models miscount (section 2). A form with one level of braces, or a closer that
  names what it closes, without a second set of control flow beside Ayu's.
- Measuring it: have models write the same screen in each candidate syntax and count
  compile errors, rounds to fix them, and edge-case bugs the contracts catch. Worth doing
  once a prototype of the syntax compiles.
- How a key is written, and whether a list without one is an error.
- Events that carry data (keys, checkboxes) and how they are typed.
- `class` from several conditions.
- A function that takes children (`card(body)`), and whether children are a parameter or
  a slot.
- `ayu fmt`'s layout of markup, and the lexer's mode for text inside elements, mirrored in
  `selfhost/lexer` and `selfhost/parser`.
- `Html[M]` becomes opaque (today it is a public enum), so its representation can change
  (section 6). Tests compare rendered text (`app.html()`) instead of matching its
  constructors. This breaks code that matches on `Html`.

## 6. Rendering: without a virtual DOM, without run-time signals

Two stages, the second built on the first.

- **Stage 1: compare holes, not trees** (as lit-html does). A template is compiled to its
  static parts, kept as data (an HTML fragment for the page, escaped bytes for the
  server), and a table of its holes. `view` runs again for each message, and only the
  values in the holes are compared with the last ones. No tree is compared. This needs no
  analysis, and works with helpers and parts passed as values. It is the same shape as
  `t"..."` literals (pieces and parts, §4).
- **Stage 2: skip what cannot have changed.** The compiler matches the fields each branch
  of `update` writes (`Model { items: m.items, draft: s }` writes only `draft`; struct
  spread is not planned, §16, so every field is written out) with the fields each hole
  reads, and does not even compare a hole whose fields did not change. Where the analysis
  cannot follow (`users.get(id)` reads all of `users`), stage 1 still applies: the page
  gets slower gradually, not at a cliff.

**Why not signals.** A signal finds out, while the program runs, what a piece of the page
reads: information the language does not give. Svelte 4 found it at compile time and moved
to signals in Svelte 5, because its analysis stopped at the edge of a `.svelte` file. Ayu
compiles the whole program, and purity is in the types, so that edge does not exist.
Signals would also bring shared mutable state and implicit dependencies, against §1 and
§2. Elm made the same choice from the other side: it had signals and dropped them for
The Elm Architecture (0.17, "A Farewell to FRP").

On the server, the same split makes rendering cheap: the static parts are escaped bytes
written as they are, and only the holes are escaped, by kind (as templ and sailfish do).

## 7. Showing a design system: previews

Opening a page without building it was considered (section 9: natural templates). What it
is for, seeing the components, is better served by generating it:

```ayu later
preview "Button" {
  button(Primary, "Save", false, ())
  button(Secondary, "Cancel", false, ())
  button(Primary, "Save", true, ())
  button(Primary, "A label long enough to wrap onto two lines", false, ())
}
```

A command (`ayu preview`, a placeholder) writes a catalog as plain HTML and CSS that opens
without tools. The samples are Ayu values, so they are type-checked and cannot go stale: a
change to `button`'s parameters fails to compile them. Composed parts render whole, and
the output compared with the last one is a snapshot test. Section 3.1's list of reachable
screens is where this leads: a catalog of what the app reaches, not only of what someone
wrote down.

## 8. Prior art

Checked in December 2026.

- **Lean 4.** Web libraries exist: `Std.Http` in the standard library, Lithe and LeanIO
  (routers with typed extractors), Hale (a port of Haskell's web stack). LeanTEA is a
  full-stack framework in The Elm Architecture, secure by construction through its types
  (private constructors for safe attributes and queries); proofs of state transitions are
  listed as planned. Paul Butcher's "Formally verified CRUD" (2026) proves parts: an
  escaping function never outputs `<`, `>` or `"`, and the router's parse and render agree;
  his typed HTML rejects a `div` inside a `p`. He notes that the escaping proof does not
  show the function is used where it must be, and that proofs, written with a model, cost
  ten to twenty times the code. ProofWidgets writes markup for Lean's editor in a JSX-like
  syntax (`jsx%`), through Lean's macros.
- **Typed and verified web.** Ur/Web (Chlipala, since 2006) rules out broken links,
  injections and invalid SQL by types, and splits server and page. Ynot built a web
  gradebook proved in Coq; QUARK verified a browser kernel in Coq.
- **Testing behavior.** Quickstrom tests web apps against properties in linear temporal
  logic, by driving a browser.
- **Frameworks.** React (re-render and compare, now with a compiler that memoizes), Vue,
  Svelte (compiled; from compile-time analysis in 4 to signals in 5), Solid (signals),
  lit-html (static parts and holes), Elm (The Elm Architecture, after signals),
  Thymeleaf and TAL (natural templates).

**The gap.** Nothing found proves properties of an app's own behavior (its states, its
commands, its requests) as part of building it. Lean can state any property, but someone
writes the proof, and a failed proof does not say why. Ayu proves a narrower set
automatically, and a failure is a counterexample that reads as a bug report ("select the
last row, then delete it").

## 9. Considered and set aside

- **Markup as Ayu blocks** (`ul(class: "todos") { li { (t.text) } }`, as Maud and
  kotlinx.html): small grammar and no lexer mode, but hard for a person to read as a page,
  and HTML cannot be pasted.
- **Template literals for HTML** (`t"<li>${x}</li>"`): reuses what exists, but branches
  and lists become strings inside strings, and only `Html` would be parsed as HTML.
- **Separate template files** (Svelte, Jinja, Razor), and **natural templates** (HTML that
  opens in a browser, with logic in `ayu:` attributes or comments, as Thymeleaf): a second
  set of control flow beside Ayu's (§2), expressions inside attribute strings that editors
  do not highlight, directives with an implied order (Vue 2 and 3 order `v-if` and `v-for`
  differently), wrapper elements only to carry attributes, samples that go stale, and
  pages that do not open once split into parts. The generation that worked this way
  (AngularJS, Knockout) lost to markup inside a real language, and a page that opens
  without tools is what previews give (section 7).
- **`<script type="text/ayu">` in an HTML file**: every tool would extract code from HTML,
  a module's boundary would be unclear, server and page code would mix in one file, and
  pure logic inside a page is harder to test.
- **Run-time signals** (section 6).

## 10. Not decided

- How large apps divide one state value (the problem signals also solve: state shared
  across distant parts of a page).
- How a contract names part of a view (4.3).
- The details in 5.4.
- The order to build in. A possible one: the template syntax with stage 1 rendering and
  server output; `where` on types; previews; contracts checked by the framework; the
  reachable-screen catalog; stage 2; the split by capabilities and data derived from
  reads.
- How this relates to §10.6's stage 2 (commands, `Fetch`), which it extends.
