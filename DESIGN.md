# mooncake — Design (v1)

Status: **design complete, approved for implementation.** Every v1 question (Q1–Q61) is decided;
later decisions continue from Q62, and one post-v1 question is open (O2). See
[§12](#12-decisions).

mooncake is a statically typed language with Kotlin semantics and Rust-ish surface syntax. It
compiles to idiomatic Luau that passes `--!strict`. The compiler is written in Rust.

---

## 0. Guiding rules

1. **The compiler catches nil problems, not the game at runtime.** Nullable types are explicit. A
   condition must be `Bool`, so code like `if part then` doesn't compile. Engine APIs that can return
   nil are typed `T?`.
2. **No stringly-typed APIs.** `Part()`, `Players` and `inst.findChild::<Part>("Spawn")` replace
   `Instance.new("Part")`, `GetService("Players")` and `FindFirstChild` + `IsA("Part")`. The compiler
   emits the strings itself, and they can't be misspelled.
3. **Polymorphism over type switches.** Testing a value's type is allowed only on closed sets (sealed
   hierarchies) and at the engine boundary (§10). A type-specialized fast path is a separate,
   explicitly justified construct, `specialize` (§3.8.1).
4. **Failure is a value, not a string.** Expected failures are `Result<T, E>`, where `E` is a sealed
   class. `panic` is only for bugs (§3.9).
5. **Pay for dynamism only when you use it.** Dispatch is static whenever the compiler can see the
   target. A class gets a metatable only when it actually needs dynamic dispatch.
6. **The output reads like code a careful human wrote.** It has stable formatting, real Luau types,
   no runtime library in v1, and every table has a fixed shape at construction.
7. **Every phase recovers from errors.** The parser, resolver and type checker all keep going after
   an error, and an `{error}` type suppresses cascading diagnostics.

---

## Tour

These examples use the decided syntax: semicolons, `let`/`let mut`, `nil`, explicit `self`, `pub`,
and impl blocks. Indexes are always 0-based (§4.4). Every engine member used here is in the
generated bindings (§5).

### Functions, locals, expressions

```rust
fn fib(n: Int) -> Int {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }   // `if` is an expression; the last expr is the value
}

fn average(xs: Array<Number>) -> Number? {
    if xs.len() == 0 { return nil; }
    let mut total: Number = 0;
    for x in xs { total += x; }
    total / xs.len()                                   // Int widens to Number
}

fn grade(score: Int) -> String {
    when {                                             // subject-less `when` is an if-chain
        score >= 90 => "A",
        score >= 75 => "B",
        else => "C",
    }
}
```

### Null safety

```rust
fn findSpawn(map: Model) -> BasePart? {
    map.findChild::<BasePart>("Spawn")                 // FindFirstChild + IsA, typed BasePart?
}

fn spawnHeight(map: Model) -> Number {
    findSpawn(map)?.Position?.Y ?: 0                   // Kotlin rule: `?.` doesn't short-circuit the rest of the chain
}
```

The compiler rejects nil-unsafe code instead of letting it fail at runtime:

```rust
fn rename(player: Player) {
    let model = player.Character;    // Model?
    model.Name = "Hero";             // error: may be nil
    if model { }                     // error: condition must be Bool, found Model?
}
```
```
error[E0301]: value of type `Model?` may be nil
   ╭─[ src/rename.mc:3:5 ]
   │
 3 │     model.Name = "Hero";
   │     ──┬──
   │       ╰──── `model` has type `Model?` here
   │
   │ Help: check it first (`if model != nil { … }`), or use `?.` / `?:`
───╯
```

### Classes: state in the class, behaviour in impl blocks

The class declaration holds **state and construction**: constructor parameters, fields, the
superclass call and `init`. Every method lives in an `impl` block, and the block's header says
*why* the method exists:

| Block | What it holds |
|---|---|
| `impl C { … }` | methods `C` introduces |
| `impl I for C { … }` | exactly the methods of interface `I` |
| `impl Base for C { … }` | overrides of methods that `Base` introduced |

```rust
pub interface Damageable {
    fn takeDamage(self, amount: Number);
    fn isAlive(self) -> Bool;
}

pub abstract class Enemy(pub let name: String, maxHp: Number) {
    pub let mut hp: Number = maxHp;                   // initializers see ctor params, never `self`
}

impl Enemy {
    pub open fn describe(self) -> String { "${self.name} (${self.hp} hp)" }
    abstract fn onDeath(self);
}

impl Damageable for Enemy {
    open fn takeDamage(self, amount: Number) {        // `open`: subclasses may override it
        self.hp = math.max(0, self.hp - amount);
        if !self.isAlive() { self.onDeath(); }
    }
    fn isAlive(self) -> Bool { self.hp > 0 }
}

pub class Slime(pub let size: Int) : Enemy("Slime", size * 10);

impl Enemy for Slime {                                 // overrides of Enemy's methods
    fn onDeath(self) { print("${self.name} splits into ${self.size} pieces!"); }
    fn describe(self) -> String { "a slime of size ${self.size}" }
}

impl Damageable for Slime {                            // override of Enemy's open `takeDamage`
    fn takeDamage(self, amount: Number) { super.takeDamage(amount / 2); }   // slimes resist damage
}

fn hitAll(targets: Array<Damageable>, amount: Number) {
    for t in targets { t.takeDamage(amount); }         // dynamic: `t:takeDamage(amount)`
}
```

Under two-phase construction (§3.5), a base class's `init` can safely call an overridden method:

```rust
pub open class Tower(pub let range: Number) {
    let rangeSq: Number = range * range;               // `range` here is the ctor param
    let mut target: Enemy? = nil;
    init { self.announce(); }                          // runs only after *every* field, including FrostTower's, is set
}

impl Tower {
    open fn announce(self) { print("tower, range ${self.range}"); }
}

pub class FrostTower(range: Number, pub let slow: Number) : Tower(range);

impl Tower for FrostTower {
    fn announce(self) { print("frost tower, slow ${self.slow}"); }   // `slow` is already set
}
```

### Sealed classes and `when`

```rust
pub sealed class Command;
pub class MoveTo(pub let goal: Vector3) : Command();
pub class Attack(pub let enemy: Enemy) : Command();
pub class Wait(pub let seconds: Number) : Command();

fn describe(cmd: Command?) -> String {
    when cmd {
        nil => "no orders",
        is MoveTo => "moving to ${cmd.goal}",          // cmd is smart-cast to MoveTo
        is Attack => "attacking ${cmd.enemy.name}",
        is Wait => "waiting ${cmd.seconds}s",
    }
}
```

If you add a variant and don't handle it, every `when` over that type stops compiling:

```
error[E0402]: `when` over `Command?` is not exhaustive
   ╭─[ src/ai.mc:6:5 ]
   │
 6 │     when cmd {
   │     ──┬─
   │       ╰─── missing case: `is Patrol`
───╯
```

A type switch over an *open* hierarchy is rejected (§10, Q15):

```rust
fn loot(e: Enemy) -> Int {
    if e is Slime { 3 } else { 1 }     // error[E0410]: `Enemy` is open; add a method instead
}
```

### Engine code, end to end

`src/server/crates.server.mc` is a script file, so top-level statements are allowed:

```rust
fn makeCrate(at: Vector3) -> Part {
    let crate = Part();                              // Instance.new("Part"), typed Part
    crate.Name = "Crate";
    crate.Size = Vector3(4, 4, 4);
    crate.Position = at;
    crate.Material = Enum.Material.WoodPlanks;
    crate.Parent = workspace;
    crate
}

for i in 0..5 {
    makeCrate(Vector3(i * 6, 20, 0));
}

let spawns = workspace.FindFirstChild("Spawns") ?: panic("map has no Spawns folder");
for part in spawns.childrenOf::<BasePart>() {        // typed filter: no `is` in user code
    part.Transparency = 1;
    part.CanCollide = false;
}

for player in Players.GetPlayers() {                 // service: no GetService string
    let character = player.Character ?: continue;
    print("${player.Name} has ${character.GetChildren().len()} parts");
}
```

It compiles to:

