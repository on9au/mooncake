//! The `yields` effect (§3.11): which functions yield, and where `await` is needed or allowed.
//!
//! A call of a function that yields must be written `await f(…)`, so whether a function yields
//! follows from its own body: it yields if it contains an `await`. Private functions and private
//! final methods take that as their effect. Public ones, and methods others override or
//! implement, must write `yields`, and overrides must match the method they override.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::FxHashSet;

use super::Checker;
use super::body::{BodyChecker, Expect};
use crate::codes::{
    AWAIT_NOT_CALL, MISSING_AWAIT, NEEDLESS_AWAIT, UNDECLARED_YIELDS, YIELD_IN_CONSTRUCTOR,
};
use crate::hir::{
    Body, BodyOwner, DefId, DefKind, ExprId, ExprKind, MethodModifier, Node, Origin, Visibility,
};
use crate::ty::TyId;

impl Checker<'_> {
    /// Records which functions yield, and reports bodies that await without declaring it.
    pub(super) fn collect_yields(&mut self) {
        let hir = self.hir;
        for (id, def) in hir.new_defs() {
            let DefKind::Fn(f) = &def.kind else {
                continue;
            };
            let awaits = f.body.and_then(|body| first_await(hir.body(body)));
            let infers = self.infers_yields(id);
            if f.yields || (awaits.is_some() && infers) {
                self.yields.insert(id);
            }
            if let Some(span) = awaits
                && !f.yields
                && !infers
            {
                let name = &def.name;
                let why = if def.visibility == Visibility::Public {
                    "public functions declare whether they yield, so callers can rely on it"
                } else {
                    "methods that are overridden or implement an interface declare whether they \
                     yield, so every implementation agrees"
                };
                self.error(
                    Diagnostic::error(
                        UNDECLARED_YIELDS,
                        def.span,
                        format!("`{name}` waits, so it must be declared `yields`"),
                    )
                    .with_label(def.span, "declared without `yields`")
                    .with_label(span, "it waits here")
                    .with_note(why)
                    .with_help(format!("write `fn {name}(…) yields`")),
                );
            }
        }
    }

    /// Whether a function's `yields` effect is inferred from its body rather than written: a
    /// private top-level function, or a private final method of an inherent impl block.
    fn infers_yields(&self, def: DefId) -> bool {
        let entry = self.hir.def(def);
        let DefKind::Fn(f) = &entry.kind else {
            return false;
        };
        if f.origin != Origin::User || entry.visibility == Visibility::Public {
            return false;
        }
        match entry.parent.map(|parent| &self.hir.def(parent).kind) {
            None => true,
            Some(DefKind::Impl(block)) => {
                block.contract.is_none() && f.modifier == MethodModifier::None
            }
            Some(_) => false,
        }
    }
}

/// The first `await` in a body, outside the lambdas in it, if any.
fn first_await(body: &Body) -> Option<Span> {
    let mut in_lambdas = FxHashSet::default();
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
    body.exprs()
        .find(|(id, expr)| matches!(expr.kind, ExprKind::Await(_)) && !in_lambdas.contains(id))
        .map(|(_, expr)| expr.span)
}

impl BodyChecker<'_, '_> {
    /// `await call`.
    pub(super) fn await_expr(&mut self, id: ExprId, inner: ExprId, expect: Expect) -> TyId {
        let span = self.span(id);
        // An `await` in a lambda makes the lambda yield, not the code around it.
        let in_lambda = match self.lambdas.last_mut() {
            Some(frame) => {
                frame.awaits.get_or_insert(span);
                true
            }
            None => false,
        };
        if !in_lambda && matches!(self.body.owner, BodyOwner::Ctor(_)) {
            self.error(
                Diagnostic::error(
                    YIELD_IN_CONSTRUCTOR,
                    span,
                    "constructing an object can't wait",
                )
                .with_label(span, "waits during construction")
                .with_help(
                    "wait before constructing the object and pass the result in, or wait in a \
                     method",
                ),
            );
        }
        // `await f()!!` and `await f()?` wait for the call, then check its result.
        let call = match self.body.expr(inner).kind {
            ExprKind::NonNull(call) | ExprKind::Try(call) => call,
            _ => inner,
        };
        if !matches!(self.body.expr(call).kind, ExprKind::Call { .. }) {
            let ty = self.expr(inner, expect);
            let inner_span = self.span(inner);
            self.error(
                Diagnostic::error(
                    AWAIT_NOT_CALL,
                    inner_span,
                    "`await` must be followed by a call",
                )
                .with_label(inner_span, "not a call")
                .with_help("only calls of functions that yield can wait"),
            );
            return ty;
        }
        self.awaited.insert(call);
        let ty = self.expr(inner, expect);
        if !self.yielding_calls.contains(&call) && !self.is_error(ty) {
            let keyword = Span::new(span.file(), span.start()..span.start() + 5);
            self.error(
                Diagnostic::warning(NEEDLESS_AWAIT, keyword, "this call doesn't yield")
                    .with_label(keyword, "nothing to wait for")
                    .with_help("remove `await`"),
            );
        }
        ty
    }

    /// Records that call `id` runs a function that yields, which must be awaited.
    pub(super) fn yielding_call(&mut self, id: ExprId, callee: &str) {
        self.yielding_calls.insert(id);
        if self.awaited.contains(&id) {
            return;
        }
        let span = self.span(id);
        self.error(
            Diagnostic::error(
                MISSING_AWAIT,
                span,
                format!("`{callee}` yields, so this call must be awaited"),
            )
            .with_label(span, "other code can run while this call waits")
            .with_help("write `await` before the call"),
        );
    }

    /// Whether a function or method yields.
    pub(super) fn fn_yields(&self, def: DefId) -> bool {
        // Declared `yields`, which covers the declaration files, or inferred from the body.
        matches!(&self.cx.hir.def(def).kind, DefKind::Fn(f) if f.yields)
            || self.cx.yields.contains(&def)
    }
}
