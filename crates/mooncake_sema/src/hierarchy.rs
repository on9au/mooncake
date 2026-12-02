//! The user class hierarchy: subclasses, the cases of sealed classes and how each class is
//! represented in Luau (DESIGN.md §4.5–§4.7).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::hir::{ClassModifier, DefId, DefKind, Hir, Origin};

/// How objects of a user class are represented in Luau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassRepr {
    /// A table without a metatable, with only static calls (§4.5): a final class with no
    /// superclass and no interface impl.
    Plain,
    /// A table whose metatable is its class table (§4.6).
    Metatable,
    /// A table tagged with its class name in `__tag`, without a metatable (§4.7): a class of a
    /// sealed hierarchy whose classes are all sealed or final, with no superclass above the
    /// sealed root and no interface impl anywhere.
    Tagged,
}

/// The subclasses and representation of every user class.
#[derive(Debug, Default)]
pub struct Hierarchy {
    subclasses: FxHashMap<DefId, Vec<DefId>>,
    reprs: FxHashMap<DefId, ClassRepr>,
    /// Sealed and abstract classes, which have no objects of their own.
    abstract_classes: FxHashSet<DefId>,
}

impl Hierarchy {
    /// Computes the hierarchy of every user class in `hir`.
    pub fn new(hir: &Hir) -> Self {
        let mut hierarchy = Self::default();
        let classes: Vec<DefId> = hir
            .new_defs()
            .filter(|(_, def)| matches!(&def.kind, DefKind::Class(c) if c.origin == Origin::User))
            .map(|(id, _)| id)
            .collect();
        for &class in &classes {
            let Some(c) = class_def(hir, class) else {
                continue;
            };
            if let Some(base) = c.base {
                hierarchy.subclasses.entry(base).or_default().push(class);
            }
            if matches!(c.modifier, ClassModifier::Sealed | ClassModifier::Abstract) {
                hierarchy.abstract_classes.insert(class);
            }
        }
        for &class in &classes {
            let repr = hierarchy.compute_repr(hir, class);
            hierarchy.reprs.insert(class, repr);
        }
        hierarchy
    }

    /// The direct subclasses of a class, in source order.
    pub fn subclasses(&self, class: DefId) -> &[DefId] {
        self.subclasses.get(&class).map_or(&[], Vec::as_slice)
    }

    /// The classes with objects of their own and no subclasses at or below `class`, in source
    /// order: the concrete cases a value of a sealed class can be. For a final class, that's the
    /// class itself.
    pub fn leaves(&self, class: DefId) -> Vec<DefId> {
        let mut out = Vec::new();
        self.collect_leaves(class, &mut out, &mut Vec::new());
        out
    }

    fn collect_leaves(&self, class: DefId, out: &mut Vec<DefId>, path: &mut Vec<DefId>) {
        // An inheritance cycle was reported and broken by the resolver; this only guards it.
        if path.contains(&class) {
            return;
        }
        let subclasses = self.subclasses(class);
        if subclasses.is_empty() {
            if !self.abstract_classes.contains(&class) {
                out.push(class);
            }
            return;
        }
        path.push(class);
        for &sub in subclasses {
            self.collect_leaves(sub, out, path);
        }
        path.pop();
    }

    /// How objects of a user class are represented. Other definitions count as `Metatable`.
    pub fn repr(&self, class: DefId) -> ClassRepr {
        self.reprs
            .get(&class)
            .copied()
            .unwrap_or(ClassRepr::Metatable)
    }

    fn compute_repr(&self, hir: &Hir, class: DefId) -> ClassRepr {
        let Some(c) = class_def(hir, class) else {
            return ClassRepr::Metatable;
        };
        let sealed =
            |def: DefId| class_def(hir, def).is_some_and(|c| c.modifier == ClassModifier::Sealed);
        let mut root = if c.modifier == ClassModifier::Sealed {
            class
        } else {
            match c.base.filter(|&base| sealed(base)) {
                Some(base) => base,
                None if c.modifier == ClassModifier::Final
                    && c.base.is_none()
                    && !has_interface_impl(hir, class) =>
                {
                    return ClassRepr::Plain;
                }
                None => return ClassRepr::Metatable,
            }
        };
        let mut seen = vec![root];
        while let Some(base) = class_def(hir, root)
            .and_then(|c| c.base)
            .filter(|&b| sealed(b))
        {
            if seen.contains(&base) {
                break;
            }
            seen.push(base);
            root = base;
        }
        let closed = class_def(hir, root).is_some_and(|c| c.base.is_none())
            && self.subtree(root).into_iter().all(|member| {
                class_def(hir, member).is_some_and(|c| {
                    matches!(c.modifier, ClassModifier::Sealed | ClassModifier::Final)
                }) && !has_interface_impl(hir, member)
            });
        if closed {
            ClassRepr::Tagged
        } else {
            ClassRepr::Metatable
        }
    }

    /// `class` and every class below it.
    fn subtree(&self, class: DefId) -> Vec<DefId> {
        let mut out = vec![class];
        let mut index = 0;
        while let Some(&current) = out.get(index) {
            for &sub in self.subclasses(current) {
                if !out.contains(&sub) {
                    out.push(sub);
                }
            }
            index += 1;
        }
        out
    }
}

fn class_def(hir: &Hir, def: DefId) -> Option<&crate::hir::ClassDef> {
    match &hir.def(def).kind {
        DefKind::Class(c) if c.origin == Origin::User => Some(c),
        _ => None,
    }
}

fn has_interface_impl(hir: &Hir, class: DefId) -> bool {
    class_def(hir, class).is_some_and(|c| {
        c.impls.iter().any(|&imp| match &hir.def(imp).kind {
            DefKind::Impl(block) => block.contract.is_some_and(|(contract, _)| {
                matches!(hir.def(contract).kind, DefKind::Interface(_))
            }),
            _ => false,
        })
    })
}
