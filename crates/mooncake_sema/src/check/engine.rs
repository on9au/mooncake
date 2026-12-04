//! Engine classes and data types from the declaration files (DESIGN.md §4.8, §5): their
//! properties, methods, static members, constructors and operators, services, enums and the
//! typed lookups, and the rules their attributes carry: `@hidden`, `@deprecated` and
//! `@context` (§3.10).

use mooncake_span::{Diagnostic, Span};

use super::body::BodyChecker;
use super::members::Access;
use super::{A, CallRes, Context, Intrinsic};
use crate::codes::{
    DEPRECATED_MEMBER, HIDDEN_MEMBER, INVALID_ASSIGNMENT, INVALID_TYPE_ARG, MULTIPLE_RESULTS,
    NO_SUCH_MEMBER, NOT_A_VALUE, NOT_CALLABLE, WRONG_CONTEXT,
};
use crate::hir::{Attr, AttrArg, BinaryOp, DefId, DefKind, ExprId, ExprKind, Operator, Origin};
use crate::ty::{TyId, TyKind, is_nominal_subtype};

/// What a member name means on an engine class.
#[derive(Debug, Clone, Copy)]
enum Member {
    Field(DefId),
    Method(DefId),
}

impl BodyChecker<'_, '_> {
    /// The engine class or data type a type is: an extern class other than the built-in types.
    pub(super) fn engine_class(&self, ty: TyId) -> Option<DefId> {
        match self.kind(ty) {
            TyKind::Adt { def, .. } => match &self.cx.hir.def(*def).kind {
                DefKind::Class(c) if c.origin == Origin::Extern && !self.is_lang_class(*def) => {
                    Some(*def)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether a class is an engine service, whose name is also its singleton (§3.7).
    pub(super) fn is_service(&self, class: DefId) -> bool {
        attrs(self.cx.hir, class)
            .iter()
            .any(|a| a.name == "service")
    }

    /// The member `access` names on a class or its superclasses, `static` ones or the others,
    /// recorded for the name.
    fn find_member(&mut self, class: DefId, access: &Access<'_>, statics: bool) -> Option<Member> {
        let member = self.engine_member(class, access.name, statics)?;
        let (Member::Field(def) | Member::Method(def)) = member;
        self.types.member_refs.insert(access.name_span, def);
        Some(member)
    }

    /// The members named `name` of a class and its superclasses, `static` ones or the others.
    fn engine_member(&self, class: DefId, name: &str, statics: bool) -> Option<Member> {
        let hir = self.cx.hir;
        let mut current = Some(class);
        let mut depth = 0;
        while let Some(owner) = current {
            let DefKind::Class(c) = &hir.def(owner).kind else {
                break;
            };
            for &member in &c.members {
                if hir.def(member).name != name {
                    continue;
                }
                match &hir.def(member).kind {
                    DefKind::Field(f) if f.is_static == statics => {
                        return Some(Member::Field(member));
                    }
                    DefKind::Fn(f) if f.is_static == statics => {
                        return Some(Member::Method(member));
                    }
                    _ => {}
                }
            }
            current = c.base;
            depth += 1;
            if depth > 64 {
                break;
            }
        }
        None
    }

    /// Reports a use of a hidden, deprecated or other-context definition from a declaration
    /// file. Returns `false` when the definition can't be used here at all.
    pub(super) fn check_engine_use(&mut self, def: DefId, span: Span) -> bool {
        let hir = self.cx.hir;
        let name = hir.path(def);
        let own = attrs(hir, def);
        if own.iter().any(|a| a.name == "hidden") {
            let short = &hir.def(def).name;
            let help = match short.as_str() {
                "IsA" | "isA" => "test the class with `is`: `x is Part`",
                "GetService" | "FindService" | "getService" | "service" => {
                    "use the service by its name: `Players.GetPlayers()`"
                }
                "FindFirstChildWhichIsA" | "FindFirstChildOfClass" => {
                    "use the typed lookup `firstChildOf::<T>()`"
                }
                "FindFirstAncestorWhichIsA" | "FindFirstAncestorOfClass" => {
                    "use the typed lookup `firstAncestorOf::<T>()`"
                }
                _ => "use the typed alternative",
            };
            self.error(
                Diagnostic::error(
                    HIDDEN_MEMBER,
                    span,
                    format!("`{name}` takes a class or service name as a string"),
                )
                .with_label(span, "not available in mooncake")
                .with_help(help),
            );
            return false;
        }
        if own.iter().any(|a| a.name == "deprecated") {
            self.error(
                Diagnostic::warning(DEPRECATED_MEMBER, span, format!("`{name}` is deprecated"))
                    .with_label(span, "deprecated by Roblox"),
            );
        }
        // A member takes its class's context unless it has its own.
        let context = context_attr(own).or_else(|| {
            hir.def(def)
                .parent
                .and_then(|parent| context_attr(attrs(hir, parent)))
        });
        if let Some(required) = context
            && required != self.context
        {
            let here = match self.context {
                Context::Server => "this file runs on the server",
                Context::Client => "this file runs on the client",
                Context::Shared => "this module is shared, so it runs on both",
            };
            let mut diagnostic = Diagnostic::error(
                WRONG_CONTEXT,
                span,
                format!("`{name}` exists only on the {}", required.name()),
            )
            .with_label(span, here);
            if self.context == Context::Shared {
                diagnostic = diagnostic.with_help(format!(
                    "move this code into a {} script, or a module mapped to `{}` in \
                     `mooncake.toml`",
                    required.name(),
                    required.name()
                ));
            }
            self.error(diagnostic);
        }
        true
    }

    /// A service used as a value: `Players`.
    pub(super) fn service_value(&mut self, class: DefId, span: Span) -> TyId {
        self.check_engine_use(class, span);
        self.cx.tcx.intern(TyKind::Adt {
            def: class,
            args: Vec::new(),
        })
    }

    fn no_engine_member(&mut self, class: DefId, access: Access<'_>, statics: bool) {
        let owner = self.cx.hir.path(class);
        let name = access.name;
        let message = if statics {
            format!("`{owner}` has no member `{name}`")
        } else {
            format!("`{owner}` objects have no member `{name}`")
        };
        self.error(
            Diagnostic::error(NO_SUCH_MEMBER, access.name_span, message)
                .with_label(access.name_span, "not found"),
        );
    }

    // ---- properties -----------------------------------------------------------------------

    /// `x.P` or `x?.P` on an engine object whose class is `class`.
    pub(super) fn engine_field(&mut self, class: DefId, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        match self.find_member(class, &access, false) {
            Some(Member::Field(field)) => {
                self.types.fields.insert(access.id, field);
                if !self.check_engine_use(field, access.name_span) {
                    return error;
                }
                let ty = self.field_type(field);
                if access.safe {
                    self.safe_field(access.id, ty);
                    self.cx.tcx.nullable(ty)
                } else {
                    ty
                }
            }
            Some(Member::Method(_)) => {
                let name = access.name;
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
            None => {
                self.no_engine_member(class, access, false);
                error
            }
        }
    }

    /// `C.member` on an engine class or enum: a static property or enum item.
    pub(super) fn engine_static_field(&mut self, class: DefId, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        match self.find_member(class, &access, true) {
            Some(Member::Field(field)) => {
                self.types.fields.insert(access.id, field);
                if !self.check_engine_use(field, access.name_span) {
                    return error;
                }
                self.field_type(field)
            }
            Some(Member::Method(_)) => {
                let name = access.name;
                self.error(
                    Diagnostic::error(
                        NOT_A_VALUE,
                        access.name_span,
                        format!("`{name}` is a function; functions aren't values"),
                    )
                    .with_label(access.name_span, "used as a value here")
                    .with_help(format!("call it: `.{name}(…)`")),
                );
                error
            }
            None => {
                self.no_engine_member(class, access, true);
                error
            }
        }
    }

    /// The type an assignment `x.P = v` stores, for an engine object.
    pub(super) fn assign_engine_field(&mut self, class: DefId, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        let Some(Member::Field(field)) = self.find_member(class, &access, false) else {
            return self.engine_field(class, access);
        };
        self.types.fields.insert(access.id, field);
        if !self.check_engine_use(field, access.name_span) {
            return error;
        }
        if let DefKind::Field(f) = &self.cx.hir.def(field).kind
            && !f.mutable
        {
            let span = self.span(access.id);
            let name = self.cx.hir.path(field);
            self.error(
                Diagnostic::error(
                    INVALID_ASSIGNMENT,
                    span,
                    format!("cannot assign to `{name}`, which is read-only"),
                )
                .with_label(span, "assigned here"),
            );
        }
        self.field_type(field)
    }

    // ---- calls ----------------------------------------------------------------------------

    /// `x.M(args)` on an engine object of class `class`.
    pub(super) fn engine_method_call(
        &mut self,
        class: DefId,
        access: Access<'_>,
        args: &[ExprId],
        type_args: &[crate::hir::TypeRef],
    ) -> TyId {
        let error = self.cx.tcx.error;
        let method = match self.find_member(class, &access, false) {
            Some(Member::Method(method)) => method,
            Some(Member::Field(field)) => {
                self.infer_args(args);
                let ty = self.field_type(field);
                let shown = self.show(ty);
                let name = access.name;
                self.error(
                    Diagnostic::error(
                        NOT_CALLABLE,
                        access.name_span,
                        format!("`{name}` is a property, not a method"),
                    )
                    .with_label(access.name_span, format!("this is {}", A(&shown))),
                );
                return error;
            }
            None => {
                self.infer_args(args);
                self.no_engine_member(class, access, false);
                return error;
            }
        };
        if !self.check_engine_use(method, access.name_span) {
            self.infer_args(args);
            return error;
        }
        let intrinsic = attrs(self.cx.hir, method)
            .iter()
            .any(|a| a.name == "intrinsic")
            .then(|| Intrinsic::from_name(access.name))
            .flatten();
        let subst;
        let callee_name = self.cx.hir.path(method);
        match intrinsic {
            Some(kind) => {
                let Some(target) = self.intrinsic_target(method, access, type_args) else {
                    self.infer_args(args);
                    return error;
                };
                let type_params = match &self.cx.hir.def(method).kind {
                    DefKind::Fn(f) => f.type_params.clone(),
                    _ => Vec::new(),
                };
                let target_ty = self.cx.tcx.intern(TyKind::Adt {
                    def: target,
                    args: Vec::new(),
                });
                subst = type_params.into_iter().map(|p| (p, target_ty)).collect();
                self.types
                    .calls
                    .insert(access.id, CallRes::Intrinsic(kind, target));
            }
            None => {
                if let Some(first) = type_args.first() {
                    let span = type_arg_span(first);
                    self.error(
                        Diagnostic::error(
                            INVALID_TYPE_ARG,
                            span,
                            format!("`{callee_name}` takes no type arguments"),
                        )
                        .with_label(span, "unexpected type argument"),
                    );
                }
                self.types.calls.insert(access.id, CallRes::Engine(method));
                subst = self.receiver_subst(access.base);
            }
        }
        self.finish_engine_call(access.id, method, &callee_name, args, &subst)
    }

    /// `C.f(args)` on an engine class: a static function.
    pub(super) fn engine_static_call(
        &mut self,
        class: DefId,
        access: Access<'_>,
        args: &[ExprId],
    ) -> TyId {
        let error = self.cx.tcx.error;
        let Some(Member::Method(function)) = self.find_member(class, &access, true) else {
            self.infer_args(args);
            self.no_engine_member(class, access, true);
            return error;
        };
        if !self.check_engine_use(function, access.name_span) {
            self.infer_args(args);
            return error;
        }
        self.types.calls.insert(access.id, CallRes::Fn(function));
        let name = self.cx.hir.path(function);
        self.finish_engine_call(access.id, function, &name, args, &[])
    }

    /// Checks the arguments of a call of an engine function and returns its result type.
    fn finish_engine_call(
        &mut self,
        id: ExprId,
        function: DefId,
        name: &str,
        args: &[ExprId],
        subst: &[(DefId, TyId)],
    ) -> TyId {
        let span = self.span(id);
        let forms = self.cx.hir.overloads(function);
        let Some((function, typed)) = self.pick_overload(&forms, args, name, span) else {
            return self.cx.tcx.error;
        };
        // The call resolves to the chosen form.
        if let Some(CallRes::Engine(def) | CallRes::Fn(def)) = self.types.calls.get_mut(&id) {
            *def = function;
        }
        let Some(sig) = self.cx.sig(function) else {
            self.infer_args(args);
            return self.cx.tcx.error;
        };
        let params: Vec<TyId> = sig
            .params
            .iter()
            .map(|&ty| self.cx.tcx.subst(ty, subst))
            .collect();
        self.check_args_typed(
            name,
            &params,
            sig.required,
            sig.variadic,
            args,
            typed.as_deref(),
            span,
        );
        if self.fn_yields(function) {
            self.yielding_call(id, name);
        }
        let ret = self.cx.tcx.subst(sig.ret, subst);
        let value = self.engine_result(ret, name, span);
        self.throwing(id, function, value)
    }

    /// A member tagged `@throws(E)` returns `Result<T, E>`: lowering calls it through `pcall` and
    /// turns the message into an `E` with `E.fromMessage` (§3.9).
    fn throwing(&mut self, call: ExprId, function: DefId, value: TyId) -> TyId {
        let Some(path) = attrs(self.cx.hir, function)
            .iter()
            .find(|attr| attr.name == "throws")
            .and_then(|attr| match attr.args.first() {
                Some(crate::hir::AttrArg::Path(path)) => Some(path.clone()),
                _ => None,
            })
        else {
            return value;
        };
        if self.is_error(value) {
            return value;
        }
        let Some(error) = self.cx.hir.item_at(&path) else {
            return value;
        };
        let Some(&from_message) = self.cx.class_members(error).assoc.get("fromMessage") else {
            return value;
        };
        self.types.throws.insert(call, from_message);
        let error = self.cx.tcx.intern(TyKind::Adt {
            def: error,
            args: Vec::new(),
        });
        self.cx.tcx.result(value, error)
    }

    /// The value of an engine call whose declared result is `ret`.
    fn engine_result(&mut self, ret: TyId, name: &str, span: Span) -> TyId {
        // `-> ..T`: no value, one value, or several, which can't be held yet.
        match self.kind(ret).clone() {
            TyKind::Pack(types) => match types.as_slice() {
                [] => self.cx.tcx.unit,
                [one] => *one,
                _ => {
                    let shown: Vec<String> = types
                        .iter()
                        .map(|&ty| format!("`{}`", self.show(ty)))
                        .collect();
                    self.error(
                        Diagnostic::error(
                            MULTIPLE_RESULTS,
                            span,
                            format!("`{name}` returns {} values here", types.len()),
                        )
                        .with_label(span, format!("returns {}", shown.join(", ")))
                        .with_help("mooncake can't hold several values in one expression yet"),
                    );
                    self.cx.tcx.error
                }
            },
            _ => ret,
        }
    }

    /// The type arguments of a generic engine receiver, such as the `Player` of a
    /// `Signal<Player>`, for its class's type parameters.
    fn receiver_subst(&self, base: ExprId) -> Vec<(DefId, TyId)> {
        let recv = self.cx.tcx.non_null(self.types.expr(base));
        let TyKind::Adt { def, args } = self.kind(recv) else {
            return Vec::new();
        };
        match &self.cx.hir.def(*def).kind {
            DefKind::Class(class) => class
                .type_params
                .iter()
                .copied()
                .zip(args.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The class a typed lookup's type argument names, which must be an engine class below the
    /// class that declares the lookup.
    fn intrinsic_target(
        &mut self,
        method: DefId,
        access: Access<'_>,
        type_args: &[crate::hir::TypeRef],
    ) -> Option<DefId> {
        let name = access.name;
        let [arg] = type_args else {
            let span = type_args.first().map_or(access.name_span, type_arg_span);
            self.error(
                Diagnostic::error(
                    INVALID_TYPE_ARG,
                    span,
                    format!("`{name}` needs the class to look for"),
                )
                .with_label(span, "expected one type argument")
                .with_help(format!("write it as `{name}::<Part>(…)`")),
            );
            return None;
        };
        let ty = self.cx.lower_ty(arg);
        if self.is_error(ty) {
            return None;
        }
        let base = self.cx.hir.def(method).parent?;
        let target = self
            .engine_class(ty)
            .filter(|&class| is_nominal_subtype(self.cx.hir, class, base));
        if target.is_none() {
            let span = type_arg_span(arg);
            let shown = self.show(ty);
            let base_name = self.cx.hir.path(base);
            self.error(
                Diagnostic::error(
                    INVALID_TYPE_ARG,
                    span,
                    format!("`{name}` looks for engine objects, but `{shown}` isn't one"),
                )
                .with_label(span, format!("not a subclass of `{base_name}`"))
                .with_help(format!("name an engine class: `{name}::<Part>(…)`")),
            );
        }
        target
    }

    /// `C(args)` for an engine class: `Instance.new` for a creatable class, the constructor for
    /// a data type.
    pub(super) fn engine_construct(&mut self, id: ExprId, class: DefId, args: &[ExprId]) -> TyId {
        let hir = self.cx.hir;
        let name = hir.path(class);
        let span = self.span(id);
        let ty = self.cx.tcx.intern(TyKind::Adt {
            def: class,
            args: Vec::new(),
        });
        if attrs(hir, class).iter().any(|a| a.name == "creatable") {
            self.check_engine_use(class, span);
            self.check_args(&name, &[], 0, false, args, span);
            self.types.calls.insert(id, CallRes::Create(class));
            return ty;
        }
        let constructors: Vec<DefId> = match &hir.def(class).kind {
            DefKind::Class(c) => c
                .members
                .iter()
                .copied()
                .filter(|&m| matches!(hir.def(m).kind, DefKind::Constructor(_)))
                .collect(),
            _ => Vec::new(),
        };
        if constructors.is_empty() {
            self.infer_args(args);
            let help = if self.is_service(class) {
                format!("`{name}` is a service: use it by name, as in `{name}.…`")
            } else {
                "engine objects of this class can't be created".to_owned()
            };
            self.error(
                Diagnostic::error(NOT_CALLABLE, span, format!("`{name}` can't be constructed"))
                    .with_label(span, "this class has no constructor")
                    .with_help(help),
            );
            return self.cx.tcx.error;
        }
        self.check_engine_use(class, span);
        self.types.calls.insert(id, CallRes::Construct(class));
        let Some((constructor, typed)) = self.pick_overload(&constructors, args, &name, span)
        else {
            return ty;
        };
        if let Some(sig) = self.cx.sig(constructor) {
            self.check_args_typed(
                &name,
                &sig.params,
                sig.required,
                sig.variadic,
                args,
                typed.as_deref(),
                span,
            );
        } else if typed.is_none() {
            self.infer_args(args);
        }
        ty
    }

    // ---- operators ------------------------------------------------------------------------

    /// The result of `a op b` when `a` is a data type with a matching `operator`.
    pub(super) fn engine_binary(&mut self, op: BinaryOp, a: TyId, b: TyId) -> Option<TyId> {
        let wanted = match op {
            BinaryOp::Add => Operator::Add,
            BinaryOp::Sub => Operator::Sub,
            BinaryOp::Mul => Operator::Mul,
            BinaryOp::Div => Operator::Div,
            BinaryOp::Rem => Operator::Rem,
            _ => return None,
        };
        let class = self.engine_class(a)?;
        let operators: Vec<DefId> = self.operators(class, wanted).collect();
        operators.into_iter().find_map(|op_def| {
            let sig = self.cx.sig(op_def)?;
            let [param] = sig.params.as_slice() else {
                return None;
            };
            self.cx
                .tcx
                .is_subtype(self.cx.hir, b, *param)
                .then_some(sig.ret)
        })
    }

    /// The result of `-a` when `a` is a data type with a negation `operator -()`.
    pub(super) fn engine_negate(&mut self, a: TyId) -> Option<TyId> {
        let class = self.engine_class(a)?;
        let operators: Vec<DefId> = self.operators(class, Operator::Sub).collect();
        operators.into_iter().find_map(|op_def| {
            let sig = self.cx.sig(op_def)?;
            sig.params.is_empty().then_some(sig.ret)
        })
    }

    fn operators(&self, class: DefId, wanted: Operator) -> impl Iterator<Item = DefId> + '_ {
        let hir = self.cx.hir;
        let members = match &hir.def(class).kind {
            DefKind::Class(c) => c.members.as_slice(),
            _ => &[],
        };
        members.iter().copied().filter(
            move |&m| matches!(&hir.def(m).kind, DefKind::Operator(o) if o.op == Some(wanted)),
        )
    }

    // ---- enums ----------------------------------------------------------------------------

    /// The engine enum a type is: a class in `namespace Enum`.
    pub(super) fn enum_class(&self, ty: TyId) -> Option<DefId> {
        let hir = self.cx.hir;
        let class = self.engine_class(ty)?;
        let parent = hir.def(class).parent?;
        (matches!(hir.def(parent).kind, DefKind::Namespace(_))
            && hir.def(parent).name == "Enum"
            && hir.is_top_level(parent))
        .then_some(class)
    }

    /// An enum's items, in declaration order.
    pub(super) fn enum_items(&self, class: DefId) -> Vec<DefId> {
        let hir = self.cx.hir;
        match &hir.def(class).kind {
            DefKind::Class(c) => c
                .members
                .iter()
                .copied()
                .filter(|&m| matches!(&hir.def(m).kind, DefKind::Field(f) if f.is_static))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The enum item an expression names, as in `Enum.Material.Neon`.
    pub(super) fn enum_item_of(&self, expr: ExprId) -> Option<DefId> {
        match self.body.expr(expr).kind {
            ExprKind::Field { .. } => self.types.field(expr),
            _ => None,
        }
    }
}

/// A definition's attributes.
fn attrs(hir: &crate::hir::Hir, def: DefId) -> &[Attr] {
    match &hir.def(def).kind {
        DefKind::Fn(f) => &f.attrs,
        DefKind::Class(c) => &c.attrs,
        DefKind::Field(f) => &f.attrs,
        DefKind::Global(g) => &g.attrs,
        DefKind::Namespace(n) => &n.attrs,
        DefKind::Constructor(c) => &c.attrs,
        DefKind::Operator(o) => &o.attrs,
        _ => &[],
    }
}

/// The context `@context(server)` or `@context(client)` names.
fn context_attr(attrs: &[Attr]) -> Option<Context> {
    let attr = attrs.iter().find(|a| a.name == "context")?;
    match attr.args.first()? {
        AttrArg::Path(path) if path.len() == 1 => match path[0].as_str() {
            "server" => Some(Context::Server),
            "client" => Some(Context::Client),
            _ => None,
        },
        _ => None,
    }
}

fn type_arg_span(ty: &crate::hir::TypeRef) -> Span {
    match ty {
        crate::hir::TypeRef::Path { span, .. }
        | crate::hir::TypeRef::Nullable { span, .. }
        | crate::hir::TypeRef::Fn { span, .. }
        | crate::hir::TypeRef::Spread { span, .. }
        | crate::hir::TypeRef::Error { span } => *span,
    }
}
