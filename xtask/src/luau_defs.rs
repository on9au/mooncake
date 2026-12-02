//! Reading luau-lsp's Roblox definitions file (`$MOONCAKE_ROBLOX_DEFS`), the source of the data
//! types' bindings (DESIGN.md §5).
//!
//! Only the two shapes the generator needs are read: `declare extern type X [extends Y] with …
//! end` blocks, which list a type's properties, methods and metamethods, and `declare X: { … }`
//! tables, which list its constructors and static members. Types are parsed into [`LuauType`];
//! whatever the parser doesn't understand becomes [`LuauType::Unsupported`], and the member using
//! it is skipped.

use std::collections::BTreeMap;

/// The parts of the definitions file the generator uses.
#[derive(Debug, Default)]
pub(crate) struct Defs {
    /// Every `declare extern type`, by name.
    pub(crate) types: BTreeMap<String, ExternType>,
    /// Every `declare X: { … }` table, by name.
    pub(crate) statics: BTreeMap<String, Vec<Static>>,
}

/// A `declare extern type` block.
#[derive(Debug, Default)]
pub(crate) struct ExternType {
    /// The type it extends, for classes.
    pub(crate) extends: Option<String>,
    /// Its properties, methods and metamethods, in source order.
    pub(crate) members: Vec<Member>,
}

/// One member of a `declare extern type` block.
#[derive(Debug)]
pub(crate) struct Member {
    pub(crate) name: String,
    pub(crate) deprecated: bool,
    pub(crate) kind: MemberKind,
}

#[derive(Debug)]
pub(crate) enum MemberKind {
    /// `Name: Type`.
    Property(LuauType),
    /// `function Name(self, params): Ret`, with `self` dropped.
    Method(FnType),
}

/// An entry of a `declare X: { … }` table.
#[derive(Debug)]
pub(crate) struct Static {
    pub(crate) name: String,
    pub(crate) ty: LuauType,
}

/// A function type: its parameters and its results.
#[derive(Debug, Clone)]
pub(crate) struct FnType {
    pub(crate) params: Vec<Param>,
    /// The results: empty for none, one type, or several (which aren't bound).
    pub(crate) results: Vec<LuauType>,
}

#[derive(Debug, Clone)]
pub(crate) struct Param {
    pub(crate) name: Option<String>,
    pub(crate) ty: LuauType,
    /// `...: T` or `...T`.
    pub(crate) variadic: bool,
}

/// A Luau type, as far as the generator understands it.
#[derive(Debug, Clone)]
pub(crate) enum LuauType {
    /// A named type, with its generic arguments if any.
    Name(String, Vec<LuauType>),
    /// `T?`.
    Optional(Box<LuauType>),
    /// `{ T }`.
    Array(Box<LuauType>),
    /// `{ [K]: V }`.
    Map(Box<LuauType>, Box<LuauType>),
    /// A string singleton such as `"Alder"`.
    StringLiteral,
    /// `A | B`.
    Union(Vec<LuauType>),
    /// `A & B`, which the definitions use for overloaded functions.
    Intersection(Vec<LuauType>),
    /// `(params) -> results`.
    Function(FnType),
    /// `(A, B)` or `()`: a type pack, as in `RBXScriptSignal<(BasePart, BasePart)>`.
    Pack(Vec<LuauType>),
    /// `...T` outside a parameter list.
    Variadic,
    /// Anything else: records, `typeof(…)`, generic packs.
    Unsupported,
}

/// Parses the definitions file.
pub(crate) fn parse(text: &str) -> Defs {
    let mut defs = Defs::default();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("declare extern type ") {
            let Some(header) = rest.strip_suffix(" with") else {
                continue;
            };
            let (name, extends) = match header.split_once(" extends ") {
                Some((name, base)) => (name.trim(), Some(base.trim().to_owned())),
                None => (header.trim(), None),
            };
            let mut ty = ExternType {
                extends,
                members: Vec::new(),
            };
            let mut deprecated = false;
            for line in lines.by_ref() {
                let trimmed = line.trim();
                if line == "end" {
                    break;
                }
                if trimmed.starts_with("@deprecated") {
                    deprecated = true;
                    continue;
                }
                if trimmed.starts_with('@') || trimmed.is_empty() {
                    continue;
                }
                if let Some(member) = member(trimmed, deprecated) {
                    ty.members.push(member);
                }
                deprecated = false;
            }
            defs.types.insert(name.to_owned(), ty);
        } else if let Some(rest) = line.strip_prefix("declare ")
            && let Some(name) = rest.strip_suffix(": {")
            && !name.contains(' ')
        {
            let mut entries = Vec::new();
            for line in lines.by_ref() {
                if line == "}" {
                    break;
                }
                let trimmed = line.trim().trim_end_matches(',');
                let Some((entry, ty)) = trimmed.split_once(": ") else {
                    continue;
                };
                if !is_identifier(entry) {
                    continue;
                }
                entries.push(Static {
                    name: entry.to_owned(),
                    ty: Parser::new(ty).whole(),
                });
            }
            defs.statics.insert(name.to_owned(), entries);
        }
    }
    defs
}