```lua
--!strict
-- Generated by mooncake 0.1.0 from src/server/crates.server.mc. Do not edit.

local Players = game:GetService("Players")

local function makeCrate(at: Vector3): Part
	local crate = Instance.new("Part")
	crate.Name = "Crate"
	crate.Size = Vector3.new(4, 4, 4)
	crate.Position = at
	crate.Material = Enum.Material.WoodPlanks
	crate.Parent = workspace
	return crate
end

for i = 0, 4 do
	makeCrate(Vector3.new(i * 6, 20, 0))
end

local spawns = workspace:FindFirstChild("Spawns")
if spawns == nil then
	error("map has no Spawns folder")
end
for _, child in spawns:GetChildren() do
	if not child:IsA("BasePart") then
		continue
	end
	local part = child :: BasePart
	part.Transparency = 1
	part.CanCollide = false
end

for _, player in Players:GetPlayers() do
	local character = player.Character
	if character == nil then
		continue
	end
	print(`{player.Name} has {#character:GetChildren()} parts`)
end
```

### Lambdas and events

```rust
let crate = Part();
crate.Parent = workspace;

crate.Touched.Connect(|hit| {                        // hit: BasePart, from Signal<BasePart>
    print("${hit.Name} found the crate");
    await task.wait(1);                              // a listener may wait
    crate.Destroy();
});

let scores = [12, 40, 7];
let high = scores.filter(|s| s > 10);                // the lambda is inlined into a loop
print(high.len());
```

It compiles to:

```lua
local crate = Instance.new("Part")
crate.Parent = workspace
crate.Touched:Connect(function(hit: BasePart)
	print(`{hit.Name} found the crate`)
	task.wait(1)
	crate:Destroy()
end)
local scores: {number} = {12, 40, 7}
local results: {number} = {}
for _, s in scores do
	if s > 10 then
		table.insert(results, s)
	end
end
local high = results
print(#high)
```

---

## 1. Lexical structure

| Thing | Form |
|---|---|
| Comments | `// line`, `/* block, /* nestable */ */`, `/// doc` (attached to the next item) |
| Identifiers | ASCII `[A-Za-z_][A-Za-z0-9_]*`. Identifiers that start with `__` are reserved for the compiler. |
| Int literal | `42`, `1_000`, `0xFF`, `0b1010` (Q35) |
| Number literal | `1.5`, `1e3`, `1E+3`, `2.5e-3`. `.5` is **not** allowed (write `0.5`). (Q35) |
| String | `"text"`, escapes `\n \t \\ \" \$ \u{1F600}`, interpolation `"hp: ${self.hp}"` and `"hi $name"` (Q34). No line breaks (Q33). |
| Keywords | `fn let mut pub class interface impl open abstract sealed final init self super if else when is specialize await yields while for in return break continue nil true false extern static constructor operator import scope scoped on own defer` |
| Reserved (future) | `spawn select atomic actor parallel synchronize unsafe trait enum data type match async` |
| Punctuation | `{ } ( ) [ ] < > , ; : :: . ?. ?: ? -> => .. ..= @ ! = == != < <= > >= + - * / % += -= *= /= %= && \|\| \|` |

Statements end with `;`. A block's value is its final expression, written without a `;` (Q1).

The lexer switches modes for string interpolation. Inside `${ ... }` it lexes ordinary tokens and
tracks brace depth.

* **Numbers (Q35).** `_` may only sit between two digits, in any digit group: `0xFF_FF`, `1_000.5`
  and `1e1_0` are fine, `1__0`, `1_` and `0x_FF` aren't. The exponent is `e` or `E` with an optional
  sign. Hex digits may be either case, but the `0x`/`0b` prefix is lowercase. A fraction needs a
  digit after the `.`, so `1..2` is a range and `1.len()` a call. Letters straight after a number
  (`123abc`, `1.5f`) are an error.
* **No line breaks in strings (Q33).** A string with no closing `"` on its line is an error, and
  `\n` writes a line break. The code inside `${ … }` may span lines.
* **`$name` shorthand (Q34).** As in Kotlin, `$` followed by an identifier interpolates that one
  name: `"hi $name"` is `"hi ${name}"`, and `"$name.len()"` interpolates only `name`. Any other
  `$` is literal text, so `"costs $5"` needs no escape. `\$` writes a literal `$` before a name or
  `{`.

---

## 2. Grammar sketch (EBNF-ish)

```ebnf
(* ---------- files ---------- *)
ModuleFile   = { Import | Item } ;                     (* foo.mc         -> ModuleScript *)
ScriptFile   = { Import | Item | Stmt } ;              (* foo.server.mc  -> Script; foo.client.mc -> LocalScript *)
DeclFile     = { FileAttr } { Import | ExternItem } ;  (* *.d.mc: the built-in ones, and user ones for hand-written Luau *)
FileAttr     = "@" "require" "(" String ")" ;          (* user declaration files only, §3.13 *)

Import       = "import" Ident { "." Ident } [ "." "{" Ident { "," Ident } [ "," ] "}" ] ";" ;   (* §3.13 *)
Item         = [ "pub" ] ( FnDecl | ClassDecl | InterfaceDecl ) | ImplBlock ;

(* ---------- functions ---------- *)
FnDecl       = "fn" Ident "(" [ Params ] ")" [ "yields" ] [ "->" Type ] Block ;   (* same for ImplFn/InterfaceFn *)
Params       = Param { "," Param } [ "," ] ;
Param        = Ident ":" Type ;

(* ---------- classes: state + construction ---------- *)
ClassDecl    = [ ClassMod ] [ Scoped ] "class" Ident [ CtorParams ] [ ":" SuperCall ] ( ClassBody | ";" ) ;
ClassMod     = "open" | "abstract" | "sealed" ;
Scoped       = "scoped" [ Until ] ;                              (* §3.14 *)
Until        = "(" "until" ":" Expr ")" ;                      (* `until` is contextual *)
CtorParams   = "(" [ CtorParam { "," CtorParam } [ "," ] ] ")" ;
CtorParam    = { Attr } [ [ "pub" ] "let" [ "mut" ] ] Ident ":" Type ;   (* with `let`: also declares a field; Attr: @from *)
SuperCall    = Path "(" [ Args ] ")" ;
ClassBody    = "{" { FieldDecl | InitBlock } "}" ;
FieldDecl    = [ "pub" ] "let" [ "mut" ] Ident ":" Type "=" Expr ";" ;
InitBlock    = "init" Block ;

(* ---------- interfaces + impl blocks: behaviour ---------- *)
InterfaceDecl = "interface" Ident [ ":" Path { "," Path } ] "{" { InterfaceFn } "}" ;
InterfaceFn  = "fn" Ident "(" "self" [ "," Params ] ")" [ "->" Type ] ";" ;

ImplBlock    = "impl" [ Path "for" ] Path "{" { ImplFn } "}" ;
ImplFn       = [ "pub" ] [ MethodMod ] "fn" Ident "(" [ SelfOrParams ] ")" [ "->" Type ] ( Block | ";" ) ;
SelfOrParams = "self" [ "," Params ] | Params ;                   (* no `self` = associated function *)
MethodMod    = "open" | "abstract" | "final" ;

(* ---------- statements ---------- *)
Block        = "{" { Stmt } [ Expr ] "}" ;
Stmt         = LetStmt | AssignStmt | WhileStmt | ForStmt | ExprStmt | ScopeStmt | OnStmt | DeferStmt | ";" ;
LetStmt      = "let" [ "mut" ] Ident [ ":" Type ] "=" Expr ";" ;
AssignStmt   = Place AssignOp Expr ";" ;
AssignOp     = "=" | "+=" | "-=" | "*=" | "/=" | "%=" ;
Place        = Ident | Postfix "." Ident | Postfix "[" Expr "]" ;
WhileStmt    = "while" Expr Block ;
ForStmt      = "for" ForPat "in" Expr Block ;
ForPat       = Ident | "(" Ident "," Ident ")" ;                  (* (k, v) for Map, (i, x) for xs.enumerate() *)
ExprStmt     = BlockLike [ ";" ] | Expr ";" ;                     (* if/when/block need no ';' *)
ScopeStmt    = "scope" [ Until ] Block [ ";" ] ;               (* §3.14 *)
OnStmt       = "on" Postfix [ "||" | "|" [ LambdaParam { "," LambdaParam } ] "|" ] Block [ ";" ] ;
DeferStmt    = "defer" Block [ ";" ] ;

(* ---------- expressions (Pratt; see precedence table) ---------- *)
Expr         = Prefix { InfixOp Expr } ;
Primary      = Literal | Path | "self" | "nil" | "(" Expr ")" | ArrayLit
             | Block | IfExpr | WhenExpr | SpecializeExpr
             | "return" [ Expr ] | "break" | "continue"
             | "super" "." Ident "(" [ Args ] ")"
             | Lambda ;
Lambda       = ( "||" | "|" [ LambdaParam { "," LambdaParam } [ "," ] ] "|" )   (* Q66 *)
               ( "->" Type Block | Expr ) ;                (* the body extends as far right as it can *)
LambdaParam  = Ident [ ":" Type ] ;
Postfix      = Primary { "." Ident [ TypeArgs ] | "?." Ident [ TypeArgs ] | "(" [ Args ] ")" | "[" Expr "]"
                       | "?" | "!!" } ;                           (* `?`: Result propagation, post-v1; `!!`: Q62 *)
TypeArgs     = "::" "<" Type { "," Type } ">" ;                   (* turbofish (Q20); v1: built-in intrinsics only *)
Prefix       = { "-" | "!" | "await" | "own" } Postfix ;         (* `await` must prefix a call; postfix `?` binds tighter *)
Args         = Expr { "," Expr } [ "," ] ;
ArrayLit     = "[" [ Expr { "," Expr } [ "," ] ] "]" ;
IfExpr       = "if" Expr Block [ "else" ( IfExpr | Block ) ] ;
WhenExpr     = "when" [ Expr ] "{" { WhenArm } "}" ;
WhenArm      = WhenCond { "," WhenCond } "=>" ArmBody ;
WhenCond     = "else" | "nil" | ( "is" | "!is" ) Type | Expr ;
SpecializeExpr = "specialize" Expr "{" { "is" Type "=>" ArmBody } "else" "=>" ArmBody "}" ;  (* §3.8.1 *)
ArmBody      = Expr "," | Block [ "," ] ;                         (* the last arm's "," is optional (Q39) *)

(* ---------- types ---------- *)
Type         = BaseType { "?" } ;                                 (* T?? means T? (§3.1) *)
BaseType     = Path [ "<" Type { "," Type } ">" ] | "(" Type ")" | FnType ;
FnType       = "fn" "(" [ FnParamType { "," FnParamType } [ "," ] ] ")" [ "yields" ] [ "->" Type ] ;
FnParamType  = Type | ".." Path ;                                 (* `..T`: a spread pack, last, decl files only *)
Path         = Ident { "." Ident } ;                              (* Enum.Material *)

(* ---------- declaration files only (Q36-Q38, Q40) ---------- *)
ExternItem   = { Attr } "extern" ( ExternClass | ExternFn | ExternLet | ExternNs | InterfaceDecl ) ;
Attr         = "@" ( Ident | Keyword ) [ "(" AttrArg { "," AttrArg } ")" ] ;   (* @yields *)
AttrArg      = Path | Literal ;
TypeParams   = "<" TypeParam { "," TypeParam } [ "," ] ">" ;
TypeParam    = [ ".." ] Ident ;                                   (* `..T`: a pack, only last (Q71) *)
ExternClass  = "class" Ident [ TypeParams ] [ ":" Type ] "{" { { Attr } ExternMember } "}" ;
ExternMember = [ "static" ] ExternLet | [ "static" ] ExternFn
             | "constructor" "(" [ ExtParams ] ")" ";"
             | "operator" OpName "(" [ ExtParams ] ")" "->" Type ";" ;
OpName       = "+" | "-" | "*" | "/" | "%" | "==" | "<" | "<=" ;  (* "-" with no params negates *)
ExternFn     = "fn" Ident [ TypeParams ] "(" [ ExtParams ] ")" [ "->" ( Type | ".." Path ) ] ";" ;
ExternLet    = "let" [ "mut" ] Ident ":" Type ";" ;
ExternNs     = "namespace" Ident "{" { { Attr } NsMember } "}" ;  (* "namespace" is contextual *)
NsMember     = ExternFn | ExternLet | ExternClass | ExternNs ;
ExtParams    = ExtParam { "," ExtParam } [ "," ] ;
ExtParam     = [ ".." ] Ident ":" Type [ "=" [ "-" ] Literal ] ; (* "..": variadic (Q40) *)
```

### Operator precedence (high → low), following Kotlin's order

| Level | Operators | Assoc |
|---|---|---|
| postfix | `.` `?.` `()` `[]` `!!` | left |
| prefix | `-` `!` | — |
| multiplicative | `*` `/` `%` | left |
| additive | `+` `-` | left |
| range | `..` `..=` (only in `for … in`) | none |
| elvis | `?:` | right |
| type check | `is` `!is` | none |
| comparison | `<` `<=` `>` `>=` | none |
| equality | `==` `!=` | none |
| and | `&&` | left |
| or | `\|\|` | left |
| lambda | `\|x\| body` (the body takes everything to its right) | — |

Assignment is a statement, not an expression. A single `|` between two values is a mistyped `||`
(E0123): mooncake has no bitwise operators.

### Error recovery

* **Sync points.** The parser resynchronises on `;`, on a `}` that matches the current depth, and on
  item keywords (`fn`, `class`, `interface`, `impl`, `pub`, `sealed`, `open`, `abstract`, `extern`).
* **Error nodes.** Error nodes keep the span of the bad source. The checker gives them type
  `{error}`, which never produces a diagnostic.
* **Targeted hints**, for example:
  * `expected ';'` points at the end of the previous token.
  * `fun`, `val` and `var` get "did you mean `fn`/`let`/`let mut`?".
  * `override fn` gets "move this into `impl Base for C`".
  * `if (x)` parses, with a redundant-parentheses warning.
* **Delimiters.** A delimiter stack reports unclosed `(`/`[`/`{` at the opening location.
* **One error per spot.** Only the first "expected …" error at a position is kept, so a file that
  ends inside nested constructs reports the unclosed delimiters and nothing else.
* **Lexer errors.** The parser skips `Error` tokens (already reported by the lexer). A missing
  token isn't reported where a lexer error sits, or where an unterminated string swallowed it, so a
  lexer error isn't reported twice. A single-quoted `'text'` is one `Error` token, so `text` isn't
  read as a name.
* **Checked by name resolution.** The parser accepts top-level statements in every `.mc` file;
  name resolution checks Q6 (scripts only) once the file's role is known. It also checks where
  `self` parameters appear and rejects declared names starting with `__` (reserved for the
  compiler, §1).
* **`?.` is one token.** `foo()?.bar()` lexes as `?.`, not as `?` followed by `.bar()`. On a
  `Result`, `?.` maps the value (Q86, §3.9); `(foo()?).bar()` propagates first.

---

## 3. Type system

### 3.1 Types

| mooncake | Meaning | Luau |
|---|---|---|
| `Int` | number known to be integral (exact up to 2^53) | `number` |
| `Number` | IEEE double | `number` |
| `String` | | `string` |
| `Bool` | | `boolean` |
| `Unit` | no value, the return type of procedures | `()` in return position |
| `Never` | type of `return`, `break`, `continue`, `panic(..)` | (no value) |
| `Result<T, E>` | expected failure. `E` must be a sealed class. (§3.9, M11) | two return values, `(boolean, T \| E)` |
| `T?` | `T` or `nil` | `T?` |
| `Array<T>` | read-only view of a dense list (covariant). `T` must be non-nullable. | `{T}` |
| `MutArray<T>` | mutable dense list (invariant), `MutArray<T> <: Array<T>` | `{T}` |
| `Map<K, V>` / `MutMap<K, V>` | the same split. `K` and `V` must be non-nullable. | `{[K]: V}` |
| `fn(A, B) yields -> R` | function type (§3.12); `fn(A)` for a procedure | `(A, B) -> R` |
| class / interface | nominal | `type C = …` (`export type` if `pub`) |
| engine class (`Part`) | nominal, from bindings | Roblox type `Part` |
| `Enum.Material` | engine enum | `Enum.Material` |
| data types (`Vector3`, `Color3`, `CFrame`) | extern value types | same name |
| `{error}` | internal recovery type | — |

There's no `Any`. `Unknown` holds any value, such as an engine `Variant`, and only `is` tests get a
typed value out of it (Q87, §3.9); `print(..args: Unknown)` takes anything. `T??` collapses to `T?`. `Array<T?>` and `Map<K, V?>` are compile errors:
holes break `#`, and a nil map value is just a missing key.

**Int and Number (Q2).**

* Integer literals are `Int`, and literals with a `.` or exponent are `Number`.
* `Int <: Number` (implicit widening). Nothing converts implicitly in the other direction.
* `Int op Int` is `Int` for `+ - * %`. `/` always gives `Number`.
* Floor division is `a.div(b)`, which lowers to Luau `a // b`. There's no operator for it, because
  `//` is the comment token (Q26).
* `%` uses Luau's floored semantics: the result has the divisor's sign. That costs nothing at
  runtime, and the docs say so plainly because Kotlin's `%` behaves differently.
* `Number` → `Int` conversion is explicit: `x.floor()`, `x.ceil()`, `x.round()`, `x.trunc()`.
* Engine `int`/`int64` map to `Int`; `float`/`double` map to `Number`.
* Integers beyond 2^53 lose precision, as they do in Luau. This is documented, not checked.

### 3.2 Subtyping (`S <: T`)

* Reflexive and transitive.
* `Never <: T` for every `T`.
* `T <: T?`, and `nil : T?` for every non-null `T`.
* `Int <: Number`.
* Classes: `C <: D` if `D` is `C`'s superclass (transitively), or if an `impl D for C` exists, or if
  `C` inherits such an impl. Subtyping is purely nominal.
* Engine classes follow `Superclass` in the API dump.
* **Collections (Q19).**
  * `Array<S> <: Array<T>` if `S <: T`. That's safe because `Array` is read-only.
  * `MutArray<T> <: Array<T>`, and `MutArray` is invariant.
  * `Map<K, S> <: Map<K, T>` if `S <: T` (`K` is invariant), and `MutMap<K, V> <: Map<K, V>`.
  * Luau's arrays are invariant (verified), so a covariant upcast emits `xs :: any` at that one site.
* **Function types (§3.12).** `fn(A) -> R <: fn(B) -> S` if `B <: A` and `R <: S`, with the same
  number of parameters. A function that doesn't yield is also a function that may:
  `fn(A) <: fn(A) yields`. A result is never dropped: `fn() -> Int` isn't a `fn()`.
* **Generic extern classes** such as `Signal<Player>` are invariant in their type arguments.
* **Collection literals.** `[a, b]` takes its type from the expected type. With no expected type, it
  infers `MutArray<T>`, the most specific choice. Engine methods that return fresh arrays
  (`GetChildren`) return `MutArray<…>`.

### 3.3 Checking strategy

* **Bidirectional:** `check(expr, expected)` and `infer(expr)`.
* **Signatures carry annotations.** Every parameter, every field and every ctor param needs a type.
  Field types are mandatory so that public state is always explicit. A function without `-> T`
  returns `Unit`. Local `let` infers its type from the initializer.
* **Join of branches:** the least upper bound.
  * If one arm is `Never`, the result is the other arm's type.
  * If an arm is `nil`, the result is `T?`.
  * If there's no unique LUB, that's an error asking for an annotation. No silent unions.
* **Conditions** must be `Bool`.
* **Equality.** `==`/`!=` operands must be related. `x == nil` requires `x` nullable. Objects compare
  by reference, primitives by value.
* **Ordering.** `<`, `<=`, `>` and `>=` compare two numbers, or two strings by byte order as Luau
  does (Q48).
* **`+`** works on numbers only. `String + String` is an error that suggests `"${a}${b}"`.
* **Unary operators.** `-x` keeps `Int` as `Int`; `!` takes only a `Bool` (Q48).
* **`return`, `break`, `continue`, `panic(…)`** have type `Never`.
* **Unused values (Q47).** An `if` or `when` in statement position throws its arms' values away,
  so its arms may have different types. A function without `-> T` whose body ends in a non-`Unit`
  value is an error that suggests adding the result type or a `;` (it's usually a forgotten
  `-> T`); so is `return value` in such a function.
* **`Unit` has no value (Q48).** `let x = f();` where `f` returns `Unit` is an error, and `Unit`
  can only be written as a result type.
* **Values that need an annotation (Q48).** `[]`, a bare `nil` and `MutMap()` take their type from
  the expected type, and are errors without one.
* **Interpolation (Q48).** `"${x}"` takes `Int`, `Number`, `String` and `Bool` values, or nullable
  ones; `nil` prints as `nil`.
* **Immutability.**
  * Assigning to a `let` local, or to a `let` field (anywhere except that field's own initializer),
    is an error.
  * `let mut` allows reassignment.
  * Binding immutability is separate from collection mutability. `let xs: MutArray<T>` can't be
    reassigned but can be pushed to. Through an `Array<T>` reference, nobody can mutate the array.
    That's a read-only *view*: another holder of a `MutArray` reference to the same array still can.

### 3.4 Null safety and smart casts

Operators:

* `a?.b` and `a?.m()`: if `a` is nil the result is nil, otherwise the access. Result type `B?`.
  As in Kotlin, `?.` doesn't short-circuit the rest of the chain, so you write `a?.b?.c`. The
  arguments of `a?.m(args)` are only evaluated when `a` isn't nil. A method without a result
  gives `Unit`, so `xs?.push(v);` is a statement.
* `a ?: b`: if `a` is non-nil the result is `a`, otherwise `b`. With `a: A?` and `b: B`, the result is
  `LUB(A, B)`. If `b` is `Never` the result is `A`. `b` is only evaluated when `a` is nil.
* `?.` or `?:` on a value that can't be nil is a warning (W0301, Q50).
* `a!!` (Q62): `a` without its nil, panicking with a message naming `a` when it is nil. On a
  local or a `let` field of one it also narrows that place to non-nil for the rest of the block, as
  `a ?: panic("…")` does. `!!` on a value that can't be nil is W0301. A single `!` after a value
  is an error (E0122), and `!` directly before `is` is always `!is`. `await f()!!` waits for the
  call and then checks its result. On a `Result`, `!!` panics on an `Err` (§3.9).
  `?: panic("…")` and `?: return` remain for a custom message or a non-panicking exit.

**Smart casts.** The checker runs a flow-sensitive pass over each function body and tracks
`Map<VarId, NarrowedType>`.

Sources of facts:

| Condition | True branch | False branch |
|---|---|---|
| `x != nil` | `x: T` | `x: nil`-only |
| `x == nil` | `x: nil`-only | `x: T` |
| `x == v`, `v` not nullable (Q51) | `x: T` | — |
| `x is C` (§3.8) | `x: C` | `x` excludes `C` |
| `!e` | swaps facts | |
| `a && b` | facts(a, true) ∪ facts(b, true) | facts(a, false) ∩ facts(b, false) |
| `a \|\| b` | facts(a, true) ∩ facts(b, true) | facts(a, false) ∪ facts(b, false) |
| `when (x) { is C => … }` | each arm sees `x: C`. Later arms see the earlier cases excluded. | |

A `when x` arm with a value or `nil` condition narrows `x` like `x == v`. The right side of `&&`
sees the left's true facts, and the right side of `||` its false facts.

* **Assignments (Q49).** Assigning a non-nil value to a nullable local, or initializing a nullable
  `let`, narrows it to non-nil until its next assignment: after `let mut x: Int? = nil; x = 5;`,
  `x` is an `Int`. Assigning `nil` only forgets earlier facts.
* **Flow into the rest of the block.** If a branch's type is `Never`, the opposite facts continue
  after it. That covers `if x == nil { return; }` and `let p = x ?: return;` (which also narrows
  `x`), and `x!!`.
* **Join points** take the intersection of facts.
* **Loops.** On loop entry, facts are dropped for variables assigned in the loop. After a `while`
  loop with no `break` out of it, the condition's false facts hold (Q52):
  `while x == nil { x = next(); }` leaves `x` non-nil. After a `for` loop, only the facts from
  before it remain, minus those of variables it assigns.
* **Comparisons the facts decide (Q53).** `x == nil` where a smart cast has made a nullable local
  non-nil is a warning (W0304), not an error: the comparison is always the same. On a type that
  is never nullable, it stays error E0304.

**Stability.** Only some variables can be smart-cast:

| Variable kind | Smart-castable? |
|---|---|
| `let` local, parameter, `self` | yes |
| `let mut` local | yes, until the next assignment to it |
| `let` field of a stable receiver (`self.f`, `a.f` with `a` stable) | yes |
| `let mut` field | no. The fix suggests `let t = x.f;`. |
| engine property (`part.Parent`) | **no**, because the engine can change it at any time |
| `let mut` local that a lambda assigns (Q69) | **no**: the lambda may run at any time |

Inside a lambda, facts from the code around it hold only for immutable locals and `self`, since a
`let mut` local may change before the lambda runs (Q69). The lambda's own checks narrow as usual.

### 3.5 Classes and impl blocks

The **class declaration** holds state and construction. Methods live only in **impl blocks**:

* **`impl C { … }` (inherent).**
  * Holds methods that `C` *introduces*. Using a name that `C` already inherits is an error: "this
    would override `Base.m`, move it into `impl Base for C`".
  * Methods are final by default. `open fn` allows overriding, and `abstract fn` (no body) is
    allowed only in abstract and sealed classes.
  * A `fn` without `self` is an **associated function**, called `C.make(…)` (Q20).
* **`impl I for C` (interface implementation).**
  * Must define exactly `I`'s methods, all of them and nothing else.
  * Declaring the block is what makes `C <: I`. The class header doesn't list interfaces.
  * If `I` extends `J`, `C` must also implement `J` (supertrait rule). An impl that `C` inherits
    from an ancestor counts (Q44).
  * The implementations are final unless marked `open`. An abstract class may leave one
    `abstract`.
  * **When `C` inherits an implementation of `I` (Q54)**, the block is an override block instead:
    it overrides any subset of `I`'s methods, each of which must be overridable in the inherited
    implementation, under the same rules as `impl B for C`.
* **`impl B for C` (overrides).**
  * `B` must be an ancestor class of `C`.
  * Every method in the block must be an `open` or `abstract` method that `B` introduced. Each one
    may be marked `final` to stop further overriding; otherwise an override stays overridable.
    `open` and `abstract` aren't allowed there.
  * Non-abstract `C` must implement every abstract method it inherits.
* **Modifiers.** `final` is only meaningful in override blocks. Associated functions take no
  modifier and aren't inherited: `Base.make()` is called on the class that declares it.
* **Visibility of implementations (Q55).** A method in `impl I for C` or `impl B for C` can't be
  written `pub`; it has the visibility of the method it implements.
* **Grouping by origin.** Overrides go under the type that *introduced* the method, not the nearest
  ancestor. A `Boss : Slime : Enemy` that overrides `describe` writes `impl Enemy for Boss`, and
  overriding an interface method implemented higher up is `impl Damageable for Boss`. So a block's
  header always names the contract the method belongs to.
* **Placement (Q75).** An impl block sits in the class's file or, for `impl I for C`, in the
  interface's file (Rust's orphan rule, E0228). Each `(interface, class)` pair has one impl, and
  several inherent blocks per class are allowed. A class may extend an `open` or `abstract` class
  from another file and implement an interface from another file (§3.13).
* **No `override` keyword.** The block header carries that information.
* **Method calls.** `x.m(a)` calls a method. `super.m(a)` calls the nearest ancestor's
  implementation of `m` statically. It's allowed wherever `self` is (methods with a `self`
  parameter and `init` blocks) in a class with a superclass. `super` is never a value on its own.
* **Final by default.** `open class` allows subclassing. `abstract class` can't be instantiated.
  `sealed class` is abstract, and its direct subclasses must be in the same file. They must be final
  or sealed themselves (Q56), so every class below a sealed class is one of a fixed set of cases.
* **Single inheritance.** One superclass, any number of interface impls. In v1, interfaces hold only
  method signatures.
* **Exact signatures.** An override or interface implementation must match the original's parameter
  and return types exactly (§4.6 explains why).
* **One name per member.** A field and a method can't share a name in a hierarchy. If a class
  implements two interfaces that declare the same method name, that's an error in v1.
* **Visibility (Q11).** Items, fields and methods are **private to the file** by default, and `pub`
  exports them. This follows Rust's module privacy, which suits impl blocks that live elsewhere in
  the same file. Interface-impl and override methods take the visibility of the method they
  implement.
* **`self` is explicit (Q9).** It's an explicit first parameter, and field access is always
  `self.x`.

**Construction (Q10, two-phase).** `Point(1, 2)` constructs both user classes and creatable engine
classes. Construction runs in two phases:

1. **Field phase.** Order: super args, then base field initializers (recursively), then this
   class's field initializers.
   * Field initializers may use **constructor parameters only**. They can't use `self` or other
     fields; there's no implicit field access.
   * A ctor param written `pub let x: T` is both a parameter `x` and a field `self.x`.
2. **Init phase.** `init` blocks run base-first, then derived. They see the constructor parameters
   and `self`, with every field in the object already set.

As a result, no code can ever observe an uninitialized field, and construction is one table
allocation (§4.6).

### 3.6 Sealed classes and `when`

* **Subjects.** `when x { … }` has a subject. `when { cond => … }` is an if-chain, so it can't
  have `is` arms.
* **Arm conditions:** `is C`, `!is C`, `nil`, `else`, or an expression compared with `==`. Several
  conditions joined with `,` are or'ed. `!is C` covers every other case, and `nil` when the subject
  is nullable.
* **When exhaustiveness is required:**
  * whenever `when` is used as an expression;
  * and also as a statement when the subject is sealed, `Bool` or an engine enum, or a nullable of
    one of those.
* **What counts as covered:**
  * A sealed type is covered when every leaf is covered, directly or through an intermediate sealed
    class.
  * `T?` additionally needs `nil`.
  * `Bool` needs both `true` and `false`.
  * Enums need every item.
* **Engine-class subjects** (`when inst { is Part => … }`) always need an `else`, because the
  engine hierarchy is open.
* **Redundancy.** An arm that can never match is a warning.
* **Missing cases** are reported by the highest class with no case covered: `is Polygon` rather
  than `is Square` and `is Triangle`.
* **Smart casts.** Each arm sees the subject smart-cast when the subject is a stable variable. A
  non-variable subject is bound to a hidden temporary first. An arm with several conditions and
  the arms after an `is` arm aren't narrowed.

### 3.7 Name resolution

* **Two namespaces**, types and values. `Players` names both the engine class (a type) and the
  service singleton (a value).
* **Top-level items are order-independent.** Script top-level statements run in order. Locals are
  lexically scoped, and shadowing with a new `let` is allowed.
* **Script locals stay out of items (Q41).** A script's top-level `let`s are locals of the script
  body: later top-level statements see them, but functions, methods and field initializers don't.
  Otherwise a function called before the `let` runs would read nil.
  The exception is a constant (Q63): an immutable `let` that is the only top-level `let` of its
  name, isn't named like an item, and is set to a literal, a string without interpolation, a
  negated number, or an array of those. Items see it, and codegen defines the ones they read
  above the items, so a function called early still finds the value. Items can't assign to it.
* **Prelude names are reserved, engine names can be shadowed (Q42, Q64).** A user item with the
  same name as a prelude type *or value* (`print`, `math`, `String`), or named `Roblox`, is an
  error. The engine bindings are declared in the `@global` namespace `Roblox`, so every engine
  class, data type, enum and global is reachable both as `Roblox.Part`, `Roblox.Enum.Material` or
  `Roblox.workspace` and without the prefix. A file's own item may take an engine name: in that
  file the name means the item, and `Roblox.` reaches the engine's. Codegen renames such an item in
  the output (`Part_`), so generated code that names the engine's still reaches it. Locals and
  parameters may shadow any of these names.
* **One name per item (Q43).** Every top-level item in a file needs its own name, whatever its kind:
  `class Point` and `fn Point` can't coexist, because a class name is also used as a value
  (`Point(1, 2)`, `Point.origin()`). The type/value split only matters for engine names such as
  `Players`. Imported names (§3.13) share this namespace.
* **Class graph checks.** The resolver reports inheritance cycles, subclassing a final class, a
  sealed subclass in another file, a duplicate impl, and an `impl B for C` where `B` isn't an
  ancestor of `C`.

### 3.8 Type tests (`is`) (Q15)

`x is T`, `x !is T` and `when x { is T => … }` are allowed only in two cases:

1. **Closed sets.** `x`'s static type is a sealed class (or nullable sealed), and `T` is one of its
   subclasses.
2. **Engine boundary.** `T` is an engine class and `x`'s static type is an engine class that's an
   ancestor of `T`.

Testing against a user open or abstract class, or against an interface, is a compile error:

```
error[E0410]: cannot test `is Slime` on a value of type `Enemy`
   │ `Enemy` is an open class: any file could add a subclass, so this check can't be exhaustive
   │ Help: add a method to `impl Enemy` and override it in `impl Enemy for Slime`,
   │       or make `Enemy` sealed if its subclasses are a fixed set
```

Two more rules keep tests meaningful:

* **No nullable targets (Q57).** `x is T?` is an error; test for nil separately (`x == nil ||
  x is T`, or a `nil` arm in `when`).
* **The test must be able to fail and to pass (Q58).** `T` must be a proper subclass of `x`'s
  type. A test that always passes for a non-nil value (`s is Shape` on a `Shape?`) or never passes
  (`c is Square` on a `Circle`) is an error (E0411); for the first, compare with `nil` instead.

Upcasts are always implicit. §10 explains the reasoning and the plan for engine types.

#### 3.8.1 Type-specialized fast paths: `specialize` (Q28)

Sometimes a generic path has a faster route for one concrete type. That's different from a type
switch: the program means the same thing either way, and the check only picks *how* the result is
computed. So it gets its own construct, with rules that keep it honest.

```rust
fn totalArea(shapes: Array<HasArea>) -> Number {
    let mut sum: Number = 0;
    for s in shapes {
        // FAST PATH: most shapes are circles; this inlines their area and skips the dynamic call.
        sum += specialize s {
            is Circle => math.pi * s.r * s.r,
            else => s.area(),
        };
    }
    sum
}
```

**Rules:**

1. **The `else` arm is mandatory, and it's the generic path.** It's checked with the subject at its
   *unnarrowed* type, so it must be correct for every value, including the ones the fast arms
   catch. Deleting every fast arm must leave a correct program.
2. **Targets must be concrete.** Allowed targets are final user classes, sealed leaves and engine
   classes. A fast path is about one concrete representation. Abstract or open targets would just be
   a type switch under another name. As with `is`, a target must be a proper subclass of the
   subject's type and can't be nullable.
3. **A justification comment is mandatory.** A `// FAST PATH: <reason>` comment must sit directly
   above the `specialize`, or compilation fails. Comments are visible to the compiler because the
   syntax tree is lossless (Q22). The comment makes reviewers see each fast path, and a project-wide
   grep lists all of them. Precisely (Q59): the run of `//` lines that ends on the line directly
   above the line holding `specialize` must start with `// FAST PATH:`, and the reason after it
   must not be empty. It may continue on the run's later lines. A blank line ends the run.
4. **Optional verification (later).** A `--verify-specializations` build would run both arms and
   assert equal results. It applies when both arms are side-effect-free expressions with
   `==`-comparable results. That catches a fast path that has drifted from the generic one.

**Why not `unsafe` plus a `// SAFETY:` comment?** Nothing here is unchecked: the type test happens
at runtime and the smart cast is sound. If `unsafe` covered this, it would stop meaning "the
compiler can't verify this". I'd reserve `unsafe { … }` (with your enforced `// SAFETY:` rule) for
genuinely unchecked escape hatches later: unchecked casts and inline raw Luau.

**Runtime type information costs nothing extra.** Because targets must be concrete:

| Target | Test | Extra runtime data |
|---|---|---|
| engine class | `x:IsA("Part")` | none |
| sealed leaf (tagged) | `x.__tag == "Circle"` | none (the tag already exists) |
| final metatable class | `getmetatable(x :: any) == Circle` | none: the class table *is* the metatable |

No ancestry tables and no per-object tags are needed. Plain-table classes can never be targets:
they have no supertypes, so a value of any other static type can't be one.

Lowering of the example (the compound assignment is pushed into the arms, the same way `return` is):

```lua
for _, s in shapes do
	if getmetatable(s :: any) == Circle then
		local circle = s :: Circle
		sum += math.pi * circle.r * circle.r
	else
		sum += s:area()
	end
end
```

### 3.9 Error handling: `Result` and `panic` (M11; decided in Q17, Q29, Q30, Q32 and Q84 to Q91)

There are two kinds of failure, and the language keeps them apart:

* **Bugs** call `panic(msg) -> Never`, which lowers to `error(msg)`. Panics aren't meant to be
  caught; the message is for the developer.
* **Expected failures** are values of type `Result<T, E>`:
  * `E` **must be a sealed class** or a class of a sealed hierarchy, so `Result<T, String>` is a
    compile error (E0331). Error variants may carry data in fields.
  * You construct results with `Ok(v)`, `Ok()` (when `T` is `Unit`) and `Err(e)`. `Ok` and `Err`
    aren't types: the type is `Result<T, E>`, and `Result<T, Never>` is one known to be `Ok`.

**The failure operators (Q84).** `T?` and `Result<T, E>` are both "a value, or something that
stops the computation": `nil` for a nullable, the error for a result. The same four operators work
on both, by one rule, which the prelude's built-in types implement. User types can't implement it
until traits and generics exist (§9).

| | value | `nil` / `Err(e)` |
|---|---|---|
| `x?` | the value | returned from the function: `nil`, or `Err(e)` |
| `x?.f`, `x?.m()` | `f` or `m()` of the value, wrapped again | kept: `nil`, or `Err(e)` |
| `x ?: d` | the value | `d` |
| `x!!` | the value | panic |

* **`?` (Q85).** On a `Result`, the function must return a `Result` whose error type the error
  fits, possibly through `@from` (below). On a nullable value, the function's result must be
  nullable, and `?` returns `nil`. In a lambda, `?` returns from the lambda, whose result type
  must be known: declared, or expected from where the lambda is passed. Anywhere else, and on a
  value that can't fail, `?` is an error (E0330). After `x?` on a local, the local is known to be
  `Ok` or non-nil. `await f()?` waits for the call, then propagates, as `await f()!!` does.
* **`?.` maps a result (Q86, closing O1).** `r?.f` is a `Result` holding `f` of the value, with
  `r`'s error passed along untouched, just as `x?.f` on a nullable keeps the `nil`. A method that
  itself returns a `Result` is flattened: `r?.m()` is `m`'s outcome when `r` is `Ok`, and the two
  error types are joined. To propagate first and then use the value, write `(r?).m()`. As in
  Kotlin, `?.` doesn't continue the chain: `r?.label?.upper()`.
* **`?:` and `!!`.** `r ?: d` gives the value or `d`, and `r!!` panics on an error (Q62), naming
  the expression.

**Consuming a result:**

* `when r { is Ok => … r.value …, is Err => … r.error … }` must cover both cases, and `if r is Err
  { return …; }` leaves `r` known to be `Ok`. `is` on a result names only `Ok` or `Err` (E0411).
* `r.value` and `r.error` exist only once a check says which case `r` is (E0332). They're places
  like a `let` field, so `when r.error { is Bank => r.error.cause }` narrows them too.
* Helpers: `r.ok() -> T?`, `r.unwrapOr(x)`, and `r.expect("msg")`, which panics with a message.
* **Must use.** A result that's thrown away is an error (E0329): as a statement, as the arms of a
  statement `if` or `when`, or as the value a lambda without a result ends in. `let _ = f();`
  discards one on purpose. M12's rule that every resource has an owner (§3.14) uses the same
  check.
* **`?` conversion.** Suppose the callee returns `E1` and the current function returns `E2`:
  * If `E1 <: E2` (same sealed hierarchy), `?` passes the error through.
  * Otherwise, if `E2` has exactly one variant with a single `@from` constructor parameter of type
    `E1`, `?` wraps the error in that variant automatically (Q30). `@from` is only allowed on that
    one parameter of a class of a sealed hierarchy (E0513).
  * Anything else is an error that asks for an explicit `when`.
* **Results are second-class values (Q29).** A `Result` may be a function's or a function type's
  result, a `let` local, a `when` subject, an operand of `?`, `?.`, `?:`, `!!` or `is`, or a method
  receiver. It may not be a field type, a parameter, an array or map element, nullable, or hold
  another `Result` (E0328). That keeps the lowering allocation-free (below). To store an outcome,
  convert it (`r.ok()`) or use your own sealed class.

```rust
pub sealed class BankError;
pub class Frozen : BankError();
pub class Insufficient(pub let short: Int) : BankError();

pub sealed class ShopError;
pub class SoldOut : ShopError();
pub class Bank(@from pub let cause: BankError) : ShopError();   // `?` wraps a BankError into Bank

fn withdraw(account: Account, amount: Int) -> Result<Int, BankError> {
    if account.frozen { return Err(Frozen()); }
    if amount > account.balance { return Err(Insufficient(amount - account.balance)); }
    account.balance -= amount;
    Ok(account.balance)
}

fn buy(account: Account, item: Item) -> Result<Unit, ShopError> {
    if item.stock == 0 { return Err(SoldOut()); }
    withdraw(account, item.price)?;                 // on Err(e): return Err(Bank(e))
    item.stock -= 1;
    Ok()
}

fn tryBuy(account: Account, item: Item) {
    let r = buy(account, item);
    when r {
        is Ok => print("bought!"),
        is Err => when r.error {
            is SoldOut => print("sold out"),
            is Bank => print("the bank said no"),
        },
    }
}
```

**Lowering: Luau's multiple returns, in the same `ok, value` shape as `pcall`.** Neither the
success path nor the propagation path allocates; only the error object itself does. Hand-written
Luau consumes these functions exactly as it consumes `pcall`. This is the compiler's output for
the example above, which passes strict mode under both solvers:

```lua
local function withdraw(account: Account, amount: number): (boolean, number | BankError)
	if account.frozen then
		return false, Frozen.new()
	end
	if amount > account.balance then
		return false, Insufficient.new(amount - account.balance)
	end
	account.balance -= amount
	return true, account.balance
end

local function buy(account: Account, item: Item): (boolean, ShopError?)
	if item.stock == 0 then
		return false, SoldOut.new()
	end
	local ok, value = withdraw(account, item.price)
	if not ok then
		return false, Bank.new(value :: BankError)
	end
	item.stock -= 1
	return true, nil
end

local function tryBuy(account: Account, item: Item)
	local rOk, r = buy(account, item)
	if rOk then
		print("bought!")
	elseif (r :: ShopError).__tag == "SoldOut" then
		print("sold out")
	else
		print("the bank said no")
	end
end
```

* `Result<T, E>` lowers to `(boolean, T | E)`, and `Result<Unit, E>` to `(boolean, E?)`. A
  function type's result is the same pack.
* A `let r` result becomes two locals, `rOk` and `r`. Returning a call that returns a result
  passes both values on: `return withdraw(a, n)`.
* After the flag is checked, the second value is cast to the side that's known, which is always a
  legal downcast.
* `?` on a nullable is `if x == nil then return nil end`. `r?.m()` assigns a new pair in an `if`
  on the flag; `?:`, `ok()` and `unwrapOr` are `if`-expressions on it.
* A lambda containing `?` isn't inlined into a loop (§4.11), since `return` would leave the loop's
  function.

**`Unknown` (Q87).** Engine values of type `Variant`, such as what a DataStore holds, are `Unknown`,
which source files may use too: as a parameter, a local, or a map value. It can be compared with
`nil` and passed on. `is` narrows it to `Int`, `Number`, `String`, `Bool`, `Array<Unknown>` or
`Map<String, Unknown>` (E0410 for anything else), lowered to `type(v) == "number"` and the like; an
`Int` also needs `v % 1 == 0`. DataStores keep a table either as an array or as a map with string
keys, so `Array<Unknown>` tests for a table whose first element exists or that's empty, and
`Map<String, Unknown>` for one without a first element.

**Engine APIs (Q88 to Q91).** Members tagged `@throws(E)` in the bindings return `Result<T, E>`. The
call runs through `pcall`, and a failure message becomes an error through `E.fromMessage`:

```rust
let saved = await store.GetAsync(key)?;       // Result<Unknown, DataStoreError>
```
```lua
local ok, value: any = pcall(function()
	return (store:GetAsync(key))
end)
if not ok then
	return false, DataStoreError.fromMessage(tostring(value))
end
local saved = value :: any
```

* **The call.** The receiver and arguments are evaluated before `pcall`, so only the member's own
  failure is caught; a call in an argument is saved in a local first. The function returns only
  the first value, the one mooncake binds. The message is converted only where the error is used:
  `?:`, `ok()` and `!!` don't convert it.
* **Which members get `@throws`.** Only those whose failures are expected in normal operation, by
  `bindings/overrides.toml`'s `[throws]` table and its hand-written signatures:
  * DataStores (`mooncake.datastore.DataStoreError`): `GetAsync`, `SetAsync`, `UpdateAsync`,
    `RemoveAsync` and `IncrementAsync` of `GlobalDataStore`, written by hand with `Unknown` for
    `Variant` and without the `DataStoreKeyInfo` and option arguments, plus `ListKeysAsync`,
    `ListVersionsAsync`, `RemoveVersionAsync` and `ListDataStoresAsync`.
  * `HttpService` (`mooncake.http.HttpError`): `GetAsync` and `PostAsync` without headers, and
    `JSONDecode`, written by hand. `JSONEncode` doesn't throw on valid input.
  * Roblox's web services (`mooncake.service.ServiceError`): the user lookups of `Players`
    (`GetNameFromUserIdAsync`, `GetUserIdFromNameAsync`, `GetFriendsAsync` and others),
    `MarketplaceService`'s ownership checks, `TeleportService.TeleportAsync`, and
    `MessagingService`'s `PublishAsync` and `SubscribeAsync`, written by hand.
* **Misuse stays a panic.** An engine error caused by misuse, such as parenting to a locked
  instance or `GetDataStore` in an unpublished place, isn't a `Result`.
* **Engine errors still contain strings.** Roblox reports them as text, so each engine error class
  has a residual `Other(code: Int?, message: String)` variant (Q32). `DataStoreError`'s variants
  follow the code ranges of Roblox's error codes: `Invalid` (100 to 199, retrying won't help),
  `Throttled` (300 to 399, wait and retry), `Unavailable` (400 to 599, retry later) and `Other`.
  `HttpError` has `Status(code, message)` for an `HTTP 404 (Not Found)` message, `Disabled` when
  HTTP requests aren't enabled, and `Other`; `ServiceError` has `Status` and `Other`. Each variant
  keeps the message.
