//! Name resolution: from syntax trees to the [`Hir`] (DESIGN.md §3.7, M3).
//!
//! It runs in four passes, so every name can refer to any item regardless of order:
//!
//! 1. `collect` creates a definition for every item and member and fills the scopes.
//! 2. `signatures` resolves the types in signatures and the headers of classes, interfaces and impl
//!    blocks.
//! 3. `body` lowers function, constructor and script bodies, resolving every name in them.
//! 4. `classes` checks the class graph: superclasses, cycles and impl blocks.

mod body;
mod classes;
mod collect;
mod modules;
mod signatures;
mod visibility;

use mooncake_span::{Diagnostic, FileId, SourceDb, Span};
use mooncake_syntax::ast::{self, AstNode};
use mooncake_syntax::{Parse, SyntaxNode, SyntaxToken};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::check::Context;
use crate::codes::{INVALID_TYPE_PACK, NOT_A_TYPE, RESERVED_NAME, UNKNOWN_MEMBER, UNKNOWN_TYPE};
use crate::hir::{BodyId, DefId, DefKind, FileRole, Hir, LangItems, LocalId, Location, TypeRef};

/// The resolved program and every problem found while resolving it.
#[derive(Debug)]
pub struct Resolved {
    /// The program.
    pub hir: Hir,
    /// Resolution errors, the declaration files' included, ordered by file and position. Syntax
    /// errors aren't included.
    pub diagnostics: Vec<Diagnostic>,
}

/// Declaration files resolved once, so every source file can be resolved against them without
/// resolving them again.
#[derive(Debug, Clone, Default)]
pub struct ResolvedDeclarations {
    hir: Hir,
    globals: Scope,
    namespaces: Arc<FxHashMap<DefId, Scope>>,
    global_namespaces: Vec<DefId>,
    diagnostics: Vec<Diagnostic>,
}

/// A file to resolve, with what the project knows about it (§3.13, §4.9).
#[derive(Debug, Clone)]
pub struct SourceInput {
    /// The parsed file.
    pub parse: Parse,
    /// The path other files import it by: its directories under the source directory and its
    /// name, such as `["shared", "dice"]`. Scripts have one too, for messages, though they can't
    /// be imported. `None` for a file outside a project.
    pub module: Option<Vec<String>>,
    /// The context `mooncake.toml` maps a module to (§3.10). Scripts take theirs from their name,
    /// and an unmapped module is shared.
    pub context: Option<Context>,
    /// Where the file's Luau ends up in the game, if the project places it.
    pub location: Option<Location>,
    /// For a user declaration file: whether a `.luau` file with its name sits beside it.
    pub luau_beside: bool,
    /// Whether it's one of the compiler's own modules, such as `mooncake.datastore`, whose
    /// module path and place in the game other files may not take.
    pub support: bool,
}

impl SourceInput {
    /// A file outside any project: it can't import or be imported.
    pub fn new(parse: Parse) -> Self {
        Self {
            parse,
            module: None,
            context: None,
            location: None,
            luau_beside: false,
            support: false,
        }
    }
}

/// Resolves declaration files (`.d.mc`), whose names every source file sees.
///
/// # Panics
///
/// Panics if a parse came from a different database.
pub fn resolve_declarations(db: &SourceDb, parses: &[Parse]) -> ResolvedDeclarations {
    let inputs: Vec<SourceInput> = parses.iter().cloned().map(SourceInput::new).collect();
    let mut resolver = Resolver::new(db, ResolvedDeclarations::default());
    resolver.run(&inputs);
    resolver.hir.freeze();
    ResolvedDeclarations {
        hir: resolver.hir,
        globals: resolver.globals,
        namespaces: resolver.namespaces,
        global_namespaces: resolver.global_namespaces,
        diagnostics: resolver.diagnostics,
    }
}

/// Resolves every name in `inputs`, with `declarations` in scope.
///
/// Declaration files without a module path declare names that every file sees. Every other file
/// sees those, its own items and what it imports (§3.13).
///
/// # Panics
///
/// Panics if a parse came from a different database than `declarations`.
pub fn resolve(
    db: &SourceDb,
    declarations: &ResolvedDeclarations,
    inputs: &[SourceInput],
) -> Resolved {
    let mut resolver = Resolver::new(db, declarations.clone());
    resolver.run(inputs);
    let mut diagnostics = resolver.diagnostics;
    diagnostics.sort_by_key(|d| (d.span().file(), d.span().start(), d.span().end()));
    Resolved {
        hir: resolver.hir,
        diagnostics,
    }
}

