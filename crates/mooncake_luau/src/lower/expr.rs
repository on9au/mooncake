//! Expressions, including `if`/`when` and the statements some expressions need (§4.2).

use mooncake_sema::hir::{
    BinaryOp, DefKind, ExprId, ExprKind, Literal, Origin, Res, StmtKind, StrPart, UnaryOp, WhenCond,
};
use mooncake_sema::{Builtin, CallRes, TestKind, TestSite};
use mooncake_span::Span;

use super::nullable::SafeMethod;
use super::{Block, BodyLowerer, Dest, Result};
use crate::Unsupported;
use crate::ast::{
    BinOp, Expr, ExprKind as Luau, InterpPart, Stmt, StmtKind as LuauStmt, Type, UnOp,
};

/// One arm of a lowered `if`/`when` chain.
pub(super) struct Arm {
    /// The condition and the statements that compute it; `None` for `else`.
    pub(super) cond: Option<(Block, Expr)>,
    /// The statements of the arm's body and its value. A `Result` arm has sent its two values
    /// to the chain's destination already, and has no value here.
    pub(super) body: Block,
    pub(super) value: Option<Expr>,
}

impl BodyLowerer<'_, '_> {
    pub(super) fn span(&self, expr: ExprId) -> Span {
        self.body.expr(expr).span
    }

    pub(super) fn is_never(&self, expr: ExprId) -> bool {
        self.types.expr(expr) == self.tcx().never
    }

    /// Lowers a block whose scope is the Luau block being built: a function body, an arm or a
    /// loop body. Other expressions are lowered with [`Self::lower_to`].
    pub(crate) fn block_into(&mut self, expr: ExprId, dest: &Dest, out: &mut Block) -> Result<()> {
        let ExprKind::Block { stmts, tail } = &self.body.expr(expr).kind else {
            return self.lower_to(expr, dest, out);
        };
        for &stmt in stmts {
            self.stmt(stmt, out)?;
            if out.done {
                return Ok(());
            }
        }
        if let Some(tail) = *tail {
            self.lower_to(tail, dest, out)?;
        }
        Ok(())
    }

    /// Lowers an expression and sends its value to `dest`.
    pub(crate) fn lower_to(&mut self, expr: ExprId, dest: &Dest, out: &mut Block) -> Result<()> {
        let body = self.body;
        // A `Result` is two values; blocks, chains and jumps pass `dest` on below.
        if self.is_result(expr)
            && !matches!(
                &body.expr(expr).kind,
                ExprKind::Block { .. }
                    | ExprKind::If { .. }
                    | ExprKind::When { .. }
                    | ExprKind::Specialize { .. }
                    | ExprKind::Return(_)
                    | ExprKind::Break
                    | ExprKind::Continue
            )
        {
            let pair = self.lower_pair(expr, out)?;
            if out.done {
                return Ok(());
            }
            return self.send_pair(pair, dest, out, self.span(expr));
        }
        match &body.expr(expr).kind {
            ExprKind::Block { stmts, .. } => {
                let declares = stmts
                    .iter()
                    .any(|&s| matches!(body.stmt(s).kind, StmtKind::Let { .. }));
                if !declares {
                    return self.block_into(expr, dest, out);
                }
                // A nested scope: its locals mustn't leak into the enclosing Luau block.
                let mut inner = Block::default();
                self.block_into(expr, dest, &mut inner)?;
                let done = inner.done;
                out.push(Stmt::new(LuauStmt::Do(inner.stmts), Some(self.span(expr))));
                out.done |= done;
                Ok(())
            }
            ExprKind::If { .. } | ExprKind::When { .. } | ExprKind::Specialize { .. } => {
                // A `Result`'s arms send their two values to `dest` themselves.
                let arm_dest = self.is_result(expr).then_some(dest);
                let arms = self.chain(expr, arm_dest, out)?;
                if *dest != Dest::Discard
                    && let Some(value) = self.chain_value(&arms)
                {
                    self.send(value.with_span(self.span(expr)), dest, out);
                    return Ok(());
                }
                self.emit_chain(arms, dest, out);
                Ok(())
            }
            ExprKind::Return(value) => {
                match value {
                    // `return when …` pushes the `return` into each arm (§4.2).
                    Some(value) if self.types.expr(*value) != self.tcx().unit => {
                        self.lower_to(*value, &Dest::Return, out)?;
                        out.done = true;
                    }
                    Some(value) => {
                        self.lower_to(*value, &Dest::Discard, out)?;
                        out.push(Stmt::new(
                            LuauStmt::Return(Vec::new()),
                            Some(self.span(expr)),
                        ));
                    }
                    None => out.push(Stmt::new(
                        LuauStmt::Return(Vec::new()),
                        Some(self.span(expr)),
                    )),
                }
                Ok(())
            }
            ExprKind::Break => {
                out.push(Stmt::new(LuauStmt::Break, Some(self.span(expr))));
                Ok(())
            }
            ExprKind::Continue => {
                out.push(Stmt::new(LuauStmt::Continue, Some(self.span(expr))));
                Ok(())
            }
            _ => {
                let never = self.is_never(expr);
                let value = self.lower_value(expr, out)?;
                if never {
                    self.discard(value, out);
                    out.done = true;
                } else {
                    self.send(value, dest, out);
                }
                Ok(())
            }
        }
    }

