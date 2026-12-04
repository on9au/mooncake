//! Lambdas, function values and calls of them (M9).
//!
//! A lambda's parameter and result types come from the function type it's checked against, or
//! from its annotations. It yields when its own body awaits; an `await` inside it doesn't make
//! the enclosing function yield. It may run at any time, so facts about the enclosing body's
//! `let mut` locals don't hold inside it, and a local that a lambda assigns is never narrowed.

use mooncake_span::{Diagnostic, Span};

use super::body::{BodyChecker, Expect};
use super::flow::Facts;
use super::{A, CallRes};
use crate::codes::{
    CANNOT_INFER, MISMATCHED_TYPES, NO_VALUE, NOT_A_VALUE, UNEXPECTED_YIELD, VALUE_IN_UNIT_FN,
};
use crate::hir::{DefId, DefKind, ExprId, LambdaParam, Origin, TypeRef};
use crate::ty::{TyId, TyKind};

/// What's known about the lambda being checked.
#[derive(Debug)]
pub(super) struct LambdaFrame {
    /// The result type, `None` while it's inferred from the body.
    pub(super) ret: Option<TyId>,
    /// The types of the `return` values, when the result type is inferred.
    returns: Vec<TyId>,
    /// The first `await` in the lambda's own body.
    pub(super) awaits: Option<Span>,
    /// The whole lambda, which holds the locals it declares.
    pub(super) span: Span,
}

/// The parts of the function type a lambda is checked against.
struct Wanted {
    params: Vec<TyId>,
    ret: TyId,
    yields: bool,
    shown: String,
}

impl BodyChecker<'_, '_> {
    /// `|params| body`.
    pub(super) fn lambda(
        &mut self,
        id: ExprId,
        params: &[LambdaParam],
        ret: Option<&TypeRef>,
        body: ExprId,
        expect: Expect,
    ) -> TyId {
        let span = self.span(id);
        let wanted = self.wanted_fn(expect);
        if let Some(wanted) = &wanted
            && wanted.params.len() != params.len()
        {
            let plural = |n: usize| if n == 1 { "" } else { "s" };
            let (want, have) = (wanted.params.len(), params.len());
            self.error(
                Diagnostic::error(
                    MISMATCHED_TYPES,
                    span,
                    format!(
                        "expected `{}`, which takes {want} parameter{}, but this lambda takes \
                         {have}",
                        wanted.shown,
                        plural(want)
                    ),
                )
                .with_label(span, format!("takes {have} parameter{}", plural(have))),
            );
            self.check_lambda_body(None, span, body);
            return self.cx.tcx.error;
        }

        let mut param_tys = Vec::with_capacity(params.len());
        for (index, param) in params.iter().enumerate() {
            let expected = wanted
                .as_ref()
                .and_then(|w| w.params.get(index).copied())
                .filter(|&ty| !self.has_unsolved(ty));
            let ty = match (&param.ty, expected) {
                (Some(annotation), _) => {
                    self.cx.validate_ty(annotation, super::TyPos::Value);
                    self.cx.lower_ty(annotation)
                }
                (None, Some(ty)) => ty,
                (None, None) => {
                    let local = self.body.local(param.local);
                    let name = local.name.clone();
                    let param_span = local.span;
                    self.error(
                        Diagnostic::error(
                            CANNOT_INFER,
                            param_span,
                            format!("cannot infer the type of the parameter `{name}`"),
                        )
                        .with_label(param_span, "the lambda's type isn't known here")
                        .with_help(format!("annotate it: `|{name}: Int|`")),
                    );
                    self.cx.tcx.error
                }
            };
            self.set_local(param.local, ty);
            param_tys.push(ty);
        }

        let declared_ret = ret.map(|ret| {
            self.cx.validate_ty(ret, super::TyPos::Return);
            self.cx.lower_ty(ret)
        });
        let expected_ret = wanted
            .as_ref()
            .map(|w| w.ret)
            .filter(|&ty| !self.has_unsolved(ty));
        let (ret, awaits) = self.check_lambda_body(declared_ret.or(expected_ret), span, body);

        let mut yields = awaits.is_some();
        if let (Some(at), Some(wanted)) = (awaits, &wanted)
            && !wanted.yields
        {
            self.error(
                Diagnostic::error(
                    UNEXPECTED_YIELD,
                    at,
                    format!(
                        "this lambda waits, but `{}` is a function type that can't yield",
                        wanted.shown
                    ),
                )
                .with_label(at, "it waits here")
                .with_help(
                    "a function that waits can only go where its type says `yields`, since its \
                     caller must expect other code to run in between",
                ),
            );
            yields = false;
        }
        self.cx.tcx.intern(TyKind::Fn {
            params: param_tys,
            ret,
            yields,
        })
    }

