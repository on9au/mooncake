//! The grammar of DESIGN.md §2, as recursive descent with a Pratt loop for expressions.

mod decl;
mod exprs;
mod items;
mod stmts;
mod types;

use mooncake_span::Diagnostic;

use crate::SyntaxKind::{self, *};
use crate::parser::{
    EXPECTED_ITEM, ITEM_KEYWORDS, KEYWORD_AS_NAME, MISPLACED_ATTRIBUTE, Parser, WRONG_FILE_KIND,
};
use crate::tree::FileKind;

pub(crate) fn source_file(p: &mut Parser<'_>, kind: FileKind) {
    p.start_root(SourceFile);
    if kind == FileKind::Declaration {
        file_attrs(p);
    }
    while !p.at(Eof) {
        match kind {
            FileKind::Source => top_level(p),
            FileKind::Declaration => decl::decl_item(p),
        }
    }
    p.flush_trivia();
    p.finish();
}

/// One item or statement at the top of a `.mc` file. Whether statements are allowed in this
/// particular file (scripts only, Q6) is checked later, when the file's role is known.
fn top_level(p: &mut Parser<'_>) {
    if items::at_item_start(p) {
        items::item(p);
    } else if p.at(At) {
        let span = p.current_span();
        p.push_diagnostic(
            Diagnostic::error(MISPLACED_ATTRIBUTE, span, "attributes aren't allowed here")
                .with_label(
                    span,
                    "only constructor parameters take attributes in `.mc` files",
                ),
        );
        attrs(p);
    } else if p.at(ExternKw) {
        let span = p.current_span();
        p.push_diagnostic(
            Diagnostic::error(
                WRONG_FILE_KIND,
                span,
                "`extern` declarations belong in `.d.mc` files",
            )
            .with_label(span, "not allowed in a `.mc` file"),
        );
        decl::decl_item(p);
    } else if p.at(RBrace) {
        p.error_and_bump(
            EXPECTED_ITEM,
            "unexpected `}`".to_owned(),
            "this `}` has no matching `{`",
        );
    } else {
        stmts::statement(p, stmts::Position::TopLevel);
    }
}

/// The `@require("…")` attributes at the top of a declaration file, which apply to the file
/// (§3.13). An attribute with another name starts the first declaration instead.
fn file_attrs(p: &mut Parser<'_>) {
    while p.at(At) && p.nth_at(1, Ident) && p.nth_text(1) == "require" {
        p.start(FileAttr);
        attr(p);
        p.finish();
    }
}

/// `{ @name(args) }`, the attributes in front of a declaration.
pub(super) fn attrs(p: &mut Parser<'_>) {
    while p.at(At) {
        attr(p);
    }
}

/// One `@name(args)`, at `@`.
fn attr(p: &mut Parser<'_>) {
    p.start(Attr);
    p.bump();
    // Keywords are fine as attribute names: `@yields`.
    let kind = p.current();
    if kind == Ident || kind.is_keyword() {
        p.bump();
    } else {
        p.error_expected("an attribute name");
    }
    if p.at(LParen) {
        p.start(AttrArgList);
        let open = p.current_span();
        p.bump();
        while !p.at_any(&[RParen, Eof, Semi, LBrace, RBrace]) {
            if p.at(Ident) {
                types::path(p);
            } else if !exprs::literal(p) {
                p.error_expected("an attribute argument");
                p.recover(&[Comma, RParen]);
            }
            if !p.eat(Comma) {
                break;
            }
        }
        p.expect_closing(RParen, open);
        p.finish();
    }
    p.finish();
}

/// The declared name in a declaration.
pub(super) fn name(p: &mut Parser<'_>) {
    let kind = p.current();
    if kind == Ident {
        p.start(Name);
        p.bump();
        p.finish();
    } else if kind.is_keyword()
        && !matches!(
            kind,
            FnKw | ClassKw | InterfaceKw | ImplKw | ExternKw | LetKw
        )
    {
        // `fn open()`: take the keyword as the name, so only this one error is reported.
        let word = p.nth_text(0).to_owned();
        p.error_at_current(
            KEYWORD_AS_NAME,
            format!("`{word}` is a keyword and can't be used as a name"),
            "choose another name",
        );
        p.start(Name);
        p.bump();
        p.finish();
    } else {
        p.error_expected("a name");
    }
}

/// Whether the current token can't continue the construct being parsed, so the caller should stop
/// rather than report another error.
pub(super) fn at_list_stop(p: &mut Parser<'_>) -> bool {
    p.at_any(&[Semi, RBrace, Eof]) || p.at_any(ITEM_KEYWORDS)
}

/// Kinds that are always allowed to end a list without a comma.
pub(super) const CLOSERS: &[SyntaxKind] = &[RParen, RBracket, RBrace, Gt];

/// `open item {, item} [,] close` wrapped in a `node`. `item` returns whether it parsed anything.
pub(super) fn delimited(
    p: &mut Parser<'_>,
    node: SyntaxKind,
    (open, close): (SyntaxKind, SyntaxKind),
    mut item: impl FnMut(&mut Parser<'_>) -> bool,
) {
    // In a declaration header or pattern, a `{` or `->` means the list was left unclosed; in an
    // argument or array list a `{` may start a block expression.
    let header_stops: &[SyntaxKind] = match node {
        ParamList | CtorParamList | TypeParamList | TuplePat | FnTypeParamList => {
            &[LBrace, Arrow, InKw]
        }
        _ => &[],
    };
    let at_stop = |p: &mut Parser<'_>| at_list_stop(p) || p.at_any(header_stops);
    p.start(node);
    let open_span = p.current_span();
    if !p.expect(open) {
        p.finish();
        return;
    }
    loop {
        if p.at(close) || p.at(Eof) {
            break;
        }
        if !item(p) {
            if at_stop(p) {
                break;
            }
            p.recover(&[Comma, close]);
        }
        if p.at(close) {
            break;
        }
        if !p.eat(Comma) {
            if at_stop(p) || p.at_any(CLOSERS) {
                break;
            }
            p.error_expected(&format!("`,` or {}", close.describe()));
            p.recover(&[Comma, close]);
            if !p.eat(Comma) {
                break;
            }
        }
    }
    p.expect_closing(close, open_span);
    p.finish();
}
