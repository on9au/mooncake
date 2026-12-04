//! `Result` (§3.9, M11): `Ok(…)` and `Err(…)`, `?` on results and nullable values, `r.value` and
//! `r.error`, `?.` mapping a result's value, and where results may go.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::FxHashMap;

use super::body::{BodyChecker, Expect};
use super::flow::Place;
use super::members::Access;
use super::{A, CallRes, ResultMap, Try, result_position};
use crate::codes::{
    INVALID_FROM, INVALID_TRY, MISMATCHED_TYPES, NO_SUCH_MEMBER, NO_VALUE, RESULT_ERROR_TYPE,
    UNCHECKED_RESULT, UNUSED_RESULT, WRONG_ARG_COUNT,
};
use crate::hir::{BodyOwner, DefId, DefKind, ExprId, ExprKind, StmtKind};
use crate::ty::{TyId, TyKind};

/// Where an expression's value goes, for the rule that results are only returned, held in locals
/// or checked (Q29).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    /// A place a result may go.
    Allowed,
    /// The value is thrown away.
    Discarded,
    /// Anywhere else: stored or passed.
    Forbidden,
    /// Wherever the enclosing expression's value goes: the tail of a block, an arm.
    Like(ExprId),
}

impl BodyChecker<'_, '_> {
    // ---- making results -------------------------------------------------------------------

    /// `Ok(value)`, `Ok()` or `Err(error)`.
    pub(super) fn result_ctor(
        &mut self,
        id: ExprId,
        ctor: DefId,
        args: &[ExprId],
        expect: Expect,
    ) -> TyId {
        let tcx = &self.cx.tcx;
        let (unit, never) = (tcx.unit, tcx.never);
        let wanted = match expect {
            Expect::Has(ty) => tcx.result_sides(ty),
            Expect::Infer | Expect::Discard => None,
        };
        let span = self.span(id);
        let is_ok = Some(ctor) == self.cx.hir.lang.ok;
        self.types
            .calls
            .insert(id, if is_ok { CallRes::Ok } else { CallRes::Err });
        if is_ok {
            let value = match (args, wanted) {
                ([], Some((ok, _))) if ok != unit && !self.is_error(ok) => {
                    let shown = self.show(ok);
                    self.error(
                        Diagnostic::error(
                            NO_VALUE,
                            span,
                            format!("expected a value of type `{shown}` in `Ok(…)`"),
                        )
                        .with_label(span, "`Ok()` has no value")
                        .with_help(format!(
                            "pass the value: `Ok(x)`, where `x` is {}",
                            A(&shown)
                        )),
                    );
                    ok
                }
                ([], _) => unit,
                ([arg], Some((ok, _))) if ok == unit => {
                    let ty = self.expr(*arg, Expect::Infer);
                    if !self.is_error(ty) {
                        let arg_span = self.span(*arg);
                        self.error(
                            Diagnostic::error(
                                MISMATCHED_TYPES,
                                arg_span,
                                "this `Result` has no value, so `Ok` takes no argument",
                            )
                            .with_label(arg_span, "unexpected value")
                            .with_help("write `Ok()`"),
                        );
                    }
                    unit
                }
                ([arg], Some((ok, _))) => {
                    self.expr(*arg, Expect::Has(ok));
                    ok
                }
                ([arg], None) => self.result_value(*arg),
                _ => {
                    self.wrong_ctor_args("Ok", "0 or 1 arguments", args, span);
                    return self.cx.tcx.error;
                }
            };
            return self.cx.tcx.result(value, never);
        }
        let [arg] = args else {
            self.wrong_ctor_args("Err", "1 argument", args, span);
            return self.cx.tcx.error;
        };
        let error = match wanted {
            Some((_, err)) => {
                self.expr(*arg, Expect::Has(err));
                err
            }
            None => {
                let ty = self.expr(*arg, Expect::Infer);
                if !self.cx.is_error_type(ty) {
                    let arg_span = self.span(*arg);
                    let shown = self.show(ty);
                    self.error(
                        Diagnostic::error(
                            RESULT_ERROR_TYPE,
                            arg_span,
                            format!("a `Result`'s error must be a sealed class, not `{shown}`"),
                        )
                        .with_label(arg_span, format!("this is {}", A(&shown))),
                    );
                    return self.cx.tcx.error;
                }
                ty
            }
        };
        self.cx.tcx.result(never, error)
    }

