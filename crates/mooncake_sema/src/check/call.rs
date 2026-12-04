//! Calls, member accesses and indexing.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::FxHashMap;

use super::body::{BodyChecker, Expect};
use super::flow::Place;
use super::members::Access;
use super::{A, CallRes, FnSig};
use crate::builtin::Builtin;
use crate::codes::{
    CANNOT_INFER, ENUMERATE_OUTSIDE_FOR, NO_MATCHING_OVERLOAD, NO_SUCH_MEMBER, NO_VALUE,
    NOT_A_VALUE, NOT_CALLABLE, NOT_INDEXABLE, WRONG_ARG_COUNT,
};
use crate::hir::{DefId, DefKind, ExprId, ExprKind, Origin, Res};
use crate::ty::{TyId, TyKind};

/// A method found on a built-in type.
struct Method {
    def: DefId,
    builtin: Builtin,
    /// The declaring class's type parameters with the receiver's type arguments.
    subst: Vec<(DefId, TyId)>,
}

impl BodyChecker<'_, '_> {
    pub(super) fn call(
        &mut self,
        id: ExprId,
        callee: ExprId,
        args: &[ExprId],
        expect: Expect,
    ) -> TyId {
        let body = self.body;
        let span = self.span(id);
        let error = self.cx.tcx.error;
        match &body.expr(callee).kind {
            ExprKind::Path {
                res: Res::Def(def), ..
            } => {
                let def = *def;
                match &self.cx.hir.def(def).kind {
                    DefKind::Fn(_) => {
                        let name = self.cx.hir.path(def);
                        let forms = self.cx.hir.overloads(def);
                        let Some((def, typed)) = self.pick_overload(&forms, args, &name, span)
                        else {
                            return error;
                        };
                        let Some(sig) = self.cx.sig(def) else {
                            self.infer_args(args);
                            return error;
                        };
                        self.check_args_typed(
                            &name,
                            &sig.params,
                            sig.required,
                            sig.variadic,
                            args,
                            typed.as_deref(),
                            span,
                        );
                        self.types.calls.insert(id, CallRes::Fn(def));
                        if self.fn_yields(def) {
                            self.yielding_call(id, &name);
                        }
                        sig.ret
                    }
                    DefKind::Class(_) if Some(def) == self.cx.hir.lang.mut_map => {
                        self.new_map(id, args, expect, span)
                    }
                    DefKind::Class(_) if Some(def) == self.cx.hir.lang.scope => {
                        self.new_scope(id, args, span)
                    }
                    DefKind::Class(_)
                        if [self.cx.hir.lang.ok, self.cx.hir.lang.err].contains(&Some(def)) =>
                    {
                        self.result_ctor(id, def, args, expect)
                    }
                    DefKind::Class(class) if class.origin == Origin::User => {
                        self.construct(id, def, args)
                    }
                    DefKind::Class(_) if !self.is_lang_class(def) => {
                        self.engine_construct(id, def, args)
                    }
                    DefKind::Class(_) => {
                        self.infer_args(args);
                        let name = self.cx.hir.path(def);
                        let callee_span = self.span(callee);
                        self.error(
                            Diagnostic::error(
                                NOT_CALLABLE,
                                callee_span,
                                format!("`{name}` can't be constructed"),
                            )
                            .with_label(callee_span, "this type has no constructor"),
                        );
                        error
                    }
                    DefKind::Global(_) => {
                        let ty = self.expr(callee, Expect::Infer);
                        if self.is_fn_type(ty) {
                            let name = self.cx.hir.path(def);
                            return self.call_value(id, callee, ty, &name, args);
                        }
                        self.infer_args(args);
                        if !self.is_error(ty) {
                            let callee_span = self.span(callee);
                            let shown = self.show(ty);
                            self.error(
                                Diagnostic::error(
                                    NOT_CALLABLE,
                                    callee_span,
                                    format!("{} can't be called", A(&shown)),
                                )
                                .with_label(
                                    callee_span,
                                    format!("this is {}, not a function", A(&shown)),
                                ),
                            );
                        }
                        error
                    }
                    _ => {
                        self.infer_args(args);
                        error
                    }
                }
            }
            ExprKind::Field { .. } => self.method_call(id, callee, args),
            ExprKind::Path {
                res: Res::Error, ..
            }
            | ExprKind::Missing
            | ExprKind::Super => {
                self.infer_args(args);
                error
            }
            _ => {
                let ty = self.expr(callee, Expect::Infer);
                if self.is_fn_type(ty) {
                    let name = match &body.expr(callee).kind {
                        ExprKind::Path {
                            res: Res::Local(local),
                            ..
                        } => body.local(*local).name.clone(),
                        _ => "this function".to_owned(),
                    };
                    return self.call_value(id, callee, ty, &name, args);
                }
                self.infer_args(args);
                if !self.is_error(ty) && !self.is_never(ty) {
                    let callee_span = self.span(callee);
                    let shown = self.show(ty);
                    self.error(
                        Diagnostic::error(
                            NOT_CALLABLE,
                            callee_span,
                            format!("{} can't be called", A(&shown)),
                        )
                        .with_label(
                            callee_span,
                            format!("this is {}, not a function", A(&shown)),
                        ),
                    );
                }
                error
            }
        }
    }

