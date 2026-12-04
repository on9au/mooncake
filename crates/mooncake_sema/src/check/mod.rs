//! Type checking (DESIGN.md §3.3, M4).
//!
//! [`check`] gives every expression and local of every body a type, resolves calls (to a
//! function, a built-in method or a constructor) and records how each `for` loop iterates, so
//! lowering needs no type logic of its own.
//!
//! `await`, `?` and engine types belong to later milestones. Expressions that use them get type
//! `{error}` without a diagnostic, so the rest of the body is still checked; lowering rejects them.

mod body;
mod call;
mod classes;
mod control;
mod effects;
mod engine;
mod flow;
mod lambda;
mod lifetimes;
mod members;
mod nullable;
mod result;
mod type_test;

use mooncake_span::{Diagnostic, FileId, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::builtin::Builtin;
use crate::codes::{
    NO_VALUE, NOT_A_TYPE, NULLABLE_ELEMENT, RESULT_ERROR_TYPE, RESULT_POSITION,
    WRONG_TYPE_ARG_COUNT,
};
use crate::hierarchy::{ClassRepr, Hierarchy};
use crate::hir::{
    BodyId, BodyOwner, BodyRoot, ClassModifier, DefId, DefKind, ExprId, FileRole, Hir, LocalId,
    StmtId, TypeRef,
};
use crate::ty::{TyCtx, TyId, TyKind};

/// The result of type checking.
#[derive(Debug)]
pub struct Checked {
    /// The types and resolutions.
    pub typeck: Typeck,
    /// Type errors and warnings, unordered.
    pub diagnostics: Vec<Diagnostic>,
}

/// Every type and resolution the checker found.
#[derive(Debug)]
pub struct Typeck {
    /// The types.
    pub tcx: TyCtx,
    sigs: FxHashMap<DefId, FnSig>,
    bodies: FxHashMap<BodyId, BodyTypes>,
    class_methods: FxHashMap<DefId, Vec<ClassMethod>>,
    field_tys: FxHashMap<DefId, TyId>,
    ctor_params: FxHashMap<DefId, Vec<TyId>>,
    hierarchy: Hierarchy,
}

impl Typeck {
    /// The signature of a function or extern constructor.
    pub fn sig(&self, def: DefId) -> Option<&FnSig> {
        self.sigs.get(&def)
    }

    /// The types of a body's expressions and locals.
    pub fn body(&self, body: BodyId) -> Option<&BodyTypes> {
        self.bodies.get(&body)
    }

    /// The declared type of a field.
    pub fn field_ty(&self, field: DefId) -> Option<TyId> {
        self.field_tys.get(&field).copied()
    }

    /// The types of a user class's constructor parameters.
    pub fn ctor_params(&self, class: DefId) -> &[TyId] {
        self.ctor_params.get(&class).map_or(&[], Vec::as_slice)
    }

    /// The methods of a user class, inherited ones included, sorted by name.
    pub fn methods(&self, class: DefId) -> &[ClassMethod] {
        self.class_methods.get(&class).map_or(&[], Vec::as_slice)
    }

    /// The user class hierarchy.
    pub fn hierarchy(&self) -> &Hierarchy {
        &self.hierarchy
    }

    /// Whether a class's table holds the closed-world switch for one of its methods: the class
    /// is tagged, introduced the method and lets subclasses override it (§4.7).
    pub fn has_switch(&self, class: DefId, method: &str) -> bool {
        self.hierarchy.repr(class) == ClassRepr::Tagged
            && self
                .methods(class)
                .iter()
                .any(|m| m.name == method && m.introducer == class && m.overridable)
    }
}

/// A function's parameter and result types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnSig {
    /// The parameter types, not counting `self`.
    pub params: Vec<TyId>,
    /// How many leading parameters need an argument: the others have defaults (extern only)
    /// or are variadic.
    pub required: usize,
    /// Whether the last parameter is variadic.
    pub variadic: bool,
    /// The result type, `Unit` when none is written.
    pub ret: TyId,
}

/// The types and resolutions inside one body.
#[derive(Debug, Clone)]
pub struct BodyTypes {
    expr_tys: Vec<TyId>,
    local_tys: Vec<TyId>,
    calls: FxHashMap<ExprId, CallRes>,
    loops: FxHashMap<StmtId, LoopKind>,
    exhaustive: FxHashSet<ExprId>,
    unreachable: FxHashSet<ExprId>,
    casts: FxHashMap<ExprId, TyId>,
    fields: FxHashMap<ExprId, DefId>,
    upcasts: FxHashSet<ExprId>,
    non_null_members: FxHashSet<ExprId>,
    type_tests: FxHashMap<TestSite, TypeTest>,
    member_refs: FxHashMap<Span, DefId>,
    tries: FxHashMap<ExprId, Try>,
    result_maps: FxHashMap<ExprId, ResultMap>,
    throws: FxHashMap<ExprId, DefId>,
    owns: FxHashMap<ExprId, ScopeRef>,
    stmt_scopes: FxHashMap<StmtId, ScopeRef>,
}

