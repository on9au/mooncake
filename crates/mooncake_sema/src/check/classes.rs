//! The members of classes and interfaces, and the rules on impl blocks (DESIGN.md §3.5, M6).
//!
//! Each user class gets its [`Members`]: its fields, its methods with where each is introduced
//! and implemented, and its associated functions, inherited ones included. Building them checks
//! the method rules: what each kind of impl block may contain, modifiers, exact signatures and
//! abstract methods.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Checker;
use crate::codes::{
    ABSTRACT_METHOD, DUPLICATE_MEMBER, INHERITED_NAME, INTERFACE_MEMBERS, INVALID_METHOD_MODIFIER,
    MISSING_IMPLEMENTATION, NOT_OVERRIDABLE, PRIVATE_ITEM, SIGNATURE_MISMATCH,
    VISIBILITY_ON_IMPLEMENTATION,
};
use crate::hir::{ClassModifier, DefId, DefKind, FnDef, MethodModifier, Origin, Visibility};

/// The members of one class, inherited ones included.
#[derive(Debug, Clone, Default)]
pub(super) struct Members {
    /// Fields by name.
    pub(super) fields: FxHashMap<String, DefId>,
    /// Methods (functions taking `self`) by name.
    pub(super) methods: FxHashMap<String, Method>,
    /// Associated functions (no `self`) by name. These aren't inherited.
    pub(super) assoc: FxHashMap<String, DefId>,
    /// Every interface the class implements, its ancestors' and super-interfaces included.
    pub(super) interfaces: FxHashSet<DefId>,
}

/// A method of a class, as seen from that class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Method {
    /// The declaration that introduced it: a method of an inherent impl or of an interface. Its
    /// signature is the method's signature.
    pub(super) intro: DefId,
    /// The class or interface that introduced it.
    pub(super) introducer: DefId,
    /// The class whose implementation this class uses, `None` while it's abstract.
    pub(super) owner: Option<DefId>,
    /// The implementing function.
    pub(super) imp: Option<DefId>,
    /// Whether subclasses may override it.
    pub(super) overridable: bool,
}