    /// Sends a lowered value to `dest`.
    fn send(&mut self, value: Expr, dest: &Dest, out: &mut Block) {
        match dest {
            Dest::Discard => self.discard(value, out),
            Dest::Return => out.push(Stmt::new(LuauStmt::Return(vec![value]), None)),
            Dest::Assign(name) => out.push(Stmt::new(
                LuauStmt::Assign {
                    target: Expr::name(name.clone()),
                    value,
                },
                None,
            )),
            // `Result`s go through `send_pair`; a lone value here is the `nil` of an arm that
            // never finishes.
            Dest::Pair(..) => self.discard(value, out),
        }
    }

    /// Keeps a value's effects: a call becomes a statement, and a value without calls is
    /// dropped.
    pub(super) fn discard(&mut self, value: Expr, out: &mut Block) {
        match value.kind {
            Luau::Call(..) | Luau::MethodCall(..) => {
                let span = value.span;
                out.push(Stmt::new(LuauStmt::Call(value), span));
            }
            _ if contains_call(&value) => out.push(Stmt::new(
                LuauStmt::Local {
                    name: "_".to_owned(),
                    ty: None,
                    value: Some(value),
                },
                None,
            )),
            _ => {}
        }
    }

    /// Lowers an expression whose value is used. Statements it needs go to `out` first.
    pub(crate) fn lower_expr(&mut self, expr: ExprId, out: &mut Block) -> Result<Expr> {
        let value = self.lower_expr_value(expr, out)?;
        // A collection passed as a collection of a supertype: Luau's tables are invariant.
        Ok(if self.types.is_upcast(expr) {
            Expr::new(Luau::Cast(Box::new(value), Type::Named("any")), None)
        } else {
            value
        })
    }

    fn lower_expr_value(&mut self, expr: ExprId, out: &mut Block) -> Result<Expr> {
        if self.is_never(expr) {
            self.lower_to(expr, &Dest::Discard, out)?;
            out.done = true;
            return Ok(Expr::nil());
        }
        let body = self.body;
        let span = self.span(expr);
        // The checker only lets a `Result` go where `lower_to` and `lower_pair` take it.
        if self.is_result(expr) {
            return Err(Unsupported::new(span, "a `Result` used as one value"));
        }
        let lowered = match &body.expr(expr).kind {
            ExprKind::Block { stmts, tail } if stmts.is_empty() => match tail {
                Some(tail) => return self.lower_expr(*tail, out),
                None => Expr::nil(),
            },
            ExprKind::If { .. } | ExprKind::When { .. } | ExprKind::Specialize { .. } => {
                let mut pre = Block::default();
                let arms = self.chain(expr, None, &mut pre)?;
                if let Some(value) = self.chain_value(&arms) {
                    out.extend(pre);
                    return Ok(value.with_span(span));
                }
                let temp = self.declare_temp(expr, out)?;
                out.extend(pre);
                self.emit_chain(arms, &Dest::Assign(temp.clone()), out);
                Expr::name(temp)
            }
            ExprKind::Block { .. } => {
                let temp = self.declare_temp(expr, out)?;
                self.lower_to(expr, &Dest::Assign(temp.clone()), out)?;
                Expr::name(temp)
            }
            _ => self.lower_value(expr, out)?,
        };
        Ok(lowered)
    }

    /// Declares `local tmp: T` for an expression's value, assigned later.
    fn declare_temp(&mut self, expr: ExprId, out: &mut Block) -> Result<String> {
        let temp = self.fresh.name("tmp");
        let ty = self.luau_type(self.types.expr(expr), self.span(expr))?;
        out.push(Stmt::new(
            LuauStmt::Local {
                name: temp.clone(),
                ty: Some(ty),
                value: None,
            },
            None,
        ));
        Ok(temp)
    }

