//! Lambdas, function values and calls of them (M9).

use mooncake_sema::Builtin;
use mooncake_sema::hir::{DefId, DefKind, ExprId, ExprKind, LambdaParam, LocalId, Node, Origin};
use mooncake_sema::ty::TyKind;

use super::{Block, BodyLowerer, Dest, Result};
use crate::Unsupported;
use crate::ast::{Expr, ExprKind as Luau, Function, Stmt, StmtKind, Type, UnOp};

impl BodyLowerer<'_, '_> {
    /// `|params| body` becomes `function(params): ret … end`. A `return` inside returns from it.
    pub(super) fn lambda(
        &mut self,
        expr: ExprId,
        params: &[LambdaParam],
        body: ExprId,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let TyKind::Fn {
            params: param_tys,
            ret,
            ..
        } = self.tcx().kind(self.types.expr(expr))
        else {
            return Err(Unsupported::new(span, "this lambda"));
        };
        let luau_params = params
            .iter()
            .zip(param_tys)
            .map(|(param, &ty)| Ok((self.local_name(param.local), self.luau_type(ty, span)?)))
            .collect::<Result<Vec<_>>>()?;
        let ret_ty = *ret;
        let ret = if *ret == self.tcx().unit {
            None
        } else {
            Some(self.luau_type(*ret, span)?)
        };
        let dest = if ret.is_some() {
            Dest::Return
        } else {
            Dest::Discard
        };
        let arity = self.arity(ret_ty);
        let outer_arity = std::mem::replace(&mut self.ret_arity, arity);
        let mut block = Block::default();
        let lowered = self.block_into(body, &dest, &mut block);
        self.ret_arity = outer_arity;
        lowered?;
        Ok(Expr::new(
            Luau::Function(Box::new(Function {
                name: String::new(),
                params: luau_params,
                ret,
                body: block.stmts,
            })),
            None,
        ))
    }

    /// A named function used as a value, or the callee of a call of it: its Luau name or path.
    pub(super) fn fn_ref(&self, def: DefId) -> Expr {
        let hir = self.file.hir;
        if Some(def) == hir.lang.panic {
            return Expr::name("error");
        }
        match &hir.def(def).kind {
            // An associated function lives in its class's table: `Point.origin`.
            DefKind::Fn(f) if f.origin == Origin::User => match self.assoc_class(def) {
                Some(class) => Expr::field(
                    Expr::name(self.file.value_ref(class)),
                    &self.file.names.member(&hir.def(def).name),
                ),
                None => Expr::name(self.file.value_ref(def)),
            },
            _ => {
                let path = self
                    .file
                    .foreign(def, false)
                    .unwrap_or_else(|| hir.path(def));
                let mut segments = path.split('.');
                let first = segments.next().unwrap_or_default();
                segments.fold(Expr::name(first), Expr::field)
            }
        }
    }

    /// `f(args)` where `f` is a function value: a local, a field or any other expression.
    pub(super) fn call_value(
        &mut self,
        callee: ExprId,
        args: &[ExprId],
        out: &mut Block,
    ) -> Result<Expr> {
        let operands: Vec<ExprId> = std::iter::once(callee)
            .chain(args.iter().copied())
            .collect();
        let mut values = self.lower_operands(&operands, out)?;
        let function = values.remove(0);
        // Luau parses `(…)(args)` only with the parentheses.
        let function = match function.kind {
            Luau::Name(_) | Luau::Field(..) | Luau::Index(..) | Luau::Call(..) => function,
            _ => Expr::new(Luau::Paren(Box::new(function)), None),
        };
        Ok(Expr::call(function, values))
    }
}

/// The function a higher-order built-in method calls for each element.
pub(super) enum Callback {
    /// A lambda written in the call, whose body is lowered into the loop with its parameters
    /// bound to the loop's variables.
    Inline { params: Vec<LocalId>, body: ExprId },
    /// Any other function value, called in the loop.
    Value(Expr),
}

