//! The parser's token cursor, tree builder and error reporting.
//!
//! The grammar lives in `grammar/`. It reads non-trivia tokens through [`Parser::current`] and
//! friends; trivia is copied into the tree just before the next token or node starts, so it ends up
//! between nodes rather than inside them.

use mooncake_span::{Code, Diagnostic, FileId, SourceDb, Span};
use rowan::{Checkpoint, GreenNodeBuilder};

use crate::lexer::{Token, lex};
use crate::tree::{FileKind, Parse};
use crate::{SyntaxKind, grammar};

pub(crate) use crate::codes::{
    ASSIGNMENT_IN_ARM, BODY_MISMATCH, CHAINED_COMPARISON, EXPECTED_EXPRESSION, EXPECTED_ITEM,
    EXPECTED_TOKEN, EXPECTED_TYPE, FOREIGN_KEYWORD, GENERICS_IN_SOURCE, INVALID_ASSIGNMENT_TARGET,
    INVALID_OPERATOR, KEYWORD_AS_NAME, KEYWORD_INTERPOLATION, METHOD_IN_CLASS_BODY,
    MISPLACED_ATTRIBUTE, MISPLACED_MODIFIER, OVERRIDE_KEYWORD, RANGE_OUTSIDE_FOR, REDUNDANT_PARENS,
    SINGLE_PIPE, SINGLE_POSTFIX_BANG, SPECIALIZE_ELSE, UNCLOSED_DELIMITER, WRONG_FILE_KIND,
};

/// How many times the parser may look at the same token before it is considered stuck. A stuck
/// parser is a bug; this turns an endless loop into a panic that tests catch.
const STUCK_LIMIT: u32 = 10_000;

/// Lexes and parses one file of `db`.
///
/// Parsing never fails: every problem becomes a diagnostic, and the tree still covers the whole
/// file, with `ErrorNode`s around source the parser couldn't place.
///
/// # Panics
///
/// Panics if `file` came from a different database.
pub fn parse(db: &SourceDb, file: FileId, kind: FileKind) -> Parse {
    let lexed = lex(db, file);
    let mut p = Parser {
        text: db.text(file),
        file,
        tokens: lexed.tokens,
        pos: 0,
        last_end: None,
        builder: GreenNodeBuilder::new(),
        diagnostics: lexed.diagnostics,
        stuck: 0,
        missing_reported_at: None,
    };
    grammar::source_file(&mut p, kind);
    let mut diagnostics = p.diagnostics;
    diagnostics.sort_by_key(|d| (d.span().start(), d.span().end()));
    Parse::new(p.builder.finish(), file, diagnostics)
}

pub(crate) struct Parser<'a> {
    text: &'a str,
    file: FileId,
    /// Every token, trivia included.
    tokens: Vec<Token>,
    /// Index of the next token not yet added to the tree.
    pos: usize,
    /// End offset of the last non-trivia token added to the tree, if any.
    last_end: Option<u32>,
    builder: GreenNodeBuilder<'static>,
    diagnostics: Vec<Diagnostic>,
    stuck: u32,
    /// Offset of the last "missing token" error. Only the first one at a position is kept: at the
    /// end of a file every enclosing construct would otherwise report its own missing token.
    missing_reported_at: Option<u32>,
}

