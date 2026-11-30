//! Turns source text into a lossless token stream (DESIGN.md §1).
//!
//! The lexer has three modes, kept on a stack: ordinary code, string text, and the code inside a
//! `${ … }` interpolation, which tracks brace depth so that the matching `}` returns to the string.

use mooncake_span::{Diagnostic, FileId, SourceDb, Span};

use crate::SyntaxKind;
use crate::codes::{
    INVALID_NUMBER, INVALID_UNICODE_ESCAPE, LEADING_DOT_NUMBER, NON_ASCII_IDENTIFIER,
    RESERVED_WORD, UNEXPECTED_CHARACTER, UNKNOWN_ESCAPE, UNTERMINATED_BLOCK_COMMENT,
    UNTERMINATED_INTERPOLATION, UNTERMINATED_STRING,
};
use crate::kind::is_reserved;

/// The longest `\u{…}` escape: six hex digits cover every Unicode scalar value.
const MAX_UNICODE_ESCAPE_DIGITS: usize = 6;

/// One token: its kind and the bytes it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    /// What the token is.
    pub kind: SyntaxKind,
    /// The bytes it covers.
    pub span: Span,
}

/// The result of lexing one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lexed {
    /// Every token in order, trivia included. Together they cover the file exactly.
    pub tokens: Vec<Token>,
    /// Problems found while lexing. Each one's text is still covered by some token.
    pub diagnostics: Vec<Diagnostic>,
}

/// Lexes one file of `db`.
///
/// Lexing never fails: bad input becomes `Error` tokens or ordinary tokens plus diagnostics.
///
/// # Panics
///
/// Panics if `file` came from a different database.
pub fn lex(db: &SourceDb, file: FileId) -> Lexed {
    let mut lexer = Lexer {
        file,
        text: db.text(file),
        pos: 0,
        modes: Vec::new(),
        tokens: Vec::new(),
        diagnostics: Vec::new(),
    };
    lexer.run();
    Lexed {
        tokens: lexer.tokens,
        diagnostics: lexer.diagnostics,
    }
}

/// Renders tokens one per line, as `Kind@start..end "text"`, for snapshot tests.
pub fn dump_tokens(db: &SourceDb, tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        let text = &db.text(token.span.file())[token.span.range()];
        out.push_str(&format!(
            "{:?}@{}..{} {text:?}\n",
            token.kind,
            token.span.start(),
            token.span.end()
        ));
    }
    out
}

/// What the characters at the cursor mean, innermost last.
#[derive(Debug, Clone, Copy)]
enum Mode {
    /// Inside a string literal whose `"` is at `start`.
    String { start: usize },
    /// Inside `${ … }`, whose `${` is at `start`, with `depth` unclosed `{`s of its own.
    Interp { start: usize, depth: u32 },
}

struct Lexer<'a> {
    file: FileId,
    text: &'a str,
    pos: usize,
    /// Empty means ordinary code.
    modes: Vec<Mode>,
    tokens: Vec<Token>,
    diagnostics: Vec<Diagnostic>,
}

