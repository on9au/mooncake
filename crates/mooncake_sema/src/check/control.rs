//! `if` and `when`: joining branch types and facts, and `when` exhaustiveness (§3.3, §3.4,
//! §3.6).

use mooncake_span::{Diagnostic, Span};

use super::A;
use super::body::{BodyChecker, Expect};
use super::flow::{BranchEnd, Facts, Place};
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
        let entry = self.facts.clone();
        let branches = self.condition(cond);
        let Some(else_branch) = else_branch else {
            self.facts = branches.when_true;
            let ty = self.expr(then, Expect::Discard);
            let then_end = BranchEnd {
                facts: self.facts.clone(),
                diverges: self.divergence(then, ty),
            };
            let else_end = BranchEnd {
                facts: branches.when_false,
                diverges: None,
            };
            self.facts = self.join_branches(&entry, vec![then_end, else_end]);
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
        let arms = vec![
            (then, branches.when_true),
            (else_branch, branches.when_false),
        ];
        self.branches(&entry, arms, None, expect, "`if` and `else`")
    }

    /// Checks the arms of an `if` or `when`, each starting from its own facts, and returns the
    /// whole expression's type. `fallthrough` is the facts when no arm runs.
    fn branches(
        &mut self,
        entry: &Facts,
        arms: Vec<(ExprId, Facts)>,
        fallthrough: Option<Facts>,
        expect: Expect,
        what: &str,
    ) -> TyId {
        let mut tys = Vec::with_capacity(arms.len());
        let mut ends = Vec::with_capacity(arms.len() + 1);
        for &(arm, ref facts) in &arms {
            self.facts = facts.clone();
            let ty = self.expr(arm, expect);
            tys.push(ty);
            ends.push(BranchEnd {
                facts: self.facts.clone(),
                diverges: self.divergence(arm, ty),
            });
        }
        if let Some(facts) = fallthrough {
            ends.push(BranchEnd {
                facts,
                diverges: None,
            });
        }
        self.facts = self.join_branches(entry, ends);

        let never = self.cx.tcx.never;
        if !tys.is_empty() && tys.iter().all(|&ty| ty == never) {
            return never;
        }
        match expect {
            Expect::Has(expected) => expected,
            Expect::Discard | Expect::Infer => {
                let mut joined: Option<TyId> = None;
                for (&(arm, _), &ty) in arms.iter().zip(&tys) {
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
        let entry = self.facts.clone();
        let bool = self.cx.tcx.bool;
        let bool_subject = subject_ty.is_some_and(|(_, ty)| self.cx.tcx.non_null(ty) == bool);
        // Arms narrow the subject when it's a local that lowering tests directly.
        let subject_local = subject.and_then(|s| self.local_of(s));
        let conds_hoist = arms
            .iter()
            .flat_map(|arm| &arm.conds)
            .any(|cond| match cond {
                WhenCond::Expr(cond) => self.may_hoist(*cond),
                WhenCond::Else | WhenCond::Is { .. } => false,
            });
        let subject_visible =
            subject_local.is_some_and(|local| !self.body.local(local).mutable || !conds_hoist);

        let mut coverage = Coverage::default();
        let mut has_type_test = false;
        let mut arm_facts = Vec::with_capacity(arms.len());
        let body = self.body;
        for arm in arms {
            let arm_span = self.span(arm.body);
            let covered_before = self.covers(&coverage, subject_ty.map(|(_, ty)| ty));
            let mut adds_something = false;
            // Each condition is tested when the earlier ones failed; the arm runs if any held.
            let base = self.facts.clone();
            let mut when_true: Vec<Facts> = Vec::new();
            let mut is_else = false;
            for cond in &arm.conds {
                match cond {
                    WhenCond::Else => {
                        is_else = true;
                        adds_something |= !coverage.else_;
                        coverage.else_ = true;
                    }
                    WhenCond::Is { ty, negated } => {
                        has_type_test = true;
                        adds_something = true;
                        let saved = self.facts.clone();
                        if let Some(subject) = subject.filter(|_| !*negated) {
                            self.narrow_to_type(subject, ty);
                        }
                        when_true.push(std::mem::replace(&mut self.facts, saved));
                    }
                    WhenCond::Expr(cond) => {
                        let Some((subject, subject_ty)) = subject_ty else {
                            let branches = self.condition(*cond);
                            when_true.push(branches.when_true);
                            self.facts = branches.when_false;
                            adds_something = true;
                            continue;
                        };
                        let ty = self.expr(*cond, Expect::Infer);
                        self.check_comparable((subject, subject_ty), (*cond, ty));
                        let mut on_true = self.facts.clone();
                        if let Some(local) = subject_local {
                            let visible = subject_visible && !self.may_hoist(*cond);
                            let (eq, ne) = self.equality_facts(subject, *cond);
                            let saved = self.facts.clone();
                            if let Some(ty) = eq {
                                let declared = self.types.local(local);
                                self.narrow(Place::Local(local), declared, ty, visible);
                                on_true = self.facts.clone();
                                self.facts = saved;
                            }
                            if let Some(ty) = ne {
                                let declared = self.types.local(local);
                                self.narrow(Place::Local(local), declared, ty, visible);
                            }
                        }
                        when_true.push(on_true);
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
            let facts = if is_else {
                base
            } else {
                let mut trues = when_true.into_iter();
                let first = trues.next().unwrap_or_default();
                trues.fold(first, |acc, facts| self.intersect(&acc, &facts))
            };
            arm_facts.push((arm.body, facts));
            if (covered_before || !adds_something) && !has_type_test {
                self.types.unreachable.insert(arm.body);
                self.error(
                    Diagnostic::warning(UNREACHABLE_ARM, arm_span, "this arm can never run")
                        .with_label(arm_span, "earlier arms already cover every case it matches")
                        .with_help("remove it"),
                );
            }
        }

        let covers = self.covers(&coverage, subject_ty.map(|(_, ty)| ty));
        let fallthrough = (!covers).then(|| self.facts.clone());
        let ty = self.branches(&entry, arm_facts, fallthrough, expect, "the arms of `when`");

        if !coverage.else_ && covers {
            self.types.exhaustive.insert(id);
        }
        let must_be_exhaustive = expect != Expect::Discard || bool_subject;
        if must_be_exhaustive && !has_type_test && !covers {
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
