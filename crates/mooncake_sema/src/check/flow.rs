//! Flow-sensitive narrowing: smart casts (DESIGN.md §3.4, M5).
//!
//! The checker carries the facts known at the current point of a body: locals whose type is
//! narrower there than declared, such as `x: String` after `x != nil`. Conditions split the
//! facts into the states where they're true and false, branches join them again, and loops and
//! assignments invalidate them.
//!
//! Each fact also records whether Luau's own refinement sees it in the generated code. Uses of a
//! fact Luau can't see are recorded as casts, which lowering writes as `(x :: T)`.

use rustc_hash::{FxHashMap, FxHashSet};

use super::body::{BodyChecker, Expect, Unnarrowed};
use crate::hir::{
    BinaryOp, Body, DefKind, ExprId, ExprKind, LocalId, Node, Res, StmtKind, TypeRef, UnaryOp,
};
use crate::ty::TyId;

/// Something that can be smart-cast (§3.4): a local, `self`, or a `let` field of one of those.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Place {
    Local(LocalId),
    SelfRef,
    Field(Box<Place>, crate::hir::DefId),
    /// `r.value` (`true`) or `r.error` (`false`) of a `Result` place.
    ResultSide(Box<Place>, bool),
}

impl Place {
    /// The local the place is reached through, if any.
    fn root(&self) -> Option<LocalId> {
        match self {
            Place::Local(local) => Some(*local),
            Place::SelfRef => None,
            Place::Field(base, _) | Place::ResultSide(base, _) => base.root(),
        }
    }
}

/// What's known about one place at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fact {
    /// The narrowed type.
    pub(super) ty: TyId,
    /// The declared type, which a fact narrows.
    declared: TyId,
    /// Whether Luau's refinement sees it in the generated code.
    pub(super) visible: bool,
}

/// The facts at one point of a body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Facts(FxHashMap<Place, Fact>);

impl Facts {
    pub(super) fn get(&self, place: &Place) -> Option<Fact> {
        self.0.get(place).copied()
    }

    /// Marks every fact that isn't already in `base` as one Luau can't see.
    pub(super) fn hide_new(&mut self, base: &Facts) {
        for (place, fact) in &mut self.0 {
            if base.0.get(place) != Some(fact) {
                fact.visible = false;
            }
        }
    }

    /// Marks every fact as one Luau can't see.
    pub(super) fn hide_all(&mut self) {
        for fact in self.0.values_mut() {
            fact.visible = false;
        }
    }

    /// After [`Facts::hide_all`]: makes the facts that still say what they said in `before` as
    /// visible as they were there, and leaves the others hidden.
    pub(super) fn reveal_unchanged(&mut self, before: &Facts) {
        for (place, fact) in &mut self.0 {
            if let Some(old) = before.0.get(place)
                && old.ty == fact.ty
                && old.declared == fact.declared
            {
                fact.visible = old.visible;
            }
        }
    }

    /// Forgets every fact about `local` and the fields reached through it.
    fn forget(&mut self, local: LocalId) {
        self.0.retain(|place, _| place.root() != Some(local));
    }

    /// Copies the facts of `outer` that hold whenever a lambda created here runs: those about
    /// `self` and immutable locals, which nothing can change in between.
    pub(super) fn keep_immutable(&mut self, outer: &Facts, body: &Body) {
        for (place, fact) in &outer.0 {
            if place.root().is_none_or(|local| !body.local(local).mutable) {
                self.0.insert(place.clone(), *fact);
            }
        }
    }
}

/// The facts after a condition, depending on its value.
#[derive(Debug, Clone)]
pub(super) struct Branches {
    pub(super) when_true: Facts,
    pub(super) when_false: Facts,
}

/// The end of one branch of an `if` or `when`, for joining.
#[derive(Debug)]
pub(super) struct BranchEnd {
    pub(super) facts: Facts,
    /// Whether the branch never finishes, and if so, whether Luau sees that.
    pub(super) diverges: Option<Visibility>,
}

