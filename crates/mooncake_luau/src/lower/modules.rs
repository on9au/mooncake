//! References to other files (DESIGN.md §4.9): each module the output uses is required once at
//! the top, by the instance path of its place in the game, and an imported item used as a value
//! gets a local of its import's name.

use mooncake_sema::hir::{AttrArg, DefId, DefKind, FileHir, Hir, Literal, Location};
use mooncake_span::FileId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{FileLowerer, Result};
use crate::Unsupported;
use crate::ast::{Expr, Stmt, StmtKind};
use crate::names::is_identifier;

/// The modules a file can reach: what it imports, and what those import, transitively, and the
/// compiler's own modules, which a throwing engine call uses without an import.
pub(super) fn reachable_modules(hir: &Hir, file: FileId) -> Vec<FileId> {
    let mut out: Vec<FileId> = hir
        .files()
        .iter()
        .filter(|entry| entry.support && entry.file != file)
        .map(|entry| entry.file)
        .collect();
    let mut index = out.len();
    let mut current = Some(file);
    while let Some(at) = current {
        if let Some(entry) = file_hir(hir, at) {
            for import in &entry.imports {
                if import.module != file && !out.contains(&import.module) {
                    out.push(import.module);
                }
            }
        }
        current = out.get(index).copied();
        index += 1;
    }
    out
}

/// Picks the local each reachable module is required into: its import's name when the file
/// imports it whole, otherwise its last path segment, with `_` added until it's free.
pub(super) fn module_locals(
    hir: &Hir,
    file: FileId,
    names: &mut crate::names::Names,
    engine: &FxHashSet<&str>,
) -> FxHashMap<FileId, String> {
    let whole: FxHashSet<FileId> = file_hir(hir, file)
        .map(|entry| {
            entry
                .imports
                .iter()
                .filter(|import| is_module_def(hir, import.def))
                .map(|import| import.module)
                .collect()
        })
        .unwrap_or_default();
    let mut out = FxHashMap::default();
    for module in reachable_modules(hir, file) {
        if whole.contains(&module) {
            continue;
        }
        let base = file_hir(hir, module)
            .and_then(|entry| entry.module.as_ref()?.last().cloned())
            .filter(|name| is_identifier(name))
            .unwrap_or_else(|| "module".to_owned());
        let mut candidate = base;
        while !names.is_free(&candidate) || engine.contains(candidate.as_str()) {
            candidate.push('_');
        }
        names.reserve(&candidate);
        out.insert(module, candidate);
    }
    out
}

fn file_hir(hir: &Hir, file: FileId) -> Option<&FileHir> {
    hir.files().iter().find(|entry| entry.file == file)
}

/// Whether a definition is the namespace standing for a whole module.
fn is_module_def(hir: &Hir, def: DefId) -> bool {
    matches!(&hir.def(def).kind, DefKind::Namespace(ns) if ns.module.is_some())
}

