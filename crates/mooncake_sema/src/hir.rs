//! The high-level IR that name resolution produces (DESIGN.md §6.2).
//!
//! Every name in the HIR is resolved: a use points at a [`DefId`] (an item or member) or a
//! [`LocalId`] (a local of the enclosing body). Member accesses on values (`x.f`) stay unresolved
//! until type checking, because they depend on the receiver's type. Syntax errors and resolution
//! errors leave `Missing` expressions and `Error` types and resolutions behind; the checker treats
//! them as `{error}` and reports nothing more about them.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use mooncake_span::{FileId, Span};

/// Declares an index newtype into one of the HIR's arenas.
macro_rules! index_type {
    ($($(#[$meta:meta])* $name:ident,)*) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u32);

        impl $name {
            pub(crate) fn new(index: usize) -> Self {
                Self(u32::try_from(index).expect("fewer than 2^32 entries in an arena"))
            }

            /// The position in its arena.
            pub fn index(self) -> usize {
                // A u32 always fits in usize on the 32- and 64-bit targets the compiler supports.
                self.0 as usize
            }
        }
    )*};
}

index_type! {
    /// An item or member: a function, class, field, namespace, ….
    DefId,
    /// A [`Body`].
    BodyId,
    /// A local of one body: a parameter, `let` or loop binding.
    LocalId,
    /// An expression of one body.
    ExprId,
    /// A statement of one body.
    StmtId,
}

/// The resolved program: every definition and body from the declaration and source files.
#[derive(Debug, Clone, Default)]
pub struct Hir {
    /// Definitions resolved ahead of time, such as the declaration files', shared by every copy
    /// of this `Hir`; [`Hir::freeze`] moves definitions here. Their ids come first.
    frozen: Arc<Vec<Def>>,
    defs: Vec<Def>,
    bodies: Vec<Body>,
    files: Vec<FileHir>,
    /// Declaration-file functions with several forms, keyed by the first form: every form, in
    /// declaration order.
    overloads: FxHashMap<DefId, Vec<DefId>>,
    /// The built-in types the prelude declares.
    pub lang: LangItems,
}

/// The first segment of the compiler's own modules' paths: `mooncake.datastore`.
pub const SUPPORT_ROOT: &str = "mooncake";

impl Hir {
    /// The item `path` names: a module path followed by the item's name, such as
    /// `["mooncake", "datastore", "DataStoreError"]`.
    pub fn item_at(&self, path: &[String]) -> Option<DefId> {
        let (name, module) = path.split_last()?;
        let file = self
            .files()
            .iter()
            .find(|file| file.module.as_deref() == Some(module))?;
        file.items
            .iter()
            .copied()
            .find(|&item| &self.def(item).name == name)
    }

    /// The forms of a function: itself, or every overload declared with its name (only
    /// declaration files declare overloads).
    pub fn overloads(&self, def: DefId) -> Vec<DefId> {
        self.overloads
            .get(&def)
            .cloned()
            .unwrap_or_else(|| vec![def])
    }

    /// Records `form` as another form of the function `first`.
    pub(crate) fn add_overload(&mut self, first: DefId, form: DefId) {
        self.overloads
            .entry(first)
            .or_insert_with(|| vec![first])
            .push(form);
    }

    /// Returns a definition.
    ///
    /// # Panics
    ///
    /// Panics if `id` belongs to another `Hir`.
    pub fn def(&self, id: DefId) -> &Def {
        match id.index().checked_sub(self.frozen.len()) {
            None => &self.frozen[id.index()],
            Some(index) => &self.defs[index],
        }
    }

    /// Makes the definitions so far shared and immutable, so copies of this `Hir` are cheap.
    /// Later definitions get ids after them.
    pub(crate) fn freeze(&mut self) {
        let mut frozen = std::mem::take(&mut self.frozen);
        Arc::make_mut(&mut frozen).append(&mut self.defs);
        self.frozen = frozen;
    }

    /// The definitions added after the last [`Hir::freeze`]: a source file's own, when the
    /// declaration files were resolved ahead of time.
    pub fn new_defs(&self) -> impl Iterator<Item = (DefId, &Def)> {
        let start = self.frozen.len();
        self.defs
            .iter()
            .enumerate()
            .map(move |(index, def)| (DefId::new(start + index), def))
    }

    /// Returns a body.
    ///
    /// # Panics
    ///
    /// Panics if `id` belongs to another `Hir`.
    pub fn body(&self, id: BodyId) -> &Body {
        &self.bodies[id.index()]
    }

    /// Every body with its id, in creation order.
    pub fn bodies(&self) -> impl Iterator<Item = (BodyId, &Body)> {
        self.bodies
            .iter()
            .enumerate()
            .map(|(index, body)| (BodyId::new(index), body))
    }

    /// Every definition with its id, in creation order.
    pub fn defs(&self) -> impl Iterator<Item = (DefId, &Def)> {
        self.frozen
            .iter()
            .chain(&self.defs)
            .enumerate()
            .map(|(index, def)| (DefId::new(index), def))
    }

    /// The resolved files, in the order they were given.
    pub fn files(&self) -> &[FileHir] {
        &self.files
    }

    /// The definition's name prefixed by its enclosing namespaces and classes, such as
    /// `Enum.Material` or `Point.length`. Methods are named after the class their impl block
    /// targets.
    pub fn path(&self, id: DefId) -> String {
        let def = self.def(id);
        let Some(parent) = def.parent else {
            return def.name.clone();
        };
        let prefix = match &self.def(parent).kind {
            DefKind::Namespace(ns) if ns.global => return def.name.clone(),
            DefKind::Impl(imp) => match imp.target {
                Some(target) => self.path(target),
                None => return def.name.clone(),
            },
            _ => self.path(parent),
        };
        format!("{prefix}.{}", def.name)
    }

    /// Whether a definition is at the top level of its declaration file, or directly in an
    /// `@global` namespace.
    pub fn is_top_level(&self, id: DefId) -> bool {
        self.def(id).parent.is_none_or(
            |parent| matches!(&self.def(parent).kind, DefKind::Namespace(ns) if ns.global),
        )
    }

    /// A definition to change. Changing a frozen one copies the frozen definitions first.
    pub(crate) fn def_mut(&mut self, id: DefId) -> &mut Def {
        match id.index().checked_sub(self.frozen.len()) {
            None => &mut Arc::make_mut(&mut self.frozen)[id.index()],
            Some(index) => &mut self.defs[index],
        }
    }

    pub(crate) fn add_def(&mut self, def: Def) -> DefId {
        self.defs.push(def);
        DefId::new(self.frozen.len() + self.defs.len() - 1)
    }

    pub(crate) fn add_body(&mut self, body: Body) -> BodyId {
        self.bodies.push(body);
        BodyId::new(self.bodies.len() - 1)
    }

    pub(crate) fn add_file(&mut self, file: FileHir) {
        self.files.push(file);
    }

    pub(crate) fn files_mut(&mut self) -> &mut [FileHir] {
        &mut self.files
    }
}

/// The built-in types and functions, declared by the prelude and known to the compiler by name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LangItems {
    pub int: Option<DefId>,
    pub number: Option<DefId>,
    pub string: Option<DefId>,
    pub bool: Option<DefId>,
    pub unit: Option<DefId>,
    pub never: Option<DefId>,
    /// `Unknown`, any value; `is` tests narrow it.
    pub unknown: Option<DefId>,
    pub array: Option<DefId>,
    pub mut_array: Option<DefId>,
    pub map: Option<DefId>,
    pub mut_map: Option<DefId>,
    /// `Result<T, E>` (§3.9).
    pub result: Option<DefId>,
    /// `Ok`, which makes and tests for a successful `Result`.
    pub ok: Option<DefId>,
    /// `Err`, which makes and tests for a failed `Result`.
    pub err: Option<DefId>,
    /// The `panic` function, which lowers to Luau `error`.
    pub panic: Option<DefId>,
    /// `Destroyable`, the interface of everything that holds resources (§3.14).
    pub destroyable: Option<DefId>,
    /// `Scope`, a scope as a value.
    pub scope: Option<DefId>,
    /// `Connection`, the link between an engine event and a listener.
    pub connection: Option<DefId>,
    /// `Signal<..T>`, an engine event.
    pub signal: Option<DefId>,
    /// `Instance`, the root of the engine's object classes.
    pub instance: Option<DefId>,
}

