//! Luau identifiers for mooncake names, and fresh names for temporaries (DESIGN.md §4.1).

use rustc_hash::{FxHashMap, FxHashSet};

/// Luau keywords, which can't be identifiers.
const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while", "continue",
];

/// Luau names that generated code refers to, or that are best not shadowed: user names that
/// collide with them are renamed.
const RESERVED: &[&str] = &[
    "error",
    "print",
    "warn",
    "tostring",
    "tonumber",
    "type",
    "typeof",
    "select",
    "pairs",
    "ipairs",
    "next",
    "setmetatable",
    "getmetatable",
    "rawget",
    "rawset",
    "rawequal",
    "rawlen",
    "pcall",
    "xpcall",
    "unpack",
    "assert",
    "string",
    "table",
    "math",
    "bit32",
    "utf8",
    "buffer",
    "vector",
    "coroutine",
    "os",
    "debug",
    "task",
    "game",
    "workspace",
    "script",
    "Instance",
    "Enum",
    "export",
    "require",
    "shared",
    "_G",
    // Generated loops and discarded values use `_`.
    "_",
];

/// Whether `name` is a valid Luau identifier that isn't a keyword.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&name)
}

/// Maps the user's names in one file to Luau names, renaming those that collide with Luau
/// keywords and reserved globals.
#[derive(Debug, Default)]
pub(crate) struct Names {
    /// Every name in use in the file, user-written or renamed.
    used: FxHashSet<String>,
    renamed: FxHashMap<String, String>,
}

impl Names {
    /// Builds the map from every user-written name in the file. `engine` holds the engine's
    /// global names, such as `Part` and `Vector3`: a user name that shadows one is renamed, so
    /// generated code that refers to the engine's still reaches it.
    pub(crate) fn new<'a>(
        user_names: impl IntoIterator<Item = &'a str>,
        engine: &FxHashSet<&str>,
    ) -> Self {
        let mut names = Self::default();
        let user_names: Vec<&str> = user_names.into_iter().collect();
        names.used.extend(user_names.iter().map(|&n| n.to_owned()));
        names.used.extend(RESERVED.iter().map(|&n| n.to_owned()));
        for name in user_names {
            if names.renamed.contains_key(name) {
                continue;
            }
            if KEYWORDS.contains(&name) || RESERVED.contains(&name) || engine.contains(name) {
                let mut candidate = format!("{name}_");
                while names.used.contains(&candidate) {
                    candidate.push('_');
                }
                names.used.insert(candidate.clone());
                names.renamed.insert(name.to_owned(), candidate);
            }
        }
        names
    }

    /// The Luau name for a user-written name.
    pub(crate) fn luau<'a>(&'a self, name: &'a str) -> &'a str {
        self.renamed.get(name).map_or(name, String::as_str)
    }

    /// The Luau name of a field or method. Members aren't variables, so only keywords, which
    /// can't follow a `.`, are renamed. `destroy` is `Destroy`, as in `Instance:Destroy()`, so
    /// cleanup libraries such as Maid and Trove accept `Destroyable` objects (§3.14).
    pub(crate) fn member(&self, name: &str) -> String {
        if name == "destroy" {
            "Destroy".to_owned()
        } else if KEYWORDS.contains(&name) {
            format!("{name}_")
        } else {
            name.to_owned()
        }
    }

    /// Whether `name` is a free Luau identifier in this file.
    pub(crate) fn is_free(&self, name: &str) -> bool {
        is_identifier(name) && !self.used.contains(name)
    }

    /// Takes `name` for a file-level local the compiler adds, such as a required module.
    pub(crate) fn reserve(&mut self, name: &str) {
        self.used.insert(name.to_owned());
    }

    /// A generator of temporaries that can't collide with this file's names.
    pub(crate) fn fresh(&self) -> Fresh<'_> {
        Fresh {
            names: self,
            taken: FxHashSet::default(),
        }
    }
}

/// Hands out readable temporaries (`tmp`, `tmp2`, …) within one function.
#[derive(Debug)]
pub(crate) struct Fresh<'n> {
    names: &'n Names,
    taken: FxHashSet<String>,
}

impl Fresh<'_> {
    /// A new name based on `base`.
    pub(crate) fn name(&mut self, base: &str) -> String {
        let mut n = 1;
        loop {
            let candidate = if n == 1 {
                base.to_owned()
            } else {
                format!("{base}{n}")
            };
            if !self.names.used.contains(&candidate) && !self.taken.contains(&candidate) {
                self.taken.insert(candidate.clone());
                return candidate;
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collisions_are_renamed_deterministically() {
        let names = Names::new(["end", "end_", "table", "x", "_"], &FxHashSet::default());
        assert_eq!(names.luau("end"), "end__");
        assert_eq!(names.luau("end_"), "end_");
        assert_eq!(names.luau("table"), "table_");
        assert_eq!(names.luau("x"), "x");
        assert_eq!(names.luau("_"), "__");
    }

    #[test]
    fn temporaries_avoid_user_names() {
        let names = Names::new(["tmp"], &FxHashSet::default());
        let mut fresh = names.fresh();
        assert_eq!(fresh.name("tmp"), "tmp2");
        assert_eq!(fresh.name("tmp"), "tmp3");
        assert_eq!(fresh.name("i"), "i");
    }

    #[test]
    fn members_are_renamed_only_for_keywords() {
        let names = Names::new(["next"], &FxHashSet::default());
        assert_eq!(names.member("end"), "end_");
        assert_eq!(names.member("next"), "next");
        assert_eq!(names.luau("next"), "next_");
    }

    #[test]
    fn identifiers_exclude_keywords() {
        assert!(is_identifier("hp"));
        assert!(!is_identifier("end"));
        assert!(!is_identifier("1x"));
    }
}