impl BodyTypes {
    /// The runtime test of a valid `is` test or `specialize` arm.
    pub fn type_test(&self, site: TestSite) -> Option<&TypeTest> {
        self.type_tests.get(&site)
    }

    /// The type of an expression.
    ///
    /// # Panics
    ///
    /// Panics if `expr` belongs to another body.
    pub fn expr(&self, expr: ExprId) -> TyId {
        self.expr_tys[expr.index()]
    }

    /// The type of a local.
    ///
    /// # Panics
    ///
    /// Panics if `local` belongs to another body.
    pub fn local(&self, local: LocalId) -> TyId {
        self.local_tys[local.index()]
    }

    /// What a call expression calls, when it type-checked.
    pub fn call(&self, call: ExprId) -> Option<CallRes> {
        self.calls.get(&call).copied()
    }

    /// How a `for` statement iterates, when it type-checked.
    pub fn loop_kind(&self, stmt: StmtId) -> Option<LoopKind> {
        self.loops.get(&stmt).copied()
    }

    /// Whether a `when` without an `else` arm covers every case anyway, so its last arm can
    /// run without testing its condition.
    pub fn is_exhaustive(&self, when: ExprId) -> bool {
        self.exhaustive.contains(&when)
    }

    /// The field a member access reads, when it's a field of a user class.
    pub fn field(&self, expr: ExprId) -> Option<DefId> {
        self.fields.get(&expr).copied()
    }

    /// Whether a collection must be cast to `any` where it's passed as a collection of a
    /// supertype, because Luau's tables are invariant (§3.2).
    pub fn is_upcast(&self, expr: ExprId) -> bool {
        self.upcasts.contains(&expr)
    }

    /// Whether `a?.f` reads a field that can't be nil, so it's nil exactly when `a` is.
    pub fn is_non_null_member(&self, expr: ExprId) -> bool {
        self.non_null_members.contains(&expr)
    }

    /// The type a read of a local must be cast to in Luau, because Luau's refinement doesn't see
    /// the smart cast that narrowed it there (§4.3).
    pub fn cast(&self, expr: ExprId) -> Option<TyId> {
        self.casts.get(&expr).copied()
    }

    /// The definition each member name (`name` in `x.name`, `C.name` or `super.name`) refers
    /// to, by the name's span: a field, property, method or associated function. Names that
    /// didn't resolve are missing.
    pub fn member_refs(&self) -> impl Iterator<Item = (Span, DefId)> + '_ {
        self.member_refs.iter().map(|(&span, &def)| (span, def))
    }

    /// Whether the `when` arm with this body can never run, because earlier arms cover it.
    pub fn is_unreachable_arm(&self, arm_body: ExprId) -> bool {
        self.unreachable.contains(&arm_body)
    }

    /// What a valid `x?` propagates, by the `?` expression.
    pub fn try_kind(&self, expr: ExprId) -> Option<Try> {
        self.tries.get(&expr).copied()
    }

    /// For a call of an engine member that throws (`@throws(E)`), the `E.fromMessage` function
    /// that turns its error message into an error.
    pub fn throws(&self, call: ExprId) -> Option<DefId> {
        self.throws.get(&call).copied()
    }

    /// How `r?.f` or `r?.m()` on a `Result` maps its value, by the access or call (§3.9).
    pub fn result_map(&self, expr: ExprId) -> Option<ResultMap> {
        self.result_maps.get(&expr).copied()
    }

    /// The scope an `own` expression registers on, when it has one (§3.14).
    pub fn own_scope(&self, expr: ExprId) -> Option<ScopeRef> {
        self.owns.get(&expr).copied()
    }

    /// The scope an `on` or `defer` statement registers on, when it has one.
    pub fn stmt_scope(&self, stmt: StmtId) -> Option<ScopeRef> {
        self.stmt_scopes.get(&stmt).copied()
    }
}

/// The scope an `own`, `on` or `defer` registers on (§3.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeRef {
    /// The scope of this `scope { … }` or `scope(until: e) { … }` statement.
    Block(StmtId),
    /// The object's scope, in a method or the constructor of a scoped class.
    Object,
    /// No scope: an `on` in a script's top-level code, connected for the script's lifetime.
    Script,
}

