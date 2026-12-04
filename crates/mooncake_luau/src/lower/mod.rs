//! Lowering checked HIR to the Luau syntax tree (DESIGN.md §4).
//!
//! Every decision that needs types was made by the checker and recorded in the [`Typeck`], so
//! lowering only follows it. A construct from a later milestone stops lowering with
//! [`Unsupported`].

mod builtin;
mod classes;
mod engine;
mod expr;
mod lambda;
mod lifetimes;
mod modules;
mod nullable;
mod objects;
mod result;
mod stmt;
mod type_test;

use mooncake_sema::hir::{
    AttrArg, Body, BodyId, BodyRoot, DefId, DefKind, ExprKind, FileRole, Hir, Literal, LocalId,
    Origin, Res, StmtId, Visibility,
};
use mooncake_sema::ty::{TyCtx, TyId, TyKind};
use mooncake_sema::{BodyTypes, Typeck};
use mooncake_span::{FileId, SourceDb, Span};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::Unsupported;
use crate::ast::{Expr, ExprKind as LuauExpr, Function, Stmt, StmtKind, Type};
use crate::names::{Fresh, Names};
use classes::{base_first, class_bodies};

type Result<T> = std::result::Result<T, Unsupported>;

/// Lowers the items and script of one file to top-level Luau statements, and lists the files
/// they require.
pub(crate) fn lower_file(
    db: &SourceDb,
    hir: &Hir,
    typeck: &Typeck,
    file: FileId,
) -> Result<(Vec<Stmt>, Vec<FileId>)> {
    let Some(entry) = hir.files().iter().find(|f| f.file == file) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut functions = Vec::new();
    let mut classes = Vec::new();
    let mut types = Vec::new();
    for &item in &entry.items {
        let def = hir.def(item);
        match &def.kind {
            DefKind::Fn(f) => match f.body {
                Some(body) => functions.push((item, body)),
                None => return Err(Unsupported::new(def.span, "functions without a body")),
            },
            DefKind::Class(_) => {
                classes.push(item);
                types.push(item);
            }
            DefKind::Interface(_) => types.push(item),
            // Impl blocks are lowered with the class they target.
            DefKind::Impl(_) => {}
            _ => return Err(Unsupported::new(def.span, "this declaration")),
        }
    }

    // Every name declared in the file, members and locals included, so renames can't collide.
    let mut user_names: Vec<&str> = hir
        .new_defs()
        .filter(|(_, def)| def.span.file() == file)
        .map(|(_, def)| def.name.as_str())
        .collect();
    let ctor_bodies = classes.iter().flat_map(|&class| class_bodies(hir, class));
    for body in functions
        .iter()
        .map(|&(_, body)| body)
        .chain(entry.script)
        .chain(ctor_bodies)
    {
        let body = hir.body(body);
        user_names.extend(body.locals().map(|(_, local)| local.name.as_str()));
    }
    // Imported names are names of the file too.
    user_names.extend(entry.imports.iter().map(|import| import.name.as_str()));
    // The engine's global names, the members of the declaration files' `@global` namespaces,
    // which user names may shadow (Q64).
    let engine: FxHashSet<&str> = hir
        .files()
        .iter()
        .filter(|f| f.role == FileRole::Declaration)
        .flat_map(|f| &f.items)
        .filter_map(|&item| match &hir.def(item).kind {
            DefKind::Namespace(ns) if ns.global => Some(&ns.members),
            _ => None,
        })
        .flatten()
        .map(|&member| hir.def(member).name.as_str())
        .collect();
    let mut names = Names::new(user_names, &engine);
    let module_locals = modules::module_locals(hir, file, &mut names, &engine);
    let imported = entry
        .imports
        .iter()
        .map(|import| (import.def, import.name.clone()))
        .collect();
    let lowerer = FileLowerer {
        db,
        hir,
        typeck,
        names,
        services: RefCell::default(),
        file,
        module_locals,
        imported,
        required: RefCell::default(),
        aliases: RefCell::default(),
        uses_destroyable: Cell::new(false),
    };

    // A function called by one declared before it is forward-declared, so the earlier one
    // refers to the local rather than to an unknown global.
    let position: FxHashMap<DefId, usize> = functions
        .iter()
        .enumerate()
        .map(|(index, &(def, _))| (def, index))
        .collect();
    let mut forward: FxHashSet<DefId> = FxHashSet::default();
    for (index, &(_, body)) in functions.iter().enumerate() {
        for (_, expr) in hir.body(body).exprs() {
            if let ExprKind::Path {
                res: Res::Def(callee),
                ..
            } = expr.kind
                && position.get(&callee).is_some_and(|&at| at > index)
            {
                forward.insert(callee);
            }
        }
    }

    // Types first, then the class tables, so every function can refer to any class.
    let mut out = Vec::new();
    for &def in &types {
        out.push(lowerer.type_alias(def)?);
    }
    for &class in &classes {
        out.extend(lowerer.class_table(class));
    }
    // The script's constant `let`s that the items read (Q63) are defined before the items.
    // They're constants, so that doesn't change what they hold.
    let read: FxHashSet<LocalId> = functions
        .iter()
        .map(|&(_, body)| body)
        .chain(classes.iter().flat_map(|&class| class_bodies(hir, class)))
        .flat_map(|body| hir.body(body).exprs())
        .filter_map(|(_, expr)| match expr.kind {
            ExprKind::Path {
                res: Res::ScriptConst { local, .. },
                ..
            } => Some(local),
            _ => None,
        })
        .collect();
    let mut hoisted: Vec<StmtId> = Vec::new();
    if let Some(script) = entry.script {
        let body = hir.body(script);
        hoisted = entry
            .script_consts
            .iter()
            .copied()
            .filter(|&stmt| {
                matches!(body.stmt(stmt).kind, mooncake_sema::hir::StmtKind::Let { local, .. } if read.contains(&local))
            })
            .collect();
        if let Some(&first) = hoisted.first() {
            let types = lowerer.types(script, body.stmt(first).span)?;
            let mut cx = BodyLowerer::new(&lowerer, body, types);
            let mut block = Block::default();
            for &stmt in &hoisted {
                cx.stmt(stmt, &mut block)?;
            }
            out.extend(block.stmts);
        }
    }
    let hoisted: FxHashSet<StmtId> = hoisted.into_iter().collect();
    for &(def, _) in &functions {
        if forward.contains(&def) {
            let Signature { params, ret } = lowerer.signature(def)?;
            out.push(Stmt::new(
                StmtKind::Local {
                    name: lowerer.names.luau(&hir.def(def).name).to_owned(),
                    ty: Some(Type::Function {
                        params,
                        ret: ret.map(Box::new),
                    }),
                    value: None,
                },
                None,
            ));
        }
    }
    for &(def, body) in &functions {
        let name = lowerer.names.luau(&hir.def(def).name).to_owned();
        let function = lowerer.function(def, body, name, None)?;
        let kind = if forward.contains(&def) {
            StmtKind::Function(function)
        } else {
            StmtKind::LocalFunction(function)
        };
        out.push(Stmt::new(kind, Some(hir.def(def).span)));
    }
    // Base classes first: a class copies its inherited methods from its ancestors' tables.
    for class in base_first(hir, &classes) {
        out.extend(lowerer.class_definitions(class)?);
    }
    // Items only see the script's constants (Q63), defined above them, so the rest of the script
    // runs after every function is defined.
    if let Some(script) = entry.script {
        let body = hir.body(script);
        if let BodyRoot::Block(root) = body.root {
            let types = lowerer.types(script, body.expr(root).span)?;
            let mut cx = BodyLowerer::new(&lowerer, body, types);
            cx.hoisted = hoisted;
            let mut block = Block::default();
            cx.block_into(root, &Dest::Discard, &mut block)?;
            out.extend(block.stmts);
        }
    }
    // The modules the file uses, required once at its top (§4.9), after the services some of
    // them start at (§4.8).
    if lowerer.uses_destroyable.get() {
        out.insert(0, destroyable_alias());
    }
    let header = lowerer.module_header()?;
    out.splice(0..0, header);
    let services: Vec<Stmt> = lowerer
        .services
        .borrow()
        .iter()
        .map(|name| lowerer.service_local(name))
        .collect();
    out.splice(0..0, services);
    if entry.role == FileRole::Module {
        let exports = functions
            .iter()
            .map(|&(def, _)| def)
            .chain(classes.iter().copied())
            .filter(|&def| hir.def(def).visibility == Visibility::Public)
            .map(|def| {
                let name = &hir.def(def).name;
                (name.clone(), Expr::name(lowerer.names.luau(name)))
            })
            .collect();
        out.push(Stmt::new(
            StmtKind::Return(vec![Expr::new(LuauExpr::Record(exports), None)]),
            None,
        ));
    }
    let requires = lowerer.required.borrow().iter().copied().collect();
    Ok((out, requires))
}

