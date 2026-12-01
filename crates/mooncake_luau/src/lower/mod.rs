//! Lowering checked HIR to the Luau syntax tree (DESIGN.md §4).
//!
//! Every decision that needs types was made by the checker and recorded in the [`Typeck`], so
//! lowering only follows it. A construct from a later milestone stops lowering with
//! [`Unsupported`].

mod builtin;
mod expr;
mod nullable;
mod stmt;

use mooncake_sema::hir::{
    Body, BodyId, BodyRoot, DefId, DefKind, ExprKind, FileRole, Hir, LocalId, Res, Visibility,
};
use mooncake_sema::ty::{TyCtx, TyId, TyKind};
use mooncake_sema::{BodyTypes, Typeck};
use mooncake_span::{FileId, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Unsupported;
use crate::ast::{Expr, ExprKind as LuauExpr, Function, Stmt, StmtKind, Type};
use crate::names::{Fresh, Names};

type Result<T> = std::result::Result<T, Unsupported>;

/// Lowers the items and script of one file to top-level Luau statements.
pub(crate) fn lower_file(hir: &Hir, typeck: &Typeck, file: FileId) -> Result<Vec<Stmt>> {
    let Some(entry) = hir.files().iter().find(|f| f.file == file) else {
        return Ok(Vec::new());
    };
    let mut functions = Vec::new();
    for &item in &entry.items {
        let def = hir.def(item);
        match &def.kind {
            DefKind::Fn(f) => match f.body {
                Some(body) => functions.push((item, body)),
                None => return Err(Unsupported::new(def.span, "functions without a body")),
            },
            DefKind::Class(_) => return Err(Unsupported::new(def.span, "classes")),
            DefKind::Interface(_) => return Err(Unsupported::new(def.span, "interfaces")),
            DefKind::Impl(_) => return Err(Unsupported::new(def.span, "impl blocks")),
            _ => return Err(Unsupported::new(def.span, "this declaration")),
        }
    }

    let mut user_names: Vec<&str> = entry
        .items
        .iter()
        .map(|&item| hir.def(item).name.as_str())
        .collect();
    for body in functions.iter().map(|&(_, body)| body).chain(entry.script) {
        let body = hir.body(body);
        user_names.extend(body.locals().map(|(_, local)| local.name.as_str()));
    }
    let lowerer = FileLowerer {
        hir,
        typeck,
        names: Names::new(user_names),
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

    let mut out = Vec::new();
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
        let function = lowerer.function(def, body)?;
        let kind = if forward.contains(&def) {
            StmtKind::Function(function)
        } else {
            StmtKind::LocalFunction(function)
        };
        out.push(Stmt::new(kind, Some(hir.def(def).span)));
    }
    // Items can't see a script's locals (Q41), so the script runs after every function is
    // defined.
    if let Some(script) = entry.script {
        let body = hir.body(script);
        if let BodyRoot::Block(root) = body.root {
            let types = lowerer.types(script, body.expr(root).span)?;
            let mut cx = BodyLowerer::new(&lowerer, body, types);
            let mut block = Block::default();
            cx.block_into(root, &Dest::Discard, &mut block)?;
            out.extend(block.stmts);
        }
    }
    if entry.role == FileRole::Module {
        let exports = functions
            .iter()
            .filter(|&&(def, _)| hir.def(def).visibility == Visibility::Public)
            .map(|&(def, _)| {
                let name = &hir.def(def).name;
                (name.clone(), Expr::name(lowerer.names.luau(name)))
            })
            .collect();
        out.push(Stmt::new(
            StmtKind::Return(Some(Expr::new(LuauExpr::Record(exports), None))),
            None,
        ));
    }
    Ok(out)
}

/// Lowering state shared by every body of one file.
pub(crate) struct FileLowerer<'a> {
    pub(crate) hir: &'a Hir,
    pub(crate) typeck: &'a Typeck,
    pub(crate) names: Names,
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

    fn function(&self, def: DefId, body_id: BodyId) -> Result<Function> {
        let Signature { params, ret } = self.signature(def)?;
        let body = self.hir.body(body_id);
        let types = self.types(body_id, self.hir.def(def).span)?;
        let mut cx = BodyLowerer::new(self, body, types);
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
            name: self.names.luau(&self.hir.def(def).name).to_owned(),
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
            TyKind::Adt { .. } | TyKind::Param(_) => {
                return Err(Unsupported::new(span, "classes"));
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
        }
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
}

/// A user function's Luau parameters and result.
struct Signature {
    params: Vec<(String, Type)>,
    /// `None` for functions that return nothing.
    ret: Option<Type>,
}