* **The compiler's own modules (Q89).** The error classes and their `fromMessage` mappers are
  ordinary mooncake, in modules built into the compiler (`bindings/support/*.mc`): `mooncake.datastore`,
  `mooncake.http` and `mooncake.service`. They're analyzed with every project and imported like any
  module (`import mooncake.datastore.{DataStoreError, Throttled};`), and a module's Luau is written
  only when an output requires it.
* **Where they go (Q90).** In a `mooncake` folder of the output directory Rojo puts under
  `ReplicatedStorage` (`out/shared/mooncake/datastore.luau` with `rojo init`'s layout, required as
  `ReplicatedStorage.Shared.mooncake.datastore`), or in `[build] support` (§6.3). A source file
  whose output would land in that folder, or whose module path starts with `mooncake`, is an error
  (E0234). So does the runtime of scopes, `Scope.luau` (§3.14).
* **Parsing messages (Q91).** The prelude's `String` gains `toInt() -> Int?` and
  `toNumber() -> Number?` (`tonumber`), which the mappers use and user code may too.

### 3.10 Execution contexts: server / client / shared (decided in Q21)

* **Every file has a context:**
  * `.server.mc` files are `server`; `.client.mc` files are `client`.
  * Module files get their context from the manifest's directory mapping (§6.3, Q31). Unmapped
    modules are `shared`.
* **What each context may use:**
  * Server files can't use `@context(client)` members, and client files can't use
    `@context(server)` members.
  * Shared files may use only untagged members.
  * Client files can't import server modules (and vice versa), and shared modules can import only
    shared modules (E0227, §3.13).
