//! How definitions read in hovers and completion details: their signatures, as mooncake
//! source, and their doc comments.

use mooncake_sema::hir::{
    AttrArg, ClassModifier, DefId, DefKind, DefaultValue, Hir, Literal, LocalKind, Operator, Param,
    TypeRef,
};
use mooncake_syntax::{SyntaxKind, SyntaxNode};
use rowan::{NodeOrToken, TextSize};

use crate::index::Target;
use crate::world::Ctx;

impl Ctx<'_> {
    /// The signature of a target, with the class or namespace holding it on the line before.
    pub(crate) fn signature(&self, target: Target) -> String {
        match target {
            Target::Def(def) => {
                let mut out = String::new();
                if let Some(container) = self.container(def) {
                    out.push_str(&container);
                    out.push('\n');
                }
                out.push_str(&self.def_signature(def));
                out
            }
            Target::Local(body, local) => {
                let local_def = self.hir().body(body).local(local);
                let ty = self
                    .typeck()
                    .body(body)
                    .map(|types| self.show(types.local(local)))
                    .unwrap_or_else(|| "{unknown}".to_owned());
                let name = &local_def.name;
                match local_def.kind {
                    LocalKind::Let if local_def.mutable => format!("let mut {name}: {ty}"),
                    LocalKind::Let => format!("let {name}: {ty}"),
                    LocalKind::CtorParam if local_def.mutable => format!("let mut {name}: {ty}"),
                    LocalKind::Param
                    | LocalKind::CtorParam
                    | LocalKind::For
                    | LocalKind::LambdaParam => format!("{name}: {ty}"),
                }
            }
        }
    }

    /// The type's name as mooncake writes it.
    pub(crate) fn show(&self, ty: mooncake_sema::ty::TyId) -> String {
        self.typeck().tcx.display(self.hir(), ty)
    }

    /// The class, interface or namespace a definition belongs to, as a path.
    fn container(&self, def: DefId) -> Option<String> {
        let hir = self.hir();
        let parent = hir.def(def).parent?;
        let path = match &hir.def(parent).kind {
            DefKind::Impl(imp) => hir.path(imp.target?),
            DefKind::Class(_) | DefKind::Interface(_) | DefKind::Namespace(_) => hir.path(parent),
            _ => return None,
        };
        Some(path)
    }

    /// A definition's declaration, without its body.
    pub(crate) fn def_signature(&self, def: DefId) -> String {
        let hir = self.hir();
        let d = hir.def(def);
        let name = &d.name;
        let ty = |ty: &TypeRef| type_ref(hir, ty);
        let mut out = String::new();
        let attrs = match &d.kind {
            DefKind::Fn(f) => &f.attrs[..],
            DefKind::Class(c) => &c.attrs[..],
            DefKind::Field(f) => &f.attrs[..],
            DefKind::Global(g) => &g.attrs[..],
            DefKind::Namespace(n) => &n.attrs[..],
            DefKind::Constructor(c) => &c.attrs[..],
            DefKind::Operator(o) => &o.attrs[..],
            _ => &[],
        };
        // `@thread_safety` describes the engine, not how to use the member.
        for attr in attrs.iter().filter(|a| a.name != "thread_safety") {
            out.push('@');
            out.push_str(&attr.name);
            if !attr.args.is_empty() {
                let args: Vec<String> = attr
                    .args
                    .iter()
                    .map(|arg| match arg {
                        AttrArg::Path(segments) => segments.join("."),
                        AttrArg::Literal(lit) => literal(lit),
                    })
                    .collect();
                out.push_str(&format!("({})", args.join(", ")));
            }
            out.push('\n');
        }
        match &d.kind {
            DefKind::Fn(f) => {
                if f.is_static && d.parent.is_some() && !f.is_method() {
                    out.push_str("static ");
                }
                out.push_str("fn ");
                out.push_str(name);
                out.push_str(&type_params(hir, &f.type_params));
                let mut params: Vec<String> = Vec::new();
                if f.self_param.is_some() {
                    params.push("self".to_owned());
                }
                params.extend(f.params.iter().map(|p| param(hir, p)));
                out.push_str(&format!("({})", params.join(", ")));
                if f.yields {
                    out.push_str(" yields");
                }
                if let Some(ret) = &f.ret {
                    out.push_str(" -> ");
                    out.push_str(&ty(ret));
                }
            }
            DefKind::Class(c) => {
                match c.modifier {
                    ClassModifier::Open => out.push_str("open "),
                    ClassModifier::Abstract => out.push_str("abstract "),
                    ClassModifier::Sealed => out.push_str("sealed "),
                    ClassModifier::Final => {}
                }
                out.push_str("class ");
                out.push_str(name);
                out.push_str(&type_params(hir, &c.type_params));
                if !c.ctor_params.is_empty() {
                    let params: Vec<String> = c
                        .ctor_params
                        .iter()
                        .map(|p| {
                            let field = p.field.map(|f| hir.def(f));
                            let prefix = match field.map(|f| &f.kind) {
                                Some(DefKind::Field(f)) if f.mutable => "let mut ",
                                Some(DefKind::Field(_)) => "let ",
                                _ => "",
                            };
                            format!("{prefix}{}: {}", p.name, ty(&p.ty))
                        })
                        .collect();
                    out.push_str(&format!("({})", params.join(", ")));
                }
                if let Some(sup) = &c.superclass {
                    out.push_str(": ");
                    out.push_str(&ty(sup));
                }
            }
            DefKind::Interface(i) => {
                out.push_str("interface ");
                out.push_str(name);
                if !i.supers.is_empty() {
                    let supers: Vec<String> = i.supers.iter().map(|&(s, _)| hir.path(s)).collect();
                    out.push_str(": ");
                    out.push_str(&supers.join(", "));
                }
            }
            DefKind::Impl(imp) => {
                out.push_str("impl ");
                if let Some((contract, _)) = imp.contract {
                    out.push_str(&hir.path(contract));
                    out.push_str(" for ");
                }
                if let Some(target) = imp.target {
                    out.push_str(&hir.path(target));
                }
            }
            DefKind::Field(f) => {
                if f.is_static {
                    out.push_str("static ");
                }
                out.push_str(if f.mutable { "let mut " } else { "let " });
                out.push_str(&format!("{name}: {}", ty(&f.ty)));
            }
            DefKind::Global(g) => {
                out.push_str(if g.mutable { "let mut " } else { "let " });
                out.push_str(&format!("{name}: {}", ty(&g.ty)));
            }
            DefKind::Namespace(ns) if ns.module.is_some() => {
                out.push_str(&format!("module {name}"));
            }
            DefKind::Namespace(_) => out.push_str(&format!("namespace {name}")),
            DefKind::TypeParam { pack } => {
                if *pack {
                    out.push_str("..");
                }
                out.push_str(name);
            }
            DefKind::Constructor(c) => {
                let params: Vec<String> = c.params.iter().map(|p| param(hir, p)).collect();
                out.push_str(&format!("constructor({})", params.join(", ")));
            }
            DefKind::Operator(o) => {
                let op = o.op.map_or("?", operator);
                let params: Vec<String> = o.params.iter().map(|p| param(hir, p)).collect();
                out.push_str(&format!("operator {op}({})", params.join(", ")));
                if let Some(ret) = &o.ret {
                    out.push_str(" -> ");
                    out.push_str(&ty(ret));
                }
            }
        }
        out
    }

    /// A definition's doc comment (`///` lines), without the slashes.
    pub(crate) fn docs(&self, def: DefId) -> Option<String> {
        let span = self.hir().def(def).span;
        let root = self.parse_of(span.file())?.syntax();
        let token = root
            .token_at_offset(TextSize::from(span.start()))
            .right_biased()?;
        let item = token.parent_ancestors().find(|n| is_documented(n.kind()))?;
        let mut lines = leading_docs(&item);
        if lines.is_empty() {
            return None;
        }
        lines.reverse();
        Some(lines.join("\n"))
    }
}

