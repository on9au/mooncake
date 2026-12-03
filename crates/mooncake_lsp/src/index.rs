//! Every name in a file and what it refers to: the basis of go to definition, references,
//! hover and semantic highlighting.

use mooncake_sema::Typeck;
use mooncake_sema::hir::{
    BodyId, DefId, DefKind, ExprId, ExprKind, Hir, LocalId, Res, StmtKind, TypeRef, WhenCond,
};
use mooncake_span::{FileId, Span};
use rustc_hash::FxHashMap;

/// What a name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// A definition: an item, member, type parameter, or one from a declaration file.
    Def(DefId),
    /// A local of a body: a parameter, `let`, `for` binding or lambda parameter.
    Local(BodyId, LocalId),
}

/// One name in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Occurrence {
    /// The name.
    pub(crate) span: Span,
    pub(crate) target: Target,
    /// Whether this is where the target is declared.
    pub(crate) decl: bool,
    /// The expression that reads the target here, whose type may be narrower than the
    /// target's.
    pub(crate) read: Option<(BodyId, ExprId)>,
}

/// The occurrences of a file, sorted by position.
#[derive(Debug, Clone, Default)]
pub(crate) struct Index {
    occurrences: Vec<Occurrence>,
}

impl Index {
    pub(crate) fn build(text: &str, hir: &Hir, typeck: &Typeck, file: FileId) -> Self {
        let mut builder = Builder {
            text,
            hir,
            file,
            out: Vec::new(),
            fields_by_span: FxHashMap::default(),
        };
        builder.defs();
        builder.bodies(typeck);
        let mut occurrences = builder.out;
        occurrences.sort_by_key(|o| (o.span.start(), o.span.end(), !o.decl));
        occurrences.dedup_by(|a, b| a.span == b.span && a.target == b.target);
        Self { occurrences }
    }

    /// The occurrence at `offset`: the innermost name containing it, or one ending there.
    pub(crate) fn at(&self, offset: u32) -> Option<&Occurrence> {
        let inside = self
            .occurrences
            .iter()
            .filter(|o| o.span.start() <= offset && offset < o.span.end())
            .min_by_key(|o| o.span.end() - o.span.start());
        inside.or_else(|| {
            self.occurrences
                .iter()
                .filter(|o| o.span.end() == offset && o.span.start() < offset)
                .min_by_key(|o| o.span.end() - o.span.start())
        })
    }

    /// The occurrence covering exactly `span`.
    pub(crate) fn exact(&self, span: Span) -> Option<&Occurrence> {
        let key = (span.start(), span.end());
        let found = self
            .occurrences
            .binary_search_by_key(&key, |o| (o.span.start(), o.span.end()))
            .ok()?;
        // A declaration sorts first among occurrences of the same span.
        let first = self.occurrences[..found]
            .iter()
            .rposition(|o| (o.span.start(), o.span.end()) != key)
            .map_or(0, |before| before + 1);
        self.occurrences.get(first)
    }

    /// Every occurrence of `target`, in source order.
    pub(crate) fn of(&self, target: Target) -> impl Iterator<Item = &Occurrence> {
        self.occurrences.iter().filter(move |o| o.target == target)
    }
}

struct Builder<'a> {
    text: &'a str,
    hir: &'a Hir,
    file: FileId,
    out: Vec<Occurrence>,
    /// Field definitions by their name's span: a `let` constructor parameter is a field and a
    /// local of the constructor at once, and counts as the field.
    fields_by_span: FxHashMap<Span, DefId>,
}

