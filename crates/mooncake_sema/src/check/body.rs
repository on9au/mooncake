//! Checking one body: expressions, statements and the coercions between them.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use super::flow::Facts;
use super::members::Access;
use super::{A, BodyTypes, Checker, Context, LoopKind, TyPos, end_of};
use crate::codes::{
    CANNOT_INFER, INVALID_ASSIGNMENT, INVALID_COMPARISON, INVALID_OPERANDS, MAY_BE_NIL,
    MISMATCHED_TYPES, NARROWED_NIL_COMPARISON, NO_VALUE, NOT_A_VALUE, NOT_INTERPOLATABLE,
    NOT_ITERABLE, NULLABLE_ELEMENT, VALUE_IN_UNIT_FN,
};
use crate::hir::{
    AssignOp, BinaryOp, Body, BodyId, DefKind, ExprId, ExprKind, ForPat, Literal, LocalId,
    LocalKind, Res, StmtId, StmtKind, StrPart, UnaryOp,
};
use crate::ty::{TyId, TyKind};

/// Why checks don't narrow a local where it's read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unnarrowed {
    /// A lambda assigns it.
    AssignedByLambda,
    /// It's a `let mut` local of the code around the lambda being checked.
    OutsideLambda,
}

/// What the surrounding code does with an expression's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Expect {
    /// Nothing: the expression is a statement, so its value is thrown away.
    Discard,
    /// The value is used, but nothing says what its type should be.
    Infer,
    /// The value must have this type.
    Has(TyId),
}

pub(super) struct BodyChecker<'c, 'h> {
    pub(super) cx: &'c mut Checker<'h>,
    pub(super) body: &'h Body,
    pub(super) types: BodyTypes,
    /// The result type `return` must match.
    pub(super) ret: TyId,
    /// The function's name, for messages; `None` in scripts and constructors.
    pub(super) fn_name: Option<String>,
    /// The `xs.enumerate()` call a `for` loop is iterating, the one place it's allowed.
    pub(super) loop_enumerate: Option<ExprId>,
    /// What's known about the locals here (§3.4).
    pub(super) facts: Facts,
    /// The type of `self`, in methods and constructors.
    pub(super) self_ty: Option<TyId>,
    /// Reads of nullable `let mut` fields by span, which can't be smart-cast (§3.4).
    pub(super) mutable_fields: FxHashMap<Span, String>,
    /// Reads of nullable locals that checks can't narrow because of a lambda, by span.
    pub(super) unnarrowed_locals: FxHashMap<Span, (String, Unnarrowed)>,
    /// The type each `is` expression narrows its value to when it passes.
    pub(super) test_narrowing: FxHashMap<ExprId, TyId>,
    /// Where the body runs (§3.10).
    pub(super) context: Context,
    /// The calls written after `await`.
    pub(super) awaited: FxHashSet<ExprId>,
    /// The calls of functions that yield.
    pub(super) yielding_calls: FxHashSet<ExprId>,
    /// `let`s without a type whose initial value made them `Int`, with that value.
    inferred_ints: FxHashMap<LocalId, ExprId>,
    /// The value being assigned to one of `inferred_ints`, for the help when it's a `Number`.
    int_assignment: Option<(Span, LocalId)>,
    /// The lambdas enclosing the expression being checked, innermost last.
    pub(super) lambdas: Vec<super::lambda::LambdaFrame>,
    /// `Result`s already reported as the wrong type, which aren't reported again for where
    /// they are.
    pub(super) mismatched_results: FxHashSet<ExprId>,
    /// The scopes `own`, `on` and `defer` can register on here, innermost last (§3.14).
    pub(super) scopes: Vec<super::lifetimes::ScopeFrame>,
}

impl<'c, 'h> BodyChecker<'c, 'h> {
    pub(super) fn new(cx: &'c mut Checker<'h>, body: &'h Body) -> Self {
        let error = cx.tcx.error;
        let unit = cx.tcx.unit;
        Self {
            cx,
            body,
            types: BodyTypes {
                expr_tys: vec![error; body.expr_count()],
                local_tys: vec![error; body.local_count()],
                calls: FxHashMap::default(),
                loops: FxHashMap::default(),
                exhaustive: FxHashSet::default(),
                unreachable: FxHashSet::default(),
                casts: FxHashMap::default(),
                fields: FxHashMap::default(),
                upcasts: FxHashSet::default(),
                non_null_members: FxHashSet::default(),
                member_refs: FxHashMap::default(),
                type_tests: FxHashMap::default(),
                tries: FxHashMap::default(),
                result_maps: FxHashMap::default(),
                throws: FxHashMap::default(),
                owns: FxHashMap::default(),
                stmt_scopes: FxHashMap::default(),
            },
            ret: unit,
            fn_name: None,
            loop_enumerate: None,
            facts: Facts::default(),
            self_ty: None,
            mutable_fields: FxHashMap::default(),
            unnarrowed_locals: FxHashMap::default(),
            test_narrowing: FxHashMap::default(),
            context: Context::Shared,
            awaited: FxHashSet::default(),
            yielding_calls: FxHashSet::default(),
            inferred_ints: FxHashMap::default(),
            int_assignment: None,
            lambdas: Vec::new(),
            mismatched_results: FxHashSet::default(),
            scopes: Vec::new(),
        }
    }

    pub(super) fn finish(self) -> BodyTypes {
        self.types
    }

    pub(super) fn set_local(&mut self, local: LocalId, ty: TyId) {
        self.types.local_tys[local.index()] = ty;
    }

    pub(super) fn error(&mut self, diagnostic: Diagnostic) {
        self.cx.error(diagnostic);
    }

    pub(super) fn show(&self, ty: TyId) -> String {
        self.cx.show(ty)
    }

    pub(super) fn span(&self, expr: ExprId) -> Span {
        self.body.expr(expr).span
    }

    pub(super) fn kind(&self, ty: TyId) -> &TyKind {
        self.cx.tcx.kind(ty)
    }

    pub(super) fn is_error(&self, ty: TyId) -> bool {
        self.cx.tcx.is_error(ty)
    }

    fn is_unit(&self, ty: TyId) -> bool {
        ty == self.cx.tcx.unit
    }

