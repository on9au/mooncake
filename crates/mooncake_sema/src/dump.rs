//! A readable rendering of one file's HIR, for snapshot tests.
//!
//! Every name is printed with what it resolved to: `local x#0` for a local, `fn print
//! (prelude.d.mc)` for a definition from another file, `error` for a name that didn't resolve.

use std::fmt::Write;

use mooncake_span::{FileId, SourceDb};

use crate::hir::{
    AssignOp, AttrArg, Body, BodyRoot, ClassModifier, DefId, DefKind, ExprId, ExprKind, ForPat,
    Hir, Literal, MethodModifier, Operator, Param, Res, StmtId, StmtKind, StrPart, TypeRef,
    UnaryOp, Visibility, WhenCond,
};

/// Renders the definitions and bodies of `file`, one node per line, indented by depth.
///
/// # Panics
///
/// Panics if `file` isn't part of `hir`.
pub fn dump_file(db: &SourceDb, hir: &Hir, file: FileId) -> String {
    let mut dumper = Dumper {
        db,
        hir,
        file,
        out: String::new(),
    };
    let entry = hir
        .files()
        .iter()
        .find(|f| f.file == file)
        .unwrap_or_else(|| panic!("{file:?} was not resolved"));
    for &item in &entry.items {
        dumper.def(item, 0);
    }
    if let Some(script) = entry.script {
        dumper.line(0, "script");
        dumper.body(hir.body(script), 1);
    }
    dumper.out
}

struct Dumper<'a> {
    db: &'a SourceDb,
    hir: &'a Hir,
    file: FileId,
    out: String,
}

