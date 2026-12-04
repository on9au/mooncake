//! Generating `bindings/engine.d.mc` from the Roblox API dump (DESIGN.md §5).
//!
//! The bound classes are the dump's classes that luau-lsp's definitions also declare (or the
//! `--classes` list plus ancestors); the dump's root, `Object`, is folded into `Instance`. The data
//! types come from the definitions (`luau_defs`). A member is skipped, and listed in a comment at
//! the end of its class, when its type isn't bound (events, callbacks, tuples, unbound types), when
//! it needs a security level, or when the dump hides it from scripts. The enums the bound members
//! use are declared in `namespace Enum`, and everything is wrapped in the `@global` namespace
//! `Roblox`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mooncake_syntax::SyntaxKind;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::luau_defs::{self, ExternType, FnType, LuauType, MemberKind, Param, Static};

/// Types in the definitions that extend nothing but aren't data types: the enum and event
/// machinery, and types the dump maps to something else (`Content` is a `String`).
const NOT_DATA_TYPES: &[&str] = &[
    "Enum",
    "EnumItem",
    "Enums",
    "Object",
    "RBXScriptConnection",
    "RBXScriptSignal",
    "SharedTable",
    "Content",
    "Secret",
];

/// What the generator reads.
#[derive(Debug)]
pub(crate) struct Input {
    /// The API dump's JSON.
    pub(crate) dump: String,
    /// `bindings/overrides.toml`.
    pub(crate) overrides: String,
    /// luau-lsp's Roblox definitions, which give the data types and the classes Luau knows.
    pub(crate) defs: String,
    /// Classes to bind instead of every class the definitions declare.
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
    /// `Class.Member`s whose failures are expected in normal operation, with the error class
    /// their `Result` holds (DESIGN.md §3.9): `@throws(mooncake.datastore.DataStoreError)`.
    #[serde(default)]
    throws: BTreeMap<String, String>,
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
    let defs = luau_defs::parse(&input.defs);

    let by_name: BTreeMap<&str, &DumpClass> =
        dump.classes.iter().map(|c| (c.name.as_str(), c)).collect();
    // Every class Luau's definitions know, unless `--classes` narrows it down.
    let wanted: Vec<String> = match &input.classes {
        Some(classes) => classes.clone(),
        None => dump
            .classes
            .iter()
            .filter(|c| c.name != "Object" && defs.types.contains_key(&c.name))
            .map(|c| c.name.clone())
            .collect(),
    };
    let enum_names: BTreeSet<String> = dump.enums.iter().map(|e| e.name.clone()).collect();
    // The data types: the definitions' types that extend nothing, except the enum and event
    // machinery and types the dump itself maps to something else.
    let datatypes: BTreeSet<String> = defs
        .types
        .iter()
        .filter(|(name, ty)| {
            ty.extends.is_none()
                && !NOT_DATA_TYPES.contains(&name.as_str())
                && !by_name.contains_key(name.as_str())
        })
        .map(|(name, _)| name.clone())
        .collect();
    // The wanted classes and their ancestors, each after its superclass.
    let mut bound: Vec<&str> = Vec::new();
    for name in &wanted {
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
        defs: &defs,
        bound: bound.iter().copied().collect(),
        datatypes,
        enum_names,
        enums: BTreeSet::new(),
    };
    let header = format!(
        "// Generated by `cargo xtask gen-bindings` from the Roblox API dump (FNV-1a {:016x}) and\n\
         // luau-lsp's Roblox definitions (FNV-1a {:016x}).\n\
         // Do not edit: change `bindings/overrides.toml` and regenerate.\n",
        fnv1a(input.dump.as_bytes()),
        fnv1a(input.defs.as_bytes()),
    );
    let mut out = String::new();
    let datatypes: Vec<String> = cx.datatypes.iter().cloned().collect();
    for name in &datatypes {
        out.push('\n');
        let statics = defs.statics.get(name).map_or(&[][..], Vec::as_slice);
        cx.data_type(&mut out, name, &defs.types[name], statics);
    }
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
    Ok(format!("{header}\n{}", in_roblox_namespace(&out)))
}

