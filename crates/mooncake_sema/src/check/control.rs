//! `if` and `when`: joining branch types and `when` exhaustiveness (§3.3, §3.6).

use mooncake_span::{Diagnostic, Span};

use super::A;
use super::body::{BodyChecker, Expect};
use crate::codes::{CANNOT_INFER, NO_VALUE, NON_EXHAUSTIVE_WHEN, UNREACHABLE_ARM};
use crate::hir::{ExprId, ExprKind, Literal, WhenArm, WhenCond};
use crate::ty::TyId;

/// What the arms of a `when` over a `Bool` or `Bool?` subject have covered so far.
#[derive(Debug, Default)]
struct Coverage {
    true_: bool,
    false_: bool,
    nil: bool,
    else_: bool,
}

impl BodyChecker<'_, '_> {
    pub(super) fn if_expr(
        &mut self,
        cond: ExprId,
        then: ExprId,
        else_branch: Option<ExprId>,
        expect: Expect,
        span: Span,
    ) -> TyId {
        self.condition(cond);
        let Some(else_branch) = else_branch else {
            self.expr(then, Expect::Discard);
            if let Expect::Has(expected) = expect
                && expected != self.cx.tcx.unit
                && !self.is_error(expected)
            {
                let shown = self.show(expected);
                let keyword = Span::new(span.file(), span.start()..span.start() + 2);
                self.error(
                    Diagnostic::error(
                        NO_VALUE,
                        keyword,
                        format!("expected a value of type `{shown}`, but this `if` has no `else`"),
                    )
                    .with_label(
                        keyword,
                        "without `else`, there's no value when the condition is false",
                    )
                    .with_help("add an `else` branch"),
                );
                return expected;
            }
            return self.cx.tcx.unit;
        };
        self.branches(&[then, else_branch], expect, "`if` and `else`")
    }

    /// Checks the branches of an `if` or `when` and returns the whole expression's type.
    fn branches(&mut self, arms: &[ExprId], expect: Expect, what: &str) -> TyId {
        let tys: Vec<TyId> = arms.iter().map(|&arm| self.expr(arm, expect)).collect();
        let never = self.cx.tcx.never;
        if !tys.is_empty() && tys.iter().all(|&ty| ty == never) {
            return never;
        }
        match expect {
            Expect::Has(expected) => expected,
            Expect::Discard | Expect::Infer => {
                let mut joined: Option<TyId> = None;
                for (&arm, &ty) in arms.iter().zip(&tys) {
                    if ty == never {
                        continue;
                    }
                    let Some(prev) = joined else {
                        joined = Some(ty);
                        continue;
                    };
                    match self.cx.tcx.join(self.cx.hir, prev, ty) {
                        Some(ty) => joined = Some(ty),
                        // A statement's arms may disagree: their values are thrown away.
                        None if expect == Expect::Discard => return self.cx.tcx.unit,
                        None => {
                            let span = self.span(arm);
                            let (shown_prev, shown) = (self.show(prev), self.show(ty));
                            self.error(
                                Diagnostic::error(
                                    CANNOT_INFER,
                                    span,
                                    format!(
                                        "{what} have incompatible types `{shown_prev}` and \
                                         `{shown}`"
                                    ),
                                )
                                .with_label(span, format!("this is {}", A(&shown)))
                                .with_help("annotate the type you want, for example on a `let`"),
                            );
                            return self.cx.tcx.error;
                        }
                    }
                }
                joined.unwrap_or(self.cx.tcx.unit)
            }
        }
    }

