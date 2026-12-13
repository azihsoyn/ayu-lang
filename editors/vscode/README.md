# Ayu for Visual Studio Code

Syntax highlighting for [Ayu](https://github.com/azihsoyn/ayu-lang) source files (`.ayu`).

It is a declarative extension: a TextMate grammar and a language configuration, no code.

| File | What it does |
| --- | --- |
| [`syntaxes/ayu.tmLanguage.json`](syntaxes/ayu.tmLanguage.json) | The grammar, scope `source.ayu`. |
| [`language-configuration.json`](language-configuration.json) | `//` comments, bracket pairs, auto-closing quotes, indentation, and `///` continuing on Enter. |
| [`test/sample.ayu`](test/sample.ayu) | One file that uses every construct the grammar knows. |

## What is highlighted

- Comments (`//`) and doc comments (`///`).
- Strings with escapes and `${...}` interpolation (the code inside is highlighted as code),
  character literals, integers and floats.
- Keywords: control flow (`if`, `match`, `for`, ...), concurrency (`spawn`, `school`,
  `select`), contracts (`requires`, `ensures`, `invariant`, `decreases`, `where`), declarations
  (`fn`, `let`, `struct`, `trait`, `impl`, ...).
- The rule of a derived struct (`struct NewUser = User omit(id) partial`): `omit`, `pick`
  and `partial` are keywords only after the struct they derive from, so a variable of
  one of those names stays a name.
- The capability list after `with` (`fn main() with Stdio, Spawn`), in its own scope
  (`entity.other.inherited-class.capability.ayu`), so a theme can make capabilities stand out.
- Typed holes (`?name`), in `variable.other.hole.ayu`.
- Names that start with an upper-case letter as types: Ayu enforces that types, traits and
  constructors do, so the grammar needs no symbol table.
- Function definitions and calls, `import "path" as name`, and `test "name"` blocks.

## Try it from this directory

The extension is not published yet. To use it from a checkout, link this directory into the
extensions directory and restart the editor:

```sh
ln -s "$PWD/editors/vscode" ~/.vscode/extensions/ayu-lang
```

Or open `editors/vscode` in VS Code and press F5: a second window opens with the extension
loaded. `Developer: Inspect Editor Tokens and Scopes` shows the scopes under the cursor.

## Other editors

The grammar is a plain TextMate grammar, so anything that reads one can use
`syntaxes/ayu.tmLanguage.json` directly (Sublime Text, Zed and Shiki among them).

GitHub does not highlight `.ayu` files yet. GitHub Linguist adds a language once it is in use
across many repositories; when Ayu gets there, this grammar is the one to propose.

## Keeping it in step with the language

The keywords are the compiler's own lists: `lexer::KEYWORDS`, `parser::RESERVED` and, for
words with a meaning in their place (`as`, `derives`, `self`), `parser::CONTEXTUAL`. A
test in `src/lsp.rs` (`the_editors_know_the_compiler_s_words`) holds this grammar, Vim's and
tree-sitter's to them, so a word the language gains or drops fails CI until the editors
follow.