* **Context-dependent types.** `Players.LocalPlayer` is a non-null `Player` in client files and a
  compile error elsewhere. Today it's a `Player?` that's silently nil on the server.
* **Typed remotes build on this.** A remote declared once produces its server half in a server
  context and its client half in a client context.
* **Scope.** File contexts and member checks are enforced since v1 (M8), and the import rules
  since M10.

### 3.11 Yield points: `await` and `yields` (v1; decided in Q18)

* **Which calls need `await`.** A call to an engine member tagged `@yields` (for example
  `WaitForChild`, `task.wait`), or to any function with the `yields` effect, must be written
  `await f(…)`. A missing `await` is an error with a fix-it. An `await` on a call that doesn't yield
  is a warning.
* **How `yields` is assigned.**
  * A function yields when its body contains an `await`. Since every call of a yielding function
    must be awaited, this is the same as a fixpoint over the call graph.
  * Private functions and private final methods take that as their effect.
  * `pub` functions must write it, `fn load(…) yields -> T`, so a public API can't silently start
    yielding. So must interface methods and `open` or `abstract` methods, whose implementations are
    chosen at run time.
  * `yields` is part of a method's signature (Q61): overrides and implementations must match the
    method they override exactly.
* **Construction never yields (Q60).** Field initializers and `init` blocks can't `await`, so
  `C(…)` never needs `await`.
* **Lowering.** `await` compiles to nothing: Luau threads are stackful coroutines. It exists so the
  points where other code can interleave are visible to readers, and so §11's `atomic { }` and
  structured concurrency are additive later, not breaking.
* **Script top level.** Top-level statements in script files run in the script's own thread, so
  they may `await`.
* **Lambdas (M9).** A lambda yields when its own body awaits, and its type says so:
  `fn(Player) yields`. That `await` doesn't make the enclosing function yield, and a lambda may
  wait even inside a field initializer, since it runs later. A call of a function value whose type
  says `yields` must be awaited.

### 3.12 Lambdas and function types (M9)

* **Syntax (Q66).** `|x| x * 2`, `|a: Int, b: Int| a + b`, `|| print("hi")`, and
  `|x: Int| -> Int { … }` with a declared result type and a block body. Function types are
  `fn(Int, String) -> Bool`, `fn()` for a procedure, and `fn(Player) yields` for one that may wait.
  `fn() -> Int?` returns `Int?`; a nullable function type is `(fn() -> Int)?`, or `fn()?` without
  a result.
* **Checking.** A lambda checked against a function type takes its parameter and result types
  from it. Its parameters may be annotated instead; without either, E0309 asks for an annotation.
  With no expected result type, the result is the join of the body's value and every `return`'s.
  A lambda checked against a procedure type may end in a value, which is discarded, so
  `xs.forEach(|x| ys.push(x))` works.
* **`return`** inside a lambda returns from the lambda. `break` and `continue` can't leave it
  (E0213).
* **Captures.** A lambda sees the locals around it and shares them: assigning a captured
  `let mut` local changes it for everyone. Smart casts follow Q69 (§3.4).
* **Yielding (§3.11).** A lambda that awaits where the expected function type can't yield is
  E0327. Collection methods take functions that don't yield (Q71); a `for` loop can wait.
* **Function values.** A named function is a value of its function type: `let f = double;`,
  `xs.filter(isEven)`. Methods aren't values (E0209); a lambda wraps a call: `|x| obj.m(x)`. A
  declaration-file function is a value unless it's generic, an intrinsic, overloaded, or has
  optional parameters; a variadic one such as `print` takes the shape of the expected function
  type when its parameters fit (`let say: fn(String) = print;`), and needs one.
* **Calls of function values.** `f(x)` calls a local, a field (`self.onDone()`), any expression
  (`(|x| x)(1)`, `adders[0]!!(1)`), or an extern `let` of function type. A nullable one must be
  checked first. `obj?.field()` on a function field isn't supported yet.
* **Equality.** Functions compare by reference, like objects.
* **Generic declaration-file methods** such as `map<U>` infer their type parameters from the
  arguments in order; a lambda argument gets the known parameter types and its result is inferred.
  A type parameter the arguments don't determine is E0309.
* **Type packs (Q71).** A declaration-file class or function may end its type parameters with a
  pack, `<..T>`, which stands for any number of types: `Signal<..T>` covers `Signal` and
  `Signal<InputObject, Bool>`. A pack can only be spread with `..T`: as the last parameter of a
  function type, `fn(..T)`, or as a function's result, `-> ..T`, which is `Unit` for no types,
  the type itself for one, and an error at the call (E0326) for several. Misuse is E0223.

### 3.13 Modules and imports (M10)

```rust
// src/shared/dice.mc
pub class Dice(let mut seed: Int);

impl Dice {
    pub fn roll(self, sides: Int) -> Int {
        self.seed = (self.seed * 1103515245 + 12345) % 2147483648;
        self.seed % sides + 1
    }
}

// src/server/tower.server.mc
import shared.dice.Dice;

let dice = Dice(42);
print(dice.roll(6));
```

* **Module paths.** Every module file under the source directory has a path: its directories and
  its name without `.mc` (or `.d.mc`), joined with `.`. `src/shared/dice.mc` is `shared.dice`.
  `init.mc` stands for its directory, as Rojo makes `init.luau` the folder's ModuleScript:
  `src/shared/init.mc` is `shared`. Scripts have no path and can't be imported, and neither can a
  file or directory whose name isn't an identifier.
* **Import forms (Q72).** An import names one item, several items of one module, or a module:

  ```rust
  import shared.dice.Dice;           // `Dice`
  import shared.dice.{Dice, roll};   // `Dice` and `roll`
  import shared.dice;                // `dice`, used like a namespace: `dice.roll(6)`, `dice.Dice`
  ```

  `import a.b;` imports the module `a.b` when there is one, and otherwise the item `b` of the
  module `a`. An unknown module or item is E0224. Imports may sit anywhere among a file's
  top-level items, and are visible in the whole file.
* **Names.** An imported name joins the file's one item namespace (Q43): clashing with an item or
  another import is E0203. Like an item, it can't take a prelude name (E0204) and may shadow an
  engine name. An import is private to its file; re-exporting (`pub import`) isn't supported.
* **Cycles.** Imports between modules can't form a cycle (E0226), because Luau's `require` fails on
  one at run time. Items inside one file still refer to each other in any order.
* **Contexts (§3.10).** A client file can't import a server module or the other way round, and a
  shared module imports only shared modules (E0227).
* **Visibility (Q11).** Only `pub` items can be imported, and only `pub` fields, methods and
  associated functions can be used from another file (E0225). A method in `impl I for C` or
  `impl B for C` is as visible as the method it implements (Q55), and an interface's methods are
  as visible as the interface.
  Levels between file-private and `pub`, for a package or a directory of modules, are planned
  (O2).
* **Private types in public signatures (Q73).** A `pub` item may mention only `pub` types (E0229):
  in a pub function's parameters and result, a pub class's constructor parameters, pub fields and
  pub methods and associated functions, and a pub interface's methods. A pub class's superclass,
  a pub interface's superinterfaces and the subclasses of a pub sealed class (its cases) must be
  pub too. Every class that reaches another file can then be named there, in mooncake and in the
  Luau output.
* **Inheritance across files (Q74).** A class may extend an `open` or `abstract` class from
  another file and implement an interface from another file. Impl blocks follow the orphan rule
  (§3.5). A sealed class keeps its cases in its own file.
* **User declaration files (Q76).** A `.d.mc` file under the source directory describes Luau
  written by hand or installed as a package. It's a module (`import shared.util.lerp;`) whose
  declarations are all public, and it adds no global names: `@global` stays with the built-in
  declaration files. It describes one of:
  * the `.luau` file beside it with the same name (`util.d.mc` and `util.luau`), which the build
    copies to the output directory;
  * a module at a fixed place in the game, given by a `@require` attribute at the top of the
    file, as for a Wally package:

    ```rust
    @require("ReplicatedStorage.Packages.Promise")

    extern class Promise<T> {
        fn andThen<U>(callback: fn(T) -> U) -> Promise<U>;
    }
    ```

  A declaration file with neither is E0230. The Luau module returns a table holding the declared
  functions, `let`s, namespaces and class tables, and exports a type for each declared class
  (`export type Promise<T> = …`); constructors are called as `Promise.new(…)`.

### 3.14 Lifetimes: `Destroyable`, scopes and scoped classes (M12; decided in Q78 to Q83 and Q92 to Q95)

Most leaks in Roblox games are connections and objects that outlive what they serve: a
`Heartbeat` listener still running after its turret is gone, or a `CharacterAdded` connection per
player that nothing disconnects. Luau leaves cleanup to convention (Maid, Trove, Janitor).
mooncake makes ownership part of the language: every resource has an owner, and a resource without
one is a compile error.

`scope`, `scoped`, `on`, `own` and `defer` are keywords (§1). The thread half of §11 (`spawn`,
cancellation, `select`) builds on these scopes later.

**`Destroyable` (Q79).** The prelude declares:

```rust
pub interface Destroyable {
    fn destroy(self);
}
```

* Anything that holds resources implements it: every scoped class (generated, below), the built-in
  `Scope`, and classes that implement it by hand, such as one wrapping a Luau library object.
* `destroy` must be safe to call twice. The generated ones are.
* In Luau the method is named `Destroy`, like `Instance:Destroy()`, so Maid, Trove and Janitor
  accept mooncake objects. Codegen writes every member named `destroy` as `Destroy`.
* It's an `extern interface` in the prelude: declaration files may declare interfaces (§5).
* `Connection` and `Instance` aren't `Destroyable`, since engine classes can't implement interfaces
  before §10. Every place that takes something to clean up accepts them too: a `Connection` is
  cleaned up with `Disconnect`, an `Instance` with `Destroy`.

Below, a **resource** is a `Connection` or a `Destroyable`.

**Every resource has an owner (Q80).** In the body of a function, method or lambda:

* An expression statement whose value is a resource is an error (E0336), for example
  `part.Touched.Connect(f);` or `Turret(part);`. So are the other places a value is thrown away:
  a discarded arm, and the value a procedure lambda ends in.
* So is a `let` local holding a resource that's never read, unless `own` initialized it: the scope
  already owns that resource, and the local is there to cut it early, like `aim` in the example
  below.
* A resource gets an owner by being `own`ed (below), stored in a field or collection, passed as an
  argument or returned. A value produced by `own` or `s.add(…)` is already owned. `let _ = e;`
  drops a resource on purpose, for one meant to live as long as the game.
* A script's top-level statements are exempt: what they create lives as long as the script.
* Instances aren't resources for this rule. An instance parented into the game is owned by the
  tree, as in plain Roblox; `own` is how code says it goes when its owner goes.
* It's the check behind `Result`'s must-use (§3.9), and like it, it only catches a dropped value. A
  resource stored in a field that nothing destroys still leaks; scoped classes give such fields an
  owner.

**Scopes (Q81).** A scope owns resources and cleans them all up when it ends, in reverse order of
registration. Three forms register on the current scope:

* `on signal |params| { … }` connects the listener and owns the connection. It's
  `own signal.Connect(|params| { … });` without the handle, and the listener may wait. The
  parameters are the event's, and for an event that passes none they may be left out:
  `on part.Destroying { … }`. The signal is a postfix expression (a path, field or call).
* `own e` is a prefix expression, like `await`. It owns `e`, which is a `Connection`, an `Instance`
  or a `Destroyable`, not nil (E0333), and evaluates to `e` with its type: `let beam = own Beam();`.
* `defer { … }` runs the block when the scope ends. The block can't wait, and like a lambda's,
  `return`, `break` and `continue` in it can't leave it.

The current scope is the innermost of:

* **`scope { … }`**, a block statement. Its scope ends when the block is left, by finishing or by
  `return`, `break`, `continue` or `?`. A panic leaving the block ends it too: the cleanup runs,
  then the panic continues with its message unchanged (Q92).
* **`scope(until: e) { … }`**, where `e` is an `Instance`, evaluated once. The scope outlives the
  block: it ends when `e` is destroyed or, if `e` is a `Player` (checked at run time), also when
  that player leaves, since a leaving player's `Player` isn't reliably destroyed. The block doesn't
  wait.
  * Only `Destroy` fires `Destroying`. An `e` that's already destroyed when the scope is bound never
    ends it, and neither does an instance that's only removed from the game.
  * Whether a character is destroyed on respawn depends on
    `Workspace.PlayerCharacterDestroyBehavior`, so `until` treats a character the way it treats a
    `Player` (Q94): the scope also ends when its player leaves or the character is replaced
    (`CharacterRemoving`), however that property is set.
* **a scoped class's own scope**, in its field initializers, `init` blocks and methods, and in
  lambdas inside them.

Rules:

* `on`, `own` and `defer` without a current scope are errors (E0334), except `on` in a script's
  own top-level code, which connects for the script's lifetime. Inside a listener there, `on`
  needs a scope like anywhere else.
* A lambda can't register on a `scope { … }` block's scope (E0335), since it may run after the
  block has ended. An `until` scope or an object's scope is fine.
* `on` needs an event, a `Signal` (E0337), and `until` an `Instance`.

```rust
on Players.PlayerAdded |player| {                      // a script's top level: lives with the script
    scope(until: player) {
        on player.CharacterAdded |character| { equipLoadout(character); }
        on RunService.Heartbeat |dt| { tickBuffs(player, dt); }
        defer { print("${player.Name} cleaned up"); }
    }
}
```

**Scoped classes (Q82).** `scoped` or `scoped(until: e)` written directly before `class` gives
each object its own scope:

```rust
pub scoped(until: part) class Turret(part: Part) {   // `until` may use ctor params only
    let beam: Beam = own Beam();                       // destroyed with the turret
    let mut target: Enemy? = nil;
    init {
        self.beam.Parent = part;
        own Tracker(part);                             // a scoped object the turret owns
        let aim = own RunService.Heartbeat.Connect(|dt| self.aim(dt));   // kept to cut early
        on part.Touched |hit| { … }
        defer { print("turret gone"); }
    }
}
```

* **It implements `Destroyable`.** Being scoped is what makes `C <: Destroyable`: the one case
  where the class header, not an impl block, makes a class implement an interface, because a
  scope changes construction. `destroy` is generated and final, and ends the object's scope.
  Writing `impl Destroyable for C` for a scoped class is an error (E0514); cleanup code goes in
  `defer`.
* **Construction.** The scope exists before the field phase (§3.5) and is bound to `until` first,
  so field initializers may use `own`. `until`'s expression follows the field-initializer rule:
  constructor parameters only.
* **After `destroy`**, registering on the object's scope panics. Use after destroy isn't checked
  statically.
* **Inheritance.** A subclass of a scoped class is written `scoped` too, and shares its base's
  scope (one scope per object). It may add its own `until`; the scope ends at whichever comes
  first. A scoped class can't extend a class that implements `Destroyable` by hand, and a class
  that isn't scoped can't extend a scoped one (E0515).
* **Owning one.** A scoped object is a resource, so constructing one follows Q80: inside a scope,
  `own Turret(part)`.

**The `Scope` class.** A scope as a value, for lifetimes that no block or class fits, such as a
round kept in a field. `Scope()` makes one that ends when destroyed, and `Scope.until(e)` one that
also ends when `e` is destroyed. `s.add(x)` takes a `Connection`, `Instance`, `Destroyable` or
`fn()` (run at cleanup) and returns it; it isn't called `own` because `own` is a keyword, which
can't be a method name. `Scope` is `Destroyable`.

**Lowering (Q83, Q93, Q95).** Scopes are objects from a small runtime module, the first runtime
code mooncake emits: `Scope.luau`, written by hand in Luau and kept among the compiler's own
modules (§3.9, Q93). With `rojo init`'s layout it's at `ReplicatedStorage.Shared.mooncake.Scope`,
and `[build] support` moves it with the others. A declaration file, `mooncake/Scope.d.mc`, stands
for it in the project, so it's required like any module, and `build` writes it only when an output
requires it. A file analyzed without a project, such as one open in an editor, assumes
`rojo init`'s place for the compiler's modules.

* `Scope.new()` makes a scope: a list of items and a `destroyed` flag, with a metatable whose
  `Destroy`, `destroy` and `add` methods make a scope usable as a `Destroyable`.
* `Scope.own(scope, value)` appends `value` and returns it, typed `<T>(self: Scope, value: T) -> T`,
  so `own` keeps its operand's type in the output. It errors on a destroyed scope.
* `Scope.bindTo(scope, inst)` implements `until` (a Luau keyword). It owns an `inst.Destroying`
  connection that destroys the scope. When `inst` is a `Player`, or a character
  (`Players:GetPlayerFromCharacter`), it also owns a `Players.PlayerRemoving` connection for that
  player and, for a character, a `CharacterRemoving` one for that character (Q94).
* `Scope.destroy(scope)` returns at once if the scope is destroyed, and otherwise walks the items
  in reverse: it calls a function, disconnects a connection and calls `:Destroy()` on anything
  else.
* `own e` is `Scope.own(scope, e)`. `on s |x| { … }` is `Scope.own(scope, s:Connect(function(x: T)
  … end))`, or a plain `s:Connect(…)` in a script's top-level code, and `defer { … }` is
  `Scope.own(scope, function() … end)`. One list, sorted out by `typeof` at destroy time, costs no
  closure per item.
* `Scope()` is `Scope.new()`, `Scope.until(e)` is `Scope.bound(e)`, `s.add(x)` is
  `Scope.own(s, x)` and `s.destroy()` is `Scope.destroy(s)`. The type `Scope` is `Scope.Scope`,
  which the module exports. `Destroyable` is a type alias each file that uses it declares:
  `type Destroyable = { Destroy: (self: any) -> () }`.
* `scope { … }` is `local scope = Scope.new()`, then the block in a function under `pcall` (Luau
  can yield through it), then `Scope.destroy(scope)`. A panic still reaches `Scope.destroy` and is
  then raised again with `error(message, 0)`, which keeps the message as it was (Q92). When the
  block can be left early, the function returns how (Q95): `return 1, values…` for a `return`
  (also one that `?` makes), `return 2` for a `break` and `return 3` for a `continue` that leave
  the block. Loops inside the block keep their own `break` and `continue`, and lambdas their own
  `return`. After the cleanup, the exit is carried out; when the block never finishes, its last
  kind of exit is the `else`:

  ```lua
  local scope = Scope.new()
  local ok: boolean, exit: any, value: any = pcall(function(): (number?, ...any)
  	Scope.own(scope, Timer.new(`check {x}`))
  	if x < 0 then
  		return 2
  	end
  	return 1, x
  end)
  Scope.destroy(scope)
  if not ok then
  	error(exit, 0)
  end
  if exit == 1 then
  	return value
  else
  	break
  end
  ```

  A block that can't be left early is `local ok: boolean, message: any = pcall(function() … end)`.
  Since the block is a function in Luau, Luau doesn't carry the refinements around it inside, nor
  the ones inside it out: the checker treats them as facts Luau can't see, so reads get a cast.
  `scope(until: e)` binds `e` and destroys nothing at the block's end, so its block runs as it is,
  in a `do … end`.