    /// The type of `Ok`'s argument when nothing says what it should be.
    fn result_value(&mut self, arg: ExprId) -> TyId {
        let ty = self.expr(arg, Expect::Infer);
        if ty == self.cx.tcx.unit {
            let span = self.span(arg);
            self.error(
                Diagnostic::error(NO_VALUE, span, "this produces no value to put in `Ok`")
                    .with_label(span, "this produces no value")
                    .with_help("write `Ok()` for a result without a value"),
            );
            return self.cx.tcx.error;
        }
        ty
    }

    fn wrong_ctor_args(&mut self, name: &str, takes: &str, args: &[ExprId], span: Span) {
        self.infer_args(args);
        self.error(
            Diagnostic::error(
                WRONG_ARG_COUNT,
                span,
                format!("`{name}` takes {takes}, but {} were given", args.len()),
            )
            .with_label(span, format!("expected {takes}")),
        );
    }

    // ---- `?` ------------------------------------------------------------------------------

    /// The result type `?` and `return` refer to here: the innermost lambda's or the function's.
    /// `None` at a script's top level, and in a lambda whose result type is being inferred.
    fn try_target(&self) -> Option<TyId> {
        match self.lambdas.last() {
            Some(frame) => frame.ret,
            None if matches!(self.body.owner, BodyOwner::Fn(_)) => Some(self.ret),
            None => None,
        }
    }

    /// `x?`: `x`'s value, returning its error or `nil` from the function otherwise.
    pub(super) fn try_expr(&mut self, id: ExprId, inner: ExprId) -> TyId {
        let ty = self.expr(inner, Expect::Infer);
        if self.is_error(ty) || self.is_never(ty) {
            return ty;
        }
        let tcx = &self.cx.tcx;
        let target = self.try_target();
        let span = self.span(id);
        if let Some((ok, err)) = tcx.result_sides(ty) {
            let target_err = target.and_then(|target| self.cx.tcx.result_sides(target));
            match target_err {
                Some((_, target_err)) => {
                    let try_kind = if self.cx.tcx.is_subtype(self.cx.hir, err, target_err) {
                        Some(Try::Err { wrap: None })
                    } else {
                        self.converting_variant(err, target_err)
                            .map(|variant| Try::Err {
                                wrap: Some(variant),
                            })
                    };
                    match try_kind {
                        Some(try_kind) => {
                            self.types.tries.insert(id, try_kind);
                        }
                        None => self.unconvertible_error(span, err, target_err),
                    }
                }
                None => self.nowhere_to_return(span, ty, target),
            }
            // A local is `Ok` from here on.
            if let Some((place, declared)) = self.place_of(inner) {
                let never = self.cx.tcx.never;
                let narrowed = self.cx.tcx.result(ok, never);
                self.narrow(place, declared, narrowed, true);
            }
            return ok;
        }
        if tcx.is_nullable(ty) {
            if target.is_some_and(|target| self.cx.tcx.is_nullable(target)) {
                self.types.tries.insert(id, Try::Nil);
            } else {
                self.nowhere_to_return(span, ty, target);
            }
            let non_null = self.cx.tcx.non_null(ty);
            // Lowering tests a local by name, so Luau sees that.
            if let Some((place, declared)) = self.place_of(inner) {
                let visible = matches!(place, Place::Local(_));
                self.narrow(place, declared, non_null, visible);
            }
            return non_null;
        }
        let inner_span = self.span(inner);
        let shown = self.show(ty);
        self.error(
            Diagnostic::error(
                INVALID_TRY,
                span,
                format!(
                    "`?` needs a `Result` or a nullable value, but this is {}",
                    A(&shown)
                ),
            )
            .with_label(
                inner_span,
                format!("this is {}, which can't fail", A(&shown)),
            )
            .with_help("remove the `?`"),
        );
        ty
    }

