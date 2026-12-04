//! Typing user classes and interfaces: construction, fields, methods, associated functions and
//! `super` calls (§3.5, M6).

use mooncake_span::{Diagnostic, Span};

use super::body::{BodyChecker, Expect};
use super::classes::Method;
use super::{A, CallRes, Dispatch};
use crate::codes::{
    ABSTRACT_INSTANTIATION, ABSTRACT_SUPER_CALL, INVALID_ASSIGNMENT, NO_SUCH_MEMBER, NOT_A_VALUE,
    NOT_CALLABLE, PRIVATE_ITEM, WRONG_CALL_FORM,
};
use crate::hierarchy::ClassRepr;
use crate::hir::{
    ClassModifier, CtorBody, DefId, DefKind, ExprId, ExprKind, Origin, Res, Visibility,
};
use crate::ty::{TyId, TyKind};

/// A member access `base.name` or `base?.name`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Access<'n> {
    /// The access, or the call it's the callee of.
    pub(super) id: ExprId,
    pub(super) base: ExprId,
    pub(super) name: &'n str,
    pub(super) name_span: Span,
    pub(super) safe: bool,
}

/// What a name means on a class or interface.
enum Member {
    Field(DefId),
    Method(Method),
    Assoc(DefId),
}

impl BodyChecker<'_, '_> {
    /// The user class or interface a type is, if it is one.
    pub(super) fn user_type(&self, ty: TyId) -> Option<DefId> {
        match self.kind(ty) {
            TyKind::Adt { def, .. } => match &self.cx.hir.def(*def).kind {
                DefKind::Class(c) if c.origin == Origin::User => Some(*def),
                DefKind::Interface(_) => Some(*def),
                _ => None,
            },
            _ => None,
        }
    }

    fn adt(&mut self, def: DefId) -> TyId {
        self.cx.tcx.intern(TyKind::Adt {
            def,
            args: Vec::new(),
        })
    }

    /// What `name` means on `owner`, recorded for the name at `name_span`.
    fn member(&mut self, owner: DefId, name: &str, name_span: Span) -> Option<Member> {
        let member = self.user_member(owner, name)?;
        let def = match &member {
            Member::Field(def) | Member::Assoc(def) => *def,
            Member::Method(method) => method.imp.unwrap_or(method.intro),
        };
        self.types.member_refs.insert(name_span, def);
        self.check_member_visibility(&member, name_span);
        Some(member)
    }

    /// Reports a private member of another file's class (E0225, §3.13). A method is as visible as
    /// its introducing declaration, and an interface's methods as the interface (Q55).
    fn check_member_visibility(&mut self, member: &Member, span: Span) {
        let hir = self.cx.hir;
        let declared = match member {
            Member::Field(def) | Member::Assoc(def) => *def,
            Member::Method(method) => match hir.def(method.introducer).kind {
                DefKind::Interface(_) => method.introducer,
                _ => method.intro,
            },
        };
        let def = hir.def(declared);
        let home = def.span.file();
        if def.visibility != Visibility::Private || home == span.file() {
            return;
        }
        let kind = match member {
            Member::Field(_) => "field",
            Member::Assoc(_) => "associated function",
            Member::Method(_) => "method",
        };
        let name = match member {
            Member::Field(d) | Member::Assoc(d) => hir.def(*d).name.clone(),
            Member::Method(method) => hir.def(method.intro).name.clone(),
        };
        let module = hir
            .files()
            .iter()
            .find(|f| f.file == home)
            .and_then(|f| f.module.as_ref())
            .map_or_else(
                || "its file".to_owned(),
                |path| format!("`{}`", path.join(".")),
            );
        self.error(
            Diagnostic::error(
                PRIVATE_ITEM,
                span,
                format!("the {kind} `{name}` is private to {module}"),
            )
            .with_label(span, "used from another file")
            .with_label(def.span, "declared without `pub`")
            .with_help("mark it `pub` to use it from other files"),
        );
    }

    fn user_member(&mut self, owner: DefId, name: &str) -> Option<Member> {
        if let DefKind::Interface(_) = self.cx.hir.def(owner).kind {
            let intro = self.cx.interfaces.get(&owner)?.get(name).copied()?;
            return Some(Member::Method(Method {
                intro,
                introducer: owner,
                owner: None,
                imp: None,
                overridable: true,
            }));
        }
        let members = self.cx.class_members(owner);
        if let Some(&field) = members.fields.get(name) {
            return Some(Member::Field(field));
        }
        if let Some(&method) = members.methods.get(name) {
            return Some(Member::Method(method));
        }
        members.assoc.get(name).map(|&def| Member::Assoc(def))
    }