/// What `x?` propagates (§3.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Try {
    /// `nil`, from a function whose result is nullable.
    Nil,
    /// A `Result`'s error, wrapped in this class's `@from` constructor when it converts.
    Err {
        /// The variant whose constructor converts the error.
        wrap: Option<DefId>,
    },
}

/// How `r?.f` or `r?.m()` maps a `Result`'s value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResultMap {
    /// The access gives the new value: `Ok(v.f)`.
    Value,
    /// The call gives a `Result` itself, whose outcome becomes the outcome.
    Flatten,
}

/// Where a type test is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestSite {
    /// `x is T` or `x !is T`.
    Is(ExprId),
    /// An `is T` or `!is T` condition of a `when` arm, by the arm's body and the condition's
    /// position in the arm.
    WhenArm {
        /// The arm's body.
        body: ExprId,
        /// The condition's position.
        cond: usize,
    },
    /// The `is T` arm of a `specialize` with this body.
    Specialize(ExprId),
}

/// What a valid type test checks at run time (§3.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeTest {
    /// The concrete classes whose objects pass: the target's leaves. Their representation
    /// decides how the test is written. For `is Ok` and `is Err`, that class alone.
    pub classes: Vec<DefId>,
    /// Whether the tested value may be nil where it's tested.
    pub nullable: bool,
    /// What kind of value is tested.
    pub kind: TestKind,
}

/// What a type test tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestKind {
    /// Objects of classes.
    Class,
    /// A `Result` that's `Ok`.
    Ok,
    /// A `Result` that's an `Err`.
    Err,
    /// An `Unknown` value of a built-in type.
    Value(ValueTest),
}

/// The built-in types an `Unknown` value can be tested for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ValueTest {
    Int,
    Number,
    String,
    Bool,
    /// `Array<Unknown>`: a table whose first key, if any, is 1.
    Array,
    /// `Map<String, Unknown>`: a table without a first element.
    Map,
}

/// What a call expression calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallRes {
    /// A user or extern function.
    Fn(DefId),
    /// A method of a built-in type; the receiver is the callee's base.
    Builtin(Builtin),
    /// `MutMap()`.
    NewMap,
    /// A method of a user class or interface; the receiver is the callee's base, or `self` for
    /// `super.m()`.
    Method(Dispatch),
    /// Constructing a user class: `Point(1, 2)`.
    New(DefId),
    /// A method of an engine object, called through its metatable: `x:M(…)`. The receiver is the
    /// callee's base.
    Engine(DefId),
    /// Creating an engine instance: `Instance.new("Part")`.
    Create(DefId),
    /// Constructing a data type: `Vector3.new(…)`.
    Construct(DefId),
    /// A typed lookup (§4.8), with the class its type argument names. The receiver is the
    /// callee's base.
    Intrinsic(Intrinsic, DefId),
    /// A function value: a lambda, a named function used as a value, or a field holding one.
    /// The callee is evaluated and called with the arguments.
    Value,
    /// `Ok(value)` or `Ok()`.
    Ok,
    /// `Err(error)`.
    Err,
    /// `Scope()`, a scope that ends when it's destroyed (§3.14).
    NewScope,
    /// `Scope.until(instance)`, a scope that also ends when the instance is destroyed.
    ScopeUntil,
}

/// The typed lookups on engine instances (§4.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Intrinsic {
    /// `inst.findChild::<T>(name)`.
    FindChild,
    /// `inst.firstChildOf::<T>()`.
    FirstChildOf,
    /// `inst.firstAncestorOf::<T>()`.
    FirstAncestorOf,
    /// `inst.childrenOf::<T>()`.
    ChildrenOf,
    /// `inst.descendantsOf::<T>()`.
    DescendantsOf,
    /// `await inst.waitForChild::<T>(name)`.
    WaitForChild,
}

impl Intrinsic {
    /// The intrinsic a declaration-file method marked `@intrinsic` stands for, by its name.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "findChild" => Self::FindChild,
            "firstChildOf" => Self::FirstChildOf,
            "firstAncestorOf" => Self::FirstAncestorOf,
            "childrenOf" => Self::ChildrenOf,
            "descendantsOf" => Self::DescendantsOf,
            "waitForChild" => Self::WaitForChild,
            _ => return None,
        })
    }
}

/// Where a file's code runs (§3.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    /// On the server: `.server.mc` scripts and modules mapped to `server`.
    Server,
    /// On the client: `.client.mc` scripts and modules mapped to `client`.
    Client,
    /// On both: every other module.
    Shared,
}

impl Context {
    /// The name `@context(…)` uses.
    pub fn name(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Client => "client",
            Self::Shared => "shared",
        }
    }
}

