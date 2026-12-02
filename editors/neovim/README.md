# mooncake for Neovim

Editor support for [mooncake](../../README.md) in Neovim: the `mooncake` filetype, highlighting,
and the `mooncake-lsp` language server for diagnostics, hover, go to definition, references,
the document outline, completion and semantic highlighting.

Inside Neovim, `:help mooncake` has the same information.

## Requirements

- Neovim 0.11 or later, for `vim.lsp.enable` and the `lsp/` config directory. On older versions
  the filetype and highlighting still work, but the plugin doesn't start the server.
- `mooncake-lsp` on `PATH`, or configured with `cmd` as shown below.

## Installing the server

From the flake, in a checkout of this repository:

```sh
nix profile install .        # installs mooncake and mooncake-lsp
```

With Cargo:

```sh
cargo install --path crates/mooncake_lsp
```

Check it with `mooncake-lsp --version`.

## Installing the plugin

The plugin is this directory, `editors/neovim`. Any plugin manager that can load a local
directory works.

**lazy.nvim:**

```lua
{ dir = '/path/to/mooncake/editors/neovim' }
```

**By hand**, in `init.lua`:

```lua
vim.opt.rtp:prepend('/path/to/mooncake/editors/neovim')
```

**home-manager**, with this repository as a flake input named `mooncake`:

```nix
{ inputs, pkgs, ... }:
let
  mooncake = inputs.mooncake.packages.${pkgs.stdenv.hostPlatform.system};
in {
  home.packages = [ mooncake.mooncake ];
  programs.neovim.plugins = [ mooncake.mooncake-nvim ];
}
```

Or apply `inputs.mooncake.overlays.default` and use `pkgs.mooncake` and
`pkgs.vimPlugins.mooncake-nvim`.

## What it sets up

- **Filetype.** Every `.mc` file is `mooncake`: modules, `.server.mc` and `.client.mc` scripts,
  and `.d.mc` declaration files.
- **Buffer options.** `commentstring` is `// %s` (so `gc` comments lines), `comments` knows `///`
  and `//`, and `suffixesadd` has `.mc`.
- **Highlighting.** A syntax file highlights keywords, strings with interpolation, numbers,
  comments and attributes before the server starts or without it. Its keyword lists are generated
  from the compiler (`cargo xtask gen-editors`). Once the server is running, semantic tokens
  refine it.
- **The language server.** `vim.lsp.enable('mooncake')` starts `mooncake-lsp` for mooncake buffers.
  The project root is the nearest directory with a `mooncake.toml`, or else a `.git`. The server
  reads `[contexts]` from `mooncake.toml`, so modules are checked as server, client or shared code
  the way `mooncake build` checks them.

## Configuration

To start the server yourself, turn off the automatic start before the plugin loads:

```lua
vim.g.mooncake_lsp = false
```

To change the command or the root markers, use `vim.lsp.config`; the plugin's settings are the
defaults it merges into:

```lua
vim.lsp.config('mooncake', {
  cmd = { '/path/to/mooncake-lsp' },
  root_markers = { 'mooncake.toml' },
})
```

## Using the server

Neovim 0.11 maps these by default in buffers with a language server:

| Key | Action |
|---|---|
| `K` | Hover: the signature, the type at this point after a smart cast, and the doc comment |
| `CTRL-]` | Go to definition, including into the built-in bindings |
| `grr` | Find references |
| `gO` | Document outline |
| `CTRL-X CTRL-O` | Completion (omnifunc) |
| `]d` / `[d` | Next and previous diagnostic |

Going to a definition in the built-in bindings (`print`, `Part`, `Vector3`, …) opens a copy of
the declaration file written to `~/.cache/mooncake/` (or `$XDG_CACHE_HOME/mooncake/`). Those copies
are for reading; the server doesn't analyze them.

**Completion as you type.** Neovim's built-in completion can trigger on `.` automatically:

```lua
vim.api.nvim_create_autocmd('LspAttach', {
  callback = function(args)
    local client = vim.lsp.get_client_by_id(args.data.client_id)
    if client and client.name == 'mooncake' then
      vim.lsp.completion.enable(true, client.id, args.buf, { autotrigger = true })
    end
  end,
})
```

Completion plugins such as nvim-cmp and blink.cmp work too, through their LSP sources.

**Highlighting the name under the cursor.** The server answers
`textDocument/documentHighlight`; Neovim shows it when asked:

```lua
vim.api.nvim_create_autocmd({ 'CursorHold', 'CursorHoldI' }, {
  pattern = '*.mc',
  callback = vim.lsp.buf.document_highlight,
})
vim.api.nvim_create_autocmd('CursorMoved', {
  pattern = '*.mc',
  callback = vim.lsp.buf.clear_references,
})
```

## Highlight groups

Semantic tokens use the standard groups, `@lsp.type.<type>` and `@lsp.mod.<modifier>`, which
Neovim links to tree-sitter groups such as `@function` and `@type` by default.

Types: `namespace`, `class`, `enum`, `interface`, `typeParameter`, `parameter`, `variable`,
`property`, `enumMember`, `function`, `method`, `keyword`, `comment`, `string`, `number`,
`operator`, `decorator`.

Modifiers:

| Modifier | Meaning |
|---|---|
| `declaration` | Where the name is declared |
| `static` | A static member or associated function |
| `deprecated` | Marked `@deprecated` |
| `defaultLibrary` | From the built-in bindings: the prelude and the Roblox API |
| `documentation` | A `///` doc comment |
| `mutable` | A `let mut` local or field |

For example, to underline mutable locals and dim engine names:

```lua
vim.api.nvim_set_hl(0, '@lsp.mod.mutable', { underline = true })
vim.api.nvim_set_hl(0, '@lsp.typemod.class.defaultLibrary', { link = 'Type' })
```

The syntax file's groups are `mooncakeKeyword`, `mooncakeModifier`, `mooncakeConditional`,
`mooncakeRepeat`, `mooncakeStatement`, `mooncakeConstant`, `mooncakeSelf`, `mooncakeString`,
`mooncakeEscape`, `mooncakeShortInterp`, `mooncakeInterpDelim`, `mooncakeNumber`,
`mooncakeLineComment`, `mooncakeDocComment`, `mooncakeBlockComment`, `mooncakeTodo`,
`mooncakeAttribute`, `mooncakeType` and `mooncakeFunction`.

## Troubleshooting

- `:checkhealth vim.lsp` shows whether the `mooncake` config is enabled and the server attached.
- If the server doesn't start, check `mooncake-lsp --version` in the shell Neovim was started
  from.
- `vim.lsp.log.set_level('debug')`, then `:lua vim.cmd.edit(vim.lsp.log.get_filename())`, shows
  the messages exchanged with the server.
- The server checks one file at a time; imports between files come with a later milestone.
