//! Expressions, with the precedence table of DESIGN.md §2.

use mooncake_span::Diagnostic;
use rowan::Checkpoint;

use super::{delimited, stmts, types};
use crate::SyntaxKind::{self, *};
use crate::parser::{
    ASSIGNMENT_IN_ARM, CHAINED_COMPARISON, EXPECTED_EXPRESSION, EXPECTED_TOKEN,
    KEYWORD_INTERPOLATION, Parser, RANGE_OUTSIDE_FOR, REDUNDANT_PARENS, SINGLE_PIPE,
    SINGLE_POSTFIX_BANG, SPECIALIZE_ELSE,
};

/// Whether `..`/`..=` may appear: only directly in a `for … in`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ranges {
    Allowed,
    Rejected,
}

/// How an infix operator groups with its neighbours at the same level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Assoc {
    Left,
    Right,
    /// `a < b < c` is an error.
    None,
}

/// Binding power, associativity and node kind of the infix operator at the cursor.
fn infix_op(p: &mut Parser<'_>) -> Option<(u8, Assoc, SyntaxKind)> {
    let op = match p.current() {
        // A single `|` is a mistyped `||`, reported where it's parsed.
        PipePipe | Pipe => (1, Assoc::Left, BinExpr),
        AmpAmp => (2, Assoc::Left, BinExpr),
        EqEq | BangEq => (3, Assoc::None, BinExpr),
        Lt | LtEq | Gt | GtEq => (4, Assoc::None, BinExpr),
        IsKw => (5, Assoc::None, IsExpr),
        Bang if p.nth_at(1, IsKw) => (5, Assoc::None, IsExpr),
        QuestionColon => (6, Assoc::Right, BinExpr),
        DotDot | DotDotEq => (7, Assoc::None, RangeExpr),
        Plus | Minus => (8, Assoc::Left, BinExpr),
        Star | Slash | Percent => (9, Assoc::Left, BinExpr),
        _ => return None,
    };
    Some(op)
}

/// Kinds that can start an expression.
const EXPR_START: &[SyntaxKind] = &[
    Int,
    Number,
    TrueKw,
    FalseKw,
    NilKw,
    StrStart,
    Ident,
    SelfKw,
    SuperKw,
    LParen,
    LBracket,
    LBrace,
    IfKw,
    WhenKw,
    SpecializeKw,
    ReturnKw,
    BreakKw,
    ContinueKw,
    Minus,
    Bang,
    AwaitKw,
    OwnKw,
    Pipe,
    PipePipe,
];

/// Whether an expression can start at the current token.
pub(super) fn at_expr_start(p: &mut Parser<'_>) -> bool {
    p.at_any(EXPR_START)
}

/// Parses an expression, returning the kind of its root node, or `None` without consuming anything
/// if no expression starts here.
pub(super) fn expr(p: &mut Parser<'_>) -> Option<SyntaxKind> {
    expr_bp(p, 0, Ranges::Rejected)
}

/// Parses an expression, reporting one as missing if none starts here.
pub(super) fn expect_expr(p: &mut Parser<'_>) -> Option<SyntaxKind> {
    let kind = expr(p);
    if kind.is_none() {
        missing_expr(p);
    }
    kind
}

pub(super) fn expect_expr_with_range(p: &mut Parser<'_>) {
    if expr_bp(p, 0, Ranges::Allowed).is_none() {
        missing_expr(p);
    }
}

/// Reports a missing expression. A token that can't belong to any enclosing construct is skipped
/// so that parsing moves on.
fn missing_expr(p: &mut Parser<'_>) {
    let found = p.found();
    let at = p.expected_at();
    p.report_missing(
        Diagnostic::error(
            EXPECTED_EXPRESSION,
            at,
            format!("expected an expression, found {found}"),
        )
        .with_label(at, "expected an expression here"),
    );
    if p.at_any(&[
        Question, At, Dot, Colon, ColonColon, Arrow, Star, Slash, Percent,
    ]) {
        p.start(ErrorNode);
        p.bump();
        // `?x`: the expression after the stray token is still part of this one.
        if at_expr_start(p) {
            expr(p);
        }
        p.finish();
    }
}