    /// How a call of `method` on a receiver of static type `owner` reaches its implementation:
    /// statically when it can't be overridden there (§4.6), else through the metatable or, in a
    /// tagged hierarchy, the closed-world switch (§4.7).
    fn dispatch(&self, owner: DefId, method: &Method) -> Dispatch {
        let final_class = matches!(
            &self.cx.hir.def(owner).kind,
            DefKind::Class(c) if c.modifier == ClassModifier::Final
        );
        match method.owner {
            Some(implementation) if final_class || !method.overridable => {
                Dispatch::Static(implementation)
            }
            _ if self.cx.hierarchy.repr(owner) == ClassRepr::Tagged => {
                Dispatch::Switch(method.introducer)
            }
            _ => Dispatch::Dynamic,
        }
    }

    fn no_member(&mut self, owner: DefId, access: Access<'_>) {
        let owner_name = self.cx.hir.def(owner).name.clone();
        let base_span = self.span(access.base);
        let name = access.name;
        self.error(
            Diagnostic::error(
                NO_SUCH_MEMBER,
                access.name_span,
                format!("`{owner_name}` has no member `{name}`"),
            )
            .with_label(access.name_span, "not found")
            .with_label(base_span, format!("this is {}", A(&owner_name))),
        );
    }

    // ---- construction ---------------------------------------------------------------------

    /// `C(args)`: a user class's constructor.
    pub(super) fn construct(&mut self, id: ExprId, class: DefId, args: &[ExprId]) -> TyId {
        let span = self.span(id);
        let DefKind::Class(c) = &self.cx.hir.def(class).kind else {
            return self.cx.tcx.error;
        };
        let name = self.cx.hir.def(class).name.clone();
        if matches!(c.modifier, ClassModifier::Abstract | ClassModifier::Sealed) {
            let modifier = if c.modifier == ClassModifier::Sealed {
                "sealed"
            } else {
                "abstract"
            };
            self.error(
                Diagnostic::error(
                    ABSTRACT_INSTANTIATION,
                    span,
                    format!("`{name}` is {modifier} and can't be constructed"),
                )
                .with_label(span, "constructed here")
                .with_help("construct one of its subclasses instead"),
            );
        }
        let params = self.ctor_param_types(class);
        self.check_args(&name, &params, params.len(), false, args, span);
        self.types.calls.insert(id, CallRes::New(class));
        self.adt(class)
    }

    fn ctor_param_types(&mut self, class: DefId) -> Vec<TyId> {
        let refs: Vec<_> = match &self.cx.hir.def(class).kind {
            DefKind::Class(c) => c.ctor_params.iter().map(|p| p.ty.clone()).collect(),
            _ => Vec::new(),
        };
        refs.iter().map(|ty| self.cx.lower_ty(ty)).collect()
    }

    /// A class's constructor body: the superclass call, field initializers and `init` blocks.
    pub(super) fn ctor_body(&mut self, ctor: &CtorBody) {
        if let Some(until) = ctor.until {
            self.until(until);
        }
        if let Some(call) = ctor.super_call {
            let body = self.body;
            if let ExprKind::Call { callee, ref args } = body.expr(call).kind
                && let ExprKind::Path {
                    res: Res::Def(base),
                    ..
                } = body.expr(callee).kind
                && matches!(&self.cx.hir.def(base).kind, DefKind::Class(c) if c.origin == Origin::User)
            {
                let name = self.cx.hir.def(base).name.clone();
                let params = self.ctor_param_types(base);
                let span = self.span(call);
                self.check_args(&name, &params, params.len(), false, args, span);
            } else {
                self.expr(call, Expect::Discard);
            }
        }
        for &(field, init) in &ctor.field_inits {
            let expected = match &self.cx.hir.def(field).kind {
                DefKind::Field(f) => self.cx.lower_ty(&f.ty),
                _ => self.cx.tcx.error,
            };
            self.expr(init, Expect::Has(expected));
        }
        for &init in &ctor.inits {
            self.expr(init, Expect::Discard);
        }
    }

    // ---- calls ----------------------------------------------------------------------------

