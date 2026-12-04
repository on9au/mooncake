//! Items: functions, classes, interfaces and impl blocks.

use mooncake_span::{Diagnostic, Span};

use super::{attrs, delimited, name, stmts, types};
use crate::SyntaxKind::{self, *};
use crate::parser::{
    BODY_MISMATCH, EXPECTED_ITEM, FOREIGN_KEYWORD, GENERICS_IN_SOURCE, METHOD_IN_CLASS_BODY,
    MISPLACED_MODIFIER, OVERRIDE_KEYWORD, Parser,
};

const MODIFIERS: &[SyntaxKind] = &[PubKw, OpenKw, AbstractKw, SealedKw, FinalKw, StaticKw];

/// Where a function appears, which decides its allowed modifiers and whether it has a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FnContext {
    TopLevel,
    Impl,
    Interface,
    /// A method written inside a class body, which is already an error.
    ClassBody,
}

pub(super) fn at_item_start(p: &mut Parser<'_>) -> bool {
    if p.at_any(&[FnKw, ClassKw, InterfaceKw, ImplKw, ImportKw, ScopedKw]) {
        return true;
    }
    // `fun name` gets a "did you mean `fn`" hint and is parsed as a function.
    if p.at_contextual("fun") && p.nth_at(1, Ident) {
        return true;
    }
    if p.at_any(MODIFIERS) {
        let mut n = 0;
        while MODIFIERS.contains(&p.nth(n)) {
            n += 1;
        }
        return matches!(
            p.nth(n),
            FnKw | ClassKw | InterfaceKw | ImplKw | ImportKw | ScopedKw
        );
    }
    false
}

/// The modifiers before an item, with their spans, after they've been added to the tree.
struct Modifiers(Vec<(SyntaxKind, Span)>);

impl Modifiers {
    fn parse(p: &mut Parser<'_>) -> Self {
        let mut found = Vec::new();
        while p.at_any(MODIFIERS) {
            found.push((p.current(), p.current_span()));
            p.bump();
        }
        Self(found)
    }

    fn has(&self, kind: SyntaxKind) -> bool {
        self.0.iter().any(|(k, _)| *k == kind)
    }

    /// Reports every modifier not in `allowed`, explaining with `why`.
    fn reject_others(&self, p: &mut Parser<'_>, allowed: &[SyntaxKind], what: &str) {
        for &(kind, span) in &self.0 {
            if !allowed.contains(&kind) {
                p.push_diagnostic(
                    Diagnostic::error(
                        MISPLACED_MODIFIER,
                        span,
                        format!("{} isn't allowed on {what}", kind.describe()),
                    )
                    .with_label(span, "remove this modifier"),
                );
            }
        }
    }
}

pub(super) fn item(p: &mut Parser<'_>) {
    let checkpoint = p.checkpoint();
    let modifiers = Modifiers::parse(p);
    if p.at(FnKw) || p.at_contextual("fun") {
        fn_decl(p, checkpoint, &modifiers, FnContext::TopLevel);
    } else if p.at_any(&[ClassKw, ScopedKw]) {
        class_decl(p, checkpoint, &modifiers);
    } else if p.at(InterfaceKw) {
        modifiers.reject_others(p, &[PubKw], "an interface");
        interface_decl(p, checkpoint);
    } else if p.at(ImplKw) {
        modifiers.reject_others(p, &[], "an impl block; mark its methods `pub` instead");
        impl_block(p, checkpoint);
    } else if p.at(ImportKw) {
        modifiers.reject_others(p, &[], "an import; imports are private to their file");
        import(p, checkpoint);
    } else {
        p.start_at(checkpoint, ErrorNode);
        p.error_expected("an item after the modifiers");
        p.recover(&[]);
        p.finish();
    }
}

// ---- imports --------------------------------------------------------------------------------

/// `import a.b.C;`, `import a.b.{C, d};` or `import a.b;` (§3.13), at `import`.
pub(super) fn import(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, Import);
    p.bump();
    p.start(Path);
    if p.at(Ident) {
        p.bump();
        while p.at(Dot) && p.nth_at(1, Ident) {
            p.bump();
            p.bump();
        }
    } else {
        p.error_expected("a module path");
    }
    p.finish();
    if p.at(Dot) && p.nth_at(1, LBrace) {
        p.bump();
        p.start(ImportList);
        let open = p.current_span();
        p.bump();
        while !p.at_any(&[RBrace, Eof, Semi]) {
            if p.at(Ident) {
                name(p);
            } else {
                p.error_expected("the name of an item");
                if !p.recover(&[Comma, RBrace]) && !p.at(Comma) {
                    break;
                }
            }
            if !p.eat(Comma) {
                break;
            }
        }
        p.expect_closing(RBrace, open);
        p.finish();
    }
    if !p.eat(Semi) {
        p.error_expected("`;` after the import");
    }
    p.finish();
}