impl FileLowerer<'_> {
    /// How the output refers to `def` when it belongs to another user file: through its import's
    /// local when it's a value the file imported by name, otherwise through its module's local.
    /// `None` for this file's own definitions and for the built-in declarations.
    pub(crate) fn foreign(&self, def: DefId, as_type: bool) -> Option<String> {
        let hir = self.hir;
        let mut top = def;
        while let Some(parent) = hir.def(top).parent {
            top = parent;
        }
        let home = hir.def(top).span.file();
        if home == self.file {
            return None;
        }
        file_hir(hir, home)?.module.as_ref()?;
        let full = hir.path(def);
        let tail = full
            .strip_prefix(&hir.path(top))
            .and_then(|rest| rest.strip_prefix('.'))
            .unwrap_or("");
        let head = match self.imported.get(&top) {
            Some(name) if !as_type => {
                self.aliases.borrow_mut().insert((name.clone(), top));
                self.required.borrow_mut().insert(home);
                self.names.luau(name).to_owned()
            }
            _ => format!(
                "{}.{}",
                self.module_ref(home),
                member_in_module(hir, top, as_type)
            ),
        };
        Some(if tail.is_empty() {
            head
        } else {
            format!("{head}.{tail}")
        })
    }

    /// The Luau name of a user item as a value: its own name in this file, or its path through
    /// an import or a module.
    pub(crate) fn value_ref(&self, def: DefId) -> String {
        self.foreign(def, false)
            .unwrap_or_else(|| self.names.luau(&self.hir.def(def).name).to_owned())
    }

    /// The Luau name of a user class or interface as a type.
    pub(crate) fn type_ref(&self, def: DefId) -> String {
        // The prelude's `Destroyable` is a type alias each file using it declares (§3.14).
        if self.hir.lang.destroyable == Some(def) {
            self.uses_destroyable.set(true);
            return "Destroyable".to_owned();
        }
        self.foreign(def, true)
            .unwrap_or_else(|| self.names.luau(&self.hir.def(def).name).to_owned())
    }

    /// The local `module` is required into, recording that the output needs it.
    pub(super) fn module_ref(&self, module: FileId) -> String {
        self.required.borrow_mut().insert(module);
        self.module_local(module)
    }

    fn module_local(&self, module: FileId) -> String {
        if let Some(local) = self.module_locals.get(&module) {
            return local.clone();
        }
        // Imported whole: the import's name.
        file_hir(self.hir, self.file)
            .and_then(|entry| {
                entry
                    .imports
                    .iter()
                    .find(|import| import.module == module && is_module_def(self.hir, import.def))
            })
            .map_or_else(
                || "module".to_owned(),
                |import| self.names.luau(&import.name).to_owned(),
            )
    }

    /// The statements at the top of the file that require its modules and bind its imported
    /// values. Requires that start at a service record the service first.
    pub(crate) fn module_header(&self) -> Result<Vec<Stmt>> {
        let aliases = self.aliases.borrow().clone();
        let mut modules: Vec<(String, FileId)> = self
            .required
            .borrow()
            .iter()
            .map(|&module| (self.module_local(module), module))
            .collect();
        modules.sort();
        let mut out = Vec::new();
        for (local, module) in modules {
            out.push(Stmt::new(
                StmtKind::Local {
                    name: local,
                    ty: None,
                    value: Some(Expr::call(
                        Expr::name("require"),
                        vec![self.require_path(module)?],
                    )),
                },
                None,
            ));
        }
        for (name, def) in aliases {
            let module = self.hir.def(def).span.file();
            let value = Expr::field(
                Expr::name(self.module_local(module)),
                &member_in_module(self.hir, def, false),
            );
            out.push(Stmt::new(
                StmtKind::Local {
                    name: self.names.luau(&name).to_owned(),
                    ty: None,
                    value: Some(value),
                },
                None,
            ));
        }
        Ok(out)
    }

    /// The instance `module` is at: relative to `script` when both files are in one tree of the
    /// project, otherwise from its service (§4.9).
    fn require_path(&self, module: FileId) -> Result<Expr> {
        let span = mooncake_span::Span::new(module, 0..0);
        let Some(target) = file_hir(self.hir, module).and_then(|entry| entry.location.clone())
        else {
            return Err(Unsupported::new(span, "a module with no place in the game"));
        };
        let here: Option<Location> = file_hir(self.hir, self.file).and_then(|e| e.location.clone());
        if let Some(here) = here
            && here.tree.is_some()
            && here.tree == target.tree
        {
            let common = here
                .path
                .iter()
                .zip(&target.path)
                .take_while(|(a, b)| a == b)
                .count();
            let mut expr = Expr::name("script");
            for _ in common..here.path.len() {
                expr = Expr::field(expr, "Parent");
            }
            return Ok(target.path[common..]
                .iter()
                .fold(expr, |e, name| child(e, name)));
        }
        let Some((service, rest)) = target.path.split_first() else {
            return Err(Unsupported::new(span, "a module with no place in the game"));
        };
        self.services.borrow_mut().insert(service.clone());
        Ok(rest
            .iter()
            .fold(Expr::name(service.clone()), |e, name| child(e, name)))
    }
}

/// The key a module's returned table holds `def` under: its name, or for a declared class used
/// as a type, the Luau type name `@luau_name` gives.
fn member_in_module(hir: &Hir, def: DefId, as_type: bool) -> String {
    if as_type
        && let DefKind::Class(class) = &hir.def(def).kind
        && let Some(name) = class
            .attrs
            .iter()
            .find(|attr| attr.name == "luau_name")
            .and_then(|attr| match attr.args.first() {
                Some(AttrArg::Literal(Literal::String(name))) => Some(name.clone()),
                _ => None,
            })
    {
        return name;
    }
    hir.def(def).name.clone()
}

/// `parent.name`, or `parent["name"]` when the name isn't an identifier.
fn child(parent: Expr, name: &str) -> Expr {
    if is_identifier(name) {
        Expr::field(parent, name)
    } else {
        Expr::index(parent, Expr::string(name.to_owned()))
    }
}
