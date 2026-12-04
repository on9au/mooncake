//! Type tests: which `is` tests and `specialize` arms are allowed (§3.8, §3.8.1, Q15, Q28), what
//! they test at run time, and whether Luau sees the narrowing they cause.

use mooncake_span::{Diagnostic, Span};

use super::A;
use super::body::{BodyChecker, Expect};
use super::flow::Place;
use super::{TestKind, TestSite, TypeTest, ValueTest};
use crate::codes::{IMPOSSIBLE_TYPE_TEST, NULLABLE_TYPE_TEST, OPEN_TYPE_TEST, SPECIALIZE_TARGET};
use crate::hierarchy::ClassRepr;
use crate::hir::{ClassModifier, DefId, DefKind, ExprId, Origin, TypeRef};
use crate::ty::{TyId, TyKind};

/// What a type test belongs to; the rules differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TestUse {
    /// `is` or `!is`, in an expression or a `when` arm: the value must be a closed set.
    Is,
    /// A `specialize` arm: the target must be concrete.
    Specialize,
}

/// A checked type test.
#[derive(Debug, Default)]
pub(super) struct CheckedTest {
    /// The type the value has where the test passes. It's set for any target below the value's
    /// type, even a rejected one, so the code after a reported test isn't checked as if the
    /// test weren't there.
    pub(super) narrowed: Option<TyId>,
    /// The runtime test, when the test is allowed.
    pub(super) test: Option<TypeTest>,
}

impl BodyChecker<'_, '_> {
    /// `x is T` or `x !is T` as an expression.
    pub(super) fn is_expr(&mut self, id: ExprId, tested: ExprId, target: &TypeRef) -> TyId {
        let value = self.expr(tested, Expect::Infer);
        // The tested read carries any cast Luau needs, so Luau sees its type.
        let checked = self.type_test(tested, value, value, target, TestUse::Is);
        self.record_test(TestSite::Is(id), &checked);
        if let Some(narrowed) = checked.narrowed {
            self.test_narrowing.insert(id, narrowed);
        }
        self.cx.tcx.bool
    }

    pub(super) fn record_test(&mut self, site: TestSite, checked: &CheckedTest) {
        if let Some(test) = &checked.test {
            self.types.type_tests.insert(site, test.clone());
        }
    }