/// The condition of an `if` or `while`, with a warning for redundant parentheses.
pub(super) fn condition(p: &mut Parser<'_>, keyword: &str) {
    let start = p.current_start();
    if expect_expr(p) == Some(ParenExpr) {
        let span = p.span(start..p.last_end());
        p.push_diagnostic(
            Diagnostic::warning(REDUNDANT_PARENS, span, "redundant parentheses")
                .with_label(
                    span,
                    format!("`{keyword}` conditions don't need parentheses"),
                )
                .with_help("remove them"),
        );
    }
}

fn expr_bp(p: &mut Parser<'_>, min_bp: u8, ranges: Ranges) -> Option<SyntaxKind> {
    let checkpoint = p.checkpoint();
    let mut lhs = prefix(p)?;
    while let Some((bp, assoc, node)) = infix_op(p) {
        if bp < min_bp {
            break;
        }
        let op_span = p.current_span();
        // `a | b`: a lambda can't follow a value, so this is a mistyped `||`, parsed as one.
        if p.at(Pipe) {
            p.push_diagnostic(
                Diagnostic::error(SINGLE_PIPE, op_span, "a single `|` isn't an operator")
                    .with_label(op_span, "expected `||`")
                    .with_help("logical or is `||`"),
            );
        }
        if node == RangeExpr && ranges == Ranges::Rejected {
            p.push_diagnostic(
                Diagnostic::error(RANGE_OUTSIDE_FOR, op_span, "a range can only be iterated")
                    .with_label(op_span, "ranges are only allowed in `for … in`"),
            );
        }
        p.start_at(checkpoint, node);
        if p.at(Bang) {
            p.bump();
        }
        p.bump();
        if node == IsExpr {
            types::type_(p);
        } else {
            let rhs_bp = if assoc == Assoc::Right { bp } else { bp + 1 };
            if expr_bp(p, rhs_bp, ranges).is_none() {
                missing_expr(p);
            }
        }
        p.finish();
        lhs = node;

        if assoc == Assoc::None
            && let Some((next_bp, _, _)) = infix_op(p)
            && next_bp == bp
        {
            let span = p.current_span();
            let op = p.current().describe();
            p.push_diagnostic(
                Diagnostic::error(CHAINED_COMPARISON, span, format!("{op} can't be chained"))
                    .with_label(span, "this operator doesn't group with the one before it")
                    .with_help("add parentheses, or combine the comparisons with `&&`"),
            );
        }
    }
    Some(lhs)
}

/// `-x`, `!x`, `await x` and `own x`, which bind looser than postfix operators.
fn prefix(p: &mut Parser<'_>) -> Option<SyntaxKind> {
    let node = match p.current() {
        Minus | Bang => PrefixExpr,
        AwaitKw => AwaitExpr,
        OwnKw => OwnExpr,
        _ => return postfix(p),
    };
    p.start(node);
    p.bump();
    if prefix(p).is_none() {
        missing_expr(p);
    }
    p.finish();
    Some(node)
}

/// A primary followed by `.x`, `?.x`, calls, indexing and `?`.
fn postfix(p: &mut Parser<'_>) -> Option<SyntaxKind> {
    let checkpoint = p.checkpoint();
    let mut kind = primary(p)?;
    loop {
        kind = match p.current() {
            Dot | QuestionDot => {
                let node = if p.at(Dot) { FieldExpr } else { SafeFieldExpr };
                p.start_at(checkpoint, node);
                p.bump();
                if p.at(Ident) {
                    name_ref(p);
                } else {
                    p.error_expected("a field or method name");
                    // `x.0`: there are no tuples, but the number belongs to this access.
                    if p.at_any(&[Int, Number]) {
                        p.start(ErrorNode);
                        p.bump();
                        p.finish();
                    }
                }
                if p.at(ColonColon) {
                    type_arg_list(p);
                }
                node
            }
            LParen => {
                p.start_at(checkpoint, CallExpr);
                arg_list(p);
                CallExpr
            }
            LBracket => {
                p.start_at(checkpoint, IndexExpr);
                let open = p.current_span();
                p.bump();
                expect_expr(p);
                p.expect_closing(RBracket, open);
                IndexExpr
            }
            Question => {
                p.start_at(checkpoint, TryExpr);
                p.bump();
                TryExpr
            }
            // `x!!`. A single `!` before `is` is the `!is` operator.
            Bang if p.nth_at(1, Bang) => {
                p.start_at(checkpoint, NonNullExpr);
                p.bump();
                p.bump();
                NonNullExpr
            }
            Bang if !p.nth_at(1, IsKw)
                && (p.nth_at(1, PipePipe) || !EXPR_START.contains(&p.nth(1))) =>
            {
                let span = p.current_span();
                p.push_diagnostic(
                    Diagnostic::error(
                        SINGLE_POSTFIX_BANG,
                        span,
                        "a single `!` can't follow a value",
                    )
                    .with_label(span, "expected `!!`")
                    .with_help("to panic when the value is nil, write `!!`"),
                );
                p.start_at(checkpoint, NonNullExpr);
                p.bump();
                NonNullExpr
            }
            _ => break,
        };
        p.finish();
    }
    Some(kind)
}

