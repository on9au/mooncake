//! Imports between files (DESIGN.md §3.13): which file is which module, what each import names,
//! and the rules imports follow.

use mooncake_span::{Diagnostic, FileId, Span};
use mooncake_syntax::ast;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use super::{Resolver, Scope, name_of, token_span};
use crate::check::Context;
use crate::codes::{
    DUPLICATE_DEFINITION, IMPORT_CONTEXT, IMPORT_CYCLE, MISSING_LUAU, MODULE_ATTRIBUTE,
    PRIVATE_ITEM, RESERVED_MODULE, SHADOWS_BUILTIN, UNKNOWN_MODULE, UNPLACED_MODULE,
};
use crate::hir::{
    AttrArg, Def, DefId, DefKind, FileRole, Import, Literal, Location, NamespaceDef, SUPPORT_ROOT,
    Visibility,
};

/// One import between two files, for the cycle check.
struct Edge {
    from: FileId,
    to: FileId,
    span: Span,
}

impl Resolver<'_> {
    /// Registers every module, places user declaration files, binds every import and reports
    /// cycles. Runs after every file's items are collected.
    pub(super) fn resolve_imports(&mut self, files: &[(FileId, FileRole, ast::SourceFile)]) {
        self.register_modules(files);
        let mut edges = Vec::new();
        for (file, _, root) in files {
            for import in root.imports() {
                self.import(*file, &import, &mut edges);
            }
        }
        self.check_cycles(&edges);
    }

    /// Reports a file whose module path or place in the game belongs to the compiler's own
    /// modules (`mooncake.datastore`, and its Luau under the shared tree's `mooncake` folder),
    /// and returns whether it did.
    fn takes_support_place(&mut self, file: FileId, input: &super::FileInput) -> bool {
        let reserved_path = input
            .module
            .as_ref()
            .is_some_and(|path| path.first().is_some_and(|first| first == SUPPORT_ROOT));
        let reserved_place = input.location.as_ref().is_some_and(|here| {
            self.inputs
                .values()
                .filter(|other| other.support)
                .any(|support| {
                    support.location.as_ref().is_some_and(|there| {
                        let folder = &there.path[..there.path.len().saturating_sub(1)];
                        here.path.len() > folder.len() && here.path.starts_with(folder)
                    })
                })
        });
        if !reserved_path && !reserved_place {
            return false;
        }
        let span = Span::new(file, 0..0);
        let what = if reserved_path {
            format!("the module path `{SUPPORT_ROOT}`")
        } else {
            format!("the `{SUPPORT_ROOT}` folder its output would go in")
        };
        self.error(
            Diagnostic::error(
                RESERVED_MODULE,
                span,
                format!("{what} is reserved for the compiler's own modules"),
            )
            .with_label(span, "this file can't be imported")
            .with_help(format!(
                "move the file out of the `{SUPPORT_ROOT}` directory"
            )),
        );
        true
    }

    /// Fills in the module table and each file's module path and location.
    fn register_modules(&mut self, files: &[(FileId, FileRole, ast::SourceFile)]) {
        for (file, role, root) in files {
            let input = self.inputs[file].clone();
            let mut location = input.location.clone();
            if *role == FileRole::Declaration && input.module.is_some() {
                location = self.declaration_location(
                    *file,
                    root,
                    input.location.clone(),
                    input.luau_beside,
                );
            }
            if let Some(hir_file) = self.hir.files_mut().iter_mut().find(|f| f.file == *file) {
                hir_file.module.clone_from(&input.module);
                hir_file.location = location;
                hir_file.support = input.support;
            }
            if !input.support && self.takes_support_place(*file, &input) {
                continue;
            }
            let Some(path) = input.module else {
                continue;
            };
            if role.is_script() || !path.iter().all(|segment| is_identifier(segment)) {
                continue;
            }
            if let Some(&first) = self.modules.get(&path) {
                let name = path.join(".");
                let span = Span::new(*file, 0..0);
                self.error(
                    Diagnostic::error(
                        DUPLICATE_DEFINITION,
                        span,
                        format!(
                            "`{}` and `{}` are both the module `{name}`",
                            self.db.name(first),
                            self.db.name(*file)
                        ),
                    )
                    .with_label(span, "this file can't be imported")
                    .with_help("rename one of them"),
                );
                continue;
            }
            self.modules.insert(path, *file);
        }
    }

    /// Where a user declaration file's module is: the `@require`d place, or the `.luau` file
    /// beside it. Reports a file with neither (E0230) and misplaced attributes (E0233).
    fn declaration_location(
        &mut self,
        file: FileId,
        root: &ast::SourceFile,
        beside: Option<Location>,
        luau_beside: bool,
    ) -> Option<Location> {
        for node in root.externs() {
            let attrs = match &node {
                ast::Extern::ExternClass(n) => n.attrs().collect::<Vec<_>>(),
                ast::Extern::ExternFn(n) => n.attrs().collect(),
                ast::Extern::ExternLet(n) => n.attrs().collect(),
                ast::Extern::ExternNamespace(n) => n.attrs().collect(),
                ast::Extern::ExternConstructor(_) | ast::Extern::ExternOperator(_) => Vec::new(),
            };
            for attr in self.lower_attrs(attrs.into_iter(), file) {
                if attr.name == "require" {
                    self.error(
                        Diagnostic::error(
                            MODULE_ATTRIBUTE,
                            attr.span,
                            "`@require` belongs at the top of the file",
                        )
                        .with_label(attr.span, "it names the whole file's module")
                        .with_help("move it above the first declaration"),
                    );
                }
            }
        }
        let mut required = None;
        for attr in self.lower_attrs(root.file_attrs(), file) {
            let path = match attr.args.as_slice() {
                [AttrArg::Literal(Literal::String(text))] => Some(text.clone()),
                _ => None,
            };
            let segments: Option<Vec<String>> = path.and_then(|text| {
                let segments: Vec<String> = text.split('.').map(str::to_owned).collect();
                segments.iter().all(|s| !s.is_empty()).then_some(segments)
            });
            match segments {
                Some(_) if required.is_some() => self.error(
                    Diagnostic::error(
                        MODULE_ATTRIBUTE,
                        attr.span,
                        "the file has more than one `@require`",
                    )
                    .with_label(attr.span, "remove this one"),
                ),
                Some(path) => required = Some(Location { path, tree: None }),
                None => self.error(
                    Diagnostic::error(
                        MODULE_ATTRIBUTE,
                        attr.span,
                        "`@require` takes the module's place in the game as one string",
                    )
                    .with_label(
                        attr.span,
                        "expected a path such as \"ReplicatedStorage.Packages.Promise\"",
                    ),
                ),
            }
        }
        if required.is_some() {
            return required;
        }
        if !luau_beside {
            let name = self.db.name(file).to_owned();
            let luau = name.strip_suffix(".d.mc").unwrap_or(&name);
            let span = Span::new(file, 0..0);
            self.error(
                Diagnostic::error(
                    MISSING_LUAU,
                    span,
                    format!("`{name}` describes no Luau module"),
                )
                .with_label(span, format!("there's no `{luau}.luau` beside it"))
                .with_help(
                    "add the Luau file, or name the module's place in the game at the top: \
                     `@require(\"ReplicatedStorage.Packages.Name\")`",
                ),
            );
        }
        beside
    }

    // ---- imports --------------------------------------------------------------------------

    fn import(&mut self, file: FileId, node: &ast::Import, edges: &mut Vec<Edge>) {
        let Some(path) = node.path() else {
            return;
        };
        let segments: Vec<(String, Span)> = path
            .segments()
            .map(|token| (token.text().to_owned(), token_span(file, &token)))
            .collect();
        let Some((last, last_span)) = segments.last().cloned() else {
            return;
        };
        let names: Vec<String> = segments.iter().map(|(name, _)| name.clone()).collect();
        let path_span = join(segments[0].1, last_span);

        if let Some(list) = node.list() {
            let Some(module) = self.find_module(file, &names, path_span) else {
                for name in list.names() {
                    self.fail_import(file, name.text());
                }
                return;
            };
            self.check_edge(file, module, path_span, edges);
            for name in list.names() {
                if let Some((name, span)) = name_of(Some(name), file) {
                    self.import_item(file, module, &name, span);
                }
            }
        } else if let Some(&module) = self.modules.get(&names) {
            self.check_edge(file, module, path_span, edges);
            let def = self.module_def(module, &names);
            self.bind(file, &last, def, last_span, module);
        } else if let [prefix @ .., _] = names.as_slice()
            && let Some(&module) = self.modules.get(prefix)
        {
            let prefix_span = join(segments[0].1, segments[segments.len() - 2].1);
            self.check_edge(file, module, prefix_span, edges);
            self.import_item(file, module, &last, last_span);
        } else {
            self.find_module(file, &names, path_span);
            self.fail_import(file, last);
        }
    }

    /// Remembers a name an import failed to bind, so its uses aren't reported as unknown.
    fn fail_import(&mut self, file: FileId, name: String) {
        self.failed_imports.entry(file).or_default().insert(name);
    }

    /// Whether `name` is one that an import of `file` failed to bind.
    pub(super) fn failed_import(&self, file: FileId, name: &str) -> bool {
        self.failed_imports
            .get(&file)
            .is_some_and(|names| names.contains(name))
    }

    /// The module at `path`, reporting an unknown one (E0224).
    fn find_module(&mut self, file: FileId, path: &[String], span: Span) -> Option<FileId> {
        if let Some(&module) = self.modules.get(path) {
            return Some(module);
        }
        let shown = path.join(".");
        let mut diagnostic = Diagnostic::error(
            UNKNOWN_MODULE,
            span,
            format!("cannot find module `{shown}`"),
        )
        .with_label(span, "no module has this path");
        let script = self
            .inputs
            .iter()
            .find(|(_, input)| input.module.as_deref() == Some(path))
            .map(|(&script, _)| script);
        if let Some(script) = script {
            diagnostic = diagnostic.with_note(format!(
                "`{}` is a script, and scripts can't be imported",
                self.db.name(script)
            ));
        } else if self.inputs[&file].module.is_some() {
            diagnostic = diagnostic.with_help(
                "a module's path is its file's path under the source directory, with `.` \
                 between the parts: `src/shared/dice.mc` is `shared.dice`",
            );
        } else {
            diagnostic = diagnostic.with_note("this file isn't part of a project");
        }
        self.error(diagnostic);
        None
    }

    /// Checks the import rules that depend only on the two files: contexts (E0227) and the
    /// module's place in the game (E0231). Records the edge for the cycle check. The import
    /// still binds its names when a rule fails, so their uses aren't reported again.
    fn check_edge(&mut self, file: FileId, module: FileId, span: Span, edges: &mut Vec<Edge>) {
        let from = self.inputs[&file].context;
        let to = self.inputs[&module].context;
        if to != Context::Shared && to != from {
            let shown = self.module_name(module);
            let mut diagnostic = Diagnostic::error(
                IMPORT_CONTEXT,
                span,
                format!(
                    "a {} file can't import the {} module `{shown}`",
                    from.name(),
                    to.name()
                ),
            )
            .with_label(span, format!("`{shown}` runs only on the {}", to.name()));
            diagnostic = if from == Context::Shared {
                diagnostic.with_help(
                    "a shared module runs on both sides, so it can import only shared modules",
                )
            } else {
                diagnostic.with_help(format!(
                    "move what both sides need into a shared module, or the importer to the {}",
                    to.name()
                ))
            };
            self.error(diagnostic);
        }
        let placed = self
            .hir
            .files()
            .iter()
            .find(|f| f.file == module)
            .is_some_and(|f| f.location.is_some());
        if !placed {
            let shown = self.module_name(module);
            self.error(
                Diagnostic::error(
                    UNPLACED_MODULE,
                    span,
                    format!("`{shown}` has no place in the game, so it can't be required"),
                )
                .with_label(span, "imported here")
                .with_help(
                    "map its output directory in `default.project.json`, or move it under a \
                     mapped directory such as `src/shared`",
                ),
            );
        }
        edges.push(Edge {
            from: file,
            to: module,
            span,
        });
    }

    /// Imports the item `name` of `module` into `file`.
    fn import_item(&mut self, file: FileId, module: FileId, name: &str, span: Span) {
        let Some(&def) = self
            .file_items
            .get(&module)
            .and_then(|items| items.get(name))
        else {
            let shown = self.module_name(module);
            self.error(
                Diagnostic::error(
                    UNKNOWN_MODULE,
                    span,
                    format!("module `{shown}` has no item `{name}`"),
                )
                .with_label(span, "not found"),
            );
            return;
        };
        self.check_private(def, span, file);
        self.bind(file, name, def, span, module);
    }

    /// Reports `def`, used at `span` in `file`, if it's private to another file (E0225).
    pub(super) fn check_private(&mut self, def: DefId, span: Span, file: FileId) {
        let item = self.hir.def(def);
        let home = item.span.file();
        if item.visibility != Visibility::Private || home == file {
            return;
        }
        let kind = item.kind.describe();
        let name = item.name.clone();
        let item_span = item.span;
        let module = self.module_name(home);
        self.error(
            Diagnostic::error(
                PRIVATE_ITEM,
                span,
                format!("the {kind} `{name}` is private to `{module}`"),
            )
            .with_label(span, "used from another file")
            .with_label(item_span, "declared without `pub`")
            .with_help("mark it `pub` to use it from other files"),
        );
    }

    /// Adds an imported name to `file`'s item scope, reporting clashes (E0203, E0204).
    fn bind(&mut self, file: FileId, name: &str, def: DefId, span: Span, module: FileId) {
        if let Some(&previous) = self.file_items.get(&file).and_then(|items| items.get(name)) {
            let first = self
                .imported(file, name)
                .unwrap_or_else(|| self.hir.def(previous).span);
            self.duplicate(name, span, first, "name");
            return;
        }
        if let Some(&builtin) = self
            .globals
            .types
            .get(name)
            .or_else(|| self.globals.values.get(name))
        {
            let kind = self.hir.def(builtin).kind.describe();
            let origin = self.origin_of(builtin);
            self.error(
                Diagnostic::error(
                    SHADOWS_BUILTIN,
                    span,
                    format!("`{name}` is already a {kind} from {origin}"),
                )
                .with_label(span, "this name is taken")
                .with_help(format!(
                    "import the module and write `module.{name}` instead"
                )),
            );
            return;
        }
        self.file_items
            .entry(file)
            .or_default()
            .insert(name.to_owned(), def);
        if let Some(hir_file) = self.hir.files_mut().iter_mut().find(|f| f.file == file) {
            hir_file.imports.push(Import {
                name: name.to_owned(),
                span,
                module,
                def,
            });
        }
    }

    /// Where `file` imported `name`, if it did.
    fn imported(&self, file: FileId, name: &str) -> Option<Span> {
        self.hir
            .files()
            .iter()
            .find(|f| f.file == file)?
            .imports
            .iter()
            .find(|import| import.name == name)
            .map(|import| import.span)
    }

    /// The namespace standing for `module` in `import a.b;`, made the first time it's needed.
    /// Its scope holds every item, private ones too, so using one reports E0225 rather than an
    /// unknown name.
    fn module_def(&mut self, module: FileId, path: &[String]) -> DefId {
        if let Some(&def) = self.module_defs.get(&module) {
            return def;
        }
        let items = self.file_items.get(&module).cloned().unwrap_or_default();
        let mut members: Vec<DefId> = items.values().copied().collect();
        members.sort_unstable();
        let def = self.hir.add_def(Def {
            name: path.join("."),
            span: Span::new(module, 0..0),
            parent: None,
            visibility: Visibility::Public,
            kind: DefKind::Namespace(NamespaceDef {
                members,
                module: Some(module),
                global: false,
                attrs: Vec::new(),
            }),
        });
        let scope = Scope {
            values: items.clone(),
            types: items,
        };
        Arc::make_mut(&mut self.namespaces).insert(def, scope);
        self.module_defs.insert(module, def);
        def
    }

    /// A module's path, `shared.dice`, or its file name outside a project.
    fn module_name(&self, module: FileId) -> String {
        match &self
            .inputs
            .get(&module)
            .and_then(|input| input.module.clone())
        {
            Some(path) => path.join("."),
            None => self.db.name(module).to_owned(),
        }
    }

    // ---- cycles ---------------------------------------------------------------------------

    /// Reports every import that closes a cycle (E0226), at each import in the cycle.
    fn check_cycles(&mut self, edges: &[Edge]) {
        let mut graph: FxHashMap<FileId, Vec<FileId>> = FxHashMap::default();
        for edge in edges {
            graph.entry(edge.from).or_default().push(edge.to);
        }
        let mut reported: FxHashSet<(FileId, FileId)> = FxHashSet::default();
        for edge in edges {
            if !reported.insert((edge.from, edge.to)) {
                continue;
            }
            let Some(path) = find_path(&graph, edge.to, edge.from) else {
                continue;
            };
            let message = if edge.from == edge.to {
                format!(
                    "the module `{}` imports itself",
                    self.module_name(edge.from)
                )
            } else {
                let names: Vec<String> = std::iter::once(edge.from)
                    .chain(path)
                    .map(|module| format!("`{}`", self.module_name(module)))
                    .collect();
                let mut message =
                    format!("imports form a cycle: {} imports {}", names[0], names[1]);
                for name in &names[2..] {
                    message.push_str(&format!(", which imports {name}"));
                }
                message
            };
            self.error(
                Diagnostic::error(IMPORT_CYCLE, edge.span, message)
                    .with_label(edge.span, "this import is part of the cycle")
                    .with_help(
                        "Luau can't require modules that require each other; move what they \
                         share into a module of its own",
                    ),
            );
        }
    }
}

/// The modules on a shortest import path from `from` to `to`, both included.
fn find_path(
    graph: &FxHashMap<FileId, Vec<FileId>>,
    from: FileId,
    to: FileId,
) -> Option<Vec<FileId>> {
    let mut previous: FxHashMap<FileId, FileId> = FxHashMap::default();
    let mut queue = std::collections::VecDeque::from([from]);
    let mut seen: FxHashSet<FileId> = FxHashSet::from_iter([from]);
    while let Some(current) = queue.pop_front() {
        if current == to {
            let mut path = vec![to];
            let mut at = to;
            while let Some(&before) = previous.get(&at) {
                path.push(before);
                at = before;
            }
            path.reverse();
            return Some(path);
        }
        for &next in graph.get(&current).into_iter().flatten() {
            if seen.insert(next) {
                previous.insert(next, current);
                queue.push_back(next);
            }
        }
    }
    None
}

/// The span from the start of `first` to the end of `last`, in one file.
fn join(first: Span, last: Span) -> Span {
    Span::new(first.file(), first.start()..last.end())
}

/// Whether a file or directory name can be part of a module path.
fn is_identifier(segment: &str) -> bool {
    let mut chars = segment.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