    pub(super) fn when(
        &mut self,
        id: ExprId,
        subject: Option<ExprId>,
        arms: &[WhenArm],
        expect: Expect,
        span: Span,
    ) -> TyId {
        let subject_ty = subject.map(|subject| (subject, self.expr(subject, Expect::Infer)));
        let bool = self.cx.tcx.bool;
        let bool_subject = subject_ty.is_some_and(|(_, ty)| self.cx.tcx.non_null(ty) == bool);
        let mut coverage = Coverage::default();
        let mut has_type_test = false;
        let body = self.body;
        for arm in arms {
            let arm_span = self.span(arm.body);
            let covered_before = self.covers(&coverage, subject_ty.map(|(_, ty)| ty));
            let mut adds_something = false;
            for cond in &arm.conds {
                match cond {
                    WhenCond::Else => {
                        adds_something |= !coverage.else_;
                        coverage.else_ = true;
                    }
                    WhenCond::Is { .. } => {
                        has_type_test = true;
                        adds_something = true;
                    }
                    WhenCond::Expr(cond) => {
                        let Some((subject, subject_ty)) = subject_ty else {
                            self.condition(*cond);
                            adds_something = true;
                            continue;
                        };
                        let ty = self.expr(*cond, Expect::Infer);
                        let (subject_span, cond_span) = (self.span(subject), self.span(*cond));
                        self.check_comparable(subject_ty, subject_span, ty, cond_span);
                        let flag = match body.expr(*cond).kind {
                            ExprKind::Literal(Literal::Bool(true)) if bool_subject => {
                                Some(&mut coverage.true_)
                            }
                            ExprKind::Literal(Literal::Bool(false)) if bool_subject => {
                                Some(&mut coverage.false_)
                            }
                            ExprKind::Literal(Literal::Nil) => Some(&mut coverage.nil),
                            _ => None,
                        };
                        adds_something |= match flag {
                            Some(flag) => !std::mem::replace(flag, true),
                            None => true,
                        };
                    }
                }
            }
            if (covered_before || !adds_something) && !has_type_test {
                self.types.unreachable.insert(arm.body);
                self.error(
                    Diagnostic::warning(UNREACHABLE_ARM, arm_span, "this arm can never run")
                        .with_label(arm_span, "earlier arms already cover every case it matches")
                        .with_help("remove it"),
                );
            }
        }
        let bodies: Vec<ExprId> = arms.iter().map(|arm| arm.body).collect();
        let ty = self.branches(&bodies, expect, "the arms of `when`");

        if !coverage.else_ && self.covers(&coverage, subject_ty.map(|(_, ty)| ty)) {
            self.types.exhaustive.insert(id);
        }
        let must_be_exhaustive = expect != Expect::Discard || bool_subject;
        if must_be_exhaustive
            && !has_type_test
            && !self.covers(&coverage, subject_ty.map(|(_, ty)| ty))
        {
            let keyword = Span::new(span.file(), span.start()..span.start() + 4);
            let missing = self.missing_cases(&coverage, subject_ty.map(|(_, ty)| ty));
            let shown = match subject_ty {
                Some((_, ty)) => format!("`when` over `{}` is not exhaustive", self.show(ty)),
                None => "`when` is not exhaustive".to_owned(),
            };
            self.error(
                Diagnostic::error(NON_EXHAUSTIVE_WHEN, keyword, shown)
                    .with_label(keyword, format!("missing {missing}"))
                    .with_help(if expect == Expect::Discard {
                        "add the missing arms"
                    } else {
                        "a `when` that produces a value needs an arm for every case; add the \
                         missing arms"
                    }),
            );
        }
        ty
    }

    /// Whether the arms so far match every value.
    fn covers(&self, coverage: &Coverage, subject: Option<TyId>) -> bool {
        if coverage.else_ {
            return true;
        }
        let Some(subject) = subject else {
            return false;
        };
        let tcx = &self.cx.tcx;
        tcx.non_null(subject) == tcx.bool
            && coverage.true_
            && coverage.false_
            && (coverage.nil || !tcx.is_nullable(subject))
    }

    fn missing_cases(&self, coverage: &Coverage, subject: Option<TyId>) -> String {
        let tcx = &self.cx.tcx;
        let Some(subject) = subject.filter(|&s| tcx.non_null(s) == tcx.bool) else {
            return "an `else` arm".to_owned();
        };
        let mut missing = Vec::new();
        if !coverage.true_ {
            missing.push("`true`");
        }
        if !coverage.false_ {
            missing.push("`false`");
        }
        if tcx.is_nullable(subject) && !coverage.nil {
            missing.push("`nil`");
        }
        format!(
            "case{}: {}",
            if missing.len() == 1 { "" } else { "s" },
            missing.join(", ")
        )
    }
}
