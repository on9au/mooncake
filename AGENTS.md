# AGENTS.md

Guidance for coding agents working on mooncake. The language spec is [DESIGN.md](DESIGN.md), and it
is the source of truth. [README.md](README.md) is the overview for humans.

## Project state

- The design is complete: every v1 question in DESIGN.md §12 (Q1 to Q61) is decided, and later
  decisions continue from Q62 (`!!`, script constants, the `Roblox` namespace, overloads, then
  M9's Q66 to Q71, M10's Q72 to Q77, Q78 to Q83 for M12's lifetimes, §3.14, and M11's Q84 to
  Q91, Q92, which closed O3: a panic leaving a `scope` block runs its cleanup, and M12's Q93 to
  Q95). One post-v1 question is open: O2 (package-level and module-level visibility).
- M0 to M8, all of v1, are done: the §6.1 workspace, `mooncake_span` (spans, `SourceDb` with
  line/column lookup, diagnostics), the `tests/harness` snapshot and Luau-check harness, the lexer
  and parser in `mooncake_syntax` (a rowan CST plus the typed AST in `ast.rs`), name resolution
  and type checking with smart casts, classes and sealed classes in `mooncake_sema`, code
  generation in `mooncake_luau`, and the engine bindings. M9 (lambdas, function types, events),
  M10 (imports, user declaration files), M11 (`Result`, `@throws` engine members) and M12
  (lifetimes: `Destroyable`, scopes, scoped classes) are done too. The other post-v1 milestones
  (M13 onwards, DESIGN.md §8) are each to be re-planned with the user before they start.
- **Name resolution (M3)** turns parses into the HIR (`mooncake_sema::hir`): every name points at a
  `DefId` or a body's `LocalId`. Member access on values (`x.f`) stays unresolved for the checker;
  namespace members (`math.pi`) resolve statically. It runs in four passes (`resolve/collect.rs`,
  `signatures.rs`, `body.rs`, `classes.rs`). Checks on the methods inside impl blocks (interface
  member sets, overriding only `open` methods, abstract methods, exact signatures) are in the
  checker (`check/classes.rs`).
- **Type checking (M4)** is `mooncake_sema::check`: bidirectional, with an `Expect` of `Discard`,
  `Infer` or `Has(ty)` (`check/body.rs`, `call.rs`, `control.rs`). Types are interned in `ty.rs`.
  Its result, `Typeck`, holds per-body side tables lowering reads: expression and local types,
  what each call calls (`CallRes`), how each loop iterates (`LoopKind`), which `when`s are
  exhaustive without `else` or have unreachable arms, and which local reads need a cast.
  `?` gets type `{error}` silently in the checker, and lowering stops at it with `Unsupported`.
- **Smart casts (M5)** live in `check/flow.rs`: the checker carries `Facts` (narrowed local types)
  through each body. `condition` splits them into the states where a condition is true and
  false; branches join with `join_branches`; loops drop facts of locals they assign;
  assignments narrow (Q49). Each fact records whether Luau's refinement sees it in the output.
  That is decided by `may_hoist` (could lowering split the condition into statements?) and
  `visibly_diverges` (does the exit lower to `return`/`break`/`continue`/`error`?). A read of a
  fact Luau can't see is recorded in `Typeck::cast`, and lowering writes `(x :: T)`. `?.` and
  `?:` are in `check/nullable.rs` and `lower/nullable.rs`. If lowering changes how it emits a
  condition or exit, keep `may_hoist` and `visibly_diverges` conservative about it.
- **Classes (M6).** `check/classes.rs` builds each user class's `Members` (fields, methods with
  where they were introduced and which class implements them, associated functions) base first,
  and reports the impl-block rules (E05xx). `check/members.rs` types construction, fields,
  method calls, associated functions and `super`, and records each call's `Dispatch` (static
  `Owner.m(x)` when the implementation is known, else `x:m()`). Smart casts work on places: a
  local, `self`, or a `let` field of one. `lower/classes.rs` writes the Luau types, class
  tables, `C.new` (every class's field initializers inlined, superclass arguments evaluated
  once) and `__init` helpers; `lower/objects.rs` handles field reads and method calls.
  `BodyLowerer::enter_body` lowers a base class's constructor expressions inside a subclass's
  `new`.
