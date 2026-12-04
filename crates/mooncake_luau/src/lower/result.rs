//! `Result` (§3.9): Luau's multiple returns in the `ok, value` shape of `pcall`.
//!
//! A `Result<T, E>` is two Luau values: a boolean that's true for `Ok`, and the value or the
//! error. A function returns both, and a `let` holds them in two locals. After the boolean is
//! tested, the second value is cast to the side that's known, which is always a legal downcast.

use mooncake_sema::hir::{ExprId, ExprKind, Res};
use mooncake_sema::ty::TyId;
use mooncake_sema::{Builtin, CallRes, ResultMap, TestKind, Try, ValueTest};
use mooncake_span::Span;

use super::nullable::SafeMethod;
use super::{Block, BodyLowerer, Dest, FileLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, Stmt, StmtKind, Type, UnOp};

/// A lowered `Result`.
#[derive(Debug, Clone)]
pub(crate) enum Pair {
    /// Its two values.
    Values(Expr, Expr),
    /// A call that returns them both.
    Call(Expr),
    /// The result of `pcall` on an engine member that throws: two names, the second holding the
    /// failure message until `convert` (`E.fromMessage`) turns it into an error.
    Thrown {
        ok: Expr,
        value: Expr,
        convert: mooncake_sema::hir::DefId,
    },
}

impl FileLowerer<'_> {
    /// The Luau type of a `Result`'s second value: the value or the error.
    pub(crate) fn result_value_type(&self, ok: TyId, err: TyId, span: Span) -> Result<Type> {
        let tcx = &self.typeck.tcx;
        let side = |ty: TyId| -> Result<Option<Type>> {
            if ty == tcx.never || ty == tcx.unit {
                Ok(None)
            } else {
                self.luau_type(ty, span).map(Some)
            }
        };
        Ok(match (side(ok)?, side(err)?) {
            (Some(ok), Some(err)) => Type::Union(vec![ok, err]),
            // `Result<Unit, E>`: nil, or the error.
            (None, Some(err)) if ok == tcx.unit => Type::Optional(Box::new(err)),
            (None, Some(only)) | (Some(only), None) => only,
            (None, None) => Type::Named("nil"),
        })
    }
}

impl BodyLowerer<'_, '_> {
    pub(super) fn is_result(&self, expr: ExprId) -> bool {
        self.tcx().is_result(self.types.expr(expr))
    }

    fn sides(&self, expr: ExprId) -> (TyId, TyId) {
        let tcx = self.tcx();
        tcx.result_sides(self.types.expr(expr))
            .unwrap_or((tcx.error, tcx.error))
    }

