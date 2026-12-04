//! Typed views over the lossless syntax tree (Q22).
//!
//! Each node type wraps a [`SyntaxNode`] of one [`SyntaxKind`] and offers accessors for its parts.
//! A tree with syntax errors can lack any part, so accessors return `Option`s and iterators; the
//! parser has already reported whatever is missing.

use rowan::NodeOrToken;

use crate::{SyntaxKind, SyntaxNode, SyntaxToken};

/// A typed view of one kind of syntax node.
pub trait AstNode: Sized {
    /// Whether a node of `kind` can be viewed as `Self`.
    fn can_cast(kind: SyntaxKind) -> bool;

    /// Views `node` as `Self`, if it has the right kind.
    fn cast(node: SyntaxNode) -> Option<Self>;

    /// Returns the underlying syntax node.
    fn syntax(&self) -> &SyntaxNode;
}

/// Declares one wrapper struct per node kind, each named after its kind.
macro_rules! nodes {
    ($($(#[$meta:meta])* $name:ident,)*) => {$(
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(SyntaxNode);

        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool {
                kind == SyntaxKind::$name
            }

            fn cast(node: SyntaxNode) -> Option<Self> {
                Self::can_cast(node.kind()).then(|| Self(node))
            }

            fn syntax(&self) -> &SyntaxNode {
                &self.0
            }
        }
    )*};
}

/// Declares an enum over several node types, each variant named after its type.
macro_rules! node_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant($variant),)*
        }

        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool {
                matches!(kind, $(SyntaxKind::$variant)|*)
            }

            fn cast(node: SyntaxNode) -> Option<Self> {
                match node.kind() {
                    $(SyntaxKind::$variant => Some(Self::$variant($variant(node))),)*
                    _ => None,
                }
            }

            fn syntax(&self) -> &SyntaxNode {
                match self {
                    $(Self::$variant(node) => &node.0,)*
                }
            }
        }
    };
}

nodes! {
    /// The root of a file.
    SourceFile,
    /// The name a declaration introduces.
    Name,
    /// A name used in an expression.
    NameRef,
    /// `a.b.c` in a type or header.
    Path,
    /// `@name(args)`.
    Attr,
    /// `@require("…")` at the top of a declaration file.
    FileAttr,
    /// `import a.b.C;`, `import a.b.{C, d};` or `import a.b;`.
    Import,
    /// `{C, d}` at the end of an import.
    ImportList,
    /// `<T, U>` declaring type parameters.
    TypeParamList,
    /// One declared type parameter.
    TypeParam,

    /// `fn name(params) -> T { … }`, also a method or an interface signature.
    FnDecl,
    /// `(self, a: T, …)`.
    ParamList,
    /// `self` as a parameter.
    SelfParam,
    /// `name: T`, in a declaration file also `..name: T = default`.
    Param,
    /// `= literal` after a declaration-file parameter.
    DefaultValue,
    /// `-> T`.
    RetType,
    /// `class Name(params) : Base(args) { … }`.
    ClassDecl,
    /// `(a: T, pub let b: U)` after a class name.
    CtorParamList,
    /// One constructor parameter, which declares a field when written with `let`.
    CtorParam,
    /// `: Base(args)`.
    SuperCall,
    /// `{ fields and init blocks }`.
    ClassBody,
    /// `let name: T = value;` in a class body.
    FieldDecl,
    /// `init { … }`.
    InitBlock,
    /// `interface Name : Supers { … }`.
    InterfaceDecl,
    /// `: A, B` after an interface name.
    InterfaceSupers,
    /// `impl [Contract for] Target { … }`.
    ImplBlock,

    /// `extern class Name<T> : Super { … }`.
    ExternClass,
    /// `extern fn name<T>(params) -> T;`.
    ExternFn,
    /// `extern let name: T;`.
    ExternLet,
    /// `extern namespace Name { … }`.
    ExternNamespace,
    /// `constructor(params);`.
    ExternConstructor,
    /// `operator + (params) -> T;`.
    ExternOperator,

    /// `{ statements tail }`.
    Block,
    /// `let [mut] name [: T] = value;`.
    LetStmt,
    /// `place op= value;`.
    AssignStmt,
    /// `while cond { … }`.
    WhileStmt,
    /// `for pat in iterable { … }`.
    ForStmt,
    /// `(a, b)` in a `for`.
    TuplePat,
    /// An expression followed by `;`, or a block-like expression on its own.
    ExprStmt,
    /// `scope [(until: e)] { … }`.
    ScopeStmt,
    /// `(until: e)` after `scope` or `scoped`.
    UntilClause,
    /// `on signal |params| { … }`.
    OnStmt,
    /// `defer { … }`.
    DeferStmt,

    /// A number, `true`, `false` or `nil`.
    Literal,
    /// A string with its interpolations.
    StringLit,
    /// `${ expr }` in a string.
    Interp,
    /// `$name` in a string.
    ShortInterp,
    /// `self`.
    SelfExpr,
    /// `super`.
    SuperExpr,
    /// `(expr)`.
    ParenExpr,
    /// `[a, b]`.
    ArrayLit,
    /// `if cond { … } else …`.
    IfExpr,
    /// `when [subject] { arms }`.
    WhenExpr,
    /// `conds => body`.
    WhenArm,
    /// One condition of a `when` arm.
    WhenCond,
    /// `specialize subject { arms }`.
    SpecializeExpr,
    /// `is T => body` or `else => body`.
    SpecializeArm,
    /// `return [value]`.
    ReturnExpr,
    /// `break`.
    BreakExpr,
    /// `continue`.
    ContinueExpr,
    /// `base.name`.
    FieldExpr,
    /// `base?.name`.
    SafeFieldExpr,
    /// `callee(args)`.
    CallExpr,
    /// `(a, b)` after a callee.
    ArgList,
    /// `base[index]`.
    IndexExpr,
    /// `expr?`.
    TryExpr,
    /// `expr!!`.
    NonNullExpr,
    /// `::<T>` after a method name.
    TypeArgList,
    /// `-x` or `!x`.
    PrefixExpr,
    /// `await call`.
    AwaitExpr,
    /// `own e`.
    OwnExpr,
    /// `a op b`.
    BinExpr,
    /// `a..b` or `a..=b`.
    RangeExpr,
    /// `x is T` or `x !is T`.
    IsExpr,
    /// `|params| body`.
    LambdaExpr,
    /// The parameters of a lambda.
    LambdaParamList,
    /// `name` or `name: T` in a lambda's parameters.
    LambdaParam,

    /// `a.B<T>`.
    PathType,
    /// `<T, U>` after a type path.
    GenericArgList,
    /// `T?`.
    NullableType,
    /// `(T)`.
    ParenType,
    /// `fn(A) yields -> R`.
    FnType,
    /// `(A, B)` of a function type.
    FnTypeParamList,
    /// `..T` in a declaration file.
    SpreadType,
}