/// Wraps declarations in the `@global` namespace `Roblox`, which makes them reachable both as
/// `Roblox.Part` and as `Part` (DESIGN.md §3.7).
fn in_roblox_namespace(body: &str) -> String {
    let mut out = String::from("@global extern namespace Roblox {\n");
    for line in body.trim_start_matches('\n').lines() {
        if !line.is_empty() {
            out.push_str("    ");
            // A namespace's members are written without `extern`.
            if line.starts_with(char::is_whitespace) {
                out.push_str(line);
            } else {
                out.push_str(&line.replacen("extern ", "", 1));
            }
        }
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

struct Context<'a> {
    overrides: &'a Overrides,
    /// luau-lsp's definitions, for the types the dump doesn't describe: events and function
    /// parameters.
    defs: &'a luau_defs::Defs,
    bound: BTreeSet<&'a str>,
    datatypes: BTreeSet<String>,
    /// Every enum in the dump.
    enum_names: BTreeSet<String>,
    /// The enums the bound members use.
    enums: BTreeSet<String>,
}

/// A member's type, or why it can't be bound.
type Mapped = Result<String, &'static str>;

impl<'a> Context<'a> {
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
        write_skipped(out, &skipped);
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
        if let Some(error) = self.overrides.throws.get(key) {
            attrs.push(format!("@throws({error})"));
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
                let defs_params: Vec<LuauType> = match self.defs_member(key).map(|m| &m.kind) {
                    Some(MemberKind::Method(f)) => f.params.iter().map(|p| p.ty.clone()).collect(),
                    _ => Vec::new(),
                };
                let mut params = Vec::new();
                for (index, param) in member
                    .get("Parameters")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    params.push(self.param(param, defs_params.get(index))?);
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
            Some("Event") => {
                let security = member.get("Security").and_then(Value::as_str);
                if security.is_some_and(|s| s != "None") {
                    return Err("needs a security level");
                }
                // The dump doesn't say which arguments may be nil; the definitions do.
                let Some(MemberKind::Property(ty)) = self.defs_member(key).map(|m| &m.kind) else {
                    return Err("event missing from the definitions");
                };
                let ty = self.luau(ty)?;
                if !ty.starts_with("Signal") {
                    return Err("event");
                }
                format!("let {name}: {ty};")
            }
            Some("Callback") => return Err("callback"),
            _ => return Err("unknown member kind"),
        };
        attrs.push(decl);
        Ok(attrs.join(" "))
    }

    /// The definitions' member for a dump member `Class.Name`, looked up through the class's
    /// superclasses.
    fn defs_member(&self, key: &str) -> Option<&'a luau_defs::Member> {
        let (class, name) = key.split_once('.')?;
        let mut current = Some(class);
        while let Some(class) = current {
            let ty = self.defs.types.get(class)?;
            if let Some(member) = ty.members.iter().find(|m| m.name == name) {
                return Some(member);
            }
            current = ty.extends.as_deref();
        }
        None
    }

    /// One parameter. `defs` is its type in the definitions, which describes a function
    /// parameter that the dump only calls `Function`.
    fn param(&mut self, param: &Value, defs: Option<&LuauType>) -> Result<String, &'static str> {
        let name = param.get("Name").and_then(Value::as_str).unwrap_or("arg");
        let name = if is_keyword(name) {
            format!("{name}_")
        } else {
            name.to_owned()
        };
        let is_function = param
            .get("Type")
            .and_then(|ty| ty.get("Name"))
            .and_then(Value::as_str)
            == Some("Function");
        if is_function {
            let ty = self.luau(defs.ok_or("function type")?)?;
            return Ok(format!("{name}: {ty}"));
        }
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
                "OptionalCoordinateFrame" if self.datatypes.contains("CFrame") => {
                    return Ok("CFrame?".to_owned());
                }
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

    /// A data type from luau-lsp's definitions: its constructors (`new`), properties, statics,
    /// methods and operators (metamethods). A parameter whose type is a union becomes one form
    /// per member of the union (Q65).
    fn data_type(&mut self, out: &mut String, name: &str, ty: &ExternType, statics: &[Static]) {
        let mut lines: Vec<String> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        let instance_names: BTreeSet<&str> = ty.members.iter().map(|m| m.name.as_str()).collect();
        let mut skip = |member: &str, reason: &str| skipped.push(format!("{member} ({reason})"));

        for entry in statics.iter().filter(|s| s.name == "new") {
            match self.forms(&entry.ty) {
                Ok(forms) => {
                    for form in forms {
                        lines.push(format!("constructor({});", form.params.join(", ")));
                    }
                }
                Err(reason) => skip("new", reason),
            }
        }
        for member in &ty.members {
            let deprecated = if member.deprecated {
                "@deprecated "
            } else {
                ""
            };
            match &member.kind {
                MemberKind::Property(prop) if !is_keyword(&member.name) => match self.luau(prop) {
                    Ok(mapped) => lines.push(format!("{deprecated}let {}: {mapped};", member.name)),
                    Err(reason) => skip(&member.name, reason),
                },
                MemberKind::Method(f) if member.name.starts_with("__") => {
                    let Some(op) = operator(&member.name) else {
                        continue;
                    };
                    match self.fn_forms(f) {
                        Ok(forms) => {
                            for form in forms {
                                let params = if op == "-" && form.params.is_empty() {
                                    String::new()
                                } else {
                                    form.params.join(", ")
                                };
                                lines.push(format!("operator {op}({params}){};", form.arrow));
                            }
                        }
                        Err(reason) => skip(&member.name, reason),
                    }
                }
                MemberKind::Method(f) if !is_keyword(&member.name) => match self.fn_forms(f) {
                    Ok(forms) => {
                        for form in forms {
                            lines.push(format!(
                                "{deprecated}fn {}({}){};",
                                member.name,
                                form.params.join(", "),
                                form.arrow
                            ));
                        }
                    }
                    Err(reason) => skip(&member.name, reason),
                },
                _ => skip(&member.name, "name is a keyword"),
            }
        }
        for entry in statics.iter().filter(|s| s.name != "new") {
            if instance_names.contains(entry.name.as_str()) {
                skip(&entry.name, "static with an instance member's name");
                continue;
            }
            if is_keyword(&entry.name) {
                skip(&entry.name, "name is a keyword");
                continue;
            }
            if matches!(entry.ty, LuauType::Function(_) | LuauType::Intersection(_)) {
                match self.forms(&entry.ty) {
                    Ok(forms) => {
                        for form in forms {
                            lines.push(format!(
                                "static fn {}({}){};",
                                entry.name,
                                form.params.join(", "),
                                form.arrow
                            ));
                        }
                    }
                    Err(reason) => skip(&entry.name, reason),
                }
            } else {
                match self.luau(&entry.ty) {
                    Ok(mapped) => lines.push(format!("static let {}: {mapped};", entry.name)),
                    Err(reason) => skip(&entry.name, reason),
                }
            }
        }

        let _ = writeln!(out, "extern class {name} {{");
        for line in &lines {
            let _ = writeln!(out, "    {line}");
        }
        write_skipped(out, &skipped);
        out.push_str("}\n");
    }

    /// The forms of a function or of an intersection of functions (an overloaded function).
    fn forms(&mut self, ty: &LuauType) -> Result<Vec<Form>, &'static str> {
        match ty {
            LuauType::Function(f) => self.fn_forms(f),
            LuauType::Intersection(parts) => {
                let mut forms = Vec::new();
                for part in parts {
                    let LuauType::Function(f) = part else {
                        return Err("unbound type");
                    };
                    // One form that can't be bound doesn't stop the others.
                    if let Ok(more) = self.fn_forms(f) {
                        forms.extend(more);
                    }
                }
                if forms.is_empty() {
                    Err("no bindable form")
                } else {
                    Ok(forms)
                }
            }
            _ => Err("not a function"),
        }
    }

    /// The forms of one function type: one per combination of its parameters' union members.
    fn fn_forms(&mut self, f: &FnType) -> Result<Vec<Form>, &'static str> {
        const MAX_FORMS: usize = 8;
        let arrow = match f.results.as_slice() {
            [] => String::new(),
            [LuauType::Variadic] => return Err("several results"),
            [ty] => match self.luau(ty)? {
                mapped if mapped.is_empty() => String::new(),
                mapped => format!(" -> {mapped}"),
            },
            _ => return Err("several results"),
        };
        // Each parameter's alternatives, mapped.
        let mut choices: Vec<Vec<String>> = Vec::new();
        for (index, param) in f.params.iter().enumerate() {
            let name = param_name(param, index);
            let types = self.param_types(&param.ty)?;
            choices.push(
                types
                    .into_iter()
                    .map(|ty| {
                        if param.variadic {
                            format!("..{name}: {ty}")
                        } else {
                            format!("{name}: {ty}")
                        }
                    })
                    .collect(),
            );
        }
        let mut forms: Vec<Vec<String>> = vec![Vec::new()];
        for alternatives in &choices {
            let mut next = Vec::new();
            for form in &forms {
                for alternative in alternatives {
                    let mut form = form.clone();
                    form.push(alternative.clone());
                    next.push(form);
                }
            }
            if next.len() > MAX_FORMS {
                return Err("too many forms");
            }
            forms = next;
        }
        Ok(forms
            .into_iter()
            .map(|mut params| {
                // Trailing optional parameters may be left out.
                for param in params.iter_mut().rev() {
                    if param.starts_with("..") || !param.ends_with('?') {
                        break;
                    }
                    param.push_str(" = nil");
                }
                Form {
                    params,
                    arrow: arrow.clone(),
                }
            })
            .collect())
    }

    /// The alternatives of a parameter's type: a union of strings is a `String`, a union with
    /// `nil` is optional, and any other union gives one alternative per member.
    fn param_types(&mut self, ty: &LuauType) -> Result<Vec<String>, &'static str> {
        let (inner, optional) = match ty {
            LuauType::Optional(inner) => (inner.as_ref(), true),
            other => (other, false),
        };
        let mut parts: Vec<&LuauType> = match inner {
            LuauType::Union(parts) => parts.iter().collect(),
            other => vec![other],
        };
        let has_nil = parts.iter().any(is_nil);
        parts.retain(|p| !is_nil(p));
        let optional = optional || has_nil;
        let mut mapped: Vec<String> = Vec::new();
        for part in parts {
            let ty = self.luau(part)?;
            let ty = if optional && !ty.ends_with('?') {
                format!("{ty}?")
            } else {
                ty
            };
            if !mapped.contains(&ty) {
                mapped.push(ty);
            }
        }
        if mapped.is_empty() {
            return Err("unbound type");
        }
        Ok(mapped)
    }

    /// The declaration-file type of a Luau type.
    fn luau(&mut self, ty: &LuauType) -> Mapped {
        Ok(match ty {
            // An event: `RBXScriptSignal<(BasePart, BasePart)>` is `Signal<BasePart, BasePart>`.
            // A bare `RBXScriptSignal` passes values of any type, which a listener may ignore.
            LuauType::Name(name, args) if name == "RBXScriptSignal" => {
                let mut types = Vec::new();
                for arg in args {
                    let parts = match arg {
                        LuauType::Pack(parts) => parts.as_slice(),
                        other => std::slice::from_ref(other),
                    };
                    for part in parts {
                        if matches!(part, LuauType::Variadic) {
                            return Err("event with arguments of any type");
                        }
                        types.push(self.luau(part)?);
                    }
                }
                if types.is_empty() {
                    "Signal".to_owned()
                } else {
                    format!("Signal<{}>", types.join(", "))
                }
            }
            LuauType::Name(name, args) if name == "RBXScriptConnection" && args.is_empty() => {
                "Connection".to_owned()
            }
            // A callback the engine calls, such as `BindToRenderStep`'s. It must not yield.
            LuauType::Function(function) => {
                if function.params.iter().any(|p| p.variadic) || function.results.len() > 1 {
                    return Err("function type");
                }
                let mut params = Vec::new();
                for param in &function.params {
                    params.push(self.luau(&param.ty)?);
                }
                let ret = match function.results.first() {
                    None => String::new(),
                    Some(LuauType::Pack(parts)) if parts.is_empty() => String::new(),
                    Some(result) => format!(" -> {}", self.luau(result)?),
                };
                format!("fn({}){ret}", params.join(", "))
            }
            LuauType::Name(name, args) if args.is_empty() => match name.as_str() {
                "number" => "Number".to_owned(),
                "string" => "String".to_owned(),
                "boolean" => "Bool".to_owned(),
                "any" => "Unknown".to_owned(),
                "Content" => "String".to_owned(),
                _ if self.datatypes.contains(name) || self.bound.contains(name.as_str()) => {
                    name.clone()
                }
                _ => match name.strip_prefix("Enum") {
                    Some(e) if self.enum_names.contains(e) => {
                        self.enums.insert(e.to_owned());
                        format!("Enum.{e}")
                    }
                    _ => return Err("unbound type"),
                },
            },
            LuauType::Optional(inner) => {
                let inner = self.luau(inner)?;
                if inner.ends_with('?') {
                    inner
                } else {
                    format!("{inner}?")
                }
            }
            LuauType::Array(item) => format!("Array<{}>", self.luau(item)?),
            LuauType::Map(key, value) => {
                format!("Map<{}, {}>", self.luau(key)?, self.luau(value)?)
            }
            LuauType::StringLiteral => "String".to_owned(),
            LuauType::Union(parts) => {
                // Only a union every member of which maps to the same type, possibly with nil.
                let optional = parts.iter().any(|part| is_nil(&part));
                let mut mapped: Option<String> = None;
                for part in parts.iter().filter(|p| !is_nil(p)) {
                    let ty = self.luau(part)?;
                    match &mapped {
                        Some(first) if *first != ty => return Err("union"),
                        _ => mapped = Some(ty),
                    }
                }
                let ty = mapped.ok_or("union")?;
                if optional && !ty.ends_with('?') {
                    format!("{ty}?")
                } else {
                    ty
                }
            }
            _ => return Err("unbound type"),
        })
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

/// Whether `name` is a keyword or a reserved word, neither of which can be a name.
fn is_keyword(name: &str) -> bool {
    SyntaxKind::from_keyword(name).is_some() || mooncake_syntax::is_reserved(name)
}

/// The 64-bit FNV-1a hash, which identifies the dump a file was generated from.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// One form of a function: its parameters and its ` -> T`, if any.
struct Form {
    params: Vec<String>,
    arrow: String,
}

/// The operator a metamethod defines, if mooncake declares that operator.
fn operator(metamethod: &str) -> Option<&'static str> {
    Some(match metamethod {
        "__add" => "+",
        "__sub" | "__unm" => "-",
        "__mul" => "*",
        "__div" => "/",
        "__mod" => "%",
        "__lt" => "<",
        "__le" => "<=",
        _ => return None,
    })
}

fn is_nil(ty: &&LuauType) -> bool {
    matches!(ty, LuauType::Name(name, args) if name == "nil" && args.is_empty())
}

/// A parameter's name: its own, made safe, or a placeholder.
fn param_name(param: &Param, index: usize) -> String {
    match &param.name {
        Some(name) if is_keyword(name) => format!("{name}_"),
        Some(name) => name.clone(),
        None if param.variadic => "values".to_owned(),
        None => format!("arg{}", index + 1),
    }
}

/// The comment listing a class's skipped members, wrapped at 100 columns.
fn write_skipped(out: &mut String, skipped: &[String]) {
    if skipped.is_empty() {
        return;
    }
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
