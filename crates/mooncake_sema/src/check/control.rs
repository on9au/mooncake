//! `if`, `when` and `specialize`: joining branch types and facts, and `when` exhaustiveness
//! (§3.3, §3.4, §3.6, §3.8.1).

use mooncake_span::{Diagnostic, Span};
use rustc_hash::FxHashSet;

use super::A;
use super::TestSite;
use super::body::{BodyChecker, Expect};
use super::flow::{BranchEnd, Facts, Place};
use super::type_test::TestUse;
use crate::codes::{CANNOT_INFER, NO_VALUE, NON_EXHAUSTIVE_WHEN, UNREACHABLE_ARM};
use crate::hir::{
    ClassModifier, DefId, DefKind, ExprId, ExprKind, Literal, Origin, SpecializeArm, WhenArm,
    WhenCond,
};
use crate::ty::{TyId, TyKind};

/// What the arms of a `when` have covered so far.
#[derive(Debug, Default)]
struct Coverage {
    true_: bool,
    false_: bool,
    nil: bool,
    else_: bool,
    /// The cases of a sealed subject.
    cases: FxHashSet<DefId>,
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

        // The cases of a sealed subject, which its arms must cover.
        // The cases of a sealed or engine-enum subject, which its arms must cover: the sealed
        // class's leaves or the enum's items.
        let enum_subject = subject_ty.and_then(|(_, ty)| self.enum_class(self.cx.tcx.non_null(ty)));
        let sealed_leaves = subject_ty
            .and_then(|(_, ty)| self.sealed_class(ty))
            .map(|class| self.cx.hierarchy.leaves(class))
            .or_else(|| enum_subject.map(|class| self.enum_items(class)))
            .or_else(|| {
                let (_, ty) = subject_ty?;
                self.cx.tcx.result_sides(ty)?;
                let lang = self.cx.hir.lang;
                Some(lang.ok.into_iter().chain(lang.err).collect())
            });