    pub(super) fn is_never(&self, ty: TyId) -> bool {
        ty == self.cx.tcx.never
    }

    // ---- roots ----------------------------------------------------------------------------

    /// A function's or script's block. A function without a result type mustn't end in a value.
    pub(super) fn fn_body(&mut self, root: ExprId) {
        if !self.is_unit(self.ret) {
            let ret = self.ret;
            self.expr(root, Expect::Has(ret));
            return;
        }
        self.expr(root, Expect::Discard);
        let ExprKind::Block {
            tail: Some(tail), ..
        } = self.body.expr(root).kind
        else {
            return;
        };
        let ty = self.types.expr(tail);
        if self.is_unit(ty) || self.is_never(ty) || self.is_error(ty) {
            return;
        }
        let span = self.span(tail);
        let shown = self.show(ty);
        let diagnostic = match &self.fn_name {
            Some(name) => Diagnostic::error(
                VALUE_IN_UNIT_FN,
                span,
                format!("`{name}` has no result type, but its body ends in a value"),
            )
            .with_label(span, format!("this is {}", A(&shown)))
            .with_help(format!(
                "add the result type (`-> {shown}`), or end the expression with `;` to discard it"
            )),
            None => Diagnostic::error(VALUE_IN_UNIT_FN, span, "a script can't end in a value")
                .with_label(span, format!("this is {}", A(&shown)))
                .with_help("end the expression with `;` to discard it"),
        };
        self.error(diagnostic);
    }

    // ---- coercion -------------------------------------------------------------------------

    /// Reports `found` where a value of type `expected` is needed, and returns whether it fits.
    pub(super) fn coerce(&mut self, found: TyId, expected: TyId, span: Span) -> bool {
        let tcx = &self.cx.tcx;
        if tcx.is_subtype(self.cx.hir, found, expected) {
            return true;
        }
        let shown_expected = self.show(expected);
        let shown_found = self.show(found);
        let tcx = &self.cx.tcx;
        let diagnostic = if self.is_unit(found) {
            Diagnostic::error(
                NO_VALUE,
                span,
                format!("expected a value of type `{shown_expected}`, but this has no value"),
            )
            .with_label(span, "this produces no value")
        } else if found != tcx.nil
            && tcx.is_nullable(found)
            && tcx.is_subtype(self.cx.hir, tcx.non_null(found), expected)
        {
            Diagnostic::error(
                MAY_BE_NIL,
                span,
                format!("value of type `{shown_found}` may be nil"),
            )
            .with_label(
                span,
                format!("expected `{shown_expected}`, but this may be nil"),
            )
            .with_help(self.nil_help(span))
        } else if found == tcx.nil {
            Diagnostic::error(
                MISMATCHED_TYPES,
                span,
                format!("expected `{shown_expected}`, found `nil`"),
            )
            .with_label(span, format!("`{shown_expected}` can't be nil"))
            .with_help(format!("use `{shown_expected}?` to allow `nil`"))
        } else {
            let diagnostic = Diagnostic::error(
                MISMATCHED_TYPES,
                span,
                format!("mismatched types: expected `{shown_expected}`, found `{shown_found}`"),
            )
            .with_label(
                span,
                format!("expected `{shown_expected}`, found `{shown_found}`"),
            );
            if found == tcx.number
                && expected == tcx.int
                && let Some((assigned, local)) = self.int_assignment
                && assigned == span
            {
                self.inferred_int_help(diagnostic, local)
            } else if found == tcx.number && expected == tcx.int {
                diagnostic.with_help(
                    "convert it with `.floor()`, `.ceil()`, `.round()` or `.trunc()`; for floor \
                     division, use `a.div(b)`",
                )
            } else if tcx.is_result(found) && !tcx.is_result(expected) {
                diagnostic.with_help(
                    "take the value out: `?` passes the error on (`(r?).f` for a member, since \
                     `r?.f` keeps the error), and `?:` gives a default",
                )
            } else {
                diagnostic
            }
        };
        self.error(diagnostic);
        false
    }

    /// Explains a `Number` assigned to a `let` that is an `Int` only because of its initial
    /// value, where declaring it `Number` is the likely fix.
    fn inferred_int_help(&self, diagnostic: Diagnostic, local: LocalId) -> Diagnostic {
        let Some(&init) = self.inferred_ints.get(&local) else {
            return diagnostic;
        };
        let local = self.body.local(local);
        let name = &local.name;
        let keyword = if local.mutable { "let mut" } else { "let" };
        let value = match &self.body.expr(init).kind {
            ExprKind::Literal(Literal::Int(text)) => text.as_str(),
            _ => "…",
        };
        diagnostic
            .with_label(
                self.span(init),
                format!("`{name}` is an `Int` because of this initial value"),
            )
            .with_help(format!(
                "to let `{name}` hold any number, declare its type: `{keyword} {name}: Number = \
                 {value};`"
            ))
    }

    /// Checks that a condition, or a leaf of one, is a `Bool` (§3.3). Facts come from
    /// [`Self::condition`].
    pub(super) fn check_condition(&mut self, cond: ExprId) {
        let ty = self.expr(cond, Expect::Infer);
        let bool = self.cx.tcx.bool;
        if self.cx.tcx.is_subtype(self.cx.hir, ty, bool) {
            return;
        }
        let span = self.span(cond);
        let shown = self.show(ty);
        let diagnostic = if self.is_unit(ty) {
            Diagnostic::error(
                NO_VALUE,
                span,
                "a condition must be a `Bool`, but this has no value",
            )
            .with_label(span, "this produces no value")
        } else {
            let diagnostic = Diagnostic::error(
                MISMATCHED_TYPES,
                span,
                format!("a condition must be a `Bool`, found `{shown}`"),
            )
            .with_label(span, format!("this is {}", A(&shown)));
            if self.cx.tcx.is_nullable(ty) {
                diagnostic.with_help("to test for nil, compare explicitly: `x != nil`")
            } else {
                diagnostic
            }
        };
        self.error(diagnostic);
    }