/// How a file takes part in the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileRole {
    /// A `.mc` module: declarations only (Q6).
    Module,
    /// A `.server.mc` script.
    ServerScript,
    /// A `.client.mc` script.
    ClientScript,
    /// A `.d.mc` declaration file.
    Declaration,
}

impl FileRole {
    /// Picks the role from a file name.
    pub fn from_file_name(name: &str) -> Self {
        if name.ends_with(".d.mc") {
            Self::Declaration
        } else if name.ends_with(".server.mc") {
            Self::ServerScript
        } else if name.ends_with(".client.mc") {
            Self::ClientScript
        } else {
            Self::Module
        }
    }

    /// Whether top-level statements are allowed.
    pub fn is_script(self) -> bool {
        matches!(self, Self::ServerScript | Self::ClientScript)
    }
}

/// One resolved file.
#[derive(Debug, Clone)]
pub struct FileHir {
    /// The file.
    pub file: FileId,
    /// Its role.
    pub role: FileRole,
    /// Its top-level items, in source order.
    pub items: Vec<DefId>,
    /// The top-level statements, as one block. Modules have one too when they wrongly contain
    /// statements, so the statements are still resolved.
    pub script: Option<BodyId>,
    /// The script's top-level `let`s that its items can read (Q63): immutable, bound once and
    /// set to a constant. Codegen defines them above the items.
    pub script_consts: Vec<StmtId>,
    /// The path other files import it by (§3.13), for every file under the source directory;
    /// only modules and user declaration files can be imported.
    pub module: Option<Vec<String>>,
    /// Where its Luau sits in the game, if the project places it (§4.9).
    pub location: Option<Location>,
    /// Its imports, in source order.
    pub imports: Vec<Import>,
    /// Whether it's one of the compiler's own modules, such as `mooncake.datastore`.
    pub support: bool,
}

