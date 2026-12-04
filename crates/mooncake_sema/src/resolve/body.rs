//! Pass 3: function, constructor and script bodies, with every name resolved.

use mooncake_span::{Diagnostic, FileId, Span};
use mooncake_syntax::ast::{self, AstNode};
use mooncake_syntax::{SyntaxKind, SyntaxToken};

use super::{FnContext, Pending, Resolver, TypeScope, name_of, node_span, token_span};
use crate::codes::{
    INVALID_SUPER, IS_WITHOUT_SUBJECT, LOOP_CONTROL_OUTSIDE_LOOP, MISSING_FAST_PATH, NOT_A_VALUE,
    SELF_UNAVAILABLE, UNKNOWN_MEMBER, UNKNOWN_NAME,
};
use crate::hir::{
    AssignOp, BinaryOp, Body, BodyId, BodyOwner, BodyRoot, CtorBody, DefId, DefKind, Expr, ExprId,
    ExprKind, ForPat, LambdaParam, Literal, Local, LocalId, LocalKind, Res, SpecializeArm, Stmt,
    StmtId, StmtKind, StrPart, TypeRef, UnaryOp, WhenArm, WhenCond,
};

impl Resolver<'_> {
    pub(super) fn lower_bodies(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        // Scripts first, so items can refer to their constant `let`s (Q63).
        for work in &pending {
            if let Pending::Script { file, stmts } = work {
                self.lower_script(*file, stmts);
            }
        }
        for work in &pending {
            match work {
                Pending::Fn {
                    def,
                    node,
                    file,
                    context,
                } => {
                    if let Some(block) = node.body() {
                        self.lower_fn(*def, &block, *file, *context);
                    }
                }
                Pending::Class { def, node, file } => self.lower_ctor(*def, node, *file),
                Pending::Script { .. }
                | Pending::Interface { .. }
                | Pending::Impl { .. }
                | Pending::Extern { .. } => {}
            }
        }
        self.pending = pending;
    }

    fn lower_fn(&mut self, def: DefId, block: &ast::Block, file: FileId, context: FnContext) {
        let DefKind::Fn(f) = &self.hir.def(def).kind else {
            return;
        };
        let params: Vec<(String, Span)> =
            f.params.iter().map(|p| (p.name.clone(), p.span)).collect();
        let has_self = f.self_param.is_some();
        let class = match context {
            FnContext::Impl => self.impl_target_of(def),
            FnContext::TopLevel | FnContext::Interface => None,
        };
        let type_scope = self.fn_type_scope(def, file);
        let this = match context {
            FnContext::TopLevel => This::TopLevelFn,
            _ if has_self => This::Available,
            _ => This::AssociatedFn,
        };

        let mut lowerer = Lowerer::new(self, file, BodyOwner::Fn(def), this, class, true);
        lowerer.type_scope = type_scope;
        for (name, span) in params {
            let local = lowerer.add_local(name, span, false, LocalKind::Param);
            lowerer.body.params.push(local);
        }
        let root = lowerer.block(block);
        lowerer.body.root = BodyRoot::Block(root);
        let body = lowerer.finish();
        if let DefKind::Fn(f) = &mut self.hir.def_mut(def).kind {
            f.body = Some(body);
        }
    }

    fn lower_ctor(&mut self, class: DefId, node: &ast::ClassDecl, file: FileId) {
        let DefKind::Class(c) = &self.hir.def(class).kind else {
            return;
        };
        let params: Vec<(String, Span)> = c
            .ctor_params
            .iter()
            .map(|p| (p.name.clone(), p.span))
            .collect();
        let fields = c.fields.clone();
        let superclass = c.superclass.clone();

        let mut lowerer = Lowerer::new(
            self,
            file,
            BodyOwner::Ctor(class),
            This::FieldPhase,
            Some(class),
            true,
        );
        lowerer.type_scope = TypeScope::Source {
            file,
            owners: vec![class],
        };
        for (name, span) in params {
            let local = lowerer.add_local(name, span, false, LocalKind::CtorParam);
            lowerer.body.params.push(local);
        }

        // `scoped(until: e)`: bound before anything else runs, so it sees only the parameters.
        let until = node.until().map(|clause| {
            let at = node_span(file, clause.syntax());
            lowerer.expr_or_missing(clause.expr(), at)
        });

        let super_call = node.super_call().map(|call| {
            let span = node_span(file, call.syntax());
            let (res, callee_span) = match &superclass {
                Some(TypeRef::Path { def, span, .. }) => (Res::Def(*def), *span),
                Some(
                    TypeRef::Nullable { span, .. }
                    | TypeRef::Fn { span, .. }
                    | TypeRef::Spread { span, .. }
                    | TypeRef::Error { span },
                ) => (Res::Error, *span),
                None => (Res::Error, span),
            };
            let callee = lowerer.add_expr(
                ExprKind::Path {
                    res,
                    type_args: Vec::new(),
                },
                callee_span,
            );
            let args = lowerer.args(call.args());
            lowerer.add_expr(ExprKind::Call { callee, args }, span)
        });

        let mut field_inits = Vec::new();
        for decl in node.body().into_iter().flat_map(|body| body.fields()) {
            let at = node_span(file, decl.syntax());
            let init = lowerer.expr_or_missing(decl.init(), at);
            let field = name_of(decl.name(), file).and_then(|(_, span)| {
                fields
                    .iter()
                    .copied()
                    .find(|&f| lowerer.r.hir.def(f).span == span)
            });
            if let Some(field) = field {
                field_inits.push((field, init));
            }
        }

        lowerer.this = This::Available;
        let mut inits = Vec::new();
        for init in node.body().into_iter().flat_map(|body| body.init_blocks()) {
            let at = node_span(file, init.syntax());
            let block = match init.body() {
                Some(block) => lowerer.block(&block),
                None => lowerer.add_expr(ExprKind::Missing, at),
            };
            inits.push(block);
        }

        lowerer.body.root = BodyRoot::Ctor(CtorBody {
            until,
            super_call,
            field_inits,
            inits,
        });
        let body = lowerer.finish();
        if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
            c.ctor = Some(body);
        }
    }

    fn lower_script(&mut self, file: FileId, stmts: &[ast::Stmt]) {
        let span = match (stmts.first(), stmts.last()) {
            (Some(first), Some(last)) => Span::new(
                file,
                node_span(file, first.syntax()).start()..node_span(file, last.syntax()).end(),
            ),
            _ => Span::new(file, 0..0),
        };
        let mut lowerer = Lowerer::new(
            self,
            file,
            BodyOwner::Script(file),
            This::Script,
            None,
            false,
        );
        lowerer.scopes.push(Vec::new());
        let stmts = stmts.iter().map(|stmt| lowerer.stmt(stmt)).collect();
        let root = lowerer.add_expr(ExprKind::Block { stmts, tail: None }, span);
        lowerer.body.root = BodyRoot::Block(root);
        let body = lowerer.finish();
        let consts = self.script_consts(file, body);
        let names = consts
            .iter()
            .map(|&(ref name, local, _)| (name.clone(), (body, local)))
            .collect();
        self.script_consts.insert(file, names);
        if let Some(entry) = self.hir.files_mut().iter_mut().find(|f| f.file == file) {
            entry.script = Some(body);
            entry.script_consts = consts.into_iter().map(|(_, _, stmt)| stmt).collect();
        }
    }

    /// The top-level `let`s of a script that its items can read (Q63): in a script file,
    /// immutable, the only top-level `let` of their name, not named like an item, and set to a
    /// constant.
    fn script_consts(&self, file: FileId, script: BodyId) -> Vec<(String, LocalId, StmtId)> {
        let is_script = self
            .hir
            .files()
            .iter()
            .any(|f| f.file == file && f.role.is_script());
        let body = self.hir.body(script);
        let BodyRoot::Block(root) = body.root else {
            return Vec::new();
        };
        let ExprKind::Block { stmts, .. } = &body.expr(root).kind else {
            return Vec::new();
        };
        if !is_script {
            return Vec::new();
        }
        let lets: Vec<(StmtId, LocalId, ExprId)> = stmts
            .iter()
            .filter_map(|&stmt| match body.stmt(stmt).kind {
                StmtKind::Let { local, init, .. } => Some((stmt, local, init)),
                _ => None,
            })
            .collect();
        let items = self.file_items.get(&file);
        lets.iter()
            .filter(|&&(_, local, init)| {
                let def = body.local(local);
                let once = lets
                    .iter()
                    .filter(|&&(_, other, _)| body.local(other).name == def.name)
                    .count()
                    == 1;
                let item = items.is_some_and(|items| items.contains_key(&def.name));
                !def.mutable && once && !item && is_constant(body, init)
            })
            .map(|&(stmt, local, _)| (body.local(local).name.clone(), local, stmt))
            .collect()
    }
}

