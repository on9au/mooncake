//! The null-safe operators `?:` and `?.` (§3.4, M5).

use mooncake_span::{Diagnostic, Span};

use super::A;
use super::body::{BodyChecker, Expect};
use super::flow::{Place, Visibility};
use crate::codes::{CANNOT_INFER, NEVER_NIL};
use crate::hir::ExprId;
use crate::ty::TyId;

impl BodyChecker<'_, '_> {
    /// `a ?: b`: `a` without its nil, or `b`. With a `Never` right side, such as `?: return`, a
    /// local on the left is non-nil from here on.
    pub(super) fn elvis(&mut self, lhs: ExprId, rhs: ExprId, expect: Expect) -> TyId {
        let a = self.expr(lhs, Expect::Infer);
        if self.is_error(a) || self.is_never(a) {
            self.expr(rhs, Expect::Infer);
            return a;
        }
        let lhs_span = self.span(lhs);
        // On a `Result`, the right side stands in for an error (§3.9).
        let result = self.cx.tcx.result_sides(a);
        let inner = match result {
            Some((ok, _)) => {
                if self.mapped_value(lhs, ok).is_none() {
                    self.expr(rhs, Expect::Infer);
                    return self.cx.tcx.error;
                }
                ok
            }
            None => {
                self.warn_never_nil(a, lhs_span, "?:");
                self.cx.tcx.non_null(a)
            }
        };
        let may_fail = result.is_some() || self.cx.tcx.is_nullable(a);
        if let Expect::Has(expected) = expect {
            self.coerce(inner, expected, lhs_span);
        }

        // The right side only runs when the left is nil.
        let entry = self.facts.clone();
        let rhs_expect = match expect {
            Expect::Has(expected) => Expect::Has(expected),
            Expect::Infer | Expect::Discard => Expect::Infer,
        };
        let b = self.expr(rhs, rhs_expect);
        if !may_fail {
            // The right side never runs, so it changes nothing.
            self.facts = entry;
            return inner;
        }
        if self.is_never(b) {
            self.facts = entry;
            // Lowering tests a local by name, so Luau sees that; a field is copied first.
            if let Some((place, declared)) = self.place_of(lhs) {
                let visible = matches!(place, Place::Local(_))
                    && self.divergence(rhs, b) == Some(Visibility::Visible);
                let narrowed = match result {
                    Some((ok, _)) => self.cx.tcx.result(ok, self.cx.tcx.never),
                    None => inner,
                };
                self.narrow(place, declared, narrowed, visible);
            }
            return inner;
        }
        let after = self.facts.clone();
        self.facts = self.intersect(&entry, &after);
        match expect {
            Expect::Has(expected) => expected,
            Expect::Infer | Expect::Discard => match self.cx.tcx.join(self.cx.hir, inner, b) {
                Some(ty) => ty,
                None => {
                    let rhs_span = self.span(rhs);
                    let (shown_a, shown_b) = (self.show(inner), self.show(b));
                    self.error(
                        Diagnostic::error(
                            CANNOT_INFER,
                            rhs_span,
                            format!(
                                "the sides of `?:` have incompatible types `{shown_a}` and \
                                 `{shown_b}`"
                            ),
                        )
                        .with_label(lhs_span, format!("this is {}", A(&self.show(a))))
                        .with_label(rhs_span, format!("this is {}", A(&shown_b)))
                        .with_help("give a default of the left side's type"),
                    );
                    self.cx.tcx.error
                }
            },
        }
    }

    /// `a!!`: `a` without its nil, panicking when it is nil. A place on the left is non-nil from
    /// here on, as after `a ?: panic(…)`.
    pub(super) fn non_null(&mut self, inner: ExprId) -> TyId {
        let a = self.expr(inner, Expect::Infer);
        if self.is_error(a) || self.is_never(a) {
            return a;
        }
        // On a `Result`, `!!` panics on an error (Q62), and a local is `Ok` afterwards.
        if let Some((ok, _)) = self.cx.tcx.result_sides(a) {
            if let Some((place, declared)) = self.place_of(inner) {
                let narrowed = self.cx.tcx.result(ok, self.cx.tcx.never);
                self.narrow(place, declared, narrowed, true);
            }
            return ok;
        }
        self.warn_never_nil(a, self.span(inner), "!!");
        let non_null = self.cx.tcx.non_null(a);
        if self.cx.tcx.is_nullable(a)
            && let Some((place, declared)) = self.place_of(inner)
        {
            // Lowering tests a local by name before an `error`, so Luau sees that; a field is
            // copied first.
            let visible = matches!(place, Place::Local(_));
            self.narrow(place, declared, non_null, visible);
        }
        non_null
    }

    /// Warns that `?:` or `?.` is applied to a value that's never nil (Q50).
    pub(super) fn warn_never_nil(&mut self, ty: TyId, span: Span, operator: &str) {
        if self.cx.tcx.is_nullable(ty) {
            return;
        }
        let shown = self.show(ty);
        let help = match operator {
            "?." => "use `.` instead",
            "!!" => "remove `!!`",
            _ => "remove `?:` and its right side",
        };
        self.error(
            Diagnostic::warning(
                NEVER_NIL,
                span,
                format!("`{operator}` is unnecessary: this value is never nil"),
            )
            .with_label(span, format!("this is {}, which can't be nil", A(&shown)))
            .with_help(help),
        );
    }
}
