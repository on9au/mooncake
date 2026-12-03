//! Private types in public signatures (DESIGN.md §3.13, Q73): a module's `pub` items mention only
//! `pub` types, a pub class extends only a pub class, and a pub sealed class's cases are pub. Then
//! every class that reaches another file can be named there.

use mooncake_span::{Diagnostic, Span};

use super::Resolver;
use crate::codes::PRIVATE_IN_PUBLIC;
use crate::hir::{ClassModifier, DefId, DefKind, FileRole, Origin, TypeRef, Visibility};

impl Resolver<'_> {
    /// Checks the pub items of module files among the definitions from `first_new` on.
    pub(super) fn check_exports(&mut self, first_new: usize) {
        let defs: Vec<DefId> = self
            .hir
            .defs()
            .skip(first_new)
            .filter(|(_, def)| {
                def.visibility == Visibility::Public
                    && FileRole::from_file_name(self.db.name(def.span.file())) == FileRole::Module
            })
            .map(|(id, _)| id)
            .collect();
        for def in defs {
            match self.hir.def(def).kind.clone() {
                DefKind::Fn(f) if f.origin == Origin::User && self.is_exported_fn(def) => {
                    let what = format!(
                        "the pub {} `{}`",
                        self.hir.def(def).kind.describe(),
                        self.hir.path(def)
                    );
                    for param in &f.params {
                        self.check_type(&param.ty, &what);
                    }
                    if let Some(ret) = &f.ret {
                        self.check_type(ret, &what);
                    }
                }
                DefKind::Class(c)
                    if c.origin == Origin::User && self.hir.def(def).parent.is_none() =>
                {
                    let name = self.hir.def(def).name.clone();
                    let what = format!("the pub class `{name}`");
                    for param in &c.ctor_params {
                        self.check_type(&param.ty, &format!("the constructor of {what}"));
                    }
                    for &field in &c.fields {
                        if let DefKind::Field(f) = &self.hir.def(field).kind
                            && self.hir.def(field).visibility == Visibility::Public
                        {
                            let ty = f.ty.clone();
                            let field_name = self.hir.def(field).name.clone();
                            self.check_type(&ty, &format!("the pub field `{name}.{field_name}`"));
                        }
                    }
                    if let Some(TypeRef::Path {
                        def: base, span, ..
                    }) = &c.superclass
                    {
                        self.check_named(*base, *span, &what, "extends");
                    }
                    if c.modifier == ClassModifier::Sealed {
                        let cases: Vec<DefId> = self
                            .hir
                            .defs()
                            // Cases in other files are already E0232.
                            .filter(|(_, d)| {
                                d.span.file() == self.hir.def(def).span.file()
                                    && matches!(&d.kind, DefKind::Class(sub) if sub.base == Some(def))
                            })
                            .map(|(id, _)| id)
                            .collect();
                        for case in cases {
                            if self.hir.def(case).visibility == Visibility::Private {
                                let case_span = self.hir.def(case).span;
                                let case_name = self.hir.def(case).name.clone();
                                self.error(
                                    Diagnostic::error(
                                        PRIVATE_IN_PUBLIC,
                                        case_span,
                                        format!(
                                            "`{case_name}` is a case of the pub sealed class \
                                             `{name}`, so it must be pub too"
                                        ),
                                    )
                                    .with_label(case_span, "declared without `pub`")
                                    .with_help(format!(
                                        "other files match on `{name}`'s cases; mark \
                                         `{case_name}` `pub`"
                                    )),
                                );
                            }
                        }
                    }
                }
                DefKind::Interface(i) => {
                    let name = self.hir.def(def).name.clone();
                    let what = format!("the pub interface `{name}`");
                    for &(sup, span) in &i.supers {
                        self.check_named(sup, span, &what, "extends");
                    }
                    for &method in &i.methods {
                        if let DefKind::Fn(f) = &self.hir.def(method).kind {
                            let f = f.clone();
                            for param in &f.params {
                                self.check_type(&param.ty, &what);
                            }
                            if let Some(ret) = &f.ret {
                                self.check_type(ret, &what);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether a pub function can be called from another file: a top-level function, or a
    /// method or associated function in an inherent impl block of a pub class.
    fn is_exported_fn(&self, def: DefId) -> bool {
        let Some(parent) = self.hir.def(def).parent else {
            return true;
        };
        match &self.hir.def(parent).kind {
            DefKind::Impl(imp) => {
                imp.contract.is_none()
                    && imp
                        .target
                        .is_some_and(|target| self.hir.def(target).visibility == Visibility::Public)
            }
            _ => false,
        }
    }

    /// Reports every private user type `ty` mentions.
    fn check_type(&mut self, ty: &TypeRef, what: &str) {
        match ty {
            TypeRef::Path { def, args, span } => {
                self.check_named(*def, *span, what, "mentions");
                for arg in args {
                    self.check_type(arg, what);
                }
            }
            TypeRef::Nullable { inner, .. } => self.check_type(inner, what),
            TypeRef::Fn { params, ret, .. } => {
                for param in params {
                    self.check_type(param, what);
                }
                if let Some(ret) = ret {
                    self.check_type(ret, what);
                }
            }
            TypeRef::Spread { .. } | TypeRef::Error { .. } => {}
        }
    }

    /// Reports `def`, named at `span` by `what`, if it's a private class or interface.
    fn check_named(&mut self, def: DefId, span: Span, what: &str, verb: &str) {
        let named = self.hir.def(def);
        let user = match &named.kind {
            DefKind::Class(c) => c.origin == Origin::User,
            DefKind::Interface(_) => true,
            _ => false,
        };
        if !user || named.visibility == Visibility::Public {
            return;
        }
        let kind = named.kind.describe();
        let name = named.name.clone();
        let declared = named.span;
        self.error(
            Diagnostic::error(
                PRIVATE_IN_PUBLIC,
                span,
                format!("{what} {verb} the private {kind} `{name}`"),
            )
            .with_label(span, "private to this file")
            .with_label(declared, "declared without `pub`")
            .with_help(format!(
                "other files couldn't name `{name}`; mark it `pub`, or make the item private"
            )),
        );
    }
}
