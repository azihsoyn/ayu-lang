# Notes

## Check rounds

2 rounds.

- Round 1: 0 errors, 1 habit.
  `final/5.ayu:5:22: habit: silent: ${...} in markup (JavaScript template literal): shows a '$' before the value`.
  I wrote `Support costs ${price} a month.` on purpose: the guide says `$` in text is plain and
  `{...}` opens a value, so it renders "$" followed by the price, which is what the screen asks
  for. The output was right, but the form reads like a template-literal interpolation, so a
  reader can't tell whether the `$` is meant to show. Fixed by writing `{"$"}{price}`, which
  shows the dollar sign explicitly.
- Round 2: 0 errors, 0 habits.

## Unclear points / guesses

- **`if` without `else` in markup.** The guide says "with `else` and `else if` as in Ayu" and
  "an empty body `{}` shows nothing", but never shows an `if` with no `else`. I wrote
  `{if done > 0 { <button>...</button> }}` without an `else`, and the checker accepted it.
- **Plain text as a control body.** In screen 4 I put bare text (`—`) as the body of a markup `if`
  (`{if u.tags.is_empty() { — } else { ... }}`). The guide says each body "is markup", so I
  assumed text is allowed. I avoided `{if c { "Saving..." } ...}` because the quotes might show as
  literal text. Instead I computed the label as an Ayu string in a `let`.
- **Indexes in `for`.** Screen 1 asks for the lesson "at index `at`", but the guide's `for` has
  no index form, and the primer lists no `enumerate`. I marked the current lesson by comparing
  slugs (`x.slug == l.slug`) and used `lessons.get(at - 1)` / `get(at + 1)` (guarded by
  `at > 0`) for prev and next.
- **`_` in patterns.** The primer doesn't show a wildcard pattern. I used `Some(_)` and `_ =>`
  anyway.
- **`key` for items with no id.** Tags (Array[String]) and paragraphs have no id, so I left out
  `key`. The guide says to write it "whenever the items have one", so that seemed to allow it.
- **Line breaks inside text.** The rule about dropping whitespace that includes a line break means
  that breaking a sentence before a `<code>` element would lose the space. I kept each mixed
  text paragraph on one line to be safe. The guide could say this outright.
- **A `match` that gives an `Html` outside markup.** In `error_line` I wrote `None => {}` as an
  arm of an ordinary Ayu function body (`fn ... -> Html[Msg] = match ...`). The guide describes
  `{}` as an empty markup body inside `{match ...}`, and I guessed it also means empty `Html` there.
  The checker accepted it.