/// Where a file's Luau sits in the game (§4.9).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    /// The instance names from the `DataModel` down: `["ReplicatedStorage", "Shared", "dice"]`.
    pub path: Vec<String>,
    /// The tree of the Rojo project that placed it, numbered in the project's order: requires
    /// within one tree are relative. `None` for a module named by `@require`.
    pub tree: Option<usize>,
}

/// One name an import brings into a file (§3.13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// The name in the importing file.
    pub name: String,
    /// The span of that name in the import.
    pub span: Span,
    /// The module it comes from.
    pub module: FileId,
    /// What it names: an item of the module, or the module itself (a namespace definition).
    pub def: DefId,
}

/// An item or member.
#[derive(Debug, Clone)]
pub struct Def {
    /// The declared name. Impl blocks, constructors and operators have none (empty).
    pub name: String,
    /// The span of the name, or of the whole header for unnamed definitions.
    pub span: Span,
    /// The enclosing namespace, class, interface or impl block.
    pub parent: Option<DefId>,
    /// Whether it's exported.
    pub visibility: Visibility,
    /// What it is.
    pub kind: DefKind,
}

/// `pub` or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Visibility {
    /// Visible in its file only (Q11).
    Private,
    /// Exported with `pub`. Declaration-file members are always public.
    Public,
}

/// What a definition is.
#[derive(Debug, Clone)]
pub enum DefKind {
    /// A function or method, user-written or extern.
    Fn(FnDef),
    /// A class, user-written or extern.
    Class(ClassDef),
    /// An interface.
    Interface(InterfaceDef),
    /// An impl block.
    Impl(ImplDef),
    /// A field of a class: a field declaration, a `let` constructor parameter, or an extern
    /// class's `let`.
    Field(FieldDef),
    /// An `extern let` outside a class.
    Global(GlobalDef),
    /// An `extern namespace`.
    Namespace(NamespaceDef),
    /// A type parameter of an extern class or function.
    TypeParam {
        /// Whether it's a pack, `..T`, standing for any number of types.
        pack: bool,
    },
    /// An extern class's `constructor`.
    Constructor(ConstructorDef),
    /// An extern class's `operator`.
    Operator(OperatorDef),
}

impl DefKind {
    /// Describes the kind for messages: "function", "class", ….
    pub fn describe(&self) -> &'static str {
        match self {
            Self::Fn(f) if f.is_method() => "method",
            Self::Fn(_) => "function",
            Self::Class(_) => "class",
            Self::Interface(_) => "interface",
            Self::Impl(_) => "impl block",
            Self::Field(_) => "field",
            Self::Global(_) => "value",
            Self::Namespace(ns) if ns.module.is_some() => "module",
            Self::Namespace(_) => "namespace",
            Self::TypeParam { .. } => "type parameter",
            Self::Constructor(_) => "constructor",
            Self::Operator(_) => "operator",
        }
    }
}

/// Where a definition came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// A `.mc` file.
    User,
    /// A `.d.mc` declaration file.
    Extern,
}

/// A function or method.
#[derive(Debug, Clone)]
pub struct FnDef {
    /// User-written or extern.
    pub origin: Origin,
    /// Type parameters (extern only).
    pub type_params: Vec<DefId>,
    /// The `self` parameter's span, for methods that take one.
    pub self_param: Option<Span>,
    /// The other parameters.
    pub params: Vec<Param>,
    /// The declared result type; `None` means `Unit`.
    pub ret: Option<TypeRef>,
    /// Whether the signature says `yields` (user) or carries `@yields` (extern).
    pub yields: bool,
    /// `open`, `abstract` or `final`.
    pub modifier: MethodModifier,
    /// Whether it's a `static` member of an extern class.
    pub is_static: bool,
    /// The attributes (extern only).
    pub attrs: Vec<Attr>,
    /// The body, absent for abstract, interface and extern functions.
    pub body: Option<BodyId>,
}

impl FnDef {
    /// Whether it takes a `self` parameter. An extern class's non-`static` members are methods too,
    /// but declaration files don't write `self`, so this is `false` for them.
    pub fn is_method(&self) -> bool {
        self.self_param.is_some()
    }
}

