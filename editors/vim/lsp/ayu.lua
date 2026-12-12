-- `ayu lsp` for Neovim 0.11 and later, found on the runtimepath by
-- `vim.lsp.enable('ayu')`. A file is checked with the package it is in: the
-- directory with `ayu.toml`, at it or above.
return {
  cmd = { 'ayu', 'lsp' },
  filetypes = { 'ayu' },
  root_markers = { 'ayu.toml', '.git' },
}