/// Whether Luau sees something in the generated code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Visibility {
    Visible,
    Hidden,
}

impl BodyChecker<'_, '_> {
    /// The type of a place where it's read, recording a cast if Luau can't see its narrowing.
    pub(super) fn read_place(&mut self, expr: ExprId, place: &Place, declared: TyId) -> TyId {
        match self.facts.get(place) {
            Some(fact) => {
                if !fact.visible {
                    self.types.casts.insert(expr, fact.ty);
                }
                fact.ty
            }
            None => declared,
        }
    }

    /// The type of a local where it's read; see [`Self::read_place`].
    pub(super) fn read_local(&mut self, expr: ExprId, local: LocalId) -> TyId {
        let declared = self.types.local(local);
        let def = self.body.local(local);
        if self.cx.tcx.is_nullable(declared) {
            let outside = self.lambdas.last().is_some_and(|frame| {
                let inside =
                    frame.span.start() <= def.span.start() && def.span.end() <= frame.span.end();
                def.mutable && !inside
            });
            let reason = if def.assigned_by_lambda {
                Some(Unnarrowed::AssignedByLambda)
            } else if outside {
                Some(Unnarrowed::OutsideLambda)
            } else {
                None
            };
            if let Some(reason) = reason {
                let span = self.body.expr(expr).span;
                self.unnarrowed_locals
                    .insert(span, (def.name.clone(), reason));
            }
        }
        self.read_place(expr, &Place::Local(local), declared)
    }

    /// Records that `place`, declared `declared`, has type `ty` from here on.
    pub(super) fn narrow(&mut self, place: Place, declared: TyId, ty: TyId, visible: bool) {
        // A lambda may assign the local at any time.
        let assigned_by_lambda = place
            .root()
            .is_some_and(|local| self.body.local(local).assigned_by_lambda);
        if ty == declared || self.is_error(ty) || assigned_by_lambda {
            self.facts.0.remove(&place);
        } else {
            self.facts.0.insert(
                place,
                Fact {
                    ty,
                    declared,
                    visible,
                },
            );
        }
    }

    /// Updates the facts for an assignment of a value of type `value` to `local` (Q49): a
    /// nullable local holding a non-nil value is narrowed until the next assignment. Luau's old
    /// solver doesn't follow assignments, so the fact is hidden. Assigning `nil` only forgets:
    /// "may be nil" explains a later mistake better than "is nil".
    pub(super) fn assigned(&mut self, local: LocalId, value: TyId) {
        self.facts.forget(local);
        let declared = self.types.local(local);
        let tcx = &self.cx.tcx;
        let non_nil = !tcx.is_nullable(value) && !self.is_error(value) && !self.is_never(value);
        if tcx.is_nullable(declared) && non_nil {
            let narrowed = tcx.non_null(declared);
            self.narrow(Place::Local(local), declared, narrowed, false);
        }
    }

    /// The facts both `a` and `b` hold: each place's types joined, and dropped when they join to
    /// its declared type.
    pub(super) fn intersect(&mut self, a: &Facts, b: &Facts) -> Facts {
        let mut joined = FxHashMap::default();
        for (place, fa) in &a.0 {
            let Some(fb) = b.0.get(place) else {
                continue;
            };
            let Some(ty) = self.cx.tcx.join(self.cx.hir, fa.ty, fb.ty) else {
                continue;
            };
            if ty != fa.declared {
                joined.insert(
                    place.clone(),
                    Fact {
                        ty,
                        declared: fa.declared,
                        visible: fa.visible && fb.visible,
                    },
                );
            }
        }
        Facts(joined)
    }

    /// The facts after branches end: those of the branches that finish, joined. If a branch that
    /// never finishes isn't seen as such by Luau, the facts it contributes by being excluded are
    /// hidden.
    pub(super) fn join_branches(&mut self, entry: &Facts, ends: Vec<BranchEnd>) -> Facts {
        let hidden_exit = ends
            .iter()
            .any(|end| end.diverges == Some(Visibility::Hidden));
        let mut finishing = ends
            .into_iter()
            .filter(|end| end.diverges.is_none())
            .map(|end| end.facts);
        let Some(first) = finishing.next() else {
            return entry.clone();
        };
        let mut joined = finishing.fold(first, |acc, facts| self.intersect(&acc, &facts));
        if hidden_exit {
            joined.hide_new(entry);
        }
        joined
    }