    /// Lowers an expression that isn't a block, `if` or `when`.
    pub(super) fn lower_value(&mut self, expr: ExprId, out: &mut Block) -> Result<Expr> {
        let body = self.body;
        let span = self.span(expr);
        let unsupported = |what| Err(Unsupported::new(span, what));
        let lowered = match &body.expr(expr).kind {
            ExprKind::Literal(literal) => match literal {
                Literal::Int(text) | Literal::Number(text) => {
                    Expr::new(Luau::Number(text.clone()), None)
                }
                Literal::String(text) => Expr::string(text.clone()),
                Literal::Bool(value) => Expr::new(Luau::Bool(*value), None),
                Literal::Nil => Expr::nil(),
            },
            ExprKind::String(parts) => {
                let exprs: Vec<ExprId> = parts
                    .iter()
                    .filter_map(|part| match part {
                        StrPart::Expr(e) => Some(*e),
                        StrPart::Text(_) => None,
                    })
                    .collect();
                if exprs.is_empty() {
                    let text: String = parts
                        .iter()
                        .map(|part| match part {
                            StrPart::Text(text) => text.as_str(),
                            StrPart::Expr(_) => "",
                        })
                        .collect();
                    Expr::string(text)
                } else {
                    let mut values = self.lower_operands(&exprs, out)?.into_iter();
                    let parts = parts
                        .iter()
                        .map(|part| match part {
                            StrPart::Text(text) => InterpPart::Text(text.clone()),
                            StrPart::Expr(_) => {
                                InterpPart::Expr(values.next().unwrap_or_else(Expr::nil))
                            }
                        })
                        .collect();
                    Expr::new(Luau::Interp(parts), None)
                }
            }
            ExprKind::Path { res, .. } => match res {
                Res::Local(local) => {
                    let name = match self.param_exprs.get(local) {
                        Some(value) => value.clone(),
                        None => Expr::name(self.local_name(*local)),
                    };
                    match self.types.cast(expr) {
                        Some(ty) => {
                            Expr::new(Luau::Cast(Box::new(name), self.luau_type(ty, span)?), None)
                        }
                        None => name,
                    }
                }
                Res::Def(def) => match &self.file.hir.def(*def).kind {
                    DefKind::Class(_) if self.file.is_service(*def) => self.file.service(*def),
                    DefKind::Fn(_) => self.fn_ref(*def),
                    DefKind::Global(_) => {
                        let path = self
                            .file
                            .foreign(*def, false)
                            .unwrap_or_else(|| self.file.hir.path(*def));
                        let mut segments = path.split('.');
                        let first = segments.next().unwrap_or_default();
                        segments.fold(Expr::name(first), Expr::field)
                    }
                    _ => return unsupported("this value"),
                },
                Res::ScriptConst { script, local } => {
                    let name = &self.file.hir.body(*script).local(*local).name;
                    Expr::name(self.file.names.luau(name))
                }
                Res::Error => return unsupported("invalid code"),
            },
            ExprKind::Call { callee, args } => self.call(expr, *callee, args, out)?,
            ExprKind::Index { base, index } => self.index(*base, *index, out)?,
            ExprKind::Unary { op, expr: operand } => {
                let value = self.lower_expr(*operand, out)?;
                let op = match op {
                    UnaryOp::Neg => UnOp::Neg,
                    UnaryOp::Not => UnOp::Not,
                };
                Expr::unary(op, value)
            }
            ExprKind::Binary { op, lhs, rhs } => self.binary(expr, *op, *lhs, *rhs, out)?,
            ExprKind::Array(elems) => {
                Expr::new(Luau::Table(self.lower_operands(elems, out)?), None)
            }
            ExprKind::Block { .. }
            | ExprKind::If { .. }
            | ExprKind::When { .. }
            | ExprKind::Specialize { .. } => {
                return self.lower_expr(expr, out);
            }
            ExprKind::Return(_) | ExprKind::Break | ExprKind::Continue => {
                self.lower_to(expr, &Dest::Discard, out)?;
                Expr::nil()
            }
            ExprKind::SelfRef | ExprKind::Super => {
                self.cast_if_needed(expr, Expr::name("self"), span)?
            }
            ExprKind::Field {
                base, safe, name, ..
            } => {
                if !*safe && self.is_result(*base) {
                    return self.result_member(expr, *base, name, out);
                }
                self.field_read(expr, *base, *safe, out)?
            }
            ExprKind::Is {
                expr: tested,
                negated,
                ..
            } => {
                let Some(test) = self.types.type_test(TestSite::Is(expr)) else {
                    return unsupported("this type test");
                };
                let value = if matches!(test.kind, TestKind::Ok | TestKind::Err) {
                    self.result_flag(*tested, out)?
                } else {
                    self.lower_expr(*tested, out)?
                };
                self.type_test(value, test, *negated, span, out)?
            }
            // Luau threads are coroutines: waiting needs no code of its own (§3.11).
            ExprKind::Await(inner) => return self.lower_expr(*inner, out),
            ExprKind::NonNull(inner) if self.is_result(*inner) => {
                return self.non_null_result(expr, *inner, out);
            }
            ExprKind::NonNull(inner) => return self.non_null(expr, *inner, out),
            ExprKind::Try(inner) => return self.try_value(expr, *inner, out),
            ExprKind::Own(inner) => return self.own(expr, *inner, out),
            ExprKind::Lambda {
                params,
                body: lambda_body,
                ..
            } => self.lambda(expr, params, *lambda_body)?,
            ExprKind::Range { .. } | ExprKind::Missing => return unsupported("invalid code"),
        };
        Ok(lowered.with_span(span))
    }

