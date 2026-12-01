//! The methods the prelude declares on the built-in types.
//!
//! Each one lowers to its own Luau code instead of a method call, so the compiler knows them by
//! the class that declares them and their name.

use crate::hir::{DefId, LangItems};

/// A method of a built-in type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Builtin {
    // Number (and Int)
    Floor,
    Ceil,
    Round,
    Trunc,
    Div,
    Abs,
    // String
    StrLen,
    Upper,
    Lower,
    Sub,
    Find,
    StrContains,
    Rep,
    Split,
    // Array
    Len,
    IsEmpty,
    First,
    Last,
    Contains,
    IndexOf,
    Enumerate,
    // MutArray
    Push,
    Pop,
    Insert,
    RemoveAt,
    // MutArray and MutMap
    Clear,
    // Map
    ContainsKey,
    Keys,
    Values,
    // MutMap
    Remove,
}

impl Builtin {
    /// The built-in method called `name` declared on `class`, if `class` is a built-in type.
    pub fn lookup(lang: &LangItems, class: DefId, name: &str) -> Option<Self> {
        let is = |item: Option<DefId>| item == Some(class);
        let builtin = if is(lang.number) {
            match name {
                "floor" => Self::Floor,
                "ceil" => Self::Ceil,
                "round" => Self::Round,
                "trunc" => Self::Trunc,
                "div" => Self::Div,
                "abs" => Self::Abs,
                _ => return None,
            }
        } else if is(lang.string) {
            match name {
                "len" => Self::StrLen,
                "upper" => Self::Upper,
                "lower" => Self::Lower,
                "sub" => Self::Sub,
                "find" => Self::Find,
                "contains" => Self::StrContains,
                "rep" => Self::Rep,
                "split" => Self::Split,
                _ => return None,
            }
        } else if is(lang.array) {
            match name {
                "len" => Self::Len,
                "isEmpty" => Self::IsEmpty,
                "first" => Self::First,
                "last" => Self::Last,
                "contains" => Self::Contains,
                "indexOf" => Self::IndexOf,
                "enumerate" => Self::Enumerate,
                _ => return None,
            }
        } else if is(lang.mut_array) {
            match name {
                "push" => Self::Push,
                "pop" => Self::Pop,
                "insert" => Self::Insert,
                "removeAt" => Self::RemoveAt,
                "clear" => Self::Clear,
                _ => return None,
            }
        } else if is(lang.map) {
            match name {
                "containsKey" => Self::ContainsKey,
                "keys" => Self::Keys,
                "values" => Self::Values,
                _ => return None,
            }
        } else if is(lang.mut_map) {
            match name {
                "remove" => Self::Remove,
                "clear" => Self::Clear,
                _ => return None,
            }
        } else {
            return None;
        };
        Some(builtin)
    }
}