/// A modifier on a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodModifier {
    /// Final, the default.
    None,
    /// `open`.
    Open,
    /// `abstract`.
    Abstract,
    /// `final`, in an override block.
    Final,
}

/// A parameter in a signature.
#[derive(Debug, Clone)]
pub struct Param {
    /// The name.
    pub name: String,
    /// The name's span.
    pub span: Span,
    /// The type.
    pub ty: TypeRef,
    /// Whether it's variadic: `..args: T` (extern only).
    pub variadic: bool,
    /// The default value (extern only).
    pub default: Option<DefaultValue>,
}

/// A literal default value of an extern parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultValue {
    /// Whether it's negated: `= -1`.
    pub negative: bool,
    /// The literal.
    pub value: Literal,
}

/// A class.
#[derive(Debug, Clone)]
pub struct ClassDef {
    /// User-written or extern.
    pub origin: Origin,
    /// `open`, `abstract`, `sealed` or final.
    pub modifier: ClassModifier,
    /// Whether it's `scoped`: each object has a scope, and the class is `Destroyable`.
    pub scoped: bool,
    /// Type parameters (extern only).
    pub type_params: Vec<DefId>,
    /// The superclass as written.
    pub superclass: Option<TypeRef>,
    /// The validated superclass: a class, with no cycle through it.
    pub base: Option<DefId>,
    /// The constructor parameters (user classes).
    pub ctor_params: Vec<CtorParam>,
    /// The fields: `let` constructor parameters first, then field declarations.
    pub fields: Vec<DefId>,
    /// An extern class's members, in source order.
    pub members: Vec<DefId>,
    /// The impl blocks targeting this class.
    pub impls: Vec<DefId>,
    /// The constructor's body: super arguments, field initializers and `init` blocks.
    pub ctor: Option<BodyId>,
    /// The attributes (extern only).
    pub attrs: Vec<Attr>,
}

/// How a class may be extended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClassModifier {
    /// The default: no subclasses.
    Final,
    /// `open`.
    Open,
    /// `abstract`.
    Abstract,
    /// `sealed`.
    Sealed,
}

/// A constructor parameter of a user class.
#[derive(Debug, Clone)]
pub struct CtorParam {
    /// The name.
    pub name: String,
    /// The name's span.
    pub span: Span,
    /// The type.
    pub ty: TypeRef,
    /// The field it declares, when written with `let`.
    pub field: Option<DefId>,
    /// The attributes, such as `@from`.
    pub attrs: Vec<Attr>,
}

/// An interface.
#[derive(Debug, Clone)]
pub struct InterfaceDef {
    /// The interfaces it extends, validated, with the span of each name.
    pub supers: Vec<(DefId, Span)>,
    /// The method signatures.
    pub methods: Vec<DefId>,
}

/// An impl block.
#[derive(Debug, Clone)]
pub struct ImplDef {
    /// The interface or ancestor class in `impl X for C`, with its span. `None` for an inherent
    /// block, or after an error.
    pub contract: Option<(DefId, Span)>,
    /// The class the block adds methods to, `None` after an error.
    pub target: Option<DefId>,
    /// The span of the target's name.
    pub target_span: Span,
    /// The methods.
    pub methods: Vec<DefId>,
    /// Whether the compiler wrote it: the `impl Destroyable` of a scoped class, whose `destroy`
    /// has no body (§3.14).
    pub generated: bool,
}

/// A field.
#[derive(Debug, Clone)]
pub struct FieldDef {
    /// The type.
    pub ty: TypeRef,
    /// Whether it's `let mut`.
    pub mutable: bool,
    /// Whether it's a `static` member of an extern class.
    pub is_static: bool,
    /// The attributes (extern only).
    pub attrs: Vec<Attr>,
}

/// An `extern let` outside a class.
#[derive(Debug, Clone)]
pub struct GlobalDef {
    /// The type.
    pub ty: TypeRef,
    /// Whether it's `let mut`.
    pub mutable: bool,
    /// The attributes.
    pub attrs: Vec<Attr>,
}

/// An `extern namespace`.
#[derive(Debug, Clone)]
pub struct NamespaceDef {
    /// The members, in source order.
    pub members: Vec<DefId>,
    /// For the namespace standing for a module in `import a.b;`, the module.
    pub module: Option<FileId>,
    /// Whether it's `@global`: its members are also reachable without the namespace's name, and
    /// a file's own items may shadow them. Paths leave it out.
    pub global: bool,
    /// The attributes.
    pub attrs: Vec<Attr>,
}

/// An extern class's `constructor`.
#[derive(Debug, Clone)]
pub struct ConstructorDef {
    /// The parameters.
    pub params: Vec<Param>,
    /// The attributes.
    pub attrs: Vec<Attr>,
}