// ---- functions ------------------------------------------------------------------------------

fn fn_decl(
    p: &mut Parser<'_>,
    checkpoint: rowan::Checkpoint,
    modifiers: &Modifiers,
    context: FnContext,
) {
    p.start_at(checkpoint, FnDecl);
    match context {
        FnContext::TopLevel => modifiers.reject_others(p, &[PubKw], "a top-level function"),
        FnContext::Impl | FnContext::ClassBody => {
            modifiers.reject_others(p, &[PubKw, OpenKw, AbstractKw, FinalKw], "a method");
        }
        FnContext::Interface => modifiers.reject_others(p, &[], "an interface method"),
    }
    if p.at_contextual("fun") {
        let span = p.current_span();
        p.push_diagnostic(
            Diagnostic::error(FOREIGN_KEYWORD, span, "unknown keyword `fun`")
                .with_label(span, "did you mean `fn`?"),
        );
    }
    p.bump();
    name(p);
    if p.at(Lt) {
        generics_in_source(p);
    }
    param_list(p);
    p.eat(YieldsKw);
    if p.at(Arrow) {
        ret_type(p);
    }

    // The body's `{`, or the `;` that ends a bodiless signature.
    let body_at = p.current_span();
    let has_body = p.at(LBrace);
    if has_body {
        stmts::block(p);
    } else if !p.eat(Semi) {
        p.error_expected("`{` or `;`");
        p.recover(&[LBrace]);
        if p.at(LBrace) {
            stmts::block(p);
        }
    }
    check_body(p, body_at, has_body, modifiers, context);
    p.finish();
}

/// Checks that a function has a body exactly when its context requires one.
fn check_body(
    p: &mut Parser<'_>,
    at: Span,
    has_body: bool,
    modifiers: &Modifiers,
    context: FnContext,
) {
    let (message, label, help) = match context {
        FnContext::TopLevel if !has_body => (
            "a function needs a body",
            "expected `{ … }` instead of `;`",
            None,
        ),
        FnContext::Interface if has_body => (
            "interface methods have no body",
            "remove this body",
            Some("implement the method in `impl Interface for Class`"),
        ),
        FnContext::Impl | FnContext::ClassBody => {
            let is_abstract = modifiers.has(AbstractKw);
            if is_abstract && has_body {
                ("an `abstract` method has no body", "remove this body", None)
            } else if !is_abstract && !has_body {
                (
                    "a method needs a body",
                    "expected `{ … }` instead of `;`",
                    Some("only `abstract` methods end with `;`"),
                )
            } else {
                return;
            }
        }
        _ => return,
    };
    let mut diagnostic = Diagnostic::error(BODY_MISMATCH, at, message).with_label(at, label);
    if let Some(help) = help {
        diagnostic = diagnostic.with_help(help);
    }
    p.push_diagnostic(diagnostic);
}

/// `<T>` on a declaration in a `.mc` file: parsed, but only declaration files may use it.
fn generics_in_source(p: &mut Parser<'_>) {
    let start = p.current_start();
    types::type_param_list(p);
    let span = p.span(start..p.last_end());
    p.push_diagnostic(
        Diagnostic::error(
            GENERICS_IN_SOURCE,
            span,
            "generic declarations aren't supported",
        )
        .with_label(
            span,
            "only `.d.mc` declaration files may declare type parameters",
        ),
    );
}

/// `( [self ,] name: Type, … )`.
fn param_list(p: &mut Parser<'_>) {
    delimited(p, ParamList, (LParen, RParen), |p| {
        if p.at(SelfKw) {
            p.start(SelfParam);
            p.bump();
            p.finish();
            true
        } else if p.at(Ident) {
            p.start(Param);
            name(p);
            p.expect(Colon);
            types::type_(p);
            p.finish();
            true
        } else {
            p.error_expected("a parameter");
            false
        }
    });
}

pub(super) fn ret_type(p: &mut Parser<'_>) {
    p.start(RetType);
    p.bump();
    types::type_(p);
    p.finish();
}

// ---- classes --------------------------------------------------------------------------------

