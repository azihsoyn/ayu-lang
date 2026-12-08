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

**What people want from programming.** Performance, few bugs and fast delivery; and,
over time, code that is easy to change and easy to run. Languages used to trade these
against each other: strict types and proofs cost time to write, so correctness slowed
delivery. When models write the code, writing is cheap and **checking is what takes
time**, so what makes a program known before it runs is also what makes it ship sooner.
Fast delivery is therefore not a third aim beside SPEC §1's two: it follows from the
first, and as an aim of its own it would be the usual argument for the conveniences §1
turns down.

**The shape: four layers.**

| Layer | Who | What |
| --- | --- | --- |
| intent | people decide | the data's types, endpoints, contracts, permissions, budgets (speed, capabilities) |
| code | models write | `update`, `view`, handlers |
| checks | the machine runs | types, proofs, exploring screens, accessibility, derived invalidation, budgets |
| evidence | people look at | the catalog of screens and its diff, the contracts and whether they are proved, the capabilities and their diff, performance against the last build, replays |

People work at the top and the bottom; the middle runs between models and the machine.
This is §7.3's "a model writes, the compiler proves", for a whole app. Other directions
for web apps with models are writing faster on existing frameworks (where review becomes
the bottleneck) and generating screens at run time (where what appears is not known
beforehand). This one competes on the time it takes to **trust** what was written.

| Wanted | How this shape gives it |
| --- | --- |
| performance | nothing is done at run time that was known at compile time: no virtual DOM, no signals, static parts kept as data, fetch only what the view reads and in one round, budgets checked |
| few bugs | checks instead of conventions: contracts on `update`, loading and failure as types a `match` must cover, derived invalidation, typed HTML, explored orders of answers |
| fast delivery | less to write (no API layer, client, invalidation or second validation), less to check (evidence instead of reading diffs), nothing to choose between (one way, no versions to mix) |
| easy to change | nothing written twice: changes break the copies kept in sync by hand (API types and their client, validation on two sides, cache keys); derive them from one place and they cannot drift. `ayu diff` reports a change by screens, contracts and endpoints |
| easy to run | production can be replayed: a session is a list of messages, a failure replays and becomes a test, one trace runs from the page through the server to the database, and the framework's own decisions (why it fetched again) are visible |

**Principles**, for any framework of this time:

1. What can be derived is not written.
2. Facts, not conventions: whatever a convention would say, a checker enforces.
3. People are shown evidence, not only code.
4. A closed vocabulary, one way, and no churn.
5. Explicit and local: no hidden reactivity, no distant dependencies.
6. Where analysis cannot follow, fall back to the safe choice, and show that it did.
7. What happened in production can be replayed.

So in Ayu the framework is not one library to import. It is what the compiler knows about
an app, and the standard packages and tools grown until the four layers are there:
types, `Endpoint` and contracts for intent; `std/html`, `std/http` and `std/db` for code;
`ayu check --verify` and its successors for checks; `ayu preview`, `ayu diff`, `ayu caps`
and replay for evidence.

**Facts that compound.** None of what makes this possible was built for the web:

| Decided for another reason | What it gives a framework |
| --- | --- |
| capabilities in types (§6) | `view` and `update` are known to be pure, so nothing tracks reads at run time; where code may run follows from its type |
| SQL made only by `t"..."` (§13.6) | the tables a handler reads and writes are known from static text |
| `Endpoint` an opaque typed value (§10.6) | what a page calls is known |
| no implicit conversions, no struct spread (§2, §16) | which fields `update` changes can be read from the source |
| contracts proved by SMT (§7.1) | edge cases of an app are proved, not tested |
| the whole program compiled at once (§9) | no file boundary for analysis to stop at |
| a deterministic scheduler, record and replay (§8.5, §12.8) | orders of answers are explored, sessions replayed |

