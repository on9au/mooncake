//! Generating `bindings/engine.d.mc` from the Roblox API dump (DESIGN.md §5).
//!
//! The bound classes are the allowlist in `overrides.toml` plus their ancestors; the dump's root,
//! `Object`, is folded into `Instance`. A member is skipped, and listed in a comment at the end of
//! its class, when its type isn't bound (events, callbacks, tuples, unbound classes and data
//! types), when it needs a security level, or when the dump hides it from scripts. The enums the
//! bound members use are declared in `namespace Enum`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mooncake_syntax::SyntaxKind;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

/// What the generator reads.
#[derive(Debug)]
pub(crate) struct Input {
    /// The API dump's JSON.
    pub(crate) dump: String,
    /// `bindings/overrides.toml`.
    pub(crate) overrides: String,
    /// `bindings/datatypes.d.mc`, whose classes are the bound data types.
    pub(crate) datatypes: String,
    /// Classes to bind instead of the overrides' allowlist.
    pub(crate) classes: Option<Vec<String>>,
}

/// Why the bindings couldn't be generated.
#[derive(Debug, Error)]
pub(crate) enum GenError {
    #[error("malformed API dump: {0}")]
    Dump(#[from] serde_json::Error),
    #[error("malformed overrides.toml: {0}")]
    Overrides(#[from] toml::de::Error),
    #[error("class `{0}` isn't in the API dump")]
    UnknownClass(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Dump {
    classes: Vec<DumpClass>,
    enums: Vec<DumpEnum>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DumpClass {
    name: String,
    superclass: String,
    #[serde(default)]
    tags: Vec<Value>,
    members: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DumpEnum {
    name: String,
    items: Vec<DumpItem>,
    #[serde(default)]
    tags: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DumpItem {
    name: String,
    #[serde(default)]
    tags: Vec<Value>,
}

/// `bindings/overrides.toml`: what the API dump doesn't say.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Overrides {
    /// The classes to bind; their ancestors are added.
    classes: Vec<String>,
    /// Classes the dump lists as creatable that scripts can't create.
    #[serde(default)]
    not_creatable: Vec<String>,
    /// `Class.Member`s whose class-typed value is never nil.
    #[serde(default)]
    non_null: Vec<String>,
    /// `Class.Member`s reachable only through the typed sugar of DESIGN.md §4.8.
    #[serde(default)]
    hidden: Vec<String>,
    /// `Class.Member`s left out.
    #[serde(default)]
    skip: Vec<String>,
    /// Classes and `Class.Member`s that exist only on the server or only on the client.
    #[serde(default)]
    context: Contexts,
    /// `Class.Member`s declared by hand instead, as declaration-file text.
    #[serde(default)]
    signatures: BTreeMap<String, String>,
    /// Members added to a class, as declaration-file text.
    #[serde(default)]
    extra: BTreeMap<String, Vec<String>>,
    /// Top-level declarations added at the end.
    #[serde(default)]
    globals: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contexts {
    #[serde(default)]
    server: Vec<String>,
    #[serde(default)]
    client: Vec<String>,
}

impl Overrides {
    fn context(&self, key: &str) -> Option<&'static str> {
        if self.context.server.iter().any(|k| k == key) {
            Some("server")
        } else if self.context.client.iter().any(|k| k == key) {
            Some("client")
        } else {
            None
        }
    }
}

/// Generates the text of `engine.d.mc`.
pub(crate) fn generate(input: &Input) -> Result<String, GenError> {
    let dump: Dump = serde_json::from_str(&input.dump)?;
    let overrides: Overrides = toml::from_str(&input.overrides)?;
    let datatypes = declared_classes(&input.datatypes);
    let wanted = input.classes.as_ref().unwrap_or(&overrides.classes);

    let by_name: BTreeMap<&str, &DumpClass> =
        dump.classes.iter().map(|c| (c.name.as_str(), c)).collect();
    // The wanted classes and their ancestors, each after its superclass.
    let mut bound: Vec<&str> = Vec::new();
    for name in wanted {
        let mut chain = Vec::new();
        let mut current = name.as_str();
        while current != "Object" {
            let class = by_name
                .get(current)
                .ok_or_else(|| GenError::UnknownClass(current.to_owned()))?;
            chain.push(class.name.as_str());
            current = class.superclass.as_str();
        }
        for class in chain.into_iter().rev() {
            if !bound.contains(&class) {
                bound.push(class);
            }
        }
    }

    let mut cx = Context {
        overrides: &overrides,
        bound: bound.iter().copied().collect(),
        datatypes,
        enums: BTreeSet::new(),
    };
    let mut out = format!(
        "// Generated by `cargo xtask gen-bindings` from the Roblox API dump (FNV-1a {:016x}).\n\
         // Do not edit: change `bindings/overrides.toml` or `bindings/datatypes.d.mc` and \
         regenerate.\n",
        fnv1a(input.dump.as_bytes())
    );
    for &name in &bound {
        let class = by_name[name];
        out.push('\n');
        cx.class(&mut out, class, by_name.get("Object").copied());
    }

    let enums: BTreeMap<&str, &DumpEnum> =
        dump.enums.iter().map(|e| (e.name.as_str(), e)).collect();
    out.push_str("\nextern namespace Enum {\n");
    let used: Vec<String> = cx.enums.iter().cloned().collect();
    for (index, name) in used.iter().enumerate() {
        let Some(e) = enums.get(name.as_str()) else {
            continue;
        };
        if index > 0 {
            out.push('\n');
        }
        let deprecated = if has_tag(&e.tags, "Deprecated") {
            "@deprecated "
        } else {
            ""
        };
        let _ = writeln!(out, "    {deprecated}class {} {{", e.name);
        for item in &e.items {
            if is_keyword(&item.name) {
                continue;
            }
            let deprecated = if has_tag(&item.tags, "Deprecated") {
                "@deprecated "
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "        {deprecated}static let {}: {};",
                item.name, e.name
            );
        }
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    if !overrides.globals.is_empty() {
        out.push('\n');
        for global in &overrides.globals {
            out.push_str(global);
            out.push('\n');
        }
    }
    Ok(out)
}

struct Context<'a> {
    overrides: &'a Overrides,
    bound: BTreeSet<&'a str>,
    datatypes: BTreeSet<String>,
    /// The enums the bound members use.
    enums: BTreeSet<String>,
}

/// A member's type, or why it can't be bound.
type Mapped = Result<String, &'static str>;

impl Context<'_> {
    fn class(&mut self, out: &mut String, class: &DumpClass, object: Option<&DumpClass>) {
        let name = class.name.as_str();
        let mut attrs = Vec::new();
        if !has_tag(&class.tags, "NotCreatable")
            && !self.overrides.not_creatable.iter().any(|c| c == name)
        {
            attrs.push("@creatable".to_owned());
        }
        if has_tag(&class.tags, "Service") {
            attrs.push("@service".to_owned());
        }
        if has_tag(&class.tags, "Deprecated") {
            attrs.push("@deprecated".to_owned());
        }
        if let Some(context) = self.overrides.context(name) {
            attrs.push(format!("@context({context})"));
        }
        attrs.push("extern class".to_owned());
        let _ = write!(out, "{} {name}", attrs.join(" "));
        if class.superclass != "Object" {
            let _ = write!(out, " : {}", class.superclass);
        }
        out.push_str(" {\n");

        // `Object`'s members (`ClassName`, `IsA`) belong to `Instance` here.
        let inherited = object.filter(|_| class.superclass == "Object");
        let mut members: Vec<(&str, &Value)> = inherited
            .into_iter()
            .chain([class])
            .flat_map(|c| c.members.iter())
            .filter_map(|m| Some((m.get("Name")?.as_str()?, m)))
            .collect();
        members.sort_by_key(|&(member, _)| member);
        let mut skipped: Vec<String> = Vec::new();
        for (member, value) in members {
            let key = format!("{name}.{member}");
            if self.overrides.skip.contains(&key) {
                continue;
            }
            if let Some(signature) = self.overrides.signatures.get(&key) {
                self.note_enums(signature);
                let _ = writeln!(out, "    {signature}");
                continue;
            }
            match self.member(&key, member, value) {
                Ok(line) => {
                    let _ = writeln!(out, "    {line}");
                }
                Err(reason) => skipped.push(format!("{member} ({reason})")),
            }
        }
        for line in self.overrides.extra.get(name).into_iter().flatten() {
            let _ = writeln!(out, "    {line}");
        }
        if !skipped.is_empty() {
            let mut line = String::from("    // Skipped:");
            for (index, entry) in skipped.iter().enumerate() {
                let piece = if index + 1 < skipped.len() {
                    format!(" {entry},")
                } else {
                    format!(" {entry}.")
                };
                if line.len() + piece.len() > 100 {
                    out.push_str(&line);
                    out.push('\n');
                    line = String::from("    //");
                }
                line.push_str(&piece);
            }
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str("}\n");
    }

    /// One member's declaration, without indentation.
    fn member(&mut self, key: &str, name: &str, member: &Value) -> Result<String, &'static str> {
        let tags = member
            .get("Tags")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        // `Hidden` only hides a member from Studio's property window.
        if has_tag(tags, "NotScriptable") {
            return Err("not scriptable");
        }
        if is_keyword(name) {
            return Err("name is a keyword");
        }
        let mut attrs: Vec<String> = Vec::new();
        if self.overrides.hidden.iter().any(|k| k == key) {
            attrs.push("@hidden".to_owned());
        }
        if has_tag(tags, "Deprecated") {
            attrs.push("@deprecated".to_owned());
        }
        if has_tag(tags, "Yields") || has_tag(tags, "CanYield") {
            attrs.push("@yields".to_owned());
        }
        if let Some(context) = self.overrides.context(key) {
            attrs.push(format!("@context({context})"));
        }
        if let Some(safety) = member.get("ThreadSafety").and_then(Value::as_str) {
            attrs.push(format!("@thread_safety({safety})"));
        }
        let non_null = self.overrides.non_null.iter().any(|k| k == key);
        let decl = match member.get("MemberType").and_then(Value::as_str) {
            Some("Property") => {
                let security = member.get("Security");
                let level = |which: &str| {
                    security
                        .and_then(|s| s.get(which))
                        .and_then(Value::as_str)
                        .unwrap_or("None")
                };
                if level("Read") != "None" {
                    return Err("needs a security level");
                }
                let writable = level("Write") == "None" && !has_tag(tags, "ReadOnly");
                let ty = self.value_type(member.get("ValueType"), non_null)?;
                let keyword = if writable { "let mut" } else { "let" };
                format!("{keyword} {name}: {ty};")
            }
            Some("Function") => {
                let security = member.get("Security").and_then(Value::as_str);
                if security.is_some_and(|s| s != "None") {
                    return Err("needs a security level");
                }
                let mut params = Vec::new();
                for param in member
                    .get("Parameters")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    params.push(self.param(param)?);
                }
                let ret = match member.get("ReturnType") {
                    Some(Value::Array(_)) => return Err("several results"),
                    other => self.value_type(other, non_null)?,
                };
                let arrow = if ret.is_empty() {
                    String::new()
                } else {
                    format!(" -> {ret}")
                };
                format!("fn {name}({}){arrow};", params.join(", "))
            }
            Some("Event") => return Err("event"),
            Some("Callback") => return Err("callback"),
            _ => return Err("unknown member kind"),
        };
        attrs.push(decl);
        Ok(attrs.join(" "))
    }

    fn param(&mut self, param: &Value) -> Result<String, &'static str> {
        let name = param.get("Name").and_then(Value::as_str).unwrap_or("arg");
        let name = if is_keyword(name) {
            format!("{name}_")
        } else {
            name.to_owned()
        };
        // Parameters of class type don't accept nil unless they default to it.
        let mut ty = self.value_type(param.get("Type"), true)?;
        let default = match param.get("Default").and_then(Value::as_str) {
            None => String::new(),
            Some(text) => match literal_default(&ty, text) {
                Some(literal) => format!(" = {literal}"),
                // A default the declaration can't spell: the parameter takes nil instead.
                None => {
                    if !ty.ends_with('?') {
                        ty.push('?');
                    }
                    " = nil".to_owned()
                }
            },
        };
        Ok(format!("{name}: {ty}{default}"))
    }

    /// The declaration-file type of a dump type; empty for `void`. Class types are nullable
    /// unless `non_null`.
    fn value_type(&mut self, ty: Option<&Value>, non_null: bool) -> Mapped {
        let ty = ty.ok_or("no type")?;
        let category = ty.get("Category").and_then(Value::as_str).unwrap_or("");
        let full = ty.get("Name").and_then(Value::as_str).unwrap_or("");
        let (name, optional) = match full.strip_suffix('?') {
            Some(name) => (name, true),
            None => (full, false),
        };
        let base = match category {
            "Primitive" => match name {
                "bool" => "Bool".to_owned(),
                "int" | "int64" => "Int".to_owned(),
                "float" | "double" => "Number".to_owned(),
                "string" => "String".to_owned(),
                "null" => return Ok(String::new()),
                _ => return Err("unbound primitive"),
            },
            "Class" if self.bound.contains(name) => {
                return Ok(if non_null && !optional {
                    name.to_owned()
                } else {
                    format!("{name}?")
                });
            }
            "Class" => return Err("unbound class"),
            "DataType" => match name {
                "Instances" | "Objects" => "Array<Instance>".to_owned(),
                "Content" | "ContentId" => "String".to_owned(),
                "CoordinateFrame" if self.datatypes.contains("CFrame") => "CFrame".to_owned(),
                _ if self.datatypes.contains(name) => name.to_owned(),
                _ => return Err("unbound data type"),
            },
            "Enum" => {
                self.enums.insert(name.to_owned());
                format!("Enum.{name}")
            }
            _ => return Err("unbound type"),
        };
        Ok(if optional { format!("{base}?") } else { base })
    }

    /// Records the enums a hand-written signature mentions.
    fn note_enums(&mut self, text: &str) {
        for piece in text.split("Enum.").skip(1) {
            let name: String = piece
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() {
                self.enums.insert(name);
            }
        }
    }
}

/// A default value spelled as a literal of the parameter's type, if it can be.
fn literal_default(ty: &str, text: &str) -> Option<String> {
    match ty {
        "Bool" if text == "true" || text == "false" => Some(text.to_owned()),
        "Int" if text.parse::<i64>().is_ok() => Some(text.to_owned()),
        "Number" if text.parse::<f64>().is_ok() => Some(text.to_owned()),
        "String" if text.chars().all(|c| c != '"' && c != '\\' && c != '$') => {
            Some(format!("\"{text}\""))
        }
        _ => None,
    }
}

fn has_tag(tags: &[Value], tag: &str) -> bool {
    tags.iter().any(|t| t.as_str() == Some(tag))
}

fn is_keyword(name: &str) -> bool {
    SyntaxKind::from_keyword(name).is_some()
}

/// The names of the classes a declaration file declares at its top level.
fn declared_classes(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim_start().split("extern class ").nth(1)?;
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// The 64-bit FNV-1a hash, which identifies the dump a file was generated from.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}
