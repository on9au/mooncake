//! Completion: members after `.`, and otherwise the names in scope and keywords.
//!
//! The text is analyzed again with a placeholder name at the cursor, so an unfinished `x.` or
//! `math.` still parses as a member access whose receiver the checker types.

use mooncake_sema::hir::{
    Attr, BodyRoot, DefId, DefKind, ExprKind, FileRole, LocalKind, Origin, Res, StmtKind,
    Visibility,
};
use mooncake_sema::ty::TyKind;
use mooncake_span::{FileId, Span};
use mooncake_syntax::SyntaxKind;
use rustc_hash::FxHashSet;

use crate::index::Target;
use crate::world::{Ctx, World};

/// The name inserted at the cursor before analyzing for completion.
const PLACEHOLDER: &str = "__mooncake_completion";

/// What a completion inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Function,
    Method,
    Class,
    Enum,
    Interface,
    Field,
    Property,
    EnumMember,
    Variable,
    Namespace,
    Keyword,
    TypeParameter,
}

/// One completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// The signature.
    pub detail: Option<String>,
    /// The doc comment.
    pub docs: Option<String>,
    pub deprecated: bool,
}

/// Keywords only declaration files use, which completion doesn't offer.
const DECLARATION_KEYWORDS: [&str; 5] =
    ["extern", "static", "constructor", "operator", "namespace"];

impl World {
    /// The completions at `offset` in `file`.
    pub fn completions(&mut self, file: FileId, offset: u32) -> Vec<Completion> {
        let text = self.db().text(file);
        let Some(before) = text.get(..offset as usize) else {
            return Vec::new();
        };
        let prefix_len = before
            .chars()
            .rev()
            .take_while(|&c| c.is_alphanumeric() || c == '_')
            .map(char::len_utf8)
            .sum::<usize>();
        let prefix_start = offset as usize - prefix_len;
        let prefix = before[prefix_start..].to_owned();
        // `..` is a range, not a member access.
        let head = before[..prefix_start].trim_end();
        let member = head.ends_with('.') && !head.ends_with("..");
        let dot = u32::try_from(head.len().saturating_sub(1)).expect("offsets fit in u32");
        let mut edited = text.to_owned();
        edited.insert_str(offset as usize, PLACEHOLDER);
        let prefix_start = u32::try_from(prefix_start).expect("offsets fit in u32");
        let Some(ctx) = self.scratch(file, edited) else {
            return Vec::new();
        };
        let mut items = if member {
            ctx.member_completions(dot)
        } else {
            ctx.scope_completions(prefix_start, &prefix)
        };
        items.retain(|item| matches_prefix(&item.label, &prefix));
        items.sort_by(|a, b| a.label.cmp(&b.label));
        items.dedup_by(|a, b| a.label == b.label);
        items
    }
}

/// Whether `label` contains `prefix`'s characters in order, ignoring case.
fn matches_prefix(label: &str, prefix: &str) -> bool {
    let mut label = label.chars().flat_map(char::to_lowercase);
    prefix
        .chars()
        .flat_map(char::to_lowercase)
        .all(|p| label.any(|c| c == p))
}

