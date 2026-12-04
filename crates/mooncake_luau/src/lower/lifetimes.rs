//! Lifetimes (§3.14, Q83): scopes are objects of the `Scope` runtime module, one of the
//! compiler's own modules. `own e` is `Scope.own(scope, e)`, `on` and `defer` own a connection
//! and a function, and a `scope { … }` block runs under `pcall`, so its cleanup runs however the
//! block is left.

use mooncake_sema::ScopeRef;
use mooncake_sema::hir::{DefId, DefKind, ExprId, SUPPORT_ROOT, StmtId};
use mooncake_span::Span;

use super::{Block, BodyLowerer, Dest, FileLowerer, Result};
use crate::Unsupported;
use crate::ast::{BinOp, Expr, ExprKind as Luau, Function, Stmt, StmtKind, Type, UnOp};

/// The name of the runtime module, under the compiler's own modules: `mooncake.Scope`.
pub(crate) const RUNTIME: &str = "Scope";

/// How a `scope { … }` block's function says it was left, after its cleanup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Exit {
    Return = 1,
    Break = 2,
    Continue = 3,
}

impl FileLowerer<'_> {
    /// The local the runtime module is required into, recording that the output needs it.
    pub(crate) fn runtime(&self, span: Span) -> Result<Expr> {
        let module = self
            .hir
            .files()
            .iter()
            .find(|entry| {
                entry.support
                    && entry.module.as_deref().is_some_and(|path| {
                        matches!(path, [root, name] if root == SUPPORT_ROOT && name == RUNTIME)
                    })
            })
            .map(|entry| entry.file)
            .ok_or_else(|| Unsupported::new(span, "scopes without the runtime module"))?;
        Ok(Expr::name(self.module_ref(module)))
    }

    /// `Runtime.function`.
    pub(crate) fn runtime_fn(&self, function: &str, span: Span) -> Result<Expr> {
        Ok(Expr::field(self.runtime(span)?, function))
    }

    /// The Luau type of a scope, `Scope.Scope`, which the runtime module exports.
    pub(crate) fn scope_type(&self, span: Span) -> Result<Type> {
        match self.runtime(span)?.kind {
            Luau::Name(module) => Ok(Type::Ref(format!("{module}.Scope"))),
            _ => Err(Unsupported::new(span, "this type")),
        }
    }

    /// Whether `class` is scoped and its base isn't: the class whose objects hold `__scope`.
    pub(crate) fn is_scope_root(&self, class: DefId) -> bool {
        let scoped = |def: DefId| matches!(&self.hir.def(def).kind, DefKind::Class(c) if c.scoped);
        scoped(class)
            && !matches!(&self.hir.def(class).kind, DefKind::Class(c) if c.base.is_some_and(scoped))
    }

    /// `function C.Destroy(self: C) Scope.destroy(self.__scope) end`, a scoped class's generated
    /// `destroy`.
    pub(crate) fn generated_destroy(&self, name: &str, span: Span) -> Result<Stmt> {
        let destroy = Expr::call(
            self.runtime_fn("destroy", span)?,
            vec![Expr::field(Expr::name("self"), "__scope")],
        );
        Ok(Stmt::new(
            StmtKind::Function(Function {
                name: format!("{name}.{}", self.names.member("destroy")),
                params: vec![("self".to_owned(), Type::Ref(name.to_owned()))],
                ret: None,
                body: vec![Stmt::new(StmtKind::Call(destroy), None)],
            }),
            Some(span),
        ))
    }
}

impl BodyLowerer<'_, '_> {
    /// The Luau value of the scope an `own`, `on` or `defer` registers on.
    fn scope_value(&self, scope: ScopeRef, span: Span) -> Result<Expr> {
        match scope {
            ScopeRef::Block(stmt) => self
                .scope_locals
                .get(&stmt)
                .map(|name| Expr::name(name.clone()))
                .ok_or_else(|| Unsupported::new(span, "this scope")),
            ScopeRef::Object => Ok(self
                .object_scope
                .clone()
                .unwrap_or_else(|| Expr::field(Expr::name("self"), "__scope"))),
            ScopeRef::Script => Err(Unsupported::new(span, "this scope")),
        }
    }

    /// `Scope.own(scope, value)`.
    fn owned(&self, scope: ScopeRef, value: Expr, span: Span) -> Result<Expr> {
        let scope = self.scope_value(scope, span)?;
        Ok(Expr::call(
            self.file.runtime_fn("own", span)?,
            vec![scope, value],
        ))
    }