/// Lowering state shared by every body of one file.
pub(crate) struct FileLowerer<'a> {
    /// The sources, for messages that quote them.
    pub(crate) db: &'a SourceDb,
    pub(crate) hir: &'a Hir,
    pub(crate) typeck: &'a Typeck,
    pub(crate) names: Names,
    /// The services the file uses, by name.
    pub(crate) services: RefCell<BTreeSet<String>>,
    /// The file being lowered.
    pub(crate) file: FileId,
    /// The local each module the file can reach is required into, unless it imports the module
    /// whole, which uses the import's name.
    module_locals: FxHashMap<FileId, String>,
    /// The definitions the file imports, with the names it imports them as.
    imported: FxHashMap<DefId, String>,
    /// The modules the output refers to.
    required: RefCell<BTreeSet<FileId>>,
    /// The imported values the output refers to by their import's name.
    aliases: RefCell<BTreeSet<(String, DefId)>>,
    /// Whether the output names the prelude's `Destroyable` type.
    uses_destroyable: Cell<bool>,
}

impl<'a> FileLowerer<'a> {
    fn types(&self, body: BodyId, span: Span) -> Result<&'a BodyTypes> {
        self.typeck
            .body(body)
            .ok_or_else(|| Unsupported::new(span, "unchecked code"))
    }

    /// The Luau parameters and result of a user function.
    fn signature(&self, def: DefId) -> Result<Signature> {
        let span = self.hir.def(def).span;
        let (DefKind::Fn(f), Some(sig)) = (&self.hir.def(def).kind, self.typeck.sig(def)) else {
            return Err(Unsupported::new(span, "this function"));
        };
        let params = f
            .params
            .iter()
            .zip(&sig.params)
            .map(|(param, &ty)| {
                let name = self.names.luau(&param.name).to_owned();
                Ok((name, self.luau_type(ty, param.span)?))
            })
            .collect::<Result<_>>()?;
        let ret = if sig.ret == self.typeck.tcx.unit {
            None
        } else {
            Some(self.luau_type(sig.ret, span)?)
        };
        Ok(Signature { params, ret })
    }

    /// A function or method. A method gets `self` as its first parameter, typed `self_ty`.
    fn function(
        &self,
        def: DefId,
        body_id: BodyId,
        name: String,
        self_ty: Option<Type>,
    ) -> Result<Function> {
        let Signature { mut params, ret } = self.signature(def)?;
        if let Some(self_ty) = self_ty {
            params.insert(0, ("self".to_owned(), self_ty));
        }
        let body = self.hir.body(body_id);
        let types = self.types(body_id, self.hir.def(def).span)?;
        let mut cx = BodyLowerer::new(self, body, types);
        if let Some(sig) = self.typeck.sig(def) {
            cx.ret_arity = cx.arity(sig.ret);
        }
        let mut block = Block::default();
        let dest = if ret.is_some() {
            Dest::Return
        } else {
            Dest::Discard
        };
        if let BodyRoot::Block(root) = body.root {
            cx.block_into(root, &dest, &mut block)?;
        }
        Ok(Function {
            name,
            params,
            ret,
            body: block.stmts,
        })
    }

    /// The Luau type of a mooncake type.
    pub(crate) fn luau_type(&self, ty: TyId, span: Span) -> Result<Type> {
        let tcx = &self.typeck.tcx;
        Ok(match tcx.kind(ty) {
            TyKind::Int | TyKind::Number => Type::Named("number"),
            TyKind::String => Type::Named("string"),
            TyKind::Bool => Type::Named("boolean"),
            TyKind::Never => Type::Named("never"),
            TyKind::Nil => Type::Named("nil"),
            TyKind::Unknown => Type::Named("any"),
            TyKind::Nullable(inner) => Type::Optional(Box::new(self.luau_type(*inner, span)?)),
            TyKind::Array(elem) | TyKind::MutArray(elem) => {
                Type::Array(Box::new(self.luau_type(*elem, span)?))
            }
            TyKind::Map(key, value) | TyKind::MutMap(key, value) => Type::Map(
                Box::new(self.luau_type(*key, span)?),
                Box::new(self.luau_type(*value, span)?),
            ),
            TyKind::Adt { def, args } => match &self.hir.def(*def).kind {
                DefKind::Class(c) if c.origin == Origin::User => Type::Ref(self.type_ref(*def)),
                DefKind::Class(_) if self.hir.lang.scope == Some(*def) => self.scope_type(span)?,
                DefKind::Interface(_) => Type::Ref(self.type_ref(*def)),
                DefKind::Class(class) => {
                    // A user declaration file's class is reached through its module.
                    // `@luau_name("RBXScriptSignal")` names the Luau type when it differs.
                    let name = self
                        .foreign(*def, true)
                        .or_else(|| {
                            class
                                .attrs
                                .iter()
                                .find(|attr| attr.name == "luau_name")
                                .and_then(|attr| match attr.args.first() {
                                    Some(AttrArg::Literal(Literal::String(name))) => {
                                        Some(name.clone())
                                    }
                                    _ => None,
                                })
                        })
                        .unwrap_or_else(|| self.hir.path(*def));
                    let args = tcx.flat_args(args);
                    if args.is_empty() {
                        Type::Ref(name)
                    } else {
                        let args = args
                            .into_iter()
                            .map(|arg| self.luau_type(arg, span))
                            .collect::<Result<_>>()?;
                        Type::Generic(name, args)
                    }
                }
                _ => return Err(Unsupported::new(span, "this type")),
            },
            TyKind::Fn { params, ret, .. } => {
                let params = params
                    .iter()
                    .map(|&param| Ok((String::new(), self.luau_type(param, span)?)))
                    .collect::<Result<_>>()?;
                let ret = if *ret == tcx.unit {
                    None
                } else {
                    Some(Box::new(self.luau_type(*ret, span)?))
                };
                Type::Function { params, ret }
            }
            TyKind::Result { ok, err } => Type::Pack(vec![
                Type::Named("boolean"),
                self.result_value_type(*ok, *err, span)?,
            ]),
            TyKind::Param(_) | TyKind::Pack(_) => {
                return Err(Unsupported::new(span, "generic types"));
            }
            TyKind::Unit | TyKind::Error => return Err(Unsupported::new(span, "this type")),
        })
    }
}