    /// Reports `?` where its error or `nil` has nowhere to go.
    fn nowhere_to_return(&mut self, span: Span, operand: TyId, target: Option<TyId>) {
        let is_result = self.cx.tcx.is_result(operand);
        let (message, label, help) = match target {
            None if !self.lambdas.is_empty() => (
                "`?` in a lambda needs the lambda's result type".to_owned(),
                "the lambda's result type isn't known here".to_owned(),
                "annotate it: `|x| -> Result<Int, LoadError> { … }`".to_owned(),
            ),
            None => (
                "`?` can't be used at a script's top level".to_owned(),
                "there's no function to return from".to_owned(),
                if is_result {
                    "check it with `when r { is Ok => …, is Err => … }`".to_owned()
                } else {
                    "give a default with `?:`, or check it with `if x != nil { … }`".to_owned()
                },
            ),
            Some(target) => {
                let shown = self.show(target);
                let owner = match &self.fn_name {
                    Some(name) if self.lambdas.is_empty() => format!("`{name}`"),
                    _ if !self.lambdas.is_empty() => "the lambda".to_owned(),
                    _ => "this code".to_owned(),
                };
                let returns = if target == self.cx.tcx.unit {
                    format!("{owner} returns nothing")
                } else {
                    format!("{owner} returns {}", A(&shown))
                };
                if is_result {
                    (
                        "`?` on a `Result` needs a function that returns a `Result`".to_owned(),
                        returns,
                        "return a `Result` too, or check this one with `when` or `is`".to_owned(),
                    )
                } else {
                    (
                        "`?` on a nullable value needs a function with a nullable result"
                            .to_owned(),
                        returns,
                        "make the result type nullable, or use `?:` for a default or \
                         `?: return` to leave"
                            .to_owned(),
                    )
                }
            }
        };
        self.error(
            Diagnostic::error(INVALID_TRY, span, message)
                .with_label(span, label)
                .with_help(help),
        );
    }

    fn unconvertible_error(&mut self, span: Span, err: TyId, target: TyId) {
        let (shown, shown_target) = (self.show(err), self.show(target));
        self.error(
            Diagnostic::error(
                INVALID_TRY,
                span,
                format!("`?` can't return {} as {}", A(&shown), A(&shown_target)),
            )
            .with_label(span, format!("this error is {}", A(&shown)))
            .with_help(format!(
                "add a variant to `{shown_target}` that converts it, such as `class Failed(@from \
                 let cause: {shown}) : {shown_target}();`, or check it with `when`"
            )),
        );
    }

    /// The case of the sealed error type `target` whose constructor takes one `@from` parameter
    /// that an `err` fits, when there's exactly one (Q30).
    fn converting_variant(&mut self, err: TyId, target: TyId) -> Option<DefId> {
        let TyKind::Adt { def: target, .. } = *self.kind(target) else {
            return None;
        };
        let leaves = self.cx.hierarchy.leaves(target);
        let mut found = None;
        for leaf in leaves {
            let DefKind::Class(class) = &self.cx.hir.def(leaf).kind else {
                continue;
            };
            let [param] = class.ctor_params.as_slice() else {
                continue;
            };
            if !has_from(&param.attrs) {
                continue;
            }
            let ty = param.ty.clone();
            let param_ty = self.cx.lower_ty(&ty);
            if self.cx.tcx.is_subtype(self.cx.hir, err, param_ty) {
                if found.is_some() {
                    return None;
                }
                found = Some(leaf);
            }
        }
        found
    }

    // ---- reading results ------------------------------------------------------------------

