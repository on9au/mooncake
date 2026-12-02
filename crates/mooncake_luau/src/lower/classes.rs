//! Classes and interfaces (§4.5, §4.6): Luau types, class tables, constructors and methods.
//!
//! A final class with no superclass and no interface impl is a plain table, and every call on it
//! is static. Any other class gets a metatable: its table holds its own methods plus copies of
//! every inherited one, so a dynamic call is one `__index` lookup.
//!
//! `C.new` evaluates the arguments of every superclass call, base-most last, then builds the
//! object in one table constructor with every field in base→derived order, and finally runs each
//! class's `init` blocks, base first, through `X.__init(self, args…)` (two-phase construction,
//! §3.5).

use mooncake_sema::hierarchy::ClassRepr;
use mooncake_sema::hir::{
    BodyId, BodyRoot, ClassDef, ClassModifier, DefId, DefKind, ExprKind, Hir, LocalId, Origin,
    Visibility,
};
use rustc_hash::FxHashMap;

use super::type_test::tag_test;
use super::{Block, BodyLowerer, Dest, FileLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, Function, Stmt, StmtKind, Type};

/// The bodies that belong to a class: its constructor and its methods.
pub(super) fn class_bodies(hir: &Hir, class: DefId) -> Vec<BodyId> {
    let DefKind::Class(c) = &hir.def(class).kind else {
        return Vec::new();
    };
    let methods = c.impls.iter().flat_map(|&imp| match &hir.def(imp).kind {
        DefKind::Impl(block) => block.methods.clone(),
        _ => Vec::new(),
    });
    c.ctor
        .into_iter()
        .chain(methods.filter_map(|method| match &hir.def(method).kind {
            DefKind::Fn(f) => f.body,
            _ => None,
        }))
        .collect()
}

/// The classes with every base before its subclasses, otherwise in source order.
pub(super) fn base_first(hir: &Hir, classes: &[DefId]) -> Vec<DefId> {
    fn visit(hir: &Hir, class: DefId, classes: &[DefId], out: &mut Vec<DefId>) {
        if out.contains(&class) || !classes.contains(&class) {
            return;
        }
        if let DefKind::Class(c) = &hir.def(class).kind
            && let Some(base) = c.base
        {
            visit(hir, base, classes, out);
        }
        out.push(class);
    }
    let mut out = Vec::with_capacity(classes.len());
    for &class in classes {
        visit(hir, class, classes, &mut out);
    }
    out
}