/// Whether an expression is a constant: a literal, a string without interpolation, a negated
/// number, or an array of constants. Hoisting one above the items doesn't change what it means.
fn is_constant(body: &Body, expr: ExprId) -> bool {
    match &body.expr(expr).kind {
        ExprKind::Literal(_) => true,
        ExprKind::String(parts) => parts.iter().all(|part| matches!(part, StrPart::Text(_))),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => matches!(
            body.expr(*expr).kind,
            ExprKind::Literal(Literal::Int(_) | Literal::Number(_))
        ),
        ExprKind::Array(items) => items.iter().all(|&item| is_constant(body, item)),
        _ => false,
    }
}

/// Whether `self` is available, and why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum This {
    /// A method with a `self` parameter, or an `init` block.
    Available,
    TopLevelFn,
    /// A method without `self`.
    AssociatedFn,
    /// A field initializer or the superclass call, which run before every field is set.
    FieldPhase,
    Script,
}

/// Where an expression sits, which decides what a name may refer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    Value,
    /// The receiver of `.name`, where a namespace is allowed.
    MemberBase,
    /// The callee of a call, where `super.m` is allowed.
    Callee,
}

/// Lowers one body, tracking the locals in scope.
struct Lowerer<'r, 'db> {
    r: &'r mut Resolver<'db>,
    file: FileId,
    body: Body,
    /// Locals by name, innermost scope last.
    scopes: Vec<Vec<(String, LocalId)>>,
    /// How many loops enclose the current expression.
    loops: u32,
    /// For each lambda enclosing the current expression, the number of locals declared before
    /// it, innermost last.
    lambdas: Vec<usize>,
    /// The loops around the enclosing lambdas, which `break` and `continue` can't reach.
    hidden_loops: u32,
    this: This,
    /// The class whose method, constructor or `init` this is.
    class: Option<DefId>,
    /// Whether this is an item's body, which can't see a script's top-level `let`s (Q41).
    in_item: bool,
    /// Where type annotations in the body are resolved.
    type_scope: TypeScope,
}