    /// `r.value` or `r.error` on a `Result`, which must be known to be that case.
    pub(super) fn result_member(&mut self, access: Access<'_>, ok: TyId, err: TyId) -> TyId {
        let never = self.cx.tcx.never;
        let (name, base) = (access.name, access.base);
        let base_span = self.span(base);
        let (side, other, case) = match name {
            "value" => (ok, err, "Ok"),
            "error" => (err, ok, "Err"),
            _ => {
                let (what, help) = if ["ok", "unwrapOr", "expect"].contains(&name) {
                    (
                        format!("`{name}` is a method of `Result`"),
                        format!("add parentheses to call it: `.{name}(…)`"),
                    )
                } else {
                    (
                        format!("`Result` has no member `{name}`"),
                        format!(
                            "`?.{name}` reads it from the value and keeps the error; `(r?).{name}` \
                             passes the error on first"
                        ),
                    )
                };
                self.error(
                    Diagnostic::error(NO_SUCH_MEMBER, access.name_span, what)
                        .with_label(access.name_span, "not found")
                        .with_label(base_span, "this is a `Result`")
                        .with_help(help),
                );
                return self.cx.tcx.error;
            }
        };
        if other != never && !self.is_error(other) {
            let place = match self.body.expr(base).kind {
                ExprKind::Path { .. } => format!("`{}`", self.snippet(base)),
                _ => "it".to_owned(),
            };
            self.error(
                Diagnostic::error(
                    UNCHECKED_RESULT,
                    access.name_span,
                    format!("`{name}` is only there when the result is `{case}`"),
                )
                .with_label(base_span, "this may be either case")
                .with_help(format!(
                    "check {place} first: `if r is {case} {{ … r.{name} … }}`, or a `when` with an \
                     `is {case}` arm"
                )),
            );
            return self.cx.tcx.error;
        }
        if side == self.cx.tcx.unit {
            self.error(
                Diagnostic::error(NO_VALUE, access.name_span, "this `Result` has no value")
                    .with_label(access.name_span, "its success type is `Unit`"),
            );
            return self.cx.tcx.error;
        }
        // A local's `value` and `error` can be smart-cast, like a `let` field.
        match self.place_of(access.id) {
            Some((place, declared)) => self.read_place(access.id, &place, declared),
            None => side,
        }
    }

    /// The source text of a short expression, for messages.
    fn snippet(&self, expr: ExprId) -> String {
        match &self.body.expr(expr).kind {
            ExprKind::Path {
                res: crate::hir::Res::Local(local),
                ..
            } => self.body.local(*local).name.clone(),
            _ => "it".to_owned(),
        }
    }

    /// Records that `r?.f` or `r?.m()` maps a `Result`, and returns the mapped result's type
    /// given the member's type `value`. A member that's a `Result` itself is flattened, when the
    /// errors join.
    pub(super) fn result_map(&mut self, id: ExprId, value: TyId, err: TyId) -> TyId {
        if self.is_error(value) {
            return value;
        }
        if let Some((inner_ok, inner_err)) = self.cx.tcx.result_sides(value) {
            let Some(joined) = self.cx.tcx.join(self.cx.hir, err, inner_err) else {
                let span = self.span(id);
                let (shown, shown_inner) = (self.show(err), self.show(inner_err));
                self.error(
                    Diagnostic::error(
                        MISMATCHED_TYPES,
                        span,
                        format!("`?.` can't combine errors of type `{shown}` and `{shown_inner}`"),
                    )
                    .with_label(span, format!("this call fails with {}", A(&shown_inner)))
                    .with_help(
                        "use `?` on each result instead, converting the errors with `@from`",
                    ),
                );
                return self.cx.tcx.error;
            };
            self.types.result_maps.insert(id, ResultMap::Flatten);
            return self.cx.tcx.result(inner_ok, joined);
        }
        self.types.result_maps.insert(id, ResultMap::Value);
        self.cx.tcx.result(value, err)
    }

    /// The success type of a `Result` receiver of `?.`, after reporting one without a value.
    pub(super) fn mapped_value(&mut self, base: ExprId, ok: TyId) -> Option<TyId> {
        if ok == self.cx.tcx.unit {
            let span = self.span(base);
            self.error(
                Diagnostic::error(
                    NO_VALUE,
                    span,
                    "this `Result` has no value to use with `?.`",
                )
                .with_label(span, "its success type is `Unit`"),
            );
            return None;
        }
        Some(ok)
    }

    // ---- where results go -----------------------------------------------------------------