impl Lexer<'_> {
    fn run(&mut self) {
        while self.pos < self.text.len() {
            match self.modes.last() {
                Some(Mode::String { start }) => {
                    let start = *start;
                    self.string_part(start);
                }
                _ => self.code_token(),
            }
        }
        self.finish();
    }

    /// Reports the innermost construct still open at the end of the file.
    fn finish(&mut self) {
        match self.modes.last() {
            Some(&Mode::String { start }) => self.unterminated_string(start),
            Some(&Mode::Interp { start, .. }) => {
                let span = self.span(start, start + 2);
                self.diagnostics.push(
                    Diagnostic::error(
                        UNTERMINATED_INTERPOLATION,
                        span,
                        "unterminated string interpolation",
                    )
                    .with_label(span, "this `${` is never closed with `}`"),
                );
                self.modes.clear();
            }
            None => {}
        }
    }

    // ---- code -------------------------------------------------------------------------------

    fn code_token(&mut self) {
        let start = self.pos;
        let Some(c) = self.peek() else { return };
        let kind = match c {
            ' ' | '\t' | '\n' | '\r' => self.whitespace(),
            // A byte-order mark is only meaningful as the first character.
            '\u{FEFF}' if start == 0 => {
                self.bump();
                SyntaxKind::Whitespace
            }
            '/' if self.peek_at(1) == Some('/') => self.line_comment(),
            '/' if self.peek_at(1) == Some('*') => self.block_comment(),
            '"' => {
                self.bump();
                self.modes.push(Mode::String { start });
                SyntaxKind::StrStart
            }
            c if c.is_ascii_alphabetic() || c == '_' => self.word(Words::AllowNonAscii),
            c if c.is_ascii_digit() => self.number(),
            '.' if self.peek_at(1).is_some_and(|c| c.is_ascii_digit())
                && !self.follows_operand() =>
            {
                self.leading_dot_number()
            }
            '{' => {
                self.bump();
                if let Some(Mode::Interp { depth, .. }) = self.modes.last_mut() {
                    *depth += 1;
                }
                SyntaxKind::LBrace
            }
            '}' => {
                self.bump();
                match self.modes.last_mut() {
                    Some(Mode::Interp { depth: 0, .. }) => {
                        self.modes.pop();
                        SyntaxKind::InterpEnd
                    }
                    Some(Mode::Interp { depth, .. }) => {
                        *depth -= 1;
                        SyntaxKind::RBrace
                    }
                    _ => SyntaxKind::RBrace,
                }
            }
            c if !c.is_ascii() && c.is_alphanumeric() => self.word(Words::AllowNonAscii),
            _ => match self.punctuation() {
                Some(kind) => kind,
                None => self.unexpected(),
            },
        };
        self.push(kind, start);
    }

    /// Whether the previous token ends an operand right at the cursor, as in `x.0` or `f().0`.
    /// There a `.` followed by a digit is a member access, not a number like `.5`.
    fn follows_operand(&self) -> bool {
        self.tokens.last().is_some_and(|token| {
            token.span.end() as usize == self.pos
                && matches!(
                    token.kind,
                    SyntaxKind::Ident
                        | SyntaxKind::SelfKw
                        | SyntaxKind::Int
                        | SyntaxKind::Number
                        | SyntaxKind::RParen
                        | SyntaxKind::RBracket
                        | SyntaxKind::RBrace
                        | SyntaxKind::StrEnd
                )
        })
    }

    fn whitespace(&mut self) -> SyntaxKind {
        self.eat_while(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
        SyntaxKind::Whitespace
    }

    fn line_comment(&mut self) -> SyntaxKind {
        let rest = &self.text[self.pos..];
        // `///` is a doc comment, but `////` and longer are ordinary comments, as in Rust.
        let kind = if rest.starts_with("///") && !rest.starts_with("////") {
            SyntaxKind::DocComment
        } else {
            SyntaxKind::LineComment
        };
        self.eat_while(|c| c != '\n' && c != '\r');
        kind
    }

    fn block_comment(&mut self) -> SyntaxKind {
        let start = self.pos;
        self.pos += 2;
        let mut depth = 1u32;
        while depth > 0 {
            let rest = &self.text[self.pos..];
            if rest.starts_with("/*") {
                depth += 1;
                self.pos += 2;
            } else if rest.starts_with("*/") {
                depth -= 1;
                self.pos += 2;
            } else if self.bump().is_none() {
                let span = self.span(start, start + 2);
                self.diagnostics.push(
                    Diagnostic::error(
                        UNTERMINATED_BLOCK_COMMENT,
                        span,
                        "unterminated block comment",
                    )
                    .with_label(span, "this comment is never closed with `*/`")
                    .with_note("block comments nest, so each `/*` needs its own `*/`"),
                );
                break;
            }
        }
        SyntaxKind::BlockComment
    }

    /// Lexes an identifier or keyword.
    fn word(&mut self, words: Words) -> SyntaxKind {
        let start = self.pos;
        let mut non_ascii = false;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                self.bump();
            } else if words == Words::AllowNonAscii && !c.is_ascii() && c.is_alphanumeric() {
                non_ascii = true;
                self.bump();
            } else {
                break;
            }
        }
        let word = &self.text[start..self.pos];
        let span = self.span(start, self.pos);
        if non_ascii {
            self.diagnostics.push(
                Diagnostic::error(
                    NON_ASCII_IDENTIFIER,
                    span,
                    format!("identifier `{word}` contains non-ASCII characters"),
                )
                .with_label(span, "identifiers may only use `A-Z`, `a-z`, `0-9` and `_`"),
            );
            return SyntaxKind::Ident;
        }
        if let Some(keyword) = SyntaxKind::from_keyword(word) {
            return keyword;
        }
        if is_reserved(word) {
            self.diagnostics.push(
                Diagnostic::error(
                    RESERVED_WORD,
                    span,
                    format!("`{word}` is reserved and can't be used as a name"),
                )
                .with_label(span, "reserved for a future language feature"),
            );
        }
        SyntaxKind::Ident
    }

    /// Lexes an `Int` or `Number` literal starting with a digit.
    fn number(&mut self) -> SyntaxKind {
        let start = self.pos;
        let rest = &self.text[self.pos..];
        if rest.starts_with("0x") || rest.starts_with("0b") {
            let (base, digits_name): (u32, _) = if rest.starts_with("0x") {
                (16, "hexadecimal")
            } else {
                (2, "binary")
            };
            self.pos += 2;
            let digits_start = self.pos;
            self.eat_while(|c| c.is_ascii_alphanumeric() || c == '_');
            let digits = &self.text[digits_start..self.pos];
            let problem = if digits.is_empty() {
                Some(format!(
                    "expected {digits_name} digits after `{}`",
                    &rest[..2]
                ))
            } else if let Some(bad) = digits.chars().find(|&c| c != '_' && !c.is_digit(base)) {
                Some(format!("`{bad}` is not a {digits_name} digit"))
            } else {
                underscore_problem(digits)
            };
            if let Some(problem) = problem {
                self.invalid_number(start, problem);
            }
            return SyntaxKind::Int;
        }

        let mut problems = Vec::new();
        let mut kind = SyntaxKind::Int;
        problems.extend(self.digit_group());
        // A fraction needs a digit after the `.`, so `1..2` and `1.len()` still lex as `Int`.
        if self.peek() == Some('.') && self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
            kind = SyntaxKind::Number;
            problems.extend(self.digit_group());
        }
        if self.exponent_follows() {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            kind = SyntaxKind::Number;
            problems.extend(self.digit_group());
        }
        let suffix_start = self.pos;
        self.eat_while(|c| c.is_ascii_alphanumeric() || c == '_');
        if suffix_start < self.pos {
            let literal = &self.text[start..self.pos];
            let problem = if literal.starts_with("0X") || literal.starts_with("0B") {
                format!("write the prefix of `{literal}` in lowercase")
            } else {
                format!(
                    "`{}` can't follow a number",
                    &self.text[suffix_start..self.pos]
                )
            };
            problems.insert(0, problem);
        }
        if let Some(problem) = problems.into_iter().next() {
            self.invalid_number(start, problem);
        }
        kind
    }

    /// Lexes `.5`-style literals, which aren't allowed, as a `Number` with an error.
    fn leading_dot_number(&mut self) -> SyntaxKind {
        let start = self.pos;
        self.bump();
        self.digit_group();
        if self.exponent_follows() {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            self.digit_group();
        }
        let span = self.span(start, self.pos);
        let literal = &self.text[start..self.pos];
        self.diagnostics.push(
            Diagnostic::error(LEADING_DOT_NUMBER, span, "a number can't start with `.`")
                .with_label(span, "add a `0` before the `.`")
                .with_help(format!("write `0{literal}`")),
        );
        SyntaxKind::Number
    }

    /// Consumes digits and underscores, returning a problem with the underscores if any.
    fn digit_group(&mut self) -> Option<String> {
        let start = self.pos;
        self.eat_while(|c| c.is_ascii_digit() || c == '_');
        underscore_problem(&self.text[start..self.pos])
    }

    /// Whether the cursor is at `e`/`E` followed by a digit, optionally after a sign.
    fn exponent_follows(&self) -> bool {
        matches!(self.peek(), Some('e' | 'E'))
            && match self.peek_at(1) {
                Some('+' | '-') => self.peek_at(2).is_some_and(|c| c.is_ascii_digit()),
                Some(c) => c.is_ascii_digit(),
                None => false,
            }
    }

    fn invalid_number(&mut self, start: usize, problem: String) {
        let span = self.span(start, self.pos);
        let literal = &self.text[start..self.pos];
        self.diagnostics.push(
            Diagnostic::error(INVALID_NUMBER, span, format!("invalid number `{literal}`"))
                .with_label(span, problem),
        );
    }

    fn punctuation(&mut self) -> Option<SyntaxKind> {
        use SyntaxKind::*;
        const THREE: &[(&str, SyntaxKind)] = &[("..=", DotDotEq)];
        const TWO: &[(&str, SyntaxKind)] = &[
            ("::", ColonColon),
            ("?.", QuestionDot),
            ("?:", QuestionColon),
            ("->", Arrow),
            ("=>", FatArrow),
            ("..", DotDot),
            ("==", EqEq),
            ("!=", BangEq),
            ("<=", LtEq),
            (">=", GtEq),
            ("+=", PlusEq),
            ("-=", MinusEq),
            ("*=", StarEq),
            ("/=", SlashEq),
            ("%=", PercentEq),
            ("&&", AmpAmp),
            ("||", PipePipe),
        ];
        const ONE: &[(&str, SyntaxKind)] = &[
            ("(", LParen),
            (")", RParen),
            ("[", LBracket),
            ("]", RBracket),
            ("<", Lt),
            (">", Gt),
            (",", Comma),
            (";", Semi),
            (":", Colon),
            (".", Dot),
            ("?", Question),
            ("@", At),
            ("!", Bang),
            ("=", Eq),
            ("+", Plus),
            ("-", Minus),
            ("*", Star),
            ("/", Slash),
            ("%", Percent),
        ];
        let rest = &self.text[self.pos..];
        let (text, kind) = [THREE, TWO, ONE]
            .into_iter()
            .flatten()
            .find(|(text, _)| rest.starts_with(text))?;
        self.pos += text.len();
        Some(*kind)
    }

    /// Lexes a run of characters that start no token into one `Error` token.
    fn unexpected(&mut self) -> SyntaxKind {
        let start = self.pos;
        let first = self.bump();
        // `'text'` is one mistake: keep it in one token, so `text` isn't read as a name.
        if first == Some('\'') && self.skip_single_quoted() {
            let span = self.span(start, self.pos);
            let inner = &self.text[start + 1..self.pos - 1];
            self.diagnostics.push(
                Diagnostic::error(UNEXPECTED_CHARACTER, span, "strings use double quotes")
                    .with_label(span, "single quotes don't make a string")
                    .with_help(format!("write {}", code_quote(&format!("\"{inner}\"")))),
            );
            return SyntaxKind::Error;
        }
        while self.peek().is_some_and(|_| self.starts_nothing()) {
            self.bump();
        }
        let span = self.span(start, self.pos);
        let text = &self.text[start..self.pos];
        let plural = if text.chars().count() == 1 { "" } else { "s" };
        let message = format!("unexpected character{plural} {}", code_quote(text));
        let mut diagnostic = Diagnostic::error(UNEXPECTED_CHARACTER, span, message)
            .with_label(span, "not part of any token");
        diagnostic = match first {
            Some('\'') => diagnostic.with_help("strings use double quotes: \"text\""),
            Some('&') => diagnostic.with_help("logical and is `&&`"),
            Some('|') => diagnostic.with_help("logical or is `||`"),
            Some('$') => diagnostic.with_help("`$` interpolates only inside a string"),
            _ => diagnostic,
        };
        self.diagnostics.push(diagnostic);
        SyntaxKind::Error
    }

    /// Moves past the `'` that closes a single-quoted literal, if one closes it on the same line.
    fn skip_single_quoted(&mut self) -> bool {
        let rest = &self.text[self.pos..];
        let line = rest.split(['\n', '\r']).next().unwrap_or("");
        match line.find('\'') {
            Some(end) => {
                self.pos += end + 1;
                true
            }
            None => false,
        }
    }

    /// Whether the character at the cursor can't start any token in code.
    fn starts_nothing(&self) -> bool {
        let Some(c) = self.peek() else { return false };
        if c.is_ascii_alphanumeric()
            || c.is_alphanumeric()
            || matches!(c, '_' | ' ' | '\t' | '\n' | '\r' | '"' | '{' | '}')
        {
            return false;
        }
        // `&` and `|` start tokens only when doubled.
        if matches!(c, '&' | '|') {
            return self.peek_at(1) != Some(c);
        }
        !"()[]<>,;:.?@!=+-*/%".contains(c)
    }

    // ---- strings ----------------------------------------------------------------------------

    /// Lexes one token of string content; `string_start` is the opening `"`.
    fn string_part(&mut self, string_start: usize) {
        let start = self.pos;
        let Some(c) = self.peek() else { return };
        let kind = match c {
            '"' => {
                self.bump();
                self.modes.pop();
                SyntaxKind::StrEnd
            }
            // A string can't contain a line break; the newline is left for the code lexer.
            '\n' | '\r' => {
                self.unterminated_string(string_start);
                return;
            }
            '\\' => self.escape(),
            '$' if self.peek_at(1) == Some('{') => {
                self.pos += 2;
                self.modes.push(Mode::Interp { start, depth: 0 });
                SyntaxKind::InterpStart
            }
            '$' if self.peek_at(1).is_some_and(starts_ascii_word) => {
                self.bump();
                self.push(SyntaxKind::Dollar, start);
                let word_start = self.pos;
                let kind = self.word(Words::AsciiOnly);
                self.push(kind, word_start);
                return;
            }
            _ => {
                while let Some(c) = self.peek() {
                    let interpolates = c == '$'
                        && self
                            .peek_at(1)
                            .is_some_and(|next| next == '{' || starts_ascii_word(next));
                    if matches!(c, '"' | '\\' | '\n' | '\r') || interpolates {
                        break;
                    }
                    self.bump();
                }
                SyntaxKind::StrText
            }
        };
        self.push(kind, start);
    }

    /// Reports a string that reaches a line break or the end of the file, and abandons any
    /// strings and interpolations it is nested in: they can't be closed on a later line either.
    fn unterminated_string(&mut self, string_start: usize) {
        let span = self.span(string_start, string_start + 1);
        self.diagnostics.push(
            Diagnostic::error(UNTERMINATED_STRING, span, "unterminated string")
                .with_label(span, "this string has no closing `\"` on its line")
                .with_help("a string can't span lines; write `\\n` for a line break"),
        );
        self.modes.clear();
    }

    fn escape(&mut self) -> SyntaxKind {
        let start = self.pos;
        self.bump();
        match self.peek() {
            Some('n' | 't' | '\\' | '"' | '$') => {
                self.bump();
            }
            Some('u') => {
                self.bump();
                self.unicode_escape(start);
            }
            // `\` at the end of a line: the unterminated string is the error to report.
            None | Some('\n' | '\r') => {}
            Some(c) => {
                self.bump();
                let span = self.span(start, self.pos);
                self.diagnostics.push(
                    Diagnostic::error(
                        UNKNOWN_ESCAPE,
                        span,
                        format!("unknown escape {}", code_quote(&format!("\\{c}"))),
                    )
                    .with_label(span, "not a valid escape")
                    .with_help("the escapes are `\\n`, `\\t`, `\\\\`, `\\\"`, `\\$` and `\\u{…}`"),
                );
            }
        }
        SyntaxKind::Escape
    }

    /// Lexes the `{1F600}` part of a `\u{1F600}` escape that starts at `start`.
    fn unicode_escape(&mut self, start: usize) {
        if self.peek() != Some('{') {
            self.invalid_unicode_escape(start, "expected `{` after `\\u`".to_owned());
            return;
        }
        self.bump();
        let digits_start = self.pos;
        self.eat_while(|c| c.is_ascii_hexdigit());
        let digits = &self.text[digits_start..self.pos];
        let closed = self.peek() == Some('}');
        if closed {
            self.bump();
        }
        let problem = if !closed {
            Some("expected hex digits and a closing `}`".to_owned())
        } else if digits.is_empty() {
            Some("expected hex digits between the braces".to_owned())
        } else if digits.len() > MAX_UNICODE_ESCAPE_DIGITS {
            Some(format!(
                "at most {MAX_UNICODE_ESCAPE_DIGITS} hex digits are allowed"
            ))
        } else {
            let value = u32::from_str_radix(digits, 16).expect("at most six hex digits fit in u32");
            char::from_u32(value)
                .is_none()
                .then(|| format!("`{digits}` is not a Unicode scalar value"))
        };
        if let Some(problem) = problem {
            self.invalid_unicode_escape(start, problem);
        }
    }

    fn invalid_unicode_escape(&mut self, start: usize, problem: String) {
        let span = self.span(start, self.pos);
        self.diagnostics.push(
            Diagnostic::error(INVALID_UNICODE_ESCAPE, span, "invalid unicode escape")
                .with_label(span, problem)
                .with_help("write a code point as `\\u{1F600}`"),
        );
    }

    // ---- cursor -----------------------------------------------------------------------------

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.text[self.pos..].chars().nth(n)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat_while(&mut self, mut pred: impl FnMut(char) -> bool) {
        while self.peek().is_some_and(&mut pred) {
            self.bump();
        }
    }

    fn push(&mut self, kind: SyntaxKind, start: usize) {
        let span = self.span(start, self.pos);
        self.tokens.push(Token { kind, span });
    }

    fn span(&self, start: usize, end: usize) -> Span {
        // `SourceDb` rejects files longer than `u32::MAX` bytes.
        let offset = |n: usize| u32::try_from(n).expect("file length fits in u32");
        Span::new(self.file, offset(start)..offset(end))
    }
}