/// `::<T, U>` after a method name.
fn type_arg_list(p: &mut Parser<'_>) {
    p.start(TypeArgList);
    p.bump();
    if p.at(Lt) {
        types::generic_args_body(p);
    } else {
        p.error_expected("`<`");
        // `::Int`: take the type anyway so the call after it still parses.
        if p.at(Ident) {
            types::type_(p);
        }
    }
    p.finish();
}

pub(super) fn arg_list(p: &mut Parser<'_>) {
    delimited(p, ArgList, (LParen, RParen), |p| {
        if expr(p).is_some() {
            true
        } else {
            missing_expr(p);
            false
        }
    });
}

fn name_ref(p: &mut Parser<'_>) {
    p.start(NameRef);
    p.bump();
    p.finish();
}

/// Parses a number, `true`, `false`, `nil` or string literal. Returns whether there was one.
pub(super) fn literal(p: &mut Parser<'_>) -> bool {
    match p.current() {
        Int | Number | TrueKw | FalseKw | NilKw => {
            p.start(Literal);
            p.bump();
            p.finish();
            true
        }
        StrStart => {
            string(p);
            true
        }
        _ => false,
    }
}

fn primary(p: &mut Parser<'_>) -> Option<SyntaxKind> {
    let kind = match p.current() {
        Int | Number | TrueKw | FalseKw | NilKw => {
            literal(p);
            Literal
        }
        StrStart => {
            string(p);
            StringLit
        }
        Ident => {
            name_ref(p);
            NameRef
        }
        SelfKw => single(p, SelfExpr),
        SuperKw => single(p, SuperExpr),
        BreakKw => single(p, BreakExpr),
        ContinueKw => single(p, ContinueExpr),
        LParen => {
            p.start(ParenExpr);
            let open = p.current_span();
            p.bump();
            expect_expr(p);
            p.expect_closing(RParen, open);
            p.finish();
            ParenExpr
        }
        LBracket => {
            delimited(p, ArrayLit, (LBracket, RBracket), |p| {
                if expr(p).is_some() {
                    true
                } else {
                    missing_expr(p);
                    false
                }
            });
            ArrayLit
        }
        LBrace | IfKw | WhenKw => block_like(p),
        SpecializeKw => {
            specialize_expr(p);
            SpecializeExpr
        }
        ReturnKw => {
            p.start(ReturnExpr);
            p.bump();
            if at_expr_start(p) {
                expr(p);
            }
            p.finish();
            ReturnExpr
        }
        Pipe | PipePipe => {
            lambda(p);
            LambdaExpr
        }
        _ => return None,
    };
    Some(kind)
}

/// A primary expression and its postfix operators, such as the event of `on`. Returns whether
/// there was one.
pub(super) fn postfix_expr(p: &mut Parser<'_>) -> bool {
    postfix(p).is_some()
}

/// The listener of `on signal |params| { … }`: a lambda whose body is a block. The parameters may
/// be left out when the event passes none.
pub(super) fn listener(p: &mut Parser<'_>) {
    p.start(LambdaExpr);
    if p.at_any(&[Pipe, PipePipe]) {
        lambda_params(p);
    }
    stmts::block_or_expr(p);
    p.finish();
}

