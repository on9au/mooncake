//! Declaration files (`.d.mc`): `extern` classes, interfaces, functions, lets and namespaces
//! (DESIGN.md §5, Q36–Q38, Q40).

use mooncake_span::Diagnostic;

use super::{attrs, delimited, exprs, items, name, types};
use crate::SyntaxKind::{self, *};
use crate::parser::{BODY_MISMATCH, INVALID_OPERATOR, MISPLACED_MODIFIER, Parser, WRONG_FILE_KIND};

/// Operators an `operator` member may declare (Q37). `-` with no parameters is negation.
const OPERATORS: &[SyntaxKind] = &[Plus, Minus, Star, Slash, Percent, EqEq, Lt, LtEq];

/// Where a declaration-file member sits, which decides what it may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// The top of the file, where every declaration starts with `extern`.
    File,
    Namespace,
    Class,
}

/// One top-level declaration of a `.d.mc` file.
pub(super) fn decl_item(p: &mut Parser<'_>) {
    if p.at(ImportKw) {
        let checkpoint = p.checkpoint();
        items::import(p, checkpoint);
        return;
    }
    if p.at(RBrace) {
        p.error_and_bump(
            crate::parser::EXPECTED_ITEM,
            "unexpected `}`".to_owned(),
            "this `}` has no matching `{`",
        );
        return;
    }
    member(p, Scope::File);
}

fn member(p: &mut Parser<'_>, scope: Scope) {
    let checkpoint = p.checkpoint();
    attrs(p);
    let extern_span = p.at(ExternKw).then(|| p.current_span());
    p.eat(ExternKw);
    match (scope, extern_span) {
        (Scope::File, None) => {
            let span = p.current_span();
            let found = p.found();
            let message = if items::at_item_start(p) || p.at_any(&[LetKw, FnKw]) {
                "declaration files hold only `extern` declarations"
            } else {
                "expected an `extern` declaration"
            };
            p.push_diagnostic(
                Diagnostic::error(WRONG_FILE_KIND, span, format!("{message}, found {found}"))
                    .with_label(span, "add `extern`, or move code into a `.mc` file"),
            );
            if !p.at_any(&[ClassKw, InterfaceKw, FnKw, LetKw]) && !p.at_contextual("namespace") {
                p.start_at(checkpoint, ErrorNode);
                p.recover(&[ExternKw, At]);
                if !p.at(ExternKw) && !p.at(At) && !p.at(Eof) && !p.at(RBrace) {
                    // `recover` stopped at an item keyword; consume it so the file loop moves on.
                    p.bump();
                }
                p.finish();
                return;
            }
        }
        (Scope::Namespace | Scope::Class, Some(span)) => {
            p.push_diagnostic(
                Diagnostic::error(
                    MISPLACED_MODIFIER,
                    span,
                    "`extern` is only needed at the top",
                )
                .with_label(span, "members of an extern declaration are already extern"),
            );
        }
        _ => {}
    }

    let static_span = p.at(StaticKw).then(|| p.current_span());
    p.eat(StaticKw);
    if let Some(span) = static_span
        && scope != Scope::Class
    {
        p.push_diagnostic(
            Diagnostic::error(
                MISPLACED_MODIFIER,
                span,
                "`static` only applies to class members",
            )
            .with_label(span, "remove `static`"),
        );
    }

    match p.current() {
        ClassKw if scope != Scope::Class => extern_class(p, checkpoint),
        InterfaceKw if scope == Scope::File => items::interface_decl(p, checkpoint),
        FnKw => extern_fn(p, checkpoint),
        LetKw => extern_let(p, checkpoint),
        Ident if p.at_contextual("namespace") && scope != Scope::Class => {
            namespace(p, checkpoint);
        }
        ConstructorKw if scope == Scope::Class => constructor(p, checkpoint),
        OperatorKw if scope == Scope::Class => operator(p, checkpoint),
        _ => {
            p.start_at(checkpoint, ErrorNode);
            let what = match scope {
                Scope::Class => "`let`, `fn`, `constructor` or `operator`",
                _ => "`class`, `fn`, `let` or `namespace`",
            };
            let found = p.found();
            p.error_at_current(
                crate::parser::EXPECTED_ITEM,
                format!("expected {what}, found {found}"),
                "not allowed here",
            );
            if !p.at(RBrace) {
                p.bump();
            }
            p.recover(&[At, ExternKw]);
            p.finish();
        }
    }
}