* A scoped class's `new` makes the one scope and keeps it in a local, binds each class's `until`,
  and stores it in `__scope` as the object's first field. Field initializers own through the
  local; `init` blocks and methods through `self.__scope`. A base in another file is built through
  its `__fields` helper (§4.9): `new` stores the scope in `fields.__scope` first, and the helper
  takes it from there and binds the base's `until`, since only the helper sees the base's
  constructor arguments.
* The scoped class whose base isn't scoped gets the `__scope` field and a generated `Destroy`;
  subclasses inherit both:

```lua
type Destroyable = {
	Destroy: (self: any) -> (),
}

type Turret = Destroyable & {
	__scope: Scope.Scope,
	beam: Beam,
	target: Enemy?,
	aim: (self: Turret, dt: number) -> (),
}

function Turret.new(part: Part): Turret
	local scope = Scope.new()
	Scope.bindTo(scope, part)
	local self = (setmetatable({ __scope = scope, beam = Scope.own(scope, Instance.new("Beam")), target = nil }, Turret) :: any) :: Turret
	Turret.__init(self, part)
	return self
end

function Turret.__init(self: Turret, part: Part)
	self.beam.Parent = part
	Scope.own(self.__scope, Tracker.new(part))
	local aim = Scope.own(self.__scope, RunService.Heartbeat:Connect(function(dt: number)
		Turret.aim(self, dt)
	end))
	Scope.own(self.__scope, part.Touched:Connect(function(hit: BasePart)
		…
	end))
	Scope.own(self.__scope, function()
		print("turret gone")
	end)
end

function Turret.Destroy(self: Turret)
	Scope.destroy(self.__scope)
end
```

The runtime and these shapes pass luau-lsp with the Roblox definitions under both solvers,
`bindTo` and the `pcall`'d function typed `(): (number?, ...any)` included. In `Scope.destroy`,
each item must be cast where it's called (`(item :: any)()`): the new solver can't call an `any`
local after `type()` or `typeof()` has refined it. M12 implements all of §3.14.

---

## 4. Lowering to Luau

Every output file starts:

```lua
--!strict
-- Generated by mooncake 0.1.0 from src/shapes.mc. Do not edit.
```

### 4.1 Functions and lets

```rust
fn clamp(x: Number, lo: Number, hi: Number) -> Number {
    if x < lo { lo } else if x > hi { hi } else { x }
}
let limit = clamp(12, 0, 10);
let mut total = 0;
total += limit;
```
```lua
local function clamp(x: number, lo: number, hi: number): number
	return if x < lo then lo elseif x > hi then hi else x
end

local limit = clamp(12, 0, 10)
local total = 0
total += limit
```

* **Top-level functions** become `local function`. When a body refers to a function declared later,
  codegen emits a typed forward declaration (`local isOdd: (n: number) -> boolean`) and then
  `function isOdd(...)`. That pattern is verified under both solvers.
* **Exports.** `pub` items also go into the module's returned table (§4.9).
* **Name collisions.** Identifiers that collide with Luau keywords or used Luau globals are renamed
  deterministically (`end_`). Temporaries get readable names (`tmp`, `tmp2`) from a scope-aware
  fresh-name generator.

### 4.2 Expressions that need statements

`lower_expr` returns a Luau expression plus a list of statements that must run first.

* **Pure-expression arms.** An `if`/`when` whose arms are all pure expressions becomes a Luau
  if-expression. One that has an `elseif` and would run past 100 columns is printed with each
  `elseif` and the `else` on its own line.
* **Arms with statements.** Otherwise the compiler declares a typed local
  (`local x: number`) and assigns it in each branch.
* **Tail position.** `return when …` pushes the `return` into each arm.
* **Evaluation order.** If a sub-expression needs hoisting, every earlier sibling with side effects
  is hoisted too, so left-to-right order is kept.
* **Short-circuit operators.** `&&`/`||` whose right side needs hoisting turn into an `if`
  statement, so short-circuiting is kept.

### 4.3 Null operators

| mooncake | Luau |
|---|---|
| `a?.m()` (a is a local) | `if a ~= nil then <call> else nil` |
| `f()?.m()` | `local tmp = f()` hoisted, then as above |
| `xs?.push(v)` (no result) | `if xs ~= nil then table.insert(xs, v) end` |
| `a ?: b`, `a` not `Bool?` | `a or b` |
| `a ?: b`, `a: Bool?` | `if a ~= nil then a else b` |
| `a?.f ?: b`, `f` can't be nil | `if a ~= nil then a.f else b` |
| `a ?: { stmts; v }` | `local tmp: T` / `if a ~= nil then tmp = a else stmts; tmp = v end` |
| `let p = x ?: return;` | `if x == nil then return end` / `local p = x` (tests `x` so Luau refines it too) |
| `x!!` | `if x == nil then error("`x` was nil") end`, then `x` (anything but a local or a field of one is saved in a temporary first) |

A call or default that needs statements runs them inside the `if`, so it's still only evaluated
when needed.

**Making Luau see the same narrowing.** Codegen relies on Luau's own refinement where it reliably
applies. These cases were verified under both solvers:

* `x ~= nil`, `x == nil`, `not (x == nil)`, and `x == "a"` with a non-nil value
* `if` statements and `if` expressions, including `elseif` chains
* early `return`/`error`, and `break`/`continue` in loops
* `and` chains, and `or` before an early exit
* `while x ~= nil do`
* singleton tag checks
* `x:IsA("Part")` on engine types: luau-lsp's Roblox definitions refine on it. That was verified
  with the pinned definitions under both solvers, and an unrefined access is correctly rejected.

Luau doesn't refine after an assignment (old solver), after an initializer of an annotated local,
after a call to a function returning `never`, after a `while` loop, or on a condition that codegen
had to split into statements. The checker records which of its facts come from such places, and
codegen casts each use of those: `#(s :: string)`, or `x = (x :: number) + 1` for compound
assignment. A local `when` subject is tested by name, so its arms refine as the checker's do.

### 4.4 Primitives, strings, arrays

* `"hp: ${self.hp}"` becomes `` `hp: {self.hp}` ``, and `"hi $name"` becomes `` `hi {name}` ``.
* `!x`, `&&`, `||` and `!=` become `not x`, `and`, `or` and `~=`.
* `for x in xs` becomes `for _, x in xs do`.
* **Ranges.** `for i in a..b` becomes `for i = a, b - 1 do`, and `..=` becomes `for i = a, b do`.
  Literal bounds are folded.
* **Indexes are always 0-based (Q3).** That covers arrays, `enumerate()`, `indexOf`, and string
  positions (`s.find`, `s.sub`). It isn't configurable, so an index means the same thing in every
  mooncake project and package. The `+1`/`-1` shift to Luau's 1-based tables happens only in the
  generated code:

  | mooncake | Luau |
  |---|---|
  | `xs[i]` | `xs[i + 1]` (`xs[0]` folds to `xs[1]`) |
  | `for (i, x) in xs.enumerate()` | `for i1, x in xs do local i = i1 - 1` (the shift is dropped when `xs` is a `let` local and `i` is only used to index it) |
  | `xs.indexOf(v)`, `s.find(…)`, `s.sub(i, j)` | positions shifted by 1 at the boundary |

* **Reads (Q16).** `xs[i]` has type `T?`. Out-of-bounds is a nil that the type system makes you
  handle. `xs.first()` and `xs.last()` are also `T?`, and `for` loops and `enumerate()` cover most
  uses without indexing at all. So `xs[i] += 1` is an error: `xs[i]` may be nil.
* **Writes.** `xs[i] = v` works only on `MutArray`, and only for `0 ≤ i ≤ len`, where
  `i == len` appends. Anything else would create a hole, so it's bounds-checked with one `#xs`
  comparison, which panics with `index 5 out of bounds for length 3` (Q48). A release profile
  could drop the check later.
* **`enumerate()`** is only valid as a `for` loop's iterable (Q48).
* **Ranges** take `Int` bounds (Q48).
* **Maps.** `m[k]` reads a `V?`, and `m[k] = v` writes on a `MutMap`. `MutMap()` creates an empty
  map whose key and value types come from the expected type:
  `let m: MutMap<String, Int> = MutMap();` (Q46). `for (k, v) in m` becomes `for k, v in m do`,
  in Luau's unspecified order (Q48).
* **Built-in methods (Q45).** The prelude declares these, Luau-style; each lowers to its own code:

  | Type | Methods |
  |---|---|
  | `Number` (and `Int`) | `floor()`, `ceil()`, `round()`, `trunc()` → `Int`; `div(other)` → `Int` (`a // b`); `abs()` |
  | `String` | `len()` (bytes), `upper()`, `lower()`, `sub(start, end)` (`[start, end)`), `find(needle)` → `Int?` (plain text), `contains(needle)`, `rep(n)`, `split(separator)` → `MutArray<String>` |
  | `Array<T>` | `len()`, `isEmpty()`, `first()` / `last()` → `T?`, `contains(v)`, `indexOf(v)` → `Int?`, `enumerate()` |
  | `MutArray<T>` | `push(v)`, `pop()` → `T?`, `insert(i, v)`, `removeAt(i)` → `T?` (`nil` when out of range), `clear()` |
  | `Map<K, V>` | `containsKey(k)`, `keys()` / `values()` → a fresh `MutArray` |
  | `MutMap<K, V>` | `remove(k)`, `clear()` |

  For example, `xs.len()` becomes `#xs`, `xs.push(v)` becomes `table.insert(xs, v)`, and
  `s.find(n)` becomes `string.find(s, n, 1, true)` with the result shifted down by 1.

* **Higher-order methods (M9, Q68).** They take functions that don't yield (Q71) and lower to
  loops (§4.11):

  | Type | Methods |
  |---|---|
  | `Array<T>` | `forEach(f)`, `map(f)` → `MutArray<U>`, `filter(p)` → `MutArray<T>`, `any(p)`, `all(p)`, `find(p)` → `T?`, `findIndex(p)` → `Int?`, `fold(initial, f)` |
  | `MutArray<T>` | `sort(less)`, in place (`table.sort`) |
  | `Map<K, V>` | `forEach(f)`, `filter(p)` → `MutMap<K, V>`, with `f(key, value)` |

### 4.5 Plain classes (no metatable)

This lowering applies to a **final class with no superclass and no interface impls**. Every method
call is static, so the object is a plain table.

```rust
pub class Point(pub let x: Number, pub let y: Number);

impl Point {
    pub fn length(self) -> Number { math.sqrt(self.x * self.x + self.y * self.y) }
    pub fn plus(self, o: Point) -> Point { Point(self.x + o.x, self.y + o.y) }
    pub fn origin() -> Point { Point(0, 0) }                    // associated function
}

let d = Point(3, 4).plus(Point.origin()).length();
```
```lua
export type Point = {
	x: number,
	y: number,
}

local Point = {}

function Point.new(x: number, y: number): Point
	return { x = x, y = y }
end

function Point.length(self: Point): number
	return math.sqrt(self.x * self.x + self.y * self.y)
end

function Point.plus(self: Point, o: Point): Point
	return Point.new(self.x + o.x, self.y + o.y)
end

function Point.origin(): Point
	return Point.new(0, 0)
end

local d = Point.length(Point.plus(Point.new(3, 4), Point.origin()))
```

* No metatable, no `:` and no `__index`.
* Fields appear in declaration order, all in one table constructor.
* Class tables are declared together at the top of the file, before any method bodies.

### 4.6 Classes with dynamic dispatch (metatable)

This lowering applies to a class that is `open`/`abstract`, has a superclass, or has an interface
impl, unless §4.7 applies. The class table doubles as the metatable. It's **flattened**: it
contains its own methods plus direct references to every inherited method. A dynamic call is one
`__index` lookup, and hand-written Luau can call any public method with `:`.

```rust
pub interface Named { fn name(self) -> String; }

pub open class Animal(pub let label: String) {
    pub let mut hp: Number = 100;
}

impl Animal {
    pub open fn speak(self) -> String { "..." }
    pub fn heal(self) { self.hp = 100; }              // final
}

impl Named for Animal {
    fn name(self) -> String { self.label }            // final implementation
}

pub class Dog(label: String, pub let breed: String) : Animal(label);

impl Animal for Dog {
    fn speak(self) -> String { "Woof from ${self.breed}" }
}

fn greet(a: Animal) -> String { "${a.name()} says ${a.speak()}" }
fn greetAny(n: Named) -> String { "hi ${n.name()}" }
```
```lua
export type Named = {
	name: (self: Named) -> string,
}

export type Animal = Named & {
	label: string,
	hp: number,
	speak: (self: Animal) -> string,
	heal: (self: Animal) -> (),
}

export type Dog = Animal & {
	breed: string,
}

local Animal = {}
Animal.__index = Animal
local Dog = {}
Dog.__index = Dog

-- Animal
function Animal.new(label: string): Animal
	return (setmetatable({ label = label, hp = 100 }, Animal) :: any) :: Animal
end

function Animal.speak(self: Animal): string
	return "..."
end

function Animal.heal(self: Animal)
	self.hp = 100
end

function Animal.name(self: Animal): string
	return self.label
end

-- Dog (flattened: inherited methods are copied in)
Dog.heal = Animal.heal
Dog.name = Animal.name

function Dog.new(label: string, breed: string): Dog
	return (setmetatable({ label = label, hp = 100, breed = breed }, Dog) :: any) :: Dog
end

function Dog.speak(self: Dog): string
	return `Woof from {self.breed}`
end

local function greet(a: Animal): string
	return `{Animal.name(a)} says {a:speak()}`   -- name is final on Animal: static; speak is open: dynamic
end

local function greetAny(n: Named): string
	return `hi {n:name()}`                       -- through an interface: dynamic
end
```

**Choosing the call form**, per call site:

* **Static call `Owner.m(x)`.** Used when the method's implementation is known: the method is final,
  or the receiver's type is a final class, or it's a `super` call.
* **NAMECALL `x:m()`.** Used otherwise.

**Luau types.** The types use intersections to mirror the nominal hierarchy:
`Dog = Animal & {own members}`, and each interface impl intersects in the interface type. Each
method's type keeps the `self` type of the class or interface that introduced it. Exact-signature
overrides guarantee the intersected member types agree. This shape (intersections, flattened
tables, the `setmetatable` cast, static and NAMECALL calls) passes `luau-analyze --mode=strict`
under both the new and the old solver, and runs correctly.

**Construction.**

* **One allocation.** The object is built with one table constructor in base→derived field order.
* **Arguments, then fields.** `C.new` first evaluates every superclass call's arguments, from `C`'s
  own up to the base-most class, keeping each in a local unless it's a parameter or literal.
  Then it computes the fields base-first: each class's field initializers are written into
  `C.new` with that class's constructor parameters standing for its arguments. A field
  initializer that needs statements gets them in place, after the earlier fields' values are
  saved, so source order is kept.
* **`init` blocks** become `C.__init(self, ctorArgs…)` holding only `C`'s own blocks. `C.new` calls
  every class's `__init` in the chain, base first, with the arguments that class was constructed
  with, so no argument is evaluated twice.
* An abstract class has no `new`, only its `__init` if it has `init` blocks.

```lua
function Slime.new(label: string, size: number): Slime
	local tmp = size * 10
	local self = (setmetatable({ name = label, hp = tmp, size = size }, Slime) :: any) :: Slime
	Enemy.__init(self, label, tmp)
	return self
end
```

**Names.** Field and method names are renamed only when they're Luau keywords (`end` becomes
`end_`), since they aren't variables; classes, functions and locals are also renamed when they'd
shadow a Luau global that generated code uses.

**No runtime type identity.** Because of §3.8, user classes never need `__is` tables or interface
tokens. The only runtime type tests are engine `IsA` and sealed tags.

### 4.7 Sealed hierarchies: tagged tables, no metatable (Q12)

When **every class in a sealed hierarchy is sealed or final and none of them has an interface
impl**, objects become tagged tables. Virtual calls become a generated closed-world switch.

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
```lua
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

-- closed-world dispatch for the abstract method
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
		return `rect {s.w}x{s.h}, area {Rect.area(s)}`   -- s is statically Rect: direct call
	end
end
```

* **The last arm of an exhaustive `when` becomes a plain `else`.**
* **Luau refines `__tag` natively** in both solvers (verified).
* **Intermediate sealed classes** become unions of their leaves. `x is Polygon` becomes
  `(x.__tag == "Square" or x.__tag == "Tri")`.
* **Fields declared on the sealed base** are emitted into every leaf.
* **The switch** for an overridable method lives in the table of the class that introduced it and
  groups the cases by the implementation they use. A call through a sealed type is
  `Introducer.m(x)`. If that class also has an implementation of its own, the implementation is
  emitted as `Introducer.__m`, which `super.m()` and static calls use.
* **Nullable values** get a nil check first: `s ~= nil and s.__tag == "Circle"`.
* **Old solver limits** (verified). It rejects writing a field through a union, so
  `self.hp = v` on a sealed type is written `(self :: any).hp = v`. It doesn't refine through a
  nil check combined with several tags (`s ~= nil and (a or b)`), nor in a final `else` after a
  nil-checked tag test. The checker records casts for those reads.
* **Fallback.** If the conditions above aren't met, the hierarchy uses the §4.6 form, and `when`
  compares `getmetatable(s :: any)` against each leaf class table. The `:: any` is needed for the
  old solver (verified). Luau doesn't refine on these comparisons, so narrowed reads are cast.
* **Bonus.** Tagged values have no metatable, so they survive Actor messaging intact (§11).

### 4.8 Engine interop

| mooncake | Luau |
|---|---|
| `part.Anchored = true;` | `part.Anchored = true` |
| `inst.FindFirstChild("Hat")` | `inst:FindFirstChild("Hat")` |
| `Part()` (class tagged creatable) | `Instance.new("Part")` |
| `Players.GetPlayers()` (class tagged Service) | file-top `local Players = game:GetService("Players")`, then `Players:GetPlayers()` |
| `inst is Part` | `inst:IsA("Part")` |
| `Vector3(0, 10, 0)` / `Vector3.zero` | `Vector3.new(0, 10, 0)` / `Vector3.zero` |
| `a + b` on `Vector3` | `a + b` (declared with `operator add`) |
| `Enum.Material.Neon` | `Enum.Material.Neon` |

The typed lookup intrinsics, which keep `is` out of user code at the boundary:

| mooncake | Type | Luau |
|---|---|---|
| `inst.findChild::<T>(name)` | `T?` | `local c = inst:FindFirstChild(name)`, then `if c ~= nil and c:IsA("T") then c :: T else nil` |
| `inst.firstChildOf::<T>()` | `T?` | `inst:FindFirstChildWhichIsA("T") :: T?` |
| `inst.firstAncestorOf::<T>()` | `T?` | `inst:FindFirstAncestorWhichIsA("T") :: T?` |
| `inst.childrenOf::<T>()` | `Array<T>` | filtered `GetChildren()`. In a `for`, it's fused into the loop with no intermediate array (see the Tour). |
| `inst.descendantsOf::<T>()` | `Array<T>` | same over `GetDescendants()` |
| `await inst.waitForChild::<T>(name)` | `T` | `WaitForChild` + an `IsA` check that panics with a clear message. It yields, so it needs `await` (§3.11). |

