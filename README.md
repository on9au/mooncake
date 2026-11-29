# mooncake

mooncake is a programming language for Roblox games. It turns your code into regular Luau that runs
in Roblox, and it catches common bugs before you press Play, such as using something that might be
nil or misspelling a class name.

Under the hood it's statically typed, with Kotlin-style semantics and Rust-style syntax. The compiler
is written in Rust. The aim is Roblox code that stays maintainable as it grows:

- **Null safety.** Nullable types are explicit (`Part?`), and smart casts, `?.` and `?:` handle
  them. Engine APIs that can return nil are typed that way.
- **No stringly-typed APIs.** You write `Part()`, `Players` and `inst.findChild::<Part>("Spawn")`;
  the compiler emits `Instance.new`, `GetService` and `IsA`.
- **Sealed classes and exhaustive `when`.** Adding a variant breaks every match that doesn't handle
  it.
- **Classes with impl blocks.** Single inheritance, interfaces, final by default.
- **Readable, fast output.** The generated Luau passes `--!strict`, uses static dispatch wherever
  the type is known, and only gets metatables where dispatch is actually dynamic.

## Status

Pre-implementation. The v1 design is complete in [DESIGN.md](DESIGN.md), and work on milestone M0
(workspace scaffold and test harness) is next.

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
