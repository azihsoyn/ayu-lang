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
  reproduced by hand. One recording gives every order of its answers.
- **Recorded at two levels, kept as tests.** What Playwright records (click this element,
  fill that one) breaks when markup moves, and waits make it flaky. Here a recording has
  two levels: the screen level names an element by its role and accessible name ("the
  button Add", as Playwright's `getByRole` does), which checks that the element is there
  and sends that message; the message level is the list of messages and answers
  (`Typed("milk")`, `Submit`, the answer to `Save`, `Saved`), which replays in `ayu test`
  without a browser (as `html.dispatch` does today), with nothing to wait for. A
  recording is saved as Ayu code, so a change to `Msg` fails to compile a stale one.
  Typed HTML gives every pressable element a name (5.5), so naming by role and name always
  works.
- **What still needs a browser.** Layout, differences between browsers and CSS animation
  are not seen without one. A recording can be written out as a Playwright script, so
  behavior is checked in Ayu, quickly and deterministically, and only the look in a real
  browser.
- **The standard is ARIA, not a tool** (the direction chosen in discussion). Roles and
  names follow W3C's WAI-ARIA and Accessible Name Computation, which Playwright's
  `getByRole` also uses. The message and screen levels run in Ayu alone (one binary, no
  Node, no browser download), and Playwright is one way out, not a dependency: its
  versions and its own formats (ARIA snapshots' YAML) do not move Ayu. Driving a browser
  from Ayu itself, if ever, goes through WebDriver BiDi, the W3C protocol being written.

### 3.4 Across the pillars

- A dependency's components are held by capabilities: a widget from a package cannot call
  out (no `Fetch`), and cannot read a value it was not given.
- Accessibility and translations as compile errors: an `img` without `alt`, an `input`
  without a label, a message missing in one language.
- Generated UI: a model that produces a screen at run time produces `Html[M]` as data,
  checked by its type before it is drawn, never HTML or JavaScript as text.
- **What can be done now, for agents.** For a state, the messages that can be sent and
  their preconditions (`requires`), as JSON (a placeholder: `ayu web actions`). An agent
  using the app reads what it can do as types instead of reading a screenshot, and goes
  through `update` and the server's checks like a person, never around them.
- **Why, and why not.** "Why is Save disabled?" answered by the chain the value came from
  (`saving` is true, set by `Submit`), as `ayu why` (§12.8) answers for values. Why-not
  ("why is no error shown?") needs more than data dependencies and is harder.
- **Coverage of what a person can do.** Over the reachable screens: a dialog that cannot
  be closed, a state with nothing to press, an error with no way back, something only a
  mouse can reach, two controls with the same name.

### 3.5 Hotfixes, checked before they ship

React Native's CodePush (Microsoft App Center, retired in March 2025; Expo's EAS Update
carries the idea on) sent a new JavaScript bundle to installed apps without a store
review. Its known accidents: a bundle calling native code the app does not have, a bad
update reaching every user at once, stored state in a shape the new code does not expect,
and a hijacked channel delivering any code.

Ayu can decide whether a patch is safe to swap in while the program runs, by comparing it
with the version running. A hotfix is allowed only when all of these hold; otherwise the
compiler says it needs a normal deploy:

| Checked | With | Prevents |
| --- | --- | --- |
| The same imports, exports and endpoint types | the Wasm module's imports and exports; `ayu endpoints` | a page or app calling what the other side lacks |
| **No new capabilities** | `ayu caps`, old against new | a patch that suddenly reaches the network or files; even a hijacked one can do no more than before |
| The same state type, or a declared migration | `Model` is one value, kept as live preview keeps it (7.1) | state in the wrong shape |
| The contracts still proved | `ayu check --verify` | a fix that breaks another invariant |
| **Recorded production sessions replayed on both** | record and replay (§12.8, 3.3) | a bad update reaching everyone |
| The screens that change | the reachable screens' diff (3.1) | a change no one meant |

The replay is the strongest: "of 10,000 recorded sessions, 3 behave differently, and
here they are", as evidence before anything ships. The bug that was meant to change is
among them, and nothing else is.

- **Where it swaps.** In a page, `ayu.js` fetches the new module and swaps it with the
  state kept, which also ends old tabs running old code. On a server with an instance
  per request, new requests go to the new version, rolled out gradually and rolled back
  when errors rise. In a native app that carries Ayu's Wasm, it is CodePush with these
  checks (the stores' rules on downloaded code still apply).
- Modules are signed and the receiver checks the signature.
- Prior art: Erlang/OTP's hot code loading, which swaps code in a running system and
  migrates state with `code_change`, in use for decades; Elm's and Flutter's hot reload
  (development only); EAS Update; gradual deploys on Cloudflare Workers.

*Hotfix-native*, if a word is wanted: what was fixed is shown to be the only thing that
changed, with evidence, before the running program takes it.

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
   A candidate: by role and accessible name, as recordings do (3.3) — "while saving, the
   button Save is disabled", "in `Failed(_)`, there is an `alert`". A tag and a class
   (`el.tag == "p" && el.class == "error"`) would break when the markup changes; a role
   and a name are what the person sees.
3. **Verifying functions with closures.** Today a function that uses closures is reported
   as not checked (§7.1), and `update` often maps and filters arrays. The prelude's
   higher-order array functions need contracts the verifier can use.

### 4.4 Counterexamples as steps from the start

An inductive proof refutes one step: a state and a message after which the invariant
fails. That state may be one the app never reaches, and a person cannot tell. So, after Z3
gives a step:

1. Search for messages that lead from `init` to that state, within a bound.
2. If found, report the sequence ("add one item, select it, delete the last") as a test
   that replays (3.3), and as JSON for a model to fix it from.
3. If not, say so: "not reached within N messages". Either the invariant needs
   strengthening (it is true but not inductive), or the bug is real but far.

The sequence reads as a bug report; the step alone reads as a puzzle.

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

A draft grammar that answers most of these, and 5.6's points, is in
[template-syntax.md](template-syntax.md).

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
- **Operations by role, derived.** Each role has its operations, as in the ARIA Authoring
  Practices: a button is activated, a textbox filled, a checkbox checked, a dialog
  dismissed, a heading only read. Tests, recordings (3.3), contracts (4.3) and agents
  (3.4) use this one vocabulary, and "fill the button Save" is a type error. The
  operations come from the markup: `<button>` has a button's operations, because the
  compiler knows what it draws. Writing them in a separate language of screens and
  dialogs was proposed and is set aside (section 9).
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

### 5.7 Designers, and motion

**Designers.** Design tools may change (Figma included), so, as with tests (3.3), the
framework follows the standards and treats a tool as one way in:

- **Design tokens** in the W3C Design Tokens Community Group's JSON format, which Figma's
  variables and other tools export, become the closed vocabulary of 5.5: a color or a
  spacing outside them is a compile error that names the nearest token.
- **A design system's components and their variants** (a button's Primary and Secondary)
  are Ayu functions with an enum parameter, one to one.
- **HTML and CSS** that a design tool or a model writes can be pasted (5.1); classes
  outside the tokens are found.
- A model reading a design (through a tool's MCP server, for one) writes markup with the
  design system's components and tokens only, and the types stop what strays.

What may help designers most runs the other way: a design shows the ideal screen, rarely
the empty list, the long name, the error or the save in flight. The reachable screens
(3.1) show every state as it really renders, and a fix made on one goes back to the
source (7.2). *Designer-native*, if it is a word worth using, means that: every state is
seen by the designer, and can be fixed where it is seen.

**Motion.** Transitions are declared on elements, as Svelte's `transition:fade` is:

```ayu later
$for t in m.items key t.id {
  <li transition=${Fade} animate=${Move}>${t.text}</li>
}
$if m.open {
  <dialog transition=${SlideUp}>...</dialog>
}
```

- The hard parts are an element leaving (gone from the state, kept on the page until it
  has animated out) and a list reordered (which element went where). Both need to know
  what entered, left or moved, and the compiler knows: `key` gives identity, and `$if`
  and `$match` say what comes and goes.
- The browser does the animating: CSS transitions with `@starting-style` for entering and
  leaving, and the View Transitions API for moves and page changes, with
  `view-transition-name` derived from the key. No animation library in JavaScript.
- `Fade`, `SlideUp` and `Move` are the design system's vocabulary, with durations and
  easings from motion tokens (the token format has duration and cubic-Bézier types), so
  motion follows the design too.
- **Motion is not state.** `Model` moves to the next state at once, and the framework
  keeps a leaving element until it is done; nothing like React's `isAnimating` is kept.
  So contracts, the reachable screens and replay are untouched, and tests skip motion.
- `prefers-reduced-motion` is respected without being written, as part of being
  accessibility-native (section 10).

### 5.6 Tried: the tour's pages with today's `std/html`

[site-experiment/site.ayu](site-experiment/site.ayu) (about 200 lines) reads `tour/` and
writes the 26 lessons and an index as static HTML with a shared layout, a list of lessons
marking the current one, and links to the previous and next. It ran in about 30 ms,
compiling included, and sent no Wasm (6.1). What writing it showed:

- **Reading it is the problem.** The page's shape is lost in `html.el("nav", [...], [...])`,
  and parts end in runs of `]), ]), ])`: the unnamed closers of 5.4, worse than `}}`.
  Markup in the shape of HTML (5.1) is confirmed on real code. (Closures need no types:
  `fn(l) { nav_item(l, current) }` checks.)
- **Five things the template syntax must answer:**
  1. *An attribute present or not*: the current page's `aria-current="page"` made the
     whole attribute array be written twice, in both branches of an `if`.
  2. *A child present or not*: the links to the previous and next lessons took a `var`,
     two `match`es and `push`, 15 lines. `Html` has no empty value.
  3. *Text and elements mixed*: a paragraph with `code` spans is an array of nodes, so a
     hole must take an `Array` of them.
  4. *A page with no messages*: a static page is `Html[()]` throughout, and an `on_click`
     written on it is dropped silently when it is written out. Its type should have no
     messages, so that an event is a type error. (`Never` exists in the checker but cannot
     be written, and an enum cannot be empty.)
  5. *The whole document*: `<html>`, `<head>`, `<title>`, `<meta>`; `std/html` describes
     an app's content only.
- **What `std/html` lacks:** writing `Html` out as text (the experiment escapes by hand,
  which no app should: a mistake there is an injection); elements beyond a few (`a`,
  `nav`, `main`, `header`, `pre`, `code`, `ol` were written as `el("a", ...)`, a tag name
  nobody checks); typed attributes (`href`, `aria-current` are strings).
- **The largest piece is not the template:** the lessons are Markdown, and the experiment
  reads only paragraphs and `code` spans. A Markdown reader in Ayu comes before the site.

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

### 6.1 Wasm and the page

Wasm cannot touch the DOM: it calls functions it is given, so a page needs some
JavaScript. Today `std/html` calls `ayu:dom.open/attr/on/text/close` and `ayu.js` (§10.4)
turns the calls into a description and updates the document. That is the split to keep:
the deciding (what changed) in Ayu, the hands (DOM calls) in a small JavaScript file, as
in Leptos, Dioxus and Blazor.

- **Wasm does not make the DOM faster.** The cost is in the browser (style, layout,
  paint), whichever language calls it. Crossing the boundary costs a little, strings most
  (UTF-8 to JavaScript strings). Two things remove most of it: write the edits to memory
  as a list and apply them in one call (as Dioxus does), and send static parts ahead
  (server HTML, or `<template>` elements to clone), so the page receives only "set hole 3
  to ...".
- **What Wasm gives is the pillars, not speed.** The same compiled program, types and
  contracts on the server and the page (3.2); deterministic execution, so a recording
  replays exactly (3.3); a module that can do only what its imports allow, as
  capabilities (§6) say. And heavy work on the page (search, parsing, diffs) runs fast
  and steadily.
- **Static pages send no Wasm.** A page whose holes `update` never writes (stage 2's
  analysis) is plain HTML, written at build time or by the server. Wasm goes only where
  something changes: an island, as in Astro, but found by the compiler rather than
  marked by hand. For Ayu's site: the docs and the tour are HTML; the playground gets
  Wasm.
- **Not drawing to a canvas.** Drawing everything to a canvas from Wasm (as Flutter's web
  renderer and Figma do) loses what typed HTML gives: accessibility, IME, selecting text,
  find in page. HTML-in-Canvas (a WICG proposal, in a Chrome origin trial in December
  2026) lets real HTML be drawn into a canvas for effects; if it spreads, `std/html` could
  offer it with the same typed markup.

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

### 7.1 Live, with the state kept

`ayu build --target web examples/counter.ayu`, the whole program with the standard
library, took about 10 ms with a release build in December 2026. At that speed every edit
can show its page at once, and Ayu can do more than reload it:

- **The state is kept.** The state is one value, so the new program takes the old one,
  and the page changes look without losing where it was, as Flutter's hot reload does.
  When `Model`'s type changes, the type says the old value no longer fits; then the
  recorded messages (3.3) are run through the new `update` to rebuild it.
- **Every state, not one page.** Beside the page, the reachable screens (3.1) and the
  previews, all redrawn together, with the ones this edit changed marked, and the
  contracts' results next to them ("this edit lets Submit send twice").
- **Static edits need no compiling.** A change to text or a class in a static part
  changes the static data and keeps every hole, so it is swapped without a build.

As programs grow, whole-program compiling (§9) takes longer. Then: static edits without
building, a changed `view` rebuilt alone, and no optimizing for previews. Not needed at
the size of Ayu's site.

This is the evidence layer (section 2) made live: a model edits the code, and the person
sees every screen it changed.

### 7.2 Editing the output, back to the source

A person fixes the page itself (a label, a margin, the order of two buttons), and the
change goes back to the Ayu source. This needs no decompiling: the output carries where
each part came from. A static part (a tag, a fixed attribute, fixed text) comes from one
place in a template, and a hole from one expression, so each node and attribute of the
HTML can point to its source, as `ayu why` (§12.8) does for values.

| Edited in the output | Goes back as |
| --- | --- |
| Fixed text, a fixed class or attribute | a change at one place in the source |
| A CSS value set in the browser's tools (`margin: 13px`) | the nearest design token's class (`m-3`), keeping the vocabulary closed |
| One row of a list | the shared template, after confirming "all 12 rows change" |
| Elements moved, added or removed in one template | an edit of the template's structure |
| Text from data (`Buy milk`) | the preview's sample value, which is Ayu code; on a live page, "this is data" |
| A move across components, an element shown under a condition | handed to a model (below) |
| Behavior | not taken back |

What cannot go back mechanically goes to a model: it gets the edited page and where each
part came from, changes the source, and the machine checks that the page in that state
now matches the edit and that no other state's page changed (3.1). The edited page is
the specification, so a person who does not write code (a designer) can make the change,
and edits the evidence layer instead of only reading it.

This is tooling, not the lenses §16 decided against as a language feature.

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
- **Tasks and interactions.** iTasks (Clean) builds web UIs from typed tasks composed
  together, with persistence and sync; ConcurTaskTrees and the W3C's task models describe
  order, concurrency, interruption and resumption of what a user does. The closest prior
  work to operations by role (5.5) and recordings (3.3); how Ayu differs from iTasks is
  still to be written.
- **Declarative UI frameworks.** React (re-render and compare, now with a compiler that
  memoizes), Vue, Svelte (compiled; from compile-time analysis in 4 to signals in 5),
  Solid (signals), lit-html (static parts and holes), Elm (The Elm Architecture, after
  signals; its debugger exports and imports the history of messages), Thymeleaf and TAL
  (natural templates). In Wasm: Leptos, Dioxus, Yew (Rust), Blazor (C#).
- **Testing in a browser.** Playwright locates by role and name and compares ARIA
  snapshots; the vocabulary of 3.3 follows it.
- **Editing the output.** Sketch-n-Sketch (Chugh et al.: dragging an SVG's shapes changes
  the program's numbers), the browser's DevTools Workspaces (saving CSS edits to the
  source through source maps), click-to-component plugins (an element opens its source
  line), and visual editors that write React code back (Onlook, Builder.io, Plasmic).
- **Elsewhere.** Flutter's hot reload keeps state across edits; Astro sends script only to
  islands; Adapton (incremental computation), Hazel (running programs with holes) and
  Cambria (translating between versions of a schema) are behind the open questions in
  section 10.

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
- **A separate language of screens and interactions** (`screen Users { button "Add user"
  { activate => open CreateUser } }`, proposed with "Interaction-Oriented Programming"):
  the vocabulary is right and kept (5.5), but written this way it is a second way beside
  HTML, which people read and models know. Derived from the markup instead.
- **Components with mutable `state` and `derived` blocks**: Ayu's state is one value
  changed by `update`; a derived value is a function, and what to recompute is found by
  the compiler (section 6).
- **Appearance as a separate tree** from the meaning: the design tokens and utility
  classes (5.5) do this inside the markup.
- **User interaction as an effect** (`input("Name")` handled by a browser, a terminal or
  a test): Ayu has capabilities, not effect handlers, and a form edited in any order does
  not fit a sequence of inputs.
- **Lenses in the language** for forms: §16.
- **Drawing everything to a canvas** (6.1).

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
  with today's function calls would show what the template syntax must fix, on real code:
  done for the tour's pages (5.6).

- How large apps divide one state value (the problem signals also solve: state shared
  across distant parts of a page).
- How a contract names part of a view (4.3).
- The details in 5.4.
- The order to build in. A possible one: the template syntax with stage 1 rendering and
  server output; `where` on types; previews; contracts checked by the framework; the
  reachable-screen catalog; stage 2; the split by capabilities and data derived from
  reads.
- How this relates to §10.6's stage 2 (commands, `Fetch`), which it extends.
- **How to present it.** A candidate: *accessibility-native* — what a person can see and
  do (roles and names, as W3C's ARIA defines them) is part of the types, and tests,
  recordings, contracts and agents use the same words. Preferred over "ARIA-native",
  which reads as writing `role=` and `aria-*` everywhere, against ARIA's first rule (use
  native HTML where it does the job); and over "Playwright-native", which ties the name
  to a tool (3.3). To be decided after building Ayu's site, from what helped most.
  Other candidates raised: *designer-native* (5.7), *hotfix-native* (3.5).
- Held for later, each worth it only after the basics are measured:
  - **Incremental computation** (Adapton): propagating one change through filters and
    sums to the page, past stage 2.
  - **Versions of types**: a `Model` whose type changed under live preview (7.1), and an
    old page talking to a new server during a deploy, handled by declared migrations (as
    Cambria does for schemas).
  - **Running a program with holes** (Hazel): the finished parts of a page work while
    others are `?`.
  - **Journeys**: a user's path written as a program. Recordings and the reachable
    screens may derive most of it; whether something is left to write is seen by
    building.