impl Builder<'_> {
    fn push(&mut self, span: Span, target: Target, decl: bool, read: Option<(BodyId, ExprId)>) {
        if span.file() != self.file || span.start() == span.end() {
            return;
        }
        self.out.push(Occurrence {
            span,
            target,
            decl,
            read,
        });
    }

    /// A local, or the field it also is.
    fn local(&self, body: BodyId, local: LocalId) -> Target {
        let span = self.hir.body(body).local(local).span;
        match self.fields_by_span.get(&span) {
            Some(&field) => Target::Def(field),
            None => Target::Local(body, local),
        }
    }

    fn defs(&mut self) {
        let hir = self.hir;
        // The names imports bring in refer to the item, or to the module imported whole.
        if let Some(entry) = hir.files().iter().find(|f| f.file == self.file) {
            for import in &entry.imports {
                self.push(import.span, Target::Def(import.def), false, None);
            }
        }
        for (id, def) in hir.new_defs() {
            if def.span.file() != self.file {
                continue;
            }
            if let DefKind::Field(_) = def.kind {
                self.fields_by_span.insert(def.span, id);
            }
            if !matches!(def.kind, DefKind::Impl(_)) {
                self.push(def.span, Target::Def(id), true, None);
            }
            match &def.kind {
                DefKind::Fn(f) => {
                    for param in &f.params {
                        self.ty(&param.ty);
                    }
                    if let Some(ret) = &f.ret {
                        self.ty(ret);
                    }
                }
                DefKind::Class(c) => {
                    if let Some(sup) = &c.superclass {
                        self.ty(sup);
                    }
                    for param in &c.ctor_params {
                        self.ty(&param.ty);
                    }
                }
                DefKind::Interface(i) => {
                    for &(sup, span) in &i.supers {
                        self.push(self.last_segment(span), Target::Def(sup), false, None);
                    }
                }
                DefKind::Impl(imp) => {
                    if let Some((contract, span)) = imp.contract {
                        self.push(self.last_segment(span), Target::Def(contract), false, None);
                    }
                    if let Some(target) = imp.target {
                        let span = self.last_segment(imp.target_span);
                        self.push(span, Target::Def(target), false, None);
                    }
                }
                DefKind::Field(f) => self.ty(&f.ty),
                DefKind::Global(g) => self.ty(&g.ty),
                DefKind::Constructor(c) => {
                    for param in &c.params {
                        self.ty(&param.ty);
                    }
                }
                DefKind::Operator(o) => {
                    for param in &o.params {
                        self.ty(&param.ty);
                    }
                    if let Some(ret) = &o.ret {
                        self.ty(ret);
                    }
                }
                DefKind::Namespace(_) | DefKind::TypeParam { .. } => {}
            }
        }
    }

    fn bodies(&mut self, typeck: &Typeck) {
        let hir = self.hir;
        for (body_id, body) in hir.bodies() {
            for (local_id, local) in body.locals() {
                let target = self.local(body_id, local_id);
                self.push(local.span, target, true, None);
            }
            for (expr_id, expr) in body.exprs() {
                let read = Some((body_id, expr_id));
                match &expr.kind {
                    ExprKind::Path { res, type_args } => {
                        match *res {
                            Res::Local(local) => {
                                let target = self.local(body_id, local);
                                self.push(expr.span, target, false, read);
                            }
                            Res::Def(def) => {
                                self.push(
                                    self.last_segment(expr.span),
                                    Target::Def(def),
                                    false,
                                    read,
                                );
                            }
                            Res::ScriptConst { script, local } => {
                                let target = self.local(script, local);
                                self.push(expr.span, target, false, read);
                            }
                            Res::Error => {}
                        }
                        for ty in type_args {
                            self.ty(ty);
                        }
                    }
                    ExprKind::Field { type_args, .. } => {
                        for ty in type_args {
                            self.ty(ty);
                        }
                    }
                    ExprKind::Is { ty, .. } => self.ty(ty),
                    ExprKind::Lambda { params, ret, .. } => {
                        for param in params {
                            if let Some(ty) = &param.ty {
                                self.ty(ty);
                            }
                        }
                        if let Some(ret) = ret {
                            self.ty(ret);
                        }
                    }
                    ExprKind::When { arms, .. } => {
                        for cond in arms.iter().flat_map(|arm| &arm.conds) {
                            if let WhenCond::Is { ty, .. } = cond {
                                self.ty(ty);
                            }
                        }
                    }
                    ExprKind::Specialize { arms, .. } => {
                        for ty in arms.iter().filter_map(|arm| arm.ty.as_ref()) {
                            self.ty(ty);
                        }
                    }
                    _ => {}
                }
            }
            for (_, stmt) in body.stmts() {
                if let StmtKind::Let { ty: Some(ty), .. } = &stmt.kind {
                    self.ty(ty);
                }
            }
            if let Some(types) = typeck.body(body_id) {
                for (span, def) in types.member_refs() {
                    self.push(span, Target::Def(def), false, None);
                }
            }
        }
    }

    fn ty(&mut self, ty: &TypeRef) {
        match ty {
            TypeRef::Path { def, args, span } => {
                self.push(self.last_segment(*span), Target::Def(*def), false, None);
                for arg in args {
                    self.ty(arg);
                }
            }
            TypeRef::Nullable { inner, .. } => self.ty(inner),
            TypeRef::Fn { params, ret, .. } => {
                for param in params {
                    self.ty(param);
                }
                if let Some(ret) = ret {
                    self.ty(ret);
                }
            }
            TypeRef::Spread { def, span } => {
                self.push(self.last_segment(*span), Target::Def(*def), false, None);
            }
            TypeRef::Error { .. } => {}
        }
    }

    /// The last name of a path such as `Roblox.Part<T>` or `..T`: the part that names the
    /// definition.
    fn last_segment(&self, span: Span) -> Span {
        if span.file() != self.file {
            return span;
        }
        let Some(text) = self.text.get(span.range()) else {
            return span;
        };
        let head_end = text
            .find(['<', ':', '(', '?', '!', '{'])
            .unwrap_or(text.len());
        let head = text[..head_end].trim_end();
        let start = head.rfind('.').map_or(0, |dot| dot + 1);
        let name = head[start..].trim_start();
        let name_start = head.len() - name.len();
        if name.is_empty() {
            return span;
        }
        let offset = |n: usize| u32::try_from(n).expect("spans fit in u32");
        Span::new(
            self.file,
            span.start() + offset(name_start)..span.start() + offset(head.len()),
        )
    }
}