        let mut coverage = Coverage::default();
        // A valid test of an engine class: the subject is open, so only `else` covers it.
        let mut engine_test = false;
        // A rejected type test, after which coverage isn't reported.
        let mut invalid_test = false;
        let mut arm_facts = Vec::with_capacity(arms.len());
        // Each arm's facts before its conditions, and whether a test in it checks for nil.
        let mut arm_entries: Vec<(Facts, bool)> = Vec::with_capacity(arms.len());
        let body = self.body;
        for arm in arms {
            let arm_span = self.span(arm.body);
            let covered_before = self.covers(
                &coverage,
                subject_ty.map(|(_, ty)| ty),
                sealed_leaves.as_deref(),
            );
            let mut adds_something = false;
            // Each condition is tested when the earlier ones failed; the arm runs if any held.
            let base = self.facts.clone();
            // Whether a type test of this arm checks for nil first.
            let mut guarded = false;
            let mut when_true: Vec<Facts> = Vec::new();
            let mut is_else = false;
            for (index, cond) in arm.conds.iter().enumerate() {
                match cond {
                    WhenCond::Else => {
                        is_else = true;
                        adds_something |= !coverage.else_;
                        coverage.else_ = true;
                    }
                    WhenCond::Is { ty, negated } => {
                        let saved = self.facts.clone();
                        // Without a subject, the resolver reported the test.
                        let Some((subject, subject_ty)) = subject_ty else {
                            invalid_test = true;
                            adds_something = true;
                            when_true.push(saved);
                            continue;
                        };
                        let seen = self.luau_view(subject, subject_ty);
                        let checked = self.type_test(subject, subject_ty, seen, ty, TestUse::Is);
                        let site = TestSite::WhenArm {
                            body: arm.body,
                            cond: index,
                        };
                        self.record_test(site, &checked);
                        // `x == nil or x.__tag ~= "C"` before the `else` is fine for the old
                        // solver; `x ~= nil and x.__tag == "C"` isn't.
                        guarded |= !*negated
                            && checked
                                .test
                                .as_ref()
                                .is_some_and(|test| self.guards_nil(test));
                        match (&checked.test, &sealed_leaves) {
                            (None, _) => {
                                invalid_test = true;
                                adds_something = true;
                            }
                            (Some(test), Some(leaves)) => {
                                let matched = leaves
                                    .iter()
                                    .filter(|leaf| test.classes.contains(leaf) != *negated);
                                for &leaf in matched {
                                    adds_something |= coverage.cases.insert(leaf);
                                }
                                if *negated && self.cx.tcx.is_nullable(subject_ty) {
                                    adds_something |= !std::mem::replace(&mut coverage.nil, true);
                                }
                            }
                            (Some(_), None) => {
                                engine_test = true;
                                adds_something = true;
                            }
                        }
                        if !*negated && let Some(narrowed) = checked.narrowed {
                            let visible = subject_visible
                                && checked
                                    .test
                                    .as_ref()
                                    .is_some_and(|test| self.test_visible(subject, test));
                            self.narrow_tested(subject, narrowed, visible);
                        }
                        when_true.push(std::mem::replace(&mut self.facts, saved));
                        // The later arms see a `Result` that isn't `Ok` as an `Err`.
                        if !*negated
                            && let Some(test) = &checked.test
                            && let Some(complement) = self.result_complement(test.kind, subject_ty)
                        {
                            self.narrow_tested(subject, complement, true);
                        }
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
                            // The subject is tested without the cast its reads get, so a `nil`
                            // arm shows Luau a non-nil smart cast it didn't see before.
                            let place = Place::Local(local);
                            let declared = self.types.local(local);
                            if visible
                                && self.types.expr(*cond) == self.cx.tcx.nil
                                && let Some(fact) = self.facts.get(&place)
                                && !fact.visible
                                && fact.ty == self.cx.tcx.non_null(declared)
                            {
                                self.narrow(place, declared, fact.ty, true);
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
                        let item =
                            enum_subject
                                .and_then(|_| self.enum_item_of(*cond))
                                .filter(|item| {
                                    sealed_leaves.as_ref().is_some_and(|l| l.contains(item))
                                });
                        adds_something |= match (flag, item) {
                            (Some(flag), _) => !std::mem::replace(flag, true),
                            (None, Some(item)) => coverage.cases.insert(item),
                            (None, None) => true,
                        };
                    }
                }
            }
            let entry_facts = base.clone();
            let facts = if is_else {
                base
            } else {
                let mut trues = when_true.into_iter();
                let first = trues.next().unwrap_or_default();
                trues.fold(first, |acc, facts| self.intersect(&acc, &facts))
            };
            arm_facts.push((arm.body, facts));
            arm_entries.push((entry_facts, guarded));
            if covered_before || !adds_something {
                self.types.unreachable.insert(arm.body);
                self.error(
                    Diagnostic::warning(UNREACHABLE_ARM, arm_span, "this arm can never run")
                        .with_label(arm_span, "earlier arms already cover every case it matches")
                        .with_help("remove it"),
                );
            }
        }

        let subject_ty = subject_ty.map(|(_, ty)| ty);
        let covers = self.covers(&coverage, subject_ty, sealed_leaves.as_deref());
        // The last arm of an exhaustive `when` becomes Luau's `else`, where the old solver can't
        // narrow past an earlier test that checked for nil first: its narrowing is hidden there.
        if covers
            && !coverage.else_
            && let Some(last) = arm_facts
                .iter()
                .rposition(|(body, _)| !self.types.unreachable.contains(body))
            && arm_facts[..last]
                .iter()
                .zip(&arm_entries)
                .any(|((body, _), (_, guarded))| *guarded && !self.types.unreachable.contains(body))
        {
            let (entry_facts, _) = &arm_entries[last];
            arm_facts[last].1.hide_new(entry_facts);
        }
        let fallthrough = (!covers).then(|| self.facts.clone());
        let ty = self.branches(&entry, arm_facts, fallthrough, expect, "the arms of `when`");

        if !coverage.else_ && covers {
            self.types.exhaustive.insert(id);
        }
        let must_be_exhaustive =
            expect != Expect::Discard || bool_subject || sealed_leaves.is_some() || engine_test;
        if must_be_exhaustive && !invalid_test && !covers {
            let keyword = Span::new(span.file(), span.start()..span.start() + 4);
            let missing = self.missing_cases(&coverage, subject_ty, engine_test);
            let shown = match subject_ty {
                Some(ty) => format!("`when` over `{}` is not exhaustive", self.show(ty)),
                None => "`when` is not exhaustive".to_owned(),
            };
            let help = if engine_test {
                "engine classes can have subclasses you don't know about; add an `else` arm"
            } else if expect == Expect::Discard {
                "add the missing arms"
            } else {
                "a `when` that produces a value needs an arm for every case; add the missing arms"
            };
            self.error(
                Diagnostic::error(NON_EXHAUSTIVE_WHEN, keyword, shown)
                    .with_label(keyword, format!("missing {missing}"))
                    .with_help(help),
            );
        }
        ty
    }