    /// Lowers an expression of type `Result` to its two values.
    pub(crate) fn lower_pair(&mut self, expr: ExprId, out: &mut Block) -> Result<Pair> {
        let span = self.body.expr(expr).span;
        if self.types.expr(expr) == self.tcx().never {
            self.lower_to(expr, &Dest::Discard, out)?;
            out.done = true;
            return Ok(Pair::Values(Expr::nil(), Expr::nil()));
        }
        let body = self.body;
        match &body.expr(expr).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => {
                let Some((ok, value)) = self.result_locals.get(local) else {
                    return Err(Unsupported::new(span, "this `Result`"));
                };
                Ok(Pair::Values(
                    Expr::name(ok.clone()),
                    Expr::name(value.clone()),
                ))
            }
            ExprKind::Await(inner) => self.lower_pair(*inner, out),
            ExprKind::Block {
                stmts,
                tail: Some(tail),
            } if stmts.is_empty() => self.lower_pair(*tail, out),
            _ if self.types.result_map(expr).is_some() => self.result_map(expr, None, out),
            ExprKind::Call { args, .. } => match self.types.call(expr) {
                Some(CallRes::Ok) => {
                    let value = self
                        .lower_operands(args, out)?
                        .pop()
                        .unwrap_or_else(Expr::nil);
                    Ok(Pair::Values(Expr::new(Luau::Bool(true), None), value))
                }
                Some(CallRes::Err) => {
                    let error = self
                        .lower_operands(args, out)?
                        .pop()
                        .unwrap_or_else(Expr::nil);
                    Ok(Pair::Values(Expr::new(Luau::Bool(false), None), error))
                }
                _ if self.types.throws(expr).is_some() => self.throwing_call(expr, out),
                _ => Ok(Pair::Call(self.lower_value(expr, out)?)),
            },
            ExprKind::Block { .. }
            | ExprKind::If { .. }
            | ExprKind::When { .. }
            | ExprKind::Specialize { .. } => {
                let (ok, value) = self.declare_pair(expr, "result", out)?;
                self.lower_to(expr, &Dest::Pair(ok.clone(), value.clone()), out)?;
                Ok(Pair::Values(Expr::name(ok), Expr::name(value)))
            }
            _ => Err(Unsupported::new(span, "this `Result`")),
        }
    }

    /// A call of an engine member that throws: `pcall` with the method and its arguments, and the
    /// message turned into an error by `E.fromMessage` when it fails.
    fn throwing_call(&mut self, call: ExprId, out: &mut Block) -> Result<Pair> {
        let span = self.body.expr(call).span;
        let (Some(from_message), ExprKind::Call { callee, args }) =
            (self.types.throws(call), &self.body.expr(call).kind)
        else {
            return Err(Unsupported::new(span, "this call"));
        };
        let ExprKind::Field { base, name, .. } = &self.body.expr(*callee).kind else {
            return Err(Unsupported::new(span, "this call"));
        };
        // The receiver and arguments are evaluated first, so only the call's own failure is
        // caught; the call itself goes in a function, which Luau types like the method.
        let operands: Vec<ExprId> = std::iter::once(*base).chain(args.iter().copied()).collect();
        let values = self.lower_operands(&operands, out)?;
        let mut values = values
            .into_iter()
            .map(|value| {
                if super::expr::contains_call(&value) {
                    self.stabilize(value, out)
                } else {
                    value
                }
            })
            .collect::<Vec<_>>();
        let receiver = values.remove(0);
        let call_expr = super::engine::method_call(receiver, name, values);
        let function = Expr::new(
            Luau::Function(Box::new(crate::ast::Function {
                name: String::new(),
                params: Vec::new(),
                ret: None,
                // Only the first result: mooncake binds no others.
                body: vec![Stmt::new(
                    StmtKind::Return(vec![Expr::new(Luau::Paren(Box::new(call_expr)), None)]),
                    None,
                )],
            })),
            None,
        );
        let ok = self.fresh.name("ok");
        let value = self.fresh.name("value");
        out.push(Stmt::new(
            StmtKind::LocalMulti {
                // The value is the message, then the error, so it's `any` until it's checked.
                names: vec![
                    (ok.clone(), Some(Type::Named("boolean"))),
                    (value.clone(), Some(Type::Named("any"))),
                ],
                values: vec![Expr::call(Expr::name("pcall"), vec![function]).with_span(span)],
            },
            Some(span),
        ));
        Ok(Pair::Thrown {
            ok: Expr::name(ok),
            value: Expr::name(value),
            convert: from_message,
        })
    }

    /// `E.fromMessage(tostring(message))`: the error a failure message describes.
    fn converted(&self, message: Expr, convert: mooncake_sema::hir::DefId) -> Expr {
        Expr::call(
            self.fn_ref(convert),
            vec![Expr::call(Expr::name("tostring"), vec![message])],
        )
    }

    /// A pair whose second value is the error when the first is false: a thrown message is
    /// converted first.
    fn settle(&mut self, pair: Pair, out: &mut Block) -> Pair {
        let Pair::Thrown { ok, value, convert } = pair else {
            return pair;
        };
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(
                    Expr::unary(UnOp::Not, ok.clone()),
                    vec![Stmt::new(
                        StmtKind::Assign {
                            target: value.clone(),
                            value: self.converted(value.clone(), convert),
                        },
                        None,
                    )],
                )],
                else_body: None,
            },
            None,
        ));
        Pair::Values(ok, value)
    }

    /// Declares `local okN: boolean, valueN: T | E` for a `Result` assigned later, named after
    /// `name`, and returns the two names.
    fn declare_pair(
        &mut self,
        expr: ExprId,
        name: &str,
        out: &mut Block,
    ) -> Result<(String, String)> {
        let span = self.body.expr(expr).span;
        let (ok_ty, err_ty) = self.sides(expr);
        let value_ty = self.file.result_value_type(ok_ty, err_ty, span)?;
        let ok = self.fresh.name(&format!("{name}Ok"));
        let value = self.fresh.name(name);
        out.push(Stmt::new(
            StmtKind::LocalMulti {
                names: vec![
                    (ok.clone(), Some(Type::Named("boolean"))),
                    (value.clone(), Some(value_ty)),
                ],
                values: Vec::new(),
            },
            None,
        ));
        Ok((ok, value))
    }

    /// Sends a `Result` to `dest`.
    pub(crate) fn send_pair(
        &mut self,
        pair: Pair,
        dest: &Dest,
        out: &mut Block,
        span: Span,
    ) -> Result<()> {
        let values = match self.settle(pair, out) {
            Pair::Values(ok, value) => vec![ok, value],
            Pair::Call(call) => vec![call],
            Pair::Thrown { .. } => return Err(Unsupported::new(span, "this `Result`")),
        };
        match dest {
            Dest::Return => out.push(Stmt::new(StmtKind::Return(values), None)),
            Dest::Pair(ok, value) => out.push(Stmt::new(
                StmtKind::AssignMulti {
                    targets: vec![Expr::name(ok.clone()), Expr::name(value.clone())],
                    values,
                },
                None,
            )),
            Dest::Discard => {
                for value in values {
                    self.discard(value, out);
                }
            }
            Dest::Assign(_) => return Err(Unsupported::new(span, "this `Result`")),
        }
        Ok(())
    }

    /// The two values of a `Result` as names or literals that can be read more than once. A
    /// `Result` local's own locals are read directly: only an assignment to the local changes
    /// them, which reading a result never runs.
    pub(super) fn stable_pair(&mut self, pair: Pair, out: &mut Block) -> (Expr, Expr) {
        let readable =
            |this: &Self, expr: &Expr| matches!(expr.kind, Luau::Name(_)) || this.is_stable(expr);
        match self.settle(pair, out) {
            Pair::Values(ok, value) if readable(self, &ok) && readable(self, &value) => (ok, value),
            pair => {
                let ok = self.fresh.name("ok");
                let value = self.fresh.name("value");
                let values = match pair {
                    Pair::Values(a, b) => vec![a, b],
                    Pair::Call(call) => vec![call],
                    Pair::Thrown { ok, value, .. } => vec![ok, value],
                };
                out.push(Stmt::new(
                    StmtKind::LocalMulti {
                        names: vec![(ok.clone(), None), (value.clone(), None)],
                        values,
                    },
                    None,
                ));
                (Expr::name(ok), Expr::name(value))
            }
        }
    }

    /// `value :: T`, the second value read as the side that's known.
    fn cast_to(&self, value: Expr, ty: TyId, span: Span) -> Result<Expr> {
        if ty == self.tcx().unit || ty == self.tcx().never {
            return Ok(Expr::nil());
        }
        Ok(Expr::new(
            Luau::Cast(Box::new(value), self.luau_type(ty, span)?),
            None,
        ))
    }

    /// The `Result` operand of `?`, `!!`, `?:` or a method, as two stable values.
    fn operand_pair(&mut self, expr: ExprId, out: &mut Block) -> Result<(Expr, Expr)> {
        let pair = self.lower_pair(expr, out)?;
        Ok(self.stable_pair(pair, out))
    }

    /// Like [`Self::operand_pair`], for an operator that only reads the value: a thrown message
    /// isn't converted into an error.
    fn value_pair(&mut self, expr: ExprId, out: &mut Block) -> Result<(Expr, Expr)> {
        match self.lower_pair(expr, out)? {
            Pair::Thrown { ok, value, .. } => Ok((ok, value)),
            pair => Ok(self.stable_pair(pair, out)),
        }
    }

    // ---- `let` and assignment -------------------------------------------------------------

    /// `let r = …;` for a `Result`: the local becomes two, `rOk` and `r`.
    pub(super) fn let_result(
        &mut self,
        local: mooncake_sema::hir::LocalId,
        init: ExprId,
        span: Span,
        out: &mut Block,
    ) -> Result<()> {
        if self.body.local(local).name == "_" {
            return self.lower_to(init, &Dest::Discard, out);
        }
        let name = self.local_name(local);
        let ok = self.fresh.name(&format!("{name}Ok"));
        let mutable = self.body.local(local).mutable;
        let (ok_ty, err_ty) = {
            let tcx = self.tcx();
            tcx.result_sides(self.types.local(local))
                .unwrap_or((tcx.error, tcx.error))
        };
        let value_ty = self.file.result_value_type(ok_ty, err_ty, span)?;
        let chain = matches!(
            self.body.expr(init).kind,
            ExprKind::If { .. } | ExprKind::When { .. } | ExprKind::Specialize { .. }
        ) || matches!(&self.body.expr(init).kind, ExprKind::Block { stmts, .. } if !stmts.is_empty());
        let map = self.types.result_map(init).is_some();
        // A chain or `?.` assigns both locals itself, unless declaring them first would hide an
        // outer local of the same name that it reads.
        if (chain || map) && self.declared.get(&name).copied().unwrap_or(0) == 1 {
            // The operand is evaluated before the locals exist, as the source reads.
            let mut pre = Block::default();
            let declare = Stmt::new(
                StmtKind::LocalMulti {
                    names: vec![
                        (ok.clone(), Some(Type::Named("boolean"))),
                        (name.clone(), Some(value_ty)),
                    ],
                    values: Vec::new(),
                },
                Some(span),
            );
            if map {
                let mut assign = Block::default();
                self.result_map(init, Some((ok.clone(), name.clone())), &mut assign)?;
                // The map's own statements save its operand first; the locals come right before
                // the `if` that assigns them.
                let split = assign.stmts.len().saturating_sub(1);
                let tail = assign.stmts.split_off(split);
                pre.stmts.extend(assign.stmts);
                out.extend(pre);
                out.push(declare);
                for stmt in tail {
                    out.push(stmt);
                }
            } else {
                out.push(declare);
                self.result_locals.insert(local, (ok.clone(), name.clone()));
                return self.lower_to(init, &Dest::Pair(ok, name), out);
            }
            self.result_locals.insert(local, (ok, name));
            return Ok(());
        }
        let pair = self.lower_pair(init, out)?;
        let pair = self.settle(pair, out);
        let annotate = mutable || !matches!(pair, Pair::Call(_));
        let values = match pair {
            Pair::Values(a, b)
            | Pair::Thrown {
                ok: a, value: b, ..
            } => vec![a, b],
            Pair::Call(call) => vec![call],
        };
        let types = if annotate {
            (Some(Type::Named("boolean")), Some(value_ty))
        } else {
            (None, None)
        };
        out.push(Stmt::new(
            StmtKind::LocalMulti {
                names: vec![(ok.clone(), types.0), (name.clone(), types.1)],
                values,
            },
            Some(span),
        ));
        self.result_locals.insert(local, (ok, name));
        Ok(())
    }

    /// `r = …;` to a `Result` local.
    pub(super) fn assign_result(
        &mut self,
        local: mooncake_sema::hir::LocalId,
        value: ExprId,
        span: Span,
        out: &mut Block,
    ) -> Result<()> {
        let Some((ok, name)) = self.result_locals.get(&local).cloned() else {
            return Err(Unsupported::new(span, "this assignment"));
        };
        self.lower_to(value, &Dest::Pair(ok, name), out)
    }

    // ---- reading results ------------------------------------------------------------------

    /// `x?` (§3.9): the value, after returning the error or `nil` from the function.
    pub(super) fn try_value(
        &mut self,
        expr: ExprId,
        inner: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let Some(kind) = self.types.try_kind(expr) else {
            return Err(Unsupported::new(span, "this `?`"));
        };
        match kind {
            Try::Nil => {
                let value = self.lower_expr(inner, out)?;
                let value = match self.body.expr(inner).kind {
                    ExprKind::Path {
                        res: Res::Local(local),
                        ..
                    } if !self.param_exprs.contains_key(&local) => {
                        Expr::name(self.local_name(local))
                    }
                    _ => self.stabilize(value, out),
                };
                out.push(Stmt::new(
                    StmtKind::If {
                        branches: vec![(
                            Expr::binary(BinOp::Eq, value.clone(), Expr::nil()),
                            vec![Stmt::new(StmtKind::Return(vec![Expr::nil()]), None)],
                        )],
                        else_body: None,
                    },
                    Some(span),
                ));
                Ok(value)
            }
            Try::Err { wrap } => {
                let (ok_ty, err_ty) = self.sides(inner);
                // A thrown message is converted only where it's passed on.
                let (ok, value, error) = match self.lower_pair(inner, out)? {
                    Pair::Thrown { ok, value, convert } => {
                        let error = self.converted(value.clone(), convert);
                        (ok, value, error)
                    }
                    pair => {
                        let (ok, value) = self.stable_pair(pair, out);
                        let error = self.cast_to(value.clone(), err_ty, span)?;
                        (ok, value, error)
                    }
                };
                let error = match wrap {
                    Some(variant) => Expr::call(
                        Expr::field(Expr::name(self.file.value_ref(variant)), "new"),
                        vec![error],
                    ),
                    None => error,
                };
                out.push(Stmt::new(
                    StmtKind::If {
                        branches: vec![(
                            Expr::unary(UnOp::Not, ok),
                            vec![Stmt::new(
                                StmtKind::Return(vec![Expr::new(Luau::Bool(false), None), error]),
                                None,
                            )],
                        )],
                        else_body: None,
                    },
                    Some(span),
                ));
                self.cast_to(value, ok_ty, span)
            }
        }
    }

    /// `r!!` on a `Result`: the value, or a panic.
    pub(super) fn non_null_result(
        &mut self,
        expr: ExprId,
        inner: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let (ok_ty, _) = self.sides(inner);
        let (ok, value) = self.value_pair(inner, out)?;
        let message = Expr::string(format!("`{}` was an error", self.source_snippet(inner)));
        self.panic_unless(ok, message, span, out);
        self.cast_to(value, ok_ty, span)
    }

    fn panic_unless(&mut self, ok: Expr, message: Expr, span: Span, out: &mut Block) {
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(
                    Expr::unary(UnOp::Not, ok),
                    vec![Stmt::new(
                        StmtKind::Call(Expr::call(Expr::name("error"), vec![message])),
                        None,
                    )],
                )],
                else_body: None,
            },
            Some(span),
        ));
    }

    /// `r ?: d` on a `Result`: the value, or `d` for an error.
    pub(super) fn elvis_result(
        &mut self,
        expr: ExprId,
        lhs: ExprId,
        rhs: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let (ok_ty, _) = self.sides(lhs);
        let (ok, value) = self.value_pair(lhs, out)?;
        let value = self.cast_to(value, ok_ty, span)?;
        if self.types.expr(rhs) == self.tcx().never {
            let mut branch = Block::default();
            self.lower_to(rhs, &Dest::Discard, &mut branch)?;
            out.push(Stmt::new(
                StmtKind::If {
                    branches: vec![(Expr::unary(UnOp::Not, ok), branch.stmts)],
                    else_body: None,
                },
                Some(span),
            ));
            return Ok(value);
        }
        let mut pre = Block::default();
        let default = self.lower_expr(rhs, &mut pre)?;
        if pre.is_empty() {
            return Ok(Expr::new(
                Luau::IfElse {
                    branches: vec![(ok, value)],
                    else_value: Box::new(default),
                },
                None,
            ));
        }
        let temp = self.fresh.name("tmp");
        let ty = self.luau_type(self.types.expr(expr), span)?;
        out.push(Stmt::new(
            StmtKind::Local {
                name: temp.clone(),
                ty: Some(ty),
                value: None,
            },
            None,
        ));
        let assign = |value: Expr| {
            Stmt::new(
                StmtKind::Assign {
                    target: Expr::name(temp.clone()),
                    value,
                },
                None,
            )
        };
        let mut else_body = pre;
        else_body.push(assign(default));
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(ok, vec![assign(value)])],
                else_body: Some(else_body.stmts),
            },
            Some(span),
        ));
        Ok(Expr::name(temp))
    }

    /// `r.value` or `r.error`, once the checker knows which case `r` is.
    pub(super) fn result_member(
        &mut self,
        expr: ExprId,
        base: ExprId,
        name: &str,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let (ok_ty, err_ty) = self.sides(base);
        let (_, value) = self.operand_pair(base, out)?;
        // The type it's read as, after any smart cast: `r.error` in an `is Bank` arm is a `Bank`.
        let read = self.types.expr(expr);
        let ty = if self.tcx().is_error(read) {
            if name == "value" { ok_ty } else { err_ty }
        } else {
            read
        };
        self.cast_to(value, ty, span)
    }

    /// `r.ok()`, `r.unwrapOr(d)` and `r.expect(message)`.
    pub(super) fn result_method(
        &mut self,
        call: ExprId,
        builtin: Builtin,
        base: ExprId,
        args: &[ExprId],
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        let (ok_ty, _) = self.sides(base);
        let (ok, value) = self.value_pair(base, out)?;
        let value = self.cast_to(value, ok_ty, span)?;
        // The arguments are evaluated before the method runs, as for any call.
        let mut args = self.lower_operands(args, out)?;
        let arg = args.pop().unwrap_or_else(Expr::nil);
        match builtin {
            Builtin::ResultOk => Ok(Expr::new(
                Luau::IfElse {
                    branches: vec![(ok, value)],
                    else_value: Box::new(Expr::nil()),
                },
                None,
            )),
            Builtin::UnwrapOr => {
                // The default was evaluated before the method, so the `if` mustn't run it again.
                let default = if super::expr::contains_call(&arg) {
                    self.stabilize(arg, out)
                } else {
                    arg
                };
                Ok(Expr::new(
                    Luau::IfElse {
                        branches: vec![(ok, value)],
                        else_value: Box::new(default),
                    },
                    None,
                ))
            }
            Builtin::Expect => {
                self.panic_unless(ok, arg, span, out);
                Ok(value)
            }
            _ => Err(Unsupported::new(span, "this method")),
        }
    }

    /// `r?.f` or `r?.m(args)`: the member of the value when `r` is `Ok`, else `r`'s error. When
    /// the method returns a `Result` itself, its outcome is the outcome. The two values go into
    /// `into` when given, two locals declared already, or else into new ones.
    fn result_map(
        &mut self,
        expr: ExprId,
        into: Option<(String, String)>,
        out: &mut Block,
    ) -> Result<Pair> {
        let span = self.body.expr(expr).span;
        let Some(map) = self.types.result_map(expr) else {
            return Err(Unsupported::new(span, "this `?.`"));
        };
        let body = self.body;
        let (base, call) = match &body.expr(expr).kind {
            ExprKind::Field { base, .. } => (*base, None),
            ExprKind::Call { callee, args } => match &body.expr(*callee).kind {
                ExprKind::Field { base, name, .. } => {
                    (*base, Some((name.as_str(), args.as_slice())))
                }
                _ => return Err(Unsupported::new(span, "this `?.`")),
            },
            _ => return Err(Unsupported::new(span, "this `?.`")),
        };
        let (base_ok, base_err) = self.sides(base);
        let (ok, value) = self.operand_pair(base, out)?;
        let receiver = self.cast_to(value.clone(), base_ok, span)?;
        let (new_ok, new_value) = match into {
            Some(names) => names,
            None => self.declare_pair(expr, "mapped", out)?,
        };
        let mut branch = Block::default();
        let member = match call {
            None => {
                let Some(field) = self.types.field(expr) else {
                    return Err(Unsupported::new(span, "this member"));
                };
                let name = self.file.names.member(&self.file.hir.def(field).name);
                Expr::field(receiver, &name)
            }
            Some((name, args)) => {
                let method = match self.types.call(expr) {
                    Some(CallRes::Builtin(builtin)) => SafeMethod::Builtin(builtin),
                    Some(CallRes::Method(dispatch)) => SafeMethod::Object(name, dispatch),
                    Some(CallRes::Engine(_)) => SafeMethod::Engine(name),
                    _ => return Err(Unsupported::new(span, "this `?.`")),
                };
                let args = self.lower_operands(args, &mut branch)?;
                match method {
                    SafeMethod::Builtin(builtin) => {
                        self.builtin(builtin, expr, receiver, args, &mut branch)?
                    }
                    SafeMethod::Object(name, dispatch) => {
                        self.object_call(receiver, name, args, dispatch)
                    }
                    SafeMethod::Engine(name) => super::engine::method_call(receiver, name, args),
                }
            }
        };
        let targets = vec![Expr::name(new_ok.clone()), Expr::name(new_value.clone())];
        let on_ok = match map {
            ResultMap::Value => vec![Expr::new(Luau::Bool(true), None), member],
            ResultMap::Flatten => vec![member],
        };
        branch.push(Stmt::new(
            StmtKind::AssignMulti {
                targets: targets.clone(),
                values: on_ok,
            },
            None,
        ));
        let error = self.cast_to(value, base_err, span)?;
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(ok, branch.stmts)],
                else_body: Some(vec![Stmt::new(
                    StmtKind::AssignMulti {
                        targets,
                        values: vec![Expr::new(Luau::Bool(false), None), error],
                    },
                    None,
                )]),
            },
            Some(span),
        ));
        Ok(Pair::Values(Expr::name(new_ok), Expr::name(new_value)))
    }

    // ---- tests ----------------------------------------------------------------------------

    /// The flag `is Ok` and `is Err` test: a `Result`'s first value.
    pub(super) fn result_flag(&mut self, tested: ExprId, out: &mut Block) -> Result<Expr> {
        Ok(match self.lower_pair(tested, out)? {
            Pair::Values(ok, _) | Pair::Thrown { ok, .. } => ok,
            // In a single-value position, a call gives its first value.
            Pair::Call(call) => Expr::new(Luau::Paren(Box::new(call)), None),
        })
    }

    /// `r is Ok` or `r is Err` on a `Result`'s flag.
    pub(super) fn flag_test(flag: Expr, kind: TestKind, negated: bool) -> Expr {
        let is_ok = (kind == TestKind::Ok) != negated;
        if is_ok {
            flag
        } else {
            Expr::unary(UnOp::Not, flag)
        }
    }

    /// `v is Int` and the other tests of an `Unknown` value.
    pub(super) fn value_test(
        &mut self,
        value: Expr,
        test: ValueTest,
        negated: bool,
        out: &mut Block,
    ) -> Expr {
        let value = self.stabilize(value, out);
        let type_is = |name: &str| {
            Expr::binary(
                BinOp::Eq,
                Expr::call(Expr::name("type"), vec![value.clone()]),
                Expr::string(name),
            )
        };
        let first = || Expr::index(value.clone(), Expr::number(1));
        let test = match test {
            ValueTest::Int => Expr::binary(
                BinOp::And,
                type_is("number"),
                Expr::binary(
                    BinOp::Eq,
                    Expr::binary(BinOp::Rem, value.clone(), Expr::number(1)),
                    Expr::number(0),
                ),
            ),
            ValueTest::Number => type_is("number"),
            ValueTest::String => type_is("string"),
            ValueTest::Bool => type_is("boolean"),
            // DataStores keep a table either as an array or as a map with string keys.
            ValueTest::Array => Expr::binary(
                BinOp::And,
                type_is("table"),
                Expr::binary(
                    BinOp::Or,
                    Expr::binary(
                        BinOp::Eq,
                        Expr::call(Expr::name("next"), vec![value.clone()]),
                        Expr::nil(),
                    ),
                    Expr::binary(BinOp::Ne, first(), Expr::nil()),
                ),
            ),
            ValueTest::Map => Expr::binary(
                BinOp::And,
                type_is("table"),
                Expr::binary(BinOp::Eq, first(), Expr::nil()),
            ),
        };
        if negated {
            Expr::unary(UnOp::Not, Expr::new(Luau::Paren(Box::new(test)), None))
        } else {
            test
        }
    }
}