impl<'r, 'db> Lowerer<'r, 'db> {
    fn new(
        r: &'r mut Resolver<'db>,
        file: FileId,
        owner: BodyOwner,
        this: This,
        class: Option<DefId>,
        in_item: bool,
    ) -> Self {
        Self {
            r,
            file,
            body: Body::new(owner),
            scopes: vec![Vec::new()],
            loops: 0,
            lambdas: Vec::new(),
            hidden_loops: 0,
            this,
            class,
            in_item,
            type_scope: TypeScope::Source {
                file,
                owners: Vec::new(),
            },
        }
    }

    fn finish(self) -> BodyId {
        self.r.hir.add_body(self.body)
    }

    fn add_expr(&mut self, kind: ExprKind, span: Span) -> ExprId {
        self.body.add_expr(Expr { kind, span })
    }

    fn add_stmt(&mut self, kind: StmtKind, span: Span) -> StmtId {
        self.body.add_stmt(Stmt { kind, span })
    }

    fn add_local(&mut self, name: String, span: Span, mutable: bool, kind: LocalKind) -> LocalId {
        let local = self.body.add_local(Local {
            name: name.clone(),
            span,
            mutable,
            kind,
            assigned_by_lambda: false,
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name, local));
        }
        local
    }

    /// Declares a user-written local.
    fn declare(
        &mut self,
        name: Option<ast::Name>,
        mutable: bool,
        kind: LocalKind,
    ) -> Option<LocalId> {
        let (name, span) = name_of(name, self.file)?;
        self.r.check_reserved(&name, span);
        Some(self.add_local(name, span, mutable, kind))
    }

    fn span(&self, node: &impl AstNode) -> Span {
        node_span(self.file, node.syntax())
    }

    fn ty(&mut self, ty: Option<ast::Type>, at: Span) -> TypeRef {
        let scope = self.type_scope.clone();
        self.r.lower_type(ty.as_ref(), &scope, at)
    }

    // ---- statements -----------------------------------------------------------------------

    fn block(&mut self, block: &ast::Block) -> ExprId {
        let span = self.span(block);
        self.scopes.push(Vec::new());
        let items: Vec<ast::BlockItem> = block.items().collect();
        let mut stmts = Vec::new();
        let mut tail = None;
        let last = items.len().checked_sub(1);
        for (index, item) in items.iter().enumerate() {
            match item {
                ast::BlockItem::Stmt(stmt) => stmts.push(self.stmt(stmt)),
                ast::BlockItem::Expr(expr) if Some(index) == last => {
                    tail = Some(self.expr(expr, Pos::Value));
                }
                ast::BlockItem::Expr(expr) => {
                    let span = self.span(expr);
                    let value = self.expr(expr, Pos::Value);
                    stmts.push(self.add_stmt(StmtKind::Expr(value), span));
                }
            }
        }
        self.scopes.pop();
        self.add_expr(ExprKind::Block { stmts, tail }, span)
    }

    fn block_or_missing(&mut self, block: Option<ast::Block>, at: Span) -> ExprId {
        match block {
            Some(block) => self.block(&block),
            None => self.add_expr(ExprKind::Missing, at),
        }
    }

    fn stmt(&mut self, stmt: &ast::Stmt) -> StmtId {
        let span = self.span(stmt);
        let kind = match stmt {
            ast::Stmt::LetStmt(l) => {
                let ty = l.ty().map(|ty| self.ty(Some(ty), span));
                // The initializer can't see the name it initializes.
                let init = self.expr_or_missing(l.init(), span);
                match self.declare(l.name(), l.is_mut(), LocalKind::Let) {
                    Some(local) => StmtKind::Let { local, ty, init },
                    None => StmtKind::Expr(init),
                }
            }
            ast::Stmt::AssignStmt(a) => {
                let target = self.expr_or_missing(a.target(), span);
                let op = match a.op().map(|t| t.kind()) {
                    Some(SyntaxKind::PlusEq) => AssignOp::Add,
                    Some(SyntaxKind::MinusEq) => AssignOp::Sub,
                    Some(SyntaxKind::StarEq) => AssignOp::Mul,
                    Some(SyntaxKind::SlashEq) => AssignOp::Div,
                    Some(SyntaxKind::PercentEq) => AssignOp::Rem,
                    _ => AssignOp::Assign,
                };
                let value = self.expr_or_missing(a.value(), span);
                self.note_assignment(target);
                StmtKind::Assign { target, op, value }
            }
            ast::Stmt::WhileStmt(w) => {
                let cond = self.expr_or_missing(w.condition(), span);
                self.loops += 1;
                let body = self.block_or_missing(w.body(), span);
                self.loops -= 1;
                StmtKind::While { cond, body }
            }
            ast::Stmt::ForStmt(f) => {
                let iterable = self.expr_or_missing(f.iterable(), span);
                self.scopes.push(Vec::new());
                let pat = if let Some(tuple) = f.tuple() {
                    let mut locals: Vec<LocalId> = Vec::new();
                    for name in tuple.names() {
                        if let Some((text, name_span)) = name_of(Some(name.clone()), self.file)
                            && let Some(first) = locals
                                .iter()
                                .map(|&l| self.body.local(l))
                                .find(|l| l.name == text)
                                .map(|l| l.span)
                        {
                            self.r.duplicate(&text, name_span, first, "loop variable");
                            continue;
                        }
                        locals.extend(self.declare(Some(name), false, LocalKind::For));
                    }
                    ForPat::Tuple(locals)
                } else {
                    match self.declare(f.name(), false, LocalKind::For) {
                        Some(local) => ForPat::Single(local),
                        None => ForPat::Missing,
                    }
                };
                self.loops += 1;
                let body = self.block_or_missing(f.body(), span);
                self.loops -= 1;
                self.scopes.pop();
                StmtKind::For {
                    pat,
                    iterable,
                    body,
                }
            }
            ast::Stmt::ExprStmt(e) => StmtKind::Expr(self.expr_or_missing(e.expr(), span)),
            ast::Stmt::ScopeStmt(s) => {
                let until = s.until().map(|clause| {
                    let at = self.span(&clause);
                    self.expr_or_missing(clause.expr(), at)
                });
                let body = self.block_or_missing(s.body(), span);
                StmtKind::Scope { until, body }
            }
            ast::Stmt::OnStmt(on) => {
                let signal = self.expr_or_missing(on.signal(), span);
                let listener = match on.listener() {
                    Some(listener) => {
                        let at = self.span(&listener);
                        let kind = self.lambda(&listener, at);
                        self.add_expr(kind, at)
                    }
                    None => self.add_expr(ExprKind::Missing, span),
                };
                StmtKind::On { signal, listener }
            }
            ast::Stmt::DeferStmt(d) => {
                let body = d.body().map(ast::Expr::Block);
                let kind = self.lambda_parts(Vec::new(), None, body, span);
                StmtKind::Defer(self.add_expr(kind, span))
            }
        };
        self.add_stmt(kind, span)
    }

    // ---- expressions ----------------------------------------------------------------------

    fn expr_or_missing(&mut self, expr: Option<ast::Expr>, at: Span) -> ExprId {
        match expr {
            Some(expr) => self.expr(&expr, Pos::Value),
            None => self.add_expr(ExprKind::Missing, at),
        }
    }

    fn args(&mut self, list: Option<ast::ArgList>) -> Vec<ExprId> {
        list.into_iter()
            .flat_map(|list| list.args())
            .map(|arg| self.expr(&arg, Pos::Value))
            .collect()
    }

    fn expr(&mut self, expr: &ast::Expr, pos: Pos) -> ExprId {
        let span = self.span(expr);
        let kind = match expr {
            ast::Expr::Literal(_) => match literal_of(expr) {
                Some(literal) => ExprKind::Literal(literal),
                None => ExprKind::Missing,
            },
            ast::Expr::StringLit(s) => self.string(s),
            ast::Expr::NameRef(name) => {
                let res = self.resolve_name(name, pos);
                ExprKind::Path {
                    res,
                    type_args: Vec::new(),
                }
            }
            ast::Expr::SelfExpr(_) => self.self_ref(span),
            ast::Expr::SuperExpr(_) => {
                self.r.error(
                    Diagnostic::error(
                        INVALID_SUPER,
                        span,
                        "`super` can only be used to call a method",
                    )
                    .with_label(span, "expected `super.method(…)`"),
                );
                ExprKind::Missing
            }
            // Parentheses only group; the inner expression keeps its own span.
            ast::Expr::ParenExpr(paren) => return self.expr_or_missing(paren.expr(), span),
            ast::Expr::ArrayLit(array) => ExprKind::Array(
                array
                    .elements()
                    .map(|e| self.expr(&e, Pos::Value))
                    .collect(),
            ),
            ast::Expr::Block(block) => return self.block(block),
            ast::Expr::IfExpr(if_expr) => {
                let (cond, then, else_branch) = if_expr.parts();
                let cond = self.expr_or_missing(cond, span);
                let then = self.block_or_missing(then, span);
                let else_branch = else_branch.map(|e| self.expr(&e, Pos::Value));
                ExprKind::If {
                    cond,
                    then,
                    else_branch,
                }
            }
            ast::Expr::WhenExpr(when) => {
                let subject = when.subject().map(|s| self.expr(&s, Pos::Value));
                let arms = when
                    .arms()
                    .map(|arm| {
                        let conds = arm
                            .conds()
                            .map(|cond| self.when_cond(&cond, subject.is_some()))
                            .collect();
                        let at = self.span(&arm);
                        let body = self.expr_or_missing(arm.body(), at);
                        WhenArm { conds, body }
                    })
                    .collect();
                ExprKind::When { subject, arms }
            }
            ast::Expr::SpecializeExpr(spec) => {
                self.check_fast_path(spec);
                let subject = self.expr_or_missing(spec.subject(), span);
                let arms = spec
                    .arms()
                    .map(|arm| {
                        let at = self.span(&arm);
                        let ty = (!arm.is_else()).then(|| self.ty(arm.ty(), at));
                        let body = self.expr_or_missing(arm.body(), at);
                        SpecializeArm { ty, body }
                    })
                    .collect();
                ExprKind::Specialize { subject, arms }
            }
            ast::Expr::ReturnExpr(ret) => {
                ExprKind::Return(ret.expr().map(|e| self.expr(&e, Pos::Value)))
            }
            ast::Expr::BreakExpr(_) => self.loop_control(ExprKind::Break, "break", span),
            ast::Expr::ContinueExpr(_) => self.loop_control(ExprKind::Continue, "continue", span),
            ast::Expr::FieldExpr(field) => return self.field(field, span, pos),
            ast::Expr::SafeFieldExpr(field) => {
                let base = self.expr_or_missing(field.base(), span);
                let type_args = field.type_args().map(|t| self.ty(Some(t), span)).collect();
                match field.name() {
                    Some(name) => ExprKind::Field {
                        base,
                        name: name.text(),
                        name_span: self.span(&name),
                        safe: true,
                        type_args,
                    },
                    None => ExprKind::Missing,
                }
            }
            ast::Expr::CallExpr(call) => {
                let callee = match call.callee() {
                    Some(callee) => self.expr(&callee, Pos::Callee),
                    None => self.add_expr(ExprKind::Missing, span),
                };
                let args = self.args(call.args());
                ExprKind::Call { callee, args }
            }
            ast::Expr::IndexExpr(index) => {
                let base = self.expr_or_missing(index.base(), span);
                let index = self.expr_or_missing(index.index(), span);
                ExprKind::Index { base, index }
            }
            ast::Expr::TryExpr(t) => ExprKind::Try(self.expr_or_missing(t.expr(), span)),
            ast::Expr::NonNullExpr(n) => ExprKind::NonNull(self.expr_or_missing(n.expr(), span)),
            ast::Expr::PrefixExpr(prefix) => {
                let op = match prefix.op().map(|t| t.kind()) {
                    Some(SyntaxKind::Bang) => UnaryOp::Not,
                    _ => UnaryOp::Neg,
                };
                let expr = self.expr_or_missing(prefix.expr(), span);
                ExprKind::Unary { op, expr }
            }
            ast::Expr::AwaitExpr(a) => ExprKind::Await(self.expr_or_missing(a.expr(), span)),
            ast::Expr::OwnExpr(o) => ExprKind::Own(self.expr_or_missing(o.expr(), span)),
            ast::Expr::BinExpr(bin) => {
                let lhs = self.expr_or_missing(bin.lhs(), span);
                let rhs = self.expr_or_missing(bin.rhs(), span);
                match bin.op().and_then(|t| binary_op(t.kind())) {
                    Some(op) => ExprKind::Binary { op, lhs, rhs },
                    None => ExprKind::Missing,
                }
            }
            ast::Expr::RangeExpr(range) => {
                let start = self.expr_or_missing(range.start(), span);
                let end = self.expr_or_missing(range.end(), span);
                ExprKind::Range {
                    start,
                    end,
                    inclusive: range.is_inclusive(),
                }
            }
            ast::Expr::IsExpr(is) => {
                let expr = self.expr_or_missing(is.expr(), span);
                let ty = self.ty(is.ty(), span);
                ExprKind::Is {
                    expr,
                    ty,
                    negated: is.is_negated(),
                }
            }
            ast::Expr::LambdaExpr(lambda) => self.lambda(lambda, span),
        };
        self.add_expr(kind, span)
    }

    /// `|params| body`. Its parameters are locals of this body, and `break` and `continue` can't
    /// leave it.
    fn lambda(&mut self, lambda: &ast::LambdaExpr, span: Span) -> ExprKind {
        let params = lambda.params().collect();
        self.lambda_parts(params, lambda.ret_type(), lambda.body(), span)
    }

    /// A lambda from its parts: a written one, an `on` listener, or the block of a `defer`.
    fn lambda_parts(
        &mut self,
        written: Vec<ast::LambdaParam>,
        ret: Option<ast::Type>,
        body: Option<ast::Expr>,
        span: Span,
    ) -> ExprKind {
        let outer_loops = std::mem::take(&mut self.loops);
        self.hidden_loops += outer_loops;
        self.lambdas.push(self.body.local_count());
        self.scopes.push(Vec::new());
        let mut params: Vec<LambdaParam> = Vec::new();
        for param in written {
            let ty = param.ty().map(|ty| self.ty(Some(ty), span));
            if let Some((text, name_span)) = name_of(param.name(), self.file)
                && let Some(first) = params
                    .iter()
                    .map(|p| self.body.local(p.local))
                    .find(|l| l.name == text)
                    .map(|l| l.span)
            {
                self.r.duplicate(&text, name_span, first, "parameter");
                continue;
            }
            if let Some(local) = self.declare(param.name(), false, LocalKind::LambdaParam) {
                params.push(LambdaParam { local, ty });
            }
        }
        let ret = ret.map(|ty| self.ty(Some(ty), span));
        let body = self.expr_or_missing(body, span);
        self.scopes.pop();
        self.lambdas.pop();
        self.hidden_loops -= outer_loops;
        self.loops = outer_loops;
        ExprKind::Lambda { params, ret, body }
    }

    /// Records that an assignment inside a lambda writes `target`, a local declared outside it.
    fn note_assignment(&mut self, target: ExprId) {
        let Some(&first) = self.lambdas.last() else {
            return;
        };
        if let ExprKind::Path {
            res: Res::Local(local),
            ..
        } = self.body.expr(target).kind
            && local.index() < first
        {
            self.body.local_mut(local).assigned_by_lambda = true;
        }
    }

    fn string(&mut self, string: &ast::StringLit) -> ExprKind {
        let mut parts = Vec::new();
        let mut text = String::new();
        for part in string.parts() {
            match part {
                ast::StringPart::Text(token) => text.push_str(token.text()),
                ast::StringPart::Escape(token) => text.extend(decode_escape(token.text())),
                ast::StringPart::Interp(interp) => {
                    if !text.is_empty() {
                        parts.push(StrPart::Text(std::mem::take(&mut text)));
                    }
                    let at = self.span(&interp);
                    parts.push(StrPart::Expr(self.expr_or_missing(interp.expr(), at)));
                }
                ast::StringPart::ShortInterp(interp) => {
                    if !text.is_empty() {
                        parts.push(StrPart::Text(std::mem::take(&mut text)));
                    }
                    let at = self.span(&interp);
                    parts.push(StrPart::Expr(self.expr_or_missing(interp.expr(), at)));
                }
            }
        }
        if !text.is_empty() {
            parts.push(StrPart::Text(text));
        }
        ExprKind::String(parts)
    }

    /// Reports a `specialize` without a `// FAST PATH: <reason>` comment directly above it.
    fn check_fast_path(&mut self, spec: &ast::SpecializeExpr) {
        let Some(keyword) = spec
            .syntax()
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == SyntaxKind::SpecializeKw)
        else {
            return;
        };
        if has_fast_path_comment(&keyword) {
            return;
        }
        let span = token_span(self.file, &keyword);
        self.r.error(
            Diagnostic::error(
                MISSING_FAST_PATH,
                span,
                "`specialize` needs a `// FAST PATH:` comment saying why",
            )
            .with_label(span, "no `// FAST PATH: <reason>` comment directly above")
            .with_help(
                "put a comment starting with `// FAST PATH:` and giving the reason on the line \
                 directly above, for example `// FAST PATH: most shapes are circles`",
            ),
        );
    }

    fn when_cond(&mut self, cond: &ast::WhenCond, has_subject: bool) -> WhenCond {
        let span = self.span(cond);
        if cond.is_else() {
            WhenCond::Else
        } else if cond.is_type_test() {
            if !has_subject {
                self.r.error(
                    Diagnostic::error(
                        IS_WITHOUT_SUBJECT,
                        span,
                        "an `is` arm needs a `when` subject to test",
                    )
                    .with_label(span, "nothing to test")
                    .with_help("write the value after `when`: `when x { is T => … }`"),
                );
            }
            WhenCond::Is {
                ty: self.ty(cond.ty(), span),
                negated: cond.is_negated(),
            }
        } else {
            WhenCond::Expr(self.expr_or_missing(cond.expr(), span))
        }
    }

    fn loop_control(&mut self, kind: ExprKind, keyword: &str, span: Span) -> ExprKind {
        if self.loops > 0 {
            return kind;
        }
        let diagnostic = if self.hidden_loops > 0 {
            Diagnostic::error(
                LOOP_CONTROL_OUTSIDE_LOOP,
                span,
                format!("`{keyword}` can't leave a lambda"),
            )
            .with_label(span, "the loop is outside this lambda")
            .with_help(
                "a lambda may run after the loop has finished; use `return` to leave the lambda",
            )
        } else {
            Diagnostic::error(
                LOOP_CONTROL_OUTSIDE_LOOP,
                span,
                format!("`{keyword}` outside of a loop"),
            )
            .with_label(span, "only allowed inside `while` or `for`")
        };
        self.r.error(diagnostic);
        ExprKind::Missing
    }

    fn self_ref(&mut self, span: Span) -> ExprKind {
        let (message, help) = match self.this {
            This::Available => return ExprKind::SelfRef,
            This::TopLevelFn | This::Script => (
                "`self` is only available in methods",
                "methods go in an impl block and take `self` as their first parameter",
            ),
            This::AssociatedFn => (
                "this associated function has no `self`",
                "add `self` as the first parameter to make it a method",
            ),
            This::FieldPhase => (
                "field initializers can't use `self`",
                "they run before every field is set; use the constructor parameters, or move \
                 the code into an `init` block",
            ),
        };
        self.r.error(
            Diagnostic::error(SELF_UNAVAILABLE, span, message)
                .with_label(span, "`self` isn't available here")
                .with_help(help),
        );
        ExprKind::Missing
    }

    /// `super` as the receiver of `super.m(…)`: checks that it's called and that there is a
    /// superclass.
    fn super_receiver(&mut self, span: Span, pos: Pos) -> ExprKind {
        let problem = if pos != Pos::Callee {
            Some((
                "`super` can only be used to call a method".to_owned(),
                "expected `super.method(…)`",
            ))
        } else if self.this != This::Available {
            Some((
                "`super` is only available in methods and `init` blocks".to_owned(),
                "there is no superclass object here",
            ))
        } else {
            let class = self.class.filter(|&class| {
                matches!(&self.r.hir.def(class).kind, DefKind::Class(c) if c.superclass.is_some())
            });
            match (class, self.class) {
                (Some(_), _) => None,
                (None, Some(class)) => Some((
                    format!("`{}` has no superclass", self.r.hir.def(class).name),
                    "`super` refers to the superclass",
                )),
                (None, None) => Some((
                    "`super` is only available in a class's methods".to_owned(),
                    "there is no superclass object here",
                )),
            }
        };
        match problem {
            None => ExprKind::Super,
            Some((message, label)) => {
                self.r
                    .error(Diagnostic::error(INVALID_SUPER, span, message).with_label(span, label));
                ExprKind::Missing
            }
        }
    }

    fn field(&mut self, field: &ast::FieldExpr, span: Span, pos: Pos) -> ExprId {
        let base = match field.base() {
            Some(ast::Expr::SuperExpr(sup)) => {
                let at = self.span(&sup);
                let kind = self.super_receiver(at, pos);
                self.add_expr(kind, at)
            }
            Some(base) => self.expr(&base, Pos::MemberBase),
            None => self.add_expr(ExprKind::Missing, span),
        };
        let type_args: Vec<TypeRef> = field.type_args().map(|t| self.ty(Some(t), span)).collect();
        let Some(name_ref) = field.name() else {
            return self.add_expr(ExprKind::Missing, span);
        };
        let name = name_ref.text();
        let name_span = self.span(&name_ref);

        // A namespace has no value of its own, so its members resolve here.
        if let ExprKind::Path {
            res: Res::Def(ns), ..
        } = self.body.expr(base).kind
            && matches!(self.r.hir.def(ns).kind, DefKind::Namespace(_))
        {
            let member = self.r.namespaces.get(&ns).and_then(|members| {
                members
                    .values
                    .get(&name)
                    .or_else(|| members.types.get(&name))
                    .copied()
            });
            let res = match member {
                Some(member) => {
                    self.r.check_private(member, name_span, self.file);
                    self.check_value(member, span, pos)
                }
                None => {
                    let owner = self.r.hir.path(ns);
                    let kind = self.r.hir.def(ns).kind.describe();
                    self.r.error(
                        Diagnostic::error(
                            UNKNOWN_MEMBER,
                            name_span,
                            format!("{kind} `{owner}` has no member `{name}`"),
                        )
                        .with_label(name_span, "not found"),
                    );
                    Res::Error
                }
            };
            return self.add_expr(ExprKind::Path { res, type_args }, span);
        }

        self.add_expr(
            ExprKind::Field {
                base,
                name,
                name_span,
                safe: false,
                type_args,
            },
            span,
        )
    }

    // ---- names ----------------------------------------------------------------------------

    fn resolve_name(&mut self, name_ref: &ast::NameRef, pos: Pos) -> Res {
        let name = name_ref.text();
        let span = self.span(name_ref);
        for scope in self.scopes.iter().rev() {
            if let Some(&(_, local)) = scope.iter().rev().find(|(n, _)| *n == name) {
                return Res::Local(local);
            }
        }
        let item = self
            .r
            .file_items
            .get(&self.file)
            .and_then(|items| items.get(&name))
            .copied();
        // An item reads a constant `let` of its file's script (Q63).
        if item.is_none()
            && self.in_item
            && let Some(&(script, local)) = self
                .r
                .script_consts
                .get(&self.file)
                .and_then(|consts| consts.get(&name))
        {
            return Res::ScriptConst { script, local };
        }
        let def = item
            .or_else(|| self.r.globals.values.get(&name).copied())
            .or_else(|| self.r.globals.types.get(&name).copied())
            .or_else(|| self.r.global_member(&name, true));
        match def {
            Some(def) => self.check_value(def, span, pos),
            None => {
                self.unknown_name(&name, span);
                Res::Error
            }
        }
    }

    /// Checks that a definition can be used as a value at `pos`.
    fn check_value(&mut self, def: DefId, span: Span, pos: Pos) -> Res {
        let name = self.r.hir.path(def);
        let (message, help) = match &self.r.hir.def(def).kind {
            DefKind::Namespace(_) if pos != Pos::MemberBase => (
                format!("the namespace `{name}` isn't a value"),
                format!("use one of its members: `{name}.member`"),
            ),
            DefKind::Interface(_) => (
                format!("`{name}` is an interface, not a value"),
                "interfaces can't be constructed and have no associated functions".to_owned(),
            ),
            DefKind::TypeParam { .. } => (
                format!("`{name}` is a type parameter, not a value"),
                "type parameters can only be used as types".to_owned(),
            ),
            _ => return Res::Def(def),
        };
        self.r.error(
            Diagnostic::error(NOT_A_VALUE, span, message)
                .with_label(span, "used as a value here")
                .with_help(help),
        );
        Res::Error
    }

    fn unknown_name(&mut self, name: &str, span: Span) {
        if self.r.failed_import(self.file, name) {
            return;
        }
        let mut diagnostic = Diagnostic::error(
            UNKNOWN_NAME,
            span,
            format!("cannot find `{name}` in this scope"),
        )
        .with_label(span, "not found");
        let is_field = self
            .class
            .is_some_and(|class| match &self.r.hir.def(class).kind {
                DefKind::Class(c) => c.fields.iter().any(|&f| self.r.hir.def(f).name == name),
                _ => false,
            });
        let is_script_let = self.in_item
            && self
                .r
                .script_lets
                .get(&self.file)
                .is_some_and(|lets| lets.contains(name));
        if is_field {
            diagnostic = diagnostic.with_help(match self.this {
                This::FieldPhase => {
                    "this is a field; initializers can only use the constructor parameters"
                        .to_owned()
                }
                _ => format!("this is a field; fields are reached through `self`: `self.{name}`"),
            });
        } else if is_script_let {
            diagnostic = diagnostic.with_help(
                "functions and classes only see a script's top-level `let`s that are immutable \
                 and set to a constant, such as a literal or an array of literals; pass this \
                 value as a parameter",
            );
        }
        self.r.error(diagnostic);
    }
}

