# Notes, run B-weak

## Rounds

Two check rounds. Round 1 reported 0 errors and 1 habit. Round 2 reported 0 errors and 0 habits, so the loop stopped there.

## Round 1 finding and fix

- `final/5.ayu` line 5: `Support costs ${price} a month.` was reported as `silent`: `${...}` in markup (JavaScript template literal), which shows a `$` before the value.
- Why: I wrote the `$` and the value as `${price}` in text. The guide says `$` is plain text, so `$` followed by `{price}` was my reading, but the checker reads `${` in markup as a template literal habit.
- Fix: `Support costs {"$"}{price} a month.` The dollar sign is now a string value, so the output is the same and there is no `${` in markup text.

## Guesses and unclear points in the guide

- `${...}` in markup text. The guide says `$` is plain text and gives `$5` as an example, but does not say how to put a dollar sign right before a value hole. The `{"$"}` form was my guess.
- Interpolation in text vs attributes. The guide says quoted attribute strings interpolate, but says nothing about `${...}` in text. I used `{...}` value holes in text (for example `Welcome, {name}!`) and `${...}` only in attributes.
- Index access. Screen 1 needs the lesson at index `at`. The guide's `for` form gives no index, so I compared `lessons.get(at)` to each slug instead of using the index directly.
- Enum equality. Screen 4 compares `m.sort == c` for a `Column` enum. The guide does not say enums support `==`.
- Wildcard patterns. The guide shows no `_` pattern. I used `Saved(_)` and `Some(_)`.
- Optional attributes. The guide's `Option[String]` rule was clear, but I had to write small helper functions (`invalid` in screen 3) to turn an error into `Some("true")` or `None`.
- Conditional class. The guide gives no way to omit a class attribute, so the rows and list items use `class=""` when the condition is false.
- Mixed branch types. In screen 4 the tags cell needs a String ("—") in one branch and an array of elements in the other, which an `if` cannot return. I used two separate holes.
- Keys on strings. The paragraphs in screen 1 have no id, so I used `.map` instead of `for`.
- Block bodies. The guide shows `=` function bodies for markup. I used a `{ block }` body with `let` lines before the markup in screens 1 and 2 and 3, which the guide mentions only in general terms.