- **Sealed classes (M7).** `hierarchy.rs` (`Typeck::hierarchy`) knows each user class's
  subclasses, the leaves (concrete cases) below a class and its `ClassRepr`: `Plain`,
  `Metatable` or `Tagged` (§4.7). `check/type_test.rs` decides which `is` tests and `specialize`
  arms are allowed (E0410 to E0414) and records a `TypeTest` (the leaf classes, and whether the
  value may be nil) per `TestSite`; `check/control.rs` computes `when` coverage over sealed
  leaves and checks `specialize`. Calls of overridable methods on a tagged sealed type get
  `Dispatch::Switch(introducer)`; `Typeck::has_switch` says which class tables hold a switch,
  and an implementation in such a table is renamed `__m`. The resolver reports E0222 (open
  subclass of a sealed class), E0412 (missing `// FAST PATH:`) and E0415. Lowering: tagged types,
  constructors and switches in `lower/classes.rs`, tests in `lower/type_test.rs`, `when` and
  `specialize` chains in `lower/expr.rs`. Whether Luau sees a test's narrowing is decided by
  `test_visible` and `guards_nil`; keep them in line with what lowering writes.
- **Code generation (M4)** is `mooncake_luau::lower`: `lower/` builds a Luau AST (`ast.rs`) and
  `print.rs` writes it tab-indented while recording Source Map v3 mappings. `lower_expr` returns
  a value and pushes needed statements into a `Block`, which drops dead code after `return`,
  `break`, `continue` or a `Never` call. `Names` renames user names that collide with Luau
  keywords or globals that generated code uses (`end` becomes `end_`).
- **The prelude** is `bindings/prelude.d.mc`, built into the driver. It declares the built-in types
  and their methods (DESIGN.md §4.4, Q45), `print`, `warn`, `panic` and part of `math`. The
  compiler knows the types by name (`hir.lang`) and each method by class and name
  (`mooncake_sema::Builtin`); a driver test fails if a prelude method has no lowering.
  The generated `bindings/engine.d.mc` and the hand-written `bindings/libraries.d.mc` are built in
  too (`DECLARATIONS`). `add_declarations` adds, parses and resolves all three once, as a
  `Declarations` (`mooncake_sema::ResolvedDeclarations`). Their definitions are then frozen
  (`Hir::freeze`) and shared by every file's `Hir`, so per-file passes iterate `Hir::new_defs()`
  and the checker computes a declaration's signature only when a call needs it (`Checker::sig`).
  Because of that, a driver test checks the declaration files as an ordinary program.