    /// How an expression of type `ty` ends: `None` if it can finish.
    pub(super) fn divergence(&self, expr: ExprId, ty: TyId) -> Option<Visibility> {
        if !self.is_never(ty) {
            return None;
        }
        Some(if self.visibly_diverges(expr) {
            Visibility::Visible
        } else {
            Visibility::Hidden
        })
    }

    // ---- conditions -----------------------------------------------------------------------

    /// Checks the condition of an `if`, `while` or `when` arm and returns the facts after it.
    pub(super) fn condition(&mut self, cond: ExprId) -> Branches {
        let visible = !self.may_hoist(cond);
        self.branches_of(cond, visible, Leaf::Condition)
    }

    /// Checks `a && b` or `a || b` used as a value: the right side sees the left's facts, and
    /// afterwards either may have run.
    pub(super) fn logical_value(&mut self, expr: ExprId) -> TyId {
        let visible = !self.may_hoist(expr);
        let branches = self.branches_of(expr, visible, Leaf::Operand);
        self.facts = self.intersect(&branches.when_true, &branches.when_false);
        self.cx.tcx.bool
    }

    fn branches_of(&mut self, expr: ExprId, visible: bool, leaf: Leaf) -> Branches {
        let body = self.body;
        let bool = self.cx.tcx.bool;
        match body.expr(expr).kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let branches = self.branches_of(inner, visible, leaf);
                self.types.expr_tys[expr.index()] = bool;
                Branches {
                    when_true: branches.when_false,
                    when_false: branches.when_true,
                }
            }
            ExprKind::Binary {
                op: op @ (BinaryOp::And | BinaryOp::Or),
                lhs,
                rhs,
            } => {
                let left = self.branches_of(lhs, visible, Leaf::Operand);
                let (run_rhs, skip_rhs) = if op == BinaryOp::And {
                    (left.when_true, left.when_false)
                } else {
                    (left.when_false, left.when_true)
                };
                self.facts = run_rhs;
                let right = self.branches_of(rhs, visible, Leaf::Operand);
                self.types.expr_tys[expr.index()] = bool;
                if op == BinaryOp::And {
                    Branches {
                        when_true: right.when_true,
                        when_false: self.intersect(&skip_rhs, &right.when_false),
                    }
                } else {
                    Branches {
                        when_true: self.intersect(&skip_rhs, &right.when_true),
                        when_false: right.when_false,
                    }
                }
            }
            ExprKind::Is {
                expr: tested,
                negated,
                ..
            } => {
                self.expr(expr, Expect::Infer);
                let unchanged = self.facts.clone();
                let site = super::TestSite::Is(expr);
                if let (Some(&ty), Some(test)) = (
                    self.test_narrowing.get(&expr),
                    self.types.type_test(site).cloned(),
                ) {
                    let seen = visible && self.test_visible(tested, &test);
                    self.narrow_tested(tested, ty, seen);
                } else if let Some(&ty) = self.test_narrowing.get(&expr) {
                    self.narrow_tested(tested, ty, false);
                }
                let narrowed = std::mem::replace(&mut self.facts, unchanged.clone());
                // A `Result` that isn't `Ok` is an `Err`, and the other way round.
                let mut failed = unchanged;
                let tested_ty = self.types.expr(tested);
                if let Some(test) = self.types.type_test(site).cloned()
                    && let Some(complement) = self.result_complement(test.kind, tested_ty)
                {
                    let saved = std::mem::replace(&mut self.facts, failed);
                    self.narrow_tested(tested, complement, true);
                    failed = std::mem::replace(&mut self.facts, saved);
                }
                if negated {
                    Branches {
                        when_true: failed,
                        when_false: narrowed,
                    }
                } else {
                    Branches {
                        when_true: narrowed,
                        when_false: failed,
                    }
                }
            }
            ExprKind::Binary {
                op: op @ (BinaryOp::Eq | BinaryOp::Ne),
                lhs,
                rhs,
            } => {
                self.expr(expr, Expect::Infer);
                let mut when_true = self.facts.clone();
                let mut when_false = self.facts.clone();
                for (side, other) in [(lhs, rhs), (rhs, lhs)] {
                    let Some((place, declared)) = self.place_of(side) else {
                        continue;
                    };
                    let (eq, ne) = self.equality_facts(side, other);
                    let (on_true, on_false) = if op == BinaryOp::Eq {
                        (eq, ne)
                    } else {
                        (ne, eq)
                    };
                    if let Some(ty) = on_true {
                        self.apply(&mut when_true, place.clone(), declared, ty, visible);
                    }
                    if let Some(ty) = on_false {
                        self.apply(&mut when_false, place.clone(), declared, ty, visible);
                    }
                }
                Branches {
                    when_true,
                    when_false,
                }
            }
            _ => {
                match leaf {
                    Leaf::Condition => self.check_condition(expr),
                    Leaf::Operand => {
                        self.expr(expr, Expect::Has(bool));
                    }
                }
                Branches {
                    when_true: self.facts.clone(),
                    when_false: self.facts.clone(),
                }
            }
        }
    }

    fn apply(&mut self, facts: &mut Facts, place: Place, declared: TyId, ty: TyId, visible: bool) {
        let saved = std::mem::replace(&mut self.facts, std::mem::take(facts));
        self.narrow(place, declared, ty, visible);
        *facts = std::mem::replace(&mut self.facts, saved);
    }

    /// What `side == other` tells about `side`'s local, when equal and when not: `== nil` narrows
    /// to nil or non-nil, and `== v` for a non-nil `v` narrows to non-nil when equal (Q51).
    pub(super) fn equality_facts(
        &self,
        side: ExprId,
        other: ExprId,
    ) -> (Option<TyId>, Option<TyId>) {
        let current = self.types.expr(side);
        let other_ty = self.types.expr(other);
        let tcx = &self.cx.tcx;
        if !tcx.is_nullable(current) || current == tcx.nil {
            return (None, None);
        }
        if other_ty == tcx.nil {
            return (Some(tcx.nil), Some(tcx.non_null(current)));
        }
        let narrowable = !tcx.is_nullable(other_ty)
            && !tcx.is_error(other_ty)
            && other_ty != tcx.never
            && other_ty != tcx.unit;
        if narrowable {
            (Some(tcx.non_null(current)), None)
        } else {
            (None, None)
        }
    }

    /// The local an expression reads, if it's just a local.
    pub(super) fn local_of(&self, expr: ExprId) -> Option<LocalId> {
        match self.body.expr(expr).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => Some(local),
            _ => None,
        }
    }

    /// The place an expression reads and its declared type, if it can be smart-cast: a local,
    /// `self`, or a `let` field of one of those (§3.4).
    pub(super) fn place_of(&mut self, expr: ExprId) -> Option<(Place, TyId)> {
        let body = self.body;
        match body.expr(expr).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => Some((Place::Local(local), self.types.local(local))),
            ExprKind::SelfRef => Some((Place::SelfRef, self.self_ty?)),
            // A `Result` local's `value` or `error`.
            ExprKind::Field {
                base,
                safe: false,
                ref name,
                ..
            } if self.cx.tcx.is_result(self.types.expr(base))
                && (name == "value" || name == "error") =>
            {
                let (base_place, declared) = self.place_of(base)?;
                let (ok, err) = self.cx.tcx.result_sides(declared)?;
                let is_value = name == "value";
                let side = if is_value { ok } else { err };
                Some((Place::ResultSide(Box::new(base_place), is_value), side))
            }
            ExprKind::Field {
                base, safe: false, ..
            } => {
                let field = self.types.field(expr)?;
                let DefKind::Field(f) = &self.cx.hir.def(field).kind else {
                    return None;
                };
                // Engine properties change on their own, even read-only ones.
                let user = self.cx.hir.def(field).parent.is_some_and(|class| {
                    matches!(
                        &self.cx.hir.def(class).kind,
                        DefKind::Class(c) if c.origin == crate::hir::Origin::User
                    )
                });
                if f.mutable || !user {
                    return None;
                }
                let ty = f.ty.clone();
                let (base, _) = self.place_of(base)?;
                let declared = self.cx.lower_ty(&ty);
                Some((Place::Field(Box::new(base), field), declared))
            }
            _ => None,
        }
    }

    // ---- loops ----------------------------------------------------------------------------

    /// Drops the facts of every local assigned inside `exprs`, on entry to a loop.
    pub(super) fn enter_loop(&mut self, exprs: &[ExprId]) {
        let mut assigned = FxHashSet::default();
        for &expr in exprs {
            let body = self.body;
            body.walk(expr, &mut |node| {
                if let Node::Stmt(stmt) = node
                    && let StmtKind::Assign { target, .. } = body.stmt(stmt).kind
                    && let ExprKind::Path {
                        res: Res::Local(local),
                        ..
                    } = body.expr(target).kind
                {
                    assigned.insert(local);
                }
                true
            });
        }
        for local in assigned {
            self.facts.forget(local);
        }
    }

    /// Whether a `break` inside `body` leaves this loop (not a nested one).
    pub(super) fn breaks_out(&self, loop_body: ExprId) -> bool {
        let body = self.body;
        let mut found = false;
        body.walk(loop_body, &mut |node| match node {
            Node::Stmt(stmt) => !matches!(
                body.stmt(stmt).kind,
                StmtKind::While { .. } | StmtKind::For { .. }
            ),
            Node::Expr(expr) => {
                found |= matches!(body.expr(expr).kind, ExprKind::Break);
                !found
            }
        });
        found
    }

    // ---- what lowering does ---------------------------------------------------------------

    /// Whether lowering may need statements for part of `expr`, which can move a test out of
    /// the Luau condition so Luau no longer refines on it. It's conservative: `false` means the
    /// expression certainly lowers to a single Luau expression.
    pub(super) fn may_hoist(&self, expr: ExprId) -> bool {
        let body = self.body;
        let hir = self.cx.hir;
        let mut hoists = false;
        body.walk(expr, &mut |node| {
            let Node::Expr(id) = node else {
                hoists = true;
                return false;
            };
            // A lambda lowers to one function expression, whatever its body needs.
            if matches!(body.expr(id).kind, ExprKind::Lambda { .. }) {
                return false;
            }
            hoists |= match &body.expr(id).kind {
                ExprKind::Block { stmts, .. } => !stmts.is_empty(),
                ExprKind::If { .. }
                | ExprKind::When { .. }
                | ExprKind::Specialize { .. }
                | ExprKind::Return(_)
                | ExprKind::Break
                | ExprKind::Continue
                | ExprKind::Field { safe: true, .. }
                | ExprKind::NonNull(_)
                | ExprKind::Try(_) => true,
                ExprKind::Binary {
                    op: BinaryOp::Elvis,
                    ..
                } => true,
                // A test that reads its value more than once saves a value that isn't a place in a
                // temporary first.
                ExprKind::Is { expr: tested, .. } => !self.is_place_path(*tested),
                ExprKind::Call { callee, .. } => match &body.expr(*callee).kind {
                    ExprKind::Field { name, .. } => matches!(
                        name.as_str(),
                        "find"
                            | "indexOf"
                            | "keys"
                            | "values"
                            | "last"
                            | "removeAt"
                            | "push"
                            | "insert"
                            | "clear"
                            | "remove"
                            // The higher-order methods lower to loops.
                            | "forEach"
                            | "map"
                            | "filter"
                            | "any"
                            | "all"
                            | "findIndex"
                            | "fold"
                            | "sort"
                            // A `Result`'s methods read its two locals, or save a call's.
                            | "ok"
                            | "unwrapOr"
                            | "expect"
                    ),
                    ExprKind::Path {
                        res: Res::Def(def), ..
                    } => {
                        let returns_never = match &hir.def(*def).kind {
                            DefKind::Fn(f) => matches!(
                                f.ret,
                                Some(TypeRef::Path { def: ret, .. }) if Some(ret) == hir.lang.never
                            ),
                            _ => false,
                        };
                        returns_never && Some(*def) != hir.lang.panic
                    }
                    _ => false,
                },
                _ => false,
            };
            !hoists
        });
        hoists
    }

    /// Whether an expression lowers to a local, `self` or a field path from one, which lowering
    /// may read twice without saving it first.
    pub(super) fn is_place_path(&self, expr: ExprId) -> bool {
        match &self.body.expr(expr).kind {
            ExprKind::Path {
                res: Res::Local(_), ..
            }
            | ExprKind::SelfRef => true,
            ExprKind::Field {
                base, safe: false, ..
            } => self.is_place_path(*base),
            _ => false,
        }
    }

    /// Whether the generated code for a `Never` expression visibly ends its block for Luau:
    /// `return`, `break`, `continue` and `panic(…)` do, a user function returning `Never`
    /// doesn't.
    fn visibly_diverges(&self, expr: ExprId) -> bool {
        let body = self.body;
        let never = |e: ExprId| self.types.expr(e) == self.cx.tcx.never;
        match &body.expr(expr).kind {
            ExprKind::Return(_) | ExprKind::Break | ExprKind::Continue => true,
            ExprKind::Call { callee, args } => {
                let is_panic = matches!(
                    body.expr(*callee).kind,
                    ExprKind::Path { res: Res::Def(def), .. } if Some(def) == self.cx.hir.lang.panic
                );
                is_panic || args.iter().any(|&a| never(a) && self.visibly_diverges(a))
            }
            ExprKind::Block { stmts, tail } => {
                let stmt_diverges = stmts.iter().find_map(|&stmt| {
                    let e = match body.stmt(stmt).kind {
                        StmtKind::Let { init, .. } => init,
                        StmtKind::Expr(e) => e,
                        StmtKind::Assign { value, .. } => value,
                        StmtKind::While { .. } | StmtKind::For { .. }
                        // A `scope` block's body runs in a function of its own in Luau.
                        | StmtKind::Scope { .. }
                        | StmtKind::On { .. }
                        | StmtKind::Defer(_) => return None,
                    };
                    never(e).then(|| self.visibly_diverges(e))
                });
                match stmt_diverges {
                    Some(visible) => visible,
                    None => tail.is_some_and(|t| self.visibly_diverges(t)),
                }
            }
            ExprKind::If {
                cond,
                then,
                else_branch,
            } => {
                (never(*cond) && self.visibly_diverges(*cond))
                    || else_branch
                        .is_some_and(|e| self.visibly_diverges(*then) && self.visibly_diverges(e))
            }
            ExprKind::When { subject, arms } => {
                subject.is_some_and(|s| never(s) && self.visibly_diverges(s))
                    || (!arms.is_empty() && arms.iter().all(|arm| self.visibly_diverges(arm.body)))
            }
            ExprKind::Specialize { subject, arms } => {
                (never(*subject) && self.visibly_diverges(*subject))
                    || (!arms.is_empty() && arms.iter().all(|arm| self.visibly_diverges(arm.body)))
            }
            ExprKind::Binary { lhs, rhs, .. } => {
                (never(*lhs) && self.visibly_diverges(*lhs))
                    || (never(*rhs) && self.visibly_diverges(*rhs))
            }
            ExprKind::Unary { expr: inner, .. } => self.visibly_diverges(*inner),
            _ => false,
        }
    }
}

/// How the leaves of a condition are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    /// The whole condition of an `if`, `while` or `when` arm: "a condition must be a `Bool`".
    Condition,
    /// An operand of `&&`, `||` or `!`.
    Operand,
}
