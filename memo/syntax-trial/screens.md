# Five screens to write

Write each screen as one file, `1.ayu` to `5.ayu`. Each file contains the types given
below (copy them) and the functions that make the markup. Write whole functions, as you
would in a real program. Use only the syntax guide and the Ayu primer.

## 1. A lesson page (static, no events)

```ayu
struct Lesson { slug: String, title: String, paragraphs: Array[String], program: String }
```

Write `fn lesson_page(l: Lesson, lessons: Array[Lesson], at: Int) -> Html[Never]`, the whole
HTML document:

- `<html lang="en">` with a `<head>`: `<meta charset="utf-8">`, a `<title>` of the lesson's
  title followed by " - Ayu", and a stylesheet link to `site.css`.
- A `<header>` with a link to `index.html` reading "Ayu".
- A `<nav>` labelled "Lessons" (`aria-label`), with an ordered list of every lesson, each a
  link to `<slug>.html` showing its title. The link of the current lesson (the one at
  index `at`) has `aria-current="page"`; the others have no `aria-current` attribute at all.
- A `<main>` with the title in an `<h1>`, each paragraph in a `<p>`, and the program in
  `<pre><code class="language-ayu">`.
- A `<nav>` labelled "Lesson" with a link to the previous lesson ("← " and its title) if
  there is one, and to the next ("→" after its title) if there is one.

## 2. A to-do list (an app)

```ayu
struct Item { id: Int, text: String, done: Bool }
struct Model { items: Array[Item], draft: String }
enum Msg {
  Typed(String)
  Add
  Toggle(Int)
  Remove(Int)
  ClearDone
}
```

Write `fn view(m: Model) -> Html[Msg]`:

- A heading "To do", a text input showing `m.draft` that sends `Typed` on input, and an
  "Add" button sending `Add`, disabled when the draft is empty after trimming
  (`m.draft.trim() == ""`).
- If there are no items, a paragraph "Nothing to do." Otherwise a list of the items, each
  identified by its `id` (a key), showing a checkbox (`checked` when done) that sends
  `Toggle(id)` on click, the text, and a "Remove" button sending `Remove(id)`. A done
  item's `<li>` has the class `done`.
- At the bottom: "N left" (the number not done) and, only when at least one item is done,
  a "Clear done" button.

## 3. A sign-up form (an app)

```ayu
struct Form {
  name: String
  email: String
  name_error: Option[String]
  email_error: Option[String]
  status: Status
}
enum Status {
  Editing
  Saving
  Saved(String)
  Failed(String)
}
enum Msg {
  Name(String)
  Email(String)
  Submit
}
```

Write `fn view(f: Form) -> Html[Msg]`:

- A `<form>` with two fields, each a `<label>` and an `<input>`: Name (`id="name"`) and
  Email (`id="email"`, `type="email"`). Each input shows its value and sends its message on
  input.
- Under a field with an error, a `<p class="error">` with the error text; nothing when
  there is none. A field with an error also has `aria-invalid="true"`; without one, no
  `aria-invalid` attribute.
- A submit button "Sign up", disabled while saving; while saving its text is "Saving...".
- A status line depending on `status`: nothing while editing or saving, "Welcome, NAME!"
  in a `<p role="status">` when `Saved(name)`, and the reason in a `<p role="alert">` when
  `Failed(reason)`.

## 4. A table (an app)

```ayu
struct User { id: Int, name: String, email: String, tags: Array[String], active: Bool }
enum Column {
  ByName
  ByEmail
}
struct Model { users: Array[User], sort: Column, ascending: Bool, page: Int, pages: Int }
enum Msg {
  SortBy(Column)
  Page(Int)
  Select(Int)
}
```

Write `fn view(m: Model) -> Html[Msg]`:

- A `<table>` with a header row: "Name" and "Email" are buttons that send `SortBy(ByName)`
  and `SortBy(ByEmail)`; the sorted column's header shows "▲" when ascending, "▼" when not;
  a third header "Tags".
- One row per user, keyed by `id`, that sends `Select(id)` when its name (a button) is
  clicked; the email; and the tags, each in a `<span class="tag">`, or "—" when there are
  none. An inactive user's row has the class `inactive`.
- If there are no users, instead of the table, a paragraph "No users yet."
- Below: "Page X of Y" with "Previous" and "Next" buttons sending `Page(m.page - 1)` and
  `Page(m.page + 1)`; "Previous" is not shown on the first page (page 1), "Next" not on the
  last.

## 5. A page about the language (static, no events)

Write `fn about(version: String, price: Int) -> Html[Never]`, a `<section>` with:

- An `<h2>` with "Ayu " followed by the version's value.
- A paragraph that reads, literally: A function looks like `fn double(x: Int) -> Int { x * 2 }`
  and a closure like `fn(x) { x + 1 }`. — with each of the two pieces of code in a `<code>`
  element, braces and all.
- A paragraph: "Support costs $" followed by the price's value, then " a month. Write to
  help@ayu.dev or @ayu_lang." — with the dollar sign, the email and the handle shown as
  written.
- A paragraph with the text: Templates use the syntax `<p>{name}</p>` in some frameworks.
  — with the code piece in a `<code>` element, showing the angle brackets and braces
  literally.