/// Whether identifiers may contain non-ASCII letters, which is an error but keeps the word whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    AllowNonAscii,
    AsciiOnly,
}

/// Quotes `text` as inline code, using double backticks if it contains a backtick.
fn code_quote(text: &str) -> String {
    if text.contains('`') {
        format!("`` {text} ``")
    } else {
        format!("`{text}`")
    }
}

fn starts_ascii_word(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Checks that underscores in a digit group only separate digits.
fn underscore_problem(group: &str) -> Option<String> {
    if group.starts_with('_') || group.ends_with('_') || group.contains("__") {
        Some("`_` may only appear between two digits".to_owned())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex_str(text: &str) -> (SourceDb, Lexed) {
        let mut db = SourceDb::new();
        let file = db.add("test.mc", text).unwrap();
        let lexed = lex(&db, file);
        (db, lexed)
    }

    fn kinds(text: &str) -> Vec<SyntaxKind> {
        lex_str(text).1.tokens.iter().map(|t| t.kind).collect()
    }

    /// Checks the invariants every lex must keep, whatever the input.
    fn assert_lossless(text: &str) {
        let (_, lexed) = lex_str(text);
        let mut pos = 0;
        for token in &lexed.tokens {
            assert_eq!(
                token.span.start(),
                pos,
                "gap or overlap before {token:?} in {text:?}"
            );
            assert!(
                token.span.start() < token.span.end(),
                "empty token {token:?} in {text:?}"
            );
            assert!(text.is_char_boundary(token.span.range().end), "{text:?}");
            pos = token.span.end();
        }
        assert_eq!(
            pos as usize,
            text.len(),
            "tokens don't reach the end of {text:?}"
        );
        for diagnostic in &lexed.diagnostics {
            assert!(diagnostic.span().range().end <= text.len(), "{text:?}");
        }
    }

    #[test]
    fn crlf_is_whitespace_and_ends_line_comments_and_strings() {
        use SyntaxKind::*;
        assert_eq!(
            kinds("// c\r\nx\r\n\"a\r\n"),
            [
                LineComment,
                Whitespace,
                Ident,
                Whitespace,
                StrStart,
                StrText,
                Whitespace
            ]
        );
        assert_lossless("\"a\r\nb");
    }

    #[test]
    fn byte_order_mark_is_whitespace_only_at_the_start() {
        use SyntaxKind::*;
        assert_eq!(kinds("\u{FEFF}x"), [Whitespace, Ident]);
        assert_eq!(kinds("x\u{FEFF}"), [Ident, Error]);
    }

    #[test]
    fn arbitrary_input_is_lexed_losslessly() {
        // A fixed-seed xorshift generator keeps the test deterministic without a dependency.
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let alphabet: Vec<char> = "\"$\\{}/*\n\r.0123456789xXbeE_+-u aZé😀&|'#=<>?:!;"
            .chars()
            .collect();
        for _ in 0..crate::fuzz_rounds(20_000) {
            let len = (next() % 24) as usize;
            let text: String = (0..len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            assert_lossless(&text);
        }
    }
}
