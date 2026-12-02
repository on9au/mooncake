-- Starts the language server for mooncake buffers, unless `vim.g.mooncake_lsp = false`.
if vim.g.loaded_mooncake then
  return
end
vim.g.loaded_mooncake = true

if vim.g.mooncake_lsp == false or vim.fn.has('nvim-0.11') == 0 then
  return
end
vim.lsp.enable('mooncake')