    /// How to handle a value that may be nil. Checks don't narrow a `let mut` field, because
    /// anything could change it in between (§3.4).
    fn nil_help(&self, span: Span) -> String {
        if let Some(name) = self.mutable_fields.get(&span) {
            return format!(
                "`{name}` is a `let mut` field, so checks don't narrow it; copy it into a local \
                 first (`let {name} = x.{name};`) and check that"
            );
        }
        match self.unnarrowed_locals.get(&span) {
            Some((name, Unnarrowed::AssignedByLambda)) => format!(
                "a lambda assigns `{name}` and may run at any time, so checks don't narrow it; \
                 copy it into a local first (`let value = {name};`) and check that"
            ),
            Some((name, Unnarrowed::OutsideLambda)) => format!(
                "checks outside a lambda don't hold inside it for the `let mut` local `{name}`, \
                 which may change before the lambda runs; check it inside the lambda"
            ),
            None => "check it first (`if x != nil { … }`), or use `?.` or `?:`".to_owned(),
        }
    }

    /// Reports a nullable operand as possibly nil, and returns whether it was nullable.
    pub(super) fn report_nullable(&mut self, ty: TyId, span: Span) -> bool {
        if !self.cx.tcx.is_nullable(ty) {
            return false;
        }
        let shown = self.show(ty);
        self.error(
            Diagnostic::error(
                MAY_BE_NIL,
                span,
                format!("value of type `{shown}` may be nil"),
            )
            .with_label(span, "this may be nil")
            .with_help(self.nil_help(span)),
        );
        true
    }

    // ---- expressions ----------------------------------------------------------------------

    pub(super) fn expr(&mut self, id: ExprId, expect: Expect) -> TyId {
        let ty = self.expr_kind(id, expect);
        self.types.expr_tys[id.index()] = ty;
        if let Expect::Has(expected) = expect {
            let span = self.span(id);
            if !self.coerce(ty, expected, span) && self.cx.tcx.is_result(ty) {
                self.mismatched_results.insert(id);
            }
            // Luau's tables are invariant, so a collection passed as a collection of a
            // supertype is cast at this one place (§3.2).
            let tcx = &self.cx.tcx;
            if tcx.is_collection(ty)
                && tcx.is_subtype(self.cx.hir, ty, expected)
                && !tcx.same_luau_shape(tcx.non_null(ty), tcx.non_null(expected))
            {
                self.types.upcasts.insert(id);
            }
        }
        ty
    }

    /// Checks an expression with an expectation that may still mention type parameters being
    /// inferred, without comparing the result against it.
    pub(super) fn expr_uncoerced(&mut self, id: ExprId, expect: Expect) -> TyId {
        let ty = self.expr_kind(id, expect);
        self.types.expr_tys[id.index()] = ty;
        ty
    }

    fn expr_kind(&mut self, id: ExprId, expect: Expect) -> TyId {
        let span = self.span(id);
        let tcx = &self.cx.tcx;
        let body = self.body;
        match &body.expr(id).kind {
            ExprKind::Missing | ExprKind::Super => tcx.error,
            ExprKind::SelfRef => match self.self_ty {
                Some(ty) => self.read_place(id, &super::flow::Place::SelfRef, ty),
                None => self.cx.tcx.error,
            },
            ExprKind::Literal(literal) => match literal {
                Literal::Int(_) => tcx.int,
                Literal::Number(_) => tcx.number,
                Literal::String(_) => tcx.string,
                Literal::Bool(_) => tcx.bool,
                Literal::Nil => tcx.nil,
            },
            ExprKind::String(parts) => {
                for part in parts {
                    if let StrPart::Expr(part) = *part {
                        let ty = self.expr(part, Expect::Infer);
                        self.check_interpolated(ty, self.span(part));
                    }
                }
                self.cx.tcx.string
            }
            ExprKind::Path { res, .. } => self.path(id, *res, span, expect),
            ExprKind::Lambda {
                params,
                ret,
                body: lambda_body,
            } => self.lambda(id, params, ret.as_ref(), *lambda_body, expect),
            ExprKind::Field {
                base,
                name,
                name_span,
                safe,
                ..
            } => self.field(Access {
                id,
                base: *base,
                name,
                name_span: *name_span,
                safe: *safe,
            }),
            ExprKind::Call { callee, args } => self.call(id, *callee, args, expect),
            ExprKind::Index { base, index } => self.index(*base, *index),
            ExprKind::Await(inner) => self.await_expr(id, *inner, expect),
            ExprKind::Own(inner) => self.own_expr(id, *inner, expect),
            ExprKind::NonNull(inner) => self.non_null(*inner),
            ExprKind::Try(inner) => self.try_expr(id, *inner),
            ExprKind::Is {
                expr: inner, ty, ..
            } => self.is_expr(id, *inner, ty),
            ExprKind::Unary { op, expr } => self.unary(*op, *expr),
            ExprKind::Binary { op, lhs, rhs } => self.binary(id, *op, *lhs, *rhs, expect),
            ExprKind::Range { start, end, .. } => {
                let int = tcx.int;
                self.expr(*start, Expect::Has(int));
                self.expr(*end, Expect::Has(int));
                self.cx.tcx.error
            }
            ExprKind::Array(elems) => self.array(elems, expect, span),
            ExprKind::Block { stmts, tail } => self.block(stmts, *tail, expect, span),
            ExprKind::If {
                cond,
                then,
                else_branch,
            } => self.if_expr(*cond, *then, *else_branch, expect, span),
            ExprKind::When { subject, arms } => self.when(id, *subject, arms, expect, span),
            ExprKind::Specialize { subject, arms } => self.specialize(*subject, arms, expect),
            ExprKind::Return(value) => {
                self.return_expr(*value, span);
                self.cx.tcx.never
            }
            ExprKind::Break | ExprKind::Continue => tcx.never,
        }
    }

    fn check_interpolated(&mut self, ty: TyId, span: Span) {
        let inner = self.cx.tcx.non_null(ty);
        match self.kind(inner) {
            TyKind::Int
            | TyKind::Number
            | TyKind::String
            | TyKind::Bool
            | TyKind::Nil
            | TyKind::Never
            | TyKind::Error => {}
            TyKind::Unit => self.error(
                Diagnostic::error(NO_VALUE, span, "this produces no value to interpolate")
                    .with_label(span, "this produces no value"),
            ),
            _ => {
                let shown = self.show(ty);
                self.error(
                    Diagnostic::error(
                        NOT_INTERPOLATABLE,
                        span,
                        format!("{} can't be interpolated into a string", A(&shown)),
                    )
                    .with_label(span, format!("this is {}", A(&shown)))
                    .with_help(
                        "only `Int`, `Number`, `String` and `Bool` values, or nullable ones, can \
                         be interpolated",
                    ),
                );
            }
        }
    }

