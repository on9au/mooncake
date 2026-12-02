//! Expressions on objects of user classes: field reads, method calls and casts (§4.6).

use mooncake_sema::Dispatch;
use mooncake_sema::hir::{DefId, DefKind, ExprId, ExprKind};
use mooncake_span::Span;

use super::nullable::SafeMethod;
use super::{Block, BodyLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau};

impl BodyLowerer<'_, '_> {
    /// Wraps a value in `(v :: T)` when the checker recorded a smart cast Luau can't see.
    pub(super) fn cast_if_needed(&self, expr: ExprId, value: Expr, span: Span) -> Result<Expr> {
        Ok(match self.types.cast(expr) {
            Some(ty) => Expr::new(Luau::Cast(Box::new(value), self.luau_type(ty, span)?), None),
            None => value,
        })
    }

    /// The class an associated function belongs to.
    pub(super) fn assoc_class(&self, def: DefId) -> Option<DefId> {
        let hir = self.file.hir;
        match &hir.def(hir.def(def).parent?).kind {
            DefKind::Impl(imp) => imp.target,
            _ => None,
        }
    }

    fn member_name(&self, def: DefId) -> String {
        self.file
            .names
            .luau(&self.file.hir.def(def).name)
            .to_owned()
    }

    /// `x.f` or `x?.f` on an object.
    pub(super) fn field_read(
        &mut self,
        expr: ExprId,
        base: ExprId,
        safe: bool,
        out: &mut Block,
    ) -> Result<Expr> {
        let span = self.body.expr(expr).span;
        let Some(field) = self.types.field(expr) else {
            return Err(Unsupported::new(span, "this member"));
        };
        // `Vector3.zero`, `Enum.Material.Neon`: a static property of an engine class.
        if matches!(&self.file.hir.def(field).kind, DefKind::Field(f) if f.is_static) {
            return Ok(self.file.engine_path(field));
        }
        let name = self.file.names.member(&self.file.hir.def(field).name);
        if safe {
            let receiver = self.safe_receiver(base, out)?;
            return Ok(Expr::new(
                Luau::IfElse {
                    branches: vec![(
                        Expr::binary(BinOp::Ne, receiver.clone(), Expr::nil()),
                        Expr::field(receiver, &name),
                    )],
                    else_value: Box::new(Expr::nil()),
                },
                None,
            ));
        }
        let receiver = self.lower_expr(base, out)?;
        self.cast_if_needed(expr, Expr::field(receiver, &name), span)
    }

    /// `x.m(args)`, `x?.m(args)` or `super.m(args)`, dispatched as the checker decided.
    pub(super) fn method_call(
        &mut self,
        call: ExprId,
        callee: ExprId,
        args: &[ExprId],
        dispatch: Dispatch,
        out: &mut Block,
    ) -> Result<Expr> {
        let body = self.body;
        let span = body.expr(call).span;
        let ExprKind::Field {
            base,
            ref name,
            safe,
            ..
        } = body.expr(callee).kind
        else {
            return Err(Unsupported::new(span, "this call"));
        };
        if safe {
            return self.safe_call(call, base, args, SafeMethod::Object(name, dispatch), out);
        }
        let (receiver, args) = if matches!(body.expr(base).kind, ExprKind::Super) {
            (Expr::name("self"), self.lower_operands(args, out)?)
        } else {
            let operands: Vec<ExprId> = std::iter::once(base).chain(args.iter().copied()).collect();
            let mut values = self.lower_operands(&operands, out)?;
            let receiver = values.remove(0);
            (receiver, values)
        };
        Ok(self
            .object_call(receiver, name, args, dispatch)
            .with_span(span))
    }

    /// The call of method `method` (its mooncake name): `Owner.m(receiver, args)` for a static
    /// call, `receiver:m(args)` for a dynamic one, and `Introducer.m(receiver, args)` through a
    /// tagged hierarchy's switch.
    pub(super) fn object_call(
        &self,
        receiver: Expr,
        method: &str,
        args: Vec<Expr>,
        dispatch: Dispatch,
    ) -> Expr {
        let args_with = |receiver| std::iter::once(receiver).chain(args.clone()).collect();
        match dispatch {
            Dispatch::Static(owner) => {
                let member = self.file.impl_member(owner, method);
                let owner = Expr::name(self.member_name(owner));
                Expr::call(Expr::field(owner, &member), args_with(receiver))
            }
            Dispatch::Switch(introducer) => {
                let member = self.file.names.member(method);
                let introducer = Expr::name(self.member_name(introducer));
                Expr::call(Expr::field(introducer, &member), args_with(receiver))
            }
            Dispatch::Dynamic => Expr::new(
                Luau::MethodCall(Box::new(receiver), self.file.names.member(method), args),
                None,
            ),
        }
    }
}