impl Ctx<'_> {
    /// The members of the receiver ending at the `.` (or `?.`) at `dot`.
    fn member_completions(&self, dot: u32) -> Vec<Completion> {
        let hir = self.hir();
        // The receiver: the largest expression ending at the dot.
        let mut receiver = None;
        for (body_id, body) in hir.bodies() {
            for (expr_id, expr) in body.exprs() {
                let span = expr.span;
                // Only whitespace, or the `?` of `?.`, may come between the receiver and the dot.
                if span.file() != self.fa.file
                    || span.end() > dot
                    || matches!(expr.kind, ExprKind::Missing)
                    || !matches!(
                        self.text()[span.end() as usize..dot as usize].trim(),
                        "" | "?"
                    )
                {
                    continue;
                }
                let better = receiver.is_none_or(|(_, _, best): (_, _, Span)| {
                    span.end() - span.start() > best.end() - best.start()
                });
                if better {
                    receiver = Some((body_id, expr_id, span));
                }
            }
        }
        let Some((body_id, expr_id, span)) = receiver else {
            return Vec::new();
        };
        let safe = self.text()[span.end() as usize..dot as usize].trim() == "?";
        let expr = hir.body(body_id).expr(expr_id);
        // A namespace or a class used as a path: its static members.
        if let ExprKind::Path {
            res: Res::Def(def), ..
        } = expr.kind
        {
            match &hir.def(def).kind {
                DefKind::Namespace(ns) => {
                    // A module imported whole offers only what it exports.
                    return ns
                        .members
                        .iter()
                        .filter(|&&m| hir.def(m).visibility == Visibility::Public)
                        .filter_map(|&m| self.item(m))
                        .collect();
                }
                DefKind::Class(_) if !self.is_service(def) => return self.static_members(def),
                _ => {}
            }
        }
        let Some(types) = self.typeck().body(body_id) else {
            return Vec::new();
        };
        let tcx = &self.typeck().tcx;
        let ty = types.expr(expr_id);
        match tcx.result_sides(ty) {
            // `r?.` reaches the value's members.
            Some((ok, _)) if safe => self.instance_members(tcx.non_null(ok)),
            Some((ok, err)) => {
                let mut items = self.instance_members(ty);
                let show = |ty| tcx.display(hir, ty);
                for (name, side, case) in [("value", ok, "Ok"), ("error", err, "Err")] {
                    if side != tcx.unit && side != tcx.never {
                        items.push(Completion {
                            label: name.to_owned(),
                            kind: CompletionKind::Field,
                            detail: Some(format!("{name}: {}", show(side))),
                            docs: Some(format!("Once the result is known to be `{case}`.")),
                            deprecated: false,
                        });
                    }
                }
                items
            }
            None => self.instance_members(tcx.non_null(ty)),
        }
    }

    fn is_service(&self, class: DefId) -> bool {
        matches!(&self.hir().def(class).kind, DefKind::Class(c) if has_attr(&c.attrs, "service"))
    }

    /// The members of a value of type `ty`.
    fn instance_members(&self, ty: mooncake_sema::ty::TyId) -> Vec<Completion> {
        let hir = self.hir();
        let lang = &hir.lang;
        let classes: Vec<DefId> = match self.typeck().tcx.kind(ty) {
            TyKind::Adt { def, .. } => vec![*def],
            TyKind::Int => [lang.int, lang.number].into_iter().flatten().collect(),
            TyKind::Number => lang.number.into_iter().collect(),
            TyKind::String => lang.string.into_iter().collect(),
            TyKind::Array(_) => lang.array.into_iter().collect(),
            TyKind::MutArray(_) => [lang.mut_array, lang.array].into_iter().flatten().collect(),
            TyKind::Map(..) => lang.map.into_iter().collect(),
            TyKind::MutMap(..) => [lang.mut_map, lang.map].into_iter().flatten().collect(),
            TyKind::Result { .. } => lang.result.into_iter().collect(),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        for class in classes {
            self.members_of(class, false, &mut seen, &mut out);
        }
        out
    }

    /// The static members of a class: associated functions, static properties, enum items.
    fn static_members(&self, class: DefId) -> Vec<Completion> {
        let mut out = Vec::new();
        self.members_of(class, true, &mut FxHashSet::default(), &mut out);
        out
    }

    /// Adds the members of `class` and its superclasses (or interface and its supers).
    fn members_of(
        &self,
        class: DefId,
        statics: bool,
        seen: &mut FxHashSet<DefId>,
        out: &mut Vec<Completion>,
    ) {
        if !seen.insert(class) {
            return;
        }
        let hir = self.hir();
        match &hir.def(class).kind {
            DefKind::Class(c) => {
                if c.origin == Origin::User {
                    if !statics {
                        out.extend(c.fields.iter().filter_map(|&f| self.item(f)));
                    }
                    for &imp in &c.impls {
                        let DefKind::Impl(imp) = &hir.def(imp).kind else {
                            continue;
                        };
                        for &method in &imp.methods {
                            let DefKind::Fn(f) = &hir.def(method).kind else {
                                continue;
                            };
                            if f.is_method() != statics {
                                out.extend(self.item(method));
                            }
                        }
                    }
                } else {
                    for &member in &c.members {
                        let is_static = match &hir.def(member).kind {
                            DefKind::Fn(f) => f.is_static,
                            DefKind::Field(f) => f.is_static,
                            DefKind::Constructor(_) => true,
                            _ => continue,
                        };
                        if is_static == statics {
                            out.extend(self.item(member));
                        }
                    }
                }
                if let Some(base) = c.base {
                    self.members_of(base, statics, seen, out);
                }
            }
            DefKind::Interface(i) if !statics => {
                out.extend(i.methods.iter().filter_map(|&m| self.item(m)));
                for &(sup, _) in &i.supers {
                    self.members_of(sup, statics, seen, out);
                }
            }
            _ => {}
        }
    }

    /// The names usable at `offset`: locals in scope, the file's items, the declaration files'
    /// globals and the keywords.
    fn scope_completions(&self, offset: u32, prefix: &str) -> Vec<Completion> {
        let hir = self.hir();
        let mut out = Vec::new();
        self.locals_in_scope(offset, &mut out);
        if let Some(file) = hir.files().iter().find(|f| f.file == self.fa.file) {
            out.extend(file.items.iter().filter_map(|&item| self.item(item)));
            // Imported names, under the name the import gives them.
            out.extend(file.imports.iter().filter_map(|import| {
                let mut item = self.item(import.def)?;
                item.label.clone_from(&import.name);
                Some(item)
            }));
        }
        // The declaration files never change, so their globals are rendered once.
        let globals = self.globals.get_or_init(|| {
            hir.defs()
                .filter(|&(def, d)| self.decls.contains(d.span.file()) && hir.is_top_level(def))
                .filter_map(|(def, _)| self.item(def))
                .collect()
        });
        out.extend(
            globals
                .iter()
                .filter(|item| matches_prefix(&item.label, prefix))
                .cloned(),
        );
        let keywords = SyntaxKind::KEYWORDS
            .iter()
            .filter(|kw| !DECLARATION_KEYWORDS.contains(kw));
        out.extend(keywords.map(|&kw| Completion {
            label: kw.to_owned(),
            kind: CompletionKind::Keyword,
            detail: None,
            docs: None,
            deprecated: false,
        }));
        out
    }

    /// The locals whose scope contains `offset`, declared before it.
    fn locals_in_scope(&self, offset: u32, out: &mut Vec<Completion>) {
        let hir = self.hir();
        let file = self.fa.file;
        let contains =
            |span: Span| span.file() == file && span.start() <= offset && offset <= span.end();
        let role = hir.files().iter().find(|f| f.file == file).map(|f| f.role);
        for (body_id, body) in hir.bodies() {
            let root = match &body.root {
                BodyRoot::Block(root) => body.expr(*root).span,
                _ => continue,
            };
            let mut push = |local| {
                out.push(self.local_item(body_id, local));
            };
            // A script's constants are visible in the file's items too (Q63).
            let script = role.is_some_and(FileRole::is_script)
                && matches!(body.owner, mooncake_sema::hir::BodyOwner::Script(_));
            if contains(root) {
                for &param in &body.params {
                    push(param);
                }
            }
            for (_, expr) in body.exprs() {
                match &expr.kind {
                    ExprKind::Block { stmts, .. } if contains(expr.span) => {
                        for &stmt in stmts {
                            let stmt = body.stmt(stmt);
                            if let StmtKind::Let { local, .. } = stmt.kind
                                && stmt.span.end() <= offset
                            {
                                push(local);
                            }
                        }
                    }
                    ExprKind::Lambda {
                        params,
                        body: lambda_body,
                        ..
                    } if contains(body.expr(*lambda_body).span) => {
                        for param in params {
                            push(param.local);
                        }
                    }
                    _ => {}
                }
            }
            for (_, stmt) in body.stmts() {
                if let StmtKind::For {
                    pat,
                    body: loop_body,
                    ..
                } = &stmt.kind
                    && contains(body.expr(*loop_body).span)
                {
                    match pat {
                        mooncake_sema::hir::ForPat::Single(local) => push(*local),
                        mooncake_sema::hir::ForPat::Tuple(locals) => {
                            locals.iter().copied().for_each(&mut push);
                        }
                        mooncake_sema::hir::ForPat::Missing => {}
                    }
                }
            }
            if script && !contains(root) {
                let file_hir = hir.files().iter().find(|f| f.file == file);
                for &stmt in file_hir.map_or(&[][..], |f| &f.script_consts[..]) {
                    if let StmtKind::Let { local, .. } = body.stmt(stmt).kind {
                        push(local);
                    }
                }
            }
        }
        // The placeholder itself may have been bound, as in `let x = …`.
        out.retain(|item| !item.label.contains(PLACEHOLDER));
    }

    fn local_item(
        &self,
        body: mooncake_sema::hir::BodyId,
        local: mooncake_sema::hir::LocalId,
    ) -> Completion {
        let local_def = self.hir().body(body).local(local);
        let kind = match local_def.kind {
            LocalKind::Param | LocalKind::CtorParam | LocalKind::LambdaParam => {
                CompletionKind::Variable
            }
            LocalKind::Let | LocalKind::For => CompletionKind::Variable,
        };
        Completion {
            label: local_def.name.clone(),
            kind,
            detail: Some(self.signature(Target::Local(body, local))),
            docs: None,
            deprecated: false,
        }
    }

    /// A definition as a completion, unless it can't be named.
    fn item(&self, def: DefId) -> Option<Completion> {
        let hir = self.hir();
        let d = hir.def(def);
        let (kind, attrs): (CompletionKind, &[Attr]) = match &d.kind {
            DefKind::Fn(f) if crate::describe::is_method(hir, def) => {
                (CompletionKind::Method, &f.attrs)
            }
            DefKind::Fn(f) => (CompletionKind::Function, &f.attrs),
            DefKind::Class(c) => {
                let enum_class = d.parent.is_some_and(|p| hir.def(p).name == "Enum");
                let kind = if enum_class {
                    CompletionKind::Enum
                } else {
                    CompletionKind::Class
                };
                (kind, &c.attrs)
            }
            DefKind::Interface(_) => (CompletionKind::Interface, &[]),
            DefKind::Field(f) => {
                let in_enum = d.parent.is_some_and(|p| {
                    hir.def(p)
                        .parent
                        .is_some_and(|ns| hir.def(ns).name == "Enum")
                });
                let kind = if in_enum && f.is_static {
                    CompletionKind::EnumMember
                } else if self.decls.contains(d.span.file()) {
                    CompletionKind::Property
                } else {
                    CompletionKind::Field
                };
                (kind, &f.attrs)
            }
            DefKind::Global(g) => (CompletionKind::Variable, &g.attrs),
            DefKind::Namespace(ns) => (CompletionKind::Namespace, &ns.attrs),
            DefKind::Constructor(c) => (CompletionKind::Function, &c.attrs),
            DefKind::TypeParam { .. } => (CompletionKind::TypeParameter, &[]),
            DefKind::Impl(_) | DefKind::Operator(_) => return None,
        };
        if has_attr(attrs, "hidden") {
            return None;
        }
        let label = match d.kind {
            DefKind::Constructor(_) => "new".to_owned(),
            _ => d.name.clone(),
        };
        if label.is_empty() {
            return None;
        }
        Some(Completion {
            label,
            kind,
            detail: Some(self.def_signature(def)),
            docs: self.docs(def),
            deprecated: has_attr(attrs, "deprecated"),
        })
    }
}

fn has_attr(attrs: &[Attr], name: &str) -> bool {
    attrs.iter().any(|a| a.name == name)
}
