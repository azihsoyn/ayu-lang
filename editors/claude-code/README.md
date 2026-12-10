# Ayu for Claude Code

A plugin that starts the Ayu language server, `ayu lsp` (SPEC §12.6), for `.ayu` files.
Claude gets the compiler's errors and the linter's findings after each edit, and can ask
where a name is defined, where it is used, and what a function's signature, capabilities
and contracts are.

`ayu` must be on the `PATH` (`cargo install --path .` in this repository). Then, in
Claude Code:

```text
/plugin marketplace add azihsoyn/ayu-lang
/plugin install ayu@ayu-lang
```

The server does not change how Claude Code shows code: it gives Claude knowledge of the
program, not colours.
