# Notes

## Rounds

One check round. `./check final/*.ayu` reported `5 files, 0 errors, 0 habits` on the
unchanged first attempt, so nothing in `final/` was edited and it is identical to `first/`.

## Errors and habits fixed

None.

## Where the guide was unclear or I guessed

- **`$` right before a value (screen 5).** "Support costs $" then `{price}` gives `${price}`,
  which the guide says is an error. The guide does not say how to write a `$` directly before a
  value. I used `&#36;{price}`; `{"$"}{price}` would probably also work.
- **Markup in a function body that starts with `@if`/`@match` and not an element** (`tags` in 4,
  `error_line` in 3). The guide shows `@...` only inside an element. I guessed it is allowed
  as a whole expression. A bare-text body (`—`) inside `@if` at the top level was also a guess.
- **`aria-current` by index (screen 1).** The primer has no enumerate/index in `for`, so I
  compared `x.slug == l.slug` instead of the index `at`. That assumes slugs are unique.
- **`lessons.get(at - 1)` when `at` is 0.** Not said whether `get` of a negative index is
  `None`; I guarded it with `@if at > 0`.
- **An attribute value computed with `match`** (`aria-invalid`): arms go one per line, so an
  inline `match` in `{...}` seemed awkward; I wrote helper functions instead. The primer also does
  not say whether `==` works on enums or whether `_` is a pattern, so `is_saving` and
  `same_column` list every arm (`_` used only inside constructors, `Saved(_)`, as a guess).
- **`class` absent vs empty.** For the `done`/`inactive` classes I used `Option[String]` so the
  attribute is absent; the guide's example uses an empty string. Either seemed allowed.
- **`key` on items with no id** (tags, paragraphs): left out, since the guide says to write it
  "whenever the items have one".
- **Literal `<p>{name}</p>` (screen 5):** put in a string value, which the guide implies is
  escaped as text.