    /// Checks a type test of `tested`, whose type is `value` and which Luau sees as `seen`,
    /// against `target`.
    pub(super) fn type_test(
        &mut self,
        tested: ExprId,
        value: TyId,
        seen: TyId,
        target: &TypeRef,
        test_use: TestUse,
    ) -> CheckedTest {
        let span = match target {
            TypeRef::Error { .. } => return CheckedTest::default(),
            TypeRef::Nullable { span, .. } => {
                self.error(
                    Diagnostic::error(
                        NULLABLE_TYPE_TEST,
                        *span,
                        "a type test can't name a nullable type",
                    )
                    .with_label(*span, "remove the `?`")
                    .with_help(match test_use {
                        TestUse::Is => "test for nil separately: `x == nil || x is T`, or a `nil` arm in `when`",
                        TestUse::Specialize => "nil values take the `else` arm",
                    }),
                );
                return CheckedTest::default();
            }
            TypeRef::Path { span, .. }
            | TypeRef::Fn { span, .. }
            | TypeRef::Spread { span, .. } => *span,
        };
        if self.is_error(value) {
            return CheckedTest::default();
        }
        if let Some((ok, err)) = self.cx.tcx.result_sides(value) {
            return self.result_test(tested, (ok, err), target, span);
        }
        let target_ty = self.cx.lower_ty(target);
        if self.is_error(target_ty) {
            return CheckedTest::default();
        }
        if self.cx.tcx.non_null(value) == self.cx.tcx.unknown {
            return self.value_test(tested, target_ty, span, test_use);
        }

        let tcx = &self.cx.tcx;
        let hir = self.cx.hir;
        let nullable = tcx.is_nullable(seen);
        let static_ty = tcx.non_null(value);
        let below = tcx.is_subtype(hir, target_ty, static_ty);
        let above = tcx.is_subtype(hir, static_ty, target_ty);
        let narrowed = (below && !above).then_some(target_ty);
        let value_span = self.span(tested);
        let shown_value = self.show(static_ty);
        let shown_target = self.show(target_ty);

        if above {
            let help = if tcx.is_nullable(value) {
                "to check for nil, compare with `nil`"
            } else {
                "remove the test"
            };
            let shown_full = self.show(value);
            let label = if tcx.is_nullable(value) {
                "passes for every value that isn't nil"
            } else {
                "passes for every value"
            };
            self.error(
                Diagnostic::error(
                    IMPOSSIBLE_TYPE_TEST,
                    span,
                    format!("`is {shown_target}` always passes on {}", A(&shown_full)),
                )
                .with_label(span, label)
                .with_label(value_span, format!("this is {}", A(&shown_full)))
                .with_help(help),
            );
            return CheckedTest::default();
        }
        if !below {
            self.error(
                Diagnostic::error(
                    IMPOSSIBLE_TYPE_TEST,
                    span,
                    format!("`is {shown_target}` never passes on {}", A(&shown_value)),
                )
                .with_label(
                    span,
                    format!("`{shown_target}` isn't a subclass of `{shown_value}`"),
                )
                .with_label(value_span, format!("this is {}", A(&shown_value))),
            );
            return CheckedTest::default();
        }
        let target_class = self.class_of(target_ty);
        let classes = match test_use {
            TestUse::Is => {
                let closed = match self.class_of(static_ty) {
                    Some(class) => self.is_sealed(class) || self.is_engine(class),
                    None => false,
                };
                if !closed {
                    self.report_open_test(span, value_span, static_ty, target_ty);
                    return CheckedTest {
                        narrowed,
                        test: None,
                    };
                }
                let Some(target_class) = target_class else {
                    return CheckedTest::default();
                };
                if self.is_engine(target_class) {
                    vec![target_class]
                } else {
                    self.cx.hierarchy.leaves(target_class)
                }
            }
            TestUse::Specialize => {
                let concrete = target_class.filter(|&class| {
                    self.is_engine(class)
                        || matches!(
                            &hir.def(class).kind,
                            DefKind::Class(c) if c.modifier == ClassModifier::Final
                        )
                });
                let Some(target_class) = concrete else {
                    let what = match target_class.map(|class| &hir.def(class).kind) {
                        Some(DefKind::Class(c)) => match c.modifier {
                            ClassModifier::Open => "an open class",
                            ClassModifier::Abstract => "an abstract class",
                            ClassModifier::Sealed => "a sealed class",
                            ClassModifier::Final => "a class",
                        },
                        Some(DefKind::Interface(_)) => "an interface",
                        _ => "not a class",
                    };
                    self.error(
                        Diagnostic::error(
                            SPECIALIZE_TARGET,
                            span,
                            format!("`specialize` can't target `{shown_target}`, which is {what}"),
                        )
                        .with_label(span, "not a concrete class")
                        .with_help(
                            "a fast path is for one concrete class: a final class, a final \
                             subclass of a sealed class, or an engine class",
                        ),
                    );
                    return CheckedTest {
                        narrowed,
                        test: None,
                    };
                };
                vec![target_class]
            }
        };
        CheckedTest {
            narrowed,
            test: Some(TypeTest {
                classes,
                nullable,
                kind: TestKind::Class,
            }),
        }
    }