    /// A constant `let` of the script, read from an item: its declared or inferred type. The
    /// script is checked before the items, so the type is known.
    fn script_const(&self, script: BodyId, local: LocalId) -> TyId {
        self.cx
            .bodies
            .get(&script)
            .map_or(self.cx.tcx.error, |types| types.local(local))
    }

    /// A name used as a value.
    fn path(&mut self, id: ExprId, res: Res, span: Span, expect: Expect) -> TyId {
        let def = match res {
            Res::Local(local) => return self.read_local(id, local),
            Res::Error => return self.cx.tcx.error,
            Res::ScriptConst { script, local } => return self.script_const(script, local),
            Res::Def(def) => def,
        };
        let name = self.cx.hir.path(def);
        let (message, help) = match &self.cx.hir.def(def).kind {
            DefKind::Global(global) => {
                self.check_engine_use(def, span);
                return self.cx.lower_ty(&global.ty);
            }
            DefKind::Fn(f) if !f.is_method() => return self.fn_value(def, span, expect),
            DefKind::Fn(_) => (
                format!("`{name}` is a method; methods aren't values"),
                "wrap the call in a lambda: `|x| self.method(x)`".to_owned(),
            ),
            DefKind::Class(_) if self.is_service(def) => return self.service_value(def, span),
            DefKind::Class(_) => (
                format!("`{name}` is a class, not a value"),
                format!("call it to construct one: `{name}(…)`"),
            ),
            _ => return self.cx.tcx.error,
        };
        self.error(
            Diagnostic::error(NOT_A_VALUE, span, message)
                .with_label(span, "used as a value here")
                .with_help(help),
        );
        self.cx.tcx.error
    }

    fn unary(&mut self, op: UnaryOp, operand: ExprId) -> TyId {
        let ty = self.expr(operand, Expect::Infer);
        if op == UnaryOp::Neg
            && let Some(negated) = self.engine_negate(ty)
        {
            return negated;
        }
        let span = self.span(operand);
        let tcx = &self.cx.tcx;
        let (ok, symbol, wants) = match op {
            UnaryOp::Neg => (tcx.is_numeric(ty), "-", "a number"),
            UnaryOp::Not => (ty == tcx.bool, "!", "a `Bool`"),
        };
        if ok || self.is_error(ty) || self.is_never(ty) {
            return if op == UnaryOp::Not {
                self.cx.tcx.bool
            } else {
                ty
            };
        }
        let inner = self.cx.tcx.non_null(ty);
        let inner_ok = match op {
            UnaryOp::Neg => self.cx.tcx.is_numeric(inner),
            UnaryOp::Not => inner == self.cx.tcx.bool,
        };
        if !(inner_ok && self.report_nullable(ty, span)) {
            let shown = self.show(ty);
            self.error(
                Diagnostic::error(
                    INVALID_OPERANDS,
                    span,
                    format!("cannot apply `{symbol}` to `{shown}`"),
                )
                .with_label(span, format!("this is {}", A(&shown)))
                .with_help(format!("`{symbol}` takes {wants}")),
            );
        }
        self.cx.tcx.error
    }

    fn binary(
        &mut self,
        id: ExprId,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        expect: Expect,
    ) -> TyId {
        let is_comparison = |op: BinaryOp| {
            matches!(
                op,
                BinaryOp::Eq
                    | BinaryOp::Ne
                    | BinaryOp::Lt
                    | BinaryOp::Le
                    | BinaryOp::Gt
                    | BinaryOp::Ge
            )
        };
        // `a < b < c` was reported by the parser; its operand types say nothing more.
        if is_comparison(op)
            && matches!(self.body.expr(lhs).kind, ExprKind::Binary { op, .. } if is_comparison(op))
        {
            self.expr(lhs, Expect::Infer);
            self.expr(rhs, Expect::Infer);
            return self.cx.tcx.bool;
        }
        match op {
            BinaryOp::And | BinaryOp::Or => self.logical_value(id),
            BinaryOp::Eq | BinaryOp::Ne => {
                let a = self.expr(lhs, Expect::Infer);
                let b = self.expr(rhs, Expect::Infer);
                self.check_comparable((lhs, a), (rhs, b));
                self.cx.tcx.bool
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                let a = self.expr(lhs, Expect::Infer);
                let b = self.expr(rhs, Expect::Infer);
                self.check_ordered(op, (a, self.span(lhs)), (b, self.span(rhs)));
                self.cx.tcx.bool
            }
            BinaryOp::Elvis => self.elvis(lhs, rhs, expect),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => {
                let a = self.expr(lhs, Expect::Infer);
                let b = self.expr(rhs, Expect::Infer);
                self.arithmetic(op, (a, self.span(lhs)), (b, self.span(rhs)))
            }
        }
    }

