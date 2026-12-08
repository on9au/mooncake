# mooncake

[![AI:X EXECUTE](https://img.shields.io/badge/AI-EXECUTE-grey?style=flat&logoSize=auto&labelColor=13171f)](https://0rwx.com)

> this is omega clauded up please dont actually use this

mooncake is a statically typed language that compiles to `--!strict` Roblox Luau. Nil
errors, misspelled class names and unhandled cases become compile errors instead of runtime bugs.

It borrows Kotlin's semantics and Rust's syntax, and the compiler is written in Rust. The aim is
Roblox code that stays maintainable as it grows:

- **Null safety.** Nullable types are explicit (`Part?`), and smart casts, `?.` and `?:` handle
  them. Engine APIs that can return nil are typed that way.
- **No stringly-typed APIs.** You write `Part()`, `Players` and `inst.findChild::<Part>("Spawn")`;
  the compiler emits `Instance.new`, `GetService` and `IsA`.
- **Sealed classes and exhaustive `when`.** Adding a variant breaks every match that doesn't handle
  it.
- **Classes with impl blocks.** Single inheritance, interfaces, final by default.
- **Strict, lean output.** The generated Luau passes `--!strict`, uses static dispatch wherever
  the type is known, and only gets metatables where dispatch is actually dynamic.

## Status

The v1 milestones in [DESIGN.md](DESIGN.md) (M0 to M8) are done: the compiler type-checks and
compiles functions, locals, `Int`/`Number`, strings, control flow (`if`, `when`, loops), arrays and
maps, null safety (`T?`, `?.`, `?:` and smart casts), classes with impl blocks, interfaces and
inheritance, sealed classes with exhaustive `when`, `is` and `specialize`, and Roblox engine code
(instances, services, data types, enums, typed lookups, server/client contexts and `await`) to
strict Luau with source maps, through `mooncake build`. The engine bindings cover every class and
data type luau-lsp knows, generated from the Roblox API dump and luau-lsp's definitions.

The first post-v1 milestone, M9, is done too: lambdas (`|x| x * 2`), function types
(`fn(Player) yields`), named functions as values, `map`/`filter`/`fold` and the other
higher-order collection methods, and engine events (`part.Touched.Connect(|hit| …)`).

So is M10: files import each other (`import shared.dice.Dice;`), classes extend open classes
from other modules, and `.d.mc` files describe hand-written Luau or Wally packages. The generated
`require`s use the instance paths of Rojo's `default.project.json`, or of `rojo init`'s layout
(`src/server`, `src/client`, `src/shared`) when there's no project file.

M11 adds `Result<T, E>` for failures that are expected in normal operation, with a sealed class
of errors. `?` passes an error on (or a `nil`, on a nullable), `?.`, `?:` and `!!` work on results
as on nullables, and `when r { is Ok => …, is Err => … }` checks one. Engine members that can fail,
such as a DataStore's `GetAsync`, return results, with typed errors like `Throttled`:

```rust
fn load(store: DataStore, key: String) yields -> Result<Profile, DataStoreError> {
    let saved = await store.GetAsync(key)?;
    Ok(decode(saved))
}
```

M12 adds lifetimes, so connections and objects don't outlive what they serve. Every resource (a
`Connection` or a `Destroyable`) needs an owner, and dropping one is a compile error. A scope owns
what's registered on it with `own`, `on` and `defer`, and cleans it all up when it ends: a
`scope { … }` block when it's left, even by a panic, a `scope(until: player)` block when that
instance is destroyed or the player leaves, and a scoped class's object when it's destroyed:

```rust
on Players.PlayerAdded |player| {
    scope(until: player) {
        on RunService.Heartbeat |dt| { tickBuffs(player, dt); }
        defer { print("${player.Name} cleaned up"); }
    }
}

scoped(until: part) class Turret(part: Part) {
    let beam: Beam = own Beam();
    init {
        on part.Touched |hit| { print(hit.Name); }
    }
}
```

The runtime that implements scopes is a small Luau module, `Scope.luau`, which `mooncake build`
writes beside the compiler's other modules when a project uses scopes.

Editor support (DESIGN.md §13) has started with a language server, `mooncake-lsp`. It reports
diagnostics as you type and provides semantic highlighting, hover with types and doc comments, go
to definition (into the built-in bindings too), find references, the document outline and
completion. There's a Neovim plugin for it, and the Nix flake packages both. Still planned: a VS
Code extension, a tree-sitter grammar, `mooncake doc` for docs.rs-style API docs, and an
error-code index page.

## Editor setup

Install `mooncake` and `mooncake-lsp` from the flake (`nix profile install .` in a checkout, or
`packages.default` or `overlays.default` in a NixOS or home-manager configuration), or with
`cargo install --path crates/mooncake_cli` and `cargo install --path crates/mooncake_lsp`.

For Neovim 0.11 or later, add `editors/neovim` to the runtime path. The flake packages it as
`mooncake-nvim` for `programs.neovim.plugins`. With lazy.nvim:

```lua
{ dir = '/path/to/mooncake/editors/neovim' }
```

The plugin sets up the `mooncake` filetype for `.mc` files, highlighting that works without the
server, and `vim.lsp.enable('mooncake')`, which starts `mooncake-lsp` from `PATH`. Set
`vim.g.mooncake_lsp = false` to start the server yourself.
[editors/neovim/README.md](editors/neovim/README.md) has the details, including completion as you
type and highlight groups; inside Neovim, see `:help mooncake`.

## Example

```rust
pub sealed class Shape;
impl Shape {
    pub abstract fn area(self) -> Number;
}

pub class Circle(pub let r: Number) : Shape();
impl Shape for Circle {
    fn area(self) -> Number { math.pi * self.r * self.r }
}

pub class Rect(pub let w: Number, pub let h: Number) : Shape();
impl Shape for Rect {
    fn area(self) -> Number { self.w * self.h }
}

fn describe(s: Shape?) -> String {
    when s {
        nil => "nothing",
        is Circle => "circle r=${s.r}",
        is Rect => "rect ${s.w}x${s.h}, area ${s.area()}",
    }
}
```

compiles to:

```lua
--!strict
export type Circle = { __tag: "Circle", r: number }
export type Rect = { __tag: "Rect", w: number, h: number }
export type Shape = Circle | Rect

local Shape = {}
local Circle = {}
local Rect = {}

function Circle.new(r: number): Circle
	return { __tag = "Circle", r = r }
end

function Circle.area(self: Circle): number
	return math.pi * self.r * self.r
end

function Rect.new(w: number, h: number): Rect
	return { __tag = "Rect", w = w, h = h }
end

function Rect.area(self: Rect): number
	return self.w * self.h
end

function Shape.area(self: Shape): number
	if self.__tag == "Circle" then
		return Circle.area(self)
	else
		return Rect.area(self)
	end
end

local function describe(s: Shape?): string
	if s == nil then
		return "nothing"
	elseif s.__tag == "Circle" then
		return `circle r={s.r}`
	else
		return `rect {s.w}x{s.h}, area {Rect.area(s)}`
	end
end
```

## Development

The dev shell comes from the Nix flake:

```sh
nix develop    # or `direnv allow`
cargo build
cargo test
```

To compile a project, run `mooncake build` in it. Every `.mc` file under `src/` becomes a `.luau`
file and a source map under `out/`; a `mooncake.toml` can change both directories. `mooncake check`
reports errors without writing anything, and `mooncake explain E0302` explains a diagnostic.

```sh
cargo run -p mooncake_cli -- build
```