fn class_decl(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint, modifiers: &Modifiers) {
    p.start_at(checkpoint, ClassDecl);
    for &(kind, span) in &modifiers.0 {
        if kind == FinalKw {
            p.push_diagnostic(
                Diagnostic::error(MISPLACED_MODIFIER, span, "classes are final by default")
                    .with_label(span, "remove `final`"),
            );
        }
    }
    modifiers.reject_others(
        p,
        &[PubKw, OpenKw, AbstractKw, SealedKw, FinalKw],
        "a class",
    );
    let class_mods: Vec<_> = modifiers
        .0
        .iter()
        .filter(|(k, _)| matches!(k, OpenKw | AbstractKw | SealedKw))
        .collect();
    if let [_, (kind, span), ..] = class_mods.as_slice() {
        p.push_diagnostic(
            Diagnostic::error(
                MISPLACED_MODIFIER,
                *span,
                "a class takes at most one of `open`, `abstract` and `sealed`",
            )
            .with_label(*span, format!("remove {}", kind.describe())),
        );
    }

    // `scoped` or `scoped(until: e)`, written directly before `class`.
    if p.eat(ScopedKw) && p.at(LParen) {
        stmts::until_clause(p);
    }
    if !p.eat(ClassKw) {
        p.error_expected("`class`");
        if !p.at(Ident) {
            p.finish();
            return;
        }
    }
    name(p);
    if p.at(Lt) {
        generics_in_source(p);
    }
    if p.at(LParen) {
        ctor_param_list(p);
    }
    if p.at(Colon) {
        super_call(p);
    }
    if p.at(LBrace) {
        class_body(p);
    } else if !p.eat(Semi) {
        p.error_expected("`{` or `;`");
        p.recover(&[LBrace]);
        if p.at(LBrace) {
            class_body(p);
        }
    }
    p.finish();
}

fn ctor_param_list(p: &mut Parser<'_>) {
    delimited(p, CtorParamList, (LParen, RParen), |p| {
        if !p.at_any(&[At, PubKw, LetKw, Ident]) {
            p.error_expected("a constructor parameter");
            return false;
        }
        p.start(CtorParam);
        attrs(p);
        let pub_span = p.at(PubKw).then(|| p.current_span());
        p.eat(PubKw);
        if p.eat(LetKw) {
            p.eat(MutKw);
        } else if let Some(span) = pub_span {
            p.push_diagnostic(
                Diagnostic::error(MISPLACED_MODIFIER, span, "`pub` needs `let` here").with_label(
                    span,
                    "write `pub let` to make this parameter a public field",
                ),
            );
        }
        name(p);
        p.expect(Colon);
        types::type_(p);
        p.finish();
        true
    });
}

/// `: Base(args)`.
fn super_call(p: &mut Parser<'_>) {
    p.start(SuperCall);
    p.bump();
    types::path(p);
    if p.at(LParen) {
        super::exprs::arg_list(p);
    } else {
        let at = p.expected_at();
        let found = p.found();
        p.report_missing(
            Diagnostic::error(
                crate::parser::EXPECTED_TOKEN,
                at,
                format!("expected `(`, found {found}"),
            )
            .with_label(at, "a superclass is called like a constructor")
            .with_help("write `: Base()`, with the superclass's constructor arguments"),
        );
    }
    p.finish();
}

fn class_body(p: &mut Parser<'_>) {
    p.start(ClassBody);
    let open = p.current_span();
    p.bump();
    loop {
        if p.at_any(&[
            RBrace,
            Eof,
            ClassKw,
            InterfaceKw,
            ImplKw,
            ExternKw,
            SealedKw,
            ScopedKw,
        ]) {
            break;
        }
        if p.at(InitKw) {
            p.start(InitBlock);
            p.bump();
            if p.at(LBrace) {
                stmts::block(p);
            } else {
                p.error_expected("`{`");
            }
            p.finish();
        } else if p.at(LetKw) || p.at(PubKw) && p.nth_at(1, LetKw) {
            field_decl(p);
        } else if p.at(FnKw) || p.at_any(MODIFIERS) && fn_after_modifiers(p) {
            method_in_class_body(p);
        } else if p.at_any(&[PubKw, OpenKw, AbstractKw]) {
            // A modifier that starts no member: the class body ended without its `}`.
            break;
        } else {
            p.error_expected("a field or `init` block");
            // Nothing skipped means a sync token that starts no member: the body has ended.
            if !p.recover(&[LetKw, InitKw, FnKw, PubKw]) {
                break;
            }
        }
    }
    p.expect_closing(RBrace, open);
    p.finish();
}

fn fn_after_modifiers(p: &mut Parser<'_>) -> bool {
    let mut n = 0;
    while MODIFIERS.contains(&p.nth(n)) {
        n += 1;
    }
    p.nth_at(n, FnKw)
}