    pub(super) fn infer_args(&mut self, args: &[ExprId]) {
        for &arg in args {
            self.expr(arg, Expect::Infer);
        }
    }

    pub(super) fn check_args(
        &mut self,
        name: &str,
        params: &[TyId],
        required: usize,
        variadic: bool,
        args: &[ExprId],
        span: Span,
    ) {
        self.check_args_typed(name, params, required, variadic, args, None, span);
    }

    /// Like [`Self::check_args`]. With `typed`, the arguments were already checked, with these
    /// types, while choosing an overload, so they're only compared with the parameters.
    #[expect(
        clippy::too_many_arguments,
        reason = "the signature's parts, the arguments and their optional types"
    )]
    pub(super) fn check_args_typed(
        &mut self,
        name: &str,
        params: &[TyId],
        required: usize,
        variadic: bool,
        args: &[ExprId],
        typed: Option<&[TyId]>,
        span: Span,
    ) {
        let fixed = if variadic {
            params.len().saturating_sub(1)
        } else {
            params.len()
        };
        let required = required.min(fixed);
        let count_ok = if variadic {
            args.len() >= required
        } else {
            (required..=fixed).contains(&args.len())
        };
        if !count_ok {
            let plural = |n: usize| if n == 1 { "" } else { "s" };
            let takes = if variadic {
                format!("at least {required} argument{}", plural(required))
            } else if required < fixed {
                format!("{required} to {fixed} arguments")
            } else {
                format!("{fixed} argument{}", plural(fixed))
            };
            let given = args.len();
            let mut diagnostic = Diagnostic::error(
                WRONG_ARG_COUNT,
                span,
                format!(
                    "`{name}` takes {takes}, but {given} {} given",
                    if given == 1 { "was" } else { "were" }
                ),
            );
            diagnostic = match args.get(fixed..) {
                Some(extra) if !variadic && !extra.is_empty() => {
                    let first = self.span(extra[0]);
                    let last = self.span(extra[extra.len() - 1]);
                    diagnostic.with_label(
                        Span::new(first.file(), first.start()..last.end()),
                        "unexpected argument".to_owned() + plural(extra.len()),
                    )
                }
                _ => diagnostic.with_label(span, format!("expected {takes}")),
            };
            self.error(diagnostic);
        }
        for (index, &arg) in args.iter().enumerate() {
            let expected = if index < fixed {
                params.get(index).copied()
            } else if variadic {
                params.last().copied()
            } else {
                None
            };
            match (expected, typed.and_then(|tys| tys.get(index))) {
                (Some(ty), Some(&found)) => {
                    let arg_span = self.span(arg);
                    self.coerce(found, ty, arg_span);
                }
                (None, Some(_)) => {}
                (Some(ty), None) => {
                    self.expr(arg, Expect::Has(ty));
                }
                (None, None) => {
                    self.expr(arg, Expect::Infer);
                }
            }
        }
    }

    /// Chooses the form of a declaration-file function or constructor that a call's arguments
    /// fit (Q65): the first whose arity and parameter types accept them. A function with one form
    /// is returned as is; otherwise the arguments are checked first, and their types returned too.
    /// Reports the call and returns `None` when no form fits.
    pub(super) fn pick_overload(
        &mut self,
        forms: &[DefId],
        args: &[ExprId],
        name: &str,
        span: Span,
    ) -> Option<(DefId, Option<Vec<TyId>>)> {
        if let [only] = forms {
            return Some((*only, None));
        }
        let sigs: FxHashMap<DefId, FnSig> = forms
            .iter()
            .filter_map(|&form| Some((form, self.cx.sig(form)?)))
            .collect();
        let sig = |_: &Self, form: DefId| sigs.get(&form).cloned();
        let arity: Vec<DefId> = forms
            .iter()
            .copied()
            .filter(|&form| sig(self, form).is_some_and(|sig| arity_fits(&sig, args.len())))
            .collect();
        let tys: Vec<TyId> = args
            .iter()
            .map(|&arg| self.expr(arg, Expect::Infer))
            .collect();
        if tys.iter().any(|&ty| self.is_error(ty)) {
            return arity
                .first()
                .or(forms.first())
                .map(|&form| (form, Some(tys)));
        }
        let fits = |cx: &Self, form: DefId| {
            sig(cx, form).is_some_and(|sig| {
                tys.iter().enumerate().all(|(index, &ty)| {
                    let param = if sig.variadic && index + 1 >= sig.params.len() {
                        sig.params.last()
                    } else {
                        sig.params.get(index)
                    };
                    param.is_some_and(|&param| cx.cx.tcx.is_subtype(cx.cx.hir, ty, param))
                })
            })
        };
        if let Some(&form) = arity.iter().find(|&&form| fits(self, form)) {
            return Some((form, Some(tys)));
        }
        let shown: Vec<String> = tys.iter().map(|&ty| self.show(ty)).collect();
        let mut diagnostic = Diagnostic::error(
            NO_MATCHING_OVERLOAD,
            span,
            format!("no form of `{name}` takes ({})", shown.join(", ")),
        )
        .with_label(span, "no form fits these arguments");
        for &form in forms {
            if let Some(sig) = sig(self, form) {
                let params: Vec<String> = sig.params.iter().map(|&ty| self.show(ty)).collect();
                let rest = if sig.variadic { ".." } else { "" };
                let last = params.len().saturating_sub(1);
                let params: Vec<String> = params
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| if i == last { format!("{rest}{p}") } else { p })
                    .collect();
                diagnostic = diagnostic.with_note(format!("`{name}({})`", params.join(", ")));
            }
        }
        self.error(diagnostic);
        None
    }

    /// `MutMap()`, whose type arguments come from the expected type.
    fn new_map(&mut self, id: ExprId, args: &[ExprId], expect: Expect, span: Span) -> TyId {
        if !args.is_empty() {
            self.check_args("MutMap", &[], 0, false, args, span);
        }
        let wanted = match expect {
            Expect::Has(ty) => {
                let ty = self.cx.tcx.non_null(ty);
                match *self.kind(ty) {
                    TyKind::Map(key, value) | TyKind::MutMap(key, value) => Some((key, value)),
                    TyKind::Error => return self.cx.tcx.error,
                    _ => None,
                }
            }
            Expect::Infer | Expect::Discard => None,
        };
        let Some((key, value)) = wanted else {
            self.error(
                Diagnostic::error(
                    CANNOT_INFER,
                    span,
                    "cannot infer the key and value types of `MutMap()`",
                )
                .with_label(span, "the map's type isn't known")
                .with_help("annotate it, for example `let m: MutMap<String, Int> = MutMap();`"),
            );
            return self.cx.tcx.error;
        };
        self.types.calls.insert(id, CallRes::NewMap);
        self.cx.tcx.intern(TyKind::MutMap(key, value))
    }

    /// `base.name(args)` or `base?.name(args)`, where `callee` is the member access.
    fn method_call(&mut self, id: ExprId, callee: ExprId, args: &[ExprId]) -> TyId {
        let error = self.cx.tcx.error;
        let span = self.span(id);
        let body = self.body;
        let ExprKind::Field {
            base,
            ref name,
            name_span,
            safe,
            ref type_args,
        } = body.expr(callee).kind
        else {
            self.infer_args(args);
            return error;
        };
        let access = Access {
            id,
            base,
            name,
            name_span,
            safe,
        };
        // `Point.make()` on a user class, `CFrame.lookAt(…)` on an engine class. A service's
        // methods are called on its singleton, below.
        if let Some(class) = self.type_path(base)
            && !self.is_service(class)
        {
            if matches!(&self.cx.hir.def(class).kind, DefKind::Class(c) if c.origin == Origin::User)
            {
                return self.assoc_call(class, access, args);
            }
            if Some(class) == self.cx.hir.lang.scope {
                return self.scope_static_call(access, args);
            }
            if self.is_lang_class(class) {
                self.infer_args(args);
                return error;
            }
            return self.engine_static_call(class, access, args);
        }
        if matches!(body.expr(base).kind, ExprKind::Super) {
            return self.super_call(access, args);
        }
        let mut recv = self.expr(base, Expect::Infer);
        if safe && let Some((ok, err)) = self.cx.tcx.result_sides(recv) {
            return self.result_map_call(access, args, type_args, ok, err);
        }
        if safe && !self.is_error(recv) {
            let base_span = self.span(base);
            self.warn_never_nil(recv, base_span, "?.");
            recv = self.cx.tcx.non_null(recv);
        }
        let object = self
            .user_type(recv)
            .map(Object::User)
            .or_else(|| self.engine_class(recv).map(Object::Engine));
        if let Some(object) = object {
            if !safe {
                return self.call_on_object(object, access, args, type_args);
            }
            // As for built-in methods below: the arguments only run when the receiver isn't nil.
            let entry = self.facts.clone();
            if let Some((place, declared)) = self.place_of(base) {
                let visible = matches!(place, Place::Local(_)) && !self.may_hoist(id);
                self.narrow(place, declared, recv, visible);
            }
            let ret = self.call_on_object(object, access, args, type_args);
            let after = self.facts.clone();
            self.facts = self.intersect(&entry, &after);
            return if ret == self.cx.tcx.unit {
                ret
            } else {
                self.cx.tcx.nullable(ret)
            };
        }
        let inner = self.cx.tcx.non_null(recv);
        if self.user_type(inner).is_some() || self.engine_class(inner).is_some() {
            let base_span = self.span(base);
            self.report_nullable(recv, base_span);
            self.infer_args(args);
            return error;
        }
        let Some(method) = self.lookup_member(recv, base, name, name_span) else {
            self.infer_args(args);
            return error;
        };
        if method.builtin == Builtin::Enumerate && (safe || self.loop_enumerate != Some(id)) {
            self.infer_args(args);
            self.error(
                Diagnostic::error(
                    ENUMERATE_OUTSIDE_FOR,
                    span,
                    "`enumerate()` can only be iterated by a `for` loop",
                )
                .with_label(span, "used outside a `for` loop's header")
                .with_help("write `for (i, x) in xs.enumerate() { … }`"),
            );
            return error;
        }
        if method.builtin == Builtin::ResultOk
            && self.cx.tcx.result_sides(recv).map(|(ok, _)| ok) == Some(self.cx.tcx.unit)
        {
            self.infer_args(args);
            self.error(
                Diagnostic::error(NO_VALUE, span, "this `Result` has no value to get")
                    .with_label(span, "its success type is `Unit`")
                    .with_help("test whether it succeeded with `r is Ok`"),
            );
            return error;
        }
        let Some(sig) = self.cx.sig(method.def) else {
            self.infer_args(args);
            return error;
        };
        let params: Vec<TyId> = sig
            .params
            .iter()
            .map(|&ty| self.cx.tcx.subst(ty, &method.subst))
            .collect();
        if !safe {
            let ret = self.builtin_args(&method, &sig, &params, args, span);
            if method.builtin == Builtin::ScopeAdd {
                self.check_scope_add(args);
            }
            self.types
                .calls
                .insert(id, CallRes::Builtin(method.builtin));
            return ret;
        }
        // `a?.m(args)` only evaluates the arguments when `a` isn't nil, and a local `a` is
        // non-nil while they run.
        let entry = self.facts.clone();
        // Lowering tests a local receiver by name, so Luau sees that; a field is copied first.
        if let Some((place, declared)) = self.place_of(base) {
            let visible = matches!(place, Place::Local(_)) && !self.may_hoist(id);
            self.narrow(place, declared, recv, visible);
        }
        let ret = self.builtin_args(&method, &sig, &params, args, span);
        let after = self.facts.clone();
        self.facts = self.intersect(&entry, &after);
        self.types
            .calls
            .insert(id, CallRes::Builtin(method.builtin));
        if ret == self.cx.tcx.unit {
            ret
        } else {
            self.cx.tcx.nullable(ret)
        }
    }

    /// A member access that isn't called.
    pub(super) fn field(&mut self, access: Access<'_>) -> TyId {
        let error = self.cx.tcx.error;
        let Access {
            base,
            name,
            name_span,
            safe,
            ..
        } = access;
        // `Vector3.zero` or `Enum.Material.Neon`; a service's properties are read below.
        if let Some(class) = self.type_path(base)
            && !self.is_service(class)
        {
            if self.is_lang_class(class)
                || matches!(&self.cx.hir.def(class).kind, DefKind::Class(c) if c.origin == Origin::User)
            {
                return error;
            }
            return self.engine_static_field(class, access);
        }
        let mut recv = self.expr(base, Expect::Infer);
        if let Some((ok, err)) = self.cx.tcx.result_sides(recv) {
            if !safe {
                return self.result_member(access, ok, err);
            }
            let Some(value) = self.mapped_value(base, ok) else {
                return error;
            };
            let inner = Access {
                safe: false,
                ..access
            };
            let ty = if let Some(owner) = self.user_type(value) {
                self.object_field(owner, inner)
            } else if let Some(class) = self.engine_class(value) {
                self.engine_field(class, inner)
            } else {
                self.member_of_plain_value(value, inner);
                error
            };
            return self.result_map(access.id, ty, err);
        }
        if safe && !self.is_error(recv) {
            let base_span = self.span(base);
            self.warn_never_nil(recv, base_span, "?.");
            recv = self.cx.tcx.non_null(recv);
        }
        if let Some(owner) = self.user_type(recv) {
            return self.object_field(owner, access);
        }
        if let Some(class) = self.engine_class(recv) {
            return self.engine_field(class, access);
        }
        let inner = self.cx.tcx.non_null(recv);
        if self.user_type(inner).is_some() || self.engine_class(inner).is_some() {
            let base_span = self.span(base);
            self.report_nullable(recv, base_span);
            return error;
        }
        if self.lookup_member(recv, base, name, name_span).is_some() {
            self.error(
                Diagnostic::error(
                    NOT_A_VALUE,
                    name_span,
                    format!("`{name}` is a method; methods aren't values"),
                )
                .with_label(name_span, "used as a value here")
                .with_help(format!("add parentheses to call it: `.{name}()`")),
            );
        }
        error
    }

    /// Checks the arguments of a built-in method, `params` being its parameter types for this
    /// receiver, and returns its result type. A generic method such as `map<U>` infers its type
    /// parameters from the arguments.
    fn builtin_args(
        &mut self,
        method: &Method,
        sig: &FnSig,
        params: &[TyId],
        args: &[ExprId],
        span: Span,
    ) -> TyId {
        let hir = self.cx.hir;
        let name = &hir.def(method.def).name;
        let vars = match &hir.def(method.def).kind {
            DefKind::Fn(f) => f.type_params.as_slice(),
            _ => &[],
        };
        let ret = self.cx.tcx.subst(sig.ret, &method.subst);
        if vars.is_empty() {
            self.check_args(name, params, sig.required, sig.variadic, args, span);
            return ret;
        }
        let solved = self.check_generic_args(name, params, vars, args, span);
        self.cx.tcx.subst(ret, &solved)
    }

    /// The class `expr` names, as the base of `Point.make()`.
    fn type_path(&self, expr: ExprId) -> Option<DefId> {
        match self.body.expr(expr).kind {
            ExprKind::Path {
                res: Res::Def(def), ..
            } if matches!(self.cx.hir.def(def).kind, DefKind::Class(_)) => Some(def),
            _ => None,
        }
    }

    /// Finds a method of a built-in receiver, reporting a missing member or a nullable
    /// receiver. Receivers of other types (classes, `{error}`) give `None` silently.
    fn lookup_member(
        &mut self,
        recv: TyId,
        base: ExprId,
        name: &str,
        name_span: Span,
    ) -> Option<Method> {
        let base_span = self.span(base);
        let inner = self.cx.tcx.non_null(recv);
        let shown = self.show(recv);
        if matches!(self.kind(recv), TyKind::Unit) {
            self.error(
                Diagnostic::error(NO_VALUE, base_span, "this produces no value")
                    .with_label(base_span, format!("so it has no member `{name}`")),
            );
            return None;
        }
        let classes = self.builtin_classes(inner)?;
        let found = classes.iter().find_map(|&(class, ref args)| {
            let DefKind::Class(c) = &self.cx.hir.def(class).kind else {
                return None;
            };
            let def = c.members.iter().copied().find(|&member| {
                let member_def = self.cx.hir.def(member);
                member_def.name == name
                    && matches!(&member_def.kind, DefKind::Fn(f) if !f.is_static)
            })?;
            let builtin = Builtin::lookup(&self.cx.hir.lang, class, name)?;
            let subst = c
                .type_params
                .iter()
                .copied()
                .zip(args.iter().copied())
                .collect();
            Some(Method {
                def,
                builtin,
                subst,
            })
        });
        if let Some(method) = &found {
            self.types.member_refs.insert(name_span, method.def);
        }
        match found {
            Some(method) if recv != inner => {
                self.report_nullable(recv, base_span);
                let _ = method;
                None
            }
            Some(method) => Some(method),
            None => {
                let mut diagnostic = Diagnostic::error(
                    NO_SUCH_MEMBER,
                    name_span,
                    format!("`{shown}` has no method `{name}`"),
                )
                .with_label(name_span, "not found")
                .with_label(base_span, format!("this is {}", A(&shown)));
                if self.cx.tcx.is_result(recv) {
                    diagnostic = diagnostic.with_help(format!(
                        "`?.{name}(…)` calls it on the value and keeps the error; `(r?).{name}(…)` \
                         passes the error on first"
                    ));
                }
                self.error(diagnostic);
                None
            }
        }
    }

    /// The built-in classes whose methods a value of type `ty` has, most specific first, with
    /// each class's type arguments. `None` for types that aren't built in.
    fn builtin_classes(&self, ty: TyId) -> Option<Vec<(DefId, Vec<TyId>)>> {
        let lang = self.cx.hir.lang;
        let classes = match *self.kind(ty) {
            TyKind::Int => vec![(lang.int, vec![]), (lang.number, vec![])],
            TyKind::Number => vec![(lang.number, vec![])],
            TyKind::String => vec![(lang.string, vec![])],
            TyKind::Bool => vec![(lang.bool, vec![])],
            TyKind::Nil => vec![],
            TyKind::Array(elem) => vec![(lang.array, vec![elem])],
            TyKind::MutArray(elem) => vec![(lang.mut_array, vec![elem]), (lang.array, vec![elem])],
            TyKind::Map(key, value) => vec![(lang.map, vec![key, value])],
            TyKind::MutMap(key, value) => vec![
                (lang.mut_map, vec![key, value]),
                (lang.map, vec![key, value]),
            ],
            TyKind::Result { ok, err } => vec![(lang.result, vec![ok, err])],
            TyKind::Adt { def, .. } if Some(def) == lang.scope => vec![(lang.scope, vec![])],
            _ => return None,
        };
        Some(
            classes
                .into_iter()
                .filter_map(|(class, args)| Some((class?, args)))
                .collect(),
        )
    }

    pub(super) fn index(&mut self, base: ExprId, index: ExprId) -> TyId {
        let base_ty = self.expr(base, Expect::Infer);
        let base_span = self.span(base);
        let error = self.cx.tcx.error;
        match *self.kind(base_ty) {
            TyKind::Array(elem) | TyKind::MutArray(elem) => {
                let int = self.cx.tcx.int;
                self.expr(index, Expect::Has(int));
                self.cx.tcx.nullable(elem)
            }
            TyKind::Map(key, value) | TyKind::MutMap(key, value) => {
                self.expr(index, Expect::Has(key));
                self.cx.tcx.nullable(value)
            }
            TyKind::Error | TyKind::Never => {
                self.expr(index, Expect::Infer);
                error
            }
            _ => {
                self.expr(index, Expect::Infer);
                let inner = self.cx.tcx.non_null(base_ty);
                let indexable = matches!(
                    self.kind(inner),
                    TyKind::Array(_) | TyKind::MutArray(_) | TyKind::Map(..) | TyKind::MutMap(..)
                );
                if !(indexable && self.report_nullable(base_ty, base_span)) {
                    let shown = self.show(base_ty);
                    self.error(
                        Diagnostic::error(
                            NOT_INDEXABLE,
                            base_span,
                            format!("cannot index into {}", A(&shown)),
                        )
                        .with_label(base_span, format!("this is {}", A(&shown)))
                        .with_help("only arrays and maps can be indexed"),
                    );
                }
                error
            }
        }
    }
}

