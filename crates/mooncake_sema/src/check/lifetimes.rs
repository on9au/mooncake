//! Lifetimes (§3.14, M12): `own`, `on`, `defer`, `scope` blocks, and the rule that every
//! resource has an owner.
//!
//! A resource is a `Connection` or a `Destroyable`. `own`, `on` and `defer` register on the current
//! scope: the innermost `scope` block, or the object's scope in a scoped class. The checker
//! records which one for lowering. A script's top level has no scope, but `on` may connect there
//! for the script's lifetime.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use super::body::{BodyChecker, Expect};
use super::members::Access;
use super::result::{Use, resolve_use};
use super::{A, CallRes, Checker, ScopeRef};
use crate::builtin::Builtin;
use crate::codes::{
    NO_SCOPE, NO_SUCH_MEMBER, NOT_AN_EVENT, NOT_OWNABLE, SCOPE_IN_LAMBDA, UNOWNED_RESOURCE,
};
use crate::hir::{BodyOwner, DefKind, ExprId, ExprKind, Node, Res, StmtId, StmtKind};
use crate::ty::{TyId, TyKind, is_nominal_subtype};

/// A scope that `own`, `on` and `defer` can register on, while its code is checked.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScopeFrame {
    /// Where registrations go.
    pub(super) scope: ScopeRef,
    /// Whether the scope ends with its block, `scope { … }`, which lambdas can't register on.
    pub(super) ends_with_block: bool,
    /// How many lambdas enclosed the scope where it began.
    pub(super) lambdas: usize,
}

/// What registers on a scope, for messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Registration {
    Own,
    On,
    Defer,
}

impl Registration {
    fn keyword(self) -> &'static str {
        match self {
            Registration::Own => "own",
            Registration::On => "on",
            Registration::Defer => "defer",
        }
    }
}

impl Checker<'_> {
    /// Whether values of `ty` hold resources that something must clean up: a `Connection`, or a
    /// `Destroyable`, nil or not.
    pub(super) fn is_resource(&self, ty: TyId) -> bool {
        let TyKind::Adt { def, .. } = self.tcx.kind(self.tcx.non_null(ty)) else {
            return false;
        };
        let lang = &self.hir.lang;
        Some(*def) == lang.connection
            || lang
                .destroyable
                .is_some_and(|d| is_nominal_subtype(self.hir, *def, d))
    }

    /// Whether a scope can clean up values of `ty`: a resource or an `Instance`, not nil.
    pub(super) fn is_cleanable(&self, ty: TyId) -> bool {
        if self.tcx.is_nullable(ty) {
            return false;
        }
        let is_instance = match self.tcx.kind(ty) {
            TyKind::Adt { def, .. } => self
                .hir
                .lang
                .instance
                .is_some_and(|instance| is_nominal_subtype(self.hir, *def, instance)),
            _ => false,
        };
        is_instance || self.is_resource(ty)
    }

    /// The type `Instance`, which `until` takes.
    pub(super) fn instance_ty(&mut self) -> Option<TyId> {
        let def = self.hir.lang.instance?;
        Some(self.tcx.intern(TyKind::Adt {
            def,
            args: Vec::new(),
        }))
    }
}

impl BodyChecker<'_, '_> {
    // ---- scopes ---------------------------------------------------------------------------

    /// `own e`: `e` with its type, registered on the current scope.
    pub(super) fn own_expr(&mut self, id: ExprId, inner: ExprId, expect: Expect) -> TyId {
        let ty = self.expr(inner, expect);
        if !self.is_error(ty) && !self.cx.is_cleanable(ty) {
            let span = self.span(inner);
            self.error(not_ownable(
                span,
                &self.show(ty),
                self.cx.tcx.is_nullable(ty),
            ));
        }
        let span = self.span(id);
        if let Some(scope) = self.register(Registration::Own, span) {
            self.types.owns.insert(id, scope);
        }
        ty
    }