impl BodyLowerer<'_, '_> {
    /// Whether a built-in method takes a function it calls for each element, and lowers to a
    /// loop.
    pub(super) fn loops_over(builtin: Builtin) -> bool {
        matches!(
            builtin,
            Builtin::ForEach
                | Builtin::MapArray
                | Builtin::Filter
                | Builtin::Any
                | Builtin::All
                | Builtin::FindFirst
                | Builtin::FindIndex
                | Builtin::Fold
                | Builtin::MapForEach
                | Builtin::MapFilter
        )
    }

    /// The lambda an argument is, when its body can be lowered into a loop: one without a
    /// `return` or `?`, which would leave the loop's function instead of the lambda.
    pub(super) fn inline_callback(&self, arg: ExprId) -> Option<Callback> {
        let ExprKind::Lambda { params, body, .. } = &self.body.expr(arg).kind else {
            return None;
        };
        let mut returns = false;
        self.body.walk(*body, &mut |node| {
            if let Node::Expr(id) = node {
                returns |= matches!(
                    self.body.expr(id).kind,
                    ExprKind::Return(_) | ExprKind::Try(_)
                );
            }
            !returns
        });
        (!returns).then(|| Callback::Inline {
            params: params.iter().map(|param| param.local).collect(),
            body: *body,
        })
    }