    /// The sealed class a `when` subject is, nullable or not.
    fn sealed_class(&self, ty: TyId) -> Option<DefId> {
        match self.kind(self.cx.tcx.non_null(ty)) {
            TyKind::Adt { def, .. } => match &self.cx.hir.def(*def).kind {
                DefKind::Class(c)
                    if c.origin == Origin::User && c.modifier == ClassModifier::Sealed =>
                {
                    Some(*def)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the arms so far match every value.
    fn covers(&self, coverage: &Coverage, subject: Option<TyId>, leaves: Option<&[DefId]>) -> bool {
        if coverage.else_ {
            return true;
        }
        let Some(subject) = subject else {
            return false;
        };
        let tcx = &self.cx.tcx;
        let nil = coverage.nil || !tcx.is_nullable(subject);
        if let Some(leaves) = leaves {
            return nil && leaves.iter().all(|leaf| coverage.cases.contains(leaf));
        }
        tcx.non_null(subject) == tcx.bool && coverage.true_ && coverage.false_ && nil
    }

    fn missing_cases(&self, coverage: &Coverage, subject: Option<TyId>, engine: bool) -> String {
        let tcx = &self.cx.tcx;
        let Some(subject) = subject.filter(|_| !engine) else {
            return "an `else` arm".to_owned();
        };
        let mut missing = Vec::new();
        if tcx.is_result(subject) {
            let lang = self.cx.hir.lang;
            for case in lang.ok.into_iter().chain(lang.err) {
                if !coverage.cases.contains(&case) {
                    missing.push(format!("`is {}`", self.cx.hir.def(case).name));
                }
            }
        } else if let Some(class) = self.sealed_class(subject) {
            let mut classes = Vec::new();
            self.missing_classes(class, &coverage.cases, &mut classes);
            missing.extend(
                classes
                    .into_iter()
                    .map(|class| format!("`is {}`", self.cx.hir.def(class).name)),
            );
        } else if let Some(class) = self.enum_class(tcx.non_null(subject)) {
            let items: Vec<DefId> = self
                .enum_items(class)
                .into_iter()
                .filter(|item| !coverage.cases.contains(item))
                .collect();
            const SHOWN: usize = 4;
            for &item in items.iter().take(SHOWN) {
                missing.push(format!("`{}`", self.cx.hir.path(item)));
            }
            if items.len() > SHOWN {
                missing.push(format!("and {} more", items.len() - SHOWN));
            }
        } else if tcx.non_null(subject) == tcx.bool {
            if !coverage.true_ {
                missing.push("`true`".to_owned());
            }
            if !coverage.false_ {
                missing.push("`false`".to_owned());
            }
        } else {
            return "an `else` arm".to_owned();
        }
        if tcx.is_nullable(subject) && !coverage.nil {
            missing.push("`nil`".to_owned());
        }
        format!(
            "case{}: {}",
            if missing.len() == 1 { "" } else { "s" },
            missing.join(", ")
        )
    }

    /// The subclasses of `class` with no case covered, or the uncovered ones below those with
    /// some covered.
    fn missing_classes(&self, class: DefId, covered: &FxHashSet<DefId>, out: &mut Vec<DefId>) {
        let hierarchy = &self.cx.hierarchy;
        for &sub in hierarchy.subclasses(class) {
            let leaves = hierarchy.leaves(sub);
            if leaves.iter().all(|leaf| !covered.contains(leaf)) {
                if !leaves.is_empty() {
                    out.push(sub);
                }
            } else if leaves.iter().any(|leaf| !covered.contains(leaf)) {
                self.missing_classes(sub, covered, out);
            }
        }
    }

    /// `specialize subject { is T => fast, else => generic }` (§3.8.1). Each fast arm sees the
    /// subject as its target; the `else` arm sees it unnarrowed.
    pub(super) fn specialize(
        &mut self,
        subject: ExprId,
        arms: &[SpecializeArm],
        expect: Expect,
    ) -> TyId {
        let subject_ty = self.expr(subject, Expect::Infer);
        let entry = self.facts.clone();
        let mut arm_facts = Vec::with_capacity(arms.len());
        for arm in arms {
            self.facts = entry.clone();
            if let Some(target) = &arm.ty {
                let seen = self.luau_view(subject, subject_ty);
                let checked =
                    self.type_test(subject, subject_ty, seen, target, TestUse::Specialize);
                self.record_test(TestSite::Specialize(arm.body), &checked);
                if let Some(narrowed) = checked.narrowed {
                    let visible = checked
                        .test
                        .as_ref()
                        .is_some_and(|test| self.test_visible(subject, test));
                    self.narrow_tested(subject, narrowed, visible);
                }
            }
            arm_facts.push((arm.body, std::mem::replace(&mut self.facts, entry.clone())));
        }
        // Without an `else` arm, which the parser reported, no arm may run.
        let fallthrough = arms
            .iter()
            .all(|arm| arm.ty.is_some())
            .then(|| entry.clone());
        self.branches(
            &entry,
            arm_facts,
            fallthrough,
            expect,
            "the arms of `specialize`",
        )
    }
}
