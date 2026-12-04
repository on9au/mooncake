//! Blocks and statements.

use mooncake_span::Diagnostic;

use super::{exprs, items, name, types};
use crate::SyntaxKind::*;
use crate::parser::{
    EXPECTED_ITEM, FOREIGN_KEYWORD, INVALID_ASSIGNMENT_TARGET, ITEM_KEYWORDS, Parser,
};

/// Where a statement appears: only a block's last expression can omit its `;`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Position {
    TopLevel,
    Block,
}

pub(super) const ASSIGN_OPS: &[crate::SyntaxKind] =
    &[Eq, PlusEq, MinusEq, StarEq, SlashEq, PercentEq];

/// `{ statements [tail] }`. An item keyword ends the block: the `}` is missing.
pub(crate) fn block(p: &mut Parser<'_>) {
    p.start(Block);
    let open = p.current_span();
    p.bump();
    while !p.at(RBrace) && !p.at(Eof) && !p.at_any(ITEM_KEYWORDS) {
        statement(p, Position::Block);
    }
    p.expect_closing(RBrace, open);
    p.finish();
}

pub(super) fn statement(p: &mut Parser<'_>, position: Position) {
    match p.current() {
        Semi => p.bump(),
        LetKw => let_stmt(p),
        WhileKw => while_stmt(p),
        ForKw => for_stmt(p),
        ScopeKw => scope_stmt(p),
        OnKw => on_stmt(p),
        DeferKw => defer_stmt(p),
        Ident if (p.at_contextual("val") || p.at_contextual("var")) && p.nth_at(1, Ident) => {
            let span = p.current_span();
            let suggestion = if p.nth_text(0) == "val" {
                "`let`"
            } else {
                "`let mut`"
            };
            let word = p.nth_text(0).to_owned();
            p.push_diagnostic(
                Diagnostic::error(FOREIGN_KEYWORD, span, format!("unknown keyword `{word}`"))
                    .with_label(span, format!("did you mean {suggestion}?")),
            );
            let_stmt(p);
        }
        RParen | RBracket | InterpEnd => {
            let found = p.found();
            p.error_and_bump(
                EXPECTED_ITEM,
                format!("unexpected {found}"),
                "this closing delimiter has no matching opening one",
            );
        }
        _ => expr_stmt(p, position),
    }
}

/// `let [mut] name [: Type] = value;`. Also parses `val`/`var` after their hint.
fn let_stmt(p: &mut Parser<'_>) {
    p.start(LetStmt);
    p.bump();
    p.eat(MutKw);
    name(p);
    if p.eat(Colon) {
        types::type_(p);
    }
    if p.eat(Eq) {
        exprs::expect_expr(p);
    } else {
        p.error_expected("`=`");
    }
    expect_semi(p);
    p.finish();
}

fn while_stmt(p: &mut Parser<'_>) {
    p.start(WhileStmt);
    p.bump();
    exprs::condition(p, "while");
    body_block(p);
    p.finish();
}

/// `for pat in iterable { … }`. The iterable is the one place a range may appear.
fn for_stmt(p: &mut Parser<'_>) {
    p.start(ForStmt);
    p.bump();
    if p.at(LParen) {
        super::delimited(p, TuplePat, (LParen, RParen), |p| {
            if p.at(Ident) {
                name(p);
                true
            } else {
                p.error_expected("a name");
                false
            }
        });
    } else {
        name(p);
    }
    if p.eat(InKw) {
        exprs::expect_expr_with_range(p);
    } else {
        p.error_expected("`in`");
    }
    body_block(p);
    p.finish();
}

/// `scope { … }` or `scope(until: e) { … }`.
fn scope_stmt(p: &mut Parser<'_>) {
    p.start(ScopeStmt);
    p.bump();
    if p.at(LParen) {
        until_clause(p);
    }
    body_block(p);
    p.eat(Semi);
    p.finish();
}