/// Names visible in one place, in the two namespaces of §3.7.
#[derive(Debug, Clone, Default)]
struct Scope {
    values: FxHashMap<String, DefId>,
    types: FxHashMap<String, DefId>,
}

/// Where a type annotation is written, which decides the names it can see.
#[derive(Debug, Clone)]
enum TypeScope {
    /// A `.mc` file: its items, then the declaration files' names. `owners` are the function or
    /// class being declared, whose type parameters are visible after the parser rejected them,
    /// so they aren't reported again as unknown.
    Source { file: FileId, owners: Vec<DefId> },
    /// A declaration file: type parameters and namespace members of the enclosing definitions
    /// (innermost last), then the declaration files' names.
    Decl(Vec<DefId>),
}

/// Work left for the passes after collection, with the syntax it needs.
#[derive(Debug)]
enum Pending {
    Fn {
        def: DefId,
        node: ast::FnDecl,
        file: FileId,
        context: FnContext,
    },
    Class {
        def: DefId,
        node: ast::ClassDecl,
        file: FileId,
    },
    Interface {
        def: DefId,
        node: ast::InterfaceDecl,
        file: FileId,
    },
    Impl {
        def: DefId,
        node: ast::ImplBlock,
        file: FileId,
    },
    Script {
        file: FileId,
        stmts: Vec<ast::Stmt>,
    },
    Extern {
        def: DefId,
        node: ast::Extern,
        scope: Vec<DefId>,
    },
}

/// Where a user function is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FnContext {
    TopLevel,
    /// In an impl block.
    Impl,
    /// In an interface.
    Interface,
}

struct Resolver<'db> {
    db: &'db SourceDb,
    hir: Hir,
    diagnostics: Vec<Diagnostic>,
    /// The names declaration files declare at their top level.
    globals: Scope,
    /// The members of each namespace.
    namespaces: Arc<FxHashMap<DefId, Scope>>,
    /// The `@global` namespaces, whose members are reachable without their name.
    global_namespaces: Vec<DefId>,
    /// The items of each `.mc` file (one namespace, Q43).
    file_items: FxHashMap<FileId, FxHashMap<String, DefId>>,
    /// The names of each `.mc` file's top-level `let`s, for the hint when an item uses one (Q41).
    script_lets: FxHashMap<FileId, FxHashSet<String>>,
    /// The constant top-level `let`s of each script that its items can read (Q63).
    script_consts: FxHashMap<FileId, FxHashMap<String, (BodyId, LocalId)>>,
    /// What the project knows about each file being resolved.
    inputs: FxHashMap<FileId, FileInput>,
    /// The importable files by module path: modules and user declaration files.
    modules: FxHashMap<Vec<String>, FileId>,
    /// The namespace definition standing for each module that some file imports whole.
    module_defs: FxHashMap<FileId, DefId>,
    /// The names of each file's imports that failed, whose uses aren't reported again.
    failed_imports: FxHashMap<FileId, FxHashSet<String>>,
    /// While a user declaration file is collected: the file, whose top-level declarations go into
    /// its item scope instead of the global one.
    decl_module: Option<FileId>,
    pending: Vec<Pending>,
}

/// What the project knows about one file being resolved.
#[derive(Debug, Clone)]
struct FileInput {
    module: Option<Vec<String>>,
    context: Context,
    location: Option<Location>,
    luau_beside: bool,
    support: bool,
}

impl<'db> Resolver<'db> {
    /// A resolver that continues from already resolved declaration files.
    fn new(db: &'db SourceDb, declarations: ResolvedDeclarations) -> Self {
        Self {
            db,
            hir: declarations.hir,
            diagnostics: declarations.diagnostics,
            globals: declarations.globals,
            namespaces: declarations.namespaces,
            global_namespaces: declarations.global_namespaces,
            file_items: FxHashMap::default(),
            script_lets: FxHashMap::default(),
            script_consts: FxHashMap::default(),
            inputs: FxHashMap::default(),
            modules: FxHashMap::default(),
            module_defs: FxHashMap::default(),
            failed_imports: FxHashMap::default(),
            decl_module: None,
            pending: Vec::new(),
        }
    }