    /// `own e`.
    pub(super) fn own(&mut self, expr: ExprId, inner: ExprId, out: &mut Block) -> Result<Expr> {
        let span = self.span(expr);
        let scope = self
            .types
            .own_scope(expr)
            .ok_or_else(|| Unsupported::new(span, "`own` without a scope"))?;
        let value = self.lower_expr(inner, out)?;
        self.owned(scope, value, span)
    }

    /// `on signal |params| { … }`: the connection, owned by the scope unless the `on` is in a
    /// script's top-level code.
    pub(super) fn on_stmt(
        &mut self,
        stmt: StmtId,
        signal: ExprId,
        listener: ExprId,
        out: &mut Block,
    ) -> Result<()> {
        let span = self.body.stmt(stmt).span;
        let scope = self
            .types
            .stmt_scope(stmt)
            .ok_or_else(|| Unsupported::new(span, "`on` without a scope"))?;
        let signal = self.lower_expr(signal, out)?;
        let listener = self.lower_expr(listener, out)?;
        let connect = Expr::new(
            Luau::MethodCall(Box::new(signal), "Connect".to_owned(), vec![listener]),
            None,
        );
        let call = match scope {
            ScopeRef::Script => connect,
            scope => self.owned(scope, connect, span)?,
        };
        out.push(Stmt::new(StmtKind::Call(call), Some(span)));
        Ok(())
    }

    /// `defer { … }`: the block, as a function the scope calls when it ends.
    pub(super) fn defer_stmt(
        &mut self,
        stmt: StmtId,
        lambda: ExprId,
        out: &mut Block,
    ) -> Result<()> {
        let span = self.body.stmt(stmt).span;
        let scope = self
            .types
            .stmt_scope(stmt)
            .ok_or_else(|| Unsupported::new(span, "`defer` without a scope"))?;
        let cleanup = self.lower_expr(lambda, out)?;
        let call = self.owned(scope, cleanup, span)?;
        out.push(Stmt::new(StmtKind::Call(call), Some(span)));
        Ok(())
    }

    /// `scope { … }` or `scope(until: e) { … }`.
    pub(super) fn scope_stmt(
        &mut self,
        stmt: StmtId,
        until: Option<ExprId>,
        body: ExprId,
        out: &mut Block,
    ) -> Result<()> {
        let span = self.body.stmt(stmt).span;
        let instance = until.map(|until| self.lower_expr(until, out)).transpose()?;
        let scope = self.fresh.name("scope");
        self.scope_locals.insert(stmt, scope.clone());
        out.push(Stmt::new(
            StmtKind::Local {
                name: scope.clone(),
                ty: None,
                value: Some(Expr::call(self.file.runtime_fn("new", span)?, Vec::new())),
            },
            Some(span),
        ));

        // `until`: the scope outlives the block, so the block runs as it is.
        if let Some(instance) = instance {
            out.push(Stmt::new(
                StmtKind::Call(Expr::call(
                    self.file.runtime_fn("bindTo", span)?,
                    vec![Expr::name(scope), instance],
                )),
                None,
            ));
            let mut inner = Block::default();
            self.block_into(body, &Dest::Discard, &mut inner)?;
            let done = inner.done;
            out.push(Stmt::new(StmtKind::Do(inner.stmts), None));
            out.done |= done;
            return Ok(());
        }

        // The block runs in a function under `pcall`, which returns how it was left.
        let mut inner = Block::default();
        self.block_into(body, &Dest::Discard, &mut inner)?;
        let finished = !inner.done;
        let mut exits = Vec::new();
        let mut stmts = inner.stmts;
        rewrite_exits(&mut stmts, &mut exits);
        exits.sort();
        exits.dedup();
        let never = self.is_never(body);
        let destroy = Stmt::new(
            StmtKind::Call(Expr::call(
                self.file.runtime_fn("destroy", span)?,
                vec![Expr::name(scope)],
            )),
            None,
        );
        let ok = self.fresh.name("ok");
        // Raised again with level 0, so the message stays as it was.
        let rethrow = |message: &str| {
            Stmt::new(
                StmtKind::Call(Expr::call(
                    Expr::name("error"),
                    vec![Expr::name(message), Expr::number(0)],
                )),
                None,
            )
        };

        if exits.is_empty() {
            let message = self.fresh.name("message");
            let function = Expr::new(
                Luau::Function(Box::new(Function {
                    name: String::new(),
                    params: Vec::new(),
                    ret: None,
                    body: stmts,
                })),
                None,
            );
            out.push(pcall_local(
                vec![(ok.clone(), "boolean"), (message.clone(), "any")],
                function,
                span,
            ));
            out.push(destroy);
            if never {
                // The block always panics.
                out.push(rethrow(&message));
                return Ok(());
            }
            out.push(Stmt::new(
                StmtKind::If {
                    branches: vec![(
                        Expr::unary(UnOp::Not, Expr::name(ok)),
                        vec![rethrow(&message)],
                    )],
                    else_body: None,
                },
                None,
            ));
            return Ok(());
        }

        if finished {
            stmts.push(Stmt::new(StmtKind::Return(vec![Expr::nil()]), None));
        }
        let exit = self.fresh.name("exit");
        let values: Vec<String> = (0..self.ret_arity)
            .map(|_| self.fresh.name("value"))
            .collect();
        let function = Expr::new(
            Luau::Function(Box::new(Function {
                name: String::new(),
                params: Vec::new(),
                ret: Some(Type::Pack(vec![
                    Type::Optional(Box::new(Type::Named("number"))),
                    Type::Named("...any"),
                ])),
                body: stmts,
            })),
            None,
        );
        let mut locals = vec![(ok.clone(), "boolean"), (exit.clone(), "any")];
        locals.extend(values.iter().map(|value| (value.clone(), "any")));
        out.push(pcall_local(locals, function, span));
        out.push(destroy);
        out.push(Stmt::new(
            StmtKind::If {
                branches: vec![(Expr::unary(UnOp::Not, Expr::name(ok)), vec![rethrow(&exit)])],
                else_body: None,
            },
            None,
        ));
        let leave = |kind: Exit| -> Stmt {
            let kind = match kind {
                Exit::Return => {
                    StmtKind::Return(values.iter().map(|v| Expr::name(v.clone())).collect())
                }
                Exit::Break => StmtKind::Break,
                Exit::Continue => StmtKind::Continue,
            };
            Stmt::new(kind, None)
        };
        let test = |kind: Exit| {
            Expr::binary(
                BinOp::Eq,
                Expr::name(exit.clone()),
                Expr::number(kind as i64),
            )
        };
        // When the block never finishes, one of its exits is certain: the last one is the `else`.
        let (tested, last) = match exits.split_last() {
            Some((&last, rest)) if never => (rest.to_vec(), Some(last)),
            _ => (exits.clone(), None),
        };
        if tested.is_empty() {
            if let Some(last) = last {
                out.push(leave(last));
            }
            return Ok(());
        }
        out.push(Stmt::new(
            StmtKind::If {
                branches: tested
                    .iter()
                    .map(|&kind| (test(kind), vec![leave(kind)]))
                    .collect(),
                else_body: last.map(|kind| vec![leave(kind)]),
            },
            None,
        ));
        if never {
            out.done = true;
        }
        Ok(())
    }
}