    /// The function type a lambda is checked against, if the context gives one.
    fn wanted_fn(&self, expect: Expect) -> Option<Wanted> {
        let Expect::Has(ty) = expect else {
            return None;
        };
        let ty = self.cx.tcx.non_null(ty);
        match self.kind(ty) {
            TyKind::Fn {
                params,
                ret,
                yields,
            } => Some(Wanted {
                params: params.clone(),
                ret: *ret,
                yields: *yields,
                shown: self.show(ty),
            }),
            _ => None,
        }
    }

    /// Whether a type still mentions a type parameter, which a generic call hasn't inferred yet.
    pub(super) fn has_unsolved(&self, ty: TyId) -> bool {
        match self.kind(ty) {
            TyKind::Param(_) => true,
            TyKind::Nullable(inner) | TyKind::Array(inner) | TyKind::MutArray(inner) => {
                self.has_unsolved(*inner)
            }
            TyKind::Map(key, value) | TyKind::MutMap(key, value) => {
                self.has_unsolved(*key) || self.has_unsolved(*value)
            }
            TyKind::Adt { args, .. } | TyKind::Pack(args) => {
                args.iter().any(|&arg| self.has_unsolved(arg))
            }
            TyKind::Fn { params, ret, .. } => {
                params.iter().any(|&param| self.has_unsolved(param)) || self.has_unsolved(*ret)
            }
            _ => false,
        }
    }

    /// Checks a lambda's body against its result type, or infers that from the body when
    /// `ret` is `None`. Returns the result type and the first `await` of the body. Facts about
    /// `let mut` locals don't hold inside, since the lambda may run later.
    fn check_lambda_body(
        &mut self,
        ret: Option<TyId>,
        lambda_span: Span,
        body: ExprId,
    ) -> (TyId, Option<Span>) {
        let outer_facts = self.facts.clone();
        let mut inner = Facts::default();
        inner.keep_immutable(&outer_facts, self.body);
        self.facts = inner;
        let outer_enumerate = self.loop_enumerate.take();
        self.lambdas.push(LambdaFrame {
            ret,
            returns: Vec::new(),
            awaits: None,
            span: lambda_span,
        });

        let unit = self.cx.tcx.unit;
        let result = match ret {
            Some(ret) if ret == unit => {
                // A procedure's body may end in a value, which is discarded.
                self.expr(body, Expect::Discard);
                unit
            }
            Some(ret) => {
                self.expr(body, Expect::Has(ret));
                ret
            }
            None => self.expr(body, Expect::Infer),
        };

        let frame = self
            .lambdas
            .pop()
            .expect("the lambda's frame was pushed above");
        self.loop_enumerate = outer_enumerate;
        self.facts = outer_facts;
        if ret.is_some() {
            return (result, frame.awaits);
        }
        // An inferred result type joins the body's value with every `return`'s.
        let mut joined = if self.is_never(result) && !frame.returns.is_empty() {
            None
        } else {
            Some(result)
        };
        for ty in frame.returns {
            joined = match joined {
                None => Some(ty),
                Some(acc) => match self.cx.tcx.join(self.cx.hir, acc, ty) {
                    Some(joined) => Some(joined),
                    None => {
                        let span = lambda_span;
                        let (a, b) = (self.show(acc), self.show(ty));
                        self.error(
                            Diagnostic::error(
                                MISMATCHED_TYPES,
                                span,
                                format!("this lambda returns both `{a}` and `{b}`"),
                            )
                            .with_label(span, "its result type can't be inferred")
                            .with_help("declare it: `|x: Int| -> T { … }`"),
                        );
                        return (self.cx.tcx.error, frame.awaits);
                    }
                },
            };
        }
        (joined.unwrap_or(result), frame.awaits)
    }