The other side of this is a rule for Ayu's own features: ask whether a fact stays known at
compile time. `db.unsafe_sql`, trait objects *(later)* and reflection each lose one; they
can exist, but where they are used the framework falls back to the safe choice (fetch
again, assume anything), and the tools say so. Writes the compiler cannot see (another
service, a batch job, an admin editing the database) need a notice from the server: the
claim is not that everything is known, but that **what is known is visible, and the rest
is handled safely**.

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
- **What to fetch again is derived.** Most of a page's state is a copy of the server's
  data, and keeping it current is written by hand today (in TanStack Query,
  `invalidateQueries({ queryKey: ['todos'] })` after a change; forgotten, the list is
  stale; and no one checks the key). The compiler knows the tables each handler writes
  (from its `std/db` templates) and each endpoint reads, and which screens use each
  endpoint's answer, so after `add_todo` it fetches `list_todos` again without being told.
  Loading, failure and success as a type that a `match` must cover make a screen that
  forgets its error state a compile error, and an optimistic update (shown at once,
  undone on failure) can carry a contract that it is undone. A candidate for the one
  problem this framework solves first (section 10).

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

### 5.5 HTML, styles and components

HTML is the right thing to write: the most stable API there is (nothing to mix versions
of), the markup models know best, and what the page is in the end. Three things are
missing from plain HTML.

- **Meaning and accessibility, as types.** Models often write `<div onclick=...>`, which a
  keyboard cannot press and a screen reader does not announce as a button. Today's
  defenses each leave a gap: lint rules (eslint-plugin-jsx-a11y, and the same rules in
  Biome and oxlint; Svelte's compiler warns) are warnings a comment silences, and look at
  tag names, so `<Box onClick>` passes whatever `Box` draws; TypeScript's JSX types give
  every element `onClick`; axe-core checks the rendered page but cannot see event
  listeners, and only the states a test happened to render. Here the attributes are
  typed per element, so the clear cases are type errors that nothing silences: an event
  only on what can be pressed, `alt` on `img` (`alt=""` said outright for decoration), a
  name for every input, `type` on a `button` in a `form`. An error inside a component
  shows where the component is defined, not where it is used. Judgments (the order of
  headings, a link that says only "here") are lint findings (§12.3), and what needs a
  rendered page (contrast, computed names) is checked on every reachable screen (3.1).
- **Styles from a closed vocabulary.** `class="..."` is text nobody checks, and a model
  picks colors and spacing on the spot, so pages drift from the design system. Of the
  options (stylesheets and class names; utility classes; typed style values), utility
  classes checked against a list made from the design tokens fit best: the look is
  local, the vocabulary is closed, and models know the style well.
- **Two layers.** Dialogs, menus and comboboxes are hard to get right in plain HTML
  (focus, keys, ARIA), which is why React has Radix and React Aria. A design system
  package writes HTML and classes; an app composes its components, and may be kept from
  writing plain HTML itself, as capabilities keep a package from what it may not touch.
  Previews (section 7) show the lower layer.

Whether to look past the web (a terminal, native apps) is open; it would make abstract
components, not HTML, the base. The web alone is the current lean.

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

- **The one problem it solves first.** React's was keeping a page in step with its data;
  Svelte's, the weight of the runtime. Candidates: edge cases in a page's logic
  (contracts), keeping a page in step with the server's data (derived fetching and
  invalidation, 3.2), consistency with a design system and accessibility, and checking
  what a model wrote. The second is where most time goes in business apps, and where
  knowing both server and page helps most.
- **Where it stands beside JavaScript's tools** (Vite, oxc, TypeScript, Storybook, axe).
  Remaking the view layer to arrive where Svelte already is would not be worth it; what
  those tools cannot reach (proofs over every state, capabilities, replay) is the reason
  to build. Options: the whole framework; only an app's logic in Ayu (state, rules,
  contracts, compiled to Wasm and called from an existing page, with generated
  TypeScript types); server rendering only; research with today's `std/html`. The bugs
  found in 4.1 were all in `update`, none in the view, so the contracts need no new
  syntax to be tried.
- **The first user: Ayu's own site.** It is mostly static markup (today `site/gen` in Rust
  and mdBook), so it needs the template syntax and static output first, and a Markdown
  reader in Ayu; the playground's controls could be a `std/html` app. Writing it first
  with today's function calls would show what the template syntax must fix, on real code.

- How large apps divide one state value (the problem signals also solve: state shared
  across distant parts of a page).
- How a contract names part of a view (4.3).
- The details in 5.4.
- The order to build in. A possible one: the template syntax with stage 1 rendering and
  server output; `where` on types; previews; contracts checked by the framework; the
  reachable-screen catalog; stage 2; the split by capabilities and data derived from
  reads.
- How this relates to §10.6's stage 2 (commands, `Fetch`), which it extends.