    /// The result of an arithmetic operator (§3.1): `Int` for `Int op Int` except `/`, else
    /// `Number`.
    pub(super) fn arithmetic(
        &mut self,
        op: BinaryOp,
        (a, span_a): (TyId, Span),
        (b, span_b): (TyId, Span),
    ) -> TyId {
        let tcx = &self.cx.tcx;
        if self.is_error(a) || self.is_error(b) || self.is_never(a) || self.is_never(b) {
            return tcx.error;
        }
        if tcx.is_numeric(a) && tcx.is_numeric(b) {
            return if op != BinaryOp::Div && a == tcx.int && b == tcx.int {
                tcx.int
            } else {
                tcx.number
            };
        }
        if let Some(ty) = self.engine_binary(op, a, b) {
            return ty;
        }
        let tcx = &self.cx.tcx;
        let (inner_a, inner_b) = (tcx.non_null(a), tcx.non_null(b));
        if tcx.is_numeric(inner_a) && tcx.is_numeric(inner_b) {
            let reported_a = self.report_nullable(a, span_a);
            let reported_b = self.report_nullable(b, span_b);
            if reported_a || reported_b {
                return self.cx.tcx.error;
            }
        }
        let tcx = &self.cx.tcx;
        let span = Span::new(span_a.file(), span_a.start()..span_b.end());
        let (shown_a, shown_b) = (self.show(a), self.show(b));
        let symbol = op.as_str();
        let mut diagnostic = Diagnostic::error(
            INVALID_OPERANDS,
            span,
            format!("cannot apply `{symbol}` to `{shown_a}` and `{shown_b}`"),
        )
        .with_label(span_a, format!("this is {}", A(&shown_a)))
        .with_label(span_b, format!("this is {}", A(&shown_b)));
        diagnostic = if op == BinaryOp::Add && a == tcx.string && b == tcx.string {
            diagnostic.with_help("join strings with interpolation: `\"${a}${b}\"`")
        } else {
            diagnostic.with_help(format!("`{symbol}` takes two numbers"))
        };
        self.error(diagnostic);
        self.cx.tcx.error
    }

    fn check_ordered(
        &mut self,
        op: BinaryOp,
        (a, span_a): (TyId, Span),
        (b, span_b): (TyId, Span),
    ) {
        let tcx = &self.cx.tcx;
        let ok = |x: TyId, y: TyId| {
            (tcx.is_numeric(x) && tcx.is_numeric(y)) || (x == tcx.string && y == tcx.string)
        };
        if ok(a, b) || [a, b].iter().any(|&t| tcx.is_error(t) || t == tcx.never) {
            return;
        }
        if ok(tcx.non_null(a), tcx.non_null(b)) {
            let reported_a = self.report_nullable(a, span_a);
            if self.report_nullable(b, span_b) || reported_a {
                return;
            }
        }
        let span = Span::new(span_a.file(), span_a.start()..span_b.end());
        let (shown_a, shown_b) = (self.show(a), self.show(b));
        let symbol = op.as_str();
        self.error(
            Diagnostic::error(
                INVALID_OPERANDS,
                span,
                format!("cannot compare `{shown_a}` and `{shown_b}` with `{symbol}`"),
            )
            .with_label(span_a, format!("this is {}", A(&shown_a)))
            .with_label(span_b, format!("this is {}", A(&shown_b)))
            .with_help(format!("`{symbol}` compares two numbers or two strings")),
        );
    }

    /// Checks that `==` between the two types can be true (§3.3).
    pub(super) fn check_comparable(&mut self, (lhs, a): (ExprId, TyId), (rhs, b): (ExprId, TyId)) {
        let (span_a, span_b) = (self.span(lhs), self.span(rhs));
        let hir = self.cx.hir;
        let tcx = &self.cx.tcx;
        if [a, b].iter().any(|&t| tcx.is_error(t) || t == tcx.never) {
            return;
        }
        for (ty, span) in [(a, span_a), (b, span_b)] {
            if self.is_unit(ty) {
                self.error(
                    Diagnostic::error(NO_VALUE, span, "this produces no value to compare")
                        .with_label(span, "this produces no value"),
                );
                return;
            }
        }
        let nil = tcx.nil;
        // An `Unknown` may be nil too.
        let may_be_nil = |ty: TyId| tcx.is_nullable(ty) || ty == tcx.unknown;
        if (a == nil && may_be_nil(b)) || (b == nil && may_be_nil(a)) {
            return;
        }
        for ((side, ty, span), (other, other_span)) in [
            ((lhs, a, span_a), (b, span_b)),
            ((rhs, b, span_b), (a, span_a)),
        ] {
            if other == nil && ty != nil && !tcx.is_nullable(ty) {
                let shown = self.show(ty);
                // A nullable local that a smart cast made non-nil only warns (Q53).
                let place = self.place_of(side);
                let narrowed = place.is_some_and(|(_, declared)| self.cx.tcx.is_nullable(declared));
                if narrowed {
                    self.error(
                        Diagnostic::warning(
                            NARROWED_NIL_COMPARISON,
                            other_span,
                            "this comparison is always the same: the value isn't nil here",
                        )
                        .with_label(
                            span,
                            format!("this is {} here, after earlier checks", A(&shown)),
                        )
                        .with_label(other_span, "compared with `nil` here")
                        .with_help("remove the comparison"),
                    );
                    return;
                }
                self.error(
                    Diagnostic::error(
                        INVALID_COMPARISON,
                        other_span,
                        format!(
                            "{} is never nil, so this comparison is always the same",
                            A(&shown)
                        ),
                    )
                    .with_label(span, format!("this is {}, which can't be nil", A(&shown)))
                    .with_label(other_span, "compared with `nil` here"),
                );
                return;
            }
        }
        let (x, y) = (tcx.non_null(a), tcx.non_null(b));
        let related = tcx.is_subtype(hir, x, y) || tcx.is_subtype(hir, y, x);
        if !related {
            let (shown_a, shown_b) = (self.show(a), self.show(b));
            let span = Span::new(span_a.file(), span_a.start()..span_b.end());
            self.error(
                Diagnostic::error(
                    INVALID_COMPARISON,
                    span,
                    format!("cannot compare `{shown_a}` with `{shown_b}`"),
                )
                .with_label(span_a, format!("this is {}", A(&shown_a)))
                .with_label(span_b, format!("this is {}", A(&shown_b)))
                .with_note("values of these types are never equal"),
            );
        }
    }