/// `|a, b: T| body`, `|| body` or `|x| -> T { … }`. The body is a whole expression, so a lambda
/// extends as far to the right as it can.
fn lambda(p: &mut Parser<'_>) {
    p.start(LambdaExpr);
    lambda_params(p);
    if p.at(Arrow) {
        p.start(RetType);
        p.bump();
        types::type_(p);
        p.finish();
        if p.at(LBrace) {
            stmts::block(p);
        } else {
            let span = p.expected_at();
            let found = p.found();
            p.push_diagnostic(
                Diagnostic::error(
                    EXPECTED_TOKEN,
                    span,
                    format!("expected `{{`, found {found}"),
                )
                .with_label(span, "a lambda with a result type needs a block body")
                .with_help("put the body in braces, or leave the result type out"),
            );
            expect_expr(p);
        }
    } else {
        expect_expr(p);
    }
    p.finish();
}

/// `|a, b: T|` or `||`, at the first pipe.
fn lambda_params(p: &mut Parser<'_>) {
    if p.at(PipePipe) {
        p.start(LambdaParamList);
        p.bump();
        p.finish();
    } else {
        // Not `delimited`: when the closing `|` is missing, the body most likely starts where
        // the parameters stop, so it's reported once and parsing goes on from there.
        p.start(LambdaParamList);
        let open = p.current_span();
        p.bump();
        while p.at(Ident) {
            p.start(LambdaParam);
            super::name(p);
            if p.eat(Colon) {
                types::type_(p);
            }
            p.finish();
            if !p.eat(Comma) {
                break;
            }
        }
        p.expect_closing(Pipe, open);
        p.finish();
    }
}

fn single(p: &mut Parser<'_>, node: SyntaxKind) -> SyntaxKind {
    p.start(node);
    p.bump();
    p.finish();
    node
}

/// A block, `if` or `when`: the expressions that can end a statement without `;`.
pub(super) fn block_like(p: &mut Parser<'_>) -> SyntaxKind {
    match p.current() {
        IfKw => {
            if_expr(p);
            IfExpr
        }
        WhenKw => {
            when_expr(p);
            WhenExpr
        }
        _ => {
            stmts::block(p);
            Block
        }
    }
}

fn if_expr(p: &mut Parser<'_>) {
    p.start(IfExpr);
    p.bump();
    condition(p, "if");
    stmts::body_block(p);
    if p.eat(ElseKw) {
        if p.at(IfKw) {
            if_expr(p);
        } else {
            stmts::body_block(p);
        }
    }
    p.finish();
}

/// `when [subject] { conds => body, … }`.
fn when_expr(p: &mut Parser<'_>) {
    p.start(WhenExpr);
    p.bump();
    if !p.at(LBrace) {
        expect_expr(p);
    }
    arm_block(p, |p| {
        p.start(WhenArm);
        loop {
            when_cond(p);
            if !p.eat(Comma) {
                break;
            }
        }
        arm_body(p);
        p.finish();
    });
    p.finish();
}

fn when_cond(p: &mut Parser<'_>) {
    p.start(WhenCond);
    if p.at(ElseKw) {
        p.bump();
    } else if p.at(IsKw) || p.at(Bang) && p.nth_at(1, IsKw) {
        p.eat(Bang);
        p.bump();
        types::type_(p);
    } else {
        expect_expr(p);
    }
    p.finish();
}

/// `specialize subject { is T => fast, else => generic }`.
fn specialize_expr(p: &mut Parser<'_>) {
    p.start(SpecializeExpr);
    let keyword = p.current_span();
    p.bump();
    expect_expr(p);
    let mut else_seen = false;
    arm_block(p, |p| {
        p.start(SpecializeArm);
        let arm_start = p.current_span();
        if else_seen {
            p.push_diagnostic(
                Diagnostic::error(SPECIALIZE_ELSE, arm_start, "arm after the `else` arm")
                    .with_label(arm_start, "the generic `else` arm must come last"),
            );
        }
        if p.eat(ElseKw) {
            else_seen = true;
        } else if p.eat(IsKw) {
            types::type_(p);
        } else {
            p.error_expected("`is` or `else`");
        }
        arm_body(p);
        p.finish();
    });
    if !else_seen {
        p.push_diagnostic(
            Diagnostic::error(SPECIALIZE_ELSE, keyword, "`specialize` needs an `else` arm")
                .with_label(keyword, "this has no generic `else => …` path")
                .with_help("the `else` arm is the generic path; it must be correct on its own"),
        );
    }
    p.finish();
}

