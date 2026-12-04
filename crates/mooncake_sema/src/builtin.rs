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
    ToInt,
    ToNumber,
    // Array
    Len,
    IsEmpty,
    First,
    Last,
    Contains,
    IndexOf,
    Enumerate,
    ForEach,
    MapArray,
    Filter,
    Any,
    All,
    FindFirst,
    FindIndex,
    Fold,
    // MutArray
    Push,
    Pop,
    Insert,
    RemoveAt,
    Sort,
    // MutArray and MutMap
    Clear,
    // Map
    ContainsKey,
    Keys,
    Values,
    MapForEach,
    MapFilter,
    // MutMap
    Remove,
    // Result
    ResultOk,
    UnwrapOr,
    Expect,
    // Scope
    ScopeAdd,
    ScopeDestroy,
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
                "toInt" => Self::ToInt,
                "toNumber" => Self::ToNumber,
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
                "forEach" => Self::ForEach,
                "map" => Self::MapArray,
                "filter" => Self::Filter,
                "any" => Self::Any,
                "all" => Self::All,
                "find" => Self::FindFirst,
                "findIndex" => Self::FindIndex,
                "fold" => Self::Fold,
                _ => return None,
            }
        } else if is(lang.mut_array) {
            match name {
                "push" => Self::Push,
                "pop" => Self::Pop,
                "insert" => Self::Insert,
                "removeAt" => Self::RemoveAt,
                "sort" => Self::Sort,
                "clear" => Self::Clear,
                _ => return None,
            }
        } else if is(lang.map) {
            match name {
                "containsKey" => Self::ContainsKey,
                "keys" => Self::Keys,
                "values" => Self::Values,
                "forEach" => Self::MapForEach,
                "filter" => Self::MapFilter,
                _ => return None,
            }
        } else if is(lang.mut_map) {
            match name {
                "remove" => Self::Remove,
                "clear" => Self::Clear,
                _ => return None,
            }
        } else if is(lang.result) {
            match name {
                "ok" => Self::ResultOk,
                "unwrapOr" => Self::UnwrapOr,
                "expect" => Self::Expect,
                _ => return None,
            }
        } else if is(lang.scope) {
            match name {
                "add" => Self::ScopeAdd,
                "destroy" => Self::ScopeDestroy,
                _ => return None,
            }
        } else {
            return None;
        };
        Some(builtin)
    }
}