- **The driver** has `resolve` (up to name resolution), `analyze` (up to type checking),
  `compile` (Luau for one file, when it has no errors) and `build` (every `.mc` file under the
  manifest's source directory). `Project::discover` finds `mooncake.toml` by walking up.
- **The CLI** has `build` (`--line-comments`), `check` and `explain`.
- **Engine bindings (M8).** `cargo xtask gen-bindings` (`xtask/src/bindings.rs`) writes
  `bindings/engine.d.mc` from `$MOONCAKE_API_DUMP`, luau-lsp's definitions
  (`$MOONCAKE_ROBLOX_DEFS`, read by `xtask/src/luau_defs.rs`) and `bindings/overrides.toml`:
  every class both know, every data type from the definitions, and the enums they use, all in
  the `@global` namespace `Roblox` (Q64). Regenerate it after changing an input, and commit it.
  Declaration files may overload functions and constructors (Q65, `Hir::overloads`,
  `pick_overload` in `check/call.rs`).
  `check/engine.rs` types engine members, services (a class tagged `@service` used as a value),
  constructors (`CallRes::Create` for `@creatable` classes, `Construct` for data types),
  operators, enums (classes in `namespace Enum`), the typed lookups (`@intrinsic`,
  `CallRes::Intrinsic`) and the `@hidden`, `@deprecated` and `@context` rules; `check/effects.rs`
  handles `await` and `yields`. A file's `Context` comes from its name, or for modules from
  `[contexts]` through `compile_in`. Lowering is in `lower/engine.rs`: services become file-top
  `local X = game:GetService("X")`, and `for` over `childrenOf` is fused into the loop. User names
  that shadow an engine name are renamed in the output (`Names`).
- **Lambdas and function types (M9).** `ExprKind::Lambda`'s parameters are locals of the enclosing
  body; the resolver sets `Local::assigned_by_lambda` on outer locals a lambda assigns (Q69), and
  `break`/`continue` can't cross a lambda. Types are `TyKind::Fn`, and `TyKind::Pack` holds a
  type pack's arguments (`Signal<..T>`; `TypeRef::Spread` is `..T`). `check/lambda.rs` checks
  lambdas against the expected function type (`LambdaFrame` tracks the result, `return`s and the
  first `await`), named functions as values (`fn_value`), calls of function values
  (`CallRes::Value`) and generic declaration-file methods (`check_generic_args`, for `map<U>`).
  `first_await` and `may_hoist` don't look inside lambdas. `lower/lambda.rs` writes anonymous
  functions, and the higher-order built-ins as loops (`higher_order`), inlining a lambda argument
  without a `return` (`inline_callback`). Events are `Signal<…>` properties: `bindings.rs` reads
  their types from the definitions, and `libraries.d.mc` declares `Signal` and `Connection` with
  `@luau_name`.
- **Modules and imports (M10).** A project is resolved and checked as one `Hir`:
  `mooncake_sema::resolve` takes a `SourceInput` per file (its module path, context, place in the
  game and, for a declaration file, whether its `.luau` is beside it), and the driver's
  `analyze_project` and `lower` work on the whole project (`ProjectFile`; `build` and the server
  use them). `resolve/modules.rs` registers modules, binds imports into the file's item scope
  (`FileHir::imports`), reports E0224 to E0227 and E0231, and makes a `Namespace` definition with
  `module: Some(file)` for `import a.b;`. A user declaration file is collected as a module
  (`Resolver::decl_module`), not into the globals. `resolve/visibility.rs` checks private types in
  pub signatures (E0229); `resolve/classes.rs` the orphan rule (E0228) and sealed cases in other
  files (E0232); the checker private members (`check_member_visibility`, E0225). The driver's
  `layout.rs` reads Rojo's `default.project.json` (or assumes `rojo init`'s layout) into
  `Location`s, and `project.rs` maps source paths to module paths and outputs. In lowering,
  `lower/modules.rs` names other files' definitions (`value_ref`, `type_ref`, `foreign`) and writes
  the requires; `lower/classes.rs` writes `C.__fields` for pub open and abstract classes, which a
  subclass in another file builds on (`construction`).
- **Results (M11).** `TyKind::Result { ok, err }` (`ty.rs`), with the prelude's `Result`, `Ok` and
  `Err` known by name. `check/result.rs` types `Ok(…)`/`Err(…)` (`CallRes::Ok`/`Err`), `?`
  (`BodyTypes::try_kind`: `nil`, or the error with an optional `@from` variant), `r.value` and
  `r.error` (smart-castable places, `Place::ResultSide`), `?.` mapping a result
  (`BodyTypes::result_map`), and the rule that results are only returned, held or checked
  (`check_result_uses`: E0328, and must-use E0329). `is Ok`/`is Err` are `TypeTest`s of
  `TestKind::Ok`/`Err`, whose failure narrows to the other case; `is` on `Unknown` is
  `TestKind::Value`. Engine members tagged `@throws(path)` return results, recording the error's
  `fromMessage` (`BodyTypes::throws`). In lowering (`lower/result.rs`), a result is a `Pair`: two
  Luau values, a call returning both, or a `pcall`'s flag and message (`Thrown`), converted only
  where the error is used; `Dest::Pair` sends one into a `let`'s two locals
  (`BodyLowerer::result_locals`). The compiler's own modules (`bindings/support/*.mc`, the
  driver's `SUPPORT`) hold the engine error classes; `Declarations` adds them, every analysis
  includes them, `build` places them by `Project::support_dir` and writes those an output
  `requires` (`LuauFile::requires`).