    /// Resolves `parses` on top of what is already resolved. Declaration files are collected
    /// first, so every file sees their names regardless of order. Names already declared can't
    /// see the new ones, so the passes only revisit what `parses` adds.
    fn run(&mut self, inputs: &[SourceInput]) {
        let first_new = self.hir.defs().count();
        let mut files: Vec<(FileId, FileRole, ast::SourceFile)> = Vec::new();
        for input in inputs {
            let file = input.parse.file();
            let role = FileRole::from_file_name(self.db.name(file));
            let context = match role {
                FileRole::ServerScript => Context::Server,
                FileRole::ClientScript => Context::Client,
                FileRole::Module | FileRole::Declaration => {
                    input.context.unwrap_or(Context::Shared)
                }
            };
            self.inputs.insert(
                file,
                FileInput {
                    module: input.module.clone(),
                    context,
                    location: input.location.clone(),
                    luau_beside: input.luau_beside,
                    support: input.support,
                },
            );
            if let Some(root) = ast::SourceFile::cast(input.parse.syntax()) {
                files.push((file, role, root));
            }
        }

        for (file, role, root) in &files {
            if *role == FileRole::Declaration {
                let is_module = self.inputs[file].module.is_some();
                self.decl_module = is_module.then_some(*file);
                self.collect_declarations(*file, root);
                self.decl_module = None;
            }
        }
        self.hir.lang = self.lang_items();
        for (file, role, root) in &files {
            if *role != FileRole::Declaration {
                self.collect_source(*file, *role, root);
            }
        }
        self.resolve_imports(&files);
        self.resolve_signatures();
        self.lower_bodies();
        self.check_classes(first_new);
        self.check_exports(first_new);
    }
}

