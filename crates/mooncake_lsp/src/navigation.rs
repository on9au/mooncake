//! Hover, go to definition, find references and document highlights.

use mooncake_sema::hir::ExprKind;
use mooncake_span::{FileId, Span};

use crate::index::{Occurrence, Target};
use crate::world::{Ctx, World};

/// What hovering over a name shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hover {
    /// The hovered name.
    pub span: Span,
    /// The contents, as Markdown.
    pub markdown: String,
}

/// One occurrence found by [`World::references`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    /// The name.
    pub span: Span,
    /// Whether it's the declaration.
    pub decl: bool,
}

impl World {
    /// What hovering at `offset` in `file` shows: the signature of the name there, its type at
    /// that point when a smart cast narrows it, and its documentation.
    pub fn hover(&self, file: FileId, offset: u32) -> Option<Hover> {
        let ctx = self.ctx(file)?;
        match ctx.fa.index.at(offset) {
            Some(occurrence) => Some(ctx.hover_occurrence(occurrence)),
            None => ctx.hover_self(offset),
        }
    }

    /// Where the name at `offset` in `file` is declared.
    pub fn definition(&self, file: FileId, offset: u32) -> Option<Span> {
        let ctx = self.ctx(file)?;
        let occurrence = ctx.fa.index.at(offset)?;
        Some(ctx.declaration(occurrence.target))
    }

    /// Every occurrence in `file` of what the name at `offset` refers to, the declaration
    /// included when it's in the file.
    pub fn references(&self, file: FileId, offset: u32) -> Vec<Reference> {
        let Some(ctx) = self.ctx(file) else {
            return Vec::new();
        };
        let Some(occurrence) = ctx.fa.index.at(offset) else {
            return Vec::new();
        };
        ctx.fa
            .index
            .of(occurrence.target)
            .map(|o| Reference {
                span: o.span,
                decl: o.decl,
            })
            .collect()
    }
}

impl Ctx<'_> {
    pub(crate) fn declaration(&self, target: Target) -> Span {
        match target {
            Target::Def(def) => self.hir().def(def).span,
            Target::Local(body, local) => self.hir().body(body).local(local).span,
        }
    }

    fn hover_occurrence(&self, occurrence: &Occurrence) -> Hover {
        let mut markdown = code_block(&self.signature(occurrence.target));
        // A read of a local whose type a smart cast narrowed.
        if let (Target::Local(body, local), Some((read_body, expr))) =
            (occurrence.target, occurrence.read)
            && let Some(types) = self.typeck().body(read_body)
        {
            let declared = self
                .typeck()
                .body(body)
                .map(|declared| declared.local(local));
            let here = types.expr(expr);
            if declared.is_some_and(|declared| declared != here)
                && !self.typeck().tcx.is_error(here)
            {
                markdown.push_str(&format!("\n\nHere: `{}`", self.show(here)));
            }
        }
        if let Target::Def(def) = occurrence.target
            && let Some(docs) = self.docs(def)
        {
            markdown.push_str("\n\n---\n\n");
            markdown.push_str(&docs);
        }
        Hover {
            span: occurrence.span,
            markdown,
        }
    }

    /// Hovering over `self` shows its type.
    fn hover_self(&self, offset: u32) -> Option<Hover> {
        for (body_id, body) in self.hir().bodies() {
            for (expr_id, expr) in body.exprs() {
                let span = expr.span;
                if !matches!(expr.kind, ExprKind::SelfRef)
                    || span.file() != self.fa.file
                    || !(span.start() <= offset && offset <= span.end())
                {
                    continue;
                }
                let ty = self.typeck().body(body_id)?.expr(expr_id);
                return Some(Hover {
                    span,
                    markdown: code_block(&format!("self: {}", self.show(ty))),
                });
            }
        }
        None
    }
}

fn code_block(code: &str) -> String {
    format!("```mooncake\n{code}\n```")
}