    /// Reports results that are stored or passed (Q29) and results that are thrown away (§3.9).
    pub(super) fn check_result_uses(&mut self, parents: &FxHashMap<ExprId, Use>) {
        let body = self.body;
        let resolve = |expr: ExprId| resolve_use(parents, expr);
        let mut reports = Vec::new();
        for (id, _) in body.exprs() {
            let ty = self.types.expr(id);
            if !self.cx.tcx.is_result(ty) {
                continue;
            }
            // Only report the outermost expression of a chain of tails and arms.
            match parents.get(&id) {
                Some(Use::Like(parent)) if self.cx.tcx.is_result(self.types.expr(*parent)) => {
                    continue;
                }
                _ => {}
            }
            match resolve(id) {
                Use::Allowed | Use::Like(_) => {}
                Use::Discarded => reports.push((id, false)),
                Use::Forbidden if !self.mismatched_results.contains(&id) => {
                    reports.push((id, true))
                }
                Use::Forbidden => {}
            }
        }
        for (id, forbidden) in reports {
            let span = self.span(id);
            if forbidden {
                self.error(result_position(span));
            } else {
                self.error(
                    Diagnostic::error(UNUSED_RESULT, span, "this `Result` is never used")
                        .with_label(span, "it may hold an error that would go unnoticed")
                        .with_help(
                            "handle it with `?`, `when` or `is`, or discard it on purpose with \
                             `let _ = …;`",
                        ),
                );
            }
        }
    }

    /// Where each expression's value goes, by the expression: what its parent does with it.
    /// Expressions without an entry are a body's root.
    pub(super) fn value_uses(&self) -> FxHashMap<ExprId, Use> {
        let body = self.body;
        let tcx = &self.cx.tcx;
        let types = &self.types;
        let mut parents: FxHashMap<ExprId, Use> = FxHashMap::default();
        let mut set = |child: ExprId, role: Use| {
            parents.insert(child, role);
        };
        for (id, expr) in body.exprs() {
            let like = Use::Like(id);
            match &expr.kind {
                ExprKind::Field { base, .. } => set(*base, Use::Allowed),
                ExprKind::Call { callee, args } => {
                    set(*callee, Use::Forbidden);
                    for &arg in args {
                        set(arg, Use::Forbidden);
                    }
                }
                ExprKind::Index { base, index } => {
                    set(*base, Use::Forbidden);
                    set(*index, Use::Forbidden);
                }
                ExprKind::Try(inner) | ExprKind::NonNull(inner) => set(*inner, Use::Allowed),
                ExprKind::Await(inner) => set(*inner, like),
                // `own` takes only what can be cleaned up, which a result never is.
                ExprKind::Own(inner) => set(*inner, Use::Allowed),
                ExprKind::Unary { expr: inner, .. } => set(*inner, Use::Forbidden),
                ExprKind::Binary { op, lhs, rhs } => {
                    let left = if *op == crate::hir::BinaryOp::Elvis {
                        Use::Allowed
                    } else {
                        Use::Forbidden
                    };
                    set(*lhs, left);
                    set(*rhs, Use::Forbidden);
                }
                ExprKind::Range { start, end, .. } => {
                    set(*start, Use::Forbidden);
                    set(*end, Use::Forbidden);
                }
                ExprKind::Is { expr: inner, .. } => set(*inner, Use::Allowed),
                ExprKind::Array(elems) => {
                    for &elem in elems {
                        set(elem, Use::Forbidden);
                    }
                }
                ExprKind::String(parts) => {
                    for part in parts {
                        if let crate::hir::StrPart::Expr(part) = part {
                            set(*part, Use::Forbidden);
                        }
                    }
                }
                ExprKind::Block { stmts, tail } => {
                    for &stmt in stmts {
                        match &body.stmt(stmt).kind {
                            StmtKind::Let { init, .. } => set(*init, Use::Allowed),
                            StmtKind::Assign { target, value, .. } => {
                                set(*target, Use::Allowed);
                                set(*value, Use::Allowed);
                            }
                            StmtKind::While { cond, body } => {
                                set(*cond, Use::Forbidden);
                                set(*body, Use::Discarded);
                            }
                            StmtKind::For { iterable, body, .. } => {
                                set(*iterable, Use::Forbidden);
                                set(*body, Use::Discarded);
                            }
                            StmtKind::Expr(e) => set(*e, Use::Discarded),
                            StmtKind::Scope { until, body } => {
                                if let Some(until) = until {
                                    set(*until, Use::Forbidden);
                                }
                                set(*body, Use::Discarded);
                            }
                            StmtKind::On { signal, listener } => {
                                set(*signal, Use::Forbidden);
                                set(*listener, Use::Allowed);
                            }
                            StmtKind::Defer(lambda) => set(*lambda, Use::Allowed),
                        }
                    }
                    if let Some(tail) = tail {
                        set(*tail, like);
                    }
                }
                ExprKind::If {
                    cond,
                    then,
                    else_branch,
                } => {
                    set(*cond, Use::Forbidden);
                    set(*then, like);
                    if let Some(else_branch) = else_branch {
                        set(*else_branch, like);
                    }
                }
                ExprKind::When { subject, arms } => {
                    if let Some(subject) = subject {
                        set(*subject, Use::Allowed);
                    }
                    for arm in arms {
                        for cond in &arm.conds {
                            if let crate::hir::WhenCond::Expr(cond) = cond {
                                set(*cond, Use::Forbidden);
                            }
                        }
                        set(arm.body, like);
                    }
                }
                ExprKind::Specialize { subject, arms } => {
                    set(*subject, Use::Forbidden);
                    for arm in arms {
                        set(arm.body, like);
                    }
                }
                ExprKind::Return(Some(value)) => set(*value, Use::Allowed),
                // A lambda without a result throws away the value its body ends in (Q71).
                ExprKind::Lambda { body: lambda, .. } => {
                    let procedure = matches!(
                        tcx.kind(types.expr(id)),
                        TyKind::Fn { ret, .. } if *ret == tcx.unit
                    );
                    let role = if procedure {
                        Use::Discarded
                    } else {
                        Use::Allowed
                    };
                    set(*lambda, role);
                }
                ExprKind::Missing
                | ExprKind::Literal(_)
                | ExprKind::Path { .. }
                | ExprKind::SelfRef
                | ExprKind::Super
                | ExprKind::Return(None)
                | ExprKind::Break
                | ExprKind::Continue => {}
            }
        }
        parents
    }
}

