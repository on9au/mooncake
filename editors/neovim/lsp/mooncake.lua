-- The mooncake language server, for `vim.lsp.enable('mooncake')` (Neovim 0.11+).
-- `mooncake-lsp` must be on PATH; set `cmd` with `vim.lsp.config('mooncake', { cmd = … })`
-- to use another path.
return {
  cmd = { 'mooncake-lsp' },
  filetypes = { 'mooncake' },
  root_markers = { 'mooncake.toml', '.git' },
}