/// `class Name [<T>] [: Super] { members }`.
fn extern_class(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternClass);
    p.bump();
    name(p);
    if p.at(Lt) {
        types::type_param_list(p);
    }
    if p.eat(Colon) {
        types::type_(p);
    }
    member_block(p, Scope::Class);
    p.finish();
}

/// `namespace Name { members }`.
fn namespace(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternNamespace);
    p.bump_as(NamespaceKw);
    name(p);
    member_block(p, Scope::Namespace);
    p.finish();
}

fn member_block(p: &mut Parser<'_>, scope: Scope) {
    let open = p.current_span();
    if !p.expect(LBrace) {
        return;
    }
    // `extern class` or `extern namespace` is the next top-level declaration: the `}` is missing.
    // Any other `extern` is a member that shouldn't say it, which `member` reports.
    while !p.at(RBrace) && !p.at(Eof) && !at_top_level_extern(p) {
        let before = p.current_start();
        member(p, scope);
        if p.current_start() == before && !p.at(RBrace) && !p.at(Eof) {
            p.start(ErrorNode);
            p.bump();
            p.finish();
        }
    }
    p.expect_closing(RBrace, open);
}

fn at_top_level_extern(p: &mut Parser<'_>) -> bool {
    p.at(ExternKw) && (p.nth_at(1, ClassKw) || p.nth_at(1, Ident) && p.nth_text(1) == "namespace")
}

/// `fn name [<T>] (params) [-> Type];`.
fn extern_fn(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternFn);
    p.bump();
    name(p);
    if p.at(Lt) {
        types::type_param_list(p);
    }
    ext_param_list(p);
    if p.at(Arrow) {
        items::ret_type(p);
    }
    end_without_body(p);
    p.finish();
}

/// `let [mut] name: Type;`.
fn extern_let(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternLet);
    p.bump();
    p.eat(MutKw);
    name(p);
    if p.expect(Colon) {
        types::type_(p);
    }
    if p.at(Eq) {
        let span = p.current_span();
        p.push_diagnostic(
            Diagnostic::error(BODY_MISMATCH, span, "extern declarations have no values")
                .with_label(span, "the value comes from the engine or the runtime"),
        );
        p.recover(&[]);
    } else {
        semi(p);
    }
    p.finish();
}

/// `constructor(params);`.
fn constructor(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternConstructor);
    p.bump();
    ext_param_list(p);
    end_without_body(p);
    p.finish();
}

/// `operator + (params) -> Type;`.
fn operator(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ExternOperator);
    p.bump();
    if p.at_any(OPERATORS) {
        p.bump();
    } else {
        let span = p.current_span();
        let found = p.found();
        p.push_diagnostic(
            Diagnostic::error(INVALID_OPERATOR, span, format!("{found} can't be declared"))
                .with_label(span, "not a declarable operator")
                .with_help("the operators are `+ - * / % == < <=`; `-` with no parameters negates"),
        );
        if !p.at(LParen) {
            p.start(ErrorNode);
            p.bump();
            p.finish();
        }
    }
    ext_param_list(p);
    if p.at(Arrow) {
        items::ret_type(p);
    } else {
        p.error_expected("`->` and the result type");
    }
    end_without_body(p);
    p.finish();
}

/// Expects the `;` ending a bodiless declaration, reporting a body if there is one.
fn end_without_body(p: &mut Parser<'_>) {
    if p.at(LBrace) {
        let span = p.current_span();
        p.push_diagnostic(
            Diagnostic::error(BODY_MISMATCH, span, "extern functions have no body").with_label(
                span,
                "the implementation comes from the engine or the runtime",
            ),
        );
        super::stmts::block(p);
        p.eat(Semi);
    } else {
        semi(p);
    }
}

fn semi(p: &mut Parser<'_>) {
    if !p.eat(Semi) {
        p.error_expected("`;`");
        p.recover(&[At, ExternKw, FnKw, LetKw]);
    }
}

/// `( [..]name: Type [= literal], … )`.
fn ext_param_list(p: &mut Parser<'_>) {
    delimited(p, ParamList, (LParen, RParen), |p| {
        if !p.at(Ident) && !p.at(DotDot) {
            p.error_expected("a parameter");
            return false;
        }
        p.start(Param);
        p.eat(DotDot);
        name(p);
        p.expect(Colon);
        types::type_(p);
        if p.at(Eq) {
            p.start(DefaultValue);
            p.bump();
            p.eat(Minus);
            if !exprs::literal(p) {
                p.error_expected("a literal default value");
            }
            p.finish();
        }
        p.finish();
        true
    });
}