    fn array(&mut self, elems: &[ExprId], expect: Expect, span: Span) -> TyId {
        if let Expect::Has(expected) = expect {
            let wanted = self.cx.tcx.non_null(expected);
            match *self.kind(wanted) {
                TyKind::Array(elem) | TyKind::MutArray(elem) => {
                    for &e in elems {
                        self.expr(e, Expect::Has(elem));
                    }
                    return self.cx.tcx.intern(TyKind::MutArray(elem));
                }
                TyKind::Error => {
                    for &e in elems {
                        self.expr(e, Expect::Infer);
                    }
                    return expected;
                }
                _ => {
                    for &e in elems {
                        self.expr(e, Expect::Infer);
                    }
                    let shown = self.show(expected);
                    self.error(
                        Diagnostic::error(
                            MISMATCHED_TYPES,
                            span,
                            format!("mismatched types: expected `{shown}`, found an array"),
                        )
                        .with_label(span, format!("expected `{shown}`")),
                    );
                    return expected;
                }
            }
        }
        if elems.is_empty() {
            self.error(
                Diagnostic::error(CANNOT_INFER, span, "cannot infer the element type of `[]`")
                    .with_label(span, "the element type isn't known")
                    .with_help("annotate it, for example `let xs: MutArray<Int> = [];`"),
            );
            return self.cx.tcx.error;
        }
        let mut joined: Option<TyId> = None;
        for &e in elems {
            let ty = self.expr(e, Expect::Infer);
            let e_span = self.span(e);
            if self.is_unit(ty) {
                self.error(
                    Diagnostic::error(NO_VALUE, e_span, "array elements must be values")
                        .with_label(e_span, "this produces no value"),
                );
                joined = Some(self.cx.tcx.error);
                continue;
            }
            joined = match joined {
                None => Some(ty),
                Some(prev) => match self.cx.tcx.join(self.cx.hir, prev, ty) {
                    Some(ty) => Some(ty),
                    None => {
                        let (shown_prev, shown) = (self.show(prev), self.show(ty));
                        self.error(
                            Diagnostic::error(
                                CANNOT_INFER,
                                e_span,
                                format!(
                                    "array elements have incompatible types `{shown_prev}` and \
                                     `{shown}`"
                                ),
                            )
                            .with_label(e_span, format!("this is {}", A(&shown)))
                            .with_help("annotate the array's type"),
                        );
                        Some(self.cx.tcx.error)
                    }
                },
            };
        }
        let elem = joined.unwrap_or(self.cx.tcx.error);
        if self.cx.tcx.is_nullable(elem) {
            self.error(
                Diagnostic::error(NULLABLE_ELEMENT, span, "array elements can't be nil")
                    .with_label(span, "this array contains `nil`")
                    .with_note("a `nil` in an array leaves a hole that breaks its length"),
            );
            return self.cx.tcx.error;
        }
        self.cx.tcx.intern(TyKind::MutArray(elem))
    }