    fn binary(
        &mut self,
        expr: ExprId,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let op = match op {
            BinaryOp::And | BinaryOp::Or => return self.short_circuit(op, lhs, rhs, out),
            BinaryOp::Elvis if self.is_result(lhs) => {
                return self.elvis_result(expr, lhs, rhs, out);
            }
            BinaryOp::Elvis => return self.elvis(expr, lhs, rhs, out),
            BinaryOp::Eq => BinOp::Eq,
            BinaryOp::Ne => BinOp::Ne,
            BinaryOp::Lt => BinOp::Lt,
            BinaryOp::Le => BinOp::Le,
            BinaryOp::Gt => BinOp::Gt,
            BinaryOp::Ge => BinOp::Ge,
            BinaryOp::Add => BinOp::Add,
            BinaryOp::Sub => BinOp::Sub,
            BinaryOp::Mul => BinOp::Mul,
            BinaryOp::Div => BinOp::Div,
            BinaryOp::Rem => BinOp::Rem,
        };
        let mut values = self.lower_operands(&[lhs, rhs], out)?.into_iter();
        let (Some(a), Some(b)) = (values.next(), values.next()) else {
            return Ok(Expr::nil());
        };
        Ok(Expr::binary(op, a, b))
    }

    /// `a && b` and `a || b`. When `b` needs statements they must only run when `a` doesn't
    /// decide the result, so the operator becomes an `if` (§4.2).
    fn short_circuit(
        &mut self,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        out: &mut Block,
    ) -> Result<Expr> {
        let a = self.lower_expr(lhs, out)?;
        let luau_op = if op == BinaryOp::And {
            BinOp::And
        } else {
            BinOp::Or
        };
        // A block with statements assigns the result itself; anything else is tried as an
        // expression first.
        let rhs_is_block = matches!(
            &self.body.expr(rhs).kind,
            ExprKind::Block { stmts, .. } if !stmts.is_empty()
        );
        let mut pre = Block::default();
        let b = if rhs_is_block {
            None
        } else {
            let b = self.lower_expr(rhs, &mut pre)?;
            if pre.is_empty() {
                return Ok(Expr::binary(luau_op, a, b));
            }
            Some(b)
        };
        let temp = self.fresh.name("tmp");
        out.push(Stmt::new(
            LuauStmt::Local {
                name: temp.clone(),
                ty: None,
                value: Some(a),
            },
            None,
        ));
        let cond = if op == BinaryOp::And {
            Expr::name(temp.clone())
        } else {
            Expr::unary(UnOp::Not, Expr::name(temp.clone()))
        };
        let mut branch = pre;
        match b {
            Some(b) => branch.push(Stmt::new(
                LuauStmt::Assign {
                    target: Expr::name(temp.clone()),
                    value: b,
                },
                None,
            )),
            None => self.block_into(rhs, &Dest::Assign(temp.clone()), &mut branch)?,
        }
        out.push(Stmt::new(
            LuauStmt::If {
                branches: vec![(cond, branch.stmts)],
                else_body: None,
            },
            None,
        ));
        Ok(Expr::name(temp))
    }

    /// Lowers sibling operands in order. When a later one needs statements, earlier values
    /// that those statements could change are saved in temporaries first, so evaluation stays
    /// left to right (§4.2).
    pub(super) fn lower_operands(
        &mut self,
        exprs: &[ExprId],
        out: &mut Block,
    ) -> Result<Vec<Expr>> {
        let mut values: Vec<Expr> = Vec::with_capacity(exprs.len());
        for &expr in exprs {
            let mut pre = Block::default();
            let value = self.lower_expr(expr, &mut pre)?;
            if !pre.is_empty() {
                for earlier in &mut values {
                    if !self.is_stable(earlier) {
                        let temp = self.fresh.name("tmp");
                        let saved = std::mem::replace(earlier, Expr::name(temp.clone()));
                        out.push(Stmt::new(
                            LuauStmt::Local {
                                name: temp,
                                ty: None,
                                value: Some(saved),
                            },
                            None,
                        ));
                    }
                }
                out.extend(pre);
            }
            values.push(value);
        }
        Ok(values)
    }

