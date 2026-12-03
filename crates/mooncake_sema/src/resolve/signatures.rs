//! Pass 2: the types in signatures, and the headers of classes, interfaces and impl blocks.

use mooncake_span::{Diagnostic, FileId, Span};
use mooncake_syntax::SyntaxKind;
use mooncake_syntax::ast::{self, AstNode};

use super::body::literal_of;
use super::{FnContext, Pending, Resolver, TypeScope, name_of, node_span};
use crate::codes::{INVALID_IMPL_TARGET, INVALID_SUPERTYPE, MISPLACED_SELF_PARAM};
use crate::hir::{
    Attr, AttrArg, CtorParam, DefId, DefKind, DefaultValue, Operator, Origin, Param, TypeRef,
};

impl Resolver<'_> {
    pub(super) fn resolve_signatures(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        for work in &pending {
            match work {
                Pending::Fn {
                    def,
                    node,
                    file,
                    context,
                } => self.user_signature(*def, node, *file, *context),
                Pending::Class { def, node, file } => self.class_header(*def, node, *file),
                Pending::Interface { def, node, file } => {
                    self.interface_header(*def, node, *file);
                }
                Pending::Impl { def, node, file } => self.impl_header(*def, node, *file),
                Pending::Extern { def, node, scope } => {
                    self.extern_signature(*def, node, &TypeScope::Decl(scope.clone()));
                }
                Pending::Script { .. } => {}
            }
        }
        self.pending = pending;
    }

    // ---- user code ------------------------------------------------------------------------

    fn user_signature(&mut self, def: DefId, node: &ast::FnDecl, file: FileId, context: FnContext) {
        let scope = self.fn_type_scope(def, file);
        let mut self_param: Option<Span> = None;
        let mut params: Vec<Param> = Vec::new();
        let entries = node
            .param_list()
            .into_iter()
            .flat_map(|list| list.entries());
        for (index, entry) in entries.enumerate() {
            match entry {
                ast::AnyParam::SelfParam(param) => {
                    let span = node_span(file, param.syntax());
                    if context == FnContext::TopLevel {
                        self.error(
                            Diagnostic::error(
                                MISPLACED_SELF_PARAM,
                                span,
                                "a top-level function can't take `self`",
                            )
                            .with_label(span, "only methods take `self`")
                            .with_help("move the function into an impl block, or remove `self`"),
                        );
                    } else if let Some(first) = self_param {
                        self.duplicate("self", span, first, "parameter");
                    } else {
                        if index != 0 {
                            self.error(
                                Diagnostic::error(
                                    MISPLACED_SELF_PARAM,
                                    span,
                                    "`self` must be the first parameter",
                                )
                                .with_label(span, "move this to the front"),
                            );
                        }
                        self_param = Some(span);
                    }
                }
                ast::AnyParam::Param(param) => {
                    let Some((name, span)) = name_of(param.name(), file) else {
                        continue;
                    };
                    self.check_reserved(&name, span);
                    if let Some(first) = params.iter().find(|p| p.name == name).map(|p| p.span) {
                        self.duplicate(&name, span, first, "parameter");
                        continue;
                    }
                    let ty = self.lower_type(param.ty().as_ref(), &scope, span);
                    params.push(Param {
                        name,
                        span,
                        ty,
                        variadic: false,
                        default: None,
                    });
                }
            }
        }
        if context == FnContext::Interface && self_param.is_none() {
            let span = self.hir.def(def).span;
            self.error(
                Diagnostic::error(
                    MISPLACED_SELF_PARAM,
                    span,
                    "an interface method must take `self` first",
                )
                .with_label(span, "this method has no `self` parameter")
                .with_help("write `fn name(self, …)`; interfaces have no associated functions"),
            );
        }
        let at = self.hir.def(def).span;
        let ret = node
            .ret_type()
            .map(|ty| self.lower_type(Some(&ty), &scope, at));
        if let DefKind::Fn(f) = &mut self.hir.def_mut(def).kind {
            f.self_param = self_param;
            f.params = params;
            f.ret = ret;
        }
    }

    fn class_header(&mut self, def: DefId, node: &ast::ClassDecl, file: FileId) {
        let scope = TypeScope::Source {
            file,
            owners: vec![def],
        };
        let fields = match &self.hir.def(def).kind {
            DefKind::Class(class) => class.fields.clone(),
            _ => Vec::new(),
        };
        let field_at = |hir: &crate::hir::Hir, span: Span| {
            fields
                .iter()
                .copied()
                .find(|&field| hir.def(field).span == span)
        };

        let mut ctor_params: Vec<CtorParam> = Vec::new();
        for param in node.ctor_params() {
            let Some((name, span)) = name_of(param.name(), file) else {
                continue;
            };
            if !param.has(SyntaxKind::LetKw) {
                self.check_reserved(&name, span);
            }
            if let Some(first) = ctor_params.iter().find(|p| p.name == name).map(|p| p.span) {
                self.duplicate(&name, span, first, "constructor parameter");
                continue;
            }
            let ty = self.lower_type(param.ty().as_ref(), &scope, span);
            let field = field_at(&self.hir, span);
            if let Some(field) = field {
                self.set_field_type(field, ty.clone());
            }
            let attrs = self.lower_attrs(param.attrs(), file);
            ctor_params.push(CtorParam {
                name,
                span,
                ty,
                field,
                attrs,
            });
        }

        for decl in node.body().into_iter().flat_map(|body| body.fields()) {
            let Some((_, span)) = name_of(decl.name(), file) else {
                continue;
            };
            let ty = self.lower_type(decl.ty().as_ref(), &scope, span);
            if let Some(field) = field_at(&self.hir, span) {
                self.set_field_type(field, ty);
            }
        }

        let superclass = node.super_call().map(|call| {
            let span = call.path().map_or_else(
                || node_span(file, call.syntax()),
                |p| node_span(file, p.syntax()),
            );
            match call
                .path()
                .and_then(|path| self.resolve_type_path(&path, &scope, file))
            {
                Some(base) => TypeRef::Path {
                    def: base,
                    args: Vec::new(),
                    span,
                },
                None => TypeRef::Error { span },
            }
        });

        if let DefKind::Class(class) = &mut self.hir.def_mut(def).kind {
            class.ctor_params = ctor_params;
            class.superclass = superclass;
        }
    }

    fn set_field_type(&mut self, field: DefId, ty: TypeRef) {
        if let DefKind::Field(f) = &mut self.hir.def_mut(field).kind {
            f.ty = ty;
        }
    }

    fn interface_header(&mut self, def: DefId, node: &ast::InterfaceDecl, file: FileId) {
        let scope = TypeScope::Source {
            file,
            owners: Vec::new(),
        };
        let mut supers = Vec::new();
        for path in node.supers() {
            let span = node_span(file, path.syntax());
            let Some(sup) = self.resolve_type_path(&path, &scope, file) else {
                continue;
            };
            if matches!(self.hir.def(sup).kind, DefKind::Interface(_)) {
                supers.push((sup, span));
            } else {
                let name = self.hir.path(sup);
                let kind = self.hir.def(sup).kind.describe();
                self.error(
                    Diagnostic::error(
                        INVALID_SUPERTYPE,
                        span,
                        format!(
                            "an interface can only extend interfaces, but `{name}` is a {kind}"
                        ),
                    )
                    .with_label(span, "not an interface"),
                );
            }
        }
        if let DefKind::Interface(interface) = &mut self.hir.def_mut(def).kind {
            interface.supers = supers;
        }
    }

    fn impl_header(&mut self, def: DefId, node: &ast::ImplBlock, file: FileId) {
        let scope = TypeScope::Source {
            file,
            owners: Vec::new(),
        };
        let target = node.target().and_then(|path| {
            let span = node_span(file, path.syntax());
            let target = self.resolve_type_path(&path, &scope, file)?;
            let name = self.hir.path(target);
            let problem = match &self.hir.def(target).kind {
                DefKind::Class(class) if class.origin == Origin::User => return Some(target),
                DefKind::Class(_) => (
                    format!(
                        "can't add methods to `{name}`, which comes from {}",
                        self.origin_of(target)
                    ),
                    "impl blocks can only target classes declared in this file",
                ),
                DefKind::Interface(_) => (
                    format!("`{name}` is an interface; an impl block adds methods to a class"),
                    "write `impl Interface for Class` to implement an interface",
                ),
                _ => (
                    format!("`{name}` is not a class"),
                    "impl blocks can only target classes declared in this file",
                ),
            };
            let (message, help) = problem;
            self.error(
                Diagnostic::error(INVALID_IMPL_TARGET, span, message)
                    .with_label(span, "not a class of this file")
                    .with_help(help),
            );
            None
        });
        let contract = node.contract().and_then(|path| {
            let span = node_span(file, path.syntax());
            self.resolve_type_path(&path, &scope, file)
                .map(|contract| (contract, span))
        });
        if let Some(target) = target
            && let DefKind::Class(class) = &mut self.hir.def_mut(target).kind
        {
            class.impls.push(def);
        }
        if let DefKind::Impl(imp) = &mut self.hir.def_mut(def).kind {
            imp.target = target;
            imp.contract = contract;
        }
    }

    // ---- declaration files ----------------------------------------------------------------

    fn extern_signature(&mut self, def: DefId, node: &ast::Extern, scope: &TypeScope) {
        let file = self.hir.def(def).span.file();
        let at = self.hir.def(def).span;
        match node {
            ast::Extern::ExternClass(class) => {
                let superclass = class
                    .superclass()
                    .map(|ty| self.lower_type(Some(&ty), scope, at));
                let attrs = self.lower_attrs(class.attrs(), file);
                if let DefKind::Class(c) = &mut self.hir.def_mut(def).kind {
                    c.superclass = superclass;
                    c.attrs = attrs;
                }
            }
            ast::Extern::ExternFn(f) => {
                let params = self.extern_params(f.param_list(), scope, file);
                let ret = f.ret_type().map(|ty| match &ty {
                    // `-> ..T`: one value per type in the pack.
                    ast::Type::SpreadType(spread) => self.lower_spread(spread, scope, file),
                    _ => self.lower_type(Some(&ty), scope, at),
                });
                let attrs = self.lower_attrs(f.attrs(), file);
                if let DefKind::Fn(fn_def) = &mut self.hir.def_mut(def).kind {
                    fn_def.params = params;
                    fn_def.ret = ret;
                    fn_def.yields = attrs.iter().any(|a| a.name == "yields");
                    fn_def.attrs = attrs;
                }
            }
            ast::Extern::ExternLet(l) => {
                let ty = self.lower_type(l.ty().as_ref(), scope, at);
                let attrs = self.lower_attrs(l.attrs(), file);
                match &mut self.hir.def_mut(def).kind {
                    DefKind::Field(field) => {
                        field.ty = ty;
                        field.attrs = attrs;
                    }
                    DefKind::Global(global) => {
                        global.ty = ty;
                        global.attrs = attrs;
                    }
                    _ => {}
                }
            }
            ast::Extern::ExternNamespace(ns) => {
                let attrs = self.lower_attrs(ns.attrs(), file);
                if let DefKind::Namespace(n) = &mut self.hir.def_mut(def).kind {
                    n.attrs = attrs;
                }
            }
            ast::Extern::ExternConstructor(ctor) => {
                let params = self.extern_params(ctor.param_list(), scope, file);
                let attrs = self.lower_attrs(ctor.attrs(), file);
                if let DefKind::Constructor(c) = &mut self.hir.def_mut(def).kind {
                    c.params = params;
                    c.attrs = attrs;
                }
            }
            ast::Extern::ExternOperator(op) => {
                let params = self.extern_params(op.param_list(), scope, file);
                let ret = op
                    .ret_type()
                    .map(|ty| self.lower_type(Some(&ty), scope, at));
                let attrs = self.lower_attrs(op.attrs(), file);
                let operator = op.op().map(|token| match token.kind() {
                    SyntaxKind::Plus => Operator::Add,
                    SyntaxKind::Minus => Operator::Sub,
                    SyntaxKind::Star => Operator::Mul,
                    SyntaxKind::Slash => Operator::Div,
                    SyntaxKind::Percent => Operator::Rem,
                    SyntaxKind::EqEq => Operator::Eq,
                    SyntaxKind::Lt => Operator::Lt,
                    _ => Operator::Le,
                });
                if let DefKind::Operator(o) = &mut self.hir.def_mut(def).kind {
                    o.op = operator;
                    o.params = params;
                    o.ret = ret;
                    o.attrs = attrs;
                }
            }
        }
    }

    fn extern_params(
        &mut self,
        list: Option<ast::ParamList>,
        scope: &TypeScope,
        file: FileId,
    ) -> Vec<Param> {
        let mut params: Vec<Param> = Vec::new();
        for entry in list.into_iter().flat_map(|list| list.entries()) {
            let ast::AnyParam::Param(param) = entry else {
                continue;
            };
            let Some((name, span)) = name_of(param.name(), file) else {
                continue;
            };
            if let Some(first) = params.iter().find(|p| p.name == name).map(|p| p.span) {
                self.duplicate(&name, span, first, "parameter");
                continue;
            }
            let ty = self.lower_type(param.ty().as_ref(), scope, span);
            let default = param.default_value().and_then(|default| {
                let value = literal_of(&default.literal()?)?;
                Some(DefaultValue {
                    negative: default.is_negative(),
                    value,
                })
            });
            params.push(Param {
                name,
                span,
                ty,
                variadic: param.is_variadic(),
                default,
            });
        }
        params
    }

    pub(super) fn lower_attrs(
        &self,
        attrs: impl Iterator<Item = ast::Attr>,
        file: FileId,
    ) -> Vec<Attr> {
        attrs
            .filter_map(|attr| {
                let name = attr.name()?;
                let args = attr
                    .args()
                    .filter_map(|arg| match arg {
                        ast::AttrArg::Path(path) => Some(AttrArg::Path(
                            path.segments().map(|s| s.text().to_owned()).collect(),
                        )),
                        ast::AttrArg::Literal(expr) => literal_of(&expr).map(AttrArg::Literal),
                    })
                    .collect();
                Some(Attr {
                    name: name.text().to_owned(),
                    span: node_span(file, attr.syntax()),
                    args,
                })
            })
            .collect()
    }
}