    /// `return` inside a lambda, which returns from the lambda. Returns `false` outside one.
    pub(super) fn lambda_return(&mut self, value: Option<ExprId>, span: Span) -> bool {
        let Some(frame) = self.lambdas.last() else {
            return false;
        };
        let unit = self.cx.tcx.unit;
        match (frame.ret, value) {
            (None, value) => {
                let ty = value.map_or(unit, |value| self.expr(value, Expect::Infer));
                if let Some(frame) = self.lambdas.last_mut() {
                    frame.returns.push(ty);
                }
            }
            (Some(ret), Some(value)) if ret == unit => {
                let ty = self.expr(value, Expect::Infer);
                if !(ty == unit || self.is_never(ty) || self.is_error(ty)) {
                    let value_span = self.span(value);
                    let shown = self.show(ty);
                    self.error(
                        Diagnostic::error(
                            VALUE_IN_UNIT_FN,
                            value_span,
                            "this lambda has no result, so `return` can't take a value",
                        )
                        .with_label(value_span, format!("this is {}", A(&shown))),
                    );
                }
            }
            (Some(ret), Some(value)) => {
                self.expr(value, Expect::Has(ret));
            }
            (Some(ret), None) if ret == unit || self.is_error(ret) => {}
            (Some(ret), None) => {
                let shown = self.show(ret);
                self.error(
                    Diagnostic::error(
                        NO_VALUE,
                        span,
                        format!("`return` needs a value of type `{shown}`"),
                    )
                    .with_label(span, "this returns no value"),
                );
            }
        }
        true
    }

    // ---- function values ------------------------------------------------------------------

    /// A named function used as a value: `let f = double;`, `xs.forEach(print)`.
    pub(super) fn fn_value(&mut self, def: DefId, span: Span, expect: Expect) -> TyId {
        let hir = self.cx.hir;
        let name = hir.path(def);
        let DefKind::Fn(f) = &hir.def(def).kind else {
            return self.cx.tcx.error;
        };
        let reason = if !f.type_params.is_empty() {
            Some("it's generic")
        } else if f.attrs.iter().any(|a| a.name == "intrinsic") {
            Some("the compiler writes its calls itself")
        } else if hir.overloads(def).len() > 1 {
            Some("it has several forms")
        } else if f.origin == Origin::Extern && f.params.iter().any(|p| p.default.is_some()) {
            Some("some of its parameters are optional")
        } else {
            None
        };
        if let Some(reason) = reason {
            let help = format!("wrap a call in a lambda: `|x| {name}(x)`");
            self.not_a_fn_value(&name, span, reason, &help);
            return self.cx.tcx.error;
        }
        let Some(sig) = self.cx.sig(def) else {
            return self.cx.tcx.error;
        };
        let yields = self.fn_yields(def);
        if !sig.variadic {
            return self.cx.tcx.intern(TyKind::Fn {
                params: sig.params,
                ret: sig.ret,
                yields,
            });
        }
        // A variadic function, such as `print`, takes the shape of the expected function type
        // when its parameters fit.
        let wanted = self.wanted_fn(expect);
        let fits = wanted.as_ref().is_some_and(|wanted| {
            let fixed = sig.params.len() - 1;
            let rest = sig.params[fixed];
            wanted.params.len() >= fixed
                && wanted.params.iter().enumerate().all(|(index, &param)| {
                    let accepted = if index < fixed {
                        sig.params[index]
                    } else {
                        rest
                    };
                    self.cx.tcx.is_subtype(hir, param, accepted)
                })
        });
        match wanted {
            Some(wanted) if fits => self.cx.tcx.intern(TyKind::Fn {
                params: wanted.params,
                ret: sig.ret,
                yields,
            }),
            _ => {
                let help = format!(
                    "give it a function type that says, as in `let f: fn(String) = {name};`, or \
                     wrap a call in a lambda"
                );
                self.not_a_fn_value(
                    &name,
                    span,
                    "it takes any number of arguments, and nothing here says how many",
                    &help,
                );
                self.cx.tcx.error
            }
        }
    }

    fn not_a_fn_value(&mut self, name: &str, span: Span, reason: &str, help: &str) {
        self.error(
            Diagnostic::error(
                NOT_A_VALUE,
                span,
                format!("`{name}` can't be used as a value"),
            )
            .with_label(span, reason.to_owned())
            .with_help(help.to_owned()),
        );
    }

    /// A call of a function value `callee`, of type `ty`, named `name` in messages.
    pub(super) fn call_value(
        &mut self,
        id: ExprId,
        callee: ExprId,
        ty: TyId,
        name: &str,
        args: &[ExprId],
    ) -> TyId {
        let callee_span = self.span(callee);
        if self.report_nullable(ty, callee_span) {
            self.infer_args(args);
            return self.cx.tcx.error;
        }
        let TyKind::Fn {
            params,
            ret,
            yields,
        } = self.kind(ty).clone()
        else {
            self.infer_args(args);
            return self.cx.tcx.error;
        };
        let span = self.span(id);
        self.check_args(name, &params, params.len(), false, args, span);
        self.types.calls.insert(id, CallRes::Value);
        if yields {
            self.yielding_call(id, name);
        }
        ret
    }