fn binary_op(kind: SyntaxKind) -> Option<BinaryOp> {
    let op = match kind {
        // A single `|` was reported by the parser as a mistyped `||`.
        SyntaxKind::PipePipe | SyntaxKind::Pipe => BinaryOp::Or,
        SyntaxKind::AmpAmp => BinaryOp::And,
        SyntaxKind::EqEq => BinaryOp::Eq,
        SyntaxKind::BangEq => BinaryOp::Ne,
        SyntaxKind::Lt => BinaryOp::Lt,
        SyntaxKind::LtEq => BinaryOp::Le,
        SyntaxKind::Gt => BinaryOp::Gt,
        SyntaxKind::GtEq => BinaryOp::Ge,
        SyntaxKind::QuestionColon => BinaryOp::Elvis,
        SyntaxKind::Plus => BinaryOp::Add,
        SyntaxKind::Minus => BinaryOp::Sub,
        SyntaxKind::Star => BinaryOp::Mul,
        SyntaxKind::Slash => BinaryOp::Div,
        SyntaxKind::Percent => BinaryOp::Rem,
        _ => return None,
    };
    Some(op)
}

/// The literal value of a literal or interpolation-free string, for attribute arguments and default
/// values as well as expressions.
pub(super) fn literal_of(expr: &ast::Expr) -> Option<Literal> {
    match expr {
        ast::Expr::Literal(literal) => {
            let token = literal.token()?;
            let text = token.text().to_owned();
            match token.kind() {
                SyntaxKind::Int => Some(Literal::Int(text)),
                SyntaxKind::Number => Some(Literal::Number(text)),
                SyntaxKind::TrueKw => Some(Literal::Bool(true)),
                SyntaxKind::FalseKw => Some(Literal::Bool(false)),
                SyntaxKind::NilKw => Some(Literal::Nil),
                _ => None,
            }
        }
        ast::Expr::StringLit(string) => {
            let mut text = String::new();
            for part in string.parts() {
                match part {
                    ast::StringPart::Text(token) => text.push_str(token.text()),
                    ast::StringPart::Escape(token) => text.extend(decode_escape(token.text())),
                    ast::StringPart::Interp(_) | ast::StringPart::ShortInterp(_) => return None,
                }
            }
            Some(Literal::String(text))
        }
        _ => None,
    }
}

