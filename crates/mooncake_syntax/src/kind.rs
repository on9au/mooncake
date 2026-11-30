/// The kind of a token (and, from milestone M2, of a syntax tree node).
///
/// Trivia (whitespace and comments) are tokens too, so the token stream covers the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum SyntaxKind {
    // Trivia.
    /// Spaces, tabs and line breaks.
    Whitespace,
    /// `// …` up to the end of the line.
    LineComment,
    /// `/// …`, attached to the next item.
    DocComment,
    /// `/* … */`, which nests.
    BlockComment,

    // Literals and names.
    /// `42`, `1_000`, `0xFF`, `0b1010`.
    Int,
    /// `1.5`, `1e3`, `2.5e-3`.
    Number,
    /// An identifier; also a reserved word used as one, which is reported as an error.
    Ident,

    // Strings. `"a ${x} b $y"` is `StrStart StrText InterpStart Ident InterpEnd StrText Dollar
    // Ident StrEnd`.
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

    // Keywords.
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

    // Punctuation.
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
    /// `||`
    PipePipe,

    /// Characters that start no token.
    Error,
}

impl SyntaxKind {
    /// Whether the kind is whitespace or a comment, which the parser skips.
    pub fn is_trivia(self) -> bool {
        matches!(
            self,
            Self::Whitespace | Self::LineComment | Self::DocComment | Self::BlockComment
        )
    }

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
            _ => return None,
        };
        Some(kind)
    }
}

/// Words reserved for future features (DESIGN.md §1). Using one as a name is an error.
pub(crate) fn is_reserved(word: &str) -> bool {
    matches!(
        word,
        "scope"
            | "spawn"
            | "select"
            | "defer"
            | "atomic"
            | "actor"
            | "parallel"
            | "synchronize"
            | "on"
            | "unsafe"
            | "trait"
            | "enum"
            | "data"
            | "type"
            | "match"
            | "async"
    )
}