/// Whether a function is called on a value: it takes `self`, or it's a non-`static` member of
/// an extern class, which declaration files write without `self`.
pub(crate) fn is_method(hir: &Hir, def: DefId) -> bool {
    let d = hir.def(def);
    let DefKind::Fn(f) = &d.kind else {
        return false;
    };
    f.is_method()
        || (!f.is_static
            && d.parent
                .is_some_and(|p| matches!(hir.def(p).kind, DefKind::Class(_))))
}

/// The node kinds a doc comment can document.
fn is_documented(kind: SyntaxKind) -> bool {
    use SyntaxKind::*;
    matches!(
        kind,
        FnDecl
            | ClassDecl
            | InterfaceDecl
            | FieldDecl
            | CtorParam
            | ExternClass
            | ExternFn
            | ExternLet
            | ExternNamespace
            | ExternConstructor
            | ExternOperator
            | LetStmt
    )
}

/// The doc comment lines before `item`, last line first. The parser puts trivia between nodes,
/// so they're the item's previous siblings; any at the start of the item count too.
fn leading_docs(item: &SyntaxNode) -> Vec<String> {
    let mut lines = Vec::new();
    let mut inside: Vec<String> = item
        .children_with_tokens()
        .take_while(|el| el.kind().is_trivia())
        .filter_map(|el| el.into_token())
        .filter(|t| t.kind() == SyntaxKind::DocComment)
        .map(|t| doc_line(t.text()))
        .collect();
    inside.reverse();
    lines.extend(inside);
    let mut current = item.prev_sibling_or_token();
    while let Some(element) = current {
        match &element {
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::DocComment => {
                lines.push(doc_line(token.text()));
            }
            NodeOrToken::Token(token) if token.kind() == SyntaxKind::Whitespace => {
                // A blank line ends the comment.
                if token.text().matches('\n').count() > 1 {
                    break;
                }
            }
            _ => break,
        }
        current = element.prev_sibling_or_token();
    }
    lines
}