/// Where the value of a lowered expression goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dest {
    /// Nowhere: only its effects matter.
    Discard,
    /// `return value`.
    Return,
    /// `name = value`, into a declared local.
    Assign(String),
    /// `ok, value = …`: a `Result` into its two declared locals.
    Pair(String, String),
}

/// Statements being collected for one Luau block. Once a statement that ends the block has
/// been added (`return`, `break`, `continue`, or a call that never returns), the rest is dead
/// code and is dropped, because Luau rejects statements after `return`.
#[derive(Debug, Default)]
pub(crate) struct Block {
    pub(crate) stmts: Vec<Stmt>,
    pub(crate) done: bool,
}

impl Block {
    pub(crate) fn push(&mut self, stmt: Stmt) {
        if !self.done {
            self.done = stmt.is_last();
            self.stmts.push(stmt);
        }
    }

    pub(crate) fn extend(&mut self, other: Block) {
        for stmt in other.stmts {
            self.push(stmt);
        }
        self.done |= other.done;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.stmts.is_empty() && !self.done
    }
}

/// Lowering state for one body.
pub(crate) struct BodyLowerer<'l, 'a> {
    pub(crate) file: &'l FileLowerer<'a>,
    pub(crate) body: &'a Body,
    pub(crate) types: &'a BodyTypes,
    pub(crate) fresh: Fresh<'l>,
    /// Luau names of the body's mutable locals, which can change between two reads.
    pub(crate) mutable: FxHashSet<String>,
    /// `enumerate()` loop positions kept 1-based in Luau because they only index their array:
    /// the position local mapped to the array local.
    pub(crate) one_based: FxHashMap<LocalId, LocalId>,
    /// How many locals of the body have each Luau name.
    pub(crate) declared: FxHashMap<String, usize>,
    /// Parameters that stand for other expressions: a base constructor's parameters while its
    /// field initializers are lowered into a subclass's constructor.
    /// The script's constant `let`s, which are defined above the items instead (Q63).
    pub(crate) hoisted: FxHashSet<StmtId>,
    pub(crate) param_exprs: FxHashMap<LocalId, Expr>,
    /// The two Luau locals each `Result` local is held in: its flag and its value or error.
    pub(crate) result_locals: FxHashMap<LocalId, (String, String)>,
    /// The local holding each `scope { … }` block's scope.
    pub(crate) scope_locals: FxHashMap<StmtId, String>,
    /// The object's scope while a scoped class's constructor runs, before `self` exists;
    /// elsewhere it's `self.__scope`.
    pub(crate) object_scope: Option<Expr>,
    /// How many values a `return` in the function being lowered gives: none, one, or a
    /// `Result`'s two.
    pub(crate) ret_arity: usize,
}