    /// `scope { … }` or `scope(until: e) { … }`. Returns whether the block never finishes.
    pub(super) fn scope_stmt(&mut self, stmt: StmtId, until: Option<ExprId>, body: ExprId) -> bool {
        if let Some(until) = until {
            self.until(until);
        }
        self.scopes.push(ScopeFrame {
            scope: ScopeRef::Block(stmt),
            ends_with_block: until.is_none(),
            lambdas: self.lambdas.len(),
        });
        // A `scope` block runs in a function of its own in Luau, which sees neither the
        // refinements around it nor, afterwards, the ones inside it.
        let before = self.facts.clone();
        self.facts.hide_all();
        let ty = self.expr(body, Expect::Discard);
        self.facts.reveal_unchanged(&before);
        self.scopes.pop();
        self.is_never(ty)
    }

    /// The `e` of `until: e`, an instance.
    pub(super) fn until(&mut self, until: ExprId) {
        match self.cx.instance_ty() {
            Some(instance) => {
                self.expr(until, Expect::Has(instance));
            }
            None => {
                self.expr(until, Expect::Infer);
            }
        }
    }

    /// `on signal |params| { … }`: the listener is checked against the event's parameters.
    pub(super) fn on_stmt(&mut self, stmt: StmtId, signal: ExprId, listener: ExprId) {
        let signal_ty = self.expr(signal, Expect::Infer);
        let params = match self.kind(signal_ty) {
            TyKind::Adt { def, args } if Some(*def) == self.cx.hir.lang.signal => {
                match args.first().map(|&arg| self.kind(arg)) {
                    Some(TyKind::Pack(types)) => Some(types.clone()),
                    _ => Some(Vec::new()),
                }
            }
            _ => None,
        };
        let expect = match params {
            Some(params) => {
                let unit = self.cx.tcx.unit;
                Expect::Has(self.cx.tcx.intern(TyKind::Fn {
                    params,
                    ret: unit,
                    yields: true,
                }))
            }
            None => {
                if !self.is_error(signal_ty) {
                    let span = self.span(signal);
                    let shown = self.show(signal_ty);
                    let nullable = self.cx.tcx.is_nullable(signal_ty);
                    let mut diagnostic = Diagnostic::error(
                        NOT_AN_EVENT,
                        span,
                        format!("`on` needs an event, but this is {}", A(&shown)),
                    )
                    .with_label(span, "not a `Signal`");
                    diagnostic = if nullable {
                        diagnostic.with_help("check for nil first; `on` can't skip a missing event")
                    } else {
                        diagnostic.with_help("connect to an engine event such as `part.Touched`")
                    };
                    self.error(diagnostic);
                }
                Expect::Infer
            }
        };
        self.expr(listener, expect);
        let span = self.body.stmt(stmt).span;
        if let Some(scope) = self.register(Registration::On, span) {
            self.types.stmt_scopes.insert(stmt, scope);
        }
    }

    /// `defer { … }`: the block runs, without waiting, when the scope ends.
    pub(super) fn defer_stmt(&mut self, stmt: StmtId, lambda: ExprId) {
        let unit = self.cx.tcx.unit;
        let cleanup = self.cx.tcx.intern(TyKind::Fn {
            params: Vec::new(),
            ret: unit,
            yields: false,
        });
        self.expr(lambda, Expect::Has(cleanup));
        let span = self.body.stmt(stmt).span;
        if let Some(scope) = self.register(Registration::Defer, span) {
            self.types.stmt_scopes.insert(stmt, scope);
        }
    }

    /// The scope `own`, `on` or `defer` at `span` registers on, after reporting one it can't.
    fn register(&mut self, what: Registration, span: Span) -> Option<ScopeRef> {
        let keyword = what.keyword();
        let Some(frame) = self.scopes.last().copied() else {
            self.error(no_scope(keyword, span));
            return None;
        };
        let in_lambda = frame.lambdas < self.lambdas.len();
        match frame.scope {
            ScopeRef::Script if what == Registration::On && !in_lambda => Some(ScopeRef::Script),
            ScopeRef::Script => {
                let mut diagnostic = no_scope(keyword, span);
                if what == Registration::On {
                    diagnostic = diagnostic.with_note(
                        "`on` connects for the script's lifetime only in the script's own \
                         top-level code, not inside a listener",
                    );
                }
                self.error(diagnostic);
                None
            }
            ScopeRef::Block(_) if frame.ends_with_block && in_lambda => {
                self.error(
                    Diagnostic::error(
                        SCOPE_IN_LAMBDA,
                        span,
                        format!("`{keyword}` in a lambda can't register on a `scope` block"),
                    )
                    .with_label(span, "the lambda may run after the block has ended")
                    .with_help(
                        "give the lambda a `scope { … }` of its own, or use a scope that outlives \
                         the block: `scope(until: …)`, a scoped class or a `Scope`",
                    ),
                );
                None
            }
            scope => Some(scope),
        }
    }