    /// Whether evaluating the expression later gives the same value with no effects: a
    /// literal, or a local nothing reassigns.
    pub(super) fn is_stable(&self, expr: &Expr) -> bool {
        match &expr.kind {
            Luau::Nil | Luau::Bool(_) | Luau::Number(_) | Luau::String(_) => true,
            Luau::Name(name) => !self.mutable.contains(name),
            Luau::Cast(inner, _) => self.is_stable(inner),
            Luau::Field(base, _) => matches!(base.kind, Luau::Name(_)) && self.is_stable(base),
            _ => false,
        }
    }

    /// Returns a stable form of `value`, saving it in a temporary when it isn't one.
    pub(super) fn stabilize(&mut self, value: Expr, out: &mut Block) -> Expr {
        if self.is_stable(&value) {
            return value;
        }
        self.save(value, out)
    }

    /// Saves `value` in a new temporary and returns its name.
    fn save(&mut self, value: Expr, out: &mut Block) -> Expr {
        let temp = self.fresh.name("tmp");
        out.push(Stmt::new(
            LuauStmt::Local {
                name: temp.clone(),
                ty: None,
                value: Some(value),
            },
            None,
        ));
        Expr::name(temp)
    }

    fn call(
        &mut self,
        expr: ExprId,
        callee: ExprId,
        args: &[ExprId],
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.span(expr);
        match self.types.call(expr) {
            Some(CallRes::Fn(def)) => {
                let callee = self.fn_ref(def).with_span(self.span(callee));
                let args = self.lower_operands(args, out)?;
                Ok(Expr::call(callee, args))
            }
            Some(CallRes::Builtin(builtin)) => {
                let ExprKind::Field { base, safe, .. } = self.body.expr(callee).kind else {
                    return Err(Unsupported::new(span, "this call"));
                };
                if matches!(
                    builtin,
                    Builtin::ResultOk | Builtin::UnwrapOr | Builtin::Expect
                ) {
                    return self.result_method(expr, builtin, base, args, out);
                }
                if safe {
                    return self.safe_call(expr, base, args, SafeMethod::Builtin(builtin), out);
                }
                // A lambda written in the call is lowered into the loop.
                if Self::loops_over(builtin)
                    && let Some((&last, leading)) = args.split_last()
                    && let Some(callback) = self.inline_callback(last)
                {
                    let operands: Vec<ExprId> = std::iter::once(base)
                        .chain(leading.iter().copied())
                        .collect();
                    let mut values = self.lower_operands(&operands, out)?;
                    let recv = values.remove(0);
                    let initial = values.pop();
                    let recv = if initial.as_ref().is_some_and(|v| !self.is_stable(v)) {
                        self.stabilize(recv, out)
                    } else {
                        recv
                    };
                    let initial = initial.map(|value| self.stabilize(value, out));
                    return self.higher_order(builtin, expr, recv, initial, callback, out);
                }
                let operands: Vec<ExprId> =
                    std::iter::once(base).chain(args.iter().copied()).collect();
                let mut values = self.lower_operands(&operands, out)?;
                let receiver = values.remove(0);
                self.builtin(builtin, expr, receiver, values, out)
            }
            Some(CallRes::NewMap) => Ok(Expr::new(Luau::Table(Vec::new()), None)),
            Some(CallRes::NewScope) => Ok(Expr::call(
                self.file
                    .runtime_fn("new", span)?
                    .with_span(self.span(callee)),
                Vec::new(),
            )),
            Some(CallRes::ScopeUntil) => {
                let args = self.lower_operands(args, out)?;
                Ok(Expr::call(
                    self.file
                        .runtime_fn("bound", span)?
                        .with_span(self.span(callee)),
                    args,
                ))
            }
            Some(CallRes::Value) => self.call_value(callee, args, out),
            Some(CallRes::Method(dispatch)) => self.method_call(expr, callee, args, dispatch, out),
            Some(CallRes::Engine(_)) => self.engine_call(expr, callee, args, out),
            Some(CallRes::Intrinsic(kind, class)) => {
                self.intrinsic(expr, callee, args, (kind, class), out)
            }
            Some(CallRes::Create(class)) => {
                self.lower_operands(args, out)?;
                Ok(self.create(class).with_span(span))
            }
            Some(CallRes::Construct(class)) => {
                let args = self.lower_operands(args, out)?;
                let new = Expr::field(self.file.engine_path(class), "new");
                Ok(Expr::call(new.with_span(self.span(callee)), args))
            }
            // `Ok(…)` and `Err(…)` are two values, made by `lower_pair`.
            Some(CallRes::Ok | CallRes::Err) => Err(Unsupported::new(span, "this `Result`")),
            Some(CallRes::New(class)) => {
                let class_name = self.file.value_ref(class);
                let args = self.lower_operands(args, out)?;
                Ok(Expr::call(
                    Expr::field(Expr::name(class_name), "new").with_span(self.span(callee)),
                    args,
                ))
            }
            None => Err(Unsupported::new(span, "this call")),
        }
    }

