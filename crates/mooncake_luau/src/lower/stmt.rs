//! Statements: `let`, assignment, `while` and `for` (§4.1, §4.4).

use mooncake_sema::LoopKind;
use mooncake_sema::hir::{
    AssignOp, DefKind, ExprId, ExprKind, ForPat, LocalId, Res, StmtId, StmtKind,
};
use mooncake_sema::ty::TyKind;

use super::{Block, BodyLowerer, Dest, Result};
use crate::Unsupported;
use crate::ast::{
    BinOp, Expr, ExprKind as Luau, InterpPart, Stmt, StmtKind as LuauStmt, Type, UnOp,
};

impl BodyLowerer<'_, '_> {
    pub(crate) fn stmt(&mut self, id: StmtId, out: &mut Block) -> Result<()> {
        let body = self.body;
        let stmt = body.stmt(id);
        let span = Some(stmt.span);
        match &stmt.kind {
            StmtKind::Let { .. } if self.hoisted.contains(&id) => Ok(()),
            StmtKind::Let { local, ty, init } => {
                self.let_stmt(*local, ty.is_some(), *init, stmt.span, out)
            }
            StmtKind::Assign { target, op, value } => {
                self.assign(*target, *op, *value, stmt.span, out)
            }
            StmtKind::While {
                cond,
                body: loop_body,
            } => {
                let mut pre = Block::default();
                let cond = self.lower_expr(*cond, &mut pre)?;
                let mut inner = Block::default();
                if pre.is_empty() {
                    self.block_into(*loop_body, &Dest::Discard, &mut inner)?;
                    out.push(Stmt::new(
                        LuauStmt::While {
                            cond,
                            body: inner.stmts,
                        },
                        span,
                    ));
                } else {
                    // The condition needs statements, which must run before every check.
                    inner.extend(pre);
                    inner.push(Stmt::new(
                        LuauStmt::If {
                            branches: vec![(
                                Expr::unary(UnOp::Not, cond),
                                vec![Stmt::new(LuauStmt::Break, None)],
                            )],
                            else_body: None,
                        },
                        None,
                    ));
                    self.block_into(*loop_body, &Dest::Discard, &mut inner)?;
                    out.push(Stmt::new(
                        LuauStmt::While {
                            cond: Expr::new(Luau::Bool(true), None),
                            body: inner.stmts,
                        },
                        span,
                    ));
                }
                Ok(())
            }
            StmtKind::For {
                pat,
                iterable,
                body: loop_body,
            } => self.for_loop(id, pat, *iterable, *loop_body, out),
            StmtKind::Expr(expr) => self.lower_to(*expr, &Dest::Discard, out),
            StmtKind::Scope { until, body: block } => self.scope_stmt(id, *until, *block, out),
            StmtKind::On { signal, listener } => self.on_stmt(id, *signal, *listener, out),
            StmtKind::Defer(lambda) => self.defer_stmt(id, *lambda, out),
        }
    }

    fn let_stmt(
        &mut self,
        local: LocalId,
        annotated: bool,
        init: ExprId,
        span: mooncake_span::Span,
        out: &mut Block,
    ) -> Result<()> {
        let ty = self.types.local(local);
        if self.tcx().is_result(ty) {
            return self.let_result(local, init, span, out);
        }
        let name = self.local_name(local);
        let init_kind = &self.body.expr(init).kind;
        // Luau infers most locals, but not an empty table's element type or a nullable that
        // starts out as `nil`, so those keep the annotation.
        // Luau's old solver types an `if`-expression choosing between functions as a union it
        // can't call, so a function value from anything but a lambda or a name is annotated.
        let computed_fn = matches!(self.tcx().kind(ty), TyKind::Fn { .. })
            && !matches!(init_kind, ExprKind::Lambda { .. } | ExprKind::Path { .. });
        let needs_type = annotated
            || self.tcx().is_nullable(ty)
            || computed_fn
            || matches!(init_kind, ExprKind::Array(_))
            || matches!(self.types.call(init), Some(mooncake_sema::CallRes::NewMap));
        let luau_ty = if needs_type {
            Some(self.luau_type(ty, span)?)
        } else {
            None
        };
        if matches!(init_kind, ExprKind::If { .. } | ExprKind::When { .. }) {
            let mut pre = Block::default();
            let arms = self.chain(init, None, &mut pre)?;
            out.extend(pre);
            if let Some(value) = self.chain_value(&arms) {
                self.declare(name, luau_ty, Some(value), span, out);
                return Ok(());
            }
            // The local is declared first and assigned in each arm, unless that would hide an
            // outer local of the same name that the arms read.
            if self.declared.get(&name).copied().unwrap_or(0) == 1 {
                let ty = Some(self.luau_type(ty, span)?);
                self.declare(name.clone(), ty, None, span, out);
                self.emit_chain(arms, &Dest::Assign(name), out);
                return Ok(());
            }
            let temp = self.fresh.name("tmp");
            let ty_for_temp = Some(self.luau_type(ty, span)?);
            self.declare(temp.clone(), ty_for_temp, None, span, out);
            self.emit_chain(arms, &Dest::Assign(temp.clone()), out);
            self.declare(name, luau_ty, Some(Expr::name(temp)), span, out);
            return Ok(());
        }
        let value = self.lower_expr(init, out)?;
        self.declare(name, luau_ty, Some(value), span, out);
        Ok(())
    }

