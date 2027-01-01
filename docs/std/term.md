<!-- Made by `ayu docs` from src/std/term; edit the `///` comments there. -->

# std/term

**Not in a browser:** the functions that need `Spawn`, which a page does not have.

std/term: a program that takes the whole terminal, as a viewer or an
editor does (SPEC §13.6).

What is on the screen is a value: `view` draws all of it from the
program's state each time, and std/term writes only the cells that
changed. All of it is pure but `App.run`: a `Screen`, the `Rect`s that
divide it, `Style`s, the bytes that change a terminal from one screen to
the next (`changes`), and the keys read from what a terminal sends
(`Keys`). `app(state, on_event, update, view).run()` puts them together
in a terminal, as `examples/term.ayu` does.

```ayu
import "std/term"

fn view(names: Array[String], s: term.Screen) -> term.Screen {
  let parts = s.rect().split_rows([1, -1])
  let s = s.text(parts.at(0), "names", term.plain().bold())
  names.enumerate().fold(s, fn(s: term.Screen, n: (Int, String)) -> term.Screen {
    s.text(parts.at(1).row(n.0), n.1, term.plain())
  })
}
```

A cell holds one character, and the characters that combine with it. A
wide one, as most of Chinese, Japanese and Korean and many emoji are,
takes two cells: the second holds "".

## Types

### Color

```ayu fragment
pub enum Color derives Eq {
  // The terminal's own.
  Default
  // One of the 16 every terminal has: 0 to 7, and their bright ones 8 to 15.
  Basic(Int)
  // One of the 256 of most terminals.
  Indexed(Int)
  // Red, green and blue, 0 to 255: on a terminal without them, the nearest
  // of the 256.
  Rgb(Int, Int, Int)
}
```

A color of the terminal.

### Style

```ayu fragment
pub struct Style derives Eq {
  fg: Color
  bg: Color
  bold: Bool
  dim: Bool
  underline: Bool
  reverse: Bool
}
```

How a cell is drawn.

### Rect

```ayu fragment
pub struct Rect derives Eq {
  x: Int
  y: Int
  w: Int
  h: Int
}
```

A rectangle of cells: `x` and `y` from the top left, 0 and 0, and its
width and height.

### Screen

```ayu fragment
pub opaque struct Screen derives Eq
```

The cells of a terminal, and what is in them.

### Depth

```ayu fragment
pub enum Depth derives Eq {
  // 16.
  Basic16
  // 256.
  Palette
  // Red, green and blue each from 0 to 255.
  TrueColor
}
```

How many colors a terminal shows.

### Key

```ayu fragment
pub enum Key derives Eq {
  // A character typed, as text.
  Char(String)
  // A character typed with Ctrl: `Ctrl("c")`.
  Ctrl(String)
  // A character typed with Alt (or Esc before it): `Alt("x")`.
  Alt(String)
  Enter
  Esc
  Tab
  BackTab
  Backspace
  Delete
  Insert
  Up
  Down
  Left
  Right
  Home
  End
  PageUp
  PageDown
  // F1 to F12.
  F(Int)
  // Text pasted, as one: its line breaks are not Enter.
  Paste(String)
}
```

A key, or a paste.

### Keys

```ayu fragment
pub opaque struct Keys
```

What a terminal has sent and is not yet keys: an escape cut between two
reads waits here for the rest.

### Event

```ayu fragment
pub enum Event derives Eq {
  // A key pressed, or text pasted.
  Key(Key)
  // The terminal's new size: its columns and rows.
  Resize(Int, Int)
}
```

What happened at the terminal.

### Step

```ayu fragment
pub enum Step[S] {
  Keep(S)
  Quit
}
```

What `update` says: go on with this state, or stop.

### App

```ayu fragment
pub opaque struct App[S, M]
```

A program that takes the whole terminal: its state, what an event at
the terminal is to it, how a message changes the state, and the screen
of a state.

## Traits implemented

- `impl Show for Key`

## Functions

### plain

```ayu fragment
fn term.plain() -> term.Style
```

The terminal's own style: its colors, nothing bold.

### Style.bold

```ayu fragment
fn term.Style.bold(self: term.Style) -> term.Style
```

This style, bold.

### Style.dim

```ayu fragment
fn term.Style.dim(self: term.Style) -> term.Style
```

This style, faint.

### Style.underline

```ayu fragment
fn term.Style.underline(self: term.Style) -> term.Style
```

This style, underlined.

### Style.reverse

```ayu fragment
fn term.Style.reverse(self: term.Style) -> term.Style
```

This style with the colors swapped, as a selected line is drawn.

### Style.fg

```ayu fragment
fn term.Style.fg(self: term.Style, c: term.Color) -> term.Style
```

This style, with `c` for the text.

### Style.bg

```ayu fragment
fn term.Style.bg(self: term.Style, c: term.Color) -> term.Style
```

This style, with `c` behind the text.

### Rect.split_rows

```ayu fragment
fn term.Rect.split_rows(self: term.Rect, sizes: Array[Int]) -> Array[term.Rect]
```

The rectangle cut into rows of these heights, from the top: a height
of `n` is `n` rows, and a negative one, `-n`, is `n` shares of what
the others leave. `split_rows([1, -1, 1])` is a title, a body and a
status line. Heights that do not fit are cut, from the last.