User classes can't extend engine classes in v1. §10 has the plan for that.

### 4.9 Files and modules

* **One `.mc` file produces one `.luau` file**, mirroring Rojo's naming (`foo.server.mc` becomes
  `foo.server.luau`).
* **Module files** contain only declarations (Q6). They end with `return { … }` listing the `pub`
  items. `pub` classes and interfaces are `export type`; private ones are plain `type`.
* **Requires (Q77).** A file requires each module it uses once, at the top, into a local named
  after the module: `local dice = require(…)`, renamed (`dice_`) when the file uses the name for
  something else. An imported item the file uses as a value becomes a local
  (`local Dice = dice.Dice`); types are written through the module (`dice.Dice`). A module the
  file only reaches through another module's API, such as a superclass two files away whose
  methods a subclass copies, is required the same way.
* **Where modules are (Q77).** A require names the module's instance, so the compiler needs to
  know where each output file ends up in the game. It reads Rojo's `default.project.json` next to
  `mooncake.toml`: every `$path` under the output directory places that directory or file at its
  point in the tree, `foo.luau` and `foo.server.luau` become instances named `foo`, and
  `init.luau` becomes its folder. Without a project file, the layout of `rojo init` is assumed:
  `out/server` is `ServerScriptService.Server`, `out/client` is
  `StarterPlayer.StarterPlayerScripts.Client` and `out/shared` is `ReplicatedStorage.Shared`.
  Importing a module the layout doesn't place is E0231.

  Within one `$path`, a require walks from `script`; across two, it starts at the service, which
  is fetched at the top of the file like any other service (§4.8). A user declaration file with
  `@require` names its module's place directly.

  ```lua
  -- out/shared/rng.luau, next to out/shared/dice.luau
  local dice = require(script.Parent.dice)

  -- out/server/tower.server.luau
  local ReplicatedStorage = game:GetService("ReplicatedStorage")
  local dice = require(ReplicatedStorage.Shared.dice)
  local Dice = dice.Dice
  ```

* **Subclasses in other files (Q74).** `C.new` inlines the field initializers of every class in
  its chain, which can't work for a superclass in another file: its initializers may call that
  file's private functions. So a pub open or abstract class also gets `C.__fields(fields, args…)`,
  the field phase of its chain (§3.5): it writes the chain's fields into `fields` and, when the
  chain has `init` blocks, returns a function that runs them. A subclass in another file builds
  itself on that, keeping the order of two-phase construction: the subclass's superclass
  arguments first, then the superclass's arguments and fields, then the subclass's own fields,
  then every `init` block, base first.

  ```lua
  function Boss.new(rage: number): Boss
  	local fields: any = {}
  	local init = Enemy.__fields(fields, 500)
  	fields.rage = rage
  	local self = (setmetatable(fields, Boss) :: any) :: Boss
  	init(self)
  	return self
  end
  ```

### 4.10 Source maps

* **Mapping file.** The Luau printer records `(gen_line, gen_col) → (file, src_line, src_col)` for
  every statement and expression it emits, and `mooncake build` writes them as a standard
  **Source Map v3** file next to the output, `foo.luau.map`. Columns count UTF-16 code units, as
  the format expects, and the source path is relative to the map.
* **Debug comments.** `mooncake build --line-comments` additionally emits `-- foo.mc:12` at the end
  of each statement's first line.
* **Later.** `mooncake symbolize` will rewrite Roblox error traces using the map.

### 4.11 Lambdas and function values (M9)

* **Lambdas** become anonymous functions with typed parameters and, unless they return nothing,
  a typed result: `|x| x * 2` against `fn(Int) -> Int` is
  `function(x: number): number return x * 2 end`. Statements the body needs go inside it.
* **Function types** become `(number, string) -> boolean`, with `()` for a procedure. `yields`
  leaves no trace.
* **Named functions as values** are their Luau names: a local function by name, `math.abs` by its
  path, `panic` as `error`.
* **Calls of function values** are plain calls, `f(x)` or `self.onDone()`. A callee that isn't a
  name, field, index or call is parenthesized: `(function(x) … end)(1)`.
* **Higher-order methods** become loops. A lambda written in the call is inlined, its parameters
  becoming the loop's variables, unless its body has a `return`:

  ```lua
  -- let doubled = xs.map(|x| x * 2);
  local results: {number} = {}
  for _, x in xs do
  	table.insert(results, x * 2)
  end
  local doubled = results
  ```

  Any other function value is saved in a local and called in the loop. `any`, `all`, `find` and
  `findIndex` `break` at their answer, and `fold`'s accumulator is a local the loop updates.
  `sort(less)` is `table.sort(xs, less)`.
* **Annotations.** A `let` whose function value comes from something other than a lambda or a
  name, such as an `if` choosing between two lambdas, is annotated with its type: Luau's old solver
  gives such an `if`-expression a union of function types that it can't call.
* **Events** are method calls through the signal: `part.Touched:Connect(function(hit: BasePart)
  … end)`, `part.Touched:Wait()`. `Signal<A, B>` is `RBXScriptSignal<A, B>` and `Connection` is
  `RBXScriptConnection`, named by their `@luau_name` attributes.

---

## 5. Engine bindings

**Pipeline.**

```
API-Dump.json (MaximumADHD/Roblox-Client-Tracker, pinned by the flake as $MOONCAKE_API_DUMP)
    + globalTypes.None.d.luau (luau-lsp's Roblox definitions, pinned as $MOONCAKE_ROBLOX_DEFS)
    + bindings/overrides.toml (nullability, hidden members, skips, contexts, signatures)
        │  cargo xtask gen-bindings [--dump <path>] [--defs <path>] [--classes <A,B,…>]
        ▼
bindings/engine.d.mc     (generated, committed; the header records both inputs' hashes)
bindings/libraries.d.mc  (hand-written: the `task` library)
```

```rust
// Generated by `cargo xtask gen-bindings` … Do not edit.
@global extern namespace Roblox {
    class Vector3 {
        constructor(x: Number? = nil, y: Number? = nil, z: Number? = nil);
        let Magnitude: Number;
        fn Dot(other: Vector3) -> Number;
        operator *(other: Vector3) -> Vector3;
        operator *(other: Number) -> Vector3;
        static let zero: Vector3;
    }
    class Instance {
        @thread_safety(ReadSafe) let mut Name: String;
        @thread_safety(ReadSafe) let mut Parent: Instance?;
        @thread_safety(Safe) fn FindFirstChild(name: String, recursive: Bool = false) -> Instance?;
        @hidden @thread_safety(Safe) fn IsA(className: String) -> Bool;      // use `is` / typed lookups
        @yields @thread_safety(Unsafe) fn WaitForChild(childName: String) -> Instance;
    }
    @creatable class Part : FormFactorPart { … }
    @service class Players : Instance { … }
    namespace Enum { class Material { static let Neon: Material; … } … }
    let workspace: Workspace;
}
```

* **The `Roblox` namespace (Q64).** Everything the bindings declare is in the `@global` namespace
  `Roblox`: reachable as `Roblox.Part` and also as `Part`, and a file's own items may shadow those
  names (§3.7). A namespace may be declared again, in the same declaration file or another, and
  the declarations add to one namespace; `libraries.d.mc` adds `task` to `Roblox` this way.
* **Classes.** Every class in the dump that luau-lsp's definitions also declare, so generated Luau
  only names types Luau knows (`--classes` narrows the list, with ancestors, for experiments). The
  dump's root class, `Object` (`ClassName`, `IsA`), is folded into `Instance`. Their members come
  from the dump.
* **Data types** (`Vector3`, `CFrame`, `UDim2`, `BrickColor`, `TweenInfo`, …) come from the
  definitions: every `declare extern type` that extends nothing, except the enum and event
  machinery and `Content` (a `String`). A type's `declare X: { … }` table gives its constructors
  (`new`) and statics, and its metamethods give operators (`__add` is `+`, `__unm` is unary `-`).
  `number` maps to `Number`, a union of string literals to `String`, `{ T }` to `Array<T>`, and
  trailing optional parameters get `= nil`.
* **Overloads (Q65).** Declaration files may declare several functions or constructors with the
  same name. The generator emits one form per Luau overload (`CFrame.new` has six) and one per
  member of a union-typed parameter (`__mul(self, other: Vector3 | number)` becomes two
  operators). A call checks its arguments and picks the first form whose arity and parameter types
  accept them; when none does, it reports E0325 and lists the forms. User code can't overload.
* **Interfaces (M12).** Declaration files may declare `extern interface I { fn m(self); }`, written
  like a source interface. The prelude declares `Destroyable` this way (§3.14). In Luau an
  interface is a type, so a user declaration file's Luau must export one by that name.
* **Attributes kept on every member:** ThreadSafety, `@yields`, `@deprecated` and `@security(...)`.
  v1 only acts on `@deprecated`, as a warning. Members with non-`None` security are omitted.
* **Nullability.** By default, every property and method return of a **Class** type is nullable.
  `overrides.toml` marks the known non-null ones. Data-type members follow the definitions'
  own optionality.
* **Stringly APIs** (`IsA`, `GetService`, `Instance.new`, `FindFirstChildWhichIsA`, …) are
  `@hidden`. They're reachable only through the typed sugar in §4.8.
* **Execution context.** `overrides.toml` tags classes and members `@context(server)` or
  `@context(client)`. The API dump doesn't record this, so the list is maintained by hand. v1
  enforces it (§3.10, M8).
* **Events (M9, Q67).** An event is a read-only property of type `Signal<…>`:
  `let Touched: Signal<BasePart>;`. Its type comes from luau-lsp's definitions, which say which
  arguments may be nil; the dump doesn't. `Signal<..T>` and `Connection` are declared by hand in
  `libraries.d.mc`: `Connect` and `Once` take a `fn(..T) yields` (each listener runs in its own
  thread) and return a `Connection`, and `@yields Wait() -> ..T` waits for the next firing.
  `ConnectParallel` waits for parallel phases (§11). Events whose arguments the definitions type
  as `...any` (remotes, `BindableEvent`) are skipped until typed remotes.
* **Function parameters (M9).** A parameter the dump types as `Function`, such as
  `BindToRenderStep`'s, takes its function type from the definitions: `fn(Number)`. Such callbacks
  don't yield.
* **Skipped members.** A member is skipped, and listed in a comment at the end of its class, when
  its type isn't bound (callback properties such as `OnServerInvoke`, whose types are mostly
  `...any`, tuples, several results, records, unions in results), when it needs a security level,
  when the dump tags it `NotScriptable`, or when its name is a mooncake keyword or reserved word.
  The dump's `Hidden` tag only hides a member from Studio's property window, so it's kept.
* **`task`** binds `wait` and `delay(seconds, callback)`. `spawn` is a reserved word, kept for
  structured concurrency (§11), and `defer` a keyword (§3.14), so `task.spawn` and `task.defer`
  aren't bound (Q70).
* **Parameter defaults** that are literals of the parameter's type stay defaults (`= false`).
  Other defaults (enum items, `{}`, `0, 0, 0`) make the parameter nullable with `= nil`, so callers
  may still leave it out.
* **Enums** are classes in `namespace Enum`, each item a `static let` of the enum's type.
* **Typed lookups** (§4.8) are declared on `Instance` as `@intrinsic fn findChild<T>(…) -> T?`
  and so on, from `overrides.toml`; the compiler lowers each one itself.
* **`overrides.toml`** lists `not_creatable` classes, `non_null` and `hidden` members, members to
  `skip`, server and client `context`s, hand-written `signatures` for members the dump describes
  badly (`Players.GetPlayers` returns players, `WaitForChild` without its timeout never returns
  nil), `extra` members per class, and `globals` (`workspace`, `game`).
* **Compile time.** The declaration files are parsed and resolved once per process. Their
  definitions are then frozen and shared by every file's HIR; the checker computes their
  signatures only when a call needs them.
* **Prelude.** `bindings/prelude.d.mc`, built into the compiler, declares the built-in types as extern
  classes that the compiler knows by name (`Int : Number`, `MutArray<T> : Array<T>`, `Unknown`, …),
  plus `print`, `warn`, `panic(msg: String) -> Never` (which lowers to Luau `error(msg)`), `math`,
  the built-in methods on `String`/`Array`/`Map`/`Int`/`Number` (§4.4, Q45), and since M12 the
  `Destroyable` interface and the `Scope` class (§3.14). The compiler knows each built-in method
  by its class and name, and a test checks that every method the prelude declares has a lowering.
* **Namespaces aren't values.** `math` can only be used as `math.member`; namespace members resolve
  during name resolution, while member access on values waits for the checker.
* **Throwing APIs (M11, §3.9).** `overrides.toml`'s `[throws]` table tags members whose failures
  are expected in normal operation with the error class of one of the compiler's own modules:
  `@throws(mooncake.datastore.DataStoreError)`. Calls of them return `Result`. DataStore,
  `HttpService` and `MessagingService` members that use `Variant` are written by hand in
  `[signatures]`, with `Unknown`.

---

## 6. Compiler architecture

### 6.1 Workspace layout

```
mooncake/
├── Cargo.toml                 # [workspace] + test-only root package `mooncake_tests`
├── clippy.toml                # allows `unwrap` in tests
├── .githooks/pre-commit       # `cargo fmt --check`; the dev shell sets core.hooksPath
├── flake.nix                  # dev shell (Rust, luau, luau-lsp, cargo-insta, pinned Roblox defs + API dump), packages, checks
├── DESIGN.md
├── bindings/
│   ├── prelude.d.mc
│   ├── engine.d.mc            # generated
│   ├── libraries.d.mc
│   └── overrides.toml
├── crates/
│   ├── mooncake_span/         # FileId, Span, SourceDb, Diagnostic, ariadne rendering
│   ├── mooncake_syntax/       # lexer, lossless CST (rowan) + typed AST layer, parser + recovery, tree dump (Q22)
│   ├── mooncake_sema/         # resolve/, hir, ty (TyCtx), builtin, check/{body,call,control,flow,nullable,classes,members}
│   ├── mooncake_luau/         # lower/ (HIR → Luau AST: exprs, classes, objects, …), ast, print, source_map, names
│   ├── mooncake_driver/       # pipeline (analyze, compile), manifest, project layout, build
│   ├── mooncake_cli/          # `mooncake build|check|explain` (bin: mooncake)
│   └── mooncake_lsp/          # language server (bin: mooncake-lsp): world, index, features, server; editors (generated files)
├── editors/neovim/            # Neovim plugin: ftdetect, ftplugin, lsp config, generated syntax/mooncake.vim
├── xtask/                     # gen-bindings, gen-editors
└── tests/
    ├── harness/               # snapshot + Luau-check harness (§7)
    ├── cases/                 # **/*.mc; engine cases under cases/engine/
    └── snapshots/
```

### 6.2 Pipeline and IR

```
source ─lexer→ tokens ─parser→ syntax tree (spans, error nodes)
       ─resolve→ HIR (DefIds, LocalIds, resolved paths, class graph, impl table)
       ─check→ typed HIR (expr types, smart-cast notes, dispatch kind per call, class repr)
       ─lower→ Luau AST ─print→ .luau + .luau.map
```

* **IR storage.** Arena-allocated IRs with typed index newtypes. Types are interned in a `TyCtx`.
* **Facts the checker records for lowering.** Static vs dynamic dispatch, needed casts, the class
  representation and index shifts are decided in sema and stored next to the HIR, in the
  checker's `Typeck` tables (expression types, what each call calls, how each loop iterates).
  Lowering stays deterministic and dumb.
* **Diagnostics.** Stable codes, multi-label, rendered with ariadne. Tests snapshot a colour-free
  rendering. Lexer errors use `E0001`–`E0099`, parser errors `E0101`–`E0199`, name-resolution
  errors `E0201`–`E0299`, type errors `E0301`–`E0399`, `when`/`is` errors `E0401`–`E0499` and
  class and impl-block errors `E0501`–`E0599`; warnings use a `W` prefix in the same ranges
  (`W0101`: redundant parentheses). Every code has a tested explanation (§13.5).
* **Features not lowered yet.** Code generation stops with an "isn't supported yet" error (not a
  diagnostic code) at the first construct it doesn't lower yet, such as `?.` on a typed lookup. The checker
  gives such constructs type `{error}` without a diagnostic, so the rest of the file is still
  checked.
* **Dependencies:** `ariadne`, `rowan`, `rustc-hash`, `smol_str`, `insta` (dev), `serde`/`serde_json`/`toml`,
  `clap`, and `thiserror` for every type that implements `std::error::Error`.

### 6.3 Project manifest: `mooncake.toml`

```toml
[package]
name = "my-game"

[build]
src = "src"
out = "out"
# support = "out/shared/mooncake"   # the compiler's own modules (§3.9); by default `mooncake` in the
#                                    # output tree Rojo puts under ReplicatedStorage

[contexts]              # module-file contexts (§3.10); script files take theirs from the suffix
server = ["src/server"]
client = ["src/client"]
shared = ["src/shared"]
```

The CLI finds the manifest by walking up from the current directory. Without one, it uses the
defaults. Rojo's `default.project.json`, when it sits next to the manifest, says where the output
files end up in the game, which requires need (§4.9).

---

## 7. Testing

* **Snapshot tests (insta).** `tests/harness` runs every `tests/cases/**/*.mc`. Each case produces
  whichever of `tokens`, `ast`, `hir`, `diagnostics` and `luau` snapshots apply, stored as
  `tests/snapshots/<dir>/<stem>.<kind>.snap`. Error cases must produce diagnostics and no output.
* **Pure and engine cases.** Cases under `tests/cases/engine/` are engine cases; all others are
  pure-language.
* **Phases per case.** Cases under `tests/cases/lexer/` stop after lexing and snapshot `tokens`,
  cases under `tests/cases/parser/` stop after parsing and snapshot their `ast`, and cases under
  `tests/cases/resolve/` stop after name resolution and snapshot their `hir`, in which each name
  shows what it resolved to. Every other case runs every phase with the prelude in scope and
  snapshots the generated `luau`. Such a case must compile, unless it sits in an `errors/`
  directory, where it must produce an error. Files ending in `.d.mc` parse as declaration files.
* **Indexing.** Runtime tests cover the 0-based shift: indexing, `enumerate()`, `indexOf`, string
  positions and bounds-checked writes.
* **Strict type check of the output:**
  * **Pure-language cases:** `luau-analyze --mode=strict`, under both the new and old solver.
  * **Engine cases:** `luau-lsp analyze --platform=roblox` with the Roblox definitions pinned by the
    flake (`$MOONCAKE_ROBLOX_DEFS`). It runs under both solvers via `--flag:LuauSolverV2=true|false`.
  * If a tool isn't on `PATH`, the test prints a skip notice.
