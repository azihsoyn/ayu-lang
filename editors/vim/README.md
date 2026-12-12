# Ayu for Vim and Neovim

The files of this directory make `.ayu` files Ayu in Vim and Neovim. They cover the
filetype, colours, comments, indentation by two spaces as `ayu fmt` writes it, and,
in Neovim, the language server `ayu lsp` (SPEC §12.6). That server gives:

- the compiler's errors and the linter's findings;
- go to definition and find references;
- hover, with a function's signature, capabilities and contracts;
- the symbols of a file.

| File | What it does |
| --- | --- |
| `ftdetect/ayu.vim` | `*.ayu` is the filetype `ayu`. |
| `ftplugin/ayu.vim` | `//` comments (`gc` in Neovim), two spaces a level. |
| `indent/ayu.vim` | One level more after a line that ends with `{`, `[` or `(`, one less on a line that starts with the bracket that closes it. |
| `syntax/ayu.vim` | Keywords, contracts, types (a name that starts with an upper-case letter), strings with `${...}`, numbers, comments, typed holes (`?name`). |
| `lsp/ayu.lua` | `ayu lsp` for Neovim 0.11 and later. |

`ayu` must be on the `PATH` (`cargo install --path .` in this repository).

## Neovim

Put this directory on the `runtimepath`, as a package or with a plugin manager, then
enable the server in `init.lua`:

```sh
ln -s "$PWD/editors/vim" ~/.local/share/nvim/site/pack/ayu/start/ayu
```

```lua
vim.lsp.enable('ayu')
```

With lazy.nvim, `{ dir = '/path/to/ayu-lang/editors/vim' }` instead of the link. Errors
show as diagnostics. The defaults reach the rest: `gd` or `<C-]>` to go to a definition,
`grr` for references, `K` for hover, and `gO` for the file's symbols. A file is checked
as it is on disk, so its diagnostics change when it is saved.

## Vim

Vim 9 has no client of its own: the files above give the filetype, colours and
indentation, and a plugin starts the server. Link the directory first:

```sh
ln -s "$PWD/editors/vim" ~/.vim/pack/ayu/start/ayu
```

Then, with [yegappan/lsp](https://github.com/yegappan/lsp):

```vim
call LspAddServer([#{name: 'ayu', filetype: ['ayu'], path: 'ayu', args: ['lsp']}])
```

with [vim-lsp](https://github.com/prabirshrestha/vim-lsp):

```vim
autocmd User lsp_setup call lsp#register_server(#{name: 'ayu', cmd: {_ -> ['ayu', 'lsp']}, allowlist: ['ayu']})
```

or with [coc.nvim](https://github.com/neoclide/coc.nvim), in `coc-settings.json`:

```json
{
  "languageserver": {
    "ayu": { "command": "ayu", "args": ["lsp"], "filetypes": ["ayu"], "rootPatterns": ["ayu.toml"] }
  }
}
```

## How it was checked

- **Neovim 0.12**, headless, on a file with a type error:
  - `vim.lsp.enable('ayu')` started the server;
  - the error came as a diagnostic (`type mismatch: expected String, found Int`);
  - a definition request led to the function's line, and hover gave its signature;
  - `=` indented a block.
- **Vim 9.1**: the filetype, the syntax and the indentation, headless.
- The three Vim plugins' settings above were not run here.