/// The kind of object a member is called on.
#[derive(Debug, Clone, Copy)]
enum Object {
    /// An object of a user class or interface.
    User(DefId),
    /// An engine object or data type.
    Engine(DefId),
}

impl BodyChecker<'_, '_> {
    fn call_on_object(
        &mut self,
        object: Object,
        access: Access<'_>,
        args: &[ExprId],
        type_args: &[crate::hir::TypeRef],
    ) -> TyId {
        match object {
            Object::User(owner) => self.object_method_call(owner, access, args),
            Object::Engine(class) => self.engine_method_call(class, access, args, type_args),
        }
    }

    /// Whether a class is one of the built-in types the compiler knows by name.
    pub(super) fn is_lang_class(&self, class: DefId) -> bool {
        let lang = self.cx.hir.lang;
        [
            lang.int,
            lang.number,
            lang.string,
            lang.bool,
            lang.unit,
            lang.never,
            lang.unknown,
            lang.array,
            lang.mut_array,
            lang.map,
            lang.mut_map,
            lang.result,
            lang.ok,
            lang.err,
            lang.scope,
        ]
        .contains(&Some(class))
    }
}

/// Whether a call with `given` arguments can call a function with this signature.
fn arity_fits(sig: &FnSig, given: usize) -> bool {
    let fixed = if sig.variadic {
        sig.params.len().saturating_sub(1)
    } else {
        sig.params.len()
    };
    let required = sig.required.min(fixed);
    if sig.variadic {
        given >= required
    } else {
        (required..=fixed).contains(&given)
    }
}