/// `{ arm, arm }` of a `when` or `specialize`.
fn arm_block(p: &mut Parser<'_>, mut arm: impl FnMut(&mut Parser<'_>)) {
    let open = p.current_span();
    if !p.expect(LBrace) {
        return;
    }
    while !p.at(RBrace) && !p.at(Eof) && !p.at_any(crate::parser::ITEM_KEYWORDS) {
        let before = p.current_start();
        arm(p);
        if p.current_start() == before && !p.at(RBrace) {
            // The arm consumed nothing: skip a token so the loop makes progress.
            p.recover(&[Comma]);
            p.eat(Comma);
        }
    }
    p.expect_closing(RBrace, open);
}

/// `=> body` of an arm, with its separating comma (Q39: optional before `}`, never needed after a
/// block body).
fn arm_body(p: &mut Parser<'_>) {
    if !p.expect(FatArrow) {
        p.recover(&[Comma, FatArrow]);
        if !p.eat(FatArrow) {
            p.eat(Comma);
            return;
        }
    }
    if p.at(LBrace) {
        stmts::block(p);
        p.eat(Comma);
        return;
    }
    let checkpoint = p.checkpoint();
    let start = p.current_start();
    expect_expr(p);
    if p.at_any(stmts::ASSIGN_OPS) {
        assignment_in_arm(p, checkpoint, start);
    }
    if !p.eat(Comma) && !p.at(RBrace) {
        p.error_expected("`,` or `}`");
        p.recover(&[Comma]);
        p.eat(Comma);
    }
}

/// `=> x += 1,`: an assignment is a statement, so it can only be an arm's body inside a block.
/// The whole assignment goes into an `ErrorNode`, so the arm has no value to check.
fn assignment_in_arm(p: &mut Parser<'_>, checkpoint: Checkpoint, start: u32) {
    p.start_at(checkpoint, ErrorNode);
    p.bump();
    expect_expr(p);
    p.finish();
    let span = p.span(start..p.last_end());
    let text = p.text(span);
    let help = if text.contains('\n') {
        "put it in a block: `=> { …; }`".to_owned()
    } else {
        format!("put it in a block: `=> {{ {text}; }}`")
    };
    p.push_diagnostic(
        Diagnostic::error(
            ASSIGNMENT_IN_ARM,
            span,
            "an assignment can't be the body of an arm",
        )
        .with_label(span, "assignments are statements, not values")
        .with_help(help),
    );
}

/// A string literal with its interpolations.
fn string(p: &mut Parser<'_>) {
    p.start(StringLit);
    p.bump();
    loop {
        match p.current() {
            StrText | Escape => p.bump(),
            InterpStart => interpolation(p),
            Dollar => short_interpolation(p),
            StrEnd => {
                p.bump();
                break;
            }
            // An unterminated string, which the lexer reported. Whatever it swallowed (often the
            // `;`) would otherwise be reported again as missing.
            _ => {
                p.suppress_missing_here();
                break;
            }
        }
    }
    p.finish();
}

/// `${ expr }`.
fn interpolation(p: &mut Parser<'_>) {
    p.start(Interp);
    p.bump();
    expect_expr(p);
    if !p.eat(InterpEnd) {
        if !p.at_any(&[StrEnd, Eof]) {
            p.error_expected("`}`");
            p.start(ErrorNode);
            while !p.at_any(&[InterpEnd, StrEnd, Eof]) {
                p.bump();
            }
            p.finish();
        }
        p.eat(InterpEnd);
    }
    p.finish();
}

/// `$name` or `$self`.
fn short_interpolation(p: &mut Parser<'_>) {
    p.start(ShortInterp);
    p.bump();
    match p.current() {
        Ident => name_ref(p),
        SelfKw => {
            single(p, SelfExpr);
        }
        _ => {
            let word = p.nth_text(0).to_owned();
            let span = p.current_span();
            p.push_diagnostic(
                Diagnostic::error(
                    KEYWORD_INTERPOLATION,
                    span,
                    format!("`${word}` interpolates the keyword `{word}`"),
                )
                .with_label(span, "`$` must be followed by a variable name")
                .with_help(format!("write `\\${word}` for the literal text")),
            );
            p.start(ErrorNode);
            p.bump();
            p.finish();
        }
    }
    p.finish();
}