- **Lifetimes (M12).** `scope`, `scoped`, `on`, `own` and `defer` are keywords. The HIR has
  `ExprKind::Own`, `StmtKind::Scope`/`On`/`Defer` (an `on` listener and a `defer` block are
  lambdas, built by the resolver's `lambda_parts`), `ClassDef::scoped` and `CtorBody::until`.
  The prelude declares `Destroyable` as an `extern interface` (declaration files may declare
  interfaces) and `Scope`; `LangItems` knows them, `Connection`, `Signal` and `Instance`. The
  resolver gives a scoped class whose base isn't scoped a generated `impl Destroyable` whose
  `destroy` has no body (`ImplDef::generated`), and reports E0514/E0515 (`resolve/classes.rs`).
  `check/lifetimes.rs` keeps a stack of `ScopeFrame`s (a `scope` block, the object's scope in a
  scoped class's methods and constructor, a script's top level) and records where each `own`, `on`
  and `defer` registers (`BodyTypes::own_scope`/`stmt_scope`, a `ScopeRef`); it also types
  `Scope()`, `Scope.until(e)` and `s.add(x)`, and runs the must-own rule over the parent map it
  shares with the result checks (`value_uses`). A `scope` block hides the facts around it, since
  its body is a function in Luau. In lowering (`lower/lifetimes.rs`) the runtime is
  `bindings/support/Scope.luau`, a support module that a declaration file stands for
  (`Declarations::support_luau`); a `scope` block is a `pcall`'d function whose `return`, `break`
  and `continue` are rewritten into exit codes (`rewrite_exits`), dispatched after
  `Scope.destroy`. `BodyLowerer::ret_arity` says how many values a `return` carries, and
  `object_scope` names the scope while a scoped constructor runs. Every member named `destroy`
  is `Destroy` in Luau (`Names::member`).
- **Tooling (DESIGN.md §13).** T1 (error-code registry, `mooncake explain`) is done. So are the
  language server (T2 and T6, `crates/mooncake_lsp`), the Neovim plugin (`editors/neovim`) and
  the flake's packages, apps, checks and overlay (T4). The VS Code extension, the tree-sitter
  grammar and `mooncake doc` aren't scheduled, so ask before starting one.
- **The language server.** `World` (`world.rs`) holds the declaration files, resolved once, and each
  open document's latest analysis (lowering included, so unsupported features are reported too).
  A document under a project's source directory is analyzed with the project's other files, read
  from disk until opened (`open_path`), and one analysis serves the project's open documents
  (`affected`).
  Queries take and return byte offsets and spans; only `server.rs` converts to LSP positions
  (`SourceDb::line_col` and `offset`, UTF-16 columns). `index.rs` lists every name in the file
  and its `Target` (a `DefId` or a body's local); member names come from the checker's
  `BodyTypes::member_refs`, so a new way of resolving a member must record it there. Completion
  (`completion.rs`) analyzes a scratch copy with a placeholder name at the cursor. Files the
  editors ship that describe the compiler are generated (`editors.rs`, `cargo xtask
  gen-editors`), and a test fails when the committed copy is stale.
- Cases under `tests/cases/lexer/` snapshot `tokens`, cases under `tests/cases/parser/` snapshot
  `ast`, and cases under `tests/cases/resolve/` snapshot `hir`; each stops at its phase. All other
  cases compile through every phase and snapshot `luau`; they must compile unless they're in an
  `errors/` directory, where they must produce an error. Every case also gets a `diagnostics`
  snapshot. A directory holding a `mooncake.toml` is one project case (`tests/harness/project.rs`):
  a `diagnostics` snapshot, a `luau` snapshot per file, luau-lsp checks through a generated
  sourcemap, and a run of its scripts' `// expect-output:` lines. The compiler's own modules it
  uses are placed, checked and run with it, and snapshotted as `mooncake.<name>.luau` (except the
  hand-written runtime, `Scope.luau`). Scopes need that runtime in the game, so their lowering
  is tested in project cases (`tests/cases/projects/lifetimes`); a lone file's output requires it
  from `rojo init`'s place, which luau-analyze and luau-lsp without a sourcemap can't resolve.

## How to work

- **Milestone order.** Build one milestone at a time, in the order of §8. A milestone is done only
  when `cargo fmt --check`, `cargo test` and `cargo clippy -- -D warnings` pass. Then stop and
  report; don't start the next milestone without the user's go-ahead.
- **Spec questions.** If the spec is silent or ambiguous on language semantics, ask the user rather
  than guessing. When a decision changes, update DESIGN.md in the same change.
- **New Luau output patterns.** Before codegen depends on a new lowering pattern, check a hand-written
  sample with `luau-analyze --mode=strict` under both solvers.

## Environment

- **NixOS.** All tooling comes from the flake dev shell (`nix develop`, or direnv with `use flake`).
  Add new tools to `flake.nix`; don't rely on global installs.
- **Dev shell tools.** Besides the Rust toolchain, the shell provides `cargo-insta`, `luau` and
  `luau-analyze` (0.748), and `luau-lsp` (1.69). Run checks inside the shell, so the versions match
  `flake.lock` and not whatever the host has installed.
- **Pinned data files.** The shell also exports two files fetched and pinned by `flake.nix`:
  - `MOONCAKE_ROBLOX_DEFS`: luau-lsp's Roblox type definitions at game-script security level.
  - `MOONCAKE_API_DUMP`: the Roblox API dump the engine bindings are generated from.

  To update either, change the URL in `flake.nix` and refresh its hash with
  `nix store prefetch-file <url>`. Keep the definitions' tag equal to the luau-lsp version.
- **Platforms.** x86_64-linux, aarch64-linux and aarch64-darwin. This nixpkgs no longer supports
  x86_64-darwin.
- **Formatting `flake.nix`.** Run `nix fmt flake.nix` (alejandra); a bare `nix fmt` reads stdin.
- **Git hooks.** The dev shell sets `core.hooksPath` to `.githooks`. Its `pre-commit` runs
  `cargo fmt --all --check`, through `nix develop` when `cargo` isn't on `PATH`.

## Commands

```sh
cargo build
cargo fmt --check
cargo test
cargo clippy -- -D warnings
cargo insta review
cargo run -p mooncake_cli -- build                   # compile the project in the current directory
cargo run -p mooncake_cli -- check                   # report errors without writing output
cargo run -p mooncake_cli -- explain E0006            # print a diagnostic code's explanation
cargo xtask gen-bindings                             # regenerate bindings/engine.d.mc
cargo xtask gen-editors                              # regenerate editors/neovim/syntax/mooncake.vim
nix build                                            # the mooncake and mooncake-lsp binaries
nix flake check                                      # fmt, clippy and tests in the Nix sandbox
MOONCAKE_FUZZ_ROUNDS=300000 cargo test --release -p mooncake_syntax   # longer randomized run
MOONCAKE_FUZZ_ROUNDS=100000 cargo test --release -p mooncake_driver   # same, whole pipeline
MOONCAKE_FUZZ_ROUNDS=5000 cargo test --release -p mooncake_lsp        # every editor feature at random offsets
luau-analyze --mode=strict out.luau                 # new solver (default)
luau-analyze --mode=strict --solver=old out.luau
luau out.luau                                       # run generated code
luau-lsp analyze --platform=roblox --definitions=@roblox="$MOONCAKE_ROBLOX_DEFS" \
  --flag:LuauSolverV2=false out.luau                # engine code; flags go before the file
```

## Testing (DESIGN.md §7)

- **Harness.** `tests/harness` (the test-only root package `mooncake_tests`) runs every
  `tests/cases/**/*.mc` and stores snapshots in `tests/snapshots`. New phases plug in through its
  `compile` function. It sits in the root package so `cargo insta review` finds those snapshots.
  Every case shares one `SourceDb` and `Declarations`, so the bindings are resolved once a run.
- **Snapshots.** insta snapshots of tokens, tree, HIR, diagnostics and Luau output. Review snapshot
  diffs before accepting them.
- **Engine cases** live under `tests/cases/engine/`; every other case is pure-language.
- **Pure-language output** must pass `luau-analyze --mode=strict` under both the new and old
  solver.
- **Engine output** is checked with `luau-lsp analyze --platform=roblox` against
  `$MOONCAKE_ROBLOX_DEFS`, under both solvers (`--flag:LuauSolverV2=true|false`). `luau-analyze`
  doesn't know Roblox types.
- **Missing tools.** If a checker or `$MOONCAKE_ROBLOX_DEFS` is missing (outside the dev shell), the
  test prints a skip notice instead of failing.
- **Runtime checks.** Each `// expect-output: <text>` line in a pure-language case is one line of
  expected stdout, in order; running the output with `luau` must print exactly those lines.
- **Clippy** allows `unwrap` in tests (`clippy.toml`); elsewhere the workspace lints warn on it.
- **Randomized tests.** The lexer and parser each have one: arbitrary input must not panic, and the
  tokens or tree must reproduce the input exactly. `mooncake_driver` has two over the whole
  pipeline: arbitrary token soup must not panic in any phase, and programs built from well-formed
  statements must lower whenever they type-check. `mooncake_lsp` has one that runs every editor
  feature at random offsets of token soup. `MOONCAKE_FUZZ_ROUNDS` sets the number of rounds; run
  a long release-mode pass after changing the grammar, resolution, the checker or lowering. With
  `MOONCAKE_FUZZ_DEBUG` set, the parser, driver and server tests print each input, so the last
  one printed before a failure is the culprit.
- **Explanation examples.** `tests/harness/explanations.rs` compiles every `mooncake` block in
  `codes/*.md` and checks the codes it claims (DESIGN.md §13.5). It also fails if a registered code
  isn't produced by any case. A block tagged `project` is split into files by `// file: <path>`
  lines (paths from the project root; a `mooncake.toml` section is the manifest).
- **Language server tests.** `crates/mooncake_lsp/src/tests.rs` runs each feature on a small
  document, with `$0` marking the cursor, against inline insta snapshots;
  `crates/mooncake_lsp/tests/protocol.rs` drives the server over an in-memory connection. To try
  the server in a real editor, put `target/debug` on `PATH` and run
  `nvim --clean --headless --cmd "set rtp^=$PWD/editors/neovim" -c "luafile script.lua" file.mc`,
  where the script waits for `vim.lsp.get_clients` and calls `vim.lsp.buf_request_sync`.
  Headless Neovim doesn't redraw, so check highlighting by requesting
  `textDocument/semanticTokens/full`, not with `vim.inspect_pos`.
- **Fixtures with backslashes.** Write files containing escapes such as `\u{1F600}` with a file-editing
  tool, and check the bytes with `od -c`. zsh's `echo` interprets escapes, and agent shell tooling
  has been seen to turn an unbraced `\uXXXX` into the character itself.

## Verified Luau behaviour

These are tested facts; don't re-derive them.

- **Class types:** intersections (`type Dog = Animal & { … }`) combined with
  `(setmetatable(t, Dog) :: any) :: Dog` pass strict mode under both solvers.
- **Old solver workarounds:** it needs `getmetatable(x :: any)`, and class tables used as table keys
  need `:: any`.
- **Refinement Luau does on its own:** `~= nil` / `== nil`, early `return`/`error`, `and` chains, and
  singleton tag checks (`s.__tag == "Circle"`). With the Roblox definitions, luau-lsp also refines
  on `x:IsA("Part")`. It doesn't refine on metatable comparisons, so codegen emits casts there.
- **Arrays:** Luau arrays are invariant, and `{ read T }` works only in the new solver. Covariant
  `Array` upcasts therefore emit `:: any`.
- **Parsing:** a statement that starts with `(` right after one that ends in an expression is a
  syntax error ("Ambiguous syntax"), so the printer ends the earlier statement with `;`. An
  if-expression may continue on lines starting with `elseif` and `else`, including inside call
  arguments, and an unparenthesized if-expression works inside an interpolation's `{}`; both
  pass strict mode under both solvers.
- **Multi-return Results:** functions typed `(boolean, T | E)`, with a cast after the `ok` check,
  pass both solvers.
- **M4 lowering patterns** pass strict mode under both solvers: typed forward declarations
  (`local f: (n: number) -> boolean`, `-> ()` for procedures) defined later with `function f`;
  `local tmp: T` assigned in every branch of an `if` (a branch may `return` or `error` instead);
  `if`-expressions, nested too; a function with a result type ending in `error(...)`; a `never`
  result type; `{T}` and `{[K]: V}` annotations on empty tables.
- **Exhaustiveness:** Luau doesn't know an `if`/`elseif` chain over `true`, `false` and `nil` is
  exhaustive and reports "Not all codepaths … return", so an exhaustive `when` lowers its last arm
  as `else`.
- **Nil refinement (M5):** both solvers refine on `x ~= nil`, `x == nil`, `not (x == nil)`,
  `x == "a"`, in `if` statements and `if`-expressions, after `return`/`error`/`break`/`continue`,
  through `and` and through `or` before an early exit, and in `while x ~= nil do`. Neither refines
  after a call to a user function returning `never`, after `while x == nil do … end`, or on an
  annotated local initialized with a non-nil value; the old solver also doesn't after `x = 5`.
  Casts from `T?` to `T` (`x :: string`) pass both.
- **Classes (M6):** the §4.6 shapes pass both solvers: intersection types, flattened method
  tables, `(setmetatable(t, C) :: any) :: C`, `C.__init(self, …)` helpers, static `Owner.m(x)` and
  `x:m()` calls, and refinement on property paths (`if self.f ~= nil then self.f.x`).
- **Sealed classes (M7):** tagged unions (`type Shape = Circle | Polygon`, records with
  `__tag: "Circle"`) built from table literals pass both solvers, as do reading fields through the
  union and the switch functions. Both solvers refine on `s.__tag == "A"`, `~=`, `or` chains of
  tags, `s ~= nil and s.__tag == "A"`, `s == nil or s.__tag ~= "A"`, in `if`-expressions, and by
  elimination in a final `else`. The old solver rejects writing a field through the union (cast
  the object to `any`), doesn't refine through `s ~= nil and (a or b)`, and doesn't eliminate in
  a final `else` after `s ~= nil and s.__tag == "A"`. `getmetatable(nil)` returns nil.
- **Engine code (M8)** passes luau-lsp with the Roblox definitions under both solvers: services
  from `game:GetService("Players")`, `Instance.new("Part")` typed as `Part`, `Enum.Material`
  types and items, data-type constructors and operators (`Vector3.new`, `v * 2`, `-v`,
  `CFrame * Vector3`), `x:IsA("Part")` refinement (in `if`, `if`-expressions, after `not x:IsA`
  with an early exit, and after `x ~= nil and`), `c :: T` after an `IsA` check, and
  `FindFirstChildWhichIsA("T") :: T?`.
- **Functions (M9)** pass both solvers: anonymous functions with typed parameters and results,
  as values, arguments and results; function types `(number) -> ()`, nullable
  `((number) -> ())?` and as record fields; contravariant parameters and covariant results;
  `print` where a `(number) -> ()` is expected; refinements of an outer local inside a closure.
  The new solver rejects `(number) -> number` where `(number) -> ()` is expected, and types
  `table.create(n)` as `{unknown}`. The old solver can't call a local typed by an `if`-expression
  choosing between two function literals (a union of functions) unless it's annotated. With the
  Roblox definitions, both accept `sig:Connect(f)`, `sig:Once(f)`, `sig:Wait()`,
  `RBXScriptSignal<A, B>` annotations, `conn.Connected`, `conn:Disconnect()`, `task.delay(n, f)`
  and `RunService:BindToRenderStep(name, priority, f)`.
- **Modules (M10)** pass luau-lsp with a Rojo sourcemap (`--sourcemap=`) under both solvers:
  `require(script.Parent.dice)`, `require(game:GetService("ReplicatedStorage").Shared.dice)`
  through a service local, types written through the module (`dice.Dice`, also inside an
  intersection), and `C.__fields(fields: any, …): (any) -> ()` filling a `local fields: any = {}`
  that `(setmetatable(fields, C) :: any) :: C` then attaches. Without the sourcemap, luau-lsp
  can't resolve instance requires.
- **Results (M11)** pass both solvers, and luau-lsp with the Roblox definitions: `(boolean, T |
  E)` and `(boolean, E?)` results, `local rOk, r = f()`, `return f()` passing both values on,
  `(r :: T)` after the flag, pairs assigned in `if` arms, and
  `local ok: boolean, value: any = pcall(function() return (store:GetAsync(key)) end)`. Passing
  the method itself, `pcall(store.GetAsync, store, key)`, fails the new solver (it counts the
  optional parameters), and keeping the method's second result (`DataStoreKeyInfo`) confuses
  the old one. In a Luau function, a local typed `any` that `type()` or `typeof()` refined can't
  be called under the new solver without a cast at the call (`(item :: any)()`).
- **Lifetimes (M12)** pass both solvers, and luau-lsp with the Roblox definitions: the runtime
  (`Scope.luau`, a metatable object type with `add: <T>(self: Scope, value: T) -> T`); a
  `pcall`'d function typed `(): (number?, ...any)` returning exit codes and values, read as
  `local ok: boolean, exit: any, value: any`, with `return value` (an `any`) where a function's
  result is expected; `type C = Destroyable & { … }` with
  `type Destroyable = { Destroy: (self: any) -> () }`; and `Players:GetPlayerFromCharacter` given
  an `Instance` cast to `any` (the new solver wants a `Model`). Without a sourcemap, luau-lsp
  reports a require of `ReplicatedStorage.Shared.mooncake.Scope` as unknown.
- **Library:** `(math.modf(x))` truncates towards zero; `string.split` exists; `table.remove(t, i)`
  raises an error past `#t + 1`; `string.find(s, n, 1, true)` matches plain text.
- **Tool exit codes:** `luau-analyze` and `luau-lsp analyze` exit 1 on type errors. Lint warnings
  such as `LocalUnused` are printed but leave the exit code at 0, so the harness treats exit 0 as a
  pass. `luau` exits 1 on a runtime error. luau-lsp prints `[INFO]` lines and needs no sourcemap.

## Conventions

- **Rust.** Edition 2024, no `unsafe`. The compiler must never panic on bad input: every user error
  becomes a `Diagnostic`, and every phase recovers and continues.
- **Error types.** Anything that implements `std::error::Error` derives it with `thiserror`.
- **Diagnostic codes.** A new code goes in its phase crate's `src/codes.rs` (`diagnostic_codes!`),
  with `codes/<CODE>.md`: a `# Title`, an explanation, an example tagged `error(<CODE>)` and,
  where possible, a corrected one. Add a case under `tests/cases` that produces it. Lexer codes are
  `E00xx`, parser `E01xx`, name resolution `E02xx`, type checking `E03xx`, `when` and `is`
  `E04xx`, classes and impl blocks `E05xx`; warnings use `W` with the same numbers. Type checking codes live in `mooncake_sema`
  with the resolution ones.
  - Explanations are user-facing (`mooncake explain`): no DESIGN.md references such as `§3.5` or
    `Q35`.
  - Examples compile as scripts with the prelude in scope, so top-level statements and prelude
    names (`print`, `math`) are fine; tag a block `module` or `decl` for the other file kinds. Keep
    them self-contained: declare every other name they use. An error example must produce only its
    codes, so pick one without cascades.
- **Parser loops.** Every loop in the grammar must consume a token or exit on each iteration.
  `Parser::recover` returns whether it skipped anything; when it didn't, the current token is a sync
  point and the loop must break or consume it. The parser's stuck guard turns a violation into a
  panic, which the randomized test catches.
- **Error recovery quality.** Aim for one diagnostic per mistake. Review the `diagnostics`
  snapshots of error cases for cascades, and prefer recovering in place over skipping.
- **Generated Luau.** Starts with `--!strict` and a "generated by mooncake" header, and is indented
  with tabs.
- **Commits.** Use Conventional Commits (`feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `chore:`)
  on `main`. Commit or push only when the user asks.
- **Prose (docs, comments, commit messages).**
  - No em dashes.
  - No sentences that restate the obvious.
  - Don't describe behaviour as working until it's implemented and verified.
