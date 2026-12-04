//! The Luau syntax tree that lowering builds and the printer writes.
//!
//! Statements and expressions carry the span of the mooncake source they came from, which the
//! printer records in the source map.

use mooncake_span::Span;

/// A statement.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stmt {
    pub(crate) kind: StmtKind,
    pub(crate) span: Option<Span>,
}

impl Stmt {
    pub(crate) fn new(kind: StmtKind, span: Option<Span>) -> Self {
        Self { kind, span }
    }

    /// Whether nothing may follow the statement in its block: Luau only allows `return`,
    /// `break` and `continue` last.
    pub(crate) fn is_last(&self) -> bool {
        matches!(
            self.kind,
            StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue
        )
    }
}

/// What a statement is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StmtKind {
    /// `local name[: ty] [= value]`.
    Local {
        name: String,
        ty: Option<Type>,
        value: Option<Expr>,
    },
    /// `local function name(…) … end`.
    LocalFunction(Function),
    /// `function name(…) … end`, defining a forward-declared local.
    Function(Function),
    /// `target = value`.
    Assign {
        target: Expr,
        value: Expr,
    },
    /// `local a[: A], b[: B] [= values]`: a `Result`'s two locals.
    LocalMulti {
        names: Vec<(String, Option<Type>)>,
        values: Vec<Expr>,
    },
    /// `a, b = values`.
    AssignMulti {
        targets: Vec<Expr>,
        values: Vec<Expr>,
    },
    /// `target op= value`.
    CompoundAssign {
        op: BinOp,
        target: Expr,
        value: Expr,
    },
    /// A call evaluated for its effect.
    Call(Expr),
    /// `if c then … elseif c then … else … end`.
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
    },
    /// `while cond do … end`.
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    /// `for var = start, end do … end`.
    NumericFor {
        var: String,
        start: Expr,
        end: Expr,
        body: Vec<Stmt>,
    },
    /// `for a, b in iterable do … end`.
    GenericFor {
        vars: Vec<String>,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    /// `do … end`.
    Do(Vec<Stmt>),
    /// `[export] type Name = T`.
    TypeAlias {
        export: bool,
        name: String,
        ty: Type,
    },
    /// `return [values]`.
    Return(Vec<Expr>),
    Break,
    Continue,
}

/// A function definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Function {
    pub(crate) name: String,
    pub(crate) params: Vec<(String, Type)>,
    /// `None` for functions that return nothing.
    pub(crate) ret: Option<Type>,
    pub(crate) body: Vec<Stmt>,
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) span: Option<Span>,
}

impl Expr {
    pub(crate) fn new(kind: ExprKind, span: Option<Span>) -> Self {
        Self { kind, span }
    }

    pub(crate) fn name(name: impl Into<String>) -> Self {
        Self::new(ExprKind::Name(name.into()), None)
    }

    pub(crate) fn nil() -> Self {
        Self::new(ExprKind::Nil, None)
    }

    pub(crate) fn number(value: i64) -> Self {
        Self::new(ExprKind::Number(value.to_string()), None)
    }

    pub(crate) fn string(text: impl Into<String>) -> Self {
        Self::new(ExprKind::String(text.into()), None)
    }

    /// `base.field`.
    pub(crate) fn field(base: Self, field: &str) -> Self {
        Self::new(ExprKind::Field(Box::new(base), field.to_owned()), None)
    }

    /// `callee(args)`.
    pub(crate) fn call(callee: Self, args: Vec<Self>) -> Self {
        Self::new(ExprKind::Call(Box::new(callee), args), None)
    }

    /// A call of a global function such as `table.insert`.
    pub(crate) fn call_path(path: &str, args: Vec<Self>) -> Self {
        let mut segments = path.split('.');
        let first = segments.next().unwrap_or(path);
        let callee = segments.fold(Self::name(first), Self::field);
        Self::call(callee, args)
    }

    pub(crate) fn binary(op: BinOp, lhs: Self, rhs: Self) -> Self {
        Self::new(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)), None)
    }

    pub(crate) fn unary(op: UnOp, operand: Self) -> Self {
        Self::new(ExprKind::Unary(op, Box::new(operand)), None)
    }

    pub(crate) fn index(base: Self, index: Self) -> Self {
        Self::new(ExprKind::Index(Box::new(base), Box::new(index)), None)
    }

    pub(crate) fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// The integer the expression is, if it's an integer literal.
    pub(crate) fn as_int(&self) -> Option<i64> {
        match &self.kind {
            ExprKind::Number(text) => parse_int(text),
            _ => None,
        }
    }

    /// `self + n`, folding literals so `xs[0]` indexes `xs[1]`.
    pub(crate) fn plus(self, n: i64) -> Self {
        let span = self.span;
        if let Some(value) = self.as_int().and_then(|v| v.checked_add(n))
            && value.unsigned_abs() < 1 << 53
        {
            let mut folded = Self::number(value);
            folded.span = span;
            return folded;
        }
        match n {
            0 => self,
            n if n > 0 => Self::binary(BinOp::Add, self, Self::number(n)),
            n => Self::binary(BinOp::Sub, self, Self::number(-n)),
        }
    }
}