    /// `r is Ok` or `r is Err` on a `Result` (§3.9).
    fn result_test(
        &mut self,
        tested: ExprId,
        (ok, err): (TyId, TyId),
        target: &TypeRef,
        span: Span,
    ) -> CheckedTest {
        let lang = self.cx.hir.lang;
        let case = match target {
            TypeRef::Path { def, args, .. } if args.is_empty() && Some(*def) == lang.ok => {
                Some((TestKind::Ok, *def))
            }
            TypeRef::Path { def, args, .. } if args.is_empty() && Some(*def) == lang.err => {
                Some((TestKind::Err, *def))
            }
            _ => None,
        };
        let Some((kind, class)) = case else {
            let value_span = self.span(tested);
            self.error(
                Diagnostic::error(
                    IMPOSSIBLE_TYPE_TEST,
                    span,
                    "a `Result` can only be tested with `is Ok` or `is Err`",
                )
                .with_label(span, "not a case of `Result`")
                .with_label(value_span, "this is a `Result`")
                .with_help("test `r is Ok`, then use `r.value`; or `r is Err`, then `r.error`"),
            );
            return CheckedTest::default();
        };
        let never = self.cx.tcx.never;
        let narrowed = match kind {
            TestKind::Ok => self.cx.tcx.result(ok, never),
            _ => self.cx.tcx.result(never, err),
        };
        CheckedTest {
            narrowed: Some(narrowed),
            test: Some(TypeTest {
                classes: vec![class],
                nullable: false,
                kind,
            }),
        }
    }

    /// The `Result` type left when a test of `kind` on a `Result` fails.
    pub(super) fn result_complement(&mut self, kind: TestKind, value: TyId) -> Option<TyId> {
        let (ok, err) = self.cx.tcx.result_sides(value)?;
        let never = self.cx.tcx.never;
        match kind {
            TestKind::Ok => Some(self.cx.tcx.result(never, err)),
            TestKind::Err => Some(self.cx.tcx.result(ok, never)),
            TestKind::Class | TestKind::Value(_) => None,
        }
    }

    /// `v is Int` and the other tests of an `Unknown` value, which only name the built-in types
    /// a loaded value can have.
    fn value_test(
        &mut self,
        tested: ExprId,
        target: TyId,
        span: Span,
        test_use: TestUse,
    ) -> CheckedTest {
        let tcx = &self.cx.tcx;
        let unknown = tcx.unknown;
        let test = match *self.kind(target) {
            TyKind::Int => Some(ValueTest::Int),
            TyKind::Number => Some(ValueTest::Number),
            TyKind::String => Some(ValueTest::String),
            TyKind::Bool => Some(ValueTest::Bool),
            TyKind::Array(elem) if elem == unknown => Some(ValueTest::Array),
            TyKind::Map(key, value) if key == tcx.string && value == unknown => {
                Some(ValueTest::Map)
            }
            _ => None,
        };
        let Some(test) = test.filter(|_| test_use == TestUse::Is) else {
            let value_span = self.span(tested);
            let shown = self.show(target);
            self.error(
                Diagnostic::error(
                    OPEN_TYPE_TEST,
                    span,
                    format!("cannot test `is {shown}` on an `Unknown` value"),
                )
                .with_label(span, "not allowed here")
                .with_label(value_span, "this is `Unknown`")
                .with_help(
                    "an `Unknown` can be tested for `Int`, `Number`, `String`, `Bool`, \
                     `Array<Unknown>` or `Map<String, Unknown>`; test the parts one at a time",
                ),
            );
            return CheckedTest::default();
        };
        CheckedTest {
            narrowed: Some(target),
            test: Some(TypeTest {
                classes: Vec::new(),
                nullable: true,
                kind: TestKind::Value(test),
            }),
        }
    }