node_enum! {
    /// An item of a `.mc` file.
    Item {
        FnDecl,
        ClassDecl,
        InterfaceDecl,
        ImplBlock,
    }
}

node_enum! {
    /// A declaration in a `.d.mc` file, at the top level or inside a class or namespace.
    Extern {
        ExternClass,
        ExternFn,
        ExternLet,
        ExternNamespace,
        ExternConstructor,
        ExternOperator,
    }
}

node_enum! {
    /// A statement.
    Stmt {
        LetStmt,
        AssignStmt,
        WhileStmt,
        ForStmt,
        ExprStmt,
        ScopeStmt,
        OnStmt,
        DeferStmt,
    }
}

node_enum! {
    /// An expression.
    Expr {
        Literal,
        StringLit,
        NameRef,
        SelfExpr,
        SuperExpr,
        ParenExpr,
        ArrayLit,
        Block,
        IfExpr,
        WhenExpr,
        SpecializeExpr,
        ReturnExpr,
        BreakExpr,
        ContinueExpr,
        FieldExpr,
        SafeFieldExpr,
        CallExpr,
        IndexExpr,
        TryExpr,
        NonNullExpr,
        PrefixExpr,
        AwaitExpr,
        OwnExpr,
        BinExpr,
        RangeExpr,
        IsExpr,
        LambdaExpr,
    }
}

node_enum! {
    /// A type.
    Type {
        PathType,
        NullableType,
        ParenType,
        FnType,
        SpreadType,
    }
}

/// An entry of a [`ParamList`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AnyParam {
    /// `self`.
    SelfParam(SelfParam),
    /// `name: T`.
    Param(Param),
}

/// An entry of a [`Block`]: a statement, or an expression without `;` (the tail, unless a syntax
/// error left more than one).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BlockItem {
    /// A statement.
    Stmt(Stmt),
    /// An expression without `;`.
    Expr(Expr),
}

/// A piece of a [`StringLit`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StringPart {
    /// Literal text.
    Text(SyntaxToken),
    /// An escape such as `\n`.
    Escape(SyntaxToken),
    /// `${ expr }`.
    Interp(Interp),
    /// `$name`.
    ShortInterp(ShortInterp),
}

/// An argument of an [`Attr`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AttrArg {
    /// A path such as `ReadSafe` or `Enum.Material`.
    Path(Path),
    /// A literal.
    Literal(Expr),
}

// ---- helpers --------------------------------------------------------------------------------

fn child<N: AstNode>(node: &SyntaxNode) -> Option<N> {
    node.children().find_map(N::cast)
}

