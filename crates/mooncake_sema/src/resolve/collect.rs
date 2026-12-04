//! Pass 1: a definition for every item and member, and the scopes that name them.

use mooncake_span::{Diagnostic, FileId, Span};
use mooncake_syntax::SyntaxKind;
use mooncake_syntax::ast::{self, AstNode};
use std::sync::Arc;

use rustc_hash::FxHashSet;

use super::{FnContext, Pending, Resolver, Scope, name_of, node_span};
use crate::codes::{
    DUPLICATE_DEFINITION, INVALID_TYPE_PACK, MODULE_ATTRIBUTE, SHADOWS_BUILTIN, STATEMENT_IN_MODULE,
};
use crate::hir::{
    ClassDef, ClassModifier, ConstructorDef, Def, DefId, DefKind, FieldDef, FileHir, FileRole,
    FnDef, GlobalDef, ImplDef, InterfaceDef, MethodModifier, NamespaceDef, OperatorDef, Origin,
    TypeRef, Visibility,
};

/// Which of a scope's namespaces a declaration-file name goes into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Namespaces {
    Types,
    Values,
    /// Namespaces are both: `Enum.Material` is a type path and `math.pi` a value.
    Both,
}

impl Resolver<'_> {
    // ---- declaration files ----------------------------------------------------------------

    pub(super) fn collect_declarations(&mut self, file: FileId, root: &ast::SourceFile) {
        let mut items = Vec::new();
        for node in root.externs() {
            if let Some(def) = self.collect_extern(file, node, None, &[]) {
                items.push(def);
            }
        }
        // `extern interface`, such as the prelude's `Destroyable` (§3.14).
        for item in root.items() {
            if let ast::Item::InterfaceDecl(node) = item
                && let Some(def) = self.collect_interface(file, &node, Visibility::Public)
            {
                let (name, span) = (self.hir.def(def).name.clone(), self.hir.def(def).span);
                self.declare_extern(def, &name, span, None, Namespaces::Types);
                items.push(def);
            }
        }
        self.hir.add_file(FileHir {
            file,
            role: FileRole::Declaration,
            items,
            script: None,
            script_consts: Vec::new(),
            module: None,
            location: None,
            imports: Vec::new(),
            support: false,
        });
    }

    /// Creates the definition of one extern declaration and, for classes and namespaces, of its
    /// members. `parent` is the enclosing class or namespace, and `chain` every enclosing
    /// definition, innermost last.
    fn collect_extern(
        &mut self,
        file: FileId,
        node: ast::Extern,
        parent: Option<DefId>,
        chain: &[DefId],
    ) -> Option<DefId> {
        let header_span = node_span(file, node.syntax());
        // A namespace declared again, in this file or another, adds to the first declaration.
        if let ast::Extern::ExternNamespace(ns) = &node
            && let Some((name, _)) = name_of(ns.name(), file)
            && let Some(existing) = self.namespace_named(&name, parent)
        {
            if parent.is_none() && is_global(ns) {
                self.mark_global(existing);
            }
            let mut inner_chain = chain.to_vec();
            inner_chain.push(existing);
            for member in ns.members() {
                self.collect_extern(file, member, Some(existing), &inner_chain);
            }
            return Some(existing);
        }
        let (name, kind, namespaces) = match &node {
            ast::Extern::ExternClass(class) => (
                class.name(),
                DefKind::Class(ClassDef {
                    origin: Origin::Extern,
                    modifier: ClassModifier::Open,
                    scoped: false,
                    type_params: Vec::new(),
                    superclass: None,
                    base: None,
                    ctor_params: Vec::new(),
                    fields: Vec::new(),
                    members: Vec::new(),
                    impls: Vec::new(),
                    ctor: None,
                    attrs: Vec::new(),
                }),
                Namespaces::Types,
            ),
            ast::Extern::ExternFn(f) => (
                f.name(),
                DefKind::Fn(FnDef {
                    origin: Origin::Extern,
                    type_params: Vec::new(),
                    self_param: None,
                    params: Vec::new(),
                    ret: None,
                    yields: false,
                    modifier: MethodModifier::None,
                    is_static: f.is_static(),
                    attrs: Vec::new(),
                    body: None,
                }),
                Namespaces::Values,
            ),
            ast::Extern::ExternLet(l) => {
                let placeholder = TypeRef::Error { span: header_span };
                let kind = if is_class(&self.hir, parent) {
                    DefKind::Field(FieldDef {
                        ty: placeholder,
                        mutable: l.is_mut(),
                        is_static: l.is_static(),
                        attrs: Vec::new(),
                    })
                } else {
                    DefKind::Global(GlobalDef {
                        ty: placeholder,
                        mutable: l.is_mut(),
                        attrs: Vec::new(),
                    })
                };
                (l.name(), kind, Namespaces::Values)
            }
            ast::Extern::ExternNamespace(ns) => (
                ns.name(),
                DefKind::Namespace(NamespaceDef {
                    members: Vec::new(),
                    module: None,
                    attrs: Vec::new(),
                    global: false,
                }),
                Namespaces::Both,
            ),
            ast::Extern::ExternConstructor(_) => (
                None,
                DefKind::Constructor(ConstructorDef {
                    params: Vec::new(),
                    attrs: Vec::new(),
                }),
                Namespaces::Values,
            ),
            ast::Extern::ExternOperator(_) => (
                None,
                DefKind::Operator(OperatorDef {
                    op: None,
                    params: Vec::new(),
                    ret: None,
                    attrs: Vec::new(),
                }),
                Namespaces::Values,
            ),
        };
        let named = name_of(name, file);
        let unnamed = matches!(
            node,
            ast::Extern::ExternConstructor(_) | ast::Extern::ExternOperator(_)
        );
        if named.is_none() && !unnamed {
            // A syntax error the parser reported; nothing can refer to it.
            return None;
        }
        let (name, span) = named.unwrap_or_else(|| (String::new(), header_span));
        let def = self.hir.add_def(Def {
            name: name.clone(),
            span,
            parent,
            visibility: Visibility::Public,
            kind,
        });

        if !name.is_empty() {
            self.declare_extern(def, &name, span, parent, namespaces);
        }
        if let Some(parent) = parent {
            match &mut self.hir.def_mut(parent).kind {
                DefKind::Class(class) => class.members.push(def),
                DefKind::Namespace(ns) => ns.members.push(def),
                _ => {}
            }
        }

        let mut inner_chain = chain.to_vec();
        inner_chain.push(def);
        match &node {
            ast::Extern::ExternClass(class) => {
                let params = self.collect_type_params(file, class.type_params(), def);
                if let DefKind::Class(c) = &mut self.hir.def_mut(def).kind {
                    c.type_params = params;
                }
                Arc::make_mut(&mut self.namespaces).insert(def, Scope::default());
                for member in class.members() {
                    self.collect_extern(file, member, Some(def), &inner_chain);
                }
            }
            ast::Extern::ExternNamespace(ns) => {
                if parent.is_none() && is_global(ns) {
                    self.mark_global(def);
                }
                Arc::make_mut(&mut self.namespaces).insert(def, Scope::default());
                for member in ns.members() {
                    self.collect_extern(file, member, Some(def), &inner_chain);
                }
            }
            ast::Extern::ExternFn(f) => {
                let params = self.collect_type_params(file, f.type_params(), def);
                if let DefKind::Fn(fn_def) = &mut self.hir.def_mut(def).kind {
                    fn_def.type_params = params;
                }
            }
            _ => {}
        }
        // Signatures need every name declared first, including ones later in the file. A class's
        // superclass and a function's signature can use their own type parameters.
        let scope = match &node {
            ast::Extern::ExternClass(_) | ast::Extern::ExternFn(_) => inner_chain,
            _ => chain.to_vec(),
        };
        self.pending.push(Pending::Extern { def, node, scope });
        Some(def)
    }

    fn collect_type_params(
        &mut self,
        file: FileId,
        list: Option<ast::TypeParamList>,
        owner: DefId,
    ) -> Vec<DefId> {
        let mut seen: Vec<(String, Span)> = Vec::new();
        let mut params = Vec::new();
        let all: Vec<ast::TypeParam> = list.iter().flat_map(ast::TypeParamList::params).collect();
        for (index, param) in all.iter().enumerate() {
            let Some((name, span)) = name_of(param.name(), file) else {
                continue;
            };
            if param.is_pack() && index + 1 != all.len() {
                self.error(
                    Diagnostic::error(
                        INVALID_TYPE_PACK,
                        span,
                        format!("the type pack `{name}` must be the last type parameter"),
                    )
                    .with_label(span, "a pack takes all the remaining type arguments"),
                );
            }
            if let Some((_, first)) = seen.iter().find(|(n, _)| *n == name) {
                let first = *first;
                self.duplicate(&name, span, first, "type parameter");
                continue;
            }
            seen.push((name.clone(), span));
            params.push(self.hir.add_def(Def {
                name,
                span,
                parent: Some(owner),
                visibility: Visibility::Public,
                kind: DefKind::TypeParam {
                    pack: param.is_pack(),
                },
            }));
        }
        params
    }

    /// Adds a declaration-file name to its scope: the globals, or the enclosing class or
    /// namespace.
    fn declare_extern(
        &mut self,
        def: DefId,
        name: &str,
        span: Span,
        parent: Option<DefId>,
        namespaces: Namespaces,
    ) {
        if parent.is_none()
            && let Some(file) = self.decl_module
        {
            // A user declaration file is a module: its names are its items (§3.13). It may
            // overload functions too (Q65).
            if let Some(&previous) = self.file_items.get(&file).and_then(|items| items.get(name))
                && let (DefKind::Fn(first), DefKind::Fn(form)) =
                    (&self.hir.def(previous).kind, &self.hir.def(def).kind)
                && first.is_static == form.is_static
            {
                self.hir.add_overload(previous, def);
                return;
            }
            self.declare_item(file, def);
            return;
        }
        let scope = match parent {
            None => &mut self.globals,
            Some(parent) => Arc::make_mut(&mut self.namespaces)
                .entry(parent)
                .or_default(),
        };
        let mut previous = None;
        if namespaces != Namespaces::Values {
            previous = previous.or(scope.types.get(name).copied());
        }
        if namespaces != Namespaces::Types {
            previous = previous.or(scope.values.get(name).copied());
        }
        if let Some(previous) = previous {
            // Declaration files may give a function several forms (Q65).
            if let (DefKind::Fn(first), DefKind::Fn(form)) =
                (&self.hir.def(previous).kind, &self.hir.def(def).kind)
                && first.is_static == form.is_static
            {
                self.hir.add_overload(previous, def);
                return;
            }
            let first = self.hir.def(previous).span;
            self.duplicate(name, span, first, "declaration");
            return;
        }
        if namespaces != Namespaces::Values {
            scope.types.insert(name.to_owned(), def);
        }
        if namespaces != Namespaces::Types {
            scope.values.insert(name.to_owned(), def);
        }
    }

    /// The namespace already declared as `name` in the scope `parent` declares into.
    fn namespace_named(&self, name: &str, parent: Option<DefId>) -> Option<DefId> {
        let found = match (parent, self.decl_module) {
            (None, Some(file)) => self.file_items.get(&file)?.get(name),
            (None, None) => self.globals.types.get(name),
            (Some(parent), _) => self.namespaces.get(&parent)?.types.get(name),
        };
        found
            .copied()
            .filter(|&def| matches!(self.hir.def(def).kind, DefKind::Namespace(_)))
    }

    /// Makes a top-level namespace `@global`: its members are reachable without its name.
    fn mark_global(&mut self, namespace: DefId) {
        if self.decl_module.is_some() {
            let span = self.hir.def(namespace).span;
            self.error(
                Diagnostic::error(
                    MODULE_ATTRIBUTE,
                    span,
                    "`@global` is only for the built-in declaration files",
                )
                .with_label(span, "this file is a module")
                .with_help("import the namespace where it's used instead"),
            );
            return;
        }
        if let DefKind::Namespace(ns) = &mut self.hir.def_mut(namespace).kind {
            ns.global = true;
        }
        if !self.global_namespaces.contains(&namespace) {
            self.global_namespaces.push(namespace);
        }
    }

    // ---- source files ---------------------------------------------------------------------

    pub(super) fn collect_source(&mut self, file: FileId, role: FileRole, root: &ast::SourceFile) {
        self.file_items.entry(file).or_default();
        let mut items = Vec::new();
        for item in root.items() {
            if let Some(def) = self.collect_item(file, item) {
                items.push(def);
            }
        }

        let stmts: Vec<ast::Stmt> = root.stmts().collect();
        let lets: FxHashSet<String> = stmts
            .iter()
            .filter_map(|stmt| match stmt {
                ast::Stmt::LetStmt(l) => l.name().map(|n| n.text()),
                _ => None,
            })
            .collect();
        self.script_lets.insert(file, lets);
        if !role.is_script()
            && let Some(first) = stmts.first()
        {
            let span = node_span(file, first.syntax());
            let mut diagnostic = Diagnostic::error(
                STATEMENT_IN_MODULE,
                span,
                "statements aren't allowed at the top of a module",
            )
            .with_label(span, "a module holds only declarations")
            .with_help(
                "move the code into a function, or make the file a script by naming it \
                 `*.server.mc` or `*.client.mc`",
            );
            match stmts.len() - 1 {
                0 => {}
                1 => diagnostic = diagnostic.with_note("1 more statement follows"),
                more => diagnostic = diagnostic.with_note(format!("{more} more statements follow")),
            }
            self.error(diagnostic);
        }
        if !stmts.is_empty() {
            self.pending.push(Pending::Script { file, stmts });
        }

        self.hir.add_file(FileHir {
            file,
            role,
            items,
            script: None,
            script_consts: Vec::new(),
            module: None,
            location: None,
            imports: Vec::new(),
            support: false,
        });
    }

    /// An interface, in a `.mc` file or a declaration file, with its method signatures.
    fn collect_interface(
        &mut self,
        file: FileId,
        node: &ast::InterfaceDecl,
        visibility: Visibility,
    ) -> Option<DefId> {
        let (name, span) = name_of(node.name(), file)?;
        self.check_reserved(&name, span);
        let def = self.hir.add_def(Def {
            name,
            span,
            parent: None,
            visibility,
            kind: DefKind::Interface(InterfaceDef {
                supers: Vec::new(),
                methods: Vec::new(),
            }),
        });
        let mut methods = Vec::new();
        for method in node.methods() {
            if let Some(m) = self.user_fn(file, &method, Some(def)) {
                methods.push(m);
                self.pending.push(Pending::Fn {
                    def: m,
                    node: method,
                    file,
                    context: FnContext::Interface,
                });
            }
        }
        if let DefKind::Interface(interface) = &mut self.hir.def_mut(def).kind {
            interface.methods = methods;
        }
        self.pending.push(Pending::Interface {
            def,
            node: node.clone(),
            file,
        });
        Some(def)
    }

    fn collect_item(&mut self, file: FileId, item: ast::Item) -> Option<DefId> {
        let def = match &item {
            ast::Item::FnDecl(node) => {
                let def = self.user_fn(file, node, None)?;
                self.pending.push(Pending::Fn {
                    def,
                    node: node.clone(),
                    file,
                    context: FnContext::TopLevel,
                });
                def
            }
            ast::Item::ClassDecl(node) => self.collect_class(file, node)?,
            ast::Item::InterfaceDecl(node) => {
                self.collect_interface(file, node, visibility(node.has(SyntaxKind::PubKw)))?
            }
            ast::Item::ImplBlock(node) => {
                let target_span = node.target().map_or_else(
                    || node_span(file, node.syntax()),
                    |t| node_span(file, t.syntax()),
                );
                let def = self.hir.add_def(Def {
                    name: String::new(),
                    span: target_span,
                    parent: None,
                    visibility: Visibility::Private,
                    kind: DefKind::Impl(ImplDef {
                        contract: None,
                        target: None,
                        target_span,
                        methods: Vec::new(),
                        generated: false,
                    }),
                });
                // The header goes first: the methods' signatures need its target.
                self.pending.push(Pending::Impl {
                    def,
                    node: node.clone(),
                    file,
                });
                let mut methods = Vec::new();
                for method in node.methods() {
                    if let Some(m) = self.user_fn(file, &method, Some(def)) {
                        methods.push(m);
                        self.pending.push(Pending::Fn {
                            def: m,
                            node: method,
                            file,
                            context: FnContext::Impl,
                        });
                    }
                }
                if let DefKind::Impl(imp) = &mut self.hir.def_mut(def).kind {
                    imp.methods = methods;
                }
                // Impl blocks have no name to declare.
                return Some(def);
            }
        };
        self.declare_item(file, def);
        Some(def)
    }

    /// Creates the definition of a user function or method; its signature comes later.
    fn user_fn(
        &mut self,
        file: FileId,
        node: &ast::FnDecl,
        parent: Option<DefId>,
    ) -> Option<DefId> {
        let (name, span) = name_of(node.name(), file)?;
        self.check_reserved(&name, span);
        let modifier = if node.has(SyntaxKind::AbstractKw) {
            MethodModifier::Abstract
        } else if node.has(SyntaxKind::OpenKw) {
            MethodModifier::Open
        } else if node.has(SyntaxKind::FinalKw) {
            MethodModifier::Final
        } else {
            MethodModifier::None
        };
        let def = self.hir.add_def(Def {
            name,
            span,
            parent,
            visibility: visibility(node.has(SyntaxKind::PubKw)),
            kind: DefKind::Fn(FnDef {
                origin: Origin::User,
                type_params: Vec::new(),
                self_param: None,
                params: Vec::new(),
                ret: None,
                yields: node.has(SyntaxKind::YieldsKw),
                modifier,
                is_static: false,
                attrs: Vec::new(),
                body: None,
            }),
        });
        // The parser rejected these (E0119); declaring them keeps their uses from cascading.
        let type_params = self.collect_type_params(file, node.type_params(), def);
        if let DefKind::Fn(f) = &mut self.hir.def_mut(def).kind {
            f.type_params = type_params;
        }
        Some(def)
    }

    fn collect_class(&mut self, file: FileId, node: &ast::ClassDecl) -> Option<DefId> {
        let (name, span) = name_of(node.name(), file)?;
        self.check_reserved(&name, span);
        let modifier = if node.has(SyntaxKind::SealedKw) {
            ClassModifier::Sealed
        } else if node.has(SyntaxKind::AbstractKw) {
            ClassModifier::Abstract
        } else if node.has(SyntaxKind::OpenKw) {
            ClassModifier::Open
        } else {
            ClassModifier::Final
        };
        let class = self.hir.add_def(Def {
            name,
            span,
            parent: None,
            visibility: visibility(node.has(SyntaxKind::PubKw)),
            kind: DefKind::Class(ClassDef {
                origin: Origin::User,
                modifier,
                scoped: node.has(SyntaxKind::ScopedKw),
                type_params: Vec::new(),
                superclass: None,
                base: None,
                ctor_params: Vec::new(),
                fields: Vec::new(),
                members: Vec::new(),
                impls: Vec::new(),
                ctor: None,
                attrs: Vec::new(),
            }),
        });
        // Rejected by the parser (E0119), as for functions.
        let type_params = self.collect_type_params(file, node.type_params(), class);
        if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
            c.type_params = type_params;
        }

        // Fields: `let` constructor parameters, then field declarations. Their types come later.
        let mut fields = Vec::new();
        let mut field_names: Vec<(String, Span)> = Vec::new();
        let ctor_fields = node
            .ctor_params()
            .filter(|p| p.has(SyntaxKind::LetKw))
            .map(|p| (p.name(), p.has(SyntaxKind::PubKw), p.has(SyntaxKind::MutKw)));
        let declared_fields = node.body().into_iter().flat_map(|body| {
            body.fields()
                .map(|f| (f.name(), f.has(SyntaxKind::PubKw), f.has(SyntaxKind::MutKw)))
                .collect::<Vec<_>>()
        });
        for (name, is_pub, mutable) in ctor_fields.chain(declared_fields) {
            let Some((name, span)) = name_of(name, file) else {
                continue;
            };
            self.check_reserved(&name, span);
            if let Some((_, first)) = field_names.iter().find(|(n, _)| *n == name) {
                let first = *first;
                self.duplicate(&name, span, first, "field");
                continue;
            }
            field_names.push((name.clone(), span));
            fields.push(self.hir.add_def(Def {
                name,
                span,
                parent: Some(class),
                visibility: visibility(is_pub),
                kind: DefKind::Field(FieldDef {
                    ty: TypeRef::Error { span },
                    mutable,
                    is_static: false,
                    attrs: Vec::new(),
                }),
            }));
        }
        if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
            c.fields = fields;
        }
        self.pending.push(Pending::Class {
            def: class,
            node: node.clone(),
            file,
        });
        Some(class)
    }

    /// Adds a user item to its file's scope, reporting duplicates (Q43) and clashes with
    /// declaration-file names (Q42).
    fn declare_item(&mut self, file: FileId, def: DefId) {
        let name = self.hir.def(def).name.clone();
        let span = self.hir.def(def).span;
        if let Some(&previous) = self
            .file_items
            .get(&file)
            .and_then(|items| items.get(&name))
        {
            let first = self.hir.def(previous).span;
            self.duplicate(&name, span, first, "item");
            return;
        }
        let builtin = self
            .globals
            .types
            .get(&name)
            .or_else(|| self.globals.values.get(&name))
            .copied();
        if let Some(builtin) = builtin {
            let kind = self.hir.def(builtin).kind.describe();
            let origin = self.origin_of(builtin);
            self.error(
                Diagnostic::error(
                    SHADOWS_BUILTIN,
                    span,
                    format!("`{name}` is already a {kind} from {origin}"),
                )
                .with_label(span, "this name is taken")
                .with_help("choose another name"),
            );
        }
        self.file_items.entry(file).or_default().insert(name, def);
    }

    /// Reports a name declared twice in one scope.
    pub(super) fn duplicate(&mut self, name: &str, span: Span, first: Span, what: &str) {
        self.error(
            Diagnostic::error(
                DUPLICATE_DEFINITION,
                span,
                format!("the {what} `{name}` is defined more than once"),
            )
            .with_label(first, "first defined here")
            .with_label(span, "defined again here"),
        );
    }
}

fn visibility(is_pub: bool) -> Visibility {
    if is_pub {
        Visibility::Public
    } else {
        Visibility::Private
    }
}

fn is_class(hir: &crate::hir::Hir, def: Option<DefId>) -> bool {
    def.is_some_and(|def| matches!(hir.def(def).kind, DefKind::Class(_)))
}

/// Whether a namespace is marked `@global`.
fn is_global(ns: &ast::ExternNamespace) -> bool {
    ns.attrs()
        .any(|attr| attr.name().is_some_and(|name| name.text() == "global"))
}