    /// `C.name(args)` on a user class: an associated function.
    pub(super) fn assoc_call(&mut self, class: DefId, access: Access<'_>, args: &[ExprId]) -> TyId {
        let error = self.cx.tcx.error;
        let span = self.span(access.id);
        let class_name = self.cx.hir.def(class).name.clone();
        let name = access.name;
        match self.member(class, name, access.name_span) {
            Some(Member::Assoc(def)) => {
                let Some(sig) = self.cx.sig(def) else {
                    self.infer_args(args);
                    return error;
                };
                self.check_args(
                    &format!("{class_name}.{name}"),
                    &sig.params,
                    sig.required,
                    sig.variadic,
                    args,
                    span,
                );
                self.types.calls.insert(access.id, CallRes::Fn(def));
                if self.fn_yields(def) {
                    self.yielding_call(access.id, &format!("{class_name}.{name}"));
                }
                sig.ret
            }
            Some(Member::Method(_) | Member::Field(_)) => {
                self.infer_args(args);
                self.error(
                    Diagnostic::error(
                        WRONG_CALL_FORM,
                        access.name_span,
                        format!("`{name}` belongs to `{class_name}` objects, not the class"),
                    )
                    .with_label(
                        access.name_span,
                        format!("used on the class `{class_name}`"),
                    )
                    .with_help(format!("use it on a value: `x.{name}…`")),
                );
                error
            }
            None => {
                self.infer_args(args);
                self.no_member(class, access);
                error
            }
        }
    }

    /// `super.name(args)`: the superclass's implementation, called statically (§3.5).
    pub(super) fn super_call(&mut self, access: Access<'_>, args: &[ExprId]) -> TyId {
        let error = self.cx.tcx.error;
        let span = self.span(access.id);
        let base = self
            .self_ty
            .and_then(|ty| self.user_type(ty))
            .and_then(|class| match &self.cx.hir.def(class).kind {
                DefKind::Class(c) => c.base,
                _ => None,
            });
        let Some(base) = base else {
            self.infer_args(args);
            return error;
        };
        let name = access.name;
        let method = match self.member(base, name, access.name_span) {
            Some(Member::Method(method)) => method,
            _ => {
                self.infer_args(args);
                self.no_member(base, access);
                return error;
            }
        };
        let Some(owner) = method.owner else {
            self.infer_args(args);
            let base_name = self.cx.hir.def(base).name.clone();
            self.error(
                Diagnostic::error(
                    ABSTRACT_SUPER_CALL,
                    span,
                    format!(
                        "`{base_name}.{name}` is abstract, so there's no implementation to call"
                    ),
                )
                .with_label(span, "calls an abstract method"),
            );
            return error;
        };
        let Some(ret) = self.method_args(&method, access, args) else {
            return error;
        };
        self.types
            .calls
            .insert(access.id, CallRes::Method(Dispatch::Static(owner)));
        if self.fn_yields(method.intro) {
            self.yielding_call(access.id, &format!("super.{name}"));
        }
        ret
    }

    /// Checks the arguments of a call of `method` and returns its result type.
    fn method_args(
        &mut self,
        method: &Method,
        access: Access<'_>,
        args: &[ExprId],
    ) -> Option<TyId> {
        let span = self.span(access.id);
        let Some(sig) = self.cx.sig(method.intro) else {
            self.infer_args(args);
            return None;
        };
        self.check_args(
            access.name,
            &sig.params,
            sig.required,
            sig.variadic,
            args,
            span,
        );
        Some(sig.ret)
    }

    /// `x.name(args)` or `x?.name(args)` where `x` is a user class or interface; `owner` is that
    /// type.
    pub(super) fn object_method_call(
        &mut self,
        owner: DefId,
        access: Access<'_>,
        args: &[ExprId],
    ) -> TyId {
        let error = self.cx.tcx.error;
        let name = access.name;
        match self.member(owner, name, access.name_span) {
            Some(Member::Method(method)) => {
                let dispatch = self.dispatch(owner, &method);
                let Some(ret) = self.method_args(&method, access, args) else {
                    return error;
                };
                self.types
                    .calls
                    .insert(access.id, CallRes::Method(dispatch));
                if self.fn_yields(method.intro) {
                    self.yielding_call(access.id, name);
                }
                ret
            }
            Some(Member::Assoc(_)) => {
                self.infer_args(args);
                let owner_name = self.cx.hir.def(owner).name.clone();
                self.error(
                    Diagnostic::error(
                        WRONG_CALL_FORM,
                        access.name_span,
                        format!("`{name}` is an associated function of `{owner_name}`"),
                    )
                    .with_label(access.name_span, "called on a value")
                    .with_help(format!("call it on the class: `{owner_name}.{name}(…)`")),
                );
                error
            }
            Some(Member::Field(field)) => {
                let ty = self.field_type(field);
                // A field holding a function: `self.onDone()`.
                if self.is_fn_type(ty) && !access.safe {
                    let crate::hir::ExprKind::Call { callee, .. } = self.body.expr(access.id).kind
                    else {
                        return error;
                    };
                    let read = self.object_field(
                        owner,
                        Access {
                            id: callee,
                            ..access
                        },
                    );
                    self.types.expr_tys[callee.index()] = read;
                    return self.call_value(access.id, callee, read, name, args);
                }
                self.infer_args(args);
                let shown = self.show(ty);
                self.error(
                    Diagnostic::error(
                        NOT_CALLABLE,
                        access.name_span,
                        format!("`{name}` is a field, not a method"),
                    )
                    .with_label(access.name_span, format!("this is {}", A(&shown))),
                );
                error
            }
            None => {
                self.infer_args(args);
                self.no_member(owner, access);
                error
            }
        }
    }