* **Runtime tests.** Each `// expect-output: <text>` line is one line of expected stdout, in order.
  The harness runs a pure-language case's output with `luau` and compares stdout exactly. This covers
  construction order, dispatch and `when`.
* **Project cases.** A directory under `tests/cases` holding a `mooncake.toml` is one case: a
  project whose files import each other (§3.13). It gets a `diagnostics` snapshot and a `luau`
  snapshot per file. The output is checked with luau-lsp under both solvers through a sourcemap
  built from the project's layout, and when its scripts have `// expect-output:` lines, they run
  in path order with a small stand-in for `game`, `script` and `require`. The compiler's own
  modules a project uses (§3.9) are placed, checked and run with it; the runtime of scopes, which
  is hand-written Luau, isn't snapshotted.
* **Unit tests** cover lexer edge cases, exhaustiveness and LUB.

---

## 8. Milestones

Each milestone ends with a clean `cargo fmt --check` and a green `cargo test` (including the Luau
checks) and `cargo clippy -D warnings`. A pre-commit hook in `.githooks` enforces the formatting.

| # | Milestone | Done when |
|---|---|---|
| M0 | Workspace scaffold, span/diagnostic crate, test harness wired to the dev shell's Luau tools and pinned Roblox definitions | `cargo test` runs the empty harness; `nix develop` has all tools |
| M1 | Lexer, incl. interpolation modes and nested comments | token snapshots + lexer-error diagnostics |
| M2 | Parser + syntax tree + recovery for the whole §2 grammar (incl. impl blocks and `.d.mc`) | tree and parse-error snapshots, incl. recovery cases |
| M3 | Name resolution, decl-file loading, prelude, class graph + impl-table checks (impl headers: targets, ancestors, duplicates, the supertrait rule) | resolution-error snapshots |
| M4 | Type checker + codegen for functions, lets, primitives (Int/Number), control flow, strings, Array/MutArray/Map/MutMap (0-based indexing); source maps; `mooncake.toml`; `mooncake build` | end-to-end snapshots pass luau-analyze (both solvers) + runtime tests |
| M5 | Nullability: `T?`, `?.`, `?:`, flow analysis and smart casts | nil-safety error snapshots, strict-clean output |
| M6 | Classes + impl blocks: plain and metatable reps, interfaces, inheritance, two-phase construction, `super`, associated fns; the member checks of §3.5 (interface member sets, overriding only `open`/`abstract` methods, abstract methods implemented, exact signatures, one name per member) | construction-order runtime tests, dispatch snapshots |
| M7 | Sealed + `when` + exhaustiveness + tagged rep + the `is` rules (§3.8) + `specialize` (§3.8.1) | exhaustiveness, E0410 and missing-`FAST PATH` diagnostics, tagged-output snapshots |
| M8 | Engine bindings: generator, overrides, data types, enums, services/creatable/`is`→`IsA`, typed lookup intrinsics, server/client/shared context checks (§3.10), `await`/`yields` checks (§3.11) | basic Instance programs type-check under luau-lsp Roblox defs; context-violation diagnostics |

**After v1 (proposed order, each one to be re-planned before it starts):**

| # | Milestone |
|---|---|
| M9 | Lambdas + function types (carrying the `yields` effect), events/`Connect` in bindings (done) |
| M10 | Imports between `.mc` files + user `.d.mc` declarations for hand-written Luau / Wally packages (Q23) + context import rules (done) |
| M11 | `Result`, `?`, `@from`, must-use; `@throws` engine bindings (§3.9) (done) |
| M12 | Lifetimes: `Destroyable`, the must-own rule, `scope` blocks, `on`/`own`/`defer`, scoped classes, the `Scope` class and the runtime module (§3.14, Q78) (done) |
| M13 | Default and named arguments (Q25) |
| M14+ | Concurrency (§11), typed remotes, Rojo instance tree, typed tags/attributes, engine-type extension (§10), generics, package-level and module-level visibility (O2) |

**Tooling** (language server, editor support, flake packages, generated docs and the error-code
index) is a separate track, planned in §13. Its tasks T1–T6 slot between milestones as §13.6
describes.

---

## 9. Deliberately out of v1

These are designed around but not built:

* user generics;
* lambdas and function types, and therefore events (Q7), which M9 added;
* imports between `.mc` files, which M10 added;
* nested classes;
* interface default methods and fields;
* `enum class`, data classes, `as?`;
* `Result` and `?` (§3.9), which M11 added; user types implementing the failure operators wait
  for traits;
* extending engine types (§10);
* scopes and owned lifetimes (§3.14), which M12 added;
* concurrency and parallelism (§11);
* typed remotes, the Rojo instance tree, typed attributes and tags;
* visibility levels between file-private and `pub`: package-level and module-level (O2).

---

## 10. Keeping `is` rare

**Should the language steer programmers away from `is`? Yes, but not uniformly.** There are two
very different uses of `is`:

* **Matching on a closed set** (`when cmd { is MoveTo => … }`) is pattern matching over an ADT. It's
  exhaustive, it's checked when a variant is added, and it's the honest way to model "one of these
  N things". The language makes it the easy path: `when`, smart casts, and tagged tables that are
  cheap at runtime.
* **Type switches on an open set** (`if enemy is Slime`) hide a missing method. They silently go
  stale when someone adds a subclass, and they spread knowledge of concrete types through the code.
  The language makes this *impossible* for user types and *unnecessary* for engine types.

How the design does that:

1. **The §3.8 rule (Q15).** `is` works only on sealed hierarchies and engine classes. The error
   message points at the two good fixes: add a method, or seal the hierarchy. Impl blocks make
   "add a method" cheap and visible. A side effect is that user classes never need runtime type
   identity, so there are no `__is` tables in the output.
2. **Typed lookups at the engine boundary (v1, M8).** Most `is` in Roblox code is
   `FindFirstChild(name)` followed by a class check, or a loop with a class filter.
   `findChild::<T>`, `childrenOf::<T>` and the other intrinsics in §4.8 do both in one typed
   operation. `when inst { is … }` stays available for the genuine "could be several engine
   classes" case, and always needs `else`.
3. **Typed instance tree (later).** Rojo's project file lets the compiler type
   `workspace.Map.Spawn` as `Part` statically, which removes most lookups and checks entirely. Typed
   CollectionService tags do the same for tagged instances.
4. **Extending engine types without subclassing (later).** Impl blocks give a natural route:
   * **Extension methods:** `impl Model { pub fn health(self) -> Number { … } }`. These are
     statically dispatched (`Model_health(m)`), and their names may not clash with engine members.
   * **Interface impls for engine classes:** `impl Damageable for Humanoid { … }`. These let engine
     objects take part in polymorphism instead of being type-switched.
     * *Cost:* an interface with an engine implementor can't use `x:m()`, so calls through it
       compile to a dispatch on `typeof(x) == "Instance"` plus a `ClassName` → impl table.
     * *Why that table is cheap to build:* it's precomputed from the API dump, including every
       subclass.
     * *Who pays:* only interfaces that actually have engine implementors.
   * **Components:** `component Enemy for Model { … }` attaches a typed domain object to an
     instance, and `hit.component::<Enemy>()` returns `Enemy?`.
     * *What it replaces:* the "I got a Part from `Touched`, which Enemy is it?" pattern, which
       today is solved with is-chains, attribute strings or hand-rolled registries.
     * *Lowering:* a weak-keyed registry, cleaned up on `Destroying`.
5. **A sanctioned exit for performance.** When a concrete type genuinely has a faster path,
   `specialize` (§3.8.1) allows it. There must be a generic `else` arm that's correct on its own,
   targets must be concrete, and a `// FAST PATH:` justification is mandatory. That makes
   optimizations visible and reviewable, without reopening the door to type-switch logic, and it
   needs no runtime type information beyond what already exists.
6. **Lints.** A chain like `if x is A … else if x is B …` gets a warning suggesting `when`.

---

## 11. Future: concurrency, parallelism, message passing (not v1)

### What's painful in Roblox Luau today

* **Fire-and-forget threads.** `task.spawn`/`task.delay` threads have no owner. Their errors vanish
  into the output, nothing can cancel them as a group, and nothing ties their lifetime to the
  player, round or instance they serve.
* **Manual cleanup.** Every `:Connect` returns a connection someone must remember to `Disconnect`.
  Maid, Trove and Janitor exist only to compensate. M12 addresses this ahead of the rest (§3.14).
* **Invisible yields.** Every yielding call (`WaitForChild`, `GetAsync`, `:Wait()`, `task.wait`) is
  a point where other code can run. Check-then-act across a yield is the most common Roblox race,
  and nothing in the source marks it.
* **Waiting for the first of several things** (an event *or* a timeout) needs connections plus a
  BindableEvent or a Promise library. That's verbose and easy to leak.
* **Parallel Luau is hard to use.** Actors need cloned scripts and string topics. `SendMessage`
  payloads silently lose metatables and functions. Code has to dance between `task.desynchronize`
  and `task.synchronize`, and thread safety is checked only at runtime, by erroring.

### Design sketch (illustrative syntax)

**1. Visible yield points and a `yields` effect.**

Luau threads are stackful coroutines, so there's no runtime "function colouring". `await` compiles
to nothing; it exists so readers and the compiler can see where interleaving happens.

```rust
pub fn loadProfile(player: Player) yields -> Profile {
    let data = await store.GetAsync("p_${player.UserId}");
    …
}
```

* The `yields` effect is inferred for private functions and must be written in `pub` signatures.
* Calls to `@yields` engine members, and to yielding functions, need `await`.
* `atomic { … }` rejects any `await` inside it, so a check-then-act sequence is provably
  uninterrupted.

**2. Structured concurrency with scopes.** Scopes, `on`, `own` and `defer` come first, in M12
(§3.14). What concurrency adds is threads owned by a scope:

```rust
fn onJoin(player: Player) yields {
    scope(until: player) {                             // ends when the player leaves (or the instance is destroyed)
        spawn { autosaveLoop(player) };
        spawn { regenLoop(player) };
        on player.CharacterAdded |character| { equipLoadout(character); }   // connection owned by the scope
        defer { print("${player.Name} cleaned up"); }
    }
}
```

* **Lifetimes.** Child threads can't outlive their scope: ending it cancels them. Whether a
  `scope { … }` block also waits for its children, as in Trio, is decided with this milestone;
  `scope(until: …)` doesn't wait (§3.14).
* **Errors.** An error in one child cancels its siblings and is re-raised from the scope (as in
  Kotlin and Trio).
* **Cancellation.** It's cooperative: the compiler inserts a check after every `await`, unwinding
  runs `defer` blocks, and every `on` connection is disconnected, as when any scope ends (§3.14).
* **Lowering.** M12's runtime module (§3.14) gains a child thread list, using `task.spawn` and
  `task.cancel`. The cancellation sentinel is caught at the scope
  boundary with `pcall`; Luau can yield through `pcall`.

**3. `select` and timeouts.**

```rust
let outcome = select {
    hit = await part.Touched => Outcome.Hit(hit),
    await sleep(5.0) => Outcome.Timeout,
};
```

This lowers to: connect every arm, yield; the first arm to fire resumes the thread and disconnects
the rest. `withTimeout(5) { … }` is sugar over a child scope.

**4. Channels, Go-style, inside one VM.**

* `Channel<T>(capacity)` with `await ch.send(v)` and `await ch.recv()`. `recv` returns `T?`, which is
  nil once the channel is closed.
* Channels can be used in `select`, and the implementation is pure coroutines.
* Go-style communication, **not** Go-style unstructured `go`: `spawn` exists only inside a scope.

**5. Parallelism with typed actors.**

```rust
actor Pathfinder {
    let mut cache: Map<Int, Path> = Map();             // per-actor state (each Actor is its own VM)
    parallel fn solve(self, req: PathRequest) -> PathResult { … }
}

let pool = Pathfinder.pool(4);
let path = await pool.solve(req);
```

* **Generated plumbing.** The compiler generates the Actor instances, the worker script, topic
  names, request ids, reply routing and serialization.
* **`Sendable` check.** Arguments and results must be sendable: primitives, engine data types,
  Instance refs, arrays and maps of sendables, and plain or tagged classes. Those are plain tables,
  so they survive the trip. Metatable classes and functions are compile errors, instead of data that
  silently disappears.

**6. Phase checking (`parallel fn`)** using the ThreadSafety data the bindings already keep:

* In a parallel context, calling an `Unsafe` member is an error, and writing a property is allowed
  only if it's `Safe`.
* Functions have a phase: sync (the default), `parallel`, or `any` (inferred when they touch only
  `Safe` members).
* `synchronize { … }` switches to the serial phase explicitly. It lowers to `task.synchronize()` …
  `task.desynchronize()`.
* `parallel for x in xs with 8 { … }` fans the work out over an actor pool and gathers results in
  order. The body must be parallel-safe and capture only sendable values.
* `Shared<T>` wraps `SharedTable` for sendable `T`.

### What this means for v1, now

* Reserve the keywords (done, §1).
* Keep `@yields` and ThreadSafety in the bindings (done).
* `await` and the `yields` effect are already in v1 (§3.11), so adding concurrency later isn't a
  breaking change.
* Function types (post-v1) carry the `yields` and phase effects from day one.
* "No runtime library" stays true for v1. M12's lifetimes add a runtime module that's only emitted
  when used (§3.14), and concurrency extends it.

---

## 12. Decisions

### Decided