    fn index(&mut self, base: ExprId, index: ExprId, out: &mut Block) -> Result<Expr> {
        let base_ty = self.types.expr(base);
        let is_array = matches!(
            self.tcx().kind(base_ty),
            mooncake_sema::ty::TyKind::Array(_) | mooncake_sema::ty::TyKind::MutArray(_)
        );
        // A 1-based `enumerate()` position indexing its own array needs no shift.
        if is_array
            && let (
                ExprKind::Path {
                    res: Res::Local(array),
                    ..
                },
                ExprKind::Path {
                    res: Res::Local(position),
                    ..
                },
            ) = (&self.body.expr(base).kind, &self.body.expr(index).kind)
            && self.one_based.get(position) == Some(array)
        {
            return Ok(Expr::index(
                Expr::name(self.local_name(*array)),
                Expr::name(self.local_name(*position)),
            ));
        }
        let mut values = self.lower_operands(&[base, index], out)?.into_iter();
        let (Some(base), Some(index)) = (values.next(), values.next()) else {
            return Ok(Expr::nil());
        };
        Ok(Expr::index(
            base,
            if is_array { index.plus(1) } else { index },
        ))
    }

    // ---- if and when ----------------------------------------------------------------------

    /// Lowers the conditions and arms of an `if` or `when`, in source order. Statements needed
    /// before the first condition, such as binding the subject, go to `out`. With `arm_dest`,
    /// each arm sends its value there itself, as a `Result`'s arms do.
    pub(super) fn chain(
        &mut self,
        expr: ExprId,
        arm_dest: Option<&Dest>,
        out: &mut Block,
    ) -> Result<Vec<Arm>> {
        let body = self.body;
        let mut arms = Vec::new();
        match &body.expr(expr).kind {
            ExprKind::If { .. } => {
                let mut current = Some(expr);
                while let Some(id) = current {
                    match &body.expr(id).kind {
                        ExprKind::If {
                            cond,
                            then,
                            else_branch,
                        } => {
                            let mut pre = Block::default();
                            let cond = self.lower_expr(*cond, &mut pre)?;
                            let (block, value) = self.arm(*then, arm_dest)?;
                            arms.push(Arm {
                                cond: Some((pre, cond)),
                                body: block,
                                value,
                            });
                            current = *else_branch;
                        }
                        _ => {
                            let (block, value) = self.arm(id, arm_dest)?;
                            arms.push(Arm {
                                cond: None,
                                body: block,
                                value,
                            });
                            current = None;
                        }
                    }
                }
            }
            ExprKind::When {
                subject,
                arms: when_arms,
            } => {
                let subject = match subject {
                    // A `Result` is tested by its flag.
                    Some(subject) if self.is_result(*subject) => {
                        let ty = self.types.expr(*subject);
                        let pair = self.lower_pair(*subject, out)?;
                        let (flag, _) = self.stable_pair(pair, out);
                        Some((flag, ty))
                    }
                    Some(subject) => {
                        let ty = self.types.expr(*subject);
                        let changes = self.when_conds_have_statements(when_arms);
                        Some((self.subject_value(*subject, changes, out)?, ty))
                    }
                    None => None,
                };
                for arm in when_arms {
                    if self.types.is_unreachable_arm(arm.body) {
                        continue;
                    }
                    let is_else = arm.conds.iter().any(|c| matches!(c, WhenCond::Else));
                    let cond = if is_else {
                        None
                    } else {
                        let mut pre = Block::default();
                        let mut tests: Vec<Expr> = Vec::new();
                        for (index, cond) in arm.conds.iter().enumerate() {
                            let test = match (cond, &subject) {
                                (WhenCond::Expr(cond), None) => self.lower_expr(*cond, &mut pre)?,
                                (WhenCond::Expr(cond), Some((subject, ty))) => {
                                    self.subject_test(subject, *ty, *cond, &mut pre)?
                                }
                                (WhenCond::Is { negated, .. }, Some((subject, _))) => {
                                    let site = TestSite::WhenArm {
                                        body: arm.body,
                                        cond: index,
                                    };
                                    let span = self.span(arm.body);
                                    let Some(test) = self.types.type_test(site) else {
                                        return Err(Unsupported::new(span, "this type test"));
                                    };
                                    self.type_test(subject.clone(), test, *negated, span, &mut pre)?
                                }
                                (WhenCond::Is { .. } | WhenCond::Else, _) => {
                                    return Err(Unsupported::new(
                                        self.span(arm.body),
                                        "this condition",
                                    ));
                                }
                            };
                            tests.push(test);
                        }
                        let test = tests
                            .into_iter()
                            .reduce(|a, b| Expr::binary(BinOp::Or, a, b))
                            .unwrap_or_else(|| Expr::new(Luau::Bool(false), None));
                        Some((pre, test))
                    };
                    let (block, value) = self.arm(arm.body, arm_dest)?;
                    let stop = cond.is_none();
                    arms.push(Arm {
                        cond,
                        body: block,
                        value,
                    });
                    if stop {
                        break;
                    }
                }
                // The arms cover every case, so the last needn't test: Luau then sees that
                // every path produces a value.
                if self.types.is_exhaustive(expr)
                    && let Some(last) = arms.last_mut()
                    && last.cond.as_ref().is_some_and(|(pre, _)| pre.is_empty())
                {
                    last.cond = None;
                }
            }
            ExprKind::Specialize {
                subject,
                arms: spec_arms,
            } => {
                let subject = self.subject_value(*subject, false, out)?;
                for arm in spec_arms {
                    let cond = match &arm.ty {
                        None => None,
                        Some(_) => {
                            let span = self.span(arm.body);
                            let Some(test) = self.types.type_test(TestSite::Specialize(arm.body))
                            else {
                                return Err(Unsupported::new(span, "this type test"));
                            };
                            let mut pre = Block::default();
                            let test =
                                self.type_test(subject.clone(), test, false, span, &mut pre)?;
                            Some((pre, test))
                        }
                    };
                    let (block, value) = self.arm(arm.body, arm_dest)?;
                    let stop = cond.is_none();
                    arms.push(Arm {
                        cond,
                        body: block,
                        value,
                    });
                    if stop {
                        break;
                    }
                }
            }
            _ => return Err(Unsupported::new(self.span(expr), "this expression")),
        }
        Ok(arms)
    }