/// `(until: e)` after `scope` or `scoped`, at `(`.
pub(super) fn until_clause(p: &mut Parser<'_>) {
    p.start(UntilClause);
    let open = p.current_span();
    p.bump();
    if p.at_contextual("until") {
        p.bump();
        p.expect(Colon);
    } else {
        p.error_expected("`until:`");
        // `scope(e)`: the expression is still the instance the scope waits for.
        p.eat(Colon);
    }
    exprs::expect_expr(p);
    p.expect_closing(RParen, open);
    p.finish();
}

/// `on signal |params| { … }`. The signal is a postfix expression, so the `|` that starts the
/// listener's parameters isn't read as an operator.
fn on_stmt(p: &mut Parser<'_>) {
    p.start(OnStmt);
    p.bump();
    if p.at_any(&[LBrace, Pipe, PipePipe]) || !exprs::postfix_expr(p) {
        p.error_expected("an event");
    }
    exprs::listener(p);
    p.eat(Semi);
    p.finish();
}

/// `defer { … }`.
fn defer_stmt(p: &mut Parser<'_>) {
    p.start(DeferStmt);
    p.bump();
    block_or_expr(p);
    p.eat(Semi);
    p.finish();
}

/// A block, or after reporting the missing `{`, an expression in its place, so a mistaken
/// `defer print(x);` doesn't swallow the statements after it.
pub(super) fn block_or_expr(p: &mut Parser<'_>) {
    if p.at(LBrace) {
        block(p);
    } else {
        p.error_expected("`{`");
        exprs::expr(p);
    }
}

/// The `{ … }` of a loop or branch.
pub(super) fn body_block(p: &mut Parser<'_>) {
    if p.at(LBrace) {
        block(p);
    } else {
        p.error_expected("`{`");
        p.recover(&[LBrace]);
        if p.at(LBrace) {
            block(p);
        }
    }
}

/// An expression statement, an assignment, or a block's tail expression.
fn expr_stmt(p: &mut Parser<'_>, position: Position) {
    let checkpoint = p.checkpoint();
    let target_start = p.current_start();

    // `if`, `when` and blocks end a statement on their own (`ExprStmt = BlockLike [";"]`).
    if p.at_any(&[LBrace, IfKw, WhenKw]) {
        exprs::block_like(p);
        if position == Position::Block && p.at(RBrace) {
            return;
        }
        p.start_at(checkpoint, ExprStmt);
        p.eat(Semi);
        p.finish();
        return;
    }

    let Some(kind) = exprs::expr(p) else {
        let found = p.found();
        p.error_and_bump(
            crate::parser::EXPECTED_EXPRESSION,
            format!("expected a statement, found {found}"),
            "not the start of a statement",
        );
        return;
    };

    if p.at_any(ASSIGN_OPS) {
        p.start_at(checkpoint, AssignStmt);
        if !matches!(kind, NameRef | FieldExpr | IndexExpr) {
            let span = p.span(target_start..p.last_end());
            let help = if kind == SafeFieldExpr {
                "`?.` may skip the access, so it can't be assigned through; check for nil first"
            } else {
                "only a variable, a field or an indexed element can be assigned"
            };
            p.push_diagnostic(
                Diagnostic::error(INVALID_ASSIGNMENT_TARGET, span, "invalid assignment target")
                    .with_label(span, "can't assign to this")
                    .with_help(help),
            );
        }
        p.bump();
        exprs::expect_expr(p);
        expect_semi(p);
        p.finish();
        return;
    }

    if position == Position::Block && p.at(RBrace) {
        return;
    }
    p.start_at(checkpoint, ExprStmt);
    expect_semi(p);
    p.finish();
}

/// Expects the `;` that ends a statement. A missing one is reported just after the previous token
/// and nothing is skipped, so the next statement still parses.
fn expect_semi(p: &mut Parser<'_>) {
    if !p.eat(Semi) {
        p.error_expected("`;`");
        if !items::at_item_start(p)
            && !exprs::at_expr_start(p)
            && !p.at_any(&[LetKw, WhileKw, ForKw, ScopeKw, OnKw, DeferKw])
        {
            p.recover(&[]);
        }
    }
}