/// Parses an integer literal as mooncake writes it: `1_000`, `0xFF`, `0b1010`.
fn parse_int(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = digits.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()
    } else if let Some(bin) = digits.strip_prefix("0b") {
        i64::from_str_radix(bin, 2).ok()
    } else {
        digits.parse().ok()
    }
}

/// What an expression is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ExprKind {
    Nil,
    Bool(bool),
    /// A number literal, written as given.
    Number(String),
    /// A string literal's text, unescaped.
    String(String),
    /// An interpolated string: `` `hp: {hp}` ``.
    Interp(Vec<InterpPart>),
    Name(String),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `if c then a elseif d then b else e`.
    IfElse {
        branches: Vec<(Expr, Expr)>,
        else_value: Box<Expr>,
    },
    /// An array constructor: `{a, b}`.
    Table(Vec<Expr>),
    /// A record constructor with string keys: `{name = value}`.
    Record(Vec<(String, Expr)>),
    /// `(expr)`, which also truncates a call to one value.
    Paren(Box<Expr>),
    /// `(expr :: T)`, where Luau's refinement doesn't see a smart cast.
    Cast(Box<Expr>, Type),
    /// `recv:name(args)`, a call through the object's metatable.
    MethodCall(Box<Expr>, String, Vec<Expr>),
    /// A table with string keys on one line: `{ x = 1, y = 2 }`.
    Constructor(Vec<(String, Expr)>),
    /// An anonymous function: `function(x: number): number … end`. Its name is empty.
    Function(Box<Function>),
}

/// A piece of an interpolated string.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum InterpPart {
    Text(String),
    Expr(Expr),
}

/// A unary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnOp {
    Neg,
    Not,
    Len,
}

/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Rem,
}

impl BinOp {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Or => "or",
            Self::And => "and",
            Self::Eq => "==",
            Self::Ne => "~=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::FloorDiv => "//",
            Self::Rem => "%",
        }
    }

    /// Binding power, higher binds tighter (Luau's precedence table).
    pub(crate) fn precedence(self) -> u8 {
        match self {
            Self::Or => 1,
            Self::And => 2,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge => 3,
            Self::Add | Self::Sub => 5,
            Self::Mul | Self::Div | Self::FloorDiv | Self::Rem => 6,
        }
    }
}

/// The precedence of unary operators, between multiplicative ones and `^`.
pub(crate) const UNARY_PRECEDENCE: u8 = 7;

/// A Luau type annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Type {
    /// `number`, `string`, `boolean`, `never`, `any`.
    Named(&'static str),
    /// `T?`.
    Optional(Box<Type>),
    /// `{T}`.
    Array(Box<Type>),
    /// `{[K]: V}`.
    Map(Box<Type>, Box<Type>),
    /// `(name: T) -> R`, with `()` for no result. A parameter with an empty name is written as
    /// its type alone.
    Function {
        params: Vec<(String, Type)>,
        ret: Option<Box<Type>>,
    },
    /// A user-defined type by name: a class or an interface.
    Ref(String),
    /// A generic engine type with its arguments: `RBXScriptSignal<Player>`.
    Generic(String, Vec<Type>),
    /// `A | B | …`.
    Union(Vec<Type>),
    /// A string singleton: `"Circle"`.
    Singleton(String),
    /// `A & B & …`.
    Intersection(Vec<Type>),
    /// Several results: `(boolean, number | E)`. Only a function's result.
    Pack(Vec<Type>),
    /// `{ name: T, … }`, written one member per line.
    Record(Vec<(String, Type)>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_literals_fold() {
        assert_eq!(Expr::number(0).plus(1).as_int(), Some(1));
        let hex = Expr::new(ExprKind::Number("0x1_0".into()), None);
        assert_eq!(hex.plus(1).as_int(), Some(17));
        let name = Expr::name("i").plus(-1);
        assert!(matches!(name.kind, ExprKind::Binary(BinOp::Sub, ..)));
    }
}
