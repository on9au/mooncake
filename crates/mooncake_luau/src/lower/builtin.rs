//! The Luau code for each built-in method (the prelude's methods on `String`, `Array`, …).
//! Positions are 0-based in mooncake and shifted at this boundary (§4.4).

use mooncake_sema::Builtin;
use mooncake_sema::hir::ExprId;
use mooncake_sema::ty::TyKind;

use super::lambda::Callback;
use super::{Block, BodyLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, Stmt, StmtKind, UnOp};

impl BodyLowerer<'_, '_> {
    /// Lowers a call of `builtin` on `recv`. Methods that return nothing push their statement
    /// and return a placeholder.
    pub(super) fn builtin(
        &mut self,
        builtin: Builtin,
        call: ExprId,
        recv: Expr,
        args: Vec<Expr>,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        let mut args = args.into_iter();
        let mut arg = || args.next().unwrap_or_else(Expr::nil);
        if Self::loops_over(builtin) {
            // A function value; a lambda written in the call is usually inlined before this.
            let initial = (builtin == Builtin::Fold).then(&mut arg);
            let function = arg();
            // The loop evaluates `recv` last, so it's saved first when the others need saving.
            let reorders = !self.is_stable(&function)
                || initial.as_ref().is_some_and(|value| !self.is_stable(value));
            let recv = if reorders {
                self.stabilize(recv, out)
            } else {
                recv
            };
            let initial = initial.map(|value| self.stabilize(value, out));
            let function = self.stabilize(function, out);
            let callback = Callback::Value(function);
            return self.higher_order(builtin, call, recv, initial, callback, out);
        }
        let lowered = match builtin {
            Builtin::Floor => Expr::call_path("math.floor", vec![recv]),
            Builtin::Ceil => Expr::call_path("math.ceil", vec![recv]),
            Builtin::Round => Expr::call_path("math.round", vec![recv]),
            Builtin::Abs => Expr::call_path("math.abs", vec![recv]),
            // `math.modf` returns the integral part first; the parentheses keep only it.
            Builtin::Trunc => Expr::new(
                Luau::Paren(Box::new(Expr::call_path("math.modf", vec![recv]))),
                None,
            ),
            Builtin::Div => Expr::binary(BinOp::FloorDiv, recv, arg()),
            Builtin::StrLen | Builtin::Len => Expr::unary(UnOp::Len, recv),
            Builtin::Upper => Expr::call_path("string.upper", vec![recv]),
            Builtin::Lower => Expr::call_path("string.lower", vec![recv]),
            Builtin::Sub => {
                let start = arg().plus(1);
                let end = arg();
                Expr::call_path("string.sub", vec![recv, start, end])
            }
            Builtin::Find => {
                let found = Expr::call_path(
                    "string.find",
                    vec![
                        recv,
                        arg(),
                        Expr::number(1),
                        Expr::new(Luau::Bool(true), None),
                    ],
                );
                self.shift_position(found, out)
            }
            Builtin::StrContains => Expr::binary(
                BinOp::Ne,
                Expr::call_path(
                    "string.find",
                    vec![
                        recv,
                        arg(),
                        Expr::number(1),
                        Expr::new(Luau::Bool(true), None),
                    ],
                ),
                Expr::nil(),
            ),
            Builtin::Rep => Expr::call_path("string.rep", vec![recv, arg()]),
            Builtin::Split => Expr::call_path("string.split", vec![recv, arg()]),
            Builtin::ToNumber => Expr::call_path("tonumber", vec![recv]),
            // `tonumber`, then `nil` unless it's integral.
            Builtin::ToInt => {
                let number = self.stabilize(Expr::call_path("tonumber", vec![recv]), out);
                Expr::new(
                    Luau::IfElse {
                        branches: vec![(
                            Expr::binary(
                                BinOp::And,
                                Expr::binary(BinOp::Ne, number.clone(), Expr::nil()),
                                Expr::binary(
                                    BinOp::Eq,
                                    Expr::binary(BinOp::Rem, number.clone(), Expr::number(1)),
                                    Expr::number(0),
                                ),
                            ),
                            number,
                        )],
                        else_value: Box::new(Expr::nil()),
                    },
                    None,
                )
            }
            Builtin::IsEmpty => {
                Expr::binary(BinOp::Eq, Expr::unary(UnOp::Len, recv), Expr::number(0))
            }
            Builtin::First => Expr::index(recv, Expr::number(1)),
            Builtin::Last => {
                let recv = self.stabilize(recv, out);
                Expr::index(recv.clone(), Expr::unary(UnOp::Len, recv))
            }
            Builtin::Contains => Expr::binary(
                BinOp::Ne,
                Expr::call_path("table.find", vec![recv, arg()]),
                Expr::nil(),
            ),
            Builtin::IndexOf => {
                let found = Expr::call_path("table.find", vec![recv, arg()]);
                self.shift_position(found, out)
            }
            // Only valid as a loop's iterable, which the loop lowers itself.
            Builtin::Enumerate => recv,
            Builtin::Push => {
                let value = arg();
                self.statement(
                    Expr::call_path("table.insert", vec![recv, value]),
                    span,
                    out,
                )
            }
            Builtin::Pop => Expr::call_path("table.remove", vec![recv]),
            Builtin::Sort => {
                let less = arg();
                self.statement(Expr::call_path("table.sort", vec![recv, less]), span, out)
            }
            Builtin::ForEach
            | Builtin::MapArray
            | Builtin::Filter
            | Builtin::Any
            | Builtin::All
            | Builtin::FindFirst
            | Builtin::FindIndex
            | Builtin::Fold
            | Builtin::MapForEach
            | Builtin::MapFilter => return Err(Unsupported::new(span, "this call")),
            Builtin::Insert => {
                let index = arg().plus(1);
                let value = arg();
                self.statement(
                    Expr::call_path("table.insert", vec![recv, index, value]),
                    span,
                    out,
                )
            }
            Builtin::RemoveAt => {
                // `table.remove` raises an error past the end; mooncake returns `nil`.
                let recv = self.stabilize(recv, out);
                let index = self.stabilize(arg(), out);
                let in_bounds = Expr::binary(
                    BinOp::And,
                    Expr::binary(BinOp::Ge, index.clone(), Expr::number(0)),
                    Expr::binary(
                        BinOp::Lt,
                        index.clone(),
                        Expr::unary(UnOp::Len, recv.clone()),
                    ),
                );
                Expr::new(
                    Luau::IfElse {
                        branches: vec![(
                            in_bounds,
                            Expr::call_path("table.remove", vec![recv, index.plus(1)]),
                        )],
                        else_value: Box::new(Expr::nil()),
                    },
                    None,
                )
            }
            Builtin::Clear => self.statement(Expr::call_path("table.clear", vec![recv]), span, out),
            Builtin::ContainsKey => Expr::binary(BinOp::Ne, Expr::index(recv, arg()), Expr::nil()),
            Builtin::Keys | Builtin::Values => {
                let ty = self.types.expr(call);
                let elem_ty = match self.tcx().kind(ty) {
                    TyKind::MutArray(elem) => *elem,
                    _ => ty,
                };
                let elem = self.luau_type(elem_ty, span)?;
                let list = self.fresh.name(if builtin == Builtin::Keys {
                    "keys"
                } else {
                    "values"
                });
                let item = self.fresh.name(if builtin == Builtin::Keys {
                    "key"
                } else {
                    "value"
                });
                out.push(Stmt::new(
                    StmtKind::Local {
                        name: list.clone(),
                        ty: Some(crate::ast::Type::Array(Box::new(elem))),
                        value: Some(Expr::new(Luau::Table(Vec::new()), None)),
                    },
                    None,
                ));
                let vars = if builtin == Builtin::Keys {
                    vec![item.clone()]
                } else {
                    vec!["_".to_owned(), item.clone()]
                };
                out.push(Stmt::new(
                    StmtKind::GenericFor {
                        vars,
                        iterable: recv,
                        body: vec![Stmt::new(
                            StmtKind::Call(Expr::call_path(
                                "table.insert",
                                vec![Expr::name(list.clone()), Expr::name(item)],
                            )),
                            None,
                        )],
                    },
                    None,
                ));
                Expr::name(list)
            }
            Builtin::Remove => {
                let key = arg();
                out.push(Stmt::new(
                    StmtKind::Assign {
                        target: Expr::index(recv, key),
                        value: Expr::nil(),
                    },
                    Some(span),
                ));
                Expr::nil()
            }
            // A `Result` receiver is two values, so these are lowered by `result_method`.
            Builtin::ResultOk | Builtin::UnwrapOr | Builtin::Expect => {
                return Err(crate::Unsupported::new(span, "this method"));
            }
            Builtin::ScopeAdd => Expr::call(self.file.runtime_fn("own", span)?, vec![recv, arg()]),
            Builtin::ScopeDestroy => {
                let destroy = Expr::call(self.file.runtime_fn("destroy", span)?, vec![recv]);
                self.statement(destroy, span, out)
            }
        };
        Ok(lowered.with_span(span))
    }

    /// Pushes a call that returns nothing as a statement.
    fn statement(&mut self, call: Expr, span: mooncake_span::Span, out: &mut Block) -> Expr {
        out.push(Stmt::new(StmtKind::Call(call), Some(span)));
        Expr::nil()
    }

    /// Converts the 1-based position a Luau search returns (or `nil`) to a 0-based one.
    fn shift_position(&mut self, found: Expr, out: &mut Block) -> Expr {
        let found = self.stabilize(found, out);
        Expr::new(
            Luau::IfElse {
                branches: vec![(
                    Expr::binary(BinOp::Ne, found.clone(), Expr::nil()),
                    found.plus(-1),
                )],
                else_value: Box::new(Expr::nil()),
            },
            None,
        )
    }
}