/// An extern class's `operator`.
#[derive(Debug, Clone)]
pub struct OperatorDef {
    /// The operator, `None` after a syntax error.
    pub op: Option<Operator>,
    /// The parameters.
    pub params: Vec<Param>,
    /// The result type.
    pub ret: Option<TypeRef>,
    /// The attributes.
    pub attrs: Vec<Attr>,
}

/// An operator an extern class may declare (Q37).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operator {
    Add,
    /// Subtraction, or negation when it takes no parameters.
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Lt,
    Le,
}

/// An attribute such as `@thread_safety(Safe)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attr {
    /// The name, without `@`.
    pub name: String,
    /// The span of the whole attribute.
    pub span: Span,
    /// The arguments.
    pub args: Vec<AttrArg>,
}

/// An attribute argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrArg {
    /// A path, kept as its segments: `Enum.Material`.
    Path(Vec<String>),
    /// A literal.
    Literal(Literal),
}

/// A type as written in a signature or annotation, with its names resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeRef {
    /// A named type with its arguments: `Array<Int>`.
    Path {
        /// The class, interface or type parameter.
        def: DefId,
        /// The type arguments.
        args: Vec<TypeRef>,
        /// The span of the whole type.
        span: Span,
    },
    /// `T?`.
    Nullable {
        /// `T`.
        inner: Box<TypeRef>,
        /// The span of the whole type.
        span: Span,
    },
    /// `fn(A, B) yields -> R`.
    Fn {
        /// The parameter types. In a declaration file, the last may be a pack spread `..T`.
        params: Vec<TypeRef>,
        /// The result type; `None` means `Unit`.
        ret: Option<Box<TypeRef>>,
        /// Whether it's written `yields`.
        yields: bool,
        /// The span of the whole type.
        span: Span,
    },
    /// `..T`: a type parameter pack, spread into a function type's parameters or an extern
    /// function's result (declaration files only).
    Spread {
        /// The pack.
        def: DefId,
        /// The span of the whole type.
        span: Span,
    },
    /// A type that's missing or failed to resolve. It has been reported.
    Error {
        /// Where the type was expected.
        span: Span,
    },
}

impl TypeRef {
    /// The span of the whole type.
    pub fn span(&self) -> Span {
        match self {
            Self::Path { span, .. }
            | Self::Nullable { span, .. }
            | Self::Fn { span, .. }
            | Self::Spread { span, .. }
            | Self::Error { span } => *span,
        }
    }
}

/// The code of a function, constructor or script.
#[derive(Debug, Clone)]
pub struct Body {
    /// What the body belongs to.
    pub owner: BodyOwner,
    /// The parameters, as locals, in order. For a constructor body these are the constructor
    /// parameters.
    pub params: Vec<LocalId>,
    /// The code.
    pub root: BodyRoot,
    locals: Vec<Local>,
    exprs: Vec<Expr>,
    stmts: Vec<Stmt>,
}

impl Body {
    pub(crate) fn new(owner: BodyOwner) -> Self {
        Self {
            owner,
            params: Vec::new(),
            root: BodyRoot::Missing,
            locals: Vec::new(),
            exprs: Vec::new(),
            stmts: Vec::new(),
        }
    }

    /// Returns a local.
    ///
    /// # Panics
    ///
    /// Panics if `id` belongs to another body.
    pub fn local(&self, id: LocalId) -> &Local {
        &self.locals[id.index()]
    }

