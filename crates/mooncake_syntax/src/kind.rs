/// Declares [`SyntaxKind`] and the table [`SyntaxKind::ALL`] that maps raw values back to kinds.
macro_rules! syntax_kinds {
    ($($(#[$meta:meta])* $name:ident,)*) => {
        /// The kind of a token or syntax tree node.
        ///
        /// Trivia (whitespace and comments) are tokens too, so a tree covers its whole file.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum SyntaxKind {
            $($(#[$meta])* $name,)*
        }

        impl SyntaxKind {
            /// Every kind, indexed by its `u16` value.
            const ALL: &'static [SyntaxKind] = &[$(SyntaxKind::$name,)*];
        }
    };
}

syntax_kinds! {
    // ---- Trivia ----
    /// Spaces, tabs and line breaks.
    Whitespace,
    /// `// …` up to the end of the line.
    LineComment,
    /// `/// …`, attached to the next item.
    DocComment,
    /// `/* … */`, which nests.
    BlockComment,

    // ---- Literals and names ----
    /// `42`, `1_000`, `0xFF`, `0b1010`.
    Int,
    /// `1.5`, `1e3`, `2.5e-3`.
    Number,
    /// An identifier; also a reserved word used as one, which is reported as an error.
    Ident,

    // ---- Strings ----
    // `"a ${x} b $y"` is `StrStart StrText InterpStart Ident InterpEnd StrText Dollar Ident StrEnd`.
    /// The opening `"`.
    StrStart,
    /// A run of literal string text.
    StrText,
    /// One escape sequence, such as `\n` or `\u{1F600}`.
    Escape,
    /// `${`, which starts an interpolated expression.
    InterpStart,
    /// The `}` that closes an interpolated expression.
    InterpEnd,
    /// `$` before an identifier, in the `"$name"` shorthand.
    Dollar,
    /// The closing `"`.
    StrEnd,

    // ---- Keywords ----
    FnKw,
    LetKw,
    MutKw,
    PubKw,
    ClassKw,
    InterfaceKw,
    ImplKw,
    OpenKw,
    AbstractKw,
    SealedKw,
    FinalKw,
    InitKw,
    SelfKw,
    SuperKw,
    IfKw,
    ElseKw,
    WhenKw,
    IsKw,
    SpecializeKw,
    AwaitKw,
    YieldsKw,
    WhileKw,
    ForKw,
    InKw,
    ReturnKw,
    BreakKw,
    ContinueKw,
    NilKw,
    TrueKw,
    FalseKw,
    ExternKw,
    StaticKw,
    ConstructorKw,
    OperatorKw,
    ImportKw,
    ScopeKw,
    ScopedKw,
    OnKw,
    OwnKw,
    DeferKw,
    /// `namespace`, a keyword only after `extern` and inside namespaces. The lexer produces
    /// `Ident`; the parser relabels it.
    NamespaceKw,

    // ---- Punctuation ----
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `<`
    Lt,
    /// `>`
    Gt,
    /// `,`
    Comma,
    /// `;`
    Semi,
    /// `:`
    Colon,
    /// `::`
    ColonColon,
    /// `.`
    Dot,
    /// `?.`
    QuestionDot,
    /// `?:`
    QuestionColon,
    /// `?`
    Question,
    /// `->`
    Arrow,
    /// `=>`
    FatArrow,
    /// `..`
    DotDot,
    /// `..=`
    DotDotEq,
    /// `@`
    At,
    /// `!`
    Bang,
    /// `=`
    Eq,
    /// `==`
    EqEq,
    /// `!=`
    BangEq,
    /// `<=`
    LtEq,
    /// `>=`
    GtEq,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `+=`
    PlusEq,
    /// `-=`
    MinusEq,
    /// `*=`
    StarEq,
    /// `/=`
    SlashEq,
    /// `%=`
    PercentEq,
    /// `&&`
    AmpAmp,
    /// `||`, also the empty parameter list of a lambda.
    PipePipe,
    /// `|`, around a lambda's parameters.
    Pipe,

    /// Characters that start no token.
    Error,
    /// The end of the token stream. The parser reports it but never puts it in a tree.
    Eof,

    // ---- Nodes: files and shared pieces ----
    /// A whole `.mc` or `.d.mc` file.
    SourceFile,
    /// Source the parser couldn't make sense of.
    ErrorNode,
    /// The name being declared, in a declaration.
    Name,
    /// A name used in an expression.
    NameRef,
    /// `a.b.c` in a type, superclass or impl header.
    Path,
    /// `@name` or `@name(args)`.
    Attr,
    /// `@require("…")` at the top of a declaration file, which applies to the whole file.
    FileAttr,
    /// `import a.b.C;`, `import a.b.{C, d};` or `import a.b;`.
    Import,
    /// `{C, d}` at the end of an import.
    ImportList,
    /// `(args)` of an attribute.
    AttrArgList,
    /// `<T, U>` declaring type parameters (declaration files only).
    TypeParamList,
    /// One declared type parameter.
    TypeParam,

    // ---- Nodes: items ----
    /// A function, method or interface method.
    FnDecl,
    /// `(params)` of a function.
    ParamList,
    /// `self` as the first parameter.
    SelfParam,
    /// `name: Type`, or `..name: Type = default` in declaration files.
    Param,
    /// `= literal` default value of a declaration-file parameter.
    DefaultValue,
    /// `-> Type`.
    RetType,
    /// A class declaration.
    ClassDecl,
    /// `(params)` of a class constructor.
    CtorParamList,
    /// One constructor parameter, possibly also declaring a field.
    CtorParam,
    /// `: Base(args)` in a class header.
    SuperCall,
    /// `{ … }` of a class: fields and `init` blocks.
    ClassBody,
    /// A field with its initializer.
    FieldDecl,
    /// `init { … }`.
    InitBlock,
    /// An interface declaration.
    InterfaceDecl,
    /// `: A, B` listing the interfaces an interface extends.
    InterfaceSupers,
    /// `impl C { … }` or `impl I for C { … }`.
    ImplBlock,

    // ---- Nodes: declaration files ----
    /// `extern class` or a class inside a namespace.
    ExternClass,
    /// `extern fn` or a function member.
    ExternFn,
    /// `extern let` or a property member.
    ExternLet,
    /// `extern namespace` or a nested namespace.
    ExternNamespace,
    /// `constructor(params);`.
    ExternConstructor,
    /// `operator +(params) -> Type;`.
    ExternOperator,

    // ---- Nodes: statements ----
    /// `{ statements tail }`.
    Block,
    /// `let [mut] name [: Type] = value;`.
    LetStmt,
    /// `place op= value;`.
    AssignStmt,
    /// `while cond { … }`.
    WhileStmt,
    /// `for pat in iterable { … }`.
    ForStmt,
    /// `(i, x)` in a `for` loop.
    TuplePat,
    /// An expression used as a statement.
    ExprStmt,
    /// `scope [(until: e)] { … }`.
    ScopeStmt,
    /// `(until: e)` after `scope` or `scoped`.
    UntilClause,
    /// `on signal |params| { … }`.
    OnStmt,
    /// `defer { … }`.
    DeferStmt,

    // ---- Nodes: expressions ----
    /// A number, `true`, `false` or `nil`.
    Literal,
    /// A string literal, with any interpolations.
    StringLit,
    /// `${ expr }` inside a string.
    Interp,
    /// `$name` inside a string.
    ShortInterp,
    /// `self`.
    SelfExpr,
    /// `super`, the receiver of `super.m(args)`.
    SuperExpr,
    /// `( expr )`.
    ParenExpr,
    /// `[a, b, c]`.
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
    /// `is Type => body` or `else => body`.
    SpecializeArm,
    /// `return [value]`.
    ReturnExpr,
    /// `break`.
    BreakExpr,
    /// `continue`.
    ContinueExpr,
    /// `receiver.name`.
    FieldExpr,
    /// `receiver?.name`.
    SafeFieldExpr,
    /// `callee(args)`.
    CallExpr,
    /// `(args)` of a call.
    ArgList,
    /// `receiver[index]`.
    IndexExpr,
    /// `expr?`, which propagates an error `Result`.
    TryExpr,
    /// `expr!!`, which panics when the value is nil.
    NonNullExpr,
    /// `::<T, U>` turbofish type arguments.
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
    /// `|a, b: T|`, the parameters of a lambda.
    LambdaParamList,
    /// `name` or `name: T` in a lambda's parameters.
    LambdaParam,

    // ---- Nodes: types ----
    /// A named type with optional type arguments: `Array<Int>`.
    PathType,
    /// `<T, U>` type arguments of a type.
    GenericArgList,
    /// `T?`.
    NullableType,
    /// `( T )`.
    ParenType,
    /// `fn(A, B) yields -> R`.
    FnType,
    /// `(A, B)` of a function type.
    FnTypeParamList,
    /// `..T`: a type parameter pack spread into a function type (declaration files only).
    SpreadType,
}

impl SyntaxKind {
    /// Whether the kind is whitespace or a comment, which the parser skips.
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            Self::Whitespace | Self::LineComment | Self::DocComment | Self::BlockComment
        )
    }

    /// Whether the kind is a keyword, contextual ones included.
    pub fn is_keyword(self) -> bool {
        (Self::FnKw as u16..=Self::NamespaceKw as u16).contains(&(self as u16))
    }

    /// Every keyword's spelling, in kind order. The last, `namespace`, is contextual: the lexer
    /// produces an identifier, which the parser relabels.
    pub const KEYWORDS: [&'static str; 41] = [
        "fn",
        "let",
        "mut",
        "pub",
        "class",
        "interface",
        "impl",
        "open",
        "abstract",
        "sealed",
        "final",
        "init",
        "self",
        "super",
        "if",
        "else",
        "when",
        "is",
        "specialize",
        "await",
        "yields",
        "while",
        "for",
        "in",
        "return",
        "break",
        "continue",
        "nil",
        "true",
        "false",
        "extern",
        "static",
        "constructor",
        "operator",
        "import",
        "scope",
        "scoped",
        "on",
        "own",
        "defer",
        "namespace",
    ];

    /// Returns the keyword spelled `word`, if it is one.
    pub fn from_keyword(word: &str) -> Option<Self> {
        let kind = match word {
            "fn" => Self::FnKw,
            "let" => Self::LetKw,
            "mut" => Self::MutKw,
            "pub" => Self::PubKw,
            "class" => Self::ClassKw,
            "interface" => Self::InterfaceKw,
            "impl" => Self::ImplKw,
            "open" => Self::OpenKw,
            "abstract" => Self::AbstractKw,
            "sealed" => Self::SealedKw,
            "final" => Self::FinalKw,
            "init" => Self::InitKw,
            "self" => Self::SelfKw,
            "super" => Self::SuperKw,
            "if" => Self::IfKw,
            "else" => Self::ElseKw,
            "when" => Self::WhenKw,
            "is" => Self::IsKw,
            "specialize" => Self::SpecializeKw,
            "await" => Self::AwaitKw,
            "yields" => Self::YieldsKw,
            "while" => Self::WhileKw,
            "for" => Self::ForKw,
            "in" => Self::InKw,
            "return" => Self::ReturnKw,
            "break" => Self::BreakKw,
            "continue" => Self::ContinueKw,
            "nil" => Self::NilKw,
            "true" => Self::TrueKw,
            "false" => Self::FalseKw,
            "extern" => Self::ExternKw,
            "static" => Self::StaticKw,
            "constructor" => Self::ConstructorKw,
            "operator" => Self::OperatorKw,
            "import" => Self::ImportKw,
            "scope" => Self::ScopeKw,
            "scoped" => Self::ScopedKw,
            "on" => Self::OnKw,
            "own" => Self::OwnKw,
            "defer" => Self::DeferKw,
            _ => return None,
        };
        Some(kind)
    }

    /// Converts a raw rowan kind back.
    ///
    /// # Panics
    ///
    /// Panics if `raw` isn't the value of a `SyntaxKind`; trees only ever contain real kinds.
    pub fn from_raw(raw: u16) -> Self {
        *Self::ALL
            .get(usize::from(raw))
            .unwrap_or_else(|| panic!("{raw} is not a SyntaxKind"))
    }

    /// How the kind reads in an error message, such as "`;`" or "an identifier".
    pub fn describe(self) -> &'static str {
        use SyntaxKind::*;
        match self {
            Whitespace => "whitespace",
            LineComment | DocComment | BlockComment => "a comment",
            Int | Number => "a number",
            Ident => "an identifier",
            StrStart => "a string",
            StrText | Escape | StrEnd => "string text",
            InterpStart => "`${`",
            InterpEnd => "`}`",
            Dollar => "`$`",
            FnKw => "`fn`",
            LetKw => "`let`",
            MutKw => "`mut`",
            PubKw => "`pub`",
            ClassKw => "`class`",
            InterfaceKw => "`interface`",
            ImplKw => "`impl`",
            OpenKw => "`open`",
            AbstractKw => "`abstract`",
            SealedKw => "`sealed`",
            FinalKw => "`final`",
            InitKw => "`init`",
            SelfKw => "`self`",
            SuperKw => "`super`",
            IfKw => "`if`",
            ElseKw => "`else`",
            WhenKw => "`when`",
            IsKw => "`is`",
            SpecializeKw => "`specialize`",
            AwaitKw => "`await`",
            YieldsKw => "`yields`",
            WhileKw => "`while`",
            ForKw => "`for`",
            InKw => "`in`",
            ReturnKw => "`return`",
            BreakKw => "`break`",
            ContinueKw => "`continue`",
            NilKw => "`nil`",
            TrueKw => "`true`",
            FalseKw => "`false`",
            ExternKw => "`extern`",
            StaticKw => "`static`",
            ConstructorKw => "`constructor`",
            OperatorKw => "`operator`",
            ImportKw => "`import`",
            ScopeKw => "`scope`",
            ScopedKw => "`scoped`",
            OnKw => "`on`",
            OwnKw => "`own`",
            DeferKw => "`defer`",
            NamespaceKw => "`namespace`",
            LBrace => "`{`",
            RBrace => "`}`",
            LParen => "`(`",
            RParen => "`)`",
            LBracket => "`[`",
            RBracket => "`]`",
            Lt => "`<`",
            Gt => "`>`",
            Comma => "`,`",
            Semi => "`;`",
            Colon => "`:`",
            ColonColon => "`::`",
            Dot => "`.`",
            QuestionDot => "`?.`",
            QuestionColon => "`?:`",
            Question => "`?`",
            Arrow => "`->`",
            FatArrow => "`=>`",
            DotDot => "`..`",
            DotDotEq => "`..=`",
            At => "`@`",
            Bang => "`!`",
            Eq => "`=`",
            EqEq => "`==`",
            BangEq => "`!=`",
            LtEq => "`<=`",
            GtEq => "`>=`",
            Plus => "`+`",
            Minus => "`-`",
            Star => "`*`",
            Slash => "`/`",
            Percent => "`%`",
            PlusEq => "`+=`",
            MinusEq => "`-=`",
            StarEq => "`*=`",
            SlashEq => "`/=`",
            PercentEq => "`%=`",
            AmpAmp => "`&&`",
            PipePipe => "`||`",
            Pipe => "`|`",
            Error => "an unexpected character",
            Eof => "the end of the file",
            _ => "a syntax node",
        }
    }
}