/// `local ok: boolean, … = pcall(function)`.
fn pcall_local(names: Vec<(String, &'static str)>, function: Expr, span: Span) -> Stmt {
    Stmt::new(
        StmtKind::LocalMulti {
            names: names
                .into_iter()
                .map(|(name, ty)| (name, Some(Type::Named(ty))))
                .collect(),
            values: vec![Expr::call(Expr::name("pcall"), vec![function])],
        },
        Some(span),
    )
}

/// Turns the ways out of a `scope { … }` block's statements into returns from its function:
/// `return v` becomes `return 1, v`, and a `break` or `continue` that leaves the block becomes
/// `return 2` or `return 3`. Loops inside the block keep their own `break` and `continue`, and
/// functions inside it their own `return`.
fn rewrite_exits(stmts: &mut [Stmt], exits: &mut Vec<Exit>) {
    rewrite(stmts, exits, false);
}

fn rewrite(stmts: &mut [Stmt], exits: &mut Vec<Exit>, in_loop: bool) {
    for stmt in stmts {
        match &mut stmt.kind {
            StmtKind::Return(values) => {
                values.insert(0, Expr::number(Exit::Return as i64));
                exits.push(Exit::Return);
            }
            StmtKind::Break if !in_loop => {
                stmt.kind = StmtKind::Return(vec![Expr::number(Exit::Break as i64)]);
                exits.push(Exit::Break);
            }
            StmtKind::Continue if !in_loop => {
                stmt.kind = StmtKind::Return(vec![Expr::number(Exit::Continue as i64)]);
                exits.push(Exit::Continue);
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (_, body) in branches {
                    rewrite(body, exits, in_loop);
                }
                if let Some(body) = else_body {
                    rewrite(body, exits, in_loop);
                }
            }
            StmtKind::Do(body) => rewrite(body, exits, in_loop),
            StmtKind::While { body, .. }
            | StmtKind::NumericFor { body, .. }
            | StmtKind::GenericFor { body, .. } => rewrite(body, exits, true),
            _ => {}
        }
    }
}
