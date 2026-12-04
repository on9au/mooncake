//! The null-safe operators `?:` and `?.` (§4.3).

use mooncake_sema::hir::{ExprId, ExprKind, Node, Res, WhenArm, WhenCond};
use mooncake_sema::{Builtin, Dispatch};

use super::{Block, BodyLowerer, Dest, Result};
use crate::ast::{BinOp, Expr, ExprKind as Luau, Stmt, StmtKind};

impl BodyLowerer<'_, '_> {
    /// `a ?: b`. It becomes `a or b`, except when `a` may be `false` (a `Bool?`), when `b` needs
    /// statements, and when `b` never finishes (`?: return`), which tests `a` with an `if`.
    pub(super) fn elvis(
        &mut self,
        expr: ExprId,
        lhs: ExprId,
        rhs: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let tcx = self.tcx();
        let lhs_ty = self.types.expr(lhs);
        let value = self.lower_expr(lhs, out)?;
        // The right side never runs when the left can't be nil.
        if !tcx.is_nullable(lhs_ty) {
            return Ok(value);
        }
        let nil_test = |value: &Expr| Expr::binary(BinOp::Eq, value.clone(), Expr::nil());

        if self.types.expr(rhs) == tcx.never {
            // `let p = x ?: return;` tests `x` itself, so Luau refines it afterwards too.
            let value = match self.body.expr(lhs).kind {
                ExprKind::Path {
                    res: Res::Local(local),
                    ..
                } => Expr::name(self.local_name(local)),
                _ => self.stabilize(value, out),
            };
            let mut branch = Block::default();
            self.lower_to(rhs, &Dest::Discard, &mut branch)?;
            out.push(Stmt::new(
                StmtKind::If {
                    branches: vec![(nil_test(&value), branch.stmts)],
                    else_body: None,
                },
                Some(self.body.expr(expr).span),
            ));
            return Ok(value);
        }

        // A block default assigns the result itself; anything else is tried as an expression.
        let rhs_is_block = matches!(
            &self.body.expr(rhs).kind,
            ExprKind::Block { stmts, .. } if !stmts.is_empty()
        );
        let mut pre = Block::default();
        let default = if rhs_is_block {
            None
        } else {
            Some(self.lower_expr(rhs, &mut pre)?)
        };
        // `a?.f ?: d`, where `f` can't be nil: `if a ~= nil then a.f else d`.
        if let Some(default) = &default
            && pre.is_empty()
            && self.types.is_non_null_member(lhs)
            && let Luau::IfElse {
                branches,
                else_value,
            } = &value.kind
            && branches.len() == 1
            && matches!(else_value.kind, Luau::Nil)
        {
            return Ok(Expr::new(
                Luau::IfElse {
                    branches: branches.clone(),
                    else_value: Box::new(default.clone()),
                },
                value.span,
            ));
        }
        let may_be_false = tcx.non_null(lhs_ty) == tcx.bool;
        if let Some(default) = &default
            && pre.is_empty()
            && !may_be_false
        {
            return Ok(Expr::binary(BinOp::Or, value, default.clone()));
        }
        let value = self.stabilize(value, out);
        if let Some(default) = &default
            && pre.is_empty()
        {
            return Ok(Expr::new(
                Luau::IfElse {
                    branches: vec![(Expr::binary(BinOp::Ne, value.clone(), Expr::nil()), value)],
                    else_value: Box::new(default.clone()),
                },
                None,
            ));
        }
        // The default needs statements: `local tmp: T` set in an `if`.
        let temp = self.fresh.name("tmp");
        let span = self.body.expr(expr).span;
        let ty = self.luau_type(self.types.expr(expr), span)?;
        out.push(Stmt::new(
            StmtKind::Local {
                name: temp.clone(),
                ty: Some(ty),
                value: None,
            },
            None,
        ));
        let mut else_body = pre;
        match default {
            Some(default) => else_body.push(assign(&temp, default)),
            None => self.block_into(rhs, &Dest::Assign(temp.clone()), &mut else_body)?,
        }
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(
                    Expr::binary(BinOp::Ne, value.clone(), Expr::nil()),
                    vec![assign(&temp, value)],
                )],
                else_body: Some(else_body.stmts),
            },
            Some(span),
        ));
        Ok(Expr::name(temp))
    }

    /// `a!!`: `if a == nil then error("`a` was nil") end`, then `a`. A local is tested by name,
    /// so Luau refines it afterwards as the checker does; anything else is saved first.
    pub(super) fn non_null(
        &mut self,
        expr: ExprId,
        inner: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let value = self.lower_expr(inner, out)?;
        if !self.tcx().is_nullable(self.types.expr(inner)) {
            return Ok(value);
        }
        let value = match self.body.expr(inner).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => Expr::name(self.local_name(local)),
            _ => self.stabilize(value, out),
        };
        let span = self.body.expr(expr).span;
        let message = Expr::string(format!("`{}` was nil", self.source_snippet(inner)));
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(
                    Expr::binary(BinOp::Eq, value.clone(), Expr::nil()),
                    vec![Stmt::new(
                        StmtKind::Call(Expr::call(Expr::name("error"), vec![message])),
                        None,
                    )],
                )],
                else_body: None,
            },
            Some(span),
        ));
        Ok(value)
    }

    /// The source of an expression on one line, shortened, for a runtime message.
    pub(super) fn source_snippet(&self, expr: ExprId) -> String {
        const MAX: usize = 40;
        let span = self.body.expr(expr).span;
        let text = &self.file.db.text(span.file())[span.range()];
        let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat.chars().count() <= MAX {
            flat
        } else {
            let short: String = flat.chars().take(MAX - 1).collect();
            format!("{short}…")
        }
    }

    /// `a?.m(args)`: the call, with its arguments, only runs when `a` isn't nil.
    pub(super) fn safe_call(
        &mut self,
        call: ExprId,
        base: ExprId,
        args: &[ExprId],
        method: SafeMethod<'_>,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        let receiver = self.safe_receiver(base, out)?;
        let mut branch = Block::default();
        let args = self.lower_operands(args, &mut branch)?;
        let value = match method {
            SafeMethod::Builtin(builtin) => {
                self.builtin(builtin, call, receiver.clone(), args, &mut branch)?
            }
            SafeMethod::Object(name, dispatch) => {
                self.object_call(receiver.clone(), name, args, dispatch)
            }
            SafeMethod::Engine(name) => super::engine::method_call(receiver.clone(), name, args),
        };
        let test = Expr::binary(BinOp::Ne, receiver, Expr::nil());
        let ty = self.types.expr(call);
        if ty == self.tcx().unit {
            // A method without a result is a statement: `if xs ~= nil then … end`.
            out.push(Stmt::new(
                StmtKind::If {
                    branches: vec![(test, branch.stmts)],
                    else_body: None,
                },
                Some(span),
            ));
            return Ok(Expr::nil());
        }
        if branch.is_empty() {
            return Ok(Expr::new(
                Luau::IfElse {
                    branches: vec![(test, value)],
                    else_value: Box::new(Expr::nil()),
                },
                None,
            ));
        }
        let temp = self.fresh.name("tmp");
        let luau_ty = self.luau_type(ty, span)?;
        out.push(Stmt::new(
            StmtKind::Local {
                name: temp.clone(),
                ty: Some(luau_ty),
                value: None,
            },
            None,
        ));
        branch.push(assign(&temp, value));
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(test, branch.stmts)],
                else_body: None,
            },
            Some(span),
        ));
        Ok(Expr::name(temp))
    }

    /// Whether a condition of these `when` arms contains statements, which could reassign the
    /// subject before it's tested again.
    pub(super) fn when_conds_have_statements(&self, arms: &[WhenArm]) -> bool {
        let body = self.body;
        arms.iter().flat_map(|arm| &arm.conds).any(|cond| {
            let WhenCond::Expr(cond) = cond else {
                return false;
            };
            let mut found = false;
            body.walk(*cond, &mut |node| {
                found |= matches!(node, Node::Stmt(_));
                !found
            });
            found
        })
    }
}

fn assign(name: &str, value: Expr) -> Stmt {
    Stmt::new(
        StmtKind::Assign {
            target: Expr::name(name),
            value,
        },
        None,
    )
}

/// What a safe call `a?.m(…)` calls.
#[derive(Debug, Clone, Copy)]
pub(super) enum SafeMethod<'n> {
    Builtin(Builtin),
    /// A method of a user class or interface, by its mooncake name.
    Object(&'n str, Dispatch),
    /// A method of an engine object, by name.
    Engine(&'n str),
}

impl BodyLowerer<'_, '_> {
    /// The receiver of `a?.m()` or `a?.f`, tested for nil. A local is tested by name, so Luau
    /// refines it inside the call as the checker does.
    pub(super) fn safe_receiver(&mut self, base: ExprId, out: &mut Block) -> Result<Expr> {
        if let ExprKind::Path {
            res: Res::Local(local),
            ..
        } = self.body.expr(base).kind
            && !self.param_exprs.contains_key(&local)
        {
            return Ok(Expr::name(self.local_name(local)));
        }
        let receiver = self.lower_expr(base, out)?;
        Ok(self.stabilize(receiver, out))
    }
}