    // ---- fields ---------------------------------------------------------------------------

    pub(super) fn field_type(&mut self, field: DefId) -> TyId {
        match &self.cx.hir.def(field).kind {
            DefKind::Field(f) => {
                let ty = f.ty.clone();
                self.cx.lower_ty(&ty)
            }
            _ => self.cx.tcx.error,
        }
    }

    /// Records that `x?.name` reads a field of type `ty`, for lowering `x?.name ?: d`.
    pub(super) fn safe_field(&mut self, access: ExprId, ty: TyId) {
        if !self.cx.tcx.is_nullable(ty) {
            self.types.non_null_members.insert(access);
        }
    }

    /// `x.name` or `x?.name` read, where `x` is a user class or interface.
    pub(super) fn object_field(&mut self, owner: DefId, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        let name = access.name;
        match self.member(owner, name, access.name_span) {
            Some(Member::Field(field)) => {
                self.types.fields.insert(access.id, field);
                let declared = self.field_type(field);
                if access.safe {
                    self.safe_field(access.id, declared);
                    return self.cx.tcx.nullable(declared);
                }
                let mutable =
                    matches!(&self.cx.hir.def(field).kind, DefKind::Field(f) if f.mutable);
                if mutable && self.cx.tcx.is_nullable(declared) {
                    self.mutable_fields
                        .insert(self.span(access.id), name.to_owned());
                }
                match self.place_of(access.id) {
                    Some((place, declared)) => self.read_place(access.id, &place, declared),
                    None => declared,
                }
            }
            Some(Member::Method(_)) => {
                self.error(
                    Diagnostic::error(
                        NOT_A_VALUE,
                        access.name_span,
                        format!("`{name}` is a method; methods aren't values"),
                    )
                    .with_label(access.name_span, "used as a value here")
                    .with_help(format!("add parentheses to call it: `.{name}()`")),
                );
                error
            }
            Some(Member::Assoc(_)) => {
                let owner_name = self.cx.hir.def(owner).name.clone();
                self.error(
                    Diagnostic::error(
                        WRONG_CALL_FORM,
                        access.name_span,
                        format!("`{name}` is an associated function of `{owner_name}`"),
                    )
                    .with_label(access.name_span, "used on a value")
                    .with_help(format!("call it on the class: `{owner_name}.{name}(…)`")),
                );
                error
            }
            None => {
                self.no_member(owner, access);
                error
            }
        }
    }

    /// The type a field assignment `x.name = v` stores, after checking the field is `let mut`.
    pub(super) fn assign_field(&mut self, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        // `a?.f = v` was rejected by the parser.
        if access.safe {
            self.expr(access.base, Expect::Infer);
            return error;
        }
        let recv = self.expr(access.base, Expect::Infer);
        if self.is_error(recv) {
            return error;
        }
        if let Some(class) = self.engine_class(recv) {
            return self.assign_engine_field(class, access);
        }
        let Some(owner) = self.user_type(recv) else {
            let inner = self.cx.tcx.non_null(recv);
            if self.cx.tcx.is_nullable(recv)
                && (self.user_type(inner).is_some() || self.engine_class(inner).is_some())
            {
                let base_span = self.span(access.base);
                self.report_nullable(recv, base_span);
            }
            return error;
        };
        let name = access.name;
        let Some(Member::Field(field)) = self.member(owner, name, access.name_span) else {
            self.object_field(owner, access);
            return error;
        };
        self.types.fields.insert(access.id, field);
        let DefKind::Field(f) = &self.cx.hir.def(field).kind else {
            return error;
        };
        if !f.mutable {
            let span = self.span(access.id);
            let declared = self.cx.hir.def(field).span;
            self.error(
                Diagnostic::error(
                    INVALID_ASSIGNMENT,
                    span,
                    format!("cannot assign to `{name}`, which is a `let` field"),
                )
                .with_label(span, "assigned here")
                .with_label(declared, "declared here")
                .with_help("declare it with `let mut` to allow assignment"),
            );
        }
        self.field_type(field)
    }
}