impl Resolver<'_> {
    fn error(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    fn lang_items(&self) -> LangItems {
        let ty = |name: &str| {
            self.globals
                .types
                .get(name)
                .copied()
                .filter(|&def| matches!(self.hir.def(def).kind, DefKind::Class(_)))
        };
        // An engine class, declared in a `@global` namespace such as `Roblox`.
        let engine = |name: &str| {
            self.global_namespaces
                .iter()
                .find_map(|ns| self.namespaces.get(ns)?.types.get(name).copied())
                .filter(|&def| matches!(self.hir.def(def).kind, DefKind::Class(_)))
        };
        LangItems {
            int: ty("Int"),
            number: ty("Number"),
            string: ty("String"),
            bool: ty("Bool"),
            unit: ty("Unit"),
            never: ty("Never"),
            unknown: ty("Unknown"),
            array: ty("Array"),
            mut_array: ty("MutArray"),
            map: ty("Map"),
            mut_map: ty("MutMap"),
            result: ty("Result"),
            ok: ty("Ok"),
            err: ty("Err"),
            panic: self
                .globals
                .values
                .get("panic")
                .copied()
                .filter(|&def| matches!(self.hir.def(def).kind, DefKind::Fn(_))),
            destroyable: self
                .globals
                .types
                .get("Destroyable")
                .copied()
                .filter(|&def| matches!(self.hir.def(def).kind, DefKind::Interface(_))),
            scope: ty("Scope"),
            connection: engine("Connection"),
            signal: engine("Signal"),
            instance: engine("Instance"),
        }
    }

    /// Reports a user-declared name that starts with `__`, which the compiler reserves (§1).
    fn check_reserved(&mut self, name: &str, span: Span) {
        if name.starts_with("__") {
            self.error(
                Diagnostic::error(
                    RESERVED_NAME,
                    span,
                    format!("`{name}` starts with `__`, which is reserved"),
                )
                .with_label(
                    span,
                    "names starting with `__` are reserved for the compiler",
                )
                .with_help("rename it"),
            );
        }
    }

    /// Describes the declaration file a definition comes from: "the prelude" or "`engine.d.mc`".
    fn origin_of(&self, def: DefId) -> String {
        let name = self.db.name(self.hir.def(def).span.file());
        if name.ends_with("prelude.d.mc") {
            "the prelude".to_owned()
        } else {
            format!("`{name}`")
        }
    }

    // ---- types ----------------------------------------------------------------------------

    /// Resolves a type annotation. Missing pieces become `TypeRef::Error`; the parser has reported
    /// them.
    fn lower_type(&mut self, ty: Option<&ast::Type>, scope: &TypeScope, at: Span) -> TypeRef {
        let Some(ty) = ty else {
            return TypeRef::Error { span: at };
        };
        let file = at.file();
        let span = node_span(file, ty.syntax());
        match ty {
            ast::Type::PathType(path_type) => {
                let Some(def) = path_type
                    .path()
                    .and_then(|path| self.resolve_type_path(&path, scope, file))
                else {
                    return TypeRef::Error { span };
                };
                if let DefKind::TypeParam { pack: true } = self.hir.def(def).kind {
                    let name = self.hir.def(def).name.clone();
                    self.error(
                        Diagnostic::error(
                            INVALID_TYPE_PACK,
                            span,
                            format!("`{name}` is a type pack, not a type"),
                        )
                        .with_label(span, "a pack stands for any number of types")
                        .with_help(format!("spread it into a function type: `fn(..{name})`")),
                    );
                    return TypeRef::Error { span };
                }
                let args = path_type
                    .args()
                    .map(|arg| self.lower_type(Some(&arg), scope, span))
                    .collect();
                TypeRef::Path { def, args, span }
            }
            ast::Type::NullableType(nullable) => TypeRef::Nullable {
                inner: Box::new(self.lower_type(nullable.inner().as_ref(), scope, span)),
                span,
            },
            ast::Type::ParenType(paren) => self.lower_type(paren.inner().as_ref(), scope, span),
            ast::Type::FnType(fn_type) => {
                let count = fn_type.params().count();
                let params = fn_type
                    .params()
                    .enumerate()
                    .map(|(index, param)| match &param {
                        ast::Type::SpreadType(spread) if index + 1 == count => {
                            self.lower_spread(spread, scope, file)
                        }
                        _ => self.lower_type(Some(&param), scope, span),
                    })
                    .collect();
                let ret = fn_type
                    .ret_type()
                    .map(|ret| Box::new(self.lower_type(Some(&ret), scope, span)));
                TypeRef::Fn {
                    params,
                    ret,
                    yields: fn_type.yields(),
                    span,
                }
            }
            ast::Type::SpreadType(_) => {
                self.error(
                    Diagnostic::error(
                        INVALID_TYPE_PACK,
                        span,
                        "a type pack can only be spread as the last parameter of a function type, \
                         or as a function's result",
                    )
                    .with_label(span, "not allowed here"),
                );
                TypeRef::Error { span }
            }
        }
    }

    /// `..T`, where `T` must be a type parameter pack.
    fn lower_spread(
        &mut self,
        spread: &ast::SpreadType,
        scope: &TypeScope,
        file: FileId,
    ) -> TypeRef {
        let span = node_span(file, spread.syntax());
        let Some(def) = spread
            .path()
            .and_then(|path| self.resolve_type_path(&path, scope, file))
        else {
            return TypeRef::Error { span };
        };
        if let DefKind::TypeParam { pack: true } = self.hir.def(def).kind {
            return TypeRef::Spread { def, span };
        }
        let name = match self.hir.def(def).kind {
            DefKind::TypeParam { .. } => self.hir.def(def).name.clone(),
            _ => self.hir.path(def),
        };
        self.error(
            Diagnostic::error(
                INVALID_TYPE_PACK,
                span,
                format!("`{name}` isn't a type pack"),
            )
            .with_label(span, "only a pack declared `<..T>` can be spread"),
        );
        TypeRef::Error { span }
    }

    /// Resolves the path of a type or impl header to a class, interface or type parameter.
    fn resolve_type_path(
        &mut self,
        path: &ast::Path,
        scope: &TypeScope,
        file: FileId,
    ) -> Option<DefId> {
        let segments: Vec<SyntaxToken> = path.segments().collect();
        let (first, rest) = segments.split_first()?;
        let first_span = token_span(file, first);
        let mut def = self.lookup_type_name(first.text(), first_span, scope)?;
        let mut def_span = first_span;
        for segment in rest {
            let span = token_span(file, segment);
            let member = self
                .namespaces
                .get(&def)
                .and_then(|members| members.types.get(segment.text()))
                .copied();
            match member {
                Some(member) => {
                    self.check_private(member, span, file);
                    def = member;
                }
                None => {
                    let owner = self.hir.path(def);
                    let kind = self.hir.def(def).kind.describe();
                    self.error(
                        Diagnostic::error(
                            UNKNOWN_MEMBER,
                            span,
                            format!("{kind} `{owner}` has no type `{}`", segment.text()),
                        )
                        .with_label(span, "not found")
                        .with_label(def_span, format!("this is a {kind}")),
                    );
                    return None;
                }
            }
            def_span = span;
        }
        match &self.hir.def(def).kind {
            DefKind::Class(_) | DefKind::Interface(_) | DefKind::TypeParam { .. } => {}
            kind => {
                let kind = kind.describe();
                let name = self.hir.path(def);
                self.error(
                    Diagnostic::error(
                        NOT_A_TYPE,
                        def_span,
                        format!("`{name}` is a {kind}, not a type"),
                    )
                    .with_label(def_span, "expected a type here"),
                );
                return None;
            }
        }
        Some(def)
    }

    /// Looks up the first segment of a type path.
    fn lookup_type_name(&mut self, name: &str, span: Span, scope: &TypeScope) -> Option<DefId> {
        match scope {
            TypeScope::Source { file, owners } => {
                for &owner in owners.iter().rev() {
                    if let Some(def) = self.type_param_named(owner, name) {
                        return Some(def);
                    }
                }
                if let Some(&def) = self.file_items.get(file).and_then(|items| items.get(name)) {
                    return Some(def);
                }
            }
            TypeScope::Decl(chain) => {
                for &owner in chain.iter().rev() {
                    if let Some(def) = self.type_param_named(owner, name) {
                        return Some(def);
                    }
                    if let Some(&def) = self
                        .namespaces
                        .get(&owner)
                        .and_then(|members| members.types.get(name))
                    {
                        return Some(def);
                    }
                }
                // A user declaration file's own declarations and imports (§3.13).
                if let Some(&def) = self
                    .file_items
                    .get(&span.file())
                    .and_then(|items| items.get(name))
                {
                    return Some(def);
                }
            }
        }
        if let Some(&def) = self.globals.types.get(name) {
            return Some(def);
        }
        if let Some(&def) = self.globals.values.get(name) {
            // A value such as `print`: the kind check in `resolve_type_path` reports it.
            return Some(def);
        }
        if let Some(def) = self.global_member(name, false) {
            return Some(def);
        }
        if self.failed_import(span.file(), name) {
            return None;
        }
        self.error(
            Diagnostic::error(UNKNOWN_TYPE, span, format!("cannot find type `{name}`"))
                .with_label(span, "not found in this scope"),
        );
        None
    }

    /// A member of an `@global` namespace, such as `Part` in `Roblox`, reachable without the
    /// namespace's name: a type first, then a value, or the other way round for `values_first`.
    pub(super) fn global_member(&self, name: &str, values_first: bool) -> Option<DefId> {
        let scopes = || {
            self.global_namespaces
                .iter()
                .filter_map(|ns| self.namespaces.get(ns))
        };
        let types = || scopes().find_map(|scope| scope.types.get(name));
        let values = || scopes().find_map(|scope| scope.values.get(name));
        if values_first {
            values().or_else(types).copied()
        } else {
            types().or_else(values).copied()
        }
    }

    /// The class targeted by the impl block that declares `method`.
    fn impl_target_of(&self, method: DefId) -> Option<DefId> {
        let parent = self.hir.def(method).parent?;
        match &self.hir.def(parent).kind {
            DefKind::Impl(imp) => imp.target,
            _ => None,
        }
    }

    /// The type scope of a user function's signature and body: its class's and its own (rejected)
    /// type parameters are visible.
    fn fn_type_scope(&self, def: DefId, file: FileId) -> TypeScope {
        TypeScope::Source {
            file,
            owners: self.impl_target_of(def).into_iter().chain([def]).collect(),
        }
    }

    /// The type parameter of a class or function called `name`.
    fn type_param_named(&self, owner: DefId, name: &str) -> Option<DefId> {
        let params = match &self.hir.def(owner).kind {
            DefKind::Class(class) => &class.type_params,
            DefKind::Fn(f) => &f.type_params,
            _ => return None,
        };
        params
            .iter()
            .copied()
            .find(|&param| self.hir.def(param).name == name)
    }
}

/// The span of a syntax node, which never includes the trivia around it.
fn node_span(file: FileId, node: &SyntaxNode) -> Span {
    let range = node.text_range();
    Span::new(file, u32::from(range.start())..u32::from(range.end()))
}

fn token_span(file: FileId, token: &SyntaxToken) -> Span {
    let range = token.text_range();
    Span::new(file, u32::from(range.start())..u32::from(range.end()))
}

/// A declared name and its span, or `None` when the parser found no name.
fn name_of(name: Option<ast::Name>, file: FileId) -> Option<(String, Span)> {
    let name = name?;
    let text = name.text();
    if text.is_empty() {
        return None;
    }
    Some((text, node_span(file, name.syntax())))
}