impl Parser<'_> {
    // ---- looking ahead ------------------------------------------------------------------------

    /// Index into `tokens` of the `n`th non-trivia token at or after the cursor.
    fn nth_index(&mut self, n: usize) -> Option<usize> {
        self.stuck += 1;
        assert!(
            self.stuck < STUCK_LIMIT,
            "parser is stuck at byte {} of {:?}",
            self.last_end.unwrap_or(0),
            self.file
        );
        self.tokens
            .iter()
            .enumerate()
            .skip(self.pos)
            .filter(|(_, t)| !skipped(t.kind))
            .nth(n)
            .map(|(i, _)| i)
    }

    /// Kind of the `n`th non-trivia token ahead; `Eof` past the end.
    pub(crate) fn nth(&mut self, n: usize) -> SyntaxKind {
        self.nth_index(n)
            .map_or(SyntaxKind::Eof, |i| self.tokens[i].kind)
    }

    pub(crate) fn current(&mut self) -> SyntaxKind {
        self.nth(0)
    }

    pub(crate) fn at(&mut self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    pub(crate) fn at_any(&mut self, kinds: &[SyntaxKind]) -> bool {
        let current = self.current();
        kinds.contains(&current)
    }

    pub(crate) fn nth_at(&mut self, n: usize, kind: SyntaxKind) -> bool {
        self.nth(n) == kind
    }

    /// Text of the `n`th non-trivia token ahead; empty past the end.
    pub(crate) fn nth_text(&mut self, n: usize) -> &str {
        match self.nth_index(n) {
            Some(i) => &self.text[self.tokens[i].span.range()],
            None => "",
        }
    }

    /// Whether the current token is an identifier spelled `word`.
    pub(crate) fn at_contextual(&mut self, word: &str) -> bool {
        self.at(SyntaxKind::Ident) && self.nth_text(0) == word
    }

    /// Span of the current token, or an empty span at the end of the file.
    pub(crate) fn current_span(&mut self) -> Span {
        match self.nth_index(0) {
            Some(i) => self.tokens[i].span,
            None => self.span(self.text_len()..self.text_len()),
        }
    }

    /// Start offset of the current token.
    pub(crate) fn current_start(&mut self) -> u32 {
        self.current_span().start()
    }

    /// End offset of the last non-trivia token added to the tree (0 before the first).
    pub(crate) fn last_end(&self) -> u32 {
        self.last_end.unwrap_or(0)
    }

    pub(crate) fn span(&self, range: std::ops::Range<u32>) -> Span {
        Span::new(self.file, range)
    }

    /// The source text of `span`, which must be in this file.
    pub(crate) fn text(&self, span: Span) -> &str {
        &self.text[span.range()]
    }

    fn text_len(&self) -> u32 {
        u32::try_from(self.text.len()).expect("SourceDb limits files to u32::MAX bytes")
    }

    /// Describes the current token for "found …" in messages.
    pub(crate) fn found(&mut self) -> String {
        match self.current() {
            SyntaxKind::Ident | SyntaxKind::Int | SyntaxKind::Number => {
                format!("`{}`", self.nth_text(0))
            }
            kind => kind.describe().to_owned(),
        }
    }

    // ---- building the tree --------------------------------------------------------------------

    /// Adds the current token to the tree, with the trivia before it.
    pub(crate) fn bump(&mut self) {
        let kind = self.current();
        self.bump_as(kind);
    }

    /// Adds the current token to the tree as `kind`, for contextual keywords and split tokens.
    pub(crate) fn bump_as(&mut self, kind: SyntaxKind) {
        self.flush_trivia();
        let Some(token) = self.tokens.get(self.pos) else {
            return;
        };
        let span = token.span;
        self.builder
            .token(rowan::SyntaxKind(kind as u16), &self.text[span.range()]);
        self.last_end = Some(span.end());
        self.pos += 1;
        self.stuck = 0;
    }

    /// Splits a `>=` token into `>` (added now) and `=` (left as the current token), for
    /// `Array<Int>= …` where the `>` closes type arguments.
    pub(crate) fn split_gt_eq(&mut self) {
        self.flush_trivia();
        let Some(token) = self.tokens.get(self.pos).copied() else {
            return;
        };
        debug_assert_eq!(token.kind, SyntaxKind::GtEq);
        let mid = token.span.start() + 1;
        self.builder
            .token(rowan::SyntaxKind(SyntaxKind::Gt as u16), ">");
        self.last_end = Some(mid);
        self.tokens[self.pos] = Token {
            kind: SyntaxKind::Eq,
            span: self.span(mid..token.span.end()),
        };
        self.stuck = 0;
    }

    pub(crate) fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Adds trivia up to the next non-trivia token.
    pub(crate) fn flush_trivia(&mut self) {
        while let Some(token) = self.tokens.get(self.pos) {
            if !skipped(token.kind) {
                break;
            }
            self.builder.token(
                rowan::SyntaxKind(token.kind as u16),
                &self.text[token.span.range()],
            );
            self.pos += 1;
        }
    }

    /// Opens the root node before any trivia, so leading comments and whitespace are inside it.
    pub(crate) fn start_root(&mut self, kind: SyntaxKind) {
        self.builder.start_node(rowan::SyntaxKind(kind as u16));
    }

    pub(crate) fn start(&mut self, kind: SyntaxKind) {
        self.flush_trivia();
        self.builder.start_node(rowan::SyntaxKind(kind as u16));
    }

    pub(crate) fn finish(&mut self) {
        self.builder.finish_node();
    }

    /// Marks a position where a node may later start, for wrapping something already parsed.
    pub(crate) fn checkpoint(&mut self) -> Checkpoint {
        self.flush_trivia();
        self.builder.checkpoint()
    }

    pub(crate) fn start_at(&mut self, checkpoint: Checkpoint, kind: SyntaxKind) {
        self.builder
            .start_node_at(checkpoint, rowan::SyntaxKind(kind as u16));
    }

    // ---- errors -------------------------------------------------------------------------------

    pub(crate) fn push_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// Reports that `what` was expected, pointing just after the previous token.
    pub(crate) fn error_expected(&mut self, what: &str) {
        let found = self.found();
        let at = self.expected_at();
        self.report_missing(
            Diagnostic::error(
                EXPECTED_TOKEN,
                at,
                format!("expected {what}, found {found}"),
            )
            .with_label(at, format!("expected {what} here")),
        );
    }

    /// Suppresses "missing token" errors at the current position, after a lexer error that
    /// explains them, such as an unterminated string that swallowed the `;`.
    pub(crate) fn suppress_missing_here(&mut self) {
        self.missing_reported_at = self.last_end;
    }

    /// Reports a missing token or expression, unless one was already reported at the same spot, or
    /// a lexer error sits where it was expected: `let name = 'Slime';` is one mistake, which the
    /// lexer reported.
    pub(crate) fn report_missing(&mut self, diagnostic: Diagnostic) {
        let at = diagnostic.span().start();
        if self.missing_reported_at != Some(at) && !self.lexer_error_ahead() {
            self.missing_reported_at = Some(at);
            self.push_diagnostic(diagnostic);
        }
    }

    /// Whether an `Error` token lies between the last token the grammar saw and the next one. It
    /// may already be in the tree: starting a node flushes the skipped tokens before it.
    fn lexer_error_ahead(&mut self) -> bool {
        let next = self.nth_index(0).unwrap_or(self.tokens.len());
        let before = self.tokens[..self.pos]
            .iter()
            .rev()
            .take_while(|t| skipped(t.kind));
        let after = self.tokens[self.pos..next].iter();
        before.chain(after).any(|t| t.kind == SyntaxKind::Error)
    }

    /// Reports an error at the current token without consuming it.
    pub(crate) fn error_at_current(&mut self, code: Code, message: String, label: &str) {
        let span = self.current_span();
        self.push_diagnostic(Diagnostic::error(code, span, message).with_label(span, label));
    }

    /// Where a missing token belongs: right after the previous token, or at the current one at the
    /// start of the file.
    pub(crate) fn expected_at(&mut self) -> Span {
        match self.last_end {
            Some(end) => self.span(end..end),
            None => self.current_span(),
        }
    }

    /// Adds `kind` if it's next, and reports it as missing otherwise.
    pub(crate) fn expect(&mut self, kind: SyntaxKind) -> bool {
        if self.eat(kind) {
            true
        } else {
            self.error_expected(kind.describe());
            false
        }
    }

    /// Closes a delimiter opened at `open`, reporting it as unclosed if `close` isn't next.
    pub(crate) fn expect_closing(&mut self, close: SyntaxKind, open: Span) {
        if self.eat(close) {
            return;
        }
        let open_text = match close {
            SyntaxKind::RParen => "(",
            SyntaxKind::RBracket => "[",
            SyntaxKind::Pipe => "|",
            _ => "{",
        };
        let at = self.expected_at();
        self.push_diagnostic(
            Diagnostic::error(UNCLOSED_DELIMITER, open, format!("unclosed `{open_text}`"))
                .with_label(open, format!("this `{open_text}` is never closed"))
                .with_label(at, format!("expected {} here", close.describe())),
        );
        self.missing_reported_at = Some(at.start());
    }

    /// Reports an error at the current token and wraps it in an `ErrorNode`.
    pub(crate) fn error_and_bump(&mut self, code: Code, message: String, label: &str) {
        let span = self.current_span();
        self.push_diagnostic(Diagnostic::error(code, span, message).with_label(span, label));
        self.start(SyntaxKind::ErrorNode);
        self.bump();
        self.finish();
    }

    /// Skips to a sync point (DESIGN.md §2): past a `;`, or before a `}` that closes the current
    /// depth, an item keyword, or a token in `stop`. Delimited groups are skipped whole, and a stray
    /// `)` or `]` not in `stop` is skipped too. The skipped tokens go into an `ErrorNode`.
    /// Returns whether anything was skipped.
    pub(crate) fn recover(&mut self, stop: &[SyntaxKind]) -> bool {
        let checkpoint = self.checkpoint();
        let mut skipped = false;
        let mut depth = 0u32;
        loop {
            let kind = self.current();
            if depth == 0 && (kind == SyntaxKind::RBrace || self.at_sync(stop)) {
                break;
            }
            match kind {
                SyntaxKind::Eof => break,
                SyntaxKind::LBrace | SyntaxKind::LParen | SyntaxKind::LBracket => depth += 1,
                SyntaxKind::RBrace | SyntaxKind::RParen | SyntaxKind::RBracket => {
                    depth = depth.saturating_sub(1);
                }
                SyntaxKind::Semi if depth == 0 => {
                    self.bump();
                    skipped = true;
                    break;
                }
                _ => {}
            }
            self.bump();
            skipped = true;
        }
        if skipped {
            self.start_at(checkpoint, SyntaxKind::ErrorNode);
            self.finish();
        }
        skipped
    }

    fn at_sync(&mut self, stop: &[SyntaxKind]) -> bool {
        self.at_any(stop) || self.at_any(ITEM_KEYWORDS) || self.at(SyntaxKind::Eof)
    }
}