    fn report_open_test(&mut self, span: Span, value_span: Span, value: TyId, target: TyId) {
        let shown_value = self.show(value);
        let shown_target = self.show(target);
        let hir = self.cx.hir;
        let (note, help) = match self.class_of(value).map(|class| &hir.def(class).kind) {
            Some(DefKind::Class(c)) if c.origin == Origin::User => {
                let what = match c.modifier {
                    ClassModifier::Abstract => "an abstract class",
                    _ => "an open class",
                };
                (
                    format!(
                        "`{shown_value}` is {what}: any file could add a subclass, so this check \
                         can't be exhaustive"
                    ),
                    format!(
                        "add a method to `impl {shown_value}` and override it in `impl \
                         {shown_value} for {shown_target}`, or make `{shown_value}` sealed if its \
                         subclasses are a fixed set"
                    ),
                )
            }
            Some(DefKind::Interface(_)) => (
                format!(
                    "`{shown_value}` is an interface: any class could implement it, so this \
                     check can't be exhaustive"
                ),
                format!("add a method to `{shown_value}` and implement it for `{shown_target}`"),
            ),
            _ => (
                "type tests work on sealed classes and engine classes".to_owned(),
                "add a method instead".to_owned(),
            ),
        };
        self.error(
            Diagnostic::error(
                OPEN_TYPE_TEST,
                span,
                format!("cannot test `is {shown_target}` on a value of type `{shown_value}`"),
            )
            .with_label(span, "not allowed here")
            .with_label(value_span, format!("this is {}", A(&shown_value)))
            .with_note(note)
            .with_help(help),
        );
    }

    /// The class or interface a type is.
    fn class_of(&self, ty: TyId) -> Option<DefId> {
        match self.kind(ty) {
            TyKind::Adt { def, .. } => Some(*def),
            _ => None,
        }
    }

    fn is_sealed(&self, class: DefId) -> bool {
        matches!(
            &self.cx.hir.def(class).kind,
            DefKind::Class(c) if c.origin == Origin::User && c.modifier == ClassModifier::Sealed
        )
    }

    /// Whether a class comes from a declaration file: an engine class.
    pub(super) fn is_engine(&self, class: DefId) -> bool {
        matches!(&self.cx.hir.def(class).kind, DefKind::Class(c) if c.origin == Origin::Extern)
    }

    /// The type Luau gives `expr` where it's tested: a smart cast Luau doesn't see counts as the
    /// declared type.
    pub(super) fn luau_view(&mut self, expr: ExprId, read: TyId) -> TyId {
        match self.place_of(expr) {
            Some((place, declared)) => match self.facts.get(&place) {
                Some(fact) if fact.visible => fact.ty,
                Some(_) => declared,
                None => declared,
            },
            None => read,
        }
    }

    /// Whether Luau refines a tested local the way the test narrows it: tag tests on tagged
    /// or engine classes, read directly from a local. The old solver doesn't refine through a nil check
    /// combined with several tags (`x ~= nil and (a or b)`), so that case is hidden.
    pub(super) fn test_visible(&mut self, tested: ExprId, test: &TypeTest) -> bool {
        // Lowering reads a `Result` through its own locals, with casts, and tests an `Unknown`,
        // which is `any` in Luau.
        if test.kind != TestKind::Class {
            return true;
        }
        // Tag tests, and `x:IsA("Part")`, which luau-lsp refines on with the Roblox definitions.
        let tagged = test
            .classes
            .iter()
            .all(|&class| self.cx.hierarchy.repr(class) == ClassRepr::Tagged)
            || matches!(test.classes[..], [class] if self.is_engine(class));
        // A read with a smart cast Luau doesn't see is written `(x :: T)`, which Luau doesn't
        // refine.
        let local = match self.place_of(tested) {
            Some((place @ Place::Local(_), _)) => {
                self.facts.get(&place).is_none_or(|fact| fact.visible)
            }
            _ => false,
        };
        tagged && local && (test.classes.len() == 1 || !test.nullable)
    }

    /// Whether lowering checks the value for nil before the test: a tag test on a value Luau
    /// thinks may be nil.
    pub(super) fn guards_nil(&self, test: &TypeTest) -> bool {
        test.kind == TestKind::Class
            && test.nullable
            && test
                .classes
                .iter()
                .all(|&class| self.cx.hierarchy.repr(class) == ClassRepr::Tagged)
    }

    /// Narrows the place `tested` reads to `ty` from here on.
    pub(super) fn narrow_tested(&mut self, tested: ExprId, ty: TyId, visible: bool) {
        if let Some((place, declared)) = self.place_of(tested) {
            self.narrow(place, declared, ty, visible);
        }
    }
}