/// The per-body state [`BodyLowerer::enter_body`] replaces.
pub(crate) struct SavedBody<'a> {
    body: &'a Body,
    types: &'a BodyTypes,
    mutable: FxHashSet<String>,
    declared: FxHashMap<String, usize>,
    param_exprs: FxHashMap<LocalId, Expr>,
    result_locals: FxHashMap<LocalId, (String, String)>,
    scope_locals: FxHashMap<StmtId, String>,
}

impl<'l, 'a> BodyLowerer<'l, 'a> {
    fn new(file: &'l FileLowerer<'a>, body: &'a Body, types: &'a BodyTypes) -> Self {
        let mut mutable = FxHashSet::default();
        let mut declared: FxHashMap<String, usize> = FxHashMap::default();
        for (_, local) in body.locals() {
            let name = file.names.luau(&local.name).to_owned();
            if local.mutable {
                mutable.insert(name.clone());
            }
            *declared.entry(name).or_default() += 1;
        }
        Self {
            file,
            body,
            types,
            fresh: file.names.fresh(),
            mutable,
            one_based: FxHashMap::default(),
            declared,
            param_exprs: FxHashMap::default(),
            hoisted: FxHashSet::default(),
            result_locals: FxHashMap::default(),
            scope_locals: FxHashMap::default(),
            object_scope: None,
            ret_arity: 0,
        }
    }