/// Where the value of `expr` ends up, following tails and arms out to what uses them.
pub(super) fn resolve_use(parents: &FxHashMap<ExprId, Use>, mut expr: ExprId) -> Use {
    loop {
        match parents.get(&expr).copied() {
            // The body's root: a function's result, or the value a script or constructor part
            // discards, which is reported elsewhere.
            None => return Use::Allowed,
            Some(Use::Like(parent)) => expr = parent,
            Some(role) => return role,
        }
    }
}

/// Whether a constructor parameter's attributes include `@from`.
pub(super) fn has_from(attrs: &[crate::hir::Attr]) -> bool {
    attrs
        .iter()
        .any(|attr| attr.name == "from" && attr.args.is_empty())
}

impl super::Checker<'_> {
    /// Reports `@from` on a constructor parameter `?` can't convert through: the class must be in
    /// a sealed hierarchy and take that one parameter (Q30).
    pub(super) fn check_from_attrs(&mut self) {
        let hir = self.hir;
        for (id, def) in hir.new_defs() {
            let DefKind::Class(class) = &def.kind else {
                continue;
            };
            let Some(attr) = class
                .ctor_params
                .iter()
                .flat_map(|param| &param.attrs)
                .find(|attr| attr.name == "from")
            else {
                continue;
            };
            let class_ty = self.tcx.intern(TyKind::Adt {
                def: id,
                args: Vec::new(),
            });
            let problem = if class.ctor_params.len() != 1 {
                Some("its constructor must take only the `@from` parameter")
            } else if !self.is_error_type(class_ty) {
                Some("it must be a case of a sealed class")
            } else if !attr.args.is_empty() {
                Some("`@from` takes no arguments")
            } else {
                None
            };
            if let Some(problem) = problem {
                let name = &def.name;
                self.error(
                    Diagnostic::error(
                        INVALID_FROM,
                        attr.span,
                        format!("`@from` can't convert errors into `{name}`"),
                    )
                    .with_label(attr.span, problem)
                    .with_label(def.span, format!("`{name}` is declared here")),
                );
            }
        }
    }
}