    /// Whether a type is a function type, or a nullable one.
    pub(super) fn is_fn_type(&self, ty: TyId) -> bool {
        matches!(self.kind(self.cx.tcx.non_null(ty)), TyKind::Fn { .. })
    }
}

// ---- generic calls ------------------------------------------------------------------------

impl BodyChecker<'_, '_> {
    /// Checks the arguments of a call of a function with type parameters `vars`, such as
    /// `map<U>`, inferring them from the arguments in order. A lambda argument gets the parts of
    /// its function type that are already known, and its result type is inferred. Returns what
    /// each parameter stands for; one that can't be inferred is reported and becomes `{error}`.
    pub(super) fn check_generic_args(
        &mut self,
        name: &str,
        params: &[TyId],
        vars: &[DefId],
        args: &[ExprId],
        span: Span,
    ) -> Vec<(DefId, TyId)> {
        let mut solved: Vec<(DefId, TyId)> = Vec::new();
        if args.len() != params.len() {
            let error = self.cx.tcx.error;
            solved = vars.iter().map(|&var| (var, error)).collect();
            let params: Vec<TyId> = params
                .iter()
                .map(|&param| self.cx.tcx.subst(param, &solved))
                .collect();
            self.check_args(name, &params, params.len(), false, args, span);
            return solved;
        }
        for (&arg, &param) in args.iter().zip(params) {
            let current = self.cx.tcx.subst(param, &solved);
            if !self.has_unsolved(current) {
                self.expr(arg, Expect::Has(current));
                continue;
            }
            let found = self.expr_uncoerced(arg, Expect::Has(current));
            self.unify(current, found, vars, &mut solved);
            let resolved = self.cx.tcx.subst(param, &solved);
            if !self.has_unsolved(resolved) {
                let arg_span = self.span(arg);
                self.coerce(found, resolved, arg_span);
            }
        }
        for &var in vars {
            if solved.iter().all(|&(v, _)| v != var) {
                let var_name = self.cx.hir.def(var).name.clone();
                self.error(
                    Diagnostic::error(
                        CANNOT_INFER,
                        span,
                        format!("cannot infer `{var_name}` for this call of `{name}`"),
                    )
                    .with_label(span, "the arguments don't say what it is"),
                );
                solved.push((var, self.cx.tcx.error));
            }
        }
        solved
    }

    /// Matches `pattern`, which mentions some of `vars`, against `ty`, recording what the
    /// unsolved ones stand for.
    fn unify(&self, pattern: TyId, ty: TyId, vars: &[DefId], solved: &mut Vec<(DefId, TyId)>) {
        match (self.kind(pattern).clone(), self.kind(ty).clone()) {
            (TyKind::Param(var), _) => {
                if vars.contains(&var) && solved.iter().all(|&(v, _)| v != var) {
                    solved.push((var, ty));
                }
            }
            (TyKind::Nullable(p), TyKind::Nullable(t)) => self.unify(p, t, vars, solved),
            (TyKind::Nullable(p), _) => self.unify(p, ty, vars, solved),
            (TyKind::Array(p) | TyKind::MutArray(p), TyKind::Array(t) | TyKind::MutArray(t)) => {
                self.unify(p, t, vars, solved)
            }
            (
                TyKind::Map(pk, pv) | TyKind::MutMap(pk, pv),
                TyKind::Map(tk, tv) | TyKind::MutMap(tk, tv),
            ) => {
                self.unify(pk, tk, vars, solved);
                self.unify(pv, tv, vars, solved);
            }
            (
                TyKind::Fn {
                    params: pp,
                    ret: pr,
                    ..
                },
                TyKind::Fn {
                    params: tp,
                    ret: tr,
                    ..
                },
            ) => {
                for (p, t) in pp.into_iter().zip(tp) {
                    self.unify(p, t, vars, solved);
                }
                self.unify(pr, tr, vars, solved);
            }
            (TyKind::Adt { def: pd, args: pa }, TyKind::Adt { def: td, args: ta }) if pd == td => {
                for (p, t) in pa.into_iter().zip(ta) {
                    self.unify(p, t, vars, solved);
                }
            }
            _ => {}
        }
    }
}