fn children<N: AstNode>(node: &SyntaxNode) -> impl Iterator<Item = N> + use<N> {
    node.children().filter_map(N::cast)
}

fn tokens(node: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> + use<> {
    node.children_with_tokens()
        .filter_map(NodeOrToken::into_token)
}

fn token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    tokens(node).find(|t| t.kind() == kind)
}

fn has_token(node: &SyntaxNode, kind: SyntaxKind) -> bool {
    token(node, kind).is_some()
}

/// The children of `node` of type `N` that come after its first `kind` token.
fn children_after<N: AstNode>(node: &SyntaxNode, kind: SyntaxKind) -> impl Iterator<Item = N> {
    node.children_with_tokens()
        .skip_while(move |element| element.kind() != kind)
        .filter_map(|element| element.into_node().and_then(N::cast))
}

/// The children of `node` of type `N` that come before its first `kind` token.
fn children_before<N: AstNode>(node: &SyntaxNode, kind: SyntaxKind) -> impl Iterator<Item = N> {
    node.children_with_tokens()
        .take_while(move |element| element.kind() != kind)
        .filter_map(|element| element.into_node().and_then(N::cast))
}

/// The expression and block of `while cond { … }` and `for pat in iter { … }`. The body is the last
/// block child; the expression is the first expression child that isn't that block.
fn expr_and_body(node: &SyntaxNode) -> (Option<Expr>, Option<Block>) {
    let body = node.children().filter_map(Block::cast).last();
    let expr =
        children::<Expr>(node).find(|e| body.as_ref().is_none_or(|b| e.syntax() != b.syntax()));
    (expr, body)
}

// ---- shared pieces --------------------------------------------------------------------------

impl SourceFile {
    /// The items, in source order.
    pub fn items(&self) -> impl Iterator<Item = Item> + use<> {
        children(&self.0)
    }

    /// The top-level statements, in source order.
    pub fn stmts(&self) -> impl Iterator<Item = Stmt> + use<> {
        children(&self.0)
    }

    /// The extern declarations: a declaration file's content, or misplaced ones in a `.mc` file.
    pub fn externs(&self) -> impl Iterator<Item = Extern> + use<> {
        children(&self.0)
    }

    /// The imports, in source order.
    pub fn imports(&self) -> impl Iterator<Item = Import> + use<> {
        children(&self.0)
    }

    /// The attributes at the top of a declaration file, which apply to the whole file.
    pub fn file_attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children::<FileAttr>(&self.0).filter_map(|attr| child(&attr.0))
    }
}

impl Name {
    /// The identifier, or the keyword misused as a name.
    pub fn token(&self) -> Option<SyntaxToken> {
        tokens(&self.0).next()
    }

    /// The name's text, empty if it's missing.
    pub fn text(&self) -> String {
        self.token()
            .map(|t| t.text().to_owned())
            .unwrap_or_default()
    }
}

impl NameRef {
    /// The identifier.
    pub fn token(&self) -> Option<SyntaxToken> {
        tokens(&self.0).next()
    }

    /// The name's text.
    pub fn text(&self) -> String {
        self.token()
            .map(|t| t.text().to_owned())
            .unwrap_or_default()
    }
}

impl Path {
    /// The identifiers, in order.
    pub fn segments(&self) -> impl Iterator<Item = SyntaxToken> + use<> {
        tokens(&self.0).filter(|t| t.kind() == SyntaxKind::Ident)
    }
}

impl Import {
    /// The dotted path after `import`: a module, or a module and an item.
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }

    /// The names in braces after the module, for `import a.b.{C, d};`.
    pub fn list(&self) -> Option<ImportList> {
        child(&self.0)
    }
}

impl ImportList {
    /// The imported names, in order.
    pub fn names(&self) -> impl Iterator<Item = Name> + use<> {
        children(&self.0)
    }
}

impl Attr {
    /// The attribute's name, an identifier or a keyword such as `yields`.
    pub fn name(&self) -> Option<SyntaxToken> {
        tokens(&self.0).find(|t| t.kind() != SyntaxKind::At && !t.kind().is_trivia())
    }

    /// The arguments in parentheses.
    pub fn args(&self) -> impl Iterator<Item = AttrArg> + use<> {
        self.0
            .children()
            .find(|n| n.kind() == SyntaxKind::AttrArgList)
            .into_iter()
            .flat_map(|list| list.children())
            .filter_map(|node| match Path::cast(node.clone()) {
                Some(path) => Some(AttrArg::Path(path)),
                None => Expr::cast(node).map(AttrArg::Literal),
            })
    }
}

impl TypeParamList {
    /// The declared parameters.
    pub fn params(&self) -> impl Iterator<Item = TypeParam> + use<> {
        children(&self.0)
    }
}

