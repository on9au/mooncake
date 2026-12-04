//! Runtime type tests (§3.8, §4.7): `x.__tag == "C"` for tagged classes and
//! `getmetatable(x :: any) == C` for classes with a metatable.

use mooncake_sema::hierarchy::ClassRepr;
use mooncake_sema::hir::DefKind;
use mooncake_sema::{TestKind, TypeTest};
use mooncake_span::Span;

use super::{Block, BodyLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, Type};

/// `value.__tag == "tag"`.
pub(super) fn tag_test(value: Expr, tag: String) -> Expr {
    Expr::binary(BinOp::Eq, Expr::field(value, "__tag"), Expr::string(tag))
}

impl BodyLowerer<'_, '_> {
    /// The Luau condition for `value is T` (or `value !is T` when `negated`), given what the
    /// checker recorded for the test. `value` is saved first if the test reads it more than once
    /// and it isn't a name or a field path.
    pub(super) fn type_test(
        &mut self,
        value: Expr,
        test: &TypeTest,
        negated: bool,
        span: Span,
        out: &mut Block,
    ) -> Result<Expr> {
        match test.kind {
            // `value` is the `Result`'s flag here.
            TestKind::Ok | TestKind::Err => {
                return Ok(Self::flag_test(value, test.kind, negated));
            }
            TestKind::Value(value_test) => {
                return Ok(self.value_test(value, value_test, negated, out));
            }
            TestKind::Class => {}
        }
        let hir = self.file.hir;
        let hierarchy = self.file.typeck.hierarchy();
        let engine = |class| matches!(&hir.def(class).kind, DefKind::Class(c) if c.origin == mooncake_sema::hir::Origin::Extern);
        if let [class] = test.classes[..]
            && engine(class)
        {
            let value = if test.nullable && !is_path(&value) {
                self.stabilize(value, out)
            } else {
                value
            };
            return self.engine_type_test(value, class, test.nullable, negated, span);
        }
        if test.classes.iter().any(|&class| engine(class)) {
            return Err(Unsupported::new(span, "this type test"));
        }
        let tagged = test
            .classes
            .iter()
            .all(|&class| hierarchy.repr(class) == ClassRepr::Tagged);
        let nil_guard = tagged && test.nullable;
        let reads = test.classes.len() + usize::from(nil_guard);
        let value = if reads > 1 && !is_path(&value) {
            self.stabilize(value, out)
        } else {
            value
        };
        let (cmp, join) = if negated {
            (BinOp::Ne, BinOp::And)
        } else {
            (BinOp::Eq, BinOp::Or)
        };
        let tests = test.classes.iter().map(|&class| {
            if tagged {
                Expr::binary(
                    cmp,
                    Expr::field(value.clone(), "__tag"),
                    Expr::string(hir.def(class).name.clone()),
                )
            } else {
                let metatable = Expr::call(
                    Expr::name("getmetatable"),
                    vec![Expr::new(
                        Luau::Cast(Box::new(value.clone()), Type::Named("any")),
                        None,
                    )],
                );
                Expr::binary(cmp, metatable, Expr::name(self.file.value_ref(class)))
            }
        });
        // No class: the test never passes.
        let test_expr = tests
            .reduce(|a, b| Expr::binary(join, a, b))
            .unwrap_or_else(|| Expr::new(Luau::Bool(negated), None));
        Ok(if !nil_guard {
            test_expr
        } else if negated {
            Expr::binary(
                BinOp::Or,
                Expr::binary(BinOp::Eq, value, Expr::nil()),
                test_expr,
            )
        } else {
            Expr::binary(
                BinOp::And,
                Expr::binary(BinOp::Ne, value, Expr::nil()),
                test_expr,
            )
        })
    }
}

/// Whether reading the expression twice gives the same value with no effects in between: a
/// name, or a field path from one.
fn is_path(expr: &Expr) -> bool {
    match &expr.kind {
        Luau::Name(_) => true,
        Luau::Field(base, _) | Luau::Cast(base, _) | Luau::Paren(base) => is_path(base),
        _ => false,
    }
}
