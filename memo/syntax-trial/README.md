# Trial: three ways to write holes and control flow in markup

> A record of an experiment for [../template-syntax.md](../template-syntax.md), not a
> specification. December 2026.

## What was compared

| | Holes | Control flow | Braces in text |
| --- | --- | --- | --- |
| A | `${x}` | `$if`, `$for`, `$match` | plain text |
| B | `{x}` | `{if ... { }}`, `{for ...}`, `{match ...}` | open a hole |
| C | `{x}` | `@if`, `@for`, `@match` | open a hole; `${` is an error |

Attribute strings stay Ayu strings in all three (`href="${l.slug}.html"`).

## How

- [ayu-primer.md](ayu-primer.md), one page of Ayu, and [screens.md](screens.md), five
  screens in prose: a lesson page, a to-do list, a sign-up form, a table, and a page with
  code, a price and an email in its text (the traps).
- One guide per syntax, [syntax-A.md](syntax-A.md), [syntax-B.md](syntax-B.md),
  [syntax-C.md](syntax-C.md): the same outline and example, 71 to 73 lines.
- [check.py](check.py) parses the markup of each syntax (not the Ayu inside holes) and
  reports errors, and *habits*: loud (a compiler would refuse it), silent (it would
  compile and mean something else), harmless.
- Six fresh agents, each seeing only its own syntax's guide: a strong model (Claude Opus)
  and a weak one (Claude Haiku) per syntax. Each wrote all five screens before running
  the checker; those first attempts are in `runs/` (as `.markup`, so no tool reads them as
  Ayu), with each agent's notes.

## Results

**Every first attempt was right.** All six produced what the screens asked for, with no
errors. The four "silent" habits the checker reported were all checked by hand and were
the intended output (the checker cannot tell a literal `{name}` from a forgotten `$`, or
`$` before a value from a template-literal habit). No JSX or JavaScript habit appeared in
any syntax, with either model.

| | Wrong in the first attempt | `}}` in five screens | Size (characters) |
| --- | --- | --- | --- |
| A | 0, 0 | 4, 4 | 6107, 6408 |
| B | 0, 0 | 17, 18 | 5745, 5717 |
| C | 0, 0 | 3, 3 | 5953, 6049 |

(Strong model first, weak second.)

**The differences are in how the awkward cases read** (screen 5):

| | "Support costs $" then the price | Code with braces in text |
| --- | --- | --- |
| A | `$${price}` | `<code>fn(x) { x + 1 }</code>` |
| B | `${price}`, correct; both agents changed it anyway, because it reads as a template literal | `<code>{"fn(x) { x + 1 }"}</code>` |
| C | `&#36;{price}` (strong), `{"$"}{price}` (weak) | `<code>{"fn(x) { x + 1 }"}</code>` |

And B's double closers: its strong agent put a whole `<li>` on one line inside `{for ...}}`.

## Reading

- Correctness did not separate them: with a guide, both models write any of the three.
  The choice rests on reading, and on how unnatural the awkward cases are.
- B is behind: `}}` four to six times as often.
- A and C differ in which case is awkward. A makes code in text easy; C makes a currency
  sign before a value awkward. Apps show prices more often than code, so C's weak spot
  costs more. The habit C was meant to guard against (JSX's `{x}` written in A, shown as
  text) did not occur.
- So A and C are about even, A perhaps ahead: the opposite of the reasoning that
  preferred C before the trial.

## Limits

- The agents read the guide closely, and the guide named the traps. Real work often
  skips the guide and edits existing code, where habits show most.
- The checker parses markup only; nothing was type-checked.
- Two models of one family, one agent each.

The next trial, if one is run: no guide, only one example file, and a task that edits an
existing screen.

## Questions the agents raised (all six, independently)

- `for` gives no index (screen 1 needed the current lesson's position).
- `if` without `else` in markup, and `None => {}`, were not shown, only implied.
- `key` for items without an id (strings, tags): required or not.
- A class that is present or absent: the example used `""`; several used `Option`.
- Whether `_` patterns, `==` on enums and `trim()` exist (the primer's gaps, not the
  syntax's).