impl Dumper<'_> {
    fn line(&mut self, depth: usize, text: &str) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    // ---- definitions ----------------------------------------------------------------------

    fn def(&mut self, id: DefId, depth: usize) {
        let def = self.hir.def(id);
        let mut flags = Vec::new();
        if def.visibility == Visibility::Public && self.is_user_file() {
            flags.push("pub");
        }
        match &def.kind {
            DefKind::Fn(f) => {
                flags.extend(match f.modifier {
                    MethodModifier::None => None,
                    MethodModifier::Open => Some("open"),
                    MethodModifier::Abstract => Some("abstract"),
                    MethodModifier::Final => Some("final"),
                });
                if f.is_static {
                    flags.push("static");
                }
                // An extern function's `@yields` already shows among its attributes.
                if f.yields && f.origin == crate::hir::Origin::User {
                    flags.push("yields");
                }
                let header = format!(
                    "{}fn {}{}{}",
                    self.attrs(&f.attrs),
                    def.name,
                    self.type_params(&f.type_params),
                    self.signature(f.self_param.is_some(), &f.params, f.ret.as_ref()),
                );
                self.line(depth, &with_flags(header, &flags));
                if let Some(body) = f.body {
                    self.body(self.hir.body(body), depth + 1);
                }
            }
            DefKind::Class(class) => {
                flags.extend(match class.modifier {
                    ClassModifier::Final => None,
                    ClassModifier::Open => Some("open"),
                    ClassModifier::Abstract => Some("abstract"),
                    ClassModifier::Sealed => Some("sealed"),
                });
                if class.scoped {
                    flags.push("scoped");
                }
                let keyword = if self.is_user_file() {
                    "class"
                } else {
                    "extern class"
                };
                let mut header = format!(
                    "{}{keyword} {}{}",
                    self.attrs(&class.attrs),
                    def.name,
                    self.type_params(&class.type_params)
                );
                if let Some(superclass) = &class.superclass {
                    write!(header, " : {}", self.ty(superclass)).expect("writing to a String");
                }
                if class.origin == crate::hir::Origin::Extern {
                    // Extern classes are open to the engine's own subclasses.
                    flags.retain(|f| *f != "open");
                }
                self.line(depth, &with_flags(header, &flags));
                if !class.ctor_params.is_empty() {
                    let params: Vec<String> = class
                        .ctor_params
                        .iter()
                        .map(|p| {
                            let field = if p.field.is_some() { " (field)" } else { "" };
                            format!(
                                "{}{}: {}{field}",
                                self.attrs(&p.attrs),
                                p.name,
                                self.ty(&p.ty)
                            )
                        })
                        .collect();
                    self.line(depth + 1, &format!("ctor params {}", params.join(", ")));
                }
                for &field in &class.fields {
                    self.def(field, depth + 1);
                }
                for &member in &class.members {
                    self.def(member, depth + 1);
                }
                if let Some(ctor) = class.ctor
                    && !is_empty_ctor(self.hir.body(ctor))
                {
                    self.line(depth + 1, "ctor");
                    self.body(self.hir.body(ctor), depth + 2);
                }
            }
            DefKind::Interface(interface) => {
                let mut header = format!("interface {}", def.name);
                if !interface.supers.is_empty() {
                    let supers: Vec<String> = interface
                        .supers
                        .iter()
                        .map(|&(sup, _)| self.hir.path(sup))
                        .collect();
                    write!(header, " : {}", supers.join(", ")).expect("writing to a String");
                }
                self.line(depth, &with_flags(header, &flags));
                for &method in &interface.methods {
                    self.def(method, depth + 1);
                }
            }
            DefKind::Impl(imp) => {
                let target = imp
                    .target
                    .map_or_else(|| "{error}".to_owned(), |t| self.hir.path(t));
                let header = match imp.contract {
                    Some((contract, _)) => format!("impl {} for {target}", self.hir.path(contract)),
                    None => format!("impl {target}"),
                };
                self.line(depth, &header);
                for &method in &imp.methods {
                    self.def(method, depth + 1);
                }
            }
            DefKind::Field(field) => {
                if field.is_static {
                    flags.push("static");
                }
                let keyword = if field.mutable { "let mut" } else { "let" };
                let header = format!(
                    "{}{keyword} {}: {}",
                    self.attrs(&field.attrs),
                    def.name,
                    self.ty(&field.ty)
                );
                self.line(depth, &with_flags(header, &flags));
            }
            DefKind::Global(global) => {
                let keyword = if global.mutable { "let mut" } else { "let" };
                let header = format!(
                    "{}{keyword} {}: {}",
                    self.attrs(&global.attrs),
                    def.name,
                    self.ty(&global.ty)
                );
                self.line(depth, &header);
            }
            DefKind::Namespace(ns) => {
                let header = format!("{}namespace {}", self.attrs(&ns.attrs), def.name);
                self.line(depth, &header);
                for &member in &ns.members {
                    self.def(member, depth + 1);
                }
            }
            DefKind::TypeParam { .. } => self.line(depth, &format!("type param {}", def.name)),
            DefKind::Constructor(ctor) => {
                let header = format!(
                    "{}constructor{}",
                    self.attrs(&ctor.attrs),
                    self.signature(false, &ctor.params, None)
                );
                self.line(depth, &header);
            }
            DefKind::Operator(op) => {
                let symbol = match op.op {
                    Some(Operator::Add) => "+",
                    Some(Operator::Sub) => "-",
                    Some(Operator::Mul) => "*",
                    Some(Operator::Div) => "/",
                    Some(Operator::Rem) => "%",
                    Some(Operator::Eq) => "==",
                    Some(Operator::Lt) => "<",
                    Some(Operator::Le) => "<=",
                    None => "{error}",
                };
                let header = format!(
                    "{}operator {symbol}{}",
                    self.attrs(&op.attrs),
                    self.signature(false, &op.params, op.ret.as_ref())
                );
                self.line(depth, &header);
            }
        }
    }

    fn is_user_file(&self) -> bool {
        !self.db.name(self.file).ends_with(".d.mc")
    }

    fn signature(&self, has_self: bool, params: &[Param], ret: Option<&TypeRef>) -> String {
        let mut parts = Vec::new();
        if has_self {
            parts.push("self".to_owned());
        }
        for param in params {
            let dots = if param.variadic { ".." } else { "" };
            let mut text = format!("{dots}{}: {}", param.name, self.ty(&param.ty));
            if let Some(default) = &param.default {
                let minus = if default.negative { "-" } else { "" };
                write!(text, " = {minus}{}", source_literal(&default.value))
                    .expect("writing to a String");
            }
            parts.push(text);
        }
        let mut text = format!("({})", parts.join(", "));
        if let Some(ret) = ret {
            write!(text, " -> {}", self.ty(ret)).expect("writing to a String");
        }
        text
    }

    fn type_params(&self, params: &[DefId]) -> String {
        if params.is_empty() {
            return String::new();
        }
        let names: Vec<&str> = params
            .iter()
            .map(|&p| self.hir.def(p).name.as_str())
            .collect();
        format!("<{}>", names.join(", "))
    }

    fn attrs(&self, attrs: &[crate::hir::Attr]) -> String {
        attrs
            .iter()
            .map(|attr| {
                let args: Vec<String> = attr
                    .args
                    .iter()
                    .map(|arg| match arg {
                        AttrArg::Path(segments) => segments.join("."),
                        AttrArg::Literal(value) => source_literal(value),
                    })
                    .collect();
                if args.is_empty() {
                    format!("@{} ", attr.name)
                } else {
                    format!("@{}({}) ", attr.name, args.join(", "))
                }
            })
            .collect()
    }

    fn ty(&self, ty: &TypeRef) -> String {
        match ty {
            TypeRef::Path { def, args, .. } => {
                let name = match self.hir.def(*def).kind {
                    DefKind::TypeParam { .. } => self.hir.def(*def).name.clone(),
                    _ => self.hir.path(*def),
                };
                if args.is_empty() {
                    name
                } else {
                    let args: Vec<String> = args.iter().map(|a| self.ty(a)).collect();
                    format!("{name}<{}>", args.join(", "))
                }
            }
            TypeRef::Nullable { inner, .. } => format!("{}?", self.ty(inner)),
            TypeRef::Fn {
                params,
                ret,
                yields,
                ..
            } => {
                let params: Vec<String> = params.iter().map(|p| self.ty(p)).collect();
                let yields = if *yields { " yields" } else { "" };
                let ret = ret
                    .as_ref()
                    .map(|ret| format!(" -> {}", self.ty(ret)))
                    .unwrap_or_default();
                format!("fn({}){yields}{ret}", params.join(", "))
            }
            TypeRef::Spread { def, .. } => format!("..{}", self.hir.def(*def).name),
            TypeRef::Error { .. } => "{error}".to_owned(),
        }
    }

    /// A definition referred to from code: its kind and path, and its file when that's another.
    fn def_ref(&self, def: DefId) -> String {
        let kind = self.hir.def(def).kind.describe();
        let path = self.hir.path(def);
        let file = self.hir.def(def).span.file();
        if file == self.file {
            format!("{kind} {path}")
        } else {
            format!("{kind} {path} ({})", self.db.name(file))
        }
    }

    // ---- bodies ---------------------------------------------------------------------------

    fn body(&mut self, body: &Body, depth: usize) {
        match &body.root {
            BodyRoot::Block(root) => self.expr(body, *root, depth),
            BodyRoot::Ctor(ctor) => {
                if let Some(until) = ctor.until {
                    self.line(depth, "until");
                    self.expr(body, until, depth + 1);
                }
                if let Some(call) = ctor.super_call {
                    self.line(depth, "super call");
                    self.expr(body, call, depth + 1);
                }
                for &(field, init) in &ctor.field_inits {
                    self.line(depth, &format!("init field {}", self.hir.def(field).name));
                    self.expr(body, init, depth + 1);
                }
                for &init in &ctor.inits {
                    self.line(depth, "init");
                    self.expr(body, init, depth + 1);
                }
            }
            BodyRoot::Missing => self.line(depth, "missing"),
        }
    }

    fn local(body: &Body, local: crate::hir::LocalId) -> String {
        format!("{}#{}", body.local(local).name, local.index())
    }

    fn stmt(&mut self, body: &Body, id: StmtId, depth: usize) {
        match &body.stmt(id).kind {
            StmtKind::Let { local, ty, init } => {
                let keyword = if body.local(*local).mutable {
                    "let mut"
                } else {
                    "let"
                };
                let annotation = ty
                    .as_ref()
                    .map(|ty| format!(": {}", self.ty(ty)))
                    .unwrap_or_default();
                let note = if body.local(*local).assigned_by_lambda {
                    " (assigned by a lambda)"
                } else {
                    ""
                };
                self.line(
                    depth,
                    &format!(
                        "{keyword} {}{annotation} ={note}",
                        Self::local(body, *local)
                    ),
                );
                self.expr(body, *init, depth + 1);
            }
            StmtKind::Assign { target, op, value } => {
                let op = match op {
                    AssignOp::Assign => "=",
                    AssignOp::Add => "+=",
                    AssignOp::Sub => "-=",
                    AssignOp::Mul => "*=",
                    AssignOp::Div => "/=",
                    AssignOp::Rem => "%=",
                };
                self.line(depth, &format!("assign {op}"));
                self.expr(body, *target, depth + 1);
                self.expr(body, *value, depth + 1);
            }
            StmtKind::While { cond, body: block } => {
                self.line(depth, "while");
                self.expr(body, *cond, depth + 1);
                self.expr(body, *block, depth + 1);
            }
            StmtKind::For {
                pat,
                iterable,
                body: block,
            } => {
                let pat = match pat {
                    ForPat::Single(local) => Self::local(body, *local),
                    ForPat::Tuple(locals) => {
                        let names: Vec<String> =
                            locals.iter().map(|&l| Self::local(body, l)).collect();
                        format!("({})", names.join(", "))
                    }
                    ForPat::Missing => "{missing}".to_owned(),
                };
                self.line(depth, &format!("for {pat} in"));
                self.expr(body, *iterable, depth + 1);
                self.expr(body, *block, depth + 1);
            }
            StmtKind::Expr(expr) => {
                self.line(depth, "expr");
                self.expr(body, *expr, depth + 1);
            }
            StmtKind::Scope { until, body: block } => {
                self.line(depth, "scope");
                if let Some(until) = until {
                    self.line(depth + 1, "until");
                    self.expr(body, *until, depth + 2);
                }
                self.expr(body, *block, depth + 1);
            }
            StmtKind::On { signal, listener } => {
                self.line(depth, "on");
                self.expr(body, *signal, depth + 1);
                self.expr(body, *listener, depth + 1);
            }
            StmtKind::Defer(lambda) => {
                self.line(depth, "defer");
                self.expr(body, *lambda, depth + 1);
            }
        }
    }

    fn expr(&mut self, body: &Body, id: ExprId, depth: usize) {
        let type_args = |dumper: &Self, args: &[TypeRef]| {
            if args.is_empty() {
                String::new()
            } else {
                let args: Vec<String> = args.iter().map(|a| dumper.ty(a)).collect();
                format!("::<{}>", args.join(", "))
            }
        };
        match &body.expr(id).kind {
            ExprKind::Missing => self.line(depth, "missing"),
            ExprKind::Literal(value) => self.line(depth, &literal(value)),
            ExprKind::String(parts) => {
                self.line(depth, "string");
                for part in parts {
                    match part {
                        StrPart::Text(text) => self.line(depth + 1, &format!("text {text:?}")),
                        StrPart::Expr(expr) => self.expr(body, *expr, depth + 1),
                    }
                }
            }
            ExprKind::Path {
                res,
                type_args: args,
            } => {
                let target = match res {
                    Res::Local(local) => format!("local {}", Self::local(body, *local)),
                    Res::ScriptConst { script, local } => {
                        let script = self.hir.body(*script);
                        format!("script const {}", Self::local(script, *local))
                    }
                    Res::Def(def) => self.def_ref(*def),
                    Res::Error => "error".to_owned(),
                };
                let args = type_args(self, args);
                self.line(depth, &format!("{target}{args}"));
            }
            ExprKind::SelfRef => self.line(depth, "self"),
            ExprKind::Super => self.line(depth, "super"),
            ExprKind::Field {
                base,
                name,
                safe,
                type_args: args,
                ..
            } => {
                let dot = if *safe { "?." } else { "." };
                let args = type_args(self, args);
                self.line(depth, &format!("field {dot}{name}{args}"));
                self.expr(body, *base, depth + 1);
            }
            ExprKind::Call { callee, args } => {
                self.line(depth, "call");
                self.expr(body, *callee, depth + 1);
                for &arg in args {
                    self.expr(body, arg, depth + 1);
                }
            }
            ExprKind::Index { base, index } => {
                self.line(depth, "index");
                self.expr(body, *base, depth + 1);
                self.expr(body, *index, depth + 1);
            }
            ExprKind::Try(expr) => {
                self.line(depth, "try");
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::NonNull(expr) => {
                self.line(depth, "non-null");
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::Unary { op, expr } => {
                let op = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                self.line(depth, &format!("unary {op}"));
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::Await(expr) => {
                self.line(depth, "await");
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::Own(expr) => {
                self.line(depth, "own");
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.line(depth, &format!("binary {}", op.as_str()));
                self.expr(body, *lhs, depth + 1);
                self.expr(body, *rhs, depth + 1);
            }
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let op = if *inclusive { "..=" } else { ".." };
                self.line(depth, &format!("range {op}"));
                self.expr(body, *start, depth + 1);
                self.expr(body, *end, depth + 1);
            }
            ExprKind::Is { expr, ty, negated } => {
                let op = if *negated { "!is" } else { "is" };
                self.line(depth, &format!("{op} {}", self.ty(ty)));
                self.expr(body, *expr, depth + 1);
            }
            ExprKind::Array(elements) => {
                self.line(depth, "array");
                for &element in elements {
                    self.expr(body, element, depth + 1);
                }
            }
            ExprKind::Block { stmts, tail } => {
                self.line(depth, "block");
                for &stmt in stmts {
                    self.stmt(body, stmt, depth + 1);
                }
                if let Some(tail) = tail {
                    self.expr(body, *tail, depth + 1);
                }
            }
            ExprKind::If {
                cond,
                then,
                else_branch,
            } => {
                self.line(depth, "if");
                self.expr(body, *cond, depth + 1);
                self.expr(body, *then, depth + 1);
                if let Some(else_branch) = else_branch {
                    self.expr(body, *else_branch, depth + 1);
                }
            }
            ExprKind::When { subject, arms } => {
                self.line(depth, "when");
                if let Some(subject) = subject {
                    self.expr(body, *subject, depth + 1);
                }
                for arm in arms {
                    self.line(depth + 1, "arm");
                    for cond in &arm.conds {
                        match cond {
                            WhenCond::Else => self.line(depth + 2, "else"),
                            WhenCond::Is { ty, negated } => {
                                let op = if *negated { "!is" } else { "is" };
                                self.line(depth + 2, &format!("{op} {}", self.ty(ty)));
                            }
                            WhenCond::Expr(expr) => self.expr(body, *expr, depth + 2),
                        }
                    }
                    self.line(depth + 2, "=>");
                    self.expr(body, arm.body, depth + 3);
                }
            }
            ExprKind::Specialize { subject, arms } => {
                self.line(depth, "specialize");
                self.expr(body, *subject, depth + 1);
                for arm in arms {
                    let header = match &arm.ty {
                        Some(ty) => format!("arm is {}", self.ty(ty)),
                        None => "arm else".to_owned(),
                    };
                    self.line(depth + 1, &header);
                    self.expr(body, arm.body, depth + 2);
                }
            }
            ExprKind::Return(value) => {
                self.line(depth, "return");
                if let Some(value) = value {
                    self.expr(body, *value, depth + 1);
                }
            }
            ExprKind::Break => self.line(depth, "break"),
            ExprKind::Continue => self.line(depth, "continue"),
            ExprKind::Lambda {
                params,
                ret,
                body: lambda_body,
            } => {
                let params: Vec<String> = params
                    .iter()
                    .map(|param| {
                        let annotation = param
                            .ty
                            .as_ref()
                            .map(|ty| format!(": {}", self.ty(ty)))
                            .unwrap_or_default();
                        format!("{}{annotation}", Self::local(body, param.local))
                    })
                    .collect();
                let ret = ret
                    .as_ref()
                    .map(|ret| format!(" -> {}", self.ty(ret)))
                    .unwrap_or_default();
                self.line(depth, &format!("lambda |{}|{ret}", params.join(", ")));
                self.expr(body, *lambda_body, depth + 1);
            }
        }
    }
}

fn with_flags(header: String, flags: &[&str]) -> String {
    if flags.is_empty() {
        header
    } else {
        format!("{header} [{}]", flags.join(" "))
    }
}

fn literal(value: &Literal) -> String {
    match value {
        Literal::Int(text) => format!("int {text}"),
        Literal::Number(text) => format!("number {text}"),
        Literal::String(text) => format!("string {text:?}"),
        Literal::Bool(value) => value.to_string(),
        Literal::Nil => "nil".to_owned(),
    }
}

/// A literal as it would be written in source, for signatures and attributes.
fn source_literal(value: &Literal) -> String {
    match value {
        Literal::Int(text) | Literal::Number(text) => text.clone(),
        Literal::String(text) => format!("{text:?}"),
        Literal::Bool(value) => value.to_string(),
        Literal::Nil => "nil".to_owned(),
    }
}

fn is_empty_ctor(body: &Body) -> bool {
    match &body.root {
        BodyRoot::Ctor(ctor) => {
            ctor.until.is_none()
                && ctor.super_call.is_none()
                && ctor.field_inits.is_empty()
                && ctor.inits.is_empty()
        }
        _ => false,
    }
}