    /// The value a `when` or `specialize` tests. A local subject is tested directly, so Luau
    /// refines it in the arms as the checker does; a mutable one is copied first if `changes`,
    /// when the conditions' statements could change it. Any other subject is saved in a
    /// temporary.
    fn subject_value(&mut self, subject: ExprId, changes: bool, out: &mut Block) -> Result<Expr> {
        let body = self.body;
        if let ExprKind::Path {
            res: Res::Local(local),
            ..
        } = body.expr(subject).kind
            && !self.param_exprs.contains_key(&local)
            && (!body.local(local).mutable || !changes)
        {
            return Ok(Expr::name(self.local_name(local)));
        }
        let value = self.lower_expr(subject, out)?;
        // Each read of an engine property crosses into the engine, so the arms test a copy.
        let engine_property = self.types.field(subject).is_some_and(|field| {
            let hir = self.file.hir;
            hir.def(field).parent.is_some_and(|class| {
                matches!(&hir.def(class).kind, DefKind::Class(c) if c.origin == Origin::Extern)
            })
        });
        Ok(if engine_property {
            self.save(value, out)
        } else {
            self.stabilize(value, out)
        })
    }

    /// The test `subject == value` of one `when` condition. Over a `Bool`, `true` and `false`
    /// test the subject directly.
    fn subject_test(
        &mut self,
        subject: &Expr,
        ty: mooncake_sema::ty::TyId,
        cond: ExprId,
        pre: &mut Block,
    ) -> Result<Expr> {
        if ty == self.tcx().bool
            && let ExprKind::Literal(Literal::Bool(value)) = self.body.expr(cond).kind
        {
            return Ok(if value {
                subject.clone()
            } else {
                Expr::unary(UnOp::Not, subject.clone())
            });
        }
        let value = self.lower_expr(cond, pre)?;
        Ok(Expr::binary(BinOp::Eq, subject.clone(), value))
    }

    /// Lowers an arm's body to its statements and value. A block's statements share the arm's
    /// Luau scope. With `dest`, the arm sends its value there and has none of its own.
    fn arm(&mut self, expr: ExprId, dest: Option<&Dest>) -> Result<(Block, Option<Expr>)> {
        let mut block = Block::default();
        if let Some(dest) = dest {
            self.block_into(expr, dest, &mut block)?;
            return Ok((block, None));
        }
        let body = self.body;
        let value = match &body.expr(expr).kind {
            ExprKind::Block { stmts, tail } => {
                for &stmt in stmts {
                    self.stmt(stmt, &mut block)?;
                    if block.done {
                        return Ok((block, Some(Expr::nil())));
                    }
                }
                match tail {
                    Some(tail) => self.arm_value(*tail, &mut block)?,
                    None => Expr::nil(),
                }
            }
            _ => self.arm_value(expr, &mut block)?,
        };
        Ok((block, Some(value)))
    }