impl TypeParam {
    /// The parameter's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// Whether it's a pack, `..T`, standing for any number of types.
    pub fn is_pack(&self) -> bool {
        has_token(&self.0, SyntaxKind::DotDot)
    }
}

// ---- items ----------------------------------------------------------------------------------

impl FnDecl {
    /// Whether the declaration carries the modifier or keyword `kind`, such as `PubKw` or
    /// `YieldsKw`.
    pub fn has(&self, kind: SyntaxKind) -> bool {
        has_token(&self.0, kind)
    }

    /// The function's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// Type parameters, which `.mc` files reject.
    pub fn type_params(&self) -> Option<TypeParamList> {
        child(&self.0)
    }

    /// The parameter list.
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }

    /// The declared result type.
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }

    /// The body, absent for abstract and interface methods.
    pub fn body(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl ParamList {
    /// The parameters, `self` included, in order.
    pub fn entries(&self) -> impl Iterator<Item = AnyParam> + use<> {
        self.0.children().filter_map(|node| match node.kind() {
            SyntaxKind::SelfParam => Some(AnyParam::SelfParam(SelfParam(node))),
            SyntaxKind::Param => Some(AnyParam::Param(Param(node))),
            _ => None,
        })
    }
}

impl Param {
    /// The parameter's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The parameter's type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }

    /// Whether it's variadic: `..args: T`.
    pub fn is_variadic(&self) -> bool {
        has_token(&self.0, SyntaxKind::DotDot)
    }

    /// The default value of a declaration-file parameter.
    pub fn default_value(&self) -> Option<DefaultValue> {
        child(&self.0)
    }
}

impl DefaultValue {
    /// Whether the literal is negated: `= -1`.
    pub fn is_negative(&self) -> bool {
        has_token(&self.0, SyntaxKind::Minus)
    }

    /// The literal.
    pub fn literal(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl RetType {
    /// The result type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ClassDecl {
    /// Whether the declaration carries the modifier `kind`, such as `PubKw` or `SealedKw`.
    pub fn has(&self, kind: SyntaxKind) -> bool {
        has_token(&self.0, kind)
    }

    /// The class's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// Type parameters, which `.mc` files reject.
    pub fn type_params(&self) -> Option<TypeParamList> {
        child(&self.0)
    }

    /// The constructor parameters.
    pub fn ctor_params(&self) -> impl Iterator<Item = CtorParam> + use<> {
        child::<CtorParamList>(&self.0)
            .into_iter()
            .flat_map(|list| children(&list.0))
    }

    /// `(until: e)` after `scoped`.
    pub fn until(&self) -> Option<UntilClause> {
        child(&self.0)
    }

    /// `: Base(args)`.
    pub fn super_call(&self) -> Option<SuperCall> {
        child(&self.0)
    }

    /// The `{ … }` body.
    pub fn body(&self) -> Option<ClassBody> {
        child(&self.0)
    }
}

impl CtorParam {
    /// Whether the parameter carries `kind`: `PubKw`, `LetKw` or `MutKw`.
    pub fn has(&self, kind: SyntaxKind) -> bool {
        has_token(&self.0, kind)
    }

    /// The attributes, such as `@from`.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// The parameter's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The parameter's type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl SuperCall {
    /// The superclass.
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }

    /// The constructor arguments, absent if the parentheses are missing.
    pub fn args(&self) -> Option<ArgList> {
        child(&self.0)
    }
}

impl ClassBody {
    /// The field declarations.
    pub fn fields(&self) -> impl Iterator<Item = FieldDecl> + use<> {
        children(&self.0)
    }

    /// The `init` blocks.
    pub fn init_blocks(&self) -> impl Iterator<Item = InitBlock> + use<> {
        children(&self.0)
    }
}

impl FieldDecl {
    /// Whether the field carries `kind`: `PubKw` or `MutKw`.
    pub fn has(&self, kind: SyntaxKind) -> bool {
        has_token(&self.0, kind)
    }

    /// The field's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The field's type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }

    /// The initializer.
    pub fn init(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl InitBlock {
    /// The block.
    pub fn body(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl InterfaceDecl {
    /// Whether the declaration carries `kind`, such as `PubKw`.
    pub fn has(&self, kind: SyntaxKind) -> bool {
        has_token(&self.0, kind)
    }

    /// The interface's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The interfaces it extends.
    pub fn supers(&self) -> impl Iterator<Item = Path> + use<> {
        child::<InterfaceSupers>(&self.0)
            .into_iter()
            .flat_map(|supers| children(&supers.0))
    }

    /// The method signatures.
    pub fn methods(&self) -> impl Iterator<Item = FnDecl> + use<> {
        children(&self.0)
    }
}

impl ImplBlock {
    /// `I` or `Base` in `impl I for C`, absent in an inherent block.
    pub fn contract(&self) -> Option<Path> {
        if has_token(&self.0, SyntaxKind::ForKw) {
            children_before(&self.0, SyntaxKind::ForKw).next()
        } else {
            None
        }
    }

    /// The class the block adds methods to.
    pub fn target(&self) -> Option<Path> {
        if has_token(&self.0, SyntaxKind::ForKw) {
            children_after(&self.0, SyntaxKind::ForKw).next()
        } else {
            child(&self.0)
        }
    }

    /// The methods.
    pub fn methods(&self) -> impl Iterator<Item = FnDecl> + use<> {
        children(&self.0)
    }
}

// ---- declaration files ----------------------------------------------------------------------

impl ExternClass {
    /// The attributes, such as `@creatable`.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// The class's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The type parameters.
    pub fn type_params(&self) -> Option<TypeParamList> {
        child(&self.0)
    }

    /// The superclass.
    pub fn superclass(&self) -> Option<Type> {
        child(&self.0)
    }

    /// The members.
    pub fn members(&self) -> impl Iterator<Item = Extern> + use<> {
        children(&self.0)
    }
}

impl ExternFn {
    /// The attributes, such as `@yields`.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// Whether it's a `static` class member.
    pub fn is_static(&self) -> bool {
        has_token(&self.0, SyntaxKind::StaticKw)
    }

    /// The function's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The type parameters.
    pub fn type_params(&self) -> Option<TypeParamList> {
        child(&self.0)
    }

    /// The parameter list.
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }

    /// The result type.
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
}

impl ExternLet {
    /// The attributes.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// Whether it's a `static` class member.
    pub fn is_static(&self) -> bool {
        has_token(&self.0, SyntaxKind::StaticKw)
    }

    /// Whether it's `let mut`.
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, SyntaxKind::MutKw)
    }

    /// The name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ExternNamespace {
    /// The attributes.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// The namespace's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The members.
    pub fn members(&self) -> impl Iterator<Item = Extern> + use<> {
        children(&self.0)
    }
}

impl ExternConstructor {
    /// The attributes.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// The parameter list.
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }
}

impl ExternOperator {
    /// The attributes.
    pub fn attrs(&self) -> impl Iterator<Item = Attr> + use<> {
        children(&self.0)
    }

    /// The operator token, such as `+`.
    pub fn op(&self) -> Option<SyntaxToken> {
        tokens(&self.0).find(|t| {
            matches!(
                t.kind(),
                SyntaxKind::Plus
                    | SyntaxKind::Minus
                    | SyntaxKind::Star
                    | SyntaxKind::Slash
                    | SyntaxKind::Percent
                    | SyntaxKind::EqEq
                    | SyntaxKind::Lt
                    | SyntaxKind::LtEq
            )
        })
    }

    /// The parameter list.
    pub fn param_list(&self) -> Option<ParamList> {
        child(&self.0)
    }

    /// The result type.
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
}

// ---- statements -----------------------------------------------------------------------------

impl Block {
    /// The statements and unterminated expressions, in order.
    pub fn items(&self) -> impl Iterator<Item = BlockItem> + use<> {
        self.0
            .children()
            .filter_map(|node| match Stmt::cast(node.clone()) {
                Some(stmt) => Some(BlockItem::Stmt(stmt)),
                None => Expr::cast(node).map(BlockItem::Expr),
            })
    }
}

impl LetStmt {
    /// Whether it's `let mut`.
    pub fn is_mut(&self) -> bool {
        has_token(&self.0, SyntaxKind::MutKw)
    }

    /// The bound name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The annotated type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }

    /// The initializer.
    pub fn init(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl AssignStmt {
    /// The assigned place.
    pub fn target(&self) -> Option<Expr> {
        children(&self.0).next()
    }

    /// The operator: `=`, `+=`, ….
    pub fn op(&self) -> Option<SyntaxToken> {
        tokens(&self.0).find(|t| {
            matches!(
                t.kind(),
                SyntaxKind::Eq
                    | SyntaxKind::PlusEq
                    | SyntaxKind::MinusEq
                    | SyntaxKind::StarEq
                    | SyntaxKind::SlashEq
                    | SyntaxKind::PercentEq
            )
        })
    }

    /// The assigned value.
    pub fn value(&self) -> Option<Expr> {
        let op = self.op()?.kind();
        children_after(&self.0, op).next()
    }
}

impl WhileStmt {
    /// The condition.
    pub fn condition(&self) -> Option<Expr> {
        expr_and_body(&self.0).0
    }

    /// The loop body.
    pub fn body(&self) -> Option<Block> {
        expr_and_body(&self.0).1
    }
}

impl ForStmt {
    /// The bound name of `for x in …`.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The `(a, b)` pattern of `for (a, b) in …`.
    pub fn tuple(&self) -> Option<TuplePat> {
        child(&self.0)
    }

    /// The iterated expression.
    pub fn iterable(&self) -> Option<Expr> {
        expr_and_body(&self.0).0
    }

    /// The loop body.
    pub fn body(&self) -> Option<Block> {
        expr_and_body(&self.0).1
    }
}

impl TuplePat {
    /// The bound names.
    pub fn names(&self) -> impl Iterator<Item = Name> + use<> {
        children(&self.0)
    }
}

impl ExprStmt {
    /// The expression.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ScopeStmt {
    /// `(until: e)`, for a scope that outlives the block.
    pub fn until(&self) -> Option<UntilClause> {
        child(&self.0)
    }

    /// The block.
    pub fn body(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl UntilClause {
    /// The instance whose destruction ends the scope.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl OnStmt {
    /// The event.
    pub fn signal(&self) -> Option<Expr> {
        let listener = self.listener();
        children::<Expr>(&self.0)
            .find(|e| listener.as_ref().is_none_or(|l| e.syntax() != l.syntax()))
    }

    /// The listener, a lambda whose body is a block.
    pub fn listener(&self) -> Option<LambdaExpr> {
        children(&self.0).last()
    }
}

impl DeferStmt {
    /// The block run when the scope ends.
    pub fn body(&self) -> Option<Block> {
        child(&self.0)
    }
}

// ---- expressions ----------------------------------------------------------------------------

impl Literal {
    /// The literal's token: a number, `true`, `false` or `nil`.
    pub fn token(&self) -> Option<SyntaxToken> {
        tokens(&self.0).next()
    }
}

impl StringLit {
    /// The text, escapes and interpolations between the quotes.
    pub fn parts(&self) -> impl Iterator<Item = StringPart> + use<> {
        self.0
            .children_with_tokens()
            .filter_map(|element| match element {
                NodeOrToken::Token(t) => match t.kind() {
                    SyntaxKind::StrText => Some(StringPart::Text(t)),
                    SyntaxKind::Escape => Some(StringPart::Escape(t)),
                    _ => None,
                },
                NodeOrToken::Node(n) => match n.kind() {
                    SyntaxKind::Interp => Some(StringPart::Interp(Interp(n))),
                    SyntaxKind::ShortInterp => Some(StringPart::ShortInterp(ShortInterp(n))),
                    _ => None,
                },
            })
    }
}

impl Interp {
    /// The interpolated expression.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ShortInterp {
    /// The interpolated name or `self`.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ParenExpr {
    /// The inner expression.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ArrayLit {
    /// The elements.
    pub fn elements(&self) -> impl Iterator<Item = Expr> + use<> {
        children(&self.0)
    }
}

impl IfExpr {
    /// The condition, the `then` block and the `else` branch (a block or another `if`).
    pub fn parts(&self) -> (Option<Expr>, Option<Block>, Option<Expr>) {
        let before: Vec<Expr> = children_before(&self.0, SyntaxKind::ElseKw).collect();
        let else_branch = if has_token(&self.0, SyntaxKind::ElseKw) {
            children_after(&self.0, SyntaxKind::ElseKw).next()
        } else {
            None
        };
        // The parser always reads the condition first, so a lone `{ … }` is the condition.
        let mut before = before.into_iter();
        let condition = before.next();
        let then = match before.next() {
            Some(Expr::Block(block)) => Some(block),
            _ => None,
        };
        (condition, then, else_branch)
    }
}

impl WhenExpr {
    /// The subject of `when subject { … }`.
    pub fn subject(&self) -> Option<Expr> {
        children_before(&self.0, SyntaxKind::LBrace).next()
    }

    /// The arms.
    pub fn arms(&self) -> impl Iterator<Item = WhenArm> + use<> {
        children(&self.0)
    }
}

impl WhenArm {
    /// The conditions before `=>`.
    pub fn conds(&self) -> impl Iterator<Item = WhenCond> + use<> {
        children(&self.0)
    }

    /// The arm's body.
    pub fn body(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl WhenCond {
    /// Whether it's `else`.
    pub fn is_else(&self) -> bool {
        has_token(&self.0, SyntaxKind::ElseKw)
    }

    /// Whether it's a type test, `is T` or `!is T`.
    pub fn is_type_test(&self) -> bool {
        has_token(&self.0, SyntaxKind::IsKw)
    }

    /// Whether the type test is negated: `!is T`.
    pub fn is_negated(&self) -> bool {
        has_token(&self.0, SyntaxKind::Bang)
    }

    /// The tested type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }

    /// The compared expression.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl SpecializeExpr {
    /// The subject.
    pub fn subject(&self) -> Option<Expr> {
        children_before(&self.0, SyntaxKind::LBrace).next()
    }

    /// The arms.
    pub fn arms(&self) -> impl Iterator<Item = SpecializeArm> + use<> {
        children(&self.0)
    }
}

impl SpecializeArm {
    /// Whether it's the `else` arm.
    pub fn is_else(&self) -> bool {
        has_token(&self.0, SyntaxKind::ElseKw)
    }

    /// The target type of an `is T` arm.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }

    /// The arm's body.
    pub fn body(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl ReturnExpr {
    /// The returned value.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

/// Shared by [`FieldExpr`] and [`SafeFieldExpr`]: `base.name::<T>`.
fn field_parts(node: &SyntaxNode, dot: SyntaxKind) -> (Option<Expr>, Option<NameRef>) {
    let base = children_before(node, dot).next();
    let name = children_after(node, dot).next();
    (base, name)
}

fn type_args(node: &SyntaxNode) -> impl Iterator<Item = Type> + use<> {
    child::<TypeArgList>(node)
        .into_iter()
        .flat_map(|list| children(&list.0))
}

impl FieldExpr {
    /// The receiver.
    pub fn base(&self) -> Option<Expr> {
        field_parts(&self.0, SyntaxKind::Dot).0
    }

    /// The field or method name.
    pub fn name(&self) -> Option<NameRef> {
        field_parts(&self.0, SyntaxKind::Dot).1
    }

    /// Turbofish type arguments: `::<T>`.
    pub fn type_args(&self) -> impl Iterator<Item = Type> + use<> {
        type_args(&self.0)
    }
}

impl SafeFieldExpr {
    /// The receiver.
    pub fn base(&self) -> Option<Expr> {
        field_parts(&self.0, SyntaxKind::QuestionDot).0
    }

    /// The field or method name.
    pub fn name(&self) -> Option<NameRef> {
        field_parts(&self.0, SyntaxKind::QuestionDot).1
    }

    /// Turbofish type arguments: `::<T>`.
    pub fn type_args(&self) -> impl Iterator<Item = Type> + use<> {
        type_args(&self.0)
    }
}

impl CallExpr {
    /// The called expression.
    pub fn callee(&self) -> Option<Expr> {
        child(&self.0)
    }

    /// The argument list.
    pub fn args(&self) -> Option<ArgList> {
        child(&self.0)
    }
}

impl ArgList {
    /// The arguments.
    pub fn args(&self) -> impl Iterator<Item = Expr> + use<> {
        children(&self.0)
    }
}

impl IndexExpr {
    /// The indexed expression.
    pub fn base(&self) -> Option<Expr> {
        children_before(&self.0, SyntaxKind::LBracket).next()
    }

    /// The index.
    pub fn index(&self) -> Option<Expr> {
        children_after(&self.0, SyntaxKind::LBracket).next()
    }
}

impl TryExpr {
    /// The operand.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl NonNullExpr {
    /// The operand.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl PrefixExpr {
    /// The operator: `-` or `!`.
    pub fn op(&self) -> Option<SyntaxToken> {
        tokens(&self.0).find(|t| matches!(t.kind(), SyntaxKind::Minus | SyntaxKind::Bang))
    }

    /// The operand.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl AwaitExpr {
    /// The awaited call.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl OwnExpr {
    /// The owned value.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl BinExpr {
    /// The operator token.
    pub fn op(&self) -> Option<SyntaxToken> {
        tokens(&self.0).find(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::Error)
    }

    /// The left operand.
    pub fn lhs(&self) -> Option<Expr> {
        let op = self.op()?.kind();
        children_before(&self.0, op).next()
    }

    /// The right operand.
    pub fn rhs(&self) -> Option<Expr> {
        let op = self.op()?.kind();
        children_after(&self.0, op).next()
    }
}

impl RangeExpr {
    /// Whether it's `..=`.
    pub fn is_inclusive(&self) -> bool {
        has_token(&self.0, SyntaxKind::DotDotEq)
    }

    /// The start.
    pub fn start(&self) -> Option<Expr> {
        children(&self.0).next()
    }

    /// The end.
    pub fn end(&self) -> Option<Expr> {
        let op = if self.is_inclusive() {
            SyntaxKind::DotDotEq
        } else {
            SyntaxKind::DotDot
        };
        children_after(&self.0, op).next()
    }
}

impl IsExpr {
    /// Whether it's `!is`.
    pub fn is_negated(&self) -> bool {
        has_token(&self.0, SyntaxKind::Bang)
    }

    /// The tested value.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }

    /// The tested type.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

// ---- types ----------------------------------------------------------------------------------

impl PathType {
    /// The type's path.
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }

    /// The type arguments in `<…>`.
    pub fn args(&self) -> impl Iterator<Item = Type> + use<> {
        child::<GenericArgList>(&self.0)
            .into_iter()
            .flat_map(|list| children(&list.0))
    }
}

impl NullableType {
    /// The type made nullable.
    pub fn inner(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl ParenType {
    /// The type in parentheses.
    pub fn inner(&self) -> Option<Type> {
        child(&self.0)
    }
}

impl FnType {
    /// The parameter types.
    pub fn params(&self) -> impl Iterator<Item = Type> + use<> {
        child::<FnTypeParamList>(&self.0)
            .into_iter()
            .flat_map(|list| children(&list.0))
    }

    /// Whether it's written `yields`.
    pub fn yields(&self) -> bool {
        has_token(&self.0, SyntaxKind::YieldsKw)
    }

    /// The result type, absent for a procedure.
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }
}

impl SpreadType {
    /// The spread type parameter pack.
    pub fn path(&self) -> Option<Path> {
        child(&self.0)
    }
}

// ---- lambdas --------------------------------------------------------------------------------

impl LambdaExpr {
    /// The parameters.
    pub fn params(&self) -> impl Iterator<Item = LambdaParam> + use<> {
        child::<LambdaParamList>(&self.0)
            .into_iter()
            .flat_map(|list| children(&list.0))
    }

    /// The parameter list, `||` included.
    pub fn param_list(&self) -> Option<LambdaParamList> {
        child(&self.0)
    }

    /// The declared result type, which comes with a block body.
    pub fn ret_type(&self) -> Option<Type> {
        child::<RetType>(&self.0).and_then(|r| r.ty())
    }

    /// The body.
    pub fn body(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl LambdaParam {
    /// The parameter's name.
    pub fn name(&self) -> Option<Name> {
        child(&self.0)
    }

    /// The parameter's type, when written.
    pub fn ty(&self) -> Option<Type> {
        child(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use mooncake_span::SourceDb;

    use super::*;
    use crate::{FileKind, parse};

    fn source_file(text: &str) -> SourceFile {
        let mut db = SourceDb::new();
        let file = db.add("test.mc", text).unwrap();
        let parse = parse(&db, file, FileKind::Source);
        SourceFile::cast(parse.syntax()).unwrap()
    }

    #[test]
    fn impl_headers_split_at_for() {
        let file = source_file("impl Base for Child {}\nimpl Point {}");
        let blocks: Vec<_> = file
            .items()
            .filter_map(|item| match item {
                Item::ImplBlock(block) => Some(block),
                _ => None,
            })
            .collect();
        let text = |path: Option<Path>| path.map(|p| p.syntax().to_string());
        assert_eq!(text(blocks[0].contract()), Some("Base".to_owned()));
        assert_eq!(text(blocks[0].target()), Some("Child".to_owned()));
        assert_eq!(text(blocks[1].contract()), None);
        assert_eq!(text(blocks[1].target()), Some("Point".to_owned()));
    }

    #[test]
    fn field_access_on_a_name_keeps_base_and_name_apart() {
        let file = source_file("a.b;");
        let Some(Stmt::ExprStmt(stmt)) = file.stmts().next() else {
            panic!("expected an expression statement");
        };
        let Some(Expr::FieldExpr(field)) = stmt.expr() else {
            panic!("expected a field access");
        };
        assert_eq!(field.base().unwrap().syntax().to_string(), "a");
        assert_eq!(field.name().unwrap().text(), "b");
    }

    #[test]
    fn if_parts_split_condition_then_and_else() {
        let file = source_file("fn f() { if a { 1 } else if b { 2 } }");
        let Some(Item::FnDecl(f)) = file.items().next() else {
            panic!("expected a function");
        };
        let Some(BlockItem::Expr(Expr::IfExpr(if_expr))) = f.body().unwrap().items().next() else {
            panic!("expected an if");
        };
        let (condition, then, else_branch) = if_expr.parts();
        assert_eq!(condition.unwrap().syntax().to_string(), "a");
        assert_eq!(then.unwrap().syntax().to_string(), "{ 1 }");
        assert!(matches!(else_branch, Some(Expr::IfExpr(_))));
    }

    #[test]
    fn binary_operands_are_split_at_the_operator() {
        let file = source_file("a + b;");
        let Some(Stmt::ExprStmt(stmt)) = file.stmts().next() else {
            panic!("expected an expression statement");
        };
        let Some(Expr::BinExpr(bin)) = stmt.expr() else {
            panic!("expected a binary expression");
        };
        assert_eq!(bin.op().unwrap().kind(), SyntaxKind::Plus);
        assert_eq!(bin.lhs().unwrap().syntax().to_string(), "a");
        assert_eq!(bin.rhs().unwrap().syntax().to_string(), "b");
    }
}