/// One line of a `declare extern type` block.
fn member(line: &str, deprecated: bool) -> Option<Member> {
    if let Some(rest) = line.strip_prefix("function ") {
        let open = rest.find('(')?;
        let name = &rest[..open];
        if !is_identifier(name) {
            return None;
        }
        let mut parser = Parser::new(&rest[open..]);
        let mut params = parser.params()?;
        // Methods take `self` first.
        if params
            .first()
            .is_some_and(|p| p.name.as_deref() == Some("self"))
        {
            params.remove(0);
        } else {
            return None;
        }
        let results = if parser.eat(":") {
            parser.results()
        } else {
            Vec::new()
        };
        return Some(Member {
            name: name.to_owned(),
            deprecated,
            kind: MemberKind::Method(FnType { params, results }),
        });
    }
    let (name, ty) = line.split_once(": ")?;
    is_identifier(name).then(|| Member {
        name: name.to_owned(),
        deprecated,
        kind: MemberKind::Property(Parser::new(ty).whole()),
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A recursive-descent parser over one type's text.
struct Parser<'a> {
    rest: &'a str,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { rest: text.trim() }
    }

    /// The whole text as one type, or `Unsupported` if anything is left over.
    fn whole(mut self) -> LuauType {
        let ty = self.ty();
        if self.rest.trim().is_empty() {
            ty
        } else {
            LuauType::Unsupported
        }
    }

    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn peek(&mut self, token: &str) -> bool {
        self.skip_space();
        self.rest.starts_with(token)
    }

    fn eat(&mut self, token: &str) -> bool {
        if self.peek(token) {
            self.rest = &self.rest[token.len()..];
            true
        } else {
            false
        }
    }

    fn ident(&mut self) -> Option<&'a str> {
        self.skip_space();
        let len = self
            .rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(self.rest.len());
        if len == 0 {
            return None;
        }
        let (ident, rest) = self.rest.split_at(len);
        self.rest = rest;
        Some(ident)
    }

    /// `A | B`, `A & B` or a single type.
    fn ty(&mut self) -> LuauType {
        let first = self.postfix();
        if self.peek("|") {
            let mut parts = vec![first];
            while self.eat("|") {
                parts.push(self.postfix());
            }
            return LuauType::Union(parts);
        }
        if self.peek("&") {
            let mut parts = vec![first];
            while self.eat("&") {
                parts.push(self.postfix());
            }
            return LuauType::Intersection(parts);
        }
        first
    }

    fn postfix(&mut self) -> LuauType {
        let mut ty = self.primary();
        while self.eat("?") {
            ty = LuauType::Optional(Box::new(ty));
        }
        ty
    }

    fn primary(&mut self) -> LuauType {
        self.skip_space();
        if self.eat("...") {
            self.postfix();
            return LuauType::Variadic;
        }
        if self.peek("\"") {
            let Some(end) = self.rest[1..].find('"') else {
                self.rest = "";
                return LuauType::Unsupported;
            };
            self.rest = &self.rest[end + 2..];
            return LuauType::StringLiteral;
        }
        if self.peek("(") {
            let Some(params) = self.params() else {
                self.rest = "";
                return LuauType::Unsupported;
            };
            if self.eat("->") {
                let results = self.results();
                return LuauType::Function(FnType { params, results });
            }
            // A parenthesized type, or a pack of several or none.
            if params.iter().any(|p| p.name.is_some() || p.variadic) {
                return LuauType::Unsupported;
            }
            let mut types: Vec<LuauType> = params.into_iter().map(|p| p.ty).collect();
            return match types.len() {
                1 => types.remove(0),
                _ => LuauType::Pack(types),
            };
        }
        if self.eat("{") {
            let ty = if self.eat("[") {
                let key = self.ty();
                if !(self.eat("]") && self.eat(":")) {
                    self.rest = "";
                    return LuauType::Unsupported;
                }
                let value = self.ty();
                LuauType::Map(Box::new(key), Box::new(value))
            } else {
                // `{ T }`; a record (`{ name: T }`) isn't bound.
                let checkpoint = self.rest;
                if self.ident().is_some() && self.peek(":") {
                    self.skip_braces(checkpoint);
                    return LuauType::Unsupported;
                }
                self.rest = checkpoint;
                LuauType::Array(Box::new(self.ty()))
            };
            if !self.eat("}") {
                self.rest = "";
                return LuauType::Unsupported;
            }
            return ty;
        }
        let Some(name) = self.ident() else {
            self.rest = "";
            return LuauType::Unsupported;
        };
        if name == "typeof" {
            self.rest = "";
            return LuauType::Unsupported;
        }
        let mut args = Vec::new();
        if self.eat("<") && !self.eat(">") {
            loop {
                args.push(self.ty());
                if !self.eat(",") {
                    break;
                }
            }
            if !self.eat(">") {
                self.rest = "";
                return LuauType::Unsupported;
            }
        }
        LuauType::Name(name.to_owned(), args)
    }

    /// Skips to the `}` closing the brace before `start`.
    fn skip_braces(&mut self, start: &'a str) {
        let mut depth = 1;
        for (index, c) in start.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.rest = &start[index..];
                        return;
                    }
                }
                _ => {}
            }
        }
        self.rest = "";
    }

    /// `(a: T, ...: U)` or `(T, ...U)`.
    fn params(&mut self) -> Option<Vec<Param>> {
        if !self.eat("(") {
            return None;
        }
        let mut params = Vec::new();
        if self.eat(")") {
            return Some(params);
        }
        loop {
            let param = if self.eat("...") {
                if self.eat(":") {
                    Param {
                        name: None,
                        ty: self.ty(),
                        variadic: true,
                    }
                } else {
                    Param {
                        name: None,
                        ty: self.postfix(),
                        variadic: true,
                    }
                }
            } else {
                let checkpoint = self.rest;
                match self.ident() {
                    Some(name) if self.eat(":") => Param {
                        name: Some(name.to_owned()),
                        ty: self.ty(),
                        variadic: false,
                    },
                    Some("self") => Param {
                        name: Some("self".to_owned()),
                        ty: LuauType::Unsupported,
                        variadic: false,
                    },
                    _ => {
                        self.rest = checkpoint;
                        Param {
                            name: None,
                            ty: self.ty(),
                            variadic: false,
                        }
                    }
                }
            };
            params.push(param);
            if self.eat(")") {
                return Some(params);
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    /// A function's results: `()`, `T`, `(A, B)` or `...T`.
    fn results(&mut self) -> Vec<LuauType> {
        if self.peek("(") {
            let checkpoint = self.rest;
            if let Some(params) = self.params()
                && !self.peek("->")
            {
                return params.into_iter().map(|p| p.ty).collect();
            }
            self.rest = checkpoint;
        }
        vec![self.ty()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_types_and_statics() {
        let defs = parse(
            "declare extern type Vector3 with\n\
             \t@deprecated\n\
             \t\tfunction lerp(self, goal: Vector3, alpha: number): Vector3\n\
             \tMagnitude: number\n\
             \tfunction Max(self, ...: (Vector3)): Vector3\n\
             \tfunction __mul(self, other: Vector3 | number): Vector3\n\
             \tfunction ToAxis(self): (Vector3, number)\n\
             end\n\
             declare Vector3: {\n\
             \tzero: Vector3,\n\
             \tnew: ((x: number?, y: number?) -> Vector3) & ((v: { number }) -> Vector3),\n\
             }\n",
        );
        let v3 = &defs.types["Vector3"];
        assert!(v3.extends.is_none());
        assert_eq!(v3.members.len(), 5);
        assert!(v3.members[0].deprecated);
        assert!(!v3.members[1].deprecated);
        let MemberKind::Method(max) = &v3.members[2].kind else {
            panic!("Max is a method");
        };
        assert!(max.params[0].variadic);
        let MemberKind::Method(axis) = &v3.members[4].kind else {
            panic!("ToAxis is a method");
        };
        assert_eq!(axis.results.len(), 2);
        let statics = &defs.statics["Vector3"];
        assert_eq!(statics.len(), 2);
        assert!(matches!(statics[1].ty, LuauType::Intersection(ref forms) if forms.len() == 2));
    }
}