    // ---- the `Scope` class ----------------------------------------------------------------

    /// The type `Scope`.
    fn scope_ty(&mut self) -> TyId {
        match self.cx.hir.lang.scope {
            Some(def) => self.cx.tcx.intern(TyKind::Adt {
                def,
                args: Vec::new(),
            }),
            None => self.cx.tcx.error,
        }
    }

    /// `Scope()`.
    pub(super) fn new_scope(&mut self, id: ExprId, args: &[ExprId], span: Span) -> TyId {
        self.check_args("Scope", &[], 0, false, args, span);
        self.types.calls.insert(id, CallRes::NewScope);
        self.scope_ty()
    }

    /// `Scope.name(args)`: only `Scope.until(instance)`.
    pub(super) fn scope_static_call(&mut self, access: Access<'_>, args: &[ExprId]) -> TyId {
        let span = self.span(access.id);
        if access.name != "until" {
            self.infer_args(args);
            let name = access.name;
            self.error(
                Diagnostic::error(
                    NO_SUCH_MEMBER,
                    access.name_span,
                    format!("`Scope` has no associated function `{name}`"),
                )
                .with_label(access.name_span, "not found")
                .with_help(
                    "`Scope()` makes a scope, and `Scope.until(instance)` one tied to an instance",
                ),
            );
            return self.cx.tcx.error;
        }
        if let Some(def) = self.cx.hir.lang.scope
            && let DefKind::Class(class) = &self.cx.hir.def(def).kind
            && let Some(&until) = class
                .members
                .iter()
                .find(|&&m| self.cx.hir.def(m).name == "until")
        {
            self.types.member_refs.insert(access.name_span, until);
        }
        match (args, self.cx.instance_ty()) {
            ([instance], Some(ty)) => {
                self.expr(*instance, Expect::Has(ty));
            }
            _ => {
                let params: Vec<TyId> = self.cx.instance_ty().into_iter().collect();
                self.check_args("Scope.until", &params, 1, false, args, span);
            }
        }
        self.types.calls.insert(access.id, CallRes::ScopeUntil);
        self.scope_ty()
    }

    /// The argument of `s.add(value)`, which a scope must be able to clean up: a resource, an
    /// instance, or a function to call.
    pub(super) fn check_scope_add(&mut self, args: &[ExprId]) {
        let [value] = args else {
            return;
        };
        let ty = self.types.expr(*value);
        let is_cleanup = matches!(
            self.kind(ty),
            TyKind::Fn { params, ret, yields: false } if params.is_empty() && *ret == self.cx.tcx.unit
        );
        if !self.is_error(ty) && !is_cleanup && !self.cx.is_cleanable(ty) {
            let span = self.span(*value);
            let nullable = self.cx.tcx.is_nullable(ty);
            let diagnostic = not_ownable(span, &self.show(ty), nullable);
            let diagnostic = if nullable {
                diagnostic
            } else {
                diagnostic.with_note("`add` also takes a `fn()`, which runs when the scope ends")
            };
            self.error(diagnostic);
        }
    }

    // ---- owners ---------------------------------------------------------------------------

