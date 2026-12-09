# Notes, run C-weak

## Check rounds
One round. `./check final/*.ayu` reported "5 files, 0 errors, 0 habits" on the first run, so no files were changed after copying from `first/`. `final/` is identical to `first/`.

## Errors and habits fixed
None.

## Where the guide was unclear or I had to guess
- Comparing `Option` or enum values with `==`: the guide and primer do not say whether it works. I used `match` helpers instead (`invalid`, `is_saving`, `is_by_name`).
- The `_` wildcard pattern: not shown in the primer or guide. I used it in `invalid` and `is_saving`.
- A dollar sign before a value: `$` followed by `{` is an error, so "Support costs $" plus `{price}` cannot be written directly. I wrote `{"$"}{price}`. The guide does not give this case.
- `key` for arrays of strings: the guide says to write `key` when items have an id. Paragraphs have none, so I used `.map(...)` in markup.
- Event attributes: `onsubmit={Submit}` and `onclick={Toggle(t.id)}` (a message value, not a constructor) are both allowed by the guide, but the examples only show `oninput` with a constructor.
- A block body (`let` lines, then markup as the last expression) is shown nowhere in the guide. I assumed it works, as the primer's block form suggests.
- An empty `@if` with no `else` (used for "Clear done" and the pagination buttons): the guide shows `else` only in examples.
- Plain text such as `—` or `←` inside markup, and `@ayu_lang` / `help@ayu.dev`: I assumed both are fine.
