//! Pass 4: the class graph (DESIGN.md §3.5, §3.7): superclasses, inheritance cycles and impl block
//! headers. Checks on the methods inside impl blocks need their types and come with the checker.

use mooncake_span::{Diagnostic, Span};
use rustc_hash::{FxHashMap, FxHashSet};

use super::Resolver;
use crate::codes::{
    DUPLICATE_IMPL, FINAL_SUPERCLASS, IMPL_NOT_ANCESTOR, INHERITANCE_CYCLE, INVALID_SUPERTYPE,
    MISSING_SUPER_IMPL, OPEN_SEALED_CASE, ORPHAN_IMPL, SCOPED_DESTROY, SCOPED_INHERITANCE,
    SEALED_CASE_ELSEWHERE,
};
use crate::hir::{
    ClassModifier, Def, DefId, DefKind, FnDef, ImplDef, MethodModifier, Origin, TypeRef, Visibility,
};

impl Resolver<'_> {
    /// Checks the classes, interfaces and impl blocks from `first_new` on. Earlier definitions
    /// were checked when they were resolved, and none of them can refer to a later one.
    pub(super) fn check_classes(&mut self, first_new: usize) {
        let new_defs = |kind: fn(&DefKind) -> bool| -> Vec<DefId> {
            self.hir
                .defs()
                .skip(first_new)
                .filter(|(_, def)| kind(&def.kind))
                .map(|(id, _)| id)
                .collect()
        };
        let classes = new_defs(|kind| matches!(kind, DefKind::Class(_)));
        let interfaces = new_defs(|kind| matches!(kind, DefKind::Interface(_)));
        let impls = new_defs(|kind| matches!(kind, DefKind::Impl(_)));
        for &class in &classes {
            self.check_superclass(class);
        }
        for &class in &classes {
            self.break_class_cycle(class);
        }
        for &interface in &interfaces {
            self.break_interface_cycle(interface);
        }
        for &class in &classes {
            self.check_scoped(class);
        }
        self.check_impls(impls);
    }

    /// Checks a class against its ancestors' scopes (§3.14), and gives a scoped class whose base
    /// isn't scoped its generated `impl Destroyable`.
    fn check_scoped(&mut self, class: DefId) {
        let DefKind::Class(c) = &self.hir.def(class).kind else {
            return;
        };
        if c.origin != Origin::User {
            return;
        }
        let scoped = c.scoped;
        let Some(destroyable) = self.hir.lang.destroyable else {
            return;
        };
        let name = self.hir.def(class).name.clone();
        let span = self.hir.def(class).span;
        let ancestors: Vec<DefId> = self.lineage(class).into_iter().skip(1).collect();
        let scoped_ancestor = ancestors
            .iter()
            .copied()
            .find(|&a| matches!(&self.hir.def(a).kind, DefKind::Class(c) if c.scoped));
        if let Some(base) = scoped_ancestor
            && !scoped
        {
            let base_name = self.hir.path(base);
            self.error(
                Diagnostic::error(
                    SCOPED_INHERITANCE,
                    span,
                    format!(
                        "`{name}` extends the scoped class `{base_name}`, so it must be scoped too"
                    ),
                )
                .with_label(span, "declared without `scoped`")
                .with_help(format!(
                    "write `scoped class {name}`; it shares `{base_name}`'s scope"
                )),
            );
            return;
        }
        if !scoped {
            return;
        }
        if let Some(&impl_span) = self.destroyable_impls(class, destroyable).first() {
            self.error(
                Diagnostic::error(
                    SCOPED_DESTROY,
                    impl_span,
                    format!("`{name}` is scoped, so its `destroy` is generated"),
                )
                .with_label(impl_span, "`Destroyable` is implemented by hand here")
                .with_label(span, format!("`{name}` is declared `scoped`"))
                .with_help("remove this impl block, and put cleanup code in `defer { … }`"),
            );
            return;
        }
        if scoped_ancestor.is_some() {
            return;
        }
        if let Some((base, impl_span)) = ancestors.iter().find_map(|&a| {
            self.destroyable_impls(a, destroyable)
                .first()
                .map(|&impl_span| (a, impl_span))
        }) {
            let base_name = self.hir.path(base);
            self.error(
                Diagnostic::error(
                    SCOPED_INHERITANCE,
                    span,
                    format!(
                        "`{name}` can't be scoped, because `{base_name}` implements `Destroyable` \
                         by hand"
                    ),
                )
                .with_label(span, "declared `scoped`")
                .with_label(impl_span, format!("`{base_name}`'s own `destroy`"))
                .with_help(format!(
                    "make `{base_name}` scoped instead, or clean up through its `destroy`"
                )),
            );
            return;
        }
        self.add_generated_destroy(class, destroyable, span);
    }

    /// The headers of the `impl Destroyable for class` blocks written by hand.
    fn destroyable_impls(&self, class: DefId, destroyable: DefId) -> Vec<Span> {
        let DefKind::Class(c) = &self.hir.def(class).kind else {
            return Vec::new();
        };
        c.impls
            .iter()
            .filter_map(|&imp| match &self.hir.def(imp).kind {
                DefKind::Impl(block) if !block.generated => block
                    .contract
                    .filter(|&(contract, _)| contract == destroyable)
                    .map(|(_, span)| span),
                _ => None,
            })
            .collect()
    }

    /// Adds `impl Destroyable for class { fn destroy(self); }`, whose body lowering writes.
    fn add_generated_destroy(&mut self, class: DefId, destroyable: DefId, span: Span) {
        let imp = self.hir.add_def(Def {
            name: String::new(),
            span,
            parent: None,
            visibility: Visibility::Private,
            kind: DefKind::Impl(ImplDef {
                contract: Some((destroyable, span)),
                target: Some(class),
                target_span: span,
                methods: Vec::new(),
                generated: true,
            }),
        });
        let method = self.hir.add_def(Def {
            name: "destroy".to_owned(),
            span,
            parent: Some(imp),
            visibility: Visibility::Private,
            kind: DefKind::Fn(FnDef {
                origin: Origin::User,
                type_params: Vec::new(),
                self_param: Some(span),
                params: Vec::new(),
                ret: None,
                yields: false,
                modifier: MethodModifier::None,
                is_static: false,
                attrs: Vec::new(),
                body: None,
            }),
        });
        if let DefKind::Impl(block) = &mut self.hir.def_mut(imp).kind {
            block.methods.push(method);
        }
        if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
            c.impls.push(imp);
        }
    }

    /// Validates a class's superclass and records it as the class's base.
    fn check_superclass(&mut self, class: DefId) {
        let DefKind::Class(c) = &self.hir.def(class).kind else {
            return;
        };
        let origin = c.origin;
        let modifier = c.modifier;
        let Some(TypeRef::Path {
            def: base, span, ..
        }) = c.superclass.clone()
        else {
            return;
        };
        let base_name = self.hir.path(base);
        let problem = match (&self.hir.def(base).kind, origin) {
            (DefKind::Class(b), Origin::User) if b.origin == Origin::User => {
                let base_modifier = b.modifier;
                if base_modifier == ClassModifier::Final {
                    let base_span = self.hir.def(base).span;
                    self.error(
                        Diagnostic::error(
                            FINAL_SUPERCLASS,
                            span,
                            format!("`{base_name}` is final and can't be subclassed"),
                        )
                        .with_label(span, "subclassed here")
                        .with_label(base_span, format!("`{base_name}` is declared here"))
                        .with_help(format!(
                            "classes are final by default; declare `{base_name}` as `open`, \
                             `abstract` or `sealed`"
                        )),
                    );
                }
                let base_file = self.hir.def(base).span.file();
                if base_modifier == ClassModifier::Sealed && base_file != span.file() {
                    let base_span = self.hir.def(base).span;
                    self.error(
                        Diagnostic::error(
                            SEALED_CASE_ELSEWHERE,
                            span,
                            format!(
                                "`{base_name}` is sealed, so its subclasses must be in its file"
                            ),
                        )
                        .with_label(span, "subclassed in another file")
                        .with_label(base_span, format!("`{base_name}` is declared here"))
                        .with_help(format!(
                            "move this class into `{}`, or make `{base_name}` `open`",
                            self.db.name(base_file)
                        )),
                    );
                    // Not a case of `base`: its cases are only those in its file.
                    return;
                }
                if base_modifier == ClassModifier::Sealed
                    && matches!(modifier, ClassModifier::Open | ClassModifier::Abstract)
                {
                    let name = self.hir.def(class).name.clone();
                    let class_span = self.hir.def(class).span;
                    let written = if modifier == ClassModifier::Open {
                        "open"
                    } else {
                        "abstract"
                    };
                    self.error(
                        Diagnostic::error(
                            OPEN_SEALED_CASE,
                            class_span,
                            format!(
                                "`{name}` extends the sealed class `{base_name}`, so it can't be \
                                 {written}"
                            ),
                        )
                        .with_label(class_span, format!("declared {written}"))
                        .with_label(span, format!("`{base_name}` is sealed"))
                        .with_help(format!(
                            "remove `{written}` to make `{name}` final, or declare it `sealed` to \
                             give it subclasses of its own"
                        )),
                    );
                }
                None
            }
            (DefKind::Class(_), Origin::User) => Some((
                format!(
                    "user classes can't extend `{base_name}`, which comes from {}",
                    self.origin_of(base)
                ),
                "only classes written in mooncake can be subclassed".to_owned(),
            )),
            (DefKind::Class(_), Origin::Extern) => None,
            (DefKind::Interface(_), _) => Some((
                format!("`{base_name}` is an interface, not a class"),
                format!("implement it with `impl {base_name} for …` instead"),
            )),
            (kind, _) => Some((
                format!("`{base_name}` is a {}, not a class", kind.describe()),
                "a superclass must be a class".to_owned(),
            )),
        };
        match problem {
            None => {
                if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
                    c.base = Some(base);
                }
            }
            Some((message, help)) => self.error(
                Diagnostic::error(INVALID_SUPERTYPE, span, message)
                    .with_label(span, "can't be a superclass")
                    .with_help(help),
            ),
        }
    }

    fn base_of(&self, class: DefId) -> Option<DefId> {
        match &self.hir.def(class).kind {
            DefKind::Class(c) => c.base,
            _ => None,
        }
    }

    /// Reports a cycle that leads back to `class` and breaks it there, so later passes can walk
    /// superclass chains without looping.
    fn break_class_cycle(&mut self, class: DefId) {
        let mut seen = FxHashSet::default();
        let mut current = self.base_of(class);
        while let Some(def) = current {
            if def == class {
                let span = match &self.hir.def(class).kind {
                    DefKind::Class(c) => match &c.superclass {
                        Some(TypeRef::Path { span, .. }) => *span,
                        _ => self.hir.def(class).span,
                    },
                    _ => self.hir.def(class).span,
                };
                let name = self.hir.path(class);
                self.error(
                    Diagnostic::error(
                        INHERITANCE_CYCLE,
                        span,
                        format!("`{name}` inherits from itself"),
                    )
                    .with_label(span, "this superclass leads back to the class"),
                );
                if let DefKind::Class(c) = &mut self.hir.def_mut(class).kind {
                    c.base = None;
                }
                return;
            }
            if !seen.insert(def) {
                // A cycle that doesn't include `class`; it's reported from one of its members.
                return;
            }
            current = self.base_of(def);
        }
    }

    fn supers_of(&self, interface: DefId) -> Vec<(DefId, Span)> {
        match &self.hir.def(interface).kind {
            DefKind::Interface(i) => i.supers.clone(),
            _ => Vec::new(),
        }
    }

    /// Reports an interface that extends itself through its supers and drops the offending
    /// supers.
    fn break_interface_cycle(&mut self, interface: DefId) {
        let supers = self.supers_of(interface);
        let mut kept = Vec::new();
        for (sup, span) in supers {
            if sup == interface || self.extends(sup, interface) {
                let name = self.hir.path(interface);
                self.error(
                    Diagnostic::error(INHERITANCE_CYCLE, span, format!("`{name}` extends itself"))
                        .with_label(span, "this interface leads back to the one being declared"),
                );
            } else {
                kept.push((sup, span));
            }
        }
        if let DefKind::Interface(i) = &mut self.hir.def_mut(interface).kind {
            i.supers = kept;
        }
    }

    /// Whether `interface` extends `ancestor`, directly or through other interfaces.
    fn extends(&self, interface: DefId, ancestor: DefId) -> bool {
        let mut stack = vec![interface];
        let mut seen = FxHashSet::default();
        while let Some(current) = stack.pop() {
            if !seen.insert(current) {
                continue;
            }
            for (sup, _) in self.supers_of(current) {
                if sup == ancestor {
                    return true;
                }
                stack.push(sup);
            }
        }
        false
    }

    /// `class` and its ancestors, nearest first.
    fn lineage(&self, class: DefId) -> Vec<DefId> {
        let mut chain = vec![class];
        let mut current = self.base_of(class);
        while let Some(def) = current {
            if chain.contains(&def) {
                break;
            }
            chain.push(def);
            current = self.base_of(def);
        }
        chain
    }

    fn check_impls(&mut self, impls: Vec<DefId>) {
        // `(interface, class)` pairs with the span of the impl header, for the supertrait rule.
        let mut interface_impls: Vec<(DefId, DefId, Span)> = Vec::new();
        let mut seen: FxHashMap<(DefId, DefId), Span> = FxHashMap::default();
        for imp in impls {
            let DefKind::Impl(header) = &self.hir.def(imp).kind else {
                continue;
            };
            let (target, contract) = (header.target, header.contract);
            if let Some(target) = target
                && !self.check_orphan(imp, target, contract)
            {
                continue;
            }
            let (Some(target), Some((contract, span))) = (target, contract) else {
                continue;
            };
            if let Some(&first) = seen.get(&(contract, target)) {
                let contract_name = self.hir.path(contract);
                let target_name = self.hir.path(target);
                self.error(
                    Diagnostic::error(
                        DUPLICATE_IMPL,
                        span,
                        format!("`impl {contract_name} for {target_name}` is written twice"),
                    )
                    .with_label(span, "second block")
                    .with_label(first, "first block")
                    .with_help("put all of these methods in one block"),
                );
                continue;
            }
            seen.insert((contract, target), span);

            match &self.hir.def(contract).kind {
                DefKind::Interface(_) => interface_impls.push((contract, target, span)),
                DefKind::Class(_) => {
                    let is_ancestor =
                        contract != target && self.lineage(target).contains(&contract);
                    if !is_ancestor {
                        self.not_an_ancestor(contract, target, span);
                    }
                }
                _ => self.not_an_ancestor(contract, target, span),
            }
        }

        // The supertrait rule: implementing `I` needs every interface `I` extends (Q44: an
        // inherited impl counts).
        for &(interface, class, span) in &interface_impls {
            for (sup, _) in self.supers_of(interface) {
                if !self.implements(class, sup, &interface_impls) {
                    let interface_name = self.hir.path(interface);
                    let sup_name = self.hir.path(sup);
                    let class_name = self.hir.path(class);
                    self.error(
                        Diagnostic::error(
                            MISSING_SUPER_IMPL,
                            span,
                            format!(
                                "`{class_name}` implements `{interface_name}` but not `{sup_name}`, \
                                 which it extends"
                            ),
                        )
                        .with_label(span, format!("`{interface_name}` requires `{sup_name}`"))
                        .with_help(format!("add `impl {sup_name} for {class_name} {{ … }}`")),
                    );
                }
            }
        }
    }

    /// Checks the orphan rule (§3.5, Q75): an impl block sits in its class's file, or for an
    /// interface impl, in the interface's file. Returns whether it does.
    fn check_orphan(&mut self, imp: DefId, target: DefId, contract: Option<(DefId, Span)>) -> bool {
        let imp_def = self.hir.def(imp);
        let file = imp_def.span.file();
        let header = imp_def.span;
        let target_file = self.hir.def(target).span.file();
        if target_file == file {
            return true;
        }
        let interface =
            contract.filter(|&(c, _)| matches!(self.hir.def(c).kind, DefKind::Interface(_)));
        if interface.is_some_and(|(c, _)| self.hir.def(c).span.file() == file) {
            return true;
        }
        let target_name = self.hir.path(target);
        let help = match interface {
            Some((c, _)) if self.hir.def(c).span.file() == target_file => format!(
                "move it into `{}`, where `{target_name}` and `{}` are declared",
                self.db.name(target_file),
                self.hir.path(c)
            ),
            Some((c, _)) => format!(
                "move it into `{}`, where `{target_name}` is declared, or into `{}`, where `{}` is",
                self.db.name(target_file),
                self.db.name(self.hir.def(c).span.file()),
                self.hir.path(c)
            ),
            None => format!(
                "move it into `{}`, where `{target_name}` is declared",
                self.db.name(target_file)
            ),
        };
        self.error(
            Diagnostic::error(
                ORPHAN_IMPL,
                header,
                format!("this impl block for `{target_name}` is in neither its class's file nor its interface's"),
            )
            .with_label(header, "declared in another file")
            .with_help(help),
        );
        false
    }

    /// Whether `class` or an ancestor has an `impl interface for …` block. An impl of an interface
    /// extending `interface` doesn't count on its own: that impl is itself checked for `interface`.
    fn implements(&self, class: DefId, interface: DefId, impls: &[(DefId, DefId, Span)]) -> bool {
        self.lineage(class).into_iter().any(|owner| {
            impls.iter().any(|&(implemented, implementor, _)| {
                implementor == owner && implemented == interface
            })
        })
    }

    fn not_an_ancestor(&mut self, contract: DefId, target: DefId, span: Span) {
        let contract_name = self.hir.path(contract);
        let target_name = self.hir.path(target);
        let help = if contract == target {
            format!("methods `{target_name}` introduces go in `impl {target_name} {{ … }}`")
        } else {
            format!(
                "an `impl Base for {target_name}` block overrides methods of an ancestor class of \
                 `{target_name}`"
            )
        };
        self.error(
            Diagnostic::error(
                IMPL_NOT_ANCESTOR,
                span,
                format!("`{contract_name}` isn't an ancestor of `{target_name}`"),
            )
            .with_label(span, "not a superclass of the target")
            .with_help(help),
        );
    }
}