fn doc_line(text: &str) -> String {
    let text = text.strip_prefix("///").unwrap_or(text);
    let text = text.strip_prefix(' ').unwrap_or(text);
    text.trim_end().to_owned()
}

/// A type as written in source.
pub(crate) fn type_ref(hir: &Hir, ty: &TypeRef) -> String {
    match ty {
        TypeRef::Path { def, args, .. } => {
            let name = hir.def(*def).name.clone();
            if args.is_empty() {
                name
            } else {
                let args: Vec<String> = args.iter().map(|a| type_ref(hir, a)).collect();
                format!("{name}<{}>", args.join(", "))
            }
        }
        TypeRef::Nullable { inner, .. } => match **inner {
            TypeRef::Fn { .. } => format!("({})?", type_ref(hir, inner)),
            _ => format!("{}?", type_ref(hir, inner)),
        },
        TypeRef::Fn {
            params,
            ret,
            yields,
            ..
        } => {
            let params: Vec<String> = params.iter().map(|p| type_ref(hir, p)).collect();
            let mut out = format!("fn({})", params.join(", "));
            if *yields {
                out.push_str(" yields");
            }
            if let Some(ret) = ret {
                out.push_str(" -> ");
                out.push_str(&type_ref(hir, ret));
            }
            out
        }
        TypeRef::Spread { def, .. } => format!("..{}", hir.def(*def).name),
        TypeRef::Error { .. } => "{unknown}".to_owned(),
    }
}

fn type_params(hir: &Hir, params: &[DefId]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let params: Vec<String> = params
        .iter()
        .map(|&p| match hir.def(p).kind {
            DefKind::TypeParam { pack: true } => format!("..{}", hir.def(p).name),
            _ => hir.def(p).name.clone(),
        })
        .collect();
    format!("<{}>", params.join(", "))
}

fn param(hir: &Hir, p: &Param) -> String {
    let mut out = String::new();
    if p.variadic {
        out.push_str("..");
    }
    out.push_str(&format!("{}: {}", p.name, type_ref(hir, &p.ty)));
    if let Some(DefaultValue { negative, value }) = &p.default {
        out.push_str(" = ");
        if *negative {
            out.push('-');
        }
        out.push_str(&literal(value));
    }
    out
}

fn literal(lit: &Literal) -> String {
    match lit {
        Literal::Int(text) | Literal::Number(text) => text.clone(),
        Literal::String(text) => format!("{text:?}"),
        Literal::Bool(value) => value.to_string(),
        Literal::Nil => "nil".to_owned(),
    }
}

fn operator(op: Operator) -> &'static str {
    match op {
        Operator::Add => "+",
        Operator::Sub => "-",
        Operator::Mul => "*",
        Operator::Div => "/",
        Operator::Rem => "%",
        Operator::Eq => "==",
        Operator::Lt => "<",
        Operator::Le => "<=",
    }
}