    /// Lowers a higher-order built-in method to a loop over `recv`. `initial` is `fold`'s
    /// starting value.
    pub(super) fn higher_order(
        &mut self,
        builtin: Builtin,
        call: ExprId,
        recv: Expr,
        initial: Option<Expr>,
        callback: Callback,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        // The method's own result type: a safe call `xs?.map(…)` makes the call's nullable.
        let call_ty = self.types.expr(call);
        let result_ty = match (builtin, &self.body.expr(call).kind) {
            (Builtin::FindFirst | Builtin::FindIndex, _) => call_ty,
            // `fold<A>`'s `A` is its initial value's type.
            (Builtin::Fold, ExprKind::Call { args, .. }) => match args.first() {
                Some(&initial) => self.types.expr(initial),
                None => call_ty,
            },
            _ => self.tcx().non_null(call_ty),
        };
        let over_map = matches!(builtin, Builtin::MapForEach | Builtin::MapFilter);
        let arity = if over_map || builtin == Builtin::Fold {
            2
        } else {
            1
        };
        // The loop's variables: the lambda's parameters, or fresh names to call a value with.
        let names: Vec<String> = match &callback {
            Callback::Inline { params, .. } => {
                params.iter().map(|&local| self.local_name(local)).collect()
            }
            Callback::Value(_) => match (over_map, builtin == Builtin::Fold) {
                (true, _) => vec![self.fresh.name("key"), self.fresh.name("value")],
                (_, true) => vec![self.fresh.name("acc"), self.fresh.name("item")],
                _ => vec![self.fresh.name("item")],
            },
        };
        if names.len() != arity {
            return Err(Unsupported::new(span, "this call"));
        }
        let element = names[arity - 1].clone();
        let folded = (builtin == Builtin::Fold).then(|| self.fresh.name("folded"));
        let index = (builtin == Builtin::FindIndex).then(|| self.fresh.name("index"));
        let result = match builtin {
            Builtin::MapArray | Builtin::Filter | Builtin::MapFilter => Some("results"),
            Builtin::Any => Some("found"),
            Builtin::All => Some("every"),
            Builtin::FindFirst => Some("found"),
            Builtin::FindIndex => Some("position"),
            _ => None,
        }
        .map(|base| self.fresh.name(base));

        // Before the loop: the result's local.
        let declare = |name: &String, ty: Option<Type>, value: Expr| {
            Stmt::new(
                StmtKind::Local {
                    name: name.clone(),
                    ty,
                    value: Some(value),
                },
                None,
            )
        };
        if let Some(result) = &result {
            let (ty, value) = match builtin {
                Builtin::Any => (None, Expr::new(Luau::Bool(false), None)),
                Builtin::All => (None, Expr::new(Luau::Bool(true), None)),
                Builtin::MapArray | Builtin::Filter | Builtin::MapFilter => (
                    Some(self.luau_type(result_ty, span)?),
                    Expr::new(Luau::Table(Vec::new()), None),
                ),
                _ => (Some(self.luau_type(result_ty, span)?), Expr::nil()),
            };
            out.push(declare(result, ty, value));
        }
        if let Some(folded) = &folded {
            let ty = self.luau_type(result_ty, span)?;
            out.push(declare(folded, Some(ty), initial.unwrap_or_else(Expr::nil)));
        }

        // The loop body: bind `fold`'s accumulator, compute the callback's value, act on it.
        let mut body = Block::default();
        if let Some(folded) = &folded {
            body.push(declare(&names[0], None, Expr::name(folded.clone())));
        }
        let discards = matches!(builtin, Builtin::ForEach | Builtin::MapForEach);
        let value = match callback {
            Callback::Inline { body: lambda, .. } if discards => {
                self.block_into(lambda, &Dest::Discard, &mut body)?;
                None
            }
            Callback::Inline { body: lambda, .. } => Some(self.lower_expr(lambda, &mut body)?),
            Callback::Value(function) => {
                let args = names.iter().map(|name| Expr::name(name.clone())).collect();
                let called = Expr::call(function, args);
                if discards {
                    body.push(Stmt::new(StmtKind::Call(called), None));
                    None
                } else {
                    Some(called)
                }
            }
        };
        let push = |list: &str, item: Expr| {
            Stmt::new(
                StmtKind::Call(Expr::call_path(
                    "table.insert",
                    vec![Expr::name(list.to_owned()), item],
                )),
                None,
            )
        };
        let when = |cond: Expr, then: Vec<Stmt>| {
            Stmt::new(
                StmtKind::If {
                    branches: vec![(cond, then)],
                    else_body: None,
                },
                None,
            )
        };
        let set = |name: &str, value: Expr| {
            Stmt::new(
                StmtKind::Assign {
                    target: Expr::name(name.to_owned()),
                    value,
                },
                None,
            )
        };
        let brk = || Stmt::new(StmtKind::Break, None);
        if let Some(value) = value {
            let result = result.as_deref().unwrap_or_default();
            let item = Expr::name(element.clone());
            match builtin {
                Builtin::MapArray => body.push(push(result, value)),
                Builtin::Filter => body.push(when(value, vec![push(result, item)])),
                Builtin::MapFilter => body.push(when(
                    value,
                    vec![Stmt::new(
                        StmtKind::Assign {
                            target: Expr::index(
                                Expr::name(result.to_owned()),
                                Expr::name(names[0].clone()),
                            ),
                            value: item,
                        },
                        None,
                    )],
                )),
                Builtin::Any => body.push(when(
                    value,
                    vec![set(result, Expr::new(Luau::Bool(true), None)), brk()],
                )),
                Builtin::All => body.push(when(
                    Expr::unary(UnOp::Not, value),
                    vec![set(result, Expr::new(Luau::Bool(false), None)), brk()],
                )),
                Builtin::FindFirst => body.push(when(value, vec![set(result, item), brk()])),
                Builtin::FindIndex => {
                    let position = Expr::name(index.clone().unwrap_or_default()).plus(-1);
                    body.push(when(value, vec![set(result, position), brk()]));
                }
                Builtin::Fold => body.push(set(folded.as_deref().unwrap_or_default(), value)),
                _ => return Err(Unsupported::new(span, "this call")),
            }
        }

        let vars = if over_map {
            names.clone()
        } else {
            vec![index.unwrap_or_else(|| "_".to_owned()), element]
        };
        out.push(Stmt::new(
            StmtKind::GenericFor {
                vars,
                iterable: recv,
                body: body.stmts,
            },
            Some(span),
        ));
        Ok(match (result, folded) {
            (Some(name), _) | (None, Some(name)) => Expr::name(name),
            (None, None) => Expr::nil(),
        })
    }
}