    /// Reports resources nothing owns (Q80): values thrown away, and locals never read unless
    /// `own` initialized them. A script's own top-level code is exempt.
    pub(super) fn check_resource_uses(&mut self, parents: &FxHashMap<ExprId, Use>) {
        let body = self.body;
        let script = matches!(body.owner, BodyOwner::Script(_));
        // In a script, only the code inside lambdas follows the rule.
        let mut in_lambdas = FxHashSet::default();
        if script {
            for (_, expr) in body.exprs() {
                if let ExprKind::Lambda { body: inner, .. } = expr.kind {
                    body.walk(inner, &mut |node| {
                        if let Node::Expr(id) = node {
                            in_lambdas.insert(id);
                        }
                        true
                    });
                }
            }
        }
        let exempt = |id: ExprId| script && !in_lambdas.contains(&id);

        let mut dropped = Vec::new();
        for (id, expr) in body.exprs() {
            if exempt(id)
                || matches!(
                    expr.kind,
                    ExprKind::Own(_)
                        | ExprKind::Block { .. }
                        | ExprKind::If { .. }
                        | ExprKind::When { .. }
                        | ExprKind::Specialize { .. }
                )
                // `s.add(x)` returns what the scope now owns, as `own` does.
                || self.types.call(id) == Some(CallRes::Builtin(Builtin::ScopeAdd))
                || !self.cx.is_resource(self.types.expr(id))
            {
                continue;
            }
            if resolve_use(parents, id) == Use::Discarded {
                dropped.push(id);
            }
        }
        for id in dropped {
            let span = self.span(id);
            let shown = self.show(self.types.expr(id));
            self.error(
                Diagnostic::error(
                    UNOWNED_RESOURCE,
                    span,
                    format!("this `{shown}` is dropped without an owner"),
                )
                .with_label(span, "nothing can clean it up after this")
                .with_help(
                    "`own` it in a scope, store it, or return it; to keep it for the whole game, \
                     write `let _ = …;`",
                ),
            );
        }

        // Locals never read, unless `own` gave their value an owner already.
        let mut read = FxHashSet::default();
        let mut assigned = FxHashSet::default();
        for (_, stmt) in body.stmts() {
            if let StmtKind::Assign { target, .. } = stmt.kind {
                assigned.insert(target);
            }
        }
        for (id, expr) in body.exprs() {
            if let ExprKind::Path {
                res: Res::Local(local),
                ..
            } = expr.kind
                && !assigned.contains(&id)
            {
                read.insert(local);
            }
        }
        let mut unread = Vec::new();
        for (_, stmt) in body.stmts() {
            let StmtKind::Let { local, init, .. } = stmt.kind else {
                continue;
            };
            let name = &body.local(local).name;
            if name == "_"
                || read.contains(&local)
                || exempt(init)
                || matches!(body.expr(init).kind, ExprKind::Own(_))
                || !self.cx.is_resource(self.types.local(local))
            {
                continue;
            }
            unread.push(local);
        }
        for local in unread {
            let local = body.local(local);
            let (name, span) = (local.name.clone(), local.span);
            self.error(
                Diagnostic::error(
                    UNOWNED_RESOURCE,
                    span,
                    format!("`{name}` holds a resource but is never read"),
                )
                .with_label(span, "nothing cleans up what it holds")
                .with_help(format!(
                    "`own` its value (`let {name} = own …;`), or write `let _ = …;` to keep it for \
                     the whole game"
                )),
            );
        }
    }
}

fn not_ownable(span: Span, shown: &str, nullable: bool) -> Diagnostic {
    let diagnostic = Diagnostic::error(
        NOT_OWNABLE,
        span,
        format!("{} can't be owned by a scope", A(shown)),
    );
    if nullable {
        diagnostic
            .with_label(span, "this may be nil")
            .with_help("check for nil first, and own the value inside the check")
    } else {
        diagnostic
            .with_label(span, "nothing to clean up")
            .with_help("a scope owns a `Connection`, an `Instance` or a `Destroyable`")
    }
}

fn no_scope(keyword: &str, span: Span) -> Diagnostic {
    Diagnostic::error(
        NO_SCOPE,
        span,
        format!("`{keyword}` needs a scope to register on"),
    )
    .with_label(span, "no enclosing scope")
    .with_help("put it in a `scope { … }` block, or in a method of a scoped class")
}