/// How a method call reaches its implementation (§4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dispatch {
    /// The implementation is known: `Owner.m(x, …)`, where the owner is the class whose
    /// implementation runs.
    Static(DefId),
    /// Through the object's metatable: `x:m(…)`.
    Dynamic,
    /// Through the closed-world switch generated for a tagged hierarchy (§4.7), which lives in
    /// the table of the class that introduced the method: `Introducer.m(x, …)`.
    Switch(DefId),
}

/// A method as a class sees it, for lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMethod {
    /// The name.
    pub name: String,
    /// The class whose implementation the class uses, `None` while it's abstract.
    pub owner: Option<DefId>,
    /// The class or interface that introduced it.
    pub introducer: DefId,
    /// Whether subclasses may override it.
    pub overridable: bool,
}

/// How a `for` loop iterates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoopKind {
    /// `for i in a..b` or `a..=b`.
    Range,
    /// `for x in xs` over an array.
    Array,
    /// `for (i, x) in xs.enumerate()`.
    Enumerate,
    /// `for (k, v) in map`.
    Map,
}

/// Type-checks every body in `hir`.
pub fn check(hir: &Hir, module_contexts: &[(FileId, Context)]) -> Checked {
    let contexts = hir
        .files()
        .iter()
        .map(|file| {
            let context = match file.role {
                FileRole::ServerScript => Context::Server,
                FileRole::ClientScript => Context::Client,
                FileRole::Module | FileRole::Declaration => module_contexts
                    .iter()
                    .find(|(id, _)| *id == file.file)
                    .map_or(Context::Shared, |&(_, context)| context),
            };
            (file.file, context)
        })
        .collect();
    let mut checker = Checker {
        hir,
        tcx: TyCtx::new(),
        diagnostics: Vec::new(),
        sigs: FxHashMap::default(),
        bodies: FxHashMap::default(),
        classes: FxHashMap::default(),
        interfaces: FxHashMap::default(),
        hierarchy: Hierarchy::new(hir),
        contexts,
        yields: FxHashSet::default(),
    };
    checker.validate_annotations();
    checker.collect_sigs();
    checker.collect_members();
    checker.check_from_attrs();
    checker.collect_yields();
    // Scripts first: their constant `let`s are read by the items (Q63).
    for file in hir.files() {
        if let Some(script) = file.script {
            checker.check_body(script);
        }
    }
    for (_, entry) in hir.new_defs() {
        match &entry.kind {
            DefKind::Fn(f) => {
                if let Some(body) = f.body {
                    checker.check_body(body);
                }
            }
            DefKind::Class(class) => {
                if let Some(body) = class.ctor {
                    checker.check_body(body);
                }
            }
            _ => {}
        }
    }
    Checked {
        typeck: Typeck {
            class_methods: checker.class_method_lists(),
            field_tys: checker.field_types(),
            ctor_params: checker.ctor_param_types(),
            hierarchy: checker.hierarchy,
            tcx: checker.tcx,
            sigs: checker.sigs,
            bodies: checker.bodies,
        },
        diagnostics: checker.diagnostics,
    }
}

/// Where a type annotation is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TyPos {
    /// A function's result, where `Unit` and `Result` are allowed.
    Return,
    /// A `let` local, where `Result` is allowed (Q29).
    Local,
    /// Anywhere else a value is stored or passed.
    Value,
}

struct Checker<'h> {
    hir: &'h Hir,
    tcx: TyCtx,
    diagnostics: Vec<Diagnostic>,
    sigs: FxHashMap<DefId, FnSig>,
    bodies: FxHashMap<BodyId, BodyTypes>,
    /// The members of each user class.
    classes: FxHashMap<DefId, classes::Members>,
    /// The methods of each interface by name, its super-interfaces' included.
    interfaces: FxHashMap<DefId, FxHashMap<String, DefId>>,
    /// The user class hierarchy.
    hierarchy: Hierarchy,
    /// Where each file runs.
    contexts: FxHashMap<FileId, Context>,
    /// The functions and methods that yield: declared `yields` or `@yields`, or private ones
    /// whose body awaits (§3.11).
    yields: FxHashSet<DefId>,
}

