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

use super::body::{BodyChecker, Expect};
use crate::hir::{BinaryOp, ExprId, ExprKind, LocalId, Node, Res, StmtKind, UnaryOp};
use crate::ty::TyId;

/// What's known about one local at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fact {
    /// The narrowed type.
    pub(super) ty: TyId,
    /// Whether Luau's refinement sees it in the generated code.
    pub(super) visible: bool,
}

/// The facts at one point of a body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Facts(FxHashMap<LocalId, Fact>);

impl Facts {
    pub(super) fn get(&self, local: LocalId) -> Option<Fact> {
        self.0.get(&local).copied()
    }

    /// Marks every fact that isn't already in `base` as one Luau can't see.
    pub(super) fn hide_new(&mut self, base: &Facts) {
        for (local, fact) in &mut self.0 {
            if base.0.get(local) != Some(fact) {
                fact.visible = false;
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
    /// The type of a local where it's read, recording a cast if Luau can't see its narrowing.
    pub(super) fn read_local(&mut self, expr: ExprId, local: LocalId) -> TyId {
        match self.facts.get(local) {
            Some(fact) => {
                if !fact.visible {
                    self.types.casts.insert(expr, fact.ty);
                }
                fact.ty
            }
            None => self.types.local(local),
        }
    }

    /// Records that `local` has type `ty` from here on.
    pub(super) fn narrow(&mut self, local: LocalId, ty: TyId, visible: bool) {
        if ty == self.types.local(local) || self.is_error(ty) {
            self.facts.0.remove(&local);
        } else {
            self.facts.0.insert(local, Fact { ty, visible });
        }
    }

    /// Updates the facts for an assignment of a value of type `value` to `local` (Q49): a
    /// nullable local holding a non-nil value is narrowed until the next assignment. Luau's old
    /// solver doesn't follow assignments, so the fact is hidden. Assigning `nil` only forgets:
    /// "may be nil" explains a later mistake better than "is nil".
    pub(super) fn assigned(&mut self, local: LocalId, value: TyId) {
        self.facts.0.remove(&local);
        let declared = self.types.local(local);
        let tcx = &self.cx.tcx;
        let non_nil = !tcx.is_nullable(value) && !self.is_error(value) && !self.is_never(value);
        if tcx.is_nullable(declared) && non_nil {
            let narrowed = tcx.non_null(declared);
            self.narrow(local, narrowed, false);
        }
    }

    /// The facts both `a` and `b` hold: each local's types joined, and dropped when they join to
    /// its declared type.
    pub(super) fn intersect(&mut self, a: &Facts, b: &Facts) -> Facts {
        let mut joined = FxHashMap::default();
        for (&local, fa) in &a.0 {
            let Some(fb) = b.0.get(&local) else {
                continue;
            };
            let Some(ty) = self.cx.tcx.join(self.cx.hir, fa.ty, fb.ty) else {
                continue;
            };
            if ty != self.types.local(local) {
                joined.insert(
                    local,
                    Fact {
                        ty,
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
            ExprKind::Binary {
                op: op @ (BinaryOp::Eq | BinaryOp::Ne),
                lhs,
                rhs,
            } => {
                self.expr(expr, Expect::Infer);
                let mut when_true = self.facts.clone();
                let mut when_false = self.facts.clone();
                for (side, other) in [(lhs, rhs), (rhs, lhs)] {
                    let Some(local) = self.local_of(side) else {
                        continue;
                    };
                    let (eq, ne) = self.equality_facts(side, other);
                    let (on_true, on_false) = if op == BinaryOp::Eq {
                        (eq, ne)
                    } else {
                        (ne, eq)
                    };
                    if let Some(ty) = on_true {
                        self.apply(&mut when_true, local, ty, visible);
                    }
                    if let Some(ty) = on_false {
                        self.apply(&mut when_false, local, ty, visible);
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

    fn apply(&mut self, facts: &mut Facts, local: LocalId, ty: TyId, visible: bool) {
        let saved = std::mem::replace(&mut self.facts, std::mem::take(facts));
        self.narrow(local, ty, visible);
        *facts = std::mem::replace(&mut self.facts, saved);
    }

    /// What `side == other` tells about `side`'s local, when equal and when not: `== nil` narrows
    /// to nil or non-nil, and `== v` for a non-nil `v` narrows to non-nil when equal (Q51).
    pub(super) fn equality_facts(
        &self,
        side: ExprId,
        other: ExprId,
    ) -> (Option<TyId>, Option<TyId>) {
        let tcx = &self.cx.tcx;
        let current = self.types.expr(side);
        let other_ty = self.types.expr(other);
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
            self.facts.0.remove(&local);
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
            hoists |= match &body.expr(id).kind {
                ExprKind::Block { stmts, .. } => !stmts.is_empty(),
                ExprKind::If { .. }
                | ExprKind::When { .. }
                | ExprKind::Return(_)
                | ExprKind::Break
                | ExprKind::Continue
                | ExprKind::Field { safe: true, .. } => true,
                ExprKind::Binary {
                    op: BinaryOp::Elvis,
                    ..
                } => true,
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
                    ),
                    ExprKind::Path {
                        res: Res::Def(def), ..
                    } => {
                        self.cx
                            .sigs
                            .get(def)
                            .is_some_and(|sig| sig.ret == self.cx.tcx.never)
                            && Some(*def) != hir.lang.panic
                    }
                    _ => false,
                },
                _ => false,
            };
            !hoists
        });
        hoists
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
                        StmtKind::While { .. } | StmtKind::For { .. } => return None,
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
