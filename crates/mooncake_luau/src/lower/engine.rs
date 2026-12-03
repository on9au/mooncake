//! Engine interop (§4.8): services, creating instances and data types, engine method calls,
//! `IsA` tests and the typed lookups.

use mooncake_sema::Intrinsic;
use mooncake_sema::hir::{DefId, DefKind, ExprId, ExprKind};
use mooncake_span::Span;

use super::nullable::SafeMethod;
use super::{Block, BodyLowerer, FileLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, InterpPart, Stmt, StmtKind, Type, UnOp};

impl FileLowerer<'_> {
    /// Whether a class is an engine service, used by name as its singleton.
    pub(super) fn is_service(&self, class: DefId) -> bool {
        matches!(&self.hir.def(class).kind, DefKind::Class(c) if c.attrs.iter().any(|a| a.name == "service"))
    }

    /// The local holding a service, recording that the file needs it.
    pub(super) fn service(&self, class: DefId) -> Expr {
        let name = self.hir.def(class).name.clone();
        self.services.borrow_mut().insert(name.clone());
        Expr::name(name)
    }

    /// `local Players = game:GetService("Players")`.
    pub(super) fn service_local(&self, name: &str) -> Stmt {
        Stmt::new(
            StmtKind::Local {
                name: name.to_owned(),
                ty: None,
                value: Some(Expr::new(
                    Luau::MethodCall(
                        Box::new(Expr::name("game")),
                        "GetService".to_owned(),
                        vec![Expr::string(name.to_owned())],
                    ),
                    None,
                )),
            },
            None,
        )
    }

    /// An engine definition's Luau path, such as `Enum.Material.Neon` or `CFrame.lookAt`.
    pub(super) fn engine_path(&self, def: DefId) -> Expr {
        if let Some(path) = self.foreign(def, false) {
            return Expr::name(path);
        }
        let path = self.hir.path(def);
        let mut segments = path.split('.');
        let first = segments.next().unwrap_or_default();
        segments.fold(Expr::name(first), Expr::field)
    }
}

/// `value:IsA("Class")`.
pub(super) fn is_a(value: Expr, class: &str) -> Expr {
    Expr::new(
        Luau::MethodCall(
            Box::new(value),
            "IsA".to_owned(),
            vec![Expr::string(class.to_owned())],
        ),
        None,
    )
}

/// `value :: T`.
fn cast(value: Expr, ty: Type) -> Expr {
    Expr::new(Luau::Cast(Box::new(value), ty), None)
}

impl BodyLowerer<'_, '_> {
    /// `Part()` for a creatable class: `Instance.new("Part")`.
    pub(super) fn create(&self, class: DefId) -> Expr {
        let name = self.file.hir.def(class).name.clone();
        Expr::call(
            Expr::field(Expr::name("Instance"), "new"),
            vec![Expr::string(name)],
        )
    }

    /// `x.M(args)` or `x?.M(args)` on an engine object: `x:M(args)`.
    pub(super) fn engine_call(
        &mut self,
        call: ExprId,
        callee: ExprId,
        args: &[ExprId],
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        let ExprKind::Field {
            base,
            ref name,
            safe,
            ..
        } = self.body.expr(callee).kind
        else {
            return Err(Unsupported::new(span, "this call"));
        };
        if safe {
            return self.safe_call(call, base, args, SafeMethod::Engine(name), out);
        }
        let operands: Vec<ExprId> = std::iter::once(base).chain(args.iter().copied()).collect();
        let mut values = self.lower_operands(&operands, out)?;
        let receiver = values.remove(0);
        Ok(method_call(receiver, name, values))
    }