impl BodyChecker<'_, '_> {
    /// `r?.m(args)` on a `Result<T, E>`: `m` is called on the value when there is one (§3.9).
    fn result_map_call(
        &mut self,
        access: Access<'_>,
        args: &[ExprId],
        type_args: &[crate::hir::TypeRef],
        ok: TyId,
        err: TyId,
    ) -> TyId {
        let error = self.cx.tcx.error;
        let span = self.span(access.id);
        let Some(value) = self.mapped_value(access.base, ok) else {
            self.infer_args(args);
            return error;
        };
        let inner = Access {
            safe: false,
            ..access
        };
        let object = self
            .user_type(value)
            .map(Object::User)
            .or_else(|| self.engine_class(value).map(Object::Engine));
        let ret = if let Some(object) = object {
            self.call_on_object(object, inner, args, type_args)
        } else {
            let inner_ty = self.cx.tcx.non_null(value);
            if self.user_type(inner_ty).is_some() || self.engine_class(inner_ty).is_some() {
                self.member_of_plain_value(value, inner);
                self.infer_args(args);
                return error;
            }
            let Some(method) =
                self.lookup_member(value, access.base, access.name, access.name_span)
            else {
                self.infer_args(args);
                return error;
            };
            let Some(sig) = self.cx.sig(method.def) else {
                self.infer_args(args);
                return error;
            };
            let params: Vec<TyId> = sig
                .params
                .iter()
                .map(|&ty| self.cx.tcx.subst(ty, &method.subst))
                .collect();
            let ret = self.builtin_args(&method, &sig, &params, args, span);
            self.types
                .calls
                .insert(access.id, CallRes::Builtin(method.builtin));
            ret
        };
        self.result_map(access.id, ret, err)
    }

    /// Reports `r?.f` where the value of `r` has no fields: a nullable object, or a built-in
    /// type whose members are all methods.
    fn member_of_plain_value(&mut self, value: TyId, access: Access<'_>) {
        let base_span = self.span(access.base);
        if self.cx.tcx.is_nullable(value) {
            self.report_nullable(value, base_span);
            return;
        }
        if self
            .lookup_member(value, access.base, access.name, access.name_span)
            .is_some()
        {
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
        }
    }
}