    /// Returns an expression.
    ///
    /// # Panics
    ///
    /// Panics if `id` belongs to another body.
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.index()]
    }

    /// Returns a statement.
    ///
    /// # Panics
    ///
    /// Panics if `id` belongs to another body.
    pub fn stmt(&self, id: StmtId) -> &Stmt {
        &self.stmts[id.index()]
    }

    /// Every local with its id, in creation order.
    pub fn locals(&self) -> impl Iterator<Item = (LocalId, &Local)> {
        self.locals
            .iter()
            .enumerate()
            .map(|(index, local)| (LocalId::new(index), local))
    }

    /// Every expression with its id, in creation order.
    pub fn exprs(&self) -> impl Iterator<Item = (ExprId, &Expr)> {
        self.exprs
            .iter()
            .enumerate()
            .map(|(index, expr)| (ExprId::new(index), expr))
    }

    /// Every statement with its id, in creation order.
    pub fn stmts(&self) -> impl Iterator<Item = (StmtId, &Stmt)> {
        self.stmts
            .iter()
            .enumerate()
            .map(|(index, stmt)| (StmtId::new(index), stmt))
    }

    /// Visits `root` and everything inside it, parents before children and in source order.
    /// `visit` returns whether to descend into the node's children.
    pub fn walk(&self, root: ExprId, visit: &mut dyn FnMut(Node) -> bool) {
        if !visit(Node::Expr(root)) {
            return;
        }
        let expr = |id: ExprId, visit: &mut dyn FnMut(Node) -> bool| self.walk(id, visit);
        match &self.expr(root).kind {
            ExprKind::Missing
            | ExprKind::Literal(_)
            | ExprKind::Path { .. }
            | ExprKind::SelfRef
            | ExprKind::Super
            | ExprKind::Break
            | ExprKind::Continue => {}
            ExprKind::String(parts) => {
                for part in parts {
                    if let StrPart::Expr(e) = part {
                        expr(*e, visit);
                    }
                }
            }
            ExprKind::Field { base, .. } => expr(*base, visit),
            ExprKind::Call { callee, args } => {
                expr(*callee, visit);
                for &arg in args {
                    expr(arg, visit);
                }
            }
            ExprKind::Index { base, index } => {
                expr(*base, visit);
                expr(*index, visit);
            }
            ExprKind::Lambda { body, .. } => expr(*body, visit),
            ExprKind::Try(inner)
            | ExprKind::NonNull(inner)
            | ExprKind::Await(inner)
            | ExprKind::Own(inner)
            | ExprKind::Unary { expr: inner, .. }
            | ExprKind::Is { expr: inner, .. } => expr(*inner, visit),
            ExprKind::Binary { lhs, rhs, .. } => {
                expr(*lhs, visit);
                expr(*rhs, visit);
            }
            ExprKind::Range { start, end, .. } => {
                expr(*start, visit);
                expr(*end, visit);
            }
            ExprKind::Array(elems) => {
                for &e in elems {
                    expr(e, visit);
                }
            }
            ExprKind::Block { stmts, tail } => {
                for &stmt in stmts {
                    self.walk_stmt(stmt, visit);
                }
                if let Some(tail) = tail {
                    expr(*tail, visit);
                }
            }
            ExprKind::If {
                cond,
                then,
                else_branch,
            } => {
                expr(*cond, visit);
                expr(*then, visit);
                if let Some(e) = else_branch {
                    expr(*e, visit);
                }
            }
            ExprKind::When { subject, arms } => {
                if let Some(subject) = subject {
                    expr(*subject, visit);
                }
                for arm in arms {
                    for cond in &arm.conds {
                        if let WhenCond::Expr(cond) = cond {
                            expr(*cond, visit);
                        }
                    }
                    expr(arm.body, visit);
                }
            }
            ExprKind::Specialize { subject, arms } => {
                expr(*subject, visit);
                for arm in arms {
                    expr(arm.body, visit);
                }
            }
            ExprKind::Return(value) => {
                if let Some(value) = value {
                    expr(*value, visit);
                }
            }
        }
    }

    /// Visits a statement and everything inside it; see [`Body::walk`].
    pub fn walk_stmt(&self, stmt: StmtId, visit: &mut dyn FnMut(Node) -> bool) {
        if !visit(Node::Stmt(stmt)) {
            return;
        }
        match &self.stmt(stmt).kind {
            StmtKind::Let { init, .. } => self.walk(*init, visit),
            StmtKind::Assign { target, value, .. } => {
                self.walk(*target, visit);
                self.walk(*value, visit);
            }
            StmtKind::While { cond, body } => {
                self.walk(*cond, visit);
                self.walk(*body, visit);
            }
            StmtKind::For { iterable, body, .. } => {
                self.walk(*iterable, visit);
                self.walk(*body, visit);
            }
            StmtKind::Expr(expr) | StmtKind::Defer(expr) => self.walk(*expr, visit),
            StmtKind::Scope { until, body } => {
                if let Some(until) = until {
                    self.walk(*until, visit);
                }
                self.walk(*body, visit);
            }
            StmtKind::On { signal, listener } => {
                self.walk(*signal, visit);
                self.walk(*listener, visit);
            }
        }
    }

    /// The number of expressions, so side tables can be indexed by [`ExprId`].
    pub fn expr_count(&self) -> usize {
        self.exprs.len()
    }

    /// The number of locals, so side tables can be indexed by [`LocalId`].
    pub fn local_count(&self) -> usize {
        self.locals.len()
    }

    pub(crate) fn local_mut(&mut self, id: LocalId) -> &mut Local {
        &mut self.locals[id.index()]
    }

    pub(crate) fn add_local(&mut self, local: Local) -> LocalId {
        self.locals.push(local);
        LocalId::new(self.locals.len() - 1)
    }

    pub(crate) fn add_expr(&mut self, expr: Expr) -> ExprId {
        self.exprs.push(expr);
        ExprId::new(self.exprs.len() - 1)
    }

    pub(crate) fn add_stmt(&mut self, stmt: Stmt) -> StmtId {
        self.stmts.push(stmt);
        StmtId::new(self.stmts.len() - 1)
    }
}

/// What a [`Body`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyOwner {
    /// A function or method.
    Fn(DefId),
    /// A user class's constructor.
    Ctor(DefId),
    /// A file's top-level statements.
    Script(FileId),
}

