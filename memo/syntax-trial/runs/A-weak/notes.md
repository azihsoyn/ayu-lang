# Notes: run A-weak

## Check rounds
2 rounds of `./check final/*.ayu`.

- Round 1: 0 errors, 1 habit.
  - `final/5.ayu:6:39`: `silent: text contains {...}: shown as written, not a value`, on the text `<code>&lt;p&gt;{name}&lt;/p&gt;</code>`.
  - Cause: I wrote the braces in the code sample as plain text. The guide does say `{` and `}` are plain text, but the checker still reads `{name}` as a possible value hole that was meant to be a value.
  - Fix: wrote the braces as numeric references, `&#123;name&#125;`. The guide lists `&#123;` among the numeric references, so this is a documented escape, and it shows the intent to the checker.
- Round 2: 0 errors, 0 habits. Done.

## Where the guide was unclear or I guessed
- The `at` index of the current lesson. The guide has no way to get an index in `for`. I compared slugs instead, using a `current_slug` helper with `lessons.get(at)`.
- `$if` with no `else`. The guide only shows `if ... else`, so I wrote `else {}`.
- `$for` keys on strings (`key p`, `key t`). The guide says `key` is an id, and strings have no id field, so I used the string itself.
- `_` as a wildcard pattern and `.trim()`. Neither is in the primer, so I assumed both exist.
- Where an event goes on a form. The guide does not say whether `onsubmit` sits on the `<form>` or on the button, so I put `onsubmit` on the form.
- Whether `<html>` is the root element of a page. The guide gives no example of a full document.
- The `$` before `${price}` in screen 5. I relied on the rule that `$` is plain unless followed by `{`; the checker did not flag it.
- The checker verifies parsing and habits only. It does not type-check, so the files may still have type errors that the checker cannot see.