/// Words reserved for future features (DESIGN.md §1). Using one as a name is an error.
pub fn is_reserved(word: &str) -> bool {
    matches!(
        word,
        "spawn"
            | "select"
            | "atomic"
            | "actor"
            | "parallel"
            | "synchronize"
            | "unsafe"
            | "trait"
            | "enum"
            | "data"
            | "type"
            | "match"
            | "async"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_list_every_keyword_kind_in_order() {
        let kinds: Vec<SyntaxKind> = SyntaxKind::ALL
            .iter()
            .copied()
            .filter(|kind| kind.is_keyword())
            .collect();
        assert_eq!(kinds.len(), SyntaxKind::KEYWORDS.len());
        let (contextual, plain) = SyntaxKind::KEYWORDS.split_last().unwrap();
        for (word, kind) in plain.iter().zip(&kinds) {
            assert_eq!(SyntaxKind::from_keyword(word), Some(*kind), "{word}");
        }
        assert_eq!(*contextual, "namespace");
        assert_eq!(SyntaxKind::from_keyword(contextual), None);
    }
    #[test]
    fn raw_values_round_trip() {
        for (raw, &kind) in SyntaxKind::ALL.iter().enumerate() {
            let raw = u16::try_from(raw).unwrap();
            assert_eq!(kind as u16, raw);
            assert_eq!(SyntaxKind::from_raw(raw), kind);
        }
    }
}