fn method_in_class_body(p: &mut Parser<'_>) {
    let start = p.current_start();
    let checkpoint = p.checkpoint();
    let modifiers = Modifiers::parse(p);
    let end = p.current_span().end();
    let span = p.span(start..end);
    p.push_diagnostic(
        Diagnostic::error(METHOD_IN_CLASS_BODY, span, "methods go in an impl block")
            .with_label(span, "a class body holds only fields and `init` blocks")
            .with_help("move this method into `impl ClassName { … }`"),
    );
    fn_decl(p, checkpoint, &modifiers, FnContext::ClassBody);
}

/// `[pub] let [mut] name: Type = value;`.
fn field_decl(p: &mut Parser<'_>) {
    p.start(FieldDecl);
    p.eat(PubKw);
    p.bump();
    p.eat(MutKw);
    name(p);
    if p.at(Colon) {
        p.bump();
        types::type_(p);
    } else {
        p.error_expected("`:` and the field's type");
    }
    if p.eat(Eq) {
        super::exprs::expect_expr(p);
    } else {
        let at = p.expected_at();
        let found = p.found();
        p.report_missing(
            Diagnostic::error(
                crate::parser::EXPECTED_TOKEN,
                at,
                format!("expected `=`, found {found}"),
            )
            .with_label(at, "a field needs an initializer")
            .with_help("give it a value, or make it a constructor parameter with `let`"),
        );
    }
    if !p.eat(Semi) {
        p.error_expected("`;`");
        p.recover(&[LetKw, InitKw, PubKw]);
    }
    p.finish();
}

// ---- interfaces and impl blocks -------------------------------------------------------------

pub(super) fn interface_decl(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, InterfaceDecl);
    p.bump();
    name(p);
    if p.at(Colon) {
        p.start(InterfaceSupers);
        p.bump();
        types::path(p);
        while p.eat(Comma) {
            types::path(p);
        }
        p.finish();
    }
    member_block(p, FnContext::Interface);
    p.finish();
}

fn impl_block(p: &mut Parser<'_>, checkpoint: rowan::Checkpoint) {
    p.start_at(checkpoint, ImplBlock);
    p.bump();
    types::path(p);
    if p.eat(ForKw) {
        types::path(p);
    }
    member_block(p, FnContext::Impl);
    p.finish();
}

/// `{ fn … }` of an impl block or interface.
fn member_block(p: &mut Parser<'_>, context: FnContext) {
    let open = p.current_span();
    if !p.expect(LBrace) {
        p.recover(&[LBrace]);
        if !p.eat(LBrace) {
            return;
        }
    }
    loop {
        if p.at_any(&[
            RBrace,
            Eof,
            ClassKw,
            InterfaceKw,
            ImplKw,
            ExternKw,
            SealedKw,
            ScopedKw,
        ]) {
            break;
        }
        if p.at_contextual("override") && (p.nth_at(1, FnKw) || MODIFIERS.contains(&p.nth(1))) {
            let span = p.current_span();
            p.push_diagnostic(
                Diagnostic::error(OVERRIDE_KEYWORD, span, "mooncake has no `override` keyword")
                    .with_label(span, "remove `override`")
                    .with_help(
                        "overrides go in `impl Base for Class { … }`; the block header says what \
                         they override",
                    ),
            );
            p.start(ErrorNode);
            p.bump();
            p.finish();
            continue;
        }
        if p.at(FnKw) || fn_after_modifiers(p) {
            let checkpoint = p.checkpoint();
            let modifiers = Modifiers::parse(p);
            fn_decl(p, checkpoint, &modifiers, context);
        } else if p.at(LetKw) || p.at(PubKw) && p.nth_at(1, LetKw) {
            let span = p.current_span();
            let message = match context {
                FnContext::Interface => "interfaces hold only method signatures",
                _ => "impl blocks hold only methods",
            };
            p.push_diagnostic(
                Diagnostic::error(EXPECTED_ITEM, span, message)
                    .with_label(span, "fields go in the class declaration"),
            );
            // Skip the whole declaration; its own problems would only add noise.
            p.start(ErrorNode);
            p.eat(PubKw);
            p.bump();
            p.recover(&[FnKw]);
            p.finish();
        } else if p.at_any(&[PubKw, OpenKw, AbstractKw, FinalKw]) {
            // Modifiers with no `fn` after them: probably the start of the next item.
            break;
        } else {
            p.error_expected("a method");
            // Nothing skipped means a sync token that starts no method: the block has ended.
            if !p.recover(&[FnKw]) {
                break;
            }
        }
    }
    p.expect_closing(RBrace, open);
}