impl Checker<'_> {
    fn error(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    fn show(&self, ty: TyId) -> String {
        self.tcx.display(self.hir, ty)
    }

    // ---- annotations ----------------------------------------------------------------------

    /// Converts an annotation to a type. Problems are reported by [`Self::validate_ty`].
    fn lower_ty(&mut self, ty: &TypeRef) -> TyId {
        match ty {
            TypeRef::Error { .. } => self.tcx.error,
            TypeRef::Spread { def, .. } => self.tcx.intern(TyKind::Param(*def)),
            TypeRef::Fn {
                params,
                ret,
                yields,
                ..
            } => {
                let params = params.iter().map(|param| self.lower_ty(param)).collect();
                let ret = match ret {
                    Some(ret) => self.lower_ty(ret),
                    None => self.tcx.unit,
                };
                self.tcx.intern(TyKind::Fn {
                    params,
                    ret,
                    yields: *yields,
                })
            }
            TypeRef::Nullable { inner, .. } => {
                let inner = self.lower_ty(inner);
                self.tcx.nullable(inner)
            }
            TypeRef::Path { def, args, .. } => {
                let lang = self.hir.lang;
                let is = |item: Option<DefId>| item == Some(*def);
                let arg = |index: usize, this: &mut Self| match args.get(index) {
                    Some(arg) => this.lower_ty(arg),
                    None => this.tcx.error,
                };
                let kind = if is(lang.int) {
                    TyKind::Int
                } else if is(lang.number) {
                    TyKind::Number
                } else if is(lang.string) {
                    TyKind::String
                } else if is(lang.bool) {
                    TyKind::Bool
                } else if is(lang.unit) {
                    TyKind::Unit
                } else if is(lang.never) {
                    TyKind::Never
                } else if is(lang.unknown) {
                    TyKind::Unknown
                } else if is(lang.array) || is(lang.mut_array) {
                    if args.len() != 1 {
                        return self.tcx.error;
                    }
                    let elem = arg(0, self);
                    if is(lang.array) {
                        TyKind::Array(elem)
                    } else {
                        TyKind::MutArray(elem)
                    }
                } else if is(lang.map) || is(lang.mut_map) {
                    if args.len() != 2 {
                        return self.tcx.error;
                    }
                    let key = arg(0, self);
                    let value = arg(1, self);
                    if is(lang.map) {
                        TyKind::Map(key, value)
                    } else {
                        TyKind::MutMap(key, value)
                    }
                } else if is(lang.result) {
                    if args.len() != 2 {
                        return self.tcx.error;
                    }
                    let ok = arg(0, self);
                    let err = arg(1, self);
                    TyKind::Result { ok, err }
                } else if is(lang.ok) || is(lang.err) {
                    // Only `is` tests name them, and those look at the definition.
                    return self.tcx.error;
                } else {
                    match &self.hir.def(*def).kind {
                        DefKind::TypeParam { .. } => TyKind::Param(*def),
                        DefKind::Class(_) | DefKind::Interface(_) => {
                            let count = self.type_param_count(*def);
                            let args: Vec<TyId> =
                                args.iter().map(|arg| self.lower_ty(arg)).collect();
                            if self.has_pack(*def) {
                                // The arguments from the pack's position on are the pack's.
                                if args.len() + 1 < count {
                                    return self.tcx.error;
                                }
                                let (fixed, rest) = args.split_at(count - 1);
                                let pack = self.tcx.intern(TyKind::Pack(rest.to_vec()));
                                let args = fixed.iter().copied().chain([pack]).collect();
                                TyKind::Adt { def: *def, args }
                            } else if args.len() == count {
                                TyKind::Adt { def: *def, args }
                            } else {
                                return self.tcx.error;
                            }
                        }
                        _ => return self.tcx.error,
                    }
                };
                self.tcx.intern(kind)
            }
        }
    }

    fn type_param_count(&self, def: DefId) -> usize {
        let lang = self.hir.lang;
        if [lang.array, lang.mut_array].contains(&Some(def)) {
            1
        } else if [lang.map, lang.mut_map].contains(&Some(def)) {
            2
        } else {
            match &self.hir.def(def).kind {
                DefKind::Class(class) => class.type_params.len(),
                _ => 0,
            }
        }
    }

    /// Whether a class's last type parameter is a pack, `..T`.
    fn has_pack(&self, def: DefId) -> bool {
        match &self.hir.def(def).kind {
            DefKind::Class(class) => class.type_params.last().is_some_and(|&param| {
                matches!(self.hir.def(param).kind, DefKind::TypeParam { pack: true })
            }),
            _ => false,
        }
    }

    /// Reports a wrong number of type arguments, nullable collection elements (§3.1) and `Unit`
    /// outside a result type.
    fn validate_ty(&mut self, ty: &TypeRef, pos: TyPos) {
        match ty {
            TypeRef::Error { .. } | TypeRef::Spread { .. } => {}
            TypeRef::Nullable { inner, .. } => self.validate_ty(inner, TyPos::Value),
            TypeRef::Fn { params, ret, .. } => {
                for param in params {
                    self.validate_ty(param, TyPos::Value);
                }
                if let Some(ret) = ret {
                    self.validate_ty(ret, TyPos::Return);
                }
            }
            TypeRef::Path { def, args, span } => {
                let expected = self.type_param_count(*def);
                let name = self.hir.def(*def).name.clone();
                let packed = self.has_pack(*def) && args.len() + 1 >= expected;
                if args.len() != expected && !packed {
                    let message = match (expected, args.len()) {
                        (0, _) => format!("`{name}` takes no type arguments"),
                        (1, 0) => format!("`{name}` needs a type argument"),
                        (_, 0) => format!("`{name}` needs {expected} type arguments"),
                        (1, given) => {
                            format!("`{name}` takes 1 type argument, but {given} were given")
                        }
                        (_, given) => format!(
                            "`{name}` takes {expected} type arguments, but {given} {} given",
                            if given == 1 { "was" } else { "were" }
                        ),
                    };
                    let example = match expected {
                        1 => format!("`{name}<Int>`"),
                        2 => format!("`{name}<String, Int>`"),
                        _ => format!("`{name}`"),
                    };
                    self.error(
                        Diagnostic::error(WRONG_TYPE_ARG_COUNT, *span, message)
                            .with_label(*span, "wrong number of type arguments")
                            .with_help(format!("write it as {example}")),
                    );
                }
                if pos != TyPos::Return && Some(*def) == self.hir.lang.unit {
                    self.error(
                        Diagnostic::error(NO_VALUE, *span, "`Unit` can only be a result type")
                            .with_label(*span, "`Unit` has no values to store or pass")
                            .with_help("leave the type out, or use a type that has values"),
                    );
                }
                let lang = self.hir.lang;
                if [lang.ok, lang.err].contains(&Some(*def)) {
                    let name = &self.hir.def(*def).name;
                    self.error(
                        Diagnostic::error(NOT_A_TYPE, *span, format!("`{name}` isn't a type"))
                            .with_label(*span, "expected a type here")
                            .with_help(format!(
                                "`{name}` only makes results and tests them (`r is {name}`); the \
                                 type is `Result<T, E>`"
                            )),
                    );
                    return;
                }
                if Some(*def) == lang.result {
                    if pos == TyPos::Value {
                        self.error(result_position(*span));
                    }
                    self.validate_result_args(args);
                    return;
                }
                let is_collection =
                    [lang.array, lang.mut_array, lang.map, lang.mut_map].contains(&Some(*def));
                for arg in args {
                    if is_collection && let TypeRef::Nullable { span: arg_span, .. } = arg {
                        let what = if [lang.array, lang.mut_array].contains(&Some(*def)) {
                            "array elements"
                        } else {
                            "map keys and values"
                        };
                        self.error(
                            Diagnostic::error(
                                NULLABLE_ELEMENT,
                                *arg_span,
                                format!("{what} can't be nullable"),
                            )
                            .with_label(*arg_span, "remove the `?`")
                            .with_note(
                                "a `nil` in an array leaves a hole that breaks its length, and a \
                                 map with a `nil` value just doesn't have that key",
                            ),
                        );
                    }
                    self.validate_ty(arg, TyPos::Value);
                }
            }
        }
    }

    /// Checks `T` and `E` of `Result<T, E>`: `T` may be `Unit` but not another `Result`, and `E`
    /// must be a class of a sealed hierarchy (§3.9).
    fn validate_result_args(&mut self, args: &[TypeRef]) {
        let [ok, err] = args else {
            // The count was reported with the other generic types.
            return;
        };
        let lang = self.hir.lang;
        if let TypeRef::Path { def, span, .. } = ok
            && Some(*def) == lang.result
        {
            self.error(
                Diagnostic::error(
                    RESULT_POSITION,
                    *span,
                    "a `Result` can't hold another `Result`",
                )
                .with_label(*span, "nested `Result`")
                .with_help("give the inner error a variant of the outer error type, and use `?`"),
            );
        } else {
            self.validate_ty(ok, TyPos::Return);
        }
        self.validate_ty(err, TyPos::Value);
        let err_ty = self.lower_ty(err);
        if !self.is_error_type(err_ty) {
            let span = err.span();
            let shown = self.show(err_ty);
            self.error(
                Diagnostic::error(
                    RESULT_ERROR_TYPE,
                    span,
                    format!("the error type of a `Result` must be a sealed class, not `{shown}`"),
                )
                .with_label(span, "not a sealed class")
                .with_help(
                    "declare the ways it can fail as a sealed class: `sealed class LoadError;` with \
                     a subclass per case",
                ),
            );
        }
    }

    /// Whether a type can be a `Result`'s error: a class in a sealed hierarchy (§3.9).
    pub(super) fn is_error_type(&self, ty: TyId) -> bool {
        match *self.tcx.kind(ty) {
            TyKind::Error | TyKind::Never => true,
            TyKind::Adt { def, .. } => {
                let mut class = Some(def);
                while let Some(current) = class {
                    match &self.hir.def(current).kind {
                        DefKind::Class(c) if c.modifier == ClassModifier::Sealed => return true,
                        DefKind::Class(c) => class = c.base,
                        _ => return false,
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// Validates every annotation in a signature or declaration.
    fn validate_annotations(&mut self) {
        for (_, def) in self.hir.new_defs() {
            match &def.kind {
                DefKind::Fn(f) => {
                    for param in &f.params {
                        self.validate_ty(&param.ty, TyPos::Value);
                    }
                    if let Some(ret) = &f.ret {
                        self.validate_ty(ret, TyPos::Return);
                    }
                }
                DefKind::Class(class) => {
                    for param in class.ctor_params.iter().filter(|p| p.field.is_none()) {
                        self.validate_ty(&param.ty, TyPos::Value);
                    }
                }
                DefKind::Field(field) => self.validate_ty(&field.ty, TyPos::Value),
                DefKind::Global(global) => self.validate_ty(&global.ty, TyPos::Value),
                DefKind::Constructor(ctor) => {
                    for param in &ctor.params {
                        self.validate_ty(&param.ty, TyPos::Value);
                    }
                }
                DefKind::Operator(op) => {
                    for param in &op.params {
                        self.validate_ty(&param.ty, TyPos::Value);
                    }
                    if let Some(ret) = &op.ret {
                        self.validate_ty(ret, TyPos::Return);
                    }
                }
                DefKind::Interface(_)
                | DefKind::Impl(_)
                | DefKind::Namespace(_)
                | DefKind::TypeParam { .. } => {}
            }
        }
    }

    /// The signatures of the program's own functions. The declaration files' are computed when a
    /// call first needs them, by [`Checker::sig`].
    fn collect_sigs(&mut self) {
        let hir = self.hir;
        for (id, _) in hir.new_defs() {
            self.sig(id);
        }
    }

    /// The signature of a function, constructor or operator, computed once.
    pub(super) fn sig(&mut self, def: DefId) -> Option<FnSig> {
        if let Some(sig) = self.sigs.get(&def) {
            return Some(sig.clone());
        }
        let hir = self.hir;
        let (params, ret) = match &hir.def(def).kind {
            DefKind::Fn(f) => (&f.params, f.ret.as_ref()),
            DefKind::Constructor(ctor) => (&ctor.params, None),
            DefKind::Operator(op) => (&op.params, op.ret.as_ref()),
            _ => return None,
        };
        let variadic = params.last().is_some_and(|p| p.variadic);
        let required = params
            .iter()
            .filter(|p| !p.variadic && p.default.is_none())
            .count();
        let params = params.iter().map(|p| self.lower_ty(&p.ty)).collect();
        let ret = match ret {
            Some(ret) => self.lower_ty(ret),
            None => self.tcx.unit,
        };
        let sig = FnSig {
            params,
            required,
            variadic,
            ret,
        };
        self.sigs.insert(def, sig.clone());
        Some(sig)
    }

    // ---- bodies ---------------------------------------------------------------------------

    fn check_body(&mut self, id: BodyId) {
        let hir = self.hir;
        let body = hir.body(id);
        let sig = match body.owner {
            BodyOwner::Fn(def) => self.sig(def),
            _ => None,
        };
        // `self` is the class of the method's impl block, or the constructed class.
        let self_class = match body.owner {
            BodyOwner::Fn(def) => {
                hir.def(def)
                    .parent
                    .and_then(|parent| match &hir.def(parent).kind {
                        DefKind::Impl(imp) => imp.target,
                        _ => None,
                    })
            }
            BodyOwner::Ctor(class) => Some(class),
            BodyOwner::Script(_) => None,
        };
        let self_ty = self_class.map(|def| {
            self.tcx.intern(TyKind::Adt {
                def,
                args: Vec::new(),
            })
        });
        // A scoped class's methods and constructor register on the object's scope, and a
        // script's top level may connect with `on` for the script's lifetime (§3.14).
        let object_scope = self_class
            .is_some_and(|class| matches!(&hir.def(class).kind, DefKind::Class(c) if c.scoped))
            && match body.owner {
                BodyOwner::Fn(def) => matches!(&hir.def(def).kind, DefKind::Fn(f) if f.is_method()),
                BodyOwner::Ctor(_) => true,
                BodyOwner::Script(_) => false,
            };
        let mut cx = body::BodyChecker::new(self, body);
        cx.self_ty = self_ty;
        let base_scope = if object_scope {
            Some(ScopeRef::Object)
        } else if matches!(body.owner, BodyOwner::Script(_)) {
            Some(ScopeRef::Script)
        } else {
            None
        };
        if let Some(scope) = base_scope {
            cx.scopes.push(lifetimes::ScopeFrame {
                scope,
                ends_with_block: false,
                lambdas: 0,
            });
        }
        let file = match body.owner {
            BodyOwner::Fn(def) | BodyOwner::Ctor(def) => hir.def(def).span.file(),
            BodyOwner::Script(file) => file,
        };
        cx.context = cx
            .cx
            .contexts
            .get(&file)
            .copied()
            .unwrap_or(Context::Shared);
        match body.owner {
            BodyOwner::Fn(def) => {
                if let Some(sig) = sig {
                    for (&local, &ty) in body.params.iter().zip(&sig.params) {
                        cx.set_local(local, ty);
                    }
                    cx.ret = sig.ret;
                }
                cx.fn_name = Some(hir.def(def).name.clone());
                if let BodyRoot::Block(root) = body.root {
                    cx.fn_body(root);
                }
            }
            BodyOwner::Ctor(class) => {
                if let DefKind::Class(class) = &hir.def(class).kind {
                    for (&local, param) in body.params.iter().zip(&class.ctor_params) {
                        let ty = cx.cx.lower_ty(&param.ty);
                        cx.set_local(local, ty);
                    }
                }
                if let BodyRoot::Ctor(ctor) = &body.root {
                    cx.ctor_body(ctor);
                }
            }
            BodyOwner::Script(_) => {
                if let BodyRoot::Block(root) = body.root {
                    cx.fn_body(root);
                }
            }
        }
        let uses = cx.value_uses();
        cx.check_result_uses(&uses);
        cx.check_resource_uses(&uses);
        let types = cx.finish();
        self.bodies.insert(id, types);
    }
}

/// A span covering the last byte of `span`, such as a block's closing `}`.
fn end_of(span: Span) -> Span {
    Span::new(
        span.file(),
        span.end().saturating_sub(1).max(span.start())..span.end(),
    )
}

/// A rendered type with its indefinite article, as in "an `Int`" or "a `String`".
struct A<'s>(&'s str);

impl std::fmt::Display for A<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let vowel = self
            .0
            .starts_with(|c: char| "AEIOU".contains(c.to_ascii_uppercase()))
            && !self.0.starts_with("Unit");
        write!(f, "{} `{}`", if vowel { "an" } else { "a" }, self.0)
    }
}

impl Checker<'_> {
    /// Each class's methods for lowering, sorted by name.
    fn class_method_lists(&self) -> FxHashMap<DefId, Vec<ClassMethod>> {
        self.classes
            .iter()
            .map(|(&class, members)| {
                let mut methods: Vec<ClassMethod> = members
                    .methods
                    .iter()
                    .map(|(name, m)| ClassMethod {
                        name: name.clone(),
                        owner: m.owner,
                        introducer: m.introducer,
                        overridable: m.overridable,
                    })
                    .collect();
                methods.sort_by(|a, b| a.name.cmp(&b.name));
                (class, methods)
            })
            .collect()
    }
}

impl Checker<'_> {
    fn field_types(&mut self) -> FxHashMap<DefId, TyId> {
        let fields: Vec<(DefId, TypeRef)> = self
            .hir
            .new_defs()
            .filter_map(|(id, def)| match &def.kind {
                DefKind::Field(f) => Some((id, f.ty.clone())),
                _ => None,
            })
            .collect();
        fields
            .into_iter()
            .map(|(id, ty)| (id, self.lower_ty(&ty)))
            .collect()
    }

    fn ctor_param_types(&mut self) -> FxHashMap<DefId, Vec<TyId>> {
        let classes: Vec<(DefId, Vec<TypeRef>)> = self
            .hir
            .new_defs()
            .filter_map(|(id, def)| match &def.kind {
                DefKind::Class(c) => {
                    Some((id, c.ctor_params.iter().map(|p| p.ty.clone()).collect()))
                }
                _ => None,
            })
            .collect();
        classes
            .into_iter()
            .map(|(id, params)| (id, params.iter().map(|ty| self.lower_ty(ty)).collect()))
            .collect()
    }
}

/// The error for a `Result` where values are stored or passed (Q29).
pub(super) fn result_position(span: Span) -> Diagnostic {
    Diagnostic::error(
        RESULT_POSITION,
        span,
        "a `Result` can only be returned, held in a local or checked",
    )
    .with_label(span, "a `Result` can't be stored or passed here")
    .with_help(
        "check it where it's made: use `?`, `when r { is Ok => …, is Err => … }`, or `r.ok()` to \
         keep the value",
    )
}