/// Tokens the grammar never sees: trivia, and `Error` tokens, which the lexer has already reported.
/// They still go into the tree, between nodes.
fn skipped(kind: SyntaxKind) -> bool {
    kind.is_trivia() || kind == SyntaxKind::Error
}

/// Keywords that can only start an item, where the parser resynchronises after an error.
pub(crate) const ITEM_KEYWORDS: &[SyntaxKind] = &[
    SyntaxKind::FnKw,
    SyntaxKind::ClassKw,
    SyntaxKind::InterfaceKw,
    SyntaxKind::ImplKw,
    SyntaxKind::PubKw,
    SyntaxKind::SealedKw,
    SyntaxKind::OpenKw,
    SyntaxKind::AbstractKw,
    SyntaxKind::ExternKw,
    SyntaxKind::ImportKw,
    SyntaxKind::ScopedKw,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(text: &str, kind: FileKind) -> Parse {
        let mut db = SourceDb::new();
        let file = db.add("test.mc", text).unwrap();
        parse(&db, file, kind)
    }

    #[test]
    fn split_gt_eq_closes_type_arguments() {
        let parse = parse_str("let xs: Array<Int>= [1];", FileKind::Source);
        assert!(parse.diagnostics().is_empty(), "{:?}", parse.diagnostics());
        assert_eq!(parse.syntax().to_string(), "let xs: Array<Int>= [1];");
    }

    #[test]
    fn arbitrary_token_soup_parses_losslessly() {
        // Fragments that exercise every construct, glued in random orders. A fixed-seed xorshift
        // generator keeps the test deterministic without a dependency.
        let fragments = [
            "fn",
            "class",
            "interface",
            "impl",
            "pub",
            "open",
            "abstract",
            "sealed",
            "final",
            "extern",
            "namespace",
            "let",
            "mut",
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
            "static",
            "constructor",
            "operator",
            "x",
            "Foo",
            "fun",
            "val",
            "override",
            "1",
            "2.5",
            "\"s ${x} $y\"",
            "\"",
            "${",
            "{",
            "}",
            "(",
            ")",
            "[",
            "]",
            "<",
            ">",
            ">=",
            ",",
            ";",
            ":",
            "::",
            ".",
            "?.",
            "?:",
            "?",
            "->",
            "=>",
            "..",
            "..=",
            "@",
            "!",
            "=",
            "==",
            "+",
            "-",
            "*",
            "+=",
            "&&",
            "||",
            "#",
            "/* c */",
            "// c\n",
            " ",
            "\n",
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..crate::fuzz_rounds(4_000) {
            let len = (next() % 40) as usize;
            let mut text = String::new();
            for _ in 0..len {
                text.push_str(fragments[(next() % fragments.len() as u64) as usize]);
                text.push(' ');
            }
            let kind = if round % 4 == 0 {
                FileKind::Declaration
            } else {
                FileKind::Source
            };
            // With `MOONCAKE_FUZZ_DEBUG` set, the last input printed before a failure is the culprit.
            if std::env::var_os("MOONCAKE_FUZZ_DEBUG").is_some() {
                eprintln!("{kind:?} {text:?}");
            }
            let parse = parse_str(&text, kind);
            assert_eq!(
                parse.syntax().to_string(),
                text,
                "tree text differs for {text:?}"
            );
        }
    }
}