impl<'a> FileLowerer<'a> {
    fn class(&self, class: DefId) -> Result<&'a ClassDef> {
        match &self.hir.def(class).kind {
            DefKind::Class(c) => Ok(c),
            _ => Err(Unsupported::new(self.hir.def(class).span, "this class")),
        }
    }

    fn luau_name(&self, def: DefId) -> String {
        self.names.luau(&self.hir.def(def).name).to_owned()
    }

    fn member_name(&self, def: DefId) -> String {
        self.names.member(&self.hir.def(def).name)
    }

    /// How objects of a class are represented (§4.5–§4.7).
    pub(super) fn repr(&self, class: DefId) -> ClassRepr {
        self.typeck.hierarchy().repr(class)
    }

    /// The member of `class`'s table holding its own implementation of `method`. It's the
    /// method's name, except where the table holds the closed-world switch under that name
    /// (§4.7).
    pub(super) fn impl_member(&self, class: DefId, method: &str) -> String {
        let member = self.names.member(method);
        if self.typeck.has_switch(class, method) {
            format!("__{member}")
        } else {
            member
        }
    }

    /// The superclasses of a class, nearest first, starting with the class itself.
    fn chain(&self, class: DefId) -> Vec<DefId> {
        let mut chain = vec![class];
        let mut current = self.class(class).ok().and_then(|c| c.base);
        while let Some(base) = current {
            if chain.contains(&base) {
                break;
            }
            chain.push(base);
            current = match &self.hir.def(base).kind {
                DefKind::Class(c) if c.origin == Origin::User => c.base,
                _ => None,
            };
        }
        chain
    }

    // ---- types ----------------------------------------------------------------------------

    /// `[export] type Name = …` for a class or interface. A class's type intersects its
    /// superclass's and the interfaces it implements first; method members keep the `self` type
    /// of the type that introduced them (§4.6).
    pub(super) fn type_alias(&self, def: DefId) -> Result<Stmt> {
        let name = self.luau_name(def);
        let span = self.hir.def(def).span;
        let mut parts: Vec<Type> = Vec::new();
        let mut members: Vec<(String, Type)> = Vec::new();
        match &self.hir.def(def).kind {
            DefKind::Interface(interface) => {
                parts.extend(
                    interface
                        .supers
                        .iter()
                        .map(|&(parent, _)| Type::Ref(self.luau_name(parent))),
                );
                for &method in &interface.methods {
                    members.push(self.method_member(method, &name)?);
                }
            }
            DefKind::Class(c) if self.repr(def) == ClassRepr::Tagged => {
                parts.push(self.tagged_type(def, c)?);
            }
            DefKind::Class(c) => {
                if let Some(base) = c.base {
                    parts.push(Type::Ref(self.luau_name(base)));
                }
                for &imp in &c.impls {
                    let DefKind::Impl(block) = &self.hir.def(imp).kind else {
                        continue;
                    };
                    match block.contract {
                        // An interface the class implements first; one it overrides an inherited
                        // implementation of is already in the base type.
                        Some((contract, _))
                            if matches!(self.hir.def(contract).kind, DefKind::Interface(_))
                                && !c.base.is_some_and(|base| {
                                    mooncake_sema::ty::is_nominal_subtype(self.hir, base, contract)
                                }) =>
                        {
                            parts.push(Type::Ref(self.luau_name(contract)));
                        }
                        None if self.repr(def) == ClassRepr::Metatable => {
                            for &method in &block.methods {
                                if matches!(&self.hir.def(method).kind, DefKind::Fn(f) if f.is_method())
                                {
                                    members.push(self.method_member(method, &name)?);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let mut fields = Vec::with_capacity(c.fields.len());
                for &field in &c.fields {
                    let ty = self
                        .typeck
                        .field_ty(field)
                        .ok_or_else(|| Unsupported::new(span, "this field"))?;
                    fields.push((self.member_name(field), self.luau_type(ty, span)?));
                }
                fields.extend(members);
                members = fields;
            }
            _ => return Err(Unsupported::new(span, "this type")),
        }
        if !members.is_empty() || parts.is_empty() {
            parts.push(Type::Record(members));
        }
        let ty = if parts.len() == 1 {
            parts.remove(0)
        } else {
            Type::Intersection(parts)
        };
        Ok(Stmt::new(
            StmtKind::TypeAlias {
                export: self.hir.def(def).visibility == Visibility::Public,
                name,
                ty,
            },
            Some(span),
        ))
    }

    /// The type of a tagged class (§4.7): the union of a sealed class's subclasses, or a record
    /// of a final class's tag and the fields of its whole chain, base first.
    fn tagged_type(&self, class: DefId, c: &ClassDef) -> Result<Type> {
        let span = self.hir.def(class).span;
        if c.modifier == ClassModifier::Sealed {
            let mut parts: Vec<Type> = self
                .typeck
                .hierarchy()
                .subclasses(class)
                .iter()
                .map(|&sub| Type::Ref(self.luau_name(sub)))
                .collect();
            return Ok(match parts.len() {
                0 => Type::Named("never"),
                1 => parts.remove(0),
                _ => Type::Union(parts),
            });
        }
        let mut members = vec![(
            "__tag".to_owned(),
            Type::Singleton(self.hir.def(class).name.clone()),
        )];
        for level in self.chain(class).into_iter().rev() {
            for &field in &self.class(level)?.fields {
                let ty = self
                    .typeck
                    .field_ty(field)
                    .ok_or_else(|| Unsupported::new(span, "this field"))?;
                members.push((self.member_name(field), self.luau_type(ty, span)?));
            }
        }
        Ok(Type::Record(members))
    }

    /// `name: (self: Owner, …) -> R`, a method as a member of its type.
    fn method_member(&self, method: DefId, owner: &str) -> Result<(String, Type)> {
        let super::Signature { mut params, ret } = self.signature(method)?;
        params.insert(0, ("self".to_owned(), Type::Ref(owner.to_owned())));
        Ok((
            self.member_name(method),
            Type::Function {
                params,
                ret: ret.map(Box::new),
            },
        ))
    }

    // ---- tables ---------------------------------------------------------------------------

    /// `local C = {}`, plus `C.__index = C` for a class with a metatable.
    pub(super) fn class_table(&self, class: DefId) -> Vec<Stmt> {
        let name = self.luau_name(class);
        let mut out = vec![Stmt::new(
            StmtKind::Local {
                name: name.clone(),
                ty: None,
                value: Some(Expr::new(Luau::Table(Vec::new()), None)),
            },
            None,
        )];
        if self.repr(class) == ClassRepr::Metatable {
            out.push(Stmt::new(
                StmtKind::Assign {
                    target: Expr::field(Expr::name(name.clone()), "__index"),
                    value: Expr::name(name),
                },
                None,
            ));
        }
        out
    }

    /// The constructor, `init` helper, methods and associated functions of a class, and the
    /// copies of its inherited methods.
    pub(super) fn class_definitions(&self, class: DefId) -> Result<Vec<Stmt>> {
        let c = self.class(class)?;
        let name = self.luau_name(class);
        let span = self.hir.def(class).span;
        let self_ty = Type::Ref(name.clone());
        let mut out = Vec::new();
        if !matches!(c.modifier, ClassModifier::Abstract | ClassModifier::Sealed) {
            out.push(Stmt::new(
                StmtKind::Function(self.constructor(class)?),
                Some(span),
            ));
        }
        if let Some(init) = self.init_helper(class)? {
            out.push(Stmt::new(StmtKind::Function(init), Some(span)));
        }
        for &imp in &c.impls {
            let DefKind::Impl(block) = &self.hir.def(imp).kind else {
                continue;
            };
            for &method in &block.methods {
                let DefKind::Fn(f) = &self.hir.def(method).kind else {
                    continue;
                };
                let Some(body) = f.body else {
                    continue;
                };
                let member = self.impl_member(class, &self.hir.def(method).name);
                let qualified = format!("{name}.{member}");
                let self_param = f.is_method().then(|| self_ty.clone());
                let function = self.function(method, body, qualified, self_param)?;
                out.push(Stmt::new(
                    StmtKind::Function(function),
                    Some(self.hir.def(method).span),
                ));
            }
        }
        match self.repr(class) {
            ClassRepr::Metatable => {
                for method in self.typeck.methods(class) {
                    let Some(owner) = method.owner.filter(|&owner| owner != class) else {
                        continue;
                    };
                    let member = self.names.member(&method.name);
                    out.push(Stmt::new(
                        StmtKind::Assign {
                            target: Expr::field(Expr::name(name.clone()), &member),
                            value: Expr::field(Expr::name(self.luau_name(owner)), &member),
                        },
                        None,
                    ));
                }
            }
            ClassRepr::Tagged => {
                for method in self.typeck.methods(class) {
                    if self.typeck.has_switch(class, &method.name) {
                        out.push(Stmt::new(
                            StmtKind::Function(self.switch(class, &method.name)?),
                            Some(span),
                        ));
                    }
                }
            }
            ClassRepr::Plain => {}
        }
        Ok(out)
    }

    /// The closed-world switch for a method a tagged class introduces (§4.7): it calls the
    /// implementation each case uses, testing the tags of all but the last group of cases.
    fn switch(&self, class: DefId, method: &str) -> Result<Function> {
        let name = self.luau_name(class);
        let span = self.hir.def(class).span;
        let intro = self
            .class(class)?
            .impls
            .iter()
            .filter_map(|&imp| match &self.hir.def(imp).kind {
                DefKind::Impl(block) if block.contract.is_none() => Some(block.methods.clone()),
                _ => None,
            })
            .flatten()
            .find(|&def| self.hir.def(def).name == method)
            .ok_or_else(|| Unsupported::new(span, "this method"))?;
        let super::Signature { mut params, ret } = self.signature(intro)?;
        let args: Vec<Expr> = std::iter::once(Expr::name("self"))
            .chain(params.iter().map(|(param, _)| Expr::name(param.clone())))
            .collect();
        params.insert(0, ("self".to_owned(), Type::Ref(name.clone())));

        // The cases grouped by the implementation they use, in source order.
        let mut groups: Vec<(DefId, Vec<DefId>)> = Vec::new();
        for leaf in self.typeck.hierarchy().leaves(class) {
            let owner = self
                .typeck
                .methods(leaf)
                .iter()
                .find(|m| m.name == method)
                .and_then(|m| m.owner)
                .ok_or_else(|| Unsupported::new(span, "a case without an implementation"))?;
            match groups.iter_mut().find(|(o, _)| *o == owner) {
                Some((_, cases)) => cases.push(leaf),
                None => groups.push((owner, vec![leaf])),
            }
        }
        let call = |owner: DefId| {
            let callee = Expr::field(
                Expr::name(self.luau_name(owner)),
                &self.impl_member(owner, method),
            );
            let call = Expr::call(callee, args.clone());
            let kind = if ret.is_some() {
                StmtKind::Return(Some(call))
            } else {
                StmtKind::Call(call)
            };
            vec![Stmt::new(kind, None)]
        };
        let body = match groups.split_last() {
            None => vec![Stmt::new(
                StmtKind::Call(Expr::call(
                    Expr::name("error"),
                    vec![Expr::string(format!("`{name}` has no subclasses"))],
                )),
                None,
            )],
            Some(((last, _), [])) => call(*last),
            Some(((last, _), rest)) => {
                let branches = rest
                    .iter()
                    .map(|(owner, cases)| {
                        let test = cases
                            .iter()
                            .map(|&case| {
                                tag_test(Expr::name("self"), self.hir.def(case).name.clone())
                            })
                            .reduce(|a, b| Expr::binary(BinOp::Or, a, b))
                            .unwrap_or_else(|| Expr::new(Luau::Bool(false), None));
                        (test, call(*owner))
                    })
                    .collect();
                vec![Stmt::new(
                    StmtKind::If {
                        branches,
                        else_body: Some(call(*last)),
                    },
                    None,
                )]
            }
        };
        Ok(Function {
            name: format!("{name}.{}", self.names.member(method)),
            params,
            ret,
            body,
        })
    }

    fn ctor_body(&self, class: DefId) -> Result<(BodyId, &'a mooncake_sema::hir::CtorBody)> {
        let span = self.hir.def(class).span;
        let Some(id) = self.class(class)?.ctor else {
            return Err(Unsupported::new(span, "a class without a constructor"));
        };
        match &self.hir.body(id).root {
            BodyRoot::Ctor(ctor) => Ok((id, ctor)),
            _ => Err(Unsupported::new(span, "a class without a constructor")),
        }
    }

    fn ctor_params(&self, class: DefId) -> Result<Vec<(String, Type)>> {
        let span = self.hir.def(class).span;
        let c = self.class(class)?;
        c.ctor_params
            .iter()
            .zip(self.typeck.ctor_params(class))
            .map(|(param, &ty)| {
                Ok((
                    self.names.luau(&param.name).to_owned(),
                    self.luau_type(ty, span)?,
                ))
            })
            .collect()
    }

    /// `C.new(params)`: the field phase of every class in the chain, then each `init` (§3.5).
    fn constructor(&self, class: DefId) -> Result<Function> {
        let name = self.luau_name(class);
        let span = self.hir.def(class).span;
        let params = self.ctor_params(class)?;
        let (body_id, _) = self.ctor_body(class)?;
        let body = self.hir.body(body_id);
        let types = self.types(body_id, span)?;
        let mut cx = BodyLowerer::new(self, body, types);
        let mut block = Block::default();
        let chain = self.chain(class);

        // The arguments each class of the chain is constructed with: the parameters for the
        // class itself, then each superclass call's, evaluated derived to base.
        let mut args: Vec<Vec<Expr>> = vec![
            params
                .iter()
                .map(|(name, _)| Expr::name(name.clone()))
                .collect(),
        ];
        for (index, &level) in chain.iter().enumerate().take(chain.len().saturating_sub(1)) {
            let (level_body, ctor) = self.ctor_body(level)?;
            let Some(call) = ctor.super_call else {
                return Err(Unsupported::new(span, "a superclass without a call"));
            };
            let ExprKind::Call {
                args: ref call_args,
                ..
            } = self.hir.body(level_body).expr(call).kind
            else {
                return Err(Unsupported::new(span, "this superclass call"));
            };
            let saved = self.enter_level(&mut cx, level, &args[index])?;
            let mut values = Vec::with_capacity(call_args.len());
            for &arg in call_args {
                let value = cx.lower_expr(arg, &mut block)?;
                values.push(cx.stabilize(value, &mut block));
            }
            cx.leave_body(saved);
            args.push(values);
        }

        // Every field, base-most class first.
        let mut entries: Vec<(String, Expr)> = Vec::new();
        for (index, &level) in chain.iter().enumerate().rev() {
            let (_, ctor) = self.ctor_body(level)?;
            let saved = self.enter_level(&mut cx, level, &args[index])?;
            let c = self.class(level)?;
            for &field in &c.fields {
                let field_name = self.member_name(field);
                let param = c.ctor_params.iter().position(|p| p.field == Some(field));
                let value = match param {
                    Some(position) => args[index][position].clone(),
                    None => {
                        let Some(&(_, init)) = ctor.field_inits.iter().find(|(f, _)| *f == field)
                        else {
                            return Err(Unsupported::new(span, "a field without a value"));
                        };
                        let mut pre = Block::default();
                        let value = cx.lower_expr(init, &mut pre)?;
                        if !pre.is_empty() {
                            // Earlier field values run before this one's statements.
                            for (_, earlier) in &mut entries {
                                let saved_value = std::mem::replace(earlier, Expr::nil());
                                *earlier = cx.stabilize(saved_value, &mut block);
                            }
                            block.extend(pre);
                        }
                        value
                    }
                };
                entries.push((field_name, value));
            }
            cx.leave_body(saved);
        }

        let repr = self.repr(class);
        if repr == ClassRepr::Tagged {
            entries.insert(
                0,
                (
                    "__tag".to_owned(),
                    Expr::string(self.hir.def(class).name.clone()),
                ),
            );
        }
        let table = Expr::new(Luau::Constructor(entries), None);
        let object = if repr == ClassRepr::Metatable {
            let attached = Expr::call(
                Expr::name("setmetatable"),
                vec![table, Expr::name(name.clone())],
            );
            let any = Expr::new(Luau::Cast(Box::new(attached), Type::Named("any")), None);
            Expr::new(Luau::Cast(Box::new(any), Type::Ref(name.clone())), None)
        } else {
            table
        };
        let inits: Vec<(usize, DefId)> = chain
            .iter()
            .enumerate()
            .rev()
            .filter(|&(_, &level)| {
                self.ctor_body(level)
                    .is_ok_and(|(_, ctor)| !ctor.inits.is_empty())
            })
            .map(|(index, &level)| (index, level))
            .collect();
        if inits.is_empty() {
            block.push(Stmt::new(StmtKind::Return(Some(object)), None));
        } else {
            block.push(Stmt::new(
                StmtKind::Local {
                    name: "self".to_owned(),
                    ty: (repr != ClassRepr::Metatable).then(|| Type::Ref(name.clone())),
                    value: Some(object),
                },
                None,
            ));
            for (index, level) in inits {
                let helper = Expr::field(Expr::name(self.luau_name(level)), "__init");
                let call_args = std::iter::once(Expr::name("self"))
                    .chain(args[index].iter().cloned())
                    .collect();
                block.push(Stmt::new(
                    StmtKind::Call(Expr::call(helper, call_args)),
                    None,
                ));
            }
            block.push(Stmt::new(StmtKind::Return(Some(Expr::name("self"))), None));
        }
        Ok(Function {
            name: format!("{name}.new"),
            params,
            ret: Some(Type::Ref(name)),
            body: block.stmts,
        })
    }

    /// Switches `cx` to a class's constructor body, its parameters standing for `args`.
    fn enter_level<'l>(
        &self,
        cx: &mut BodyLowerer<'l, 'a>,
        level: DefId,
        args: &[Expr],
    ) -> Result<super::SavedBody<'a>> {
        let span = self.hir.def(level).span;
        let (body_id, _) = self.ctor_body(level)?;
        let body = self.hir.body(body_id);
        let types = self.types(body_id, span)?;
        let params: FxHashMap<LocalId, Expr> = body
            .params
            .iter()
            .copied()
            .zip(args.iter().cloned())
            .collect();
        Ok(cx.enter_body(body, types, params))
    }

    /// `C.__init(self, params)`: the class's own `init` blocks, if it has any.
    fn init_helper(&self, class: DefId) -> Result<Option<Function>> {
        let (body_id, ctor) = self.ctor_body(class)?;
        if ctor.inits.is_empty() {
            return Ok(None);
        }
        let name = self.luau_name(class);
        let span = self.hir.def(class).span;
        let body = self.hir.body(body_id);
        let types = self.types(body_id, span)?;
        let mut cx = BodyLowerer::new(self, body, types);
        let mut block = Block::default();
        for &init in &ctor.inits {
            if ctor.inits.len() == 1 {
                cx.block_into(init, &Dest::Discard, &mut block)?;
            } else {
                cx.lower_to(init, &Dest::Discard, &mut block)?;
            }
        }
        let mut params = self.ctor_params(class)?;
        params.insert(0, ("self".to_owned(), Type::Ref(name.clone())));
        Ok(Some(Function {
            name: format!("{name}.__init"),
            params,
            ret: None,
            body: block.stmts,
        }))
    }
}