/// Decodes one escape such as `\n` or `\u{1F600}`. Invalid escapes, which the lexer reported,
/// decode to nothing.
fn decode_escape(text: &str) -> Option<char> {
    match text {
        "\\n" => Some('\n'),
        "\\t" => Some('\t'),
        "\\\\" => Some('\\'),
        "\\\"" => Some('"'),
        "\\$" => Some('$'),
        _ => {
            let hex = text.strip_prefix("\\u{")?.strip_suffix('}')?;
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)
        }
    }
}

/// Whether a `// FAST PATH:` comment sits directly above the line holding `keyword` (§3.8.1): the
/// run of line comments that ends on the line above must start with `// FAST PATH:`, and the
/// reason after it, which may continue on the run's later lines, must not be empty.
fn has_fast_path_comment(keyword: &SyntaxToken) -> bool {
    let breaks_line =
        |t: &SyntaxToken| t.kind() == SyntaxKind::Whitespace && t.text().contains('\n');
    // The line break that ends the previous line.
    let mut gap = keyword.prev_token();
    while let Some(token) = gap.as_ref().filter(|t| !breaks_line(t)) {
        gap = token.prev_token();
    }
    let mut lines = Vec::new();
    while let Some(space) = gap {
        // A blank line ends the run.
        if space.text().matches('\n').count() != 1 {
            break;
        }
        let Some(comment) = space
            .prev_token()
            .filter(|t| t.kind() == SyntaxKind::LineComment)
        else {
            break;
        };
        let before = comment.prev_token();
        // Only a comment alone on its line counts.
        if before.as_ref().is_some_and(|t| !breaks_line(t)) {
            break;
        }
        lines.push(comment.text().to_owned());
        gap = before;
    }
    let Some((first, rest)) = lines.split_last() else {
        return false;
    };
    let Some(reason) = first.strip_prefix("// FAST PATH:") else {
        return false;
    };
    !reason.trim().is_empty()
        || rest
            .iter()
            .any(|line| !line.trim_start_matches('/').trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_decode() {
        assert_eq!(decode_escape("\\n"), Some('\n'));
        assert_eq!(decode_escape("\\$"), Some('$'));
        assert_eq!(decode_escape("\\u{1F600}"), Some('😀'));
        assert_eq!(decode_escape("\\u{D800}"), None);
        assert_eq!(decode_escape("\\q"), None);
    }
}
