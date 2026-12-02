//! Types, paths and type parameter lists.

use mooncake_span::Diagnostic;

use super::{delimited, name};
use crate::SyntaxKind::*;
use crate::parser::{EXPECTED_TYPE, Parser};

/// `Path [<T, …>]`, `(T)`, each optionally followed by `?`s. Returns whether a type was there.
pub(crate) fn type_(p: &mut Parser<'_>) -> bool {
    let checkpoint = p.checkpoint();
    match p.current() {
        Ident => {
            p.start(PathType);
            path(p);
            if p.at(Lt) {
                p.start(GenericArgList);
                generic_args_body(p);
                p.finish();
            }
            p.finish();
        }
        LParen => {
            p.start(ParenType);
            let open = p.current_span();
            p.bump();
            type_(p);
            p.expect_closing(RParen, open);
            p.finish();
        }
        FnKw => fn_type(p),
        // `..T`, which only declaration files may write; the resolver checks where.
        DotDot if p.nth_at(1, Ident) => {
            p.start(SpreadType);
            p.bump();
            path(p);
            p.finish();
            return true;
        }
        _ => {
            let found = p.found();
            let at = p.expected_at();
            p.report_missing(
                Diagnostic::error(EXPECTED_TYPE, at, format!("expected a type, found {found}"))
                    .with_label(at, "expected a type here"),
            );
            return false;
        }
    }
    // `T??` is allowed and means `T?` (DESIGN.md §3.1).
    while p.at(Question) {
        p.start_at(checkpoint, NullableType);
        p.bump();
        p.finish();
    }
    true
}

/// `fn(A, B) yields -> R`. The result type takes any `?` after it, so `fn() -> Int?` returns
/// `Int?`; a nullable function type is written `(fn() -> Int)?`, or `fn()?` without a result.
fn fn_type(p: &mut Parser<'_>) {
    p.start(FnType);
    p.bump();
    if p.at(LParen) {
        delimited(p, FnTypeParamList, (LParen, RParen), type_);
    } else {
        p.error_expected("`(`");
    }
    p.eat(YieldsKw);
    if p.at(Arrow) {
        p.start(RetType);
        p.bump();
        type_(p);
        p.finish();
    }
    p.finish();
}

/// `a.b.c`.
pub(crate) fn path(p: &mut Parser<'_>) {
    p.start(Path);
    if p.expect(Ident) {
        while p.at(Dot) && p.nth_at(1, Ident) {
            p.bump();
            p.bump();
        }
    }
    p.finish();
}

/// `<T, U>` after the `<` is current. A closing `>=` is split, so `Array<Int>= x` works.
pub(crate) fn generic_args_body(p: &mut Parser<'_>) {
    let open = p.current_span();
    p.bump();
    loop {
        if p.at(Gt) || p.at(GtEq) {
            break;
        }
        if !type_(p) {
            break;
        }
        if !p.eat(Comma) {
            break;
        }
    }
    if p.at(GtEq) {
        p.split_gt_eq();
    } else if !p.eat(Gt) {
        let found = p.found();
        p.push_diagnostic(
            Diagnostic::error(
                crate::parser::UNCLOSED_DELIMITER,
                open,
                format!("expected `>`, found {found}"),
            )
            .with_label(open, "this `<` is never closed"),
        );
    }
}

/// `<T, U>` declaring type parameters.
pub(crate) fn type_param_list(p: &mut Parser<'_>) {
    delimited(p, TypeParamList, (Lt, Gt), |p| {
        if p.at(Ident) || p.at(DotDot) && p.nth_at(1, Ident) {
            p.start(TypeParam);
            // `..T`: a pack of any number of types.
            p.eat(DotDot);
            name(p);
            p.finish();
            true
        } else {
            p.error_expected("a type parameter name");
            false
        }
    });
}