/// The code of a body.
#[derive(Debug, Clone)]
pub enum BodyRoot {
    /// A function's or script's block.
    Block(ExprId),
    /// A constructor, in the order construction runs it (§3.5).
    Ctor(CtorBody),
    /// Nothing could be lowered.
    Missing,
}

/// The parts of a class's constructor.
#[derive(Debug, Clone)]
pub struct CtorBody {
    /// The `until` of `scoped(until: e)`, evaluated first.
    pub until: Option<ExprId>,
    /// The superclass constructor call `Base(args)`, as a call expression.
    pub super_call: Option<ExprId>,
    /// Each field declaration's initializer, in declaration order.
    pub field_inits: Vec<(DefId, ExprId)>,
    /// The `init` blocks, in order.
    pub inits: Vec<ExprId>,
}

/// A local variable.
#[derive(Debug, Clone)]
pub struct Local {
    /// The name.
    pub name: String,
    /// The binding's span.
    pub span: Span,
    /// Whether it's `let mut`.
    pub mutable: bool,
    /// How it was bound.
    pub kind: LocalKind,
    /// Whether a lambda that doesn't declare it assigns it. Such a local is never smart cast,
    /// because the lambda may run at any time.
    pub assigned_by_lambda: bool,
}

/// How a [`Local`] was bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LocalKind {
    /// A function parameter.
    Param,
    /// A constructor parameter.
    CtorParam,
    /// A `let`.
    Let,
    /// A `for` binding.
    For,
    /// A lambda's parameter.
    LambdaParam,
}

/// An expression with its span.
#[derive(Debug, Clone)]
pub struct Expr {
    /// What it is.
    pub kind: ExprKind,
    /// The source it came from.
    pub span: Span,
}

/// A resolved name in value position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Res {
    /// A local of the enclosing body.
    Local(LocalId),
    /// An item or member: a function, class (constructor or static access), global, ….
    Def(DefId),
    /// A constant top-level `let` of the file's script, read from one of its items (Q63).
    ScriptConst {
        /// The script body.
        script: BodyId,
        /// The `let`'s local in it.
        local: LocalId,
    },
    /// The name failed to resolve, which has been reported.
    Error,
}

/// What an expression is.
#[derive(Debug, Clone)]
pub enum ExprKind {
    /// A missing or unparsable expression, already reported.
    Missing,
    /// A literal.
    Literal(Literal),
    /// A string with interpolations.
    String(Vec<StrPart>),
    /// A resolved name, or a namespace member such as `math.pi`.
    Path {
        /// What the name refers to.
        res: Res,
        /// Turbofish type arguments on a namespace function.
        type_args: Vec<TypeRef>,
    },
    /// `self`.
    SelfRef,
    /// `super`, only as the receiver of `super.m(…)`.
    Super,
    /// `base.name` or `base?.name`, resolved by the checker.
    Field {
        /// The receiver.
        base: ExprId,
        /// The member's name.
        name: String,
        /// The member name's span.
        name_span: Span,
        /// Whether it's `?.`.
        safe: bool,
        /// Turbofish type arguments: `::<T>`.
        type_args: Vec<TypeRef>,
    },
    /// `callee(args)`.
    Call {
        /// The called expression.
        callee: ExprId,
        /// The arguments.
        args: Vec<ExprId>,
    },
    /// `base[index]`.
    Index {
        /// The indexed expression.
        base: ExprId,
        /// The index.
        index: ExprId,
    },
    /// `expr?`.
    Try(ExprId),
    /// `expr!!`.
    NonNull(ExprId),
    /// `-x` or `!x`.
    Unary {
        /// The operator.
        op: UnaryOp,
        /// The operand.
        expr: ExprId,
    },
    /// `await call`.
    Await(ExprId),
    /// `own e`.
    Own(ExprId),
    /// `a op b`.
    Binary {
        /// The operator.
        op: BinaryOp,
        /// The left operand.
        lhs: ExprId,
        /// The right operand.
        rhs: ExprId,
    },
    /// `a..b` or `a..=b`.
    Range {
        /// The start.
        start: ExprId,
        /// The end.
        end: ExprId,
        /// Whether it's `..=`.
        inclusive: bool,
    },
    /// `x is T` or `x !is T`.
    Is {
        /// The tested value.
        expr: ExprId,
        /// The tested type.
        ty: TypeRef,
        /// Whether it's `!is`.
        negated: bool,
    },
    /// `[a, b]`.
    Array(Vec<ExprId>),
    /// `{ statements tail }`.
    Block {
        /// The statements.
        stmts: Vec<StmtId>,
        /// The final expression, the block's value.
        tail: Option<ExprId>,
    },
    /// `if cond { … } else …`.
    If {
        /// The condition.
        cond: ExprId,
        /// The `then` block.
        then: ExprId,
        /// The `else` block or `if`.
        else_branch: Option<ExprId>,
    },
    /// `when [subject] { arms }`.
    When {
        /// The subject.
        subject: Option<ExprId>,
        /// The arms.
        arms: Vec<WhenArm>,
    },
    /// `specialize subject { arms }`.
    Specialize {
        /// The subject.
        subject: ExprId,
        /// The arms; the `else` arm has no type.
        arms: Vec<SpecializeArm>,
    },
    /// `return [value]`.
    Return(Option<ExprId>),
    /// `break`.
    Break,
    /// `continue`.
    Continue,
    /// `|params| body`.
    Lambda {
        /// The parameters, locals of the enclosing body.
        params: Vec<LambdaParam>,
        /// The declared result type.
        ret: Option<TypeRef>,
        /// The body.
        body: ExprId,
    },
}