    /// The value an arm ends in. One without a value, such as an `if` without `else`, is lowered
    /// as statements.
    fn arm_value(&mut self, expr: ExprId, out: &mut Block) -> Result<Expr> {
        if self.types.expr(expr) == self.tcx().unit {
            self.lower_to(expr, &Dest::Discard, out)?;
            return Ok(Expr::nil());
        }
        self.lower_expr(expr, out)
    }

    /// The chain as one Luau `if` expression, when it has an `else` and nothing needs a
    /// statement.
    pub(super) fn chain_value(&self, arms: &[Arm]) -> Option<Expr> {
        let (last, rest) = arms.split_last()?;
        let pure = |arm: &Arm| {
            arm.body.is_empty() && arm.cond.as_ref().is_none_or(|(pre, _)| pre.is_empty())
        };
        if last.cond.is_some() || !arms.iter().all(pure) {
            return None;
        }
        let last_value = last.value.clone()?;
        if rest.is_empty() {
            return Some(last_value);
        }
        let branches = rest
            .iter()
            .map(|arm| Some((arm.cond.as_ref()?.1.clone(), arm.value.clone()?)))
            .collect::<Option<_>>()?;
        Some(Expr::new(
            Luau::IfElse {
                branches,
                else_value: Box::new(last_value),
            },
            None,
        ))
    }

    /// Emits the chain as an `if` statement, sending each arm's value to `dest`.
    pub(super) fn emit_chain(&mut self, arms: Vec<Arm>, dest: &Dest, out: &mut Block) {
        // Built from the last arm back, so a condition that needs statements nests them in the
        // previous arm's `else`.
        let mut else_body: Option<Vec<Stmt>> = None;
        for arm in arms.into_iter().rev() {
            let mut body = arm.body;
            if !body.done
                && let Some(value) = arm.value
            {
                self.send(value, dest, &mut body);
            }
            let Some((pre, cond)) = arm.cond else {
                else_body = Some(body.stmts);
                continue;
            };
            let mut else_stmts = else_body.take().unwrap_or_default();
            let stmt = match else_stmts.pop() {
                // An `else` holding only an `if` becomes `elseif`.
                Some(Stmt {
                    kind:
                        LuauStmt::If {
                            mut branches,
                            else_body: inner_else,
                        },
                    ..
                }) if else_stmts.is_empty() => {
                    branches.insert(0, (cond, body.stmts));
                    LuauStmt::If {
                        branches,
                        else_body: inner_else,
                    }
                }
                last => {
                    else_stmts.extend(last);
                    LuauStmt::If {
                        branches: vec![(cond, body.stmts)],
                        else_body: Some(else_stmts).filter(|s| !s.is_empty()),
                    }
                }
            };
            let mut stmts = pre.stmts;
            stmts.push(Stmt::new(stmt, None));
            else_body = Some(stmts);
        }
        for stmt in else_body.unwrap_or_default() {
            out.push(stmt);
        }
    }
}

/// Whether evaluating the expression may run a call.
pub(super) fn contains_call(expr: &Expr) -> bool {
    match &expr.kind {
        Luau::Call(..) | Luau::MethodCall(..) => true,
        Luau::Nil | Luau::Bool(_) | Luau::Number(_) | Luau::String(_) | Luau::Name(_) => false,
        Luau::Interp(parts) => parts
            .iter()
            .any(|p| matches!(p, InterpPart::Expr(e) if contains_call(e))),
        Luau::Field(base, _) | Luau::Unary(_, base) | Luau::Paren(base) | Luau::Cast(base, _) => {
            contains_call(base)
        }
        Luau::Index(a, b) | Luau::Binary(_, a, b) => contains_call(a) || contains_call(b),
        Luau::IfElse {
            branches,
            else_value,
        } => {
            contains_call(else_value)
                || branches
                    .iter()
                    .any(|(c, v)| contains_call(c) || contains_call(v))
        }
        Luau::Table(items) => items.iter().any(contains_call),
        Luau::Constructor(entries) => entries.iter().any(|(_, v)| contains_call(v)),
        // Creating a function runs nothing.
        Luau::Function(_) => false,
        Luau::Record(entries) => entries.iter().any(|(_, v)| contains_call(v)),
    }
}