    /// A typed lookup (§4.8) on `base`, looking for objects of class `class`.
    pub(super) fn intrinsic(
        &mut self,
        call: ExprId,
        callee: ExprId,
        args: &[ExprId],
        (kind, class): (Intrinsic, DefId),
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(call).span;
        let ExprKind::Field { base, safe, .. } = self.body.expr(callee).kind else {
            return Err(Unsupported::new(span, "this call"));
        };
        if safe {
            return Err(Unsupported::new(span, "`?.` on a typed lookup"));
        }
        let class_name = self.file.hir.def(class).name.clone();
        let class_ty = Type::Ref(self.file.hir.path(class));
        let operands: Vec<ExprId> = std::iter::once(base).chain(args.iter().copied()).collect();
        let mut values = self.lower_operands(&operands, out)?;
        let receiver = values.remove(0);
        Ok(match kind {
            Intrinsic::FirstChildOf | Intrinsic::FirstAncestorOf => {
                let method = if kind == Intrinsic::FirstChildOf {
                    "FindFirstChildWhichIsA"
                } else {
                    "FindFirstAncestorWhichIsA"
                };
                let found = method_call(receiver, method, vec![Expr::string(class_name)]);
                cast(found, Type::Optional(Box::new(class_ty)))
            }
            Intrinsic::FindChild => {
                let found = method_call(receiver, "FindFirstChild", values);
                let child = self.temp(found, out);
                let test = Expr::binary(
                    BinOp::And,
                    Expr::binary(BinOp::Ne, child.clone(), Expr::nil()),
                    is_a(child.clone(), &class_name),
                );
                Expr::new(
                    Luau::IfElse {
                        branches: vec![(test, cast(child, class_ty))],
                        else_value: Box::new(Expr::nil()),
                    },
                    None,
                )
            }
            Intrinsic::WaitForChild => {
                let name = values.into_iter().next().unwrap_or_else(Expr::nil);
                let name = self.stabilize(name, out);
                let found = method_call(receiver, "WaitForChild", vec![name.clone()]);
                let child = self.temp(found, out);
                let message = match name.kind {
                    Luau::String(text) => Expr::string(format!("{text} isn't a {class_name}")),
                    _ => Expr::new(
                        Luau::Interp(vec![
                            InterpPart::Expr(name),
                            InterpPart::Text(format!(" isn't a {class_name}")),
                        ]),
                        None,
                    ),
                };
                out.push(Stmt::new(
                    StmtKind::If {
                        branches: vec![(
                            Expr::unary(UnOp::Not, is_a(child.clone(), &class_name)),
                            vec![Stmt::new(
                                StmtKind::Call(Expr::call(Expr::name("error"), vec![message])),
                                None,
                            )],
                        )],
                        else_body: None,
                    },
                    None,
                ));
                cast(child, class_ty)
            }
            Intrinsic::ChildrenOf | Intrinsic::DescendantsOf => {
                let method = if kind == Intrinsic::ChildrenOf {
                    "GetChildren"
                } else {
                    "GetDescendants"
                };
                let result = self.fresh.name("tmp");
                out.push(Stmt::new(
                    StmtKind::Local {
                        name: result.clone(),
                        ty: Some(Type::Array(Box::new(class_ty.clone()))),
                        value: Some(Expr::new(Luau::Table(Vec::new()), None)),
                    },
                    None,
                ));
                let child = self.fresh.name("child");
                let insert = Expr::call(
                    Expr::field(Expr::name("table"), "insert"),
                    vec![
                        Expr::name(result.clone()),
                        cast(Expr::name(child.clone()), class_ty),
                    ],
                );
                out.push(Stmt::new(
                    StmtKind::GenericFor {
                        vars: vec!["_".to_owned(), child.clone()],
                        iterable: method_call(receiver, method, Vec::new()),
                        body: vec![Stmt::new(
                            StmtKind::If {
                                branches: vec![(
                                    is_a(Expr::name(child), &class_name),
                                    vec![Stmt::new(StmtKind::Call(insert), None)],
                                )],
                                else_body: None,
                            },
                            None,
                        )],
                    },
                    None,
                ));
                Expr::name(result)
            }
        })
    }

    /// `local tmp = value`, returning `tmp`.
    fn temp(&mut self, value: Expr, out: &mut Block) -> Expr {
        let name = self.fresh.name("tmp");
        out.push(Stmt::new(
            StmtKind::Local {
                name: name.clone(),
                ty: None,
                value: Some(value),
            },
            None,
        ));
        Expr::name(name)
    }

    /// For a `for` loop over `inst.childrenOf::<T>()` or `descendantsOf`, the receiver's method
    /// and the class, so the filter is fused into the loop.
    pub(super) fn fused_lookup(&self, iterable: ExprId) -> Option<(ExprId, &'static str, DefId)> {
        let Some(mooncake_sema::CallRes::Intrinsic(kind, class)) = self.types.call(iterable) else {
            return None;
        };
        let method = match kind {
            Intrinsic::ChildrenOf => "GetChildren",
            Intrinsic::DescendantsOf => "GetDescendants",
            _ => return None,
        };
        let ExprKind::Call { callee, .. } = self.body.expr(iterable).kind else {
            return None;
        };
        let ExprKind::Field {
            base, safe: false, ..
        } = self.body.expr(callee).kind
        else {
            return None;
        };
        Some((base, method, class))
    }

    /// The `IsA` test of an engine class in `x is T`, with `x` already lowered.
    pub(super) fn engine_type_test(
        &mut self,
        value: Expr,
        class: DefId,
        nullable: bool,
        negated: bool,
        span: Span,
    ) -> Result<Expr> {
        let DefKind::Class(_) = &self.file.hir.def(class).kind else {
            return Err(Unsupported::new(span, "this type test"));
        };
        let name = self.file.hir.def(class).name.clone();
        let test = is_a(value.clone(), &name);
        Ok(match (nullable, negated) {
            (false, false) => test,
            (false, true) => Expr::unary(UnOp::Not, test),
            (true, false) => Expr::binary(
                BinOp::And,
                Expr::binary(BinOp::Ne, value, Expr::nil()),
                test,
            ),
            (true, true) => Expr::binary(
                BinOp::Or,
                Expr::binary(BinOp::Eq, value, Expr::nil()),
                Expr::unary(UnOp::Not, test),
            ),
        })
    }
}

/// `receiver:name(args)`.
pub(super) fn method_call(receiver: Expr, name: &str, args: Vec<Expr>) -> Expr {
    Expr::new(
        Luau::MethodCall(Box::new(receiver), name.to_owned(), args),
        None,
    )
}