/// A parameter of a lambda.
#[derive(Debug, Clone)]
pub struct LambdaParam {
    /// The parameter's local.
    pub local: LocalId,
    /// Its declared type, when written.
    pub ty: Option<TypeRef>,
}

/// A literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    /// An integer, as written: `1_000`, `0xFF`.
    Int(String),
    /// A number, as written: `1.5e3`.
    Number(String),
    /// A string without interpolation (attribute arguments and default values).
    String(String),
    /// `true` or `false`.
    Bool(bool),
    /// `nil`.
    Nil,
}

/// A piece of a string literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrPart {
    /// Text, with escapes decoded.
    Text(String),
    /// An interpolated expression.
    Expr(ExprId),
}

/// A prefix operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    /// `-`.
    Neg,
    /// `!`.
    Not,
}

/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `?:`.
    Elvis,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl BinaryOp {
    /// The operator as written.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Or => "||",
            Self::And => "&&",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Elvis => "?:",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
        }
    }
}

/// An arm of a `when`.
#[derive(Debug, Clone)]
pub struct WhenArm {
    /// The conditions, or'ed.
    pub conds: Vec<WhenCond>,
    /// The body.
    pub body: ExprId,
}

/// A condition of a `when` arm.
#[derive(Debug, Clone)]
pub enum WhenCond {
    /// `else`.
    Else,
    /// `is T` or `!is T`.
    Is {
        /// The type.
        ty: TypeRef,
        /// Whether it's `!is`.
        negated: bool,
    },
    /// A value compared with the subject, or a condition when there's no subject. `nil` is a
    /// literal here.
    Expr(ExprId),
}

/// An arm of a `specialize`.
#[derive(Debug, Clone)]
pub struct SpecializeArm {
    /// The target type, `None` for the `else` arm.
    pub ty: Option<TypeRef>,
    /// The body.
    pub body: ExprId,
}

/// A statement with its span.
#[derive(Debug, Clone)]
pub struct Stmt {
    /// What it is.
    pub kind: StmtKind,
    /// The source it came from.
    pub span: Span,
}

/// What a statement is.
#[derive(Debug, Clone)]
pub enum StmtKind {
    /// `let [mut] x [: T] = value;`.
    Let {
        /// The bound local.
        local: LocalId,
        /// The annotation.
        ty: Option<TypeRef>,
        /// The initializer.
        init: ExprId,
    },
    /// `place op= value;`.
    Assign {
        /// The assigned place.
        target: ExprId,
        /// The operator.
        op: AssignOp,
        /// The value.
        value: ExprId,
    },
    /// `while cond { … }`.
    While {
        /// The condition.
        cond: ExprId,
        /// The body block.
        body: ExprId,
    },
    /// `for pat in iterable { … }`.
    For {
        /// The bound locals.
        pat: ForPat,
        /// The iterated expression.
        iterable: ExprId,
        /// The body block.
        body: ExprId,
    },
    /// An expression evaluated for its effect.
    Expr(ExprId),
    /// `scope { … }` or `scope(until: e) { … }`.
    Scope {
        /// The instance whose destruction ends the scope.
        until: Option<ExprId>,
        /// The block.
        body: ExprId,
    },
    /// `on signal |params| { … }`.
    On {
        /// The event.
        signal: ExprId,
        /// The listener, a lambda.
        listener: ExprId,
    },
    /// `defer { … }`, whose block is a lambda without parameters.
    Defer(ExprId),
}

/// An assignment operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssignOp {
    /// `=`.
    Assign,
    /// `+=`.
    Add,
    /// `-=`.
    Sub,
    /// `*=`.
    Mul,
    /// `/=`.
    Div,
    /// `%=`.
    Rem,
}

/// The binding of a `for` loop.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ForPat {
    /// `for x in …`.
    Single(LocalId),
    /// `for (a, b) in …`, with however many names were written. Whether the iterable yields
    /// that many values is up to the type checker.
    Tuple(Vec<LocalId>),
    /// No name, which the parser reported.
    Missing,
}

/// A node visited by [`Body::walk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Node {
    Expr(ExprId),
    Stmt(StmtId),
}