| # | Decision |
|---|---|
| Q1 | Semicolons + Rust tail-expression rule |
| Q2 | `Int` and `Number` (§3.1) |
| Q3 | Indexes are always 0-based; not configurable (§4.4). This replaces the earlier "configurable, default 0" decision. |
| Q4 | `let` / `let mut` (locals and fields) |
| Q5 | `nil` |
| Q6 | Top-level statements only in `.server.mc`/`.client.mc` |
| Q7 | Lambdas/function types not in v1; they came in M9 (Q66 to Q71) |
| Q8 | ~~No `!!`~~ Replaced by Q62. |
| Q9 | Explicit `self`: a parameter, and `self.x` for field access. Field initializers can't see other fields. |
| Q10 | Two-phase construction |
| Q11 | File-private by default, `pub` to export |
| Q12 | Tagged tables for closed, interface-free sealed hierarchies |
| Q13 | luau-lsp for engine tests, luau-analyze for pure-language tests |
| Q14 | `.mc` |
| Q15 | `is` only on sealed and engine types (§3.8). I took your message as agreement, plus `specialize` as the exit for fast paths (Q28). |
| Q16 | `xs[i]: T?` (§4.4) |
| Q17 | `Result<T, E>` with sealed-class errors, lowered to Luau multiple returns. `error()` is renamed to `panic()`. Throwing engine APIs return `Result` through `pcall` (§3.9). |
| Q18 | `await` + the `yields` effect from v1 (§3.11) |
| Q19 | `Array`/`MutArray`, `Map`/`MutMap` split, with covariant read-only views (§3.2) |
| Q20 | Turbofish `::<T>` for type args; `.` for associated items and enums |
| Q21 | Server/client/shared contexts, enforced in v1 (§3.10) |
| Q22 | Lossless CST (rowan) + typed AST layer |
| Q23 | User `.d.mc` declarations for Luau/Wally interop, right after v1, together with imports (M10) |
| Q24 | `interface` |
| Q25 | Default and named arguments, post-v1 (M13, moved from M12 by Q78) |
| Q26 | `a.div(b)` |
| Q27 | Moot: with one fixed base, an index means the same thing in every package |
| Q28 | `specialize` for type-specialized fast paths: mandatory generic `else`, concrete targets only, compiler-enforced `// FAST PATH:` comment. `unsafe { }` + `// SAFETY:` is reserved for genuinely unchecked operations later. (§3.8.1) |
| Q29 | `Result` is second-class (return types, locals, `when`, `?`, receivers), which keeps its lowering allocation-free (§3.9) |
| Q30 | `?` converts errors through an `@from` single-param variant; otherwise use an explicit `when` (§3.9) |
| Q31 | Module contexts come from the `[contexts]` directory mapping in `mooncake.toml` (§3.10, §6.3) |
| Q32 | Engine error classes have typed variants for known codes, plus a residual `Other(code: Int?, message: String)` (§3.9) |
| Q33 | String literals can't contain line breaks; `${ … }` code inside them can (§1) |
| Q34 | Kotlin's `"$name"` interpolation shorthand; any other `$` is literal (§1) |
| Q35 | Strict number literals: `_` only between digits, `e`/`E` with optional sign, lowercase `0x`/`0b` (§1) |
| Q36 | Declaration files declare namespaces with `extern namespace`, a contextual keyword; namespaces hold `fn`, `let`, `class` and nested namespaces, and engine enums are classes in `namespace Enum` (§2) |
| Q37 | `operator` may declare `+ - * / % == < <=`; `-` with no parameters is negation (§2) |
| Q38 | Type parameters `<T, …>` on extern classes and functions, in declaration files only (§2) |
| Q39 | In `when` and `specialize`, the last expression arm's comma is optional (§2) |
| Q40 | Variadic parameters are written `..args: T` (§2) |
| Q41 | A script's top-level `let`s aren't visible inside items (§3.7), except constants (Q63) |
| Q42 | User items can't reuse prelude names, types or values; locals and parameters may shadow them. Engine names: see Q64 (§3.7) |
| Q43 | One name per top-level item in a file, whatever its kind (§3.7) |
| Q44 | The supertrait rule is met by an impl inherited from an ancestor (§3.5) |
| Q45 | A minimal, Luau-style set of built-in methods on `Number`, `String`, `Array`, `MutArray`, `Map` and `MutMap`; more are added when needed (§4.4) |
| Q46 | Maps are created with `MutMap()`, whose type arguments come from the expected type; no map literal. Empty arrays are `[]` with an expected type (§4.4) |
| Q47 | An `if`/`when` statement discards its arms' values; a function without `-> T` whose body ends in a value is an error (§3.3) |
| Q48 | Smaller M4 defaults: what can be interpolated, string ordering, `Int` range bounds, annotation-less `[]` and `nil` are errors, `Unit` can't be bound, the bounds-check message, `enumerate()` only in `for`, unordered map iteration, `-` keeps `Int`, `!` takes only `Bool` (§3.3, §4.4) |
| Q49 | Assigning a non-nil value to a nullable local, or initializing it with one, narrows it until the next assignment, as in Kotlin (§3.4) |
| Q50 | `?.` or `?:` on a value that can't be nil is a warning (§3.4) |
| Q51 | `x == v` with a non-nullable `v` narrows `x` to non-nil when true (§3.4) |
| Q52 | After a `while` loop with no `break` out of it, its condition's false facts hold (§3.4) |
| Q53 | Comparing a smart-cast, non-nil local with `nil` is a warning; on a never-nullable type it stays an error (§3.4) |
| Q54 | When a class inherits an implementation of `I`, `impl I for C` is an override block over any subset of `I`'s methods (§3.5) |
| Q55 | A method in `impl I for C` or `impl Base for C` can't be written `pub`; it takes the visibility of what it implements (§3.5) |
| Q56 | A sealed class's subclasses must be final or sealed, so its cases are a fixed set of concrete leaves (§3.5) |
| Q57 | `is` and `specialize` can't name a nullable type; nil is tested separately (§3.8) |
| Q58 | A type test that always passes for a non-nil value, or never passes, is an error (§3.8) |
| Q59 | The `// FAST PATH:` comment is the first line of the run of `//` lines directly above the line holding `specialize`; its reason may continue on the next lines (§3.8.1) |
| Q60 | Constructing an object never yields: field initializers and `init` blocks can't `await` (§3.11) |
| Q61 | `yields` is part of a method's signature: interface, `open` and `abstract` methods declare it and overrides match it exactly; private final methods infer it (§3.11) |
| Q62 | Postfix `a!!` panics when `a` is nil and narrows a place to non-nil afterwards; it will also panic on an `Err` once `Result` exists (§3.4) |
| Q63 | Items see a script's immutable top-level `let`s set to a constant (literals, strings without interpolation, negated numbers, arrays of those); codegen defines the ones items read above the items (§3.7) |
| Q64 | Engine bindings live in the `@global` namespace `Roblox`: reachable as `Roblox.X` and unqualified; a file's items may shadow engine names, and codegen renames them in the output (§3.7) |
| Q65 | Declaration files may overload functions and constructors; a call picks the first form whose arity and parameter types accept its arguments, else E0325 (§5) |
| Q66 | Rust-style lambdas `\|x\| body` and function types `fn(A) yields -> R`; Kotlin-style trailing lambdas were ruled out because `if ready() { … }` would read as one (§3.12) |
| Q67 | Engine events are bound as the API has them: `part.Touched` is a `Signal<BasePart>` with `Connect`, `Once` and `Wait`; `on` stays reserved for §11's scope-owned connections (§5) |
| Q68 | M9 also adds the higher-order collection methods, named functions as values (not methods), and engine functions that take callbacks (§3.12, §4.4) |
| Q69 | Kotlin's rule for smart casts and lambdas: a `let mut` local a lambda assigns is never narrowed, and inside a lambda, facts about the enclosing body's `let mut` locals don't hold (§3.4) |
| Q70 | `task.spawn` and `task.defer` aren't bound: `spawn` and `defer` stay reserved for structured concurrency (§5, §11) |
| Q71 | Smaller M9 defaults, each relaxable later: collection methods take functions that don't yield; a result is never dropped (`fn() -> Int` isn't a `fn()`); a procedure lambda may end in a value, which is discarded; `return` returns from the lambda; declaration files may declare type packs `<..T>`; callback properties stay skipped; `Wait` on an event with several values is E0326 (§3.12, §5) |
| Q72 | Kotlin-style `import a.b.C;`, `import a.b.{C, d};` and `import a.b;` with paths from the source directory; imports are private to their file, can't form cycles, and clash like items (§3.13) |
| Q73 | Rust's rule for private types: a `pub` item's signature names only `pub` types, and a pub class's superclass and a pub sealed class's cases are pub (§3.13) |
| Q74 | Classes may extend open classes from other files; the base's module provides `C.__fields` for the field phase (§3.13, §4.9) |
| Q75 | An impl block sits in its class's file or its interface's file (orphan rule) (§3.5) |
| Q76 | A user `.d.mc` file is a module describing the `.luau` beside it, or the module named by its `@require`; it adds no globals (§3.13) |
| Q77 | Requires use instance paths from Rojo's `default.project.json` (or `rojo init`'s layout): relative to `script` within one `$path`, from the service across them (§4.9) |
| Q78 | Lifetimes are pulled ahead of the rest of §11 as M12, after `Result` (M11) and before default arguments (now M13) (§3.14, §8) |
| Q79 | The prelude's `Destroyable` interface with `fn destroy(self)`, emitted as `Destroy` in Luau so Maid, Trove and Janitor accept mooncake objects; `Connection` and `Instance` aren't `Destroyable` but are accepted wherever cleanup is (§3.14) |
| Q80 | Every resource (`Connection` or `Destroyable`) has an owner: dropping one, or never reading a local that holds one (unless `own` initialized it), in a function, method or lambda is an error; `own`, storing, passing and returning own it, `let _ =` drops it on purpose, a script's top level is exempt, and instances aren't resources (§3.14) |
| Q81 | Scopes: `scope { … }` ends when the block is left; `scope(until: e) { … }` outlives the block and ends when `e` is destroyed (or a `Player` leaves); `on`, `own` (a prefix expression returning its operand) and `defer` register on the innermost scope and clean up in reverse order; a lambda can't register on a `scope { … }` block; `on` alone may be used at a script's top level (§3.14) |
| Q82 | `scoped class` and `scoped(until: e) class` give each object a scope created before the field phase; scoped classes implement `Destroyable` through the header, with a generated final `destroy`; subclasses are written `scoped` and share the scope (§3.14) |
| Q83 | A runtime module (`Scope`), emitted only when used and required like a shared module, implements scopes; scoped classes hold it in `__scope` (§3.14) |
| Q84 | `?`, `?.`, `?:` and `!!` follow one rule for "a value, or something that stops the computation", which `T?` (`nil`) and `Result<T, E>` (`Err`) implement; only the built-in types do until traits exist (§3.9) |
| Q85 | `?` also works on nullables, returning `nil` from a function with a nullable result; in a lambda it returns from the lambda, whose result type must be known; function types may return results (§3.9) |
| Q86 | Closes O1: `r?.m()` on a `Result` maps the value and keeps the error, as `?.` does on a nullable; a method returning a `Result` is flattened; `(r?).m()` propagates first (§3.9) |
| Q87 | `Unknown` is usable in source files, and `is` narrows it to `Int`, `Number`, `String`, `Bool`, `Array<Unknown>` or `Map<String, Unknown>` (§3.9) |
| Q88 | Engine members tagged `@throws(E)` run through `pcall` in a function, with only their own failure caught, and the message becomes an `E` through `E.fromMessage` where the error is used (§3.9) |
| Q89 | The engine error classes live in modules built into the compiler (`mooncake.datastore`, `mooncake.http`, `mooncake.service`), analyzed with every project, imported like any module and written only when required (§3.9) |
| Q90 | Those modules go in a `mooncake` folder of the output tree under `ReplicatedStorage`, or `[build] support`; source files can't take that folder or the `mooncake` module path (E0234) (§3.9, §6.3) |
| Q91 | DataStore errors are `Invalid`, `Throttled`, `Unavailable` and `Other` by code range; HTTP errors `Status`, `Disabled` and `Other`; web service errors `Status` and `Other`; `String` gains `toInt()` and `toNumber()` (§3.9) |
| Q92 | Closes O3: a panic leaving a `scope { … }` block runs the block's cleanup, then continues with its message unchanged; the block runs under `pcall`, carrying `return`, `break` and `continue` out after the cleanup. `until` scopes and scoped objects end later, so they aren't affected (§3.14) |
| Q93 | The runtime of scopes is `Scope.luau`, hand-written Luau among the compiler's own modules (the `mooncake` folder of Q90, or `[build] support`), written only when required; a file analyzed without a project assumes `rojo init`'s place for those modules (§3.14) |
| Q94 | `until` treats a character like a `Player`: its scope also ends when the player leaves or the character is replaced (`CharacterRemoving`), whatever `PlayerCharacterDestroyBehavior` is (§3.14) |
| Q95 | A `scope { … }` block that can be left early runs in a function typed `(): (number?, ...any)` that returns an exit code (`1` return, with its values; `2` break; `3` continue), dispatched after the cleanup, the last kind as the `else` when the block never finishes (§3.14) |
| — | Classes use Rust-style impl blocks (§3.5) |

### Open

These don't block v1, but each must be decided before the milestone named.

| # | Question | Decide before |
|---|---|---|
| O2 | Visibility between file-private and `pub`. Today a helper that two files of one feature share must be `pub`, which shows it to the whole project, and to every other package once mooncake packages can depend on each other. Two levels to add: **package-level**, visible anywhere in the package (the files of one `mooncake.toml`) but not to packages that depend on it, like Kotlin's `internal` or Rust's `pub(crate)`; and **module-level**, visible within a directory of modules, like Rust's `pub(super)` and `pub(in path)` or Java's package-private. To decide: the spelling (`pub(package)` and `pub(module)`, or a keyword such as `internal`); which directory module-level means (the file's own, or a named ancestor); and how Q73 generalizes, presumably to "an item's signature names only types at least as visible as the item". Luau can't enforce any of it: every level is still exported in the module's returned table, and only the compiler checks it. | Packages depending on each other |

---

## 13. Tooling

This section records how the editor support, packaging and generated documentation work, or should
work, so that the compiler is built in a way that supports them. T1 (the error-code registry,
§13.5), T2 without the VS Code extension, T6, the Neovim plugin and T4's compiler packages are
implemented; §13.6 has the order. Each remaining task gets re-planned before it starts.

One rule runs through all of it: **anything that describes the compiler is generated from the
compiler.** Keyword lists for highlighters, the error-code index and API docs all come from the
source that defines them, with a test that fails when a generated file is stale.

### 13.1 Language server

* **Crate.** `crates/mooncake_lsp` (binary `mooncake-lsp`), built on `lsp-server` and `lsp-types`,
  the synchronous crates rust-analyzer uses. The compiler is synchronous, so there's no need for an
  async runtime.
* **It reuses the pipeline.** The lexer and parser already recover from every error and keep the
  whole file (§2, Q22), so the server can work on code that doesn't compile. Each change runs the
  whole pipeline on the file, lowering included, so features code generation doesn't support yet
  are reported too. Roblox scripts are small: a release build checks wobbly-tower's three files,
  declaration files included, in under 30 ms. An incremental query layer (for example `salsa`)
  waits until profiling shows it's needed.
* **Implemented features:** diagnostics on open and on change (notes and help appended to the
  message, secondary labels as related information); semantic tokens; document symbols; go to
  definition, find references, document highlights and hover; completion.
* **Still to come:** code actions for the fix-its diagnostics already carry (`fun` → `fn`, a missing
  `await`), then formatting once a formatter exists. The lossless tree keeps comments, so a
  formatter can work on it directly.
* **How it's built.**
  * `World` holds a `SourceDb` with the declaration files, resolved once, and each open document
    with its latest analysis. `SourceDb::set_text` replaces a document's text, and
    `SourceDb::offset` converts LSP positions (UTF-16 columns) back to byte offsets. Every query
    works in byte offsets; only `server.rs` sees LSP types.
  * A document under a project's source directory is analyzed with the project's other source
    files, read from disk until they're opened, so its imports resolve (§3.13). One analysis
    serves every open document of the project; a change to any of them reanalyzes them all, and
    closing one returns it to its text on disk. Go to definition reaches project files that
    aren't open. References stay within one document.
  * The server applies changes as they arrive but analyzes only when the message queue is empty or
    a request needs the result, so a burst of typing costs one analysis.
  * The index (`index.rs`) lists every name in the file and what it refers to: a definition or a
    local of a body. Names resolved by the resolver come from the HIR; member names (`x.name`) come
    from `BodyTypes::member_refs`, which the checker fills wherever it resolves a field, property,
    method or associated function. Definition, references, highlights, hover and semantic tokens
    all read the index.
  * Hover shows a signature rendered as mooncake source, the type at that point when a smart cast
    narrows a local, and the definition's `///` comment, read from the syntax tree of the
    document or of the declaration file that declares it.
  * Completion inserts a placeholder name at the cursor and analyzes that copy, so an unfinished
    `x.` parses as a member access whose receiver the checker types. After `.` it lists the
    receiver's members (static ones on a class or namespace path); elsewhere, the locals in scope,
    the file's items, the declaration files' globals and the keywords.
  * Go to definition into a built-in declaration file writes the declaration files to
    `$XDG_CACHE_HOME/mooncake/declarations-<version>-<hash>/` (or `~/.cache`, or the temp
    directory) and points there. Opening one of those copies doesn't analyze it.

### 13.2 Syntax highlighting: Neovim first, then VS Code

* **The server is the source of truth.** With the server running, editors highlight from
  semantic tokens, so highlighting can't disagree with the compiler. Names are classified by what
  they resolve to (class, enum, method, property, parameter, …), with modifiers for declarations,
  `static`, `@deprecated`, `let mut` and definitions from the built-in declaration files.
* **A static grammar covers the rest**: before the server starts, without it, and on GitHub.
  * **Neovim (implemented):** a plugin in `editors/neovim/` registers the `mooncake` filetype,
    sets comment options, ships a regex syntax file as the fallback and a help file (`:help
    mooncake`; `editors/neovim/README.md` has the same), and enables the server with
    `vim.lsp.enable('mooncake')` (Neovim 0.11 or later, `lsp/mooncake.lua`).
  * **VS Code (later):** an extension in `editors/vscode/` with a TextMate grammar, language
    configuration (comments, brackets, auto-closing) and a client that starts `mooncake-lsp`.
  * **tree-sitter (later):** a grammar in `editors/tree-sitter-mooncake/` with highlight, fold and
    indent queries, for Neovim, GitHub and other editors.
  * The VS Code extension and the tree-sitter grammar wait until M10 to M13 have settled the
    syntax, because both copy the grammar and would have to follow every change.
* **No hand-kept keyword lists.** `cargo xtask gen-editors` writes the keyword lists from
  `SyntaxKind::KEYWORDS` (into `editors/neovim/syntax/mooncake.vim` now, the TextMate grammar and
  tree-sitter queries later), and a test fails if a committed file differs from what it would
  write. Completion offers keywords from the same list.
* **Corpus tests.** The tree-sitter grammar, when it exists, is tested against the `.mc` files in
  `tests/cases` that have no diagnostics, so it accepts everything the real parser accepts.

### 13.3 Nix flake outputs

Besides the dev shell, the flake makes mooncake easy to install on NixOS and with home-manager:

* **`packages`:** `mooncake` (also `default`), with both binaries, `mooncake` and `mooncake-lsp`,
  built from `Cargo.lock` with `rustPlatform.buildRustPackage`; and `mooncake-nvim`, the Neovim
  plugin, built with `vimUtils.buildVimPlugin` for `programs.neovim.plugins`. Later, a
  `vscode-extension` built with `vscode-utils.buildVscodeExtension`, and the compiled tree-sitter
  grammar in the Neovim plugin.
* **`apps`:** `nix run .#mooncake` and `nix run .#mooncake-lsp`.
* **`checks`:** `cargo fmt --check`, clippy and `cargo test` (with `luau`, `luau-lsp` and the Roblox
  definitions, so the Luau checks run), run by `nix flake check`. This is also the obvious body for
  CI once there is CI.
* **`overlays.default`** adds `mooncake` and `vimPlugins.mooncake-nvim`.
* **Dev shell additions** for later editor work: `nodejs` and `vsce` for the extension, and the
  `tree-sitter` CLI.

### 13.4 Generated documentation: `mooncake doc`

Like rustdoc and docs.rs, the documentation of mooncake code comes from the code.

* **Input.** `///` doc comments, which the lexer already keeps as their own token kind (§1),
  attached to the item that follows, plus signatures from the checked HIR.
* **Format.** Markdown (CommonMark, rendered with `pulldown-cmark`). Intra-doc links such as
  ``[`Enemy`]`` resolve through name resolution, so a rename that breaks a link is a warning.
* **Output.** Static HTML: a page per module and per class, with its impl blocks grouped by header
  (inherent methods, interface implementations, overrides), which matches how §3.5 already sorts
  methods. Plus a client-side search index.
* **The engine reference.** Running it over `prelude.d.mc`, `libraries.d.mc` and the generated
  `engine.d.mc` gives a reference for exactly the API mooncake exposes, including the typed sugar
  (`findChild::<T>`) that Roblox's own docs don't describe.
* **Doc tests (later).** Code blocks in doc comments compile as test cases, as in rustdoc.
* **Hosting.** The output is a static site. A docs.rs-style host for packages would need a package
  registry and waits for one.

### 13.5 Error code index, generated from the compiler

An explanation of each diagnostic code written somewhere else would drift from what the compiler
actually reports, so the explanations live with the codes and everything else is generated from
them. This part is implemented (T1); the index page and the editor links come later.

* **One registry per phase crate.** Each crate declares its codes once, in `src/codes.rs`, with
  `mooncake_span::diagnostic_codes!`. Each entry, such as `E0006 INVALID_NUMBER`, defines the `Code`
  constant and adds a `CodeDoc` to the crate's `CODES`, with the explanation read from
  `codes/E0006.md` in the crate's directory (as rustc does). A code without its file doesn't
  compile. `mooncake_driver::codes()` joins the crates' registries.
* **Explanation format.** Markdown whose first line is a `# Title`. Fenced blocks tagged `mooncake`
  are compiled as a script (`example.server.mc`), or as a declaration file with the `decl` tag.
  `error(E0006)` or `warning(W0101)` lists the codes a block must produce, exactly; a block without
  them must produce no diagnostics.
* **Tests** (in `tests/harness`):
  * every example produces exactly the codes it lists, and each explanation has at least one
    example that produces its own code, so an explanation can't go stale without a test failing;
  * every registered code is produced by at least one case in `tests/cases`;
  * codes are unique, and every explanation has a title.
* **Where it shows up:**
  * `mooncake explain E0006` prints the explanation, which is embedded in the binary, so it works
    offline. Implemented.
  * `mooncake doc --error-index` (or an `xtask`) renders every code into one HTML page (T5).
  * The language server sets each diagnostic's `codeDescription` to that page's anchor, so editors
    link the code to its explanation, once the page exists (T5).
  * When `mooncake build` or `mooncake check` prints diagnostics, it ends with "For more
    information about this error, run `mooncake explain E0006`.", once for all the codes it
    reported. Implemented.

### 13.6 Order

After M9 the order changed: the user works in Neovim, so the server came with a Neovim plugin
instead of the VS Code extension, and the static grammars that copy the syntax wait until M10 to
M13 have settled it.

| # | Task | Status |
|---|---|---|
| T1 | Error code registry, explanations for the existing codes, `mooncake explain` (§13.5) | **Done** |
| T2 | Language server with diagnostics and semantic tokens (§13.1); the Neovim plugin with its generated syntax file (§13.2) | **Done**; the VS Code extension and its TextMate grammar wait |
| T3 | tree-sitter grammar (§13.2) | After M10 to M13 |
| T4 | Flake `packages`, `apps`, `checks` and overlay (§13.3) | **Done** for the compiler, the server and the Neovim plugin; the VS Code package waits for the extension |
| T5 | `mooncake doc` and the error index page (§13.4, §13.5) | Not scheduled |
| T6 | Definition, references, hover and completion in the server (§13.1) | **Done**; code actions and formatting are next |