    /// Continues in another body, such as a base class's constructor, sharing the temporaries
    /// of this one. `params` gives the expressions its parameters stand for.
    pub(crate) fn enter_body(
        &mut self,
        body: &'a Body,
        types: &'a BodyTypes,
        params: FxHashMap<LocalId, Expr>,
    ) -> SavedBody<'a> {
        let mut mutable = FxHashSet::default();
        let mut declared: FxHashMap<String, usize> = FxHashMap::default();
        for (_, local) in body.locals() {
            let name = self.file.names.luau(&local.name).to_owned();
            if local.mutable {
                mutable.insert(name.clone());
            }
            *declared.entry(name).or_default() += 1;
        }
        SavedBody {
            body: std::mem::replace(&mut self.body, body),
            types: std::mem::replace(&mut self.types, types),
            mutable: std::mem::replace(&mut self.mutable, mutable),
            declared: std::mem::replace(&mut self.declared, declared),
            param_exprs: std::mem::replace(&mut self.param_exprs, params),
            result_locals: std::mem::take(&mut self.result_locals),
            scope_locals: std::mem::take(&mut self.scope_locals),
        }
    }

    /// Returns to the body [`Self::enter_body`] left.
    pub(crate) fn leave_body(&mut self, saved: SavedBody<'a>) {
        self.body = saved.body;
        self.types = saved.types;
        self.mutable = saved.mutable;
        self.declared = saved.declared;
        self.param_exprs = saved.param_exprs;
        self.result_locals = saved.result_locals;
        self.scope_locals = saved.scope_locals;
    }

    pub(crate) fn local_name(&self, local: LocalId) -> String {
        self.file
            .names
            .luau(&self.body.local(local).name)
            .to_owned()
    }

    pub(crate) fn luau_type(&self, ty: TyId, span: Span) -> Result<Type> {
        self.file.luau_type(ty, span)
    }

    pub(crate) fn tcx(&self) -> &'a TyCtx {
        &self.file.typeck.tcx
    }

    /// How many Luau values a function returning `ty` returns.
    pub(crate) fn arity(&self, ty: TyId) -> usize {
        let tcx = self.tcx();
        if ty == tcx.unit {
            0
        } else if tcx.is_result(ty) {
            2
        } else {
            1
        }
    }
}

/// A user function's Luau parameters and result.
struct Signature {
    params: Vec<(String, Type)>,
    /// `None` for functions that return nothing.
    ret: Option<Type>,
}

/// `type Destroyable = { Destroy: (self: any) -> () }`: the prelude's `Destroyable` (§3.14), which
/// any table with a `Destroy` method satisfies.
fn destroyable_alias() -> Stmt {
    Stmt::new(
        StmtKind::TypeAlias {
            export: false,
            name: "Destroyable".to_owned(),
            ty: Type::Record(vec![(
                "Destroy".to_owned(),
                Type::Function {
                    params: vec![("self".to_owned(), Type::Named("any"))],
                    ret: None,
                },
            )]),
        },
        None,
    )
}
