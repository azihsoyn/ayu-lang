# Ayu for Vim and Neovim

The files of this directory make `.ayu` files Ayu in Vim and Neovim. They cover the
filetype, colours, comments, indentation by two spaces as `ayu fmt` writes it, and,
in Neovim, the language server `ayu lsp` (SPEC §12.6). That server gives:

- the compiler's errors and the linter's findings, of the text being written, saved or
  not, and the linter's fixes as code actions;
- go to definition and find references;
- hover, with a function's signature, capabilities and contracts, and the type of an
  expression (an operator, a literal, a call), and what a typed hole (`?name`) needs;
- the symbols of a file;
- completion, which offers only what the enclosing function's capabilities allow;
- rename, refused when the program would not check after it;
- formatting as `ayu fmt` writes the file;
- signature help, semantic tokens (colours by what a name is) and inlay hints (the
  types of variables the source does not write).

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
show as diagnostics, as the file is written. Neovim's defaults reach most of the rest:

| Key | What |
| --- | --- |
| `<C-]>` | go to the definition (`<C-t>` back) |
| `grr` | references |
| `grn` | rename |
| `gra` | code actions: the linter's fixes |
| `K` | hover |
| `gO` | the file's symbols |
| `<C-s>` (insert mode) | signature help |
| `<C-x><C-o>` (insert mode) | completion |
| `]d`, `[d` | the next and the previous diagnostic |

Semantic tokens colour names with no setting. Completion as you type, inlay hints,
`gd` for the definition and formatting on save are turned on in `init.lua`:

```lua
vim.api.nvim_create_autocmd('LspAttach', {
  callback = function(args)
    local client = vim.lsp.get_client_by_id(args.data.client_id)
    if client and client:supports_method('textDocument/completion') then
      vim.lsp.completion.enable(true, client.id, args.buf, { autotrigger = true })
    end
    vim.lsp.inlay_hint.enable(true, { bufnr = args.buf })
    vim.keymap.set('n', 'gd', vim.lsp.buf.definition, { buffer = args.buf })
    vim.api.nvim_create_autocmd('BufWritePre', {
      buffer = args.buf,
      callback = function() vim.lsp.buf.format({ bufnr = args.buf }) end,
    })
  end,
})
```

The colours of the syntax file and of semantic tokens follow the colour scheme. Neovim's
default one colours few kinds of word on purpose; another shows more of them
(`:colorscheme habamax`, or `retrobox`, `sorbet`, `slate`).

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
  - the error came as a diagnostic (`type mismatch: expected String, found Int`), and
    again for a change that was not saved;
  - a definition request led to the function's line, and hover gave its signature;
  - `=` indented a block;
  - with the `LspAttach` settings above, inlay hints were on and came for the file,
    semantic tokens named a local `variable`, and `vim.lsp.buf.rename` renamed one.
- **Vim 9.1**: the filetype, the syntax and the indentation, headless.
- The three Vim plugins' settings above were not run here.