impl Checker<'_> {
    /// Builds the members of every user class and interface, reporting broken method rules.
    pub(super) fn collect_members(&mut self) {
        // The prelude's `Destroyable` is frozen with the declaration files, but used everywhere.
        let interfaces: Vec<DefId> = self
            .hir
            .new_defs()
            .filter(|(_, def)| matches!(def.kind, DefKind::Interface(_)))
            .map(|(id, _)| id)
            .chain(self.hir.lang.destroyable)
            .collect();
        for interface in interfaces {
            let methods = self.interface_methods(interface, &mut FxHashSet::default());
            self.interfaces.insert(interface, methods);
        }
        let classes: Vec<DefId> = self
            .hir
            .new_defs()
            .filter(|(_, def)| matches!(&def.kind, DefKind::Class(c) if c.origin == Origin::User))
            .map(|(id, _)| id)
            .collect();
        for class in classes {
            self.class_members(class);
        }
    }

    /// An interface's methods by name, its super-interfaces' included.
    fn interface_methods(
        &self,
        interface: DefId,
        seen: &mut FxHashSet<DefId>,
    ) -> FxHashMap<String, DefId> {
        let mut methods = FxHashMap::default();
        if !seen.insert(interface) {
            return methods;
        }
        let DefKind::Interface(i) = &self.hir.def(interface).kind else {
            return methods;
        };
        for &(parent, _) in &i.supers {
            methods.extend(self.interface_methods(parent, seen));
        }
        for &method in &i.methods {
            methods.insert(self.hir.def(method).name.clone(), method);
        }
        methods
    }

    /// The interfaces `interface` is or extends.
    fn interface_closure(&self, interface: DefId, out: &mut FxHashSet<DefId>) {
        if !out.insert(interface) {
            return;
        }
        if let DefKind::Interface(i) = &self.hir.def(interface).kind {
            for &(parent, _) in &i.supers {
                self.interface_closure(parent, out);
            }
        }
    }

    /// Builds, once, the members of a user class.
    pub(super) fn class_members(&mut self, class: DefId) -> Members {
        if let Some(members) = self.classes.get(&class) {
            return members.clone();
        }
        // A placeholder stops a cycle the resolver already reported from recursing.
        self.classes.insert(class, Members::default());
        let hir = self.hir;
        let DefKind::Class(c) = &hir.def(class).kind else {
            return Members::default();
        };
        let mut members = match c.base {
            Some(base) if matches!(&hir.def(base).kind, DefKind::Class(b) if b.origin == Origin::User) =>
            {
                let mut inherited = self.class_members(base);
                inherited.assoc.clear();
                inherited
            }
            _ => Members::default(),
        };
        let abstract_class = matches!(c.modifier, ClassModifier::Abstract | ClassModifier::Sealed);

        for &field in &c.fields {
            let name = hir.def(field).name.clone();
            if self.clashes(&members, &name, field) {
                continue;
            }
            members.fields.insert(name, field);
        }

        let mut seen_contracts = FxHashSet::default();
        for &imp in &c.impls {
            let DefKind::Impl(block) = &hir.def(imp).kind else {
                continue;
            };
            // A repeated block, or one naming a class that isn't an ancestor, was reported by
            // name resolution; checking its methods would only add noise.
            if let Some((contract, _)) = block.contract {
                let not_ancestor = matches!(hir.def(contract).kind, DefKind::Class(_))
                    && !self.is_ancestor(class, contract);
                if not_ancestor || !seen_contracts.insert(contract) {
                    continue;
                }
            }
            match block.contract {
                None => self.inherent_block(class, &block.methods, abstract_class, &mut members),
                Some((contract, contract_span)) => match &hir.def(contract).kind {
                    DefKind::Interface(_) if members.interfaces.contains(&contract) => {
                        self.override_block(class, contract, &block.methods, &mut members);
                    }
                    DefKind::Interface(_) => {
                        // A repeated block was reported by name resolution; its methods count
                        // as part of the first, so nothing is reported missing as well.
                        let methods: Vec<DefId> = c
                            .impls
                            .iter()
                            .filter_map(|&other| match &hir.def(other).kind {
                                DefKind::Impl(b)
                                    if b.contract.map(|(k, _)| k) == Some(contract) =>
                                {
                                    Some(b.methods.clone())
                                }
                                _ => None,
                            })
                            .flatten()
                            .collect();
                        self.interface_block(
                            class,
                            contract,
                            contract_span,
                            &methods,
                            abstract_class,
                            &mut members,
                        );
                        let mut closure = FxHashSet::default();
                        self.interface_closure(contract, &mut closure);
                        members.interfaces.extend(closure);
                    }
                    DefKind::Class(_) => {
                        self.override_block(class, contract, &block.methods, &mut members);
                    }
                    _ => {}
                },
            }
        }

        if !abstract_class {
            self.check_no_abstract_left(class, &members);
        }
        self.classes.insert(class, members.clone());
        members
    }

    /// Reports a member named like one the class already has (one name per member, §3.5).
    fn clashes(&mut self, members: &Members, name: &str, def: DefId) -> bool {
        let existing = members
            .fields
            .get(name)
            .copied()
            .or_else(|| members.methods.get(name).map(|m| m.intro))
            .or_else(|| members.assoc.get(name).copied());
        let Some(existing) = existing else {
            return false;
        };
        let span = self.hir.def(def).span;
        let what = self.hir.def(existing).kind.describe();
        let owner = self.owner_name(existing);
        self.error(
            Diagnostic::error(
                DUPLICATE_MEMBER,
                span,
                format!("`{name}` is already a {what} of `{owner}`"),
            )
            .with_label(span, "declared again here")
            .with_label(self.hir.def(existing).span, "first declared here")
            .with_note(
                "a class's fields and methods, inherited ones included, need distinct names",
            ),
        );
        true
    }

    /// The class or interface a member belongs to, for messages.
    pub(super) fn owner_name(&self, member: DefId) -> String {
        let Some(parent) = self.hir.def(member).parent else {
            return self.hir.def(member).name.clone();
        };
        match &self.hir.def(parent).kind {
            DefKind::Impl(imp) => imp
                .target
                .map(|t| self.hir.def(t).name.clone())
                .unwrap_or_default(),
            _ => self.hir.def(parent).name.clone(),
        }
    }

    fn fn_def(&self, def: DefId) -> Option<&FnDef> {
        match &self.hir.def(def).kind {
            DefKind::Fn(f) => Some(f),
            _ => None,
        }
    }

    /// `impl C { … }`: new methods and associated functions.
    fn inherent_block(
        &mut self,
        class: DefId,
        methods: &[DefId],
        abstract_class: bool,
        members: &mut Members,
    ) {
        for &method in methods {
            let Some(f) = self.fn_def(method).cloned() else {
                continue;
            };
            let name = self.hir.def(method).name.clone();
            let span = self.hir.def(method).span;
            if f.self_param.is_none() {
                if f.modifier != MethodModifier::None {
                    self.modifier_error(method, "an associated function can't be overridden");
                }
                if !self.clashes(members, &name, method) {
                    members.assoc.insert(name, method);
                }
                continue;
            }
            if let Some(inherited) = members.methods.get(&name).copied() {
                let introducer = self.hir.def(inherited.introducer).name.clone();
                let target = self.hir.def(class).name.clone();
                self.error(
                    Diagnostic::error(
                        INHERITED_NAME,
                        span,
                        format!("`{target}` already has a method `{name}`, from `{introducer}`"),
                    )
                    .with_label(span, format!("this would override `{introducer}.{name}`"))
                    .with_help(format!(
                        "overrides go in an impl block for the type that introduced the method: \
                         move it into `impl {introducer} for {target}`"
                    )),
                );
                continue;
            }
            if self.clashes(members, &name, method) {
                continue;
            }
            match f.modifier {
                MethodModifier::Final => {
                    self.modifier_error(method, "methods are final unless they're `open`");
                }
                MethodModifier::Abstract if !abstract_class => {
                    let class_name = self.hir.def(class).name.clone();
                    self.error(
                        Diagnostic::error(
                            ABSTRACT_METHOD,
                            span,
                            format!(
                                "`{class_name}` isn't abstract, so it can't have abstract methods"
                            ),
                        )
                        .with_label(span, "abstract method")
                        .with_help(format!(
                            "give it a body, or declare `abstract class {class_name}`"
                        )),
                    );
                }
                _ => {}
            }
            // An abstract method in a class that can't have one was reported; it counts as
            // implemented so subclasses aren't blamed too.
            let is_abstract = f.modifier == MethodModifier::Abstract && abstract_class;
            members.methods.insert(
                name,
                Method {
                    intro: method,
                    introducer: class,
                    owner: (!is_abstract).then_some(class),
                    imp: (!is_abstract).then_some(method),
                    overridable: matches!(
                        f.modifier,
                        MethodModifier::Open | MethodModifier::Abstract
                    ),
                },
            );
        }
    }

    /// `impl I for C` where `C` doesn't inherit an implementation of `I`: exactly `I`'s own
    /// methods.
    fn interface_block(
        &mut self,
        class: DefId,
        interface: DefId,
        contract_span: Span,
        methods: &[DefId],
        abstract_class: bool,
        members: &mut Members,
    ) {
        let DefKind::Interface(i) = &self.hir.def(interface).kind else {
            return;
        };
        let required: Vec<DefId> = i.methods.clone();
        let interface_name = self.hir.def(interface).name.clone();
        let mut provided = FxHashSet::default();
        for &method in methods {
            let Some(f) = self.fn_def(method).cloned() else {
                continue;
            };
            let name = self.hir.def(method).name.clone();
            let span = self.hir.def(method).span;
            let Some(&intro) = required.iter().find(|&&r| self.hir.def(r).name == name) else {
                self.error(
                    Diagnostic::error(
                        INTERFACE_MEMBERS,
                        span,
                        format!("`{name}` isn't a method of `{interface_name}`"),
                    )
                    .with_label(span, "not in the interface")
                    .with_help(format!(
                        "an `impl {interface_name} for …` block holds exactly the interface's \
                         methods; move other methods into an inherent `impl` block"
                    )),
                );
                continue;
            };
            provided.insert(intro);
            self.check_visibility(method);
            if self.clashes(members, &name, method) {
                continue;
            }
            match f.modifier {
                MethodModifier::Final => {
                    self.modifier_error(method, "implementations are final unless they're `open`");
                }
                MethodModifier::Abstract if !abstract_class => {
                    self.error(
                        Diagnostic::error(
                            ABSTRACT_METHOD,
                            span,
                            "only an abstract class can leave an interface method abstract",
                        )
                        .with_label(span, "abstract method")
                        .with_help("give it a body"),
                    );
                }
                _ => {}
            }
            self.check_signature(method, intro);
            let is_abstract = f.modifier == MethodModifier::Abstract && abstract_class;
            members.methods.insert(
                name,
                Method {
                    intro,
                    introducer: interface,
                    owner: (!is_abstract).then_some(class),
                    imp: (!is_abstract).then_some(method),
                    overridable: matches!(
                        f.modifier,
                        MethodModifier::Open | MethodModifier::Abstract
                    ),
                },
            );
        }
        let missing: Vec<String> = required
            .iter()
            .filter(|r| !provided.contains(r))
            .map(|&r| format!("`{}`", self.hir.def(r).name))
            .collect();
        if !missing.is_empty() {
            let class_name = self.hir.def(class).name.clone();
            self.error(
                Diagnostic::error(
                    INTERFACE_MEMBERS,
                    contract_span,
                    format!(
                        "`impl {interface_name} for {class_name}` is missing {}",
                        missing.join(", ")
                    ),
                )
                .with_label(
                    contract_span,
                    "every method of the interface must be implemented",
                ),
            );
        }
    }

    /// `impl B for C` with an ancestor `B`, or `impl I for C` when `C` inherits an implementation
    /// of `I` (Q54): overrides of methods `B` or `I` introduced.
    fn override_block(
        &mut self,
        class: DefId,
        contract: DefId,
        methods: &[DefId],
        members: &mut Members,
    ) {
        let contract_name = self.hir.def(contract).name.clone();
        for &method in methods {
            let Some(f) = self.fn_def(method).cloned() else {
                continue;
            };
            let name = self.hir.def(method).name.clone();
            let span = self.hir.def(method).span;
            self.check_visibility(method);
            let Some(inherited) = members.methods.get(&name).copied() else {
                let (message, help) = if members.fields.contains_key(&name) {
                    (
                        format!("`{name}` is a field, not a method"),
                        "fields can't be overridden".to_owned(),
                    )
                } else {
                    (
                        format!("`{contract_name}` has no method `{name}` to override"),
                        "new methods go in an inherent `impl` block".to_owned(),
                    )
                };
                self.error(
                    Diagnostic::error(NOT_OVERRIDABLE, span, message)
                        .with_label(span, "nothing to override")
                        .with_help(help),
                );
                continue;
            };
            if inherited.introducer != contract {
                let introducer = self.hir.def(inherited.introducer).name.clone();
                let class_name = self.hir.def(class).name.clone();
                self.error(
                    Diagnostic::error(
                        NOT_OVERRIDABLE,
                        span,
                        format!("`{name}` was introduced by `{introducer}`, not `{contract_name}`"),
                    )
                    .with_label(span, "overridden in the wrong block")
                    .with_help(format!(
                        "overrides are grouped by the type that introduced the method: move it \
                         into `impl {introducer} for {class_name}`"
                    )),
                );
                continue;
            }
            if !inherited.overridable {
                let owner = inherited
                    .owner
                    .map(|o| self.hir.def(o).name.clone())
                    .unwrap_or_default();
                let mut diagnostic = Diagnostic::error(
                    NOT_OVERRIDABLE,
                    span,
                    format!("`{owner}.{name}` is final and can't be overridden"),
                )
                .with_label(span, "overrides a final method");
                if let Some(imp) = inherited.imp {
                    diagnostic = diagnostic
                        .with_label(self.hir.def(imp).span, "final implementation here")
                        .with_help(format!("declare it `open fn {name}` to allow overriding"));
                }
                self.error(diagnostic);
                continue;
            }
            if matches!(f.modifier, MethodModifier::Open | MethodModifier::Abstract) {
                self.modifier_error(
                    method,
                    "overrides stay open unless they're `final`; they can't be `open` or `abstract`",
                );
            }
            // A private method is private to its file, overrides included (§3.13).
            let intro = self.hir.def(inherited.intro);
            if intro.visibility == Visibility::Private
                && intro.span.file() != span.file()
                && !matches!(
                    self.hir.def(inherited.introducer).kind,
                    DefKind::Interface(_)
                )
            {
                let intro_span = intro.span;
                self.error(
                    Diagnostic::error(
                        PRIVATE_ITEM,
                        span,
                        format!("the method `{contract_name}.{name}` is private to its file"),
                    )
                    .with_label(span, "overridden from another file")
                    .with_label(intro_span, "declared without `pub`")
                    .with_help("mark it `pub` to override it from other files"),
                );
            }
            self.check_signature(method, inherited.intro);
            members.methods.insert(
                name,
                Method {
                    owner: Some(class),
                    imp: Some(method),
                    overridable: f.modifier != MethodModifier::Final,
                    ..inherited
                },
            );
        }
    }

    fn modifier_error(&mut self, method: DefId, reason: &str) {
        let span = self.hir.def(method).span;
        let modifier = match self.fn_def(method).map(|f| f.modifier) {
            Some(MethodModifier::Open) => "open",
            Some(MethodModifier::Abstract) => "abstract",
            Some(MethodModifier::Final) => "final",
            _ => "this modifier",
        };
        self.error(
            Diagnostic::error(
                INVALID_METHOD_MODIFIER,
                span,
                format!("`{modifier}` isn't allowed here"),
            )
            .with_label(span, format!("declared `{modifier}`"))
            .with_note(reason.to_owned())
            .with_help(format!("remove `{modifier}`")),
        );
    }

    /// An implementation takes its visibility from the method it implements (Q55).
    fn check_visibility(&mut self, method: DefId) {
        if self.hir.def(method).visibility != Visibility::Public {
            return;
        }
        let span = self.hir.def(method).span;
        self.error(
            Diagnostic::error(
                VISIBILITY_ON_IMPLEMENTATION,
                span,
                "an implementation can't declare its own visibility",
            )
            .with_label(span, "declared `pub`")
            .with_note("it has the visibility of the method it implements")
            .with_help("remove `pub`"),
        );
    }

    /// An override or interface implementation has exactly the original's signature (§3.5).
    fn check_signature(&mut self, method: DefId, intro: DefId) {
        let (Some(f), Some(sig), Some(intro_sig)) = (
            self.fn_def(method),
            self.sigs.get(&method),
            self.sigs.get(&intro),
        ) else {
            return;
        };
        let takes_self = f.self_param.is_some();
        let declared_yields = |def: DefId| self.fn_def(def).is_some_and(|f| f.yields);
        if takes_self && sig == intro_sig && declared_yields(method) == declared_yields(intro) {
            return;
        }
        let span = self.hir.def(method).span;
        let render = |checker: &Self, def: DefId| {
            let sig = &checker.sigs[&def];
            let params: Vec<String> = std::iter::once("self".to_owned())
                .chain(sig.params.iter().map(|&p| checker.show(p)))
                .collect();
            let ret = if sig.ret == checker.tcx.unit {
                String::new()
            } else {
                format!(" -> {}", checker.show(sig.ret))
            };
            let yields = if checker.fn_def(def).is_some_and(|f| f.yields) {
                " yields"
            } else {
                ""
            };
            format!("fn({}){yields}{ret}", params.join(", "))
        };
        let expected = render(self, intro);
        let owner = self.owner_name(intro);
        let name = self.hir.def(method).name.clone();
        let found = if takes_self {
            render(self, method)
        } else {
            "a function without `self`".to_owned()
        };
        self.error(
            Diagnostic::error(
                SIGNATURE_MISMATCH,
                span,
                format!("`{name}` doesn't match the signature of `{owner}.{name}`"),
            )
            .with_label(span, format!("this is {found}"))
            .with_label(self.hir.def(intro).span, format!("expected {expected}"))
            .with_note(
                "overrides and implementations must take and return exactly the same types, and \
                 yield exactly when the original does",
            ),
        );
    }

    fn check_no_abstract_left(&mut self, class: DefId, members: &Members) {
        let mut missing: Vec<(String, DefId)> = members
            .methods
            .iter()
            .filter(|(_, m)| m.imp.is_none())
            .map(|(name, m)| (name.clone(), m.introducer))
            .collect();
        if missing.is_empty() {
            return;
        }
        missing.sort();
        let class_name = self.hir.def(class).name.clone();
        let span = self.hir.def(class).span;
        let list: Vec<String> = missing
            .iter()
            .map(|(name, introducer)| format!("`{}.{name}`", self.hir.def(*introducer).name))
            .collect();
        let first = &missing[0];
        self.error(
            Diagnostic::error(
                MISSING_IMPLEMENTATION,
                span,
                format!("`{class_name}` doesn't implement {}", list.join(", ")),
            )
            .with_label(span, "this class isn't abstract")
            .with_help(format!(
                "override it in `impl {} for {class_name}`, or declare `abstract class \
                 {class_name}`",
                self.hir.def(first.1).name
            )),
        );
    }
}

impl Checker<'_> {
    /// Whether `ancestor` is a superclass of `class`, directly or further up.
    fn is_ancestor(&self, class: DefId, ancestor: DefId) -> bool {
        let mut current = match &self.hir.def(class).kind {
            DefKind::Class(c) => c.base,
            _ => None,
        };
        // Name resolution breaks inheritance cycles, so the chain ends.
        while let Some(base) = current {
            if base == ancestor {
                return true;
            }
            current = match &self.hir.def(base).kind {
                DefKind::Class(c) => c.base,
                _ => None,
            };
        }
        false
    }
}
