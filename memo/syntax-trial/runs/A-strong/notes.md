# Notes

## Check rounds: 2

Round 1: 0 errors, 1 habit.

- `final/5.ayu:6:39: habit: silent: text contains {...}: shown as written, not a value`
  for `<code>&lt;p>{name}&lt;/p></code>`. The output was what I meant: the screen asks
  for the braces to show literally, and the guide says `{` and `}` in text are plain text.
  But `{name}` in text looks like a forgotten `$`, so the checker flags it. I wrote the
  braces as `&#123;` and `&#125;`, which says on the page that they are meant to be literal.
  Note that the same pattern in the `fn double(x: Int) -> Int { x * 2 }` and
  `fn(x) { x + 1 }` code was not flagged (presumably because the content is not a lone name).

Round 2: 0 errors, 0 habits.

## Where the guide was unclear or I guessed

- Literal braces around a name: the guide says `{...}` in text is plain text, and its
  example is `fn f() { 1 }`; it does not say that `{name}` will be flagged or that
  `&#123;` is the preferred way to write it. I used plain braces first, as the guide allows.
- `$if` without `else`: the guide only shows `$if ... else`. I wrote `$if cond { ... }`
  with no `else` (screens 2 and 4), guessing it shows nothing when false; the parser accepted it.
- Whether a `class` that is sometimes absent should be `class="${if ... { "done" } else { "" }}"`
  (as in the guide's example, which leaves `class=""`) or an `Option[String]`. I used
  `Option` so the attribute is absent, since the guide says an `Option` attribute is absent
  when `None`.
- `$for` with no `key`: lesson paragraphs and a user's tags have no id, so I left `key`
  out; the guide says to write it "whenever the items have one". For the lesson list, which
  has no id field either, I keyed by `slug`.
- No index in `$for`: to mark the current lesson I compared slugs instead of the index
  `at`; the guide gives no way to get the index in a loop.
- `>` in text (`->` and `&lt;p>`): the guide only requires `<` and `&` to be escaped, so
  I left `>` raw; it passed.
- `$${price}`: guessed that the first `$` is plain text because it is followed by `$`, not
  `{`; it passed.
- Primer details I guessed: `_` as a wildcard pattern, `String.trim()`, `!` on a field.