    fn declare(
        &mut self,
        name: String,
        ty: Option<crate::ast::Type>,
        value: Option<Expr>,
        span: mooncake_span::Span,
        out: &mut Block,
    ) {
        out.push(Stmt::new(LuauStmt::Local { name, ty, value }, Some(span)));
    }

    fn assign(
        &mut self,
        target: ExprId,
        op: AssignOp,
        value: ExprId,
        span: mooncake_span::Span,
        out: &mut Block,
    ) -> Result<()> {
        let body = self.body;
        let op = match op {
            AssignOp::Assign => None,
            AssignOp::Add => Some(BinOp::Add),
            AssignOp::Sub => Some(BinOp::Sub),
            AssignOp::Mul => Some(BinOp::Mul),
            AssignOp::Div => Some(BinOp::Div),
            AssignOp::Rem => Some(BinOp::Rem),
        };
        let place = match &body.expr(target).kind {
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } if self.result_locals.contains_key(local) => {
                return self.assign_result(*local, value, span, out);
            }
            ExprKind::Path {
                res: Res::Local(local),
                ..
            } => Expr::name(self.local_name(*local)),
            ExprKind::Path {
                res: Res::Def(def), ..
            } if matches!(self.file.hir.def(*def).kind, DefKind::Global(_)) => {
                let path = self
                    .file
                    .foreign(*def, false)
                    .unwrap_or_else(|| self.file.hir.path(*def));
                let mut segments = path.split('.');
                let first = segments.next().unwrap_or_default();
                segments.fold(Expr::name(first), Expr::field)
            }
            ExprKind::Index { base, index } => {
                return self.assign_index(*base, *index, op, value, span, out);
            }
            // `x.f = v`: the object is evaluated first, as the source reads.
            ExprKind::Field { base, .. } => {
                let Some(field) = self.types.field(target) else {
                    return Err(Unsupported::new(span, "this assignment"));
                };
                let object = self.lower_expr(*base, out)?;
                let object = self.stabilize(object, out);
                let name = self.file.names.member(&self.file.hir.def(field).name);
                // A sealed tagged class is a union of tables in Luau, and the old solver rejects
                // writing a field through a union.
                let object = if self.is_tagged_union(self.types.expr(*base)) {
                    Expr::new(Luau::Cast(Box::new(object), Type::Named("any")), None)
                } else {
                    object
                };
                Expr::field(object, &name)
            }
            _ => return Err(Unsupported::new(span, "this assignment")),
        };
        let value = self.lower_expr(value, out)?;
        let kind = match (op, self.types.cast(target)) {
            (None, _) => LuauStmt::Assign {
                target: place,
                value,
            },
            // Luau doesn't see the narrowing that makes `x` a number here: `x = (x :: T) + v`.
            (Some(op), Some(ty)) => {
                let ty = self.luau_type(ty, span)?;
                let read = Expr::new(Luau::Cast(Box::new(place.clone()), ty), None);
                LuauStmt::Assign {
                    target: place,
                    value: Expr::binary(op, read, value),
                }
            }
            (Some(op), None) => LuauStmt::CompoundAssign {
                op,
                target: place,
                value,
            },
        };
        out.push(Stmt::new(kind, Some(span)));
        Ok(())
    }

    /// `xs[i] = v` on a `MutArray`, which may only write `0 ≤ i ≤ len` (`len` appends), and
    /// `m[k] = v` on a `MutMap` (§4.4).
    fn assign_index(
        &mut self,
        base: ExprId,
        index: ExprId,
        op: Option<BinOp>,
        value: ExprId,
        span: mooncake_span::Span,
        out: &mut Block,
    ) -> Result<()> {
        if op.is_some() {
            // The checker rejects compound assignment to an element: the element may be nil.
            return Err(Unsupported::new(span, "compound assignment to an element"));
        }
        let is_array = matches!(self.tcx().kind(self.types.expr(base)), TyKind::MutArray(_));
        let mut values = self.lower_operands(&[base, index, value], out)?.into_iter();
        let (Some(base), Some(index), Some(value)) = (values.next(), values.next(), values.next())
        else {
            return Ok(());
        };
        if !is_array {
            out.push(Stmt::new(
                LuauStmt::Assign {
                    target: Expr::index(base, index),
                    value,
                },
                Some(span),
            ));
            return Ok(());
        }
        let base = self.stabilize(base, out);
        let index = self.stabilize(index, out);
        // The value is computed before the bounds check, as the source reads.
        let value = self.stabilize_effects(value, out);
        let len = || Expr::unary(UnOp::Len, base.clone());
        let too_high = Expr::binary(BinOp::Gt, index.clone(), len());
        let out_of_bounds = match index.as_int() {
            Some(n) if n >= 0 => too_high,
            _ => Expr::binary(
                BinOp::Or,
                Expr::binary(BinOp::Lt, index.clone(), Expr::number(0)),
                too_high,
            ),
        };
        let mut parts = match index.as_int() {
            Some(n) => vec![InterpPart::Text(format!("index {n}"))],
            None => vec![
                InterpPart::Text("index ".to_owned()),
                InterpPart::Expr(index.clone()),
            ],
        };
        parts.push(InterpPart::Text(" out of bounds for length ".to_owned()));
        parts.push(InterpPart::Expr(len()));
        let message = Expr::new(Luau::Interp(parts), None);
        out.push(Stmt::new(
            LuauStmt::If {
                branches: vec![(
                    out_of_bounds,
                    vec![Stmt::new(
                        LuauStmt::Call(Expr::call(Expr::name("error"), vec![message])),
                        None,
                    )],
                )],
                else_body: None,
            },
            Some(span),
        ));
        out.push(Stmt::new(
            LuauStmt::Assign {
                target: Expr::index(base, index.plus(1)),
                value,
            },
            Some(span),
        ));
        Ok(())
    }

    /// Saves a value in a temporary if computing it may have effects, so they happen now.
    fn stabilize_effects(&mut self, value: Expr, out: &mut Block) -> Expr {
        match value.kind {
            Luau::Nil | Luau::Bool(_) | Luau::Number(_) | Luau::String(_) | Luau::Name(_) => value,
            _ => self.stabilize(value, out),
        }
    }

    fn for_loop(
        &mut self,
        stmt: StmtId,
        pat: &ForPat,
        iterable: ExprId,
        loop_body: ExprId,
        out: &mut Block,
    ) -> Result<()> {
        let span = self.body.stmt(stmt).span;
        let locals: Vec<LocalId> = match pat {
            ForPat::Single(local) => vec![*local],
            ForPat::Tuple(locals) => locals.clone(),
            ForPat::Missing => Vec::new(),
        };
        let Some(kind) = self.types.loop_kind(stmt) else {
            return Err(Unsupported::new(span, "this loop"));
        };
        let body = self.body;
        let mut inner = Block::default();
        let loop_stmt = match kind {
            LoopKind::Range => {
                let ExprKind::Range {
                    start,
                    end,
                    inclusive,
                } = body.expr(iterable).kind
                else {
                    return Err(Unsupported::new(span, "this loop"));
                };
                let mut bounds = self.lower_operands(&[start, end], out)?.into_iter();
                let (Some(start), Some(end)) = (bounds.next(), bounds.next()) else {
                    return Ok(());
                };
                let end = if inclusive { end } else { end.plus(-1) };
                let var = self.loop_var(locals.first().copied());
                self.block_into(loop_body, &Dest::Discard, &mut inner)?;
                LuauStmt::NumericFor {
                    var,
                    start,
                    end,
                    body: inner.stmts,
                }
            }
            LoopKind::Array if let Some((base, method, class)) = self.fused_lookup(iterable) => {
                // `for p in inst.childrenOf::<T>()` filters inside the loop, without an array.
                let receiver = self.lower_expr(base, out)?;
                let child = self.fresh.name("child");
                let var = self.loop_var(locals.first().copied());
                let class_name = self.file.hir.def(class).name.clone();
                inner.push(Stmt::new(
                    LuauStmt::If {
                        branches: vec![(
                            Expr::unary(
                                UnOp::Not,
                                super::engine::is_a(Expr::name(child.clone()), &class_name),
                            ),
                            vec![Stmt::new(LuauStmt::Continue, None)],
                        )],
                        else_body: None,
                    },
                    None,
                ));
                inner.push(Stmt::new(
                    LuauStmt::Local {
                        name: var,
                        ty: None,
                        value: Some(Expr::new(
                            Luau::Cast(
                                Box::new(Expr::name(child.clone())),
                                Type::Ref(self.file.hir.path(class)),
                            ),
                            None,
                        )),
                    },
                    None,
                ));
                self.block_into(loop_body, &Dest::Discard, &mut inner)?;
                LuauStmt::GenericFor {
                    vars: vec!["_".to_owned(), child],
                    iterable: super::engine::method_call(receiver, method, Vec::new()),
                    body: inner.stmts,
                }
            }
            LoopKind::Array => {
                let iterable = self.lower_expr(iterable, out)?;
                let var = self.loop_var(locals.first().copied());
                self.block_into(loop_body, &Dest::Discard, &mut inner)?;
                LuauStmt::GenericFor {
                    vars: vec!["_".to_owned(), var],
                    iterable,
                    body: inner.stmts,
                }
            }
            LoopKind::Map => {
                let iterable = self.lower_expr(iterable, out)?;
                let key = self.loop_var(locals.first().copied());
                let value = self.loop_var(locals.get(1).copied());
                self.block_into(loop_body, &Dest::Discard, &mut inner)?;
                LuauStmt::GenericFor {
                    vars: vec![key, value],
                    iterable,
                    body: inner.stmts,
                }
            }
            LoopKind::Enumerate => {
                let ExprKind::Call { callee, .. } = body.expr(iterable).kind else {
                    return Err(Unsupported::new(span, "this loop"));
                };
                let ExprKind::Field { base, .. } = body.expr(callee).kind else {
                    return Err(Unsupported::new(span, "this loop"));
                };
                let array = self.lower_expr(base, out)?;
                let position = locals.first().copied();
                let element = self.loop_var(locals.get(1).copied());
                let position_var = match position {
                    Some(position) if self.only_indexes(position, base) => {
                        if let ExprKind::Path {
                            res: Res::Local(array_local),
                            ..
                        } = body.expr(base).kind
                        {
                            self.one_based.insert(position, array_local);
                        }
                        self.loop_var(Some(position))
                    }
                    Some(position) => {
                        // Positions are 0-based (Q3): shift Luau's 1-based one.
                        let name = self.local_name(position);
                        let raw = self.fresh.name(&format!("{name}1"));
                        inner.push(Stmt::new(
                            LuauStmt::Local {
                                name,
                                ty: None,
                                value: Some(Expr::name(raw.clone()).plus(-1)),
                            },
                            None,
                        ));
                        raw
                    }
                    None => "_".to_owned(),
                };
                self.block_into(loop_body, &Dest::Discard, &mut inner)?;
                LuauStmt::GenericFor {
                    vars: vec![position_var, element],
                    iterable: array,
                    body: inner.stmts,
                }
            }
        };
        out.push(Stmt::new(loop_stmt, Some(span)));
        Ok(())
    }

    /// The Luau name of a loop variable, `_` when there's none.
    fn loop_var(&self, local: Option<LocalId>) -> String {
        local.map_or_else(|| "_".to_owned(), |local| self.local_name(local))
    }

    /// Whether every use of the `enumerate()` position `position` indexes the array it
    /// enumerates, which must be an immutable local; then the position can stay 1-based.
    fn only_indexes(&self, position: LocalId, array: ExprId) -> bool {
        let body = self.body;
        let ExprKind::Path {
            res: Res::Local(array_local),
            ..
        } = body.expr(array).kind
        else {
            return false;
        };
        if body.local(array_local).mutable {
            return false;
        }
        let is_position = |e: ExprId| matches!(body.expr(e).kind, ExprKind::Path { res: Res::Local(l), .. } if l == position);
        let mut uses = 0;
        let mut index_uses = 0;
        for (id, expr) in body.exprs() {
            if is_position(id) {
                uses += 1;
            }
            if let ExprKind::Index { base, index } = expr.kind
                && is_position(index)
                && matches!(body.expr(base).kind, ExprKind::Path { res: Res::Local(l), .. } if l == array_local)
            {
                index_uses += 1;
            }
        }
        uses == index_uses
    }
}

impl BodyLowerer<'_, '_> {
    /// Whether values of the type are a union of tables in Luau: a sealed class with tagged
    /// objects (§4.7).
    fn is_tagged_union(&self, ty: mooncake_sema::ty::TyId) -> bool {
        let hir = self.file.hir;
        match self.tcx().kind(self.tcx().non_null(ty)) {
            TyKind::Adt { def, .. } => {
                matches!(
                    &hir.def(*def).kind,
                    DefKind::Class(c) if c.modifier == mooncake_sema::hir::ClassModifier::Sealed
                ) && self.file.typeck.hierarchy().repr(*def)
                    == mooncake_sema::hierarchy::ClassRepr::Tagged
            }
            _ => false,
        }
    }
}