    fn return_expr(&mut self, value: Option<ExprId>, span: Span) {
        if self.lambda_return(value, span) {
            return;
        }
        let ret = self.ret;
        match value {
            Some(value) if self.is_unit(ret) => {
                let ty = self.expr(value, Expect::Infer);
                if self.is_unit(ty) || self.is_never(ty) || self.is_error(ty) {
                    return;
                }
                let value_span = self.span(value);
                let shown = self.show(ty);
                let diagnostic = match &self.fn_name {
                    Some(name) => Diagnostic::error(
                        VALUE_IN_UNIT_FN,
                        value_span,
                        format!("`{name}` has no result type, so `return` can't take a value"),
                    )
                    .with_label(value_span, format!("this is {}", A(&shown)))
                    .with_help(format!("add the result type: `-> {shown}`")),
                    None => Diagnostic::error(
                        VALUE_IN_UNIT_FN,
                        value_span,
                        "a script can't return a value",
                    )
                    .with_label(value_span, format!("this is {}", A(&shown))),
                };
                self.error(diagnostic);
            }
            Some(value) => {
                self.expr(value, Expect::Has(ret));
            }
            None if self.is_unit(ret) || self.is_error(ret) => {}
            None => {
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
    }

    // ---- statements -----------------------------------------------------------------------

    /// Checks a block. Its type is its tail's, or `Never` when a statement always leaves it.
    fn block(
        &mut self,
        stmts: &[StmtId],
        tail: Option<ExprId>,
        expect: Expect,
        span: Span,
    ) -> TyId {
        let mut diverges = false;
        for &stmt in stmts {
            diverges |= self.stmt(stmt);
        }
        let never = self.cx.tcx.never;
        match tail {
            Some(tail) => {
                let ty = self.expr(tail, expect);
                if diverges || self.is_never(ty) {
                    never
                } else if let Expect::Has(expected) = expect {
                    expected
                } else {
                    ty
                }
            }
            None if diverges => never,
            None => match expect {
                Expect::Has(expected) if !self.is_unit(expected) && !self.is_error(expected) => {
                    let shown = self.show(expected);
                    let end = end_of(span);
                    self.error(
                        Diagnostic::error(
                            NO_VALUE,
                            end,
                            format!("expected a value of type `{shown}`, but this block has none"),
                        )
                        .with_label(end, "the block ends without a value")
                        .with_help(format!(
                            "end it with an expression of type `{shown}` (without a `;`), or \
                             `return` one"
                        )),
                    );
                    expected
                }
                _ => self.cx.tcx.unit,
            },
        }
    }

    /// Checks a statement and returns whether it always leaves the block.
    fn stmt(&mut self, id: StmtId) -> bool {
        let body = self.body;
        let stmt = body.stmt(id);
        match &stmt.kind {
            StmtKind::Let { local, ty, init } => {
                let ty = match ty {
                    Some(annotation) => {
                        self.cx.validate_ty(annotation, TyPos::Local);
                        let ty = self.cx.lower_ty(annotation);
                        let init_ty = self.expr(*init, Expect::Has(ty));
                        self.set_local(*local, ty);
                        // `let x: Int? = 5;` holds an `Int` until it's reassigned (Q49).
                        self.assigned(*local, init_ty);
                        ty
                    }
                    None => {
                        let ty = self.let_inferred(*init);
                        if ty == self.cx.tcx.int {
                            self.inferred_ints.insert(*local, *init);
                        }
                        ty
                    }
                };
                self.set_local(*local, ty);
                self.is_never(self.types.expr(*init))
            }
            StmtKind::Assign { target, op, value } => {
                self.assign(*target, *op, *value);
                false
            }
            StmtKind::While {
                cond,
                body: loop_body,
            } => {
                self.enter_loop(&[*cond, *loop_body]);
                let head = self.facts.clone();
                let branches = self.condition(*cond);
                self.facts = branches.when_true;
                self.expr(*loop_body, Expect::Discard);
                // After a loop without `break`, its condition is false (Q52). Luau doesn't see
                // that, so those facts are hidden.
                self.facts = if self.breaks_out(*loop_body) {
                    head
                } else {
                    let mut after = branches.when_false;
                    after.hide_new(&head);
                    after
                };
                false
            }
            StmtKind::For {
                pat,
                iterable,
                body: loop_body,
            } => {
                self.for_loop(id, pat, *iterable);
                self.enter_loop(&[*loop_body]);
                let head = self.facts.clone();
                self.expr(*loop_body, Expect::Discard);
                self.facts = head;
                false
            }
            StmtKind::Expr(expr) => {
                let ty = self.expr(*expr, Expect::Discard);
                self.is_never(ty)
            }
            StmtKind::Scope { until, body: block } => self.scope_stmt(id, *until, *block),
            StmtKind::On { signal, listener } => {
                self.on_stmt(id, *signal, *listener);
                false
            }
            StmtKind::Defer(lambda) => {
                self.defer_stmt(id, *lambda);
                false
            }
        }
    }

    fn let_inferred(&mut self, init: ExprId) -> TyId {
        let ty = self.expr(init, Expect::Infer);
        let span = self.span(init);
        if self.is_unit(ty) {
            self.error(
                Diagnostic::error(
                    NO_VALUE,
                    span,
                    "this produces no value, so there's nothing to bind",
                )
                .with_label(span, "this produces no value"),
            );
            return self.cx.tcx.error;
        }
        if ty == self.cx.tcx.nil {
            self.error(
                Diagnostic::error(CANNOT_INFER, span, "cannot infer the type of `nil`")
                    .with_label(span, "this could be any nullable type")
                    .with_help("annotate it, for example `let x: Int? = nil;`"),
            );
            return self.cx.tcx.error;
        }
        ty
    }

    fn assign(&mut self, target: ExprId, op: AssignOp, value: ExprId) {
        let span = self.span(target);
        let target_ty = self.assign_target(target, span);
        self.types.expr_tys[target.index()] = target_ty;
        let target_local = self.local_of(target);
        let int_local = target_local.filter(|local| self.inferred_ints.contains_key(local));
        let binary = match op {
            AssignOp::Assign => {
                self.int_assignment = int_local.map(|local| (self.span(value), local));
                let value_ty = self.expr(value, Expect::Has(target_ty));
                self.int_assignment = None;
                if let Some(local) = target_local {
                    self.assigned(local, value_ty);
                }
                return;
            }
            AssignOp::Add => BinaryOp::Add,
            AssignOp::Sub => BinaryOp::Sub,
            AssignOp::Mul => BinaryOp::Mul,
            AssignOp::Div => BinaryOp::Div,
            AssignOp::Rem => BinaryOp::Rem,
        };
        // An index reads as `T?` (Q16), so `xs[i] += 1` needs the `nil` case handled first. A
        // local reads as its narrowed type.
        let read = match target_local {
            _ if matches!(self.body.expr(target).kind, ExprKind::Index { .. }) => {
                self.cx.tcx.nullable(target_ty)
            }
            Some(local) => self.read_local(target, local),
            None => target_ty,
        };
        let value_ty = self.expr(value, Expect::Infer);
        let value_span = self.span(value);
        let result = self.arithmetic(binary, (read, span), (value_ty, value_span));
        if !self.is_error(result) {
            let whole = Span::new(span.file(), span.start()..value_span.end());
            self.int_assignment = int_local.map(|local| (whole, local));
            self.coerce(result, target_ty, whole);
            self.int_assignment = None;
            if let Some(local) = target_local {
                self.assigned(local, result);
            }
        }
    }

    /// The type a place holds, after checking that it can be assigned.
    fn assign_target(&mut self, target: ExprId, span: Span) -> TyId {
        let error = self.cx.tcx.error;
        let body = self.body;
        match &body.expr(target).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => {
                let local_def = self.body.local(*local);
                if !local_def.mutable {
                    let (message, help) = match local_def.kind {
                        LocalKind::Param | LocalKind::CtorParam | LocalKind::LambdaParam => (
                            format!("cannot assign to the parameter `{}`", local_def.name),
                            "parameters can't be reassigned; copy it into a `let mut` local",
                        ),
                        LocalKind::For => (
                            format!("cannot assign to the loop variable `{}`", local_def.name),
                            "loop variables can't be reassigned; copy it into a `let mut` local",
                        ),
                        LocalKind::Let => (
                            format!("cannot assign twice to the immutable `{}`", local_def.name),
                            "declare it with `let mut` to allow assignment",
                        ),
                    };
                    let declared = local_def.span;
                    self.error(
                        Diagnostic::error(INVALID_ASSIGNMENT, span, message)
                            .with_label(span, "assigned here")
                            .with_label(declared, "declared here")
                            .with_help(help),
                    );
                }
                self.types.local(*local)
            }
            ExprKind::Path {
                res: Res::ScriptConst { script, local },
                ..
            } => {
                let local_def = self.cx.hir.body(*script).local(*local);
                self.error(
                    Diagnostic::error(
                        INVALID_ASSIGNMENT,
                        span,
                        format!("cannot assign to the script constant `{}`", local_def.name),
                    )
                    .with_label(span, "assigned here")
                    .with_label(local_def.span, "declared here")
                    .with_help(
                        "functions and classes can read a script's constant `let`s but not change \
                         them",
                    ),
                );
                error
            }
            ExprKind::Path {
                res: Res::Def(def), ..
            } => {
                let name = self.cx.hir.path(*def);
                match &self.cx.hir.def(*def).kind {
                    DefKind::Global(global) if global.mutable => self.cx.lower_ty(&global.ty),
                    kind => {
                        let what = kind.describe();
                        self.error(
                            Diagnostic::error(
                                INVALID_ASSIGNMENT,
                                span,
                                format!("cannot assign to the {what} `{name}`"),
                            )
                            .with_label(span, "this can't be assigned"),
                        );
                        error
                    }
                }
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.expr(*base, Expect::Infer);
                let base_span = self.span(*base);
                match *self.kind(base_ty) {
                    TyKind::MutArray(elem) => {
                        let int = self.cx.tcx.int;
                        self.expr(*index, Expect::Has(int));
                        elem
                    }
                    TyKind::MutMap(key, value) => {
                        self.expr(*index, Expect::Has(key));
                        value
                    }
                    TyKind::Array(_) | TyKind::Map(_, _) => {
                        self.expr(*index, Expect::Infer);
                        let shown = self.show(base_ty);
                        let mutable = match self.kind(base_ty) {
                            TyKind::Array(_) => "MutArray",
                            _ => "MutMap",
                        };
                        self.error(
                            Diagnostic::error(
                                INVALID_ASSIGNMENT,
                                span,
                                format!("cannot modify {}, which is a read-only view", A(&shown)),
                            )
                            .with_label(base_span, format!("this is {}", A(&shown)))
                            .with_help(format!("use {} to modify it", A(mutable))),
                        );
                        error
                    }
                    _ => {
                        self.index(*base, *index);
                        error
                    }
                }
            }
            ExprKind::Field {
                base,
                name,
                name_span,
                safe,
                ..
            } => self.assign_field(Access {
                id: target,
                base: *base,
                name,
                name_span: *name_span,
                safe: *safe,
            }),
            ExprKind::Missing | ExprKind::SelfRef | ExprKind::Super => error,
            ExprKind::Path {
                res: Res::Error, ..
            } => error,
            _ => {
                self.expr(target, Expect::Infer);
                self.error(
                    Diagnostic::error(INVALID_ASSIGNMENT, span, "cannot assign to this expression")
                        .with_label(span, "not a variable, field or element")
                        .with_help("assign to a `let mut` local or an element: `xs[i] = v`"),
                );
                error
            }
        }
    }

    fn for_loop(&mut self, stmt: StmtId, pat: &ForPat, iterable: ExprId) {
        let span = self.span(iterable);
        let int = self.cx.tcx.int;
        let body = self.body;
        let iterated: Option<(LoopKind, Vec<TyId>)> = match &body.expr(iterable).kind {
            ExprKind::Range { start, end, .. } => {
                self.expr(*start, Expect::Has(int));
                self.expr(*end, Expect::Has(int));
                Some((LoopKind::Range, vec![int]))
            }
            _ => {
                self.loop_enumerate = Some(iterable);
                let ty = self.expr(iterable, Expect::Infer);
                self.loop_enumerate = None;
                self.iteration(iterable, ty, span)
            }
        };
        let Some((kind, yields)) = iterated else {
            return;
        };
        self.types.loops.insert(stmt, kind);
        let locals: Vec<LocalId> = match pat {
            ForPat::Single(local) => vec![*local],
            ForPat::Tuple(locals) => locals.clone(),
            ForPat::Missing => return,
        };
        let tuple = matches!(pat, ForPat::Tuple(_));
        if locals.len() == yields.len() && tuple == (yields.len() > 1) {
            for (local, ty) in locals.into_iter().zip(yields) {
                self.set_local(local, ty);
            }
            return;
        }
        let iterated_ty = self.types.expr(iterable);
        let help = match kind {
            LoopKind::Array => {
                "write `for x in xs`, or `for (i, x) in xs.enumerate()` to get each \
                                position too"
            }
            LoopKind::Map => "write `for (key, value) in map`",
            LoopKind::Enumerate => "write `for (i, x) in xs.enumerate()`",
            LoopKind::Range => "write `for i in a..b`",
        };
        let what = match kind {
            LoopKind::Range => "a range yields one number".to_owned(),
            LoopKind::Array => format!("{} yields one element", A(&self.show(iterated_ty))),
            LoopKind::Map => format!("{} yields a key and a value", A(&self.show(iterated_ty))),
            LoopKind::Enumerate => "`enumerate()` yields a position and an element".to_owned(),
        };
        let pat_span = locals
            .iter()
            .map(|&l| self.body.local(l).span)
            .reduce(|a, b| Span::new(a.file(), a.start()..b.end()))
            .unwrap_or(span);
        self.error(
            Diagnostic::error(
                NOT_ITERABLE,
                pat_span,
                format!(
                    "this loop binds {} name{}, but {what} at a time",
                    locals.len(),
                    if locals.len() == 1 { "" } else { "s" }
                ),
            )
            .with_label(pat_span, "bound here")
            .with_help(help),
        );
    }

    /// How a value of type `ty` is iterated, and the types each iteration yields.
    fn iteration(
        &mut self,
        iterable: ExprId,
        ty: TyId,
        span: Span,
    ) -> Option<(LoopKind, Vec<TyId>)> {
        if self.types.call(iterable)
            == Some(super::CallRes::Builtin(crate::builtin::Builtin::Enumerate))
        {
            let ExprKind::Call { callee, .. } = self.body.expr(iterable).kind else {
                return None;
            };
            let ExprKind::Field { base, .. } = self.body.expr(callee).kind else {
                return None;
            };
            let base_ty = self.types.expr(base);
            return match *self.kind(base_ty) {
                TyKind::Array(elem) | TyKind::MutArray(elem) => {
                    Some((LoopKind::Enumerate, vec![self.cx.tcx.int, elem]))
                }
                _ => None,
            };
        }
        match *self.kind(ty) {
            TyKind::Array(elem) | TyKind::MutArray(elem) => Some((LoopKind::Array, vec![elem])),
            TyKind::Map(key, value) | TyKind::MutMap(key, value) => {
                Some((LoopKind::Map, vec![key, value]))
            }
            TyKind::Error | TyKind::Never => None,
            _ => {
                let inner = self.cx.tcx.non_null(ty);
                let iterable_inner = matches!(
                    self.kind(inner),
                    TyKind::Array(_) | TyKind::MutArray(_) | TyKind::Map(..) | TyKind::MutMap(..)
                );
                if !(iterable_inner && self.report_nullable(ty, span)) {
                    let shown = self.show(ty);
                    self.error(
                        Diagnostic::error(
                            NOT_ITERABLE,
                            span,
                            format!("cannot iterate over {}", A(&shown)),
                        )
                        .with_label(span, format!("this is {}", A(&shown)))
                        .with_help("loops iterate over arrays, maps and ranges (`a..b`)"),
                    );
                }
                None
            }
        }
    }
}