### Rect.split_cols

```ayu fragment
fn term.Rect.split_cols(self: term.Rect, sizes: Array[Int]) -> Array[term.Rect]
```

The rectangle cut into columns of these widths, from the left, as
`split_rows` cuts rows.

### Rect.inset

```ayu fragment
fn term.Rect.inset(self: term.Rect, n: Int) -> term.Rect
```

The rectangle with `n` cells taken off each side.

### Rect.row

```ayu fragment
fn term.Rect.row(self: term.Rect, i: Int) -> term.Rect
```

Its row `i`, from 0: a rectangle one high, of no height past its last.

### screen

```ayu fragment
fn term.screen(cols: Int, rows: Int) -> term.Screen
```

A screen of `cols` by `rows` empty cells: each at least 0, and at most
65535, as a terminal's are.

### Screen.cols

```ayu fragment
fn term.Screen.cols(self: term.Screen) -> Int
```

How many columns it has.

### Screen.rows

```ayu fragment
fn term.Screen.rows(self: term.Screen) -> Int
```

How many rows it has.

### Screen.rect

```ayu fragment
fn term.Screen.rect(self: term.Screen) -> term.Rect
```

All of it, as a rectangle.

### Screen.text

```ayu fragment
fn term.Screen.text(self: term.Screen, r: term.Rect, text: String, style: term.Style) -> term.Screen
```

`text` written into `r`, from its top left, in `style`: a line of the
text for each row, cut where it does not fit. A tab is a space, and
other control characters are left out.

### Screen.fill

```ayu fragment
fn term.Screen.fill(self: term.Screen, r: term.Rect, c: String, style: term.Style) -> term.Screen
```

Every cell of `r` holding `c`, a character one cell wide, in `style`.

### Screen.lines

```ayu fragment
fn term.Screen.lines(self: term.Screen) -> Array[String]
```

Its rows as text, without the styles: for a test to read.

### Screen.cell

```ayu fragment
fn term.Screen.cell(self: term.Screen, x: Int, y: Int) -> Option[(String, term.Style)]
```

The text of the cell at `x`, `y`, and its style.

### width

```ayu fragment
fn term.width(code: Int) -> Int
```

How many cells the character with code point `code` takes: 2 for the
wide ones of East Asian scripts and for emoji, 0 for one that combines
with the character before it and for a control character, and 1 for
the rest.

### changes

```ayu fragment
fn term.changes(before: Option[term.Screen], now: term.Screen, depth: term.Depth) -> String
```

The bytes that change a terminal showing `before` into `now`: all of it
when there is nothing before or its size differs, and otherwise the
cells that changed, between the escapes of synchronized output, so the
terminal never shows a screen half drawn. A short stretch of cells that
did not change is written again rather than skipped with a move of the
cursor, which would be longer.

### keys

```ayu fragment
fn term.keys() -> term.Keys
```

Nothing read yet.

### Keys.read

```ayu fragment
fn term.Keys.read(self: term.Keys, text: String) -> (Array[term.Key], term.Keys)
```

The keys in what came before and `text`, and what is left waiting: an
Esc alone may begin an escape, and stays until `flush`, which a
reader calls when nothing more comes for a moment (25 ms).

### Keys.flush

```ayu fragment
fn term.Keys.flush(self: term.Keys) -> (Array[term.Key], term.Keys)
```

What is held, as keys: an Esc alone is the Esc key.

### Keys.holding

```ayu fragment
fn term.Keys.holding(self: term.Keys) -> Bool
```

Whether anything is held, for which a reader waits a moment.

### keep

```ayu fragment
fn term.keep[S](s: S) -> term.Step[S]
```

Go on, with `s`.

### quit

```ayu fragment
fn term.quit[S]() -> term.Step[S]
```

Stop: `run` puts the terminal back and returns the last state.

### app

```ayu fragment
fn term.app[S, M](state: S, on_event: fn(term.Event) -> M, update: fn(S, M) -> term.Step[S], view: fn(S, term.Screen) -> term.Screen) -> term.App[S, M]
```

A program of `state`, which `update` changes with each message, and
`view` draws: `on_event` makes a message of a key or a new size.

### App.from

```ayu fragment
fn term.App.from[S, M, A](self: term.App[S, M], ch: Chan[A], f: fn(A) -> M) -> term.App[S, M]
```

The program, also taking what comes on `ch` as messages: data a task
receives, for one, as the terminal waits for keys. When `ch` is closed
the program goes on, with its keys and its other channels.

### App.depth

```ayu fragment
fn term.App.depth[S, M](self: term.App[S, M], d: term.Depth) -> term.App[S, M]
```

The program, drawing colors as deep as `d`: 256 (`Palette`) unless
given. `TrueColor` where the terminal shows 24-bit color (its
`COLORTERM` is `truecolor`), `Basic16` where it shows only 16.

### App.run

```ayu fragment
fn term.App.run[S, M](self: term.App[S, M]) -> Result[S, String] with Stdio, Spawn
```

Needs `Stdio` and `Spawn`.

Runs the program in the terminal until `update` says `quit()`: the
keys raw, on a screen of its own, which it leaves as it was when it
ends, however it ends. The last state, or why it could not run: not
in a terminal, under `ayu test` for one.
