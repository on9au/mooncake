use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::io;

use ariadne::{CharSet, Color, Config, Fmt, IndexType, Report, ReportKind, Source};

use crate::{FileId, SourceDb, Span};

/// A stable diagnostic code such as `E0301`.
///
/// Codes are an uppercase ASCII letter followed by four digits. A malformed code in a `const`
/// fails to compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Code(&'static str);

impl Code {
    /// Creates a code.
    ///
    /// # Panics
    ///
    /// Panics if `code` is not an uppercase ASCII letter followed by four digits.
    pub const fn new(code: &'static str) -> Self {
        let b = code.as_bytes();
        assert!(
            b.len() == 5
                && b[0].is_ascii_uppercase()
                && b[1].is_ascii_digit()
                && b[2].is_ascii_digit()
                && b[3].is_ascii_digit()
                && b[4].is_ascii_digit(),
            "a diagnostic code is an uppercase letter followed by four digits"
        );
        Self(code)
    }

    /// Returns the code's text.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// The program is rejected and no output is written.
    Error,
    /// The program compiles, but probably not as intended.
    Warning,
}

/// A message attached to a span of source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    span: Span,
    message: String,
}

impl Label {
    /// Returns the labelled span.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Returns the label's text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Whether rendered diagnostics contain ANSI colour codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorChoice {
    /// Colour output, for terminals.
    Always,
    /// Plain text, for files, pipes and snapshot tests.
    Never,
}

/// A problem found in user code.
///
/// Build one with [`Diagnostic::error`] or [`Diagnostic::warning`], then add labels, notes and
/// help lines:
///
/// ```
/// # use mooncake_span::{Code, Diagnostic, SourceDb, Span};
/// const MAY_BE_NIL: Code = Code::new("E0301");
///
/// let mut db = SourceDb::new();
/// let file = db.add("src/rename.mc", "model.Name = \"Hero\";\n")?;
/// let span = Span::new(file, 0..5);
/// let diagnostic = Diagnostic::error(MAY_BE_NIL, span, "value of type `Model?` may be nil")
///     .with_label(span, "`model` has type `Model?` here")
///     .with_help("check it first, or use `?.` / `?:`");
/// assert_eq!(diagnostic.code(), MAY_BE_NIL);
/// # Ok::<(), mooncake_span::FileTooLargeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Diagnostic {
    severity: Severity,
    code: Code,
    span: Span,
    message: String,
    labels: Vec<Label>,
    notes: Vec<String>,
    helps: Vec<String>,
}

impl Diagnostic {
    /// Creates an error located at `span`.
    pub fn error(code: Code, span: Span, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, span, message.into())
    }

    /// Creates a warning located at `span`.
    pub fn warning(code: Code, span: Span, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, span, message.into())
    }

    fn new(severity: Severity, code: Code, span: Span, message: String) -> Self {
        Self {
            severity,
            code,
            span,
            message,
            labels: Vec::new(),
            notes: Vec::new(),
            helps: Vec::new(),
        }
    }

    /// Adds a label pointing at `span`.
    pub fn with_label(mut self, span: Span, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: message.into(),
        });
        self
    }

    /// Adds a note explaining the problem.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds a line suggesting a fix.
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.helps.push(help.into());
        self
    }

    /// Returns the severity.
    pub fn severity(&self) -> Severity {
        self.severity
    }

    /// Returns the stable code.
    pub fn code(&self) -> Code {
        self.code
    }

    /// Returns the location shown in the diagnostic's header.
    pub fn span(&self) -> Span {
        self.span
    }

    /// Returns the headline message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the labels, in the order they were added.
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// Returns the notes, in the order they were added.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Returns the help lines, in the order they were added.
    pub fn helps(&self) -> &[String] {
        &self.helps
    }

    /// Writes the diagnostic as a source excerpt with its labels underlined.
    ///
    /// # Errors
    ///
    /// Returns any error from writing to `out`.
    ///
    /// # Panics
    ///
    /// Panics if a span refers to a file that isn't in `db`.
    pub fn write(
        &self,
        db: &SourceDb,
        color: ColorChoice,
        mut out: impl io::Write,
    ) -> io::Result<()> {
        // DESIGN.md uses rustc's `error[E0301]: …` header, but ariadne can only write
        // `[E0301] Error: …`, and it colours custom report kinds even with colour off. So
        // ariadne draws the body and the header is written here.
        let (severity, severity_color) = match self.severity {
            Severity::Error => ("error", Color::Red),
            Severity::Warning => ("warning", Color::Yellow),
        };
        let header = format!("{severity}[{}]:", self.code);
        match color {
            ColorChoice::Always => writeln!(out, "{} {}", header.fg(severity_color), self.message)?,
            ColorChoice::Never => writeln!(out, "{header} {}", self.message)?,
        }

        let config = Config::default()
            .with_color(color == ColorChoice::Always)
            .with_char_set(CharSet::Unicode)
            .with_index_type(IndexType::Byte);
        // ariadne starts a new excerpt when a label comes before the previous one in the file, so
        // labels are drawn in source order whatever order they were added in.
        let mut labels: Vec<&Label> = self.labels.iter().collect();
        labels.sort_by_key(|label| (label.span.file(), label.span.start(), label.span.end()));
        let mut report = Report::build(ReportKind::Error, ariadne_span(self.span))
            .with_config(config)
            .with_labels(labels.into_iter().map(|label| {
                ariadne::Label::new(ariadne_span(label.span)).with_message(&label.message)
            }));
        report.with_notes(&self.notes);
        report.with_helps(&self.helps);
        let mut body = Vec::new();
        report.finish().write(Cache::new(db), &mut body)?;
        // Without a message, ariadne's header is a single line.
        let header_end = body.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1);
        out.write_all(&body[header_end..])
    }

    /// Renders the diagnostic to a string; see [`Diagnostic::write`].
    ///
    /// # Panics
    ///
    /// Panics if a span refers to a file that isn't in `db`.
    pub fn render(&self, db: &SourceDb, color: ColorChoice) -> String {
        let mut out = Vec::new();
        self.write(db, color, &mut out)
            .expect("writing to a Vec<u8> cannot fail");
        String::from_utf8(out).expect("ariadne writes UTF-8")
    }
}

fn ariadne_span(span: Span) -> (FileId, std::ops::Range<usize>) {
    (span.file(), span.range())
}

/// Serves `SourceDb` files to ariadne, building each line index on first use.
struct Cache<'db> {
    db: &'db SourceDb,
    sources: HashMap<FileId, Source<&'db str>>,
}

impl<'db> Cache<'db> {
    fn new(db: &'db SourceDb) -> Self {
        Self {
            db,
            sources: HashMap::new(),
        }
    }
}

impl<'db> ariadne::Cache<FileId> for Cache<'db> {
    type Storage = &'db str;

    fn fetch(&mut self, id: &FileId) -> Result<&Source<&'db str>, impl fmt::Debug> {
        let source = match self.sources.entry(*id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Source::from(self.db.text(*id))),
        };
        Ok::<_, std::convert::Infallible>(source)
    }

    fn display<'a>(&self, id: &'a FileId) -> Option<impl fmt::Display + 'a> {
        Some(self.db.name(*id).to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAY_BE_NIL: Code = Code::new("E0301");
    const REDUNDANT_PARENS: Code = Code::new("W0001");

    #[test]
    #[should_panic(expected = "uppercase letter followed by four digits")]
    fn malformed_code_panics() {
        Code::new("E31");
    }

    #[test]
    fn renders_header_excerpt_label_and_help() {
        let mut db = SourceDb::new();
        let source = "fn rename(player: Player) {\n    let model = player.Character;\n    model.Name = \"Hero\";\n}\n";
        let file = db.add("src/rename.mc", source).unwrap();
        let start = u32::try_from(source.find("model.Name").unwrap()).unwrap();
        let span = Span::new(file, start..start + 5);
        let diagnostic = Diagnostic::error(MAY_BE_NIL, span, "value of type `Model?` may be nil")
            .with_label(span, "`model` has type `Model?` here")
            .with_help("check it first (`if model != nil { … }`), or use `?.` / `?:`");
        insta::assert_snapshot!(diagnostic.render(&db, ColorChoice::Never));
    }

    #[test]
    fn renders_warnings_notes_and_labels_in_two_files() {
        let mut db = SourceDb::new();
        let a = db.add("src/a.mc", "if (ready) { go(); }\n").unwrap();
        let b = db.add("src/b.mc", "let ready = true;\n").unwrap();
        let diagnostic = Diagnostic::warning(
            REDUNDANT_PARENS,
            Span::new(a, 3..10),
            "redundant parentheses",
        )
        .with_label(Span::new(a, 3..10), "remove these")
        .with_label(Span::new(b, 4..9), "`ready` is declared here")
        .with_note("conditions don't need parentheses");
        insta::assert_snapshot!(diagnostic.render(&db, ColorChoice::Never));
    }

    #[test]
    fn color_choice_controls_ansi_codes() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "x").unwrap();
        let diagnostic = Diagnostic::error(MAY_BE_NIL, Span::new(file, 0..1), "msg")
            .with_label(Span::new(file, 0..1), "here");
        assert!(
            diagnostic
                .render(&db, ColorChoice::Always)
                .contains('\u{1b}')
        );
        assert!(
            !diagnostic
                .render(&db, ColorChoice::Never)
                .contains('\u{1b}')
        );
    }

    #[test]
    fn spans_are_byte_offsets_after_multibyte_text() {
        let mut db = SourceDb::new();
        let source = "let s = \"héllo\"; boom";
        let file = db.add("a.mc", source).unwrap();
        let start = u32::try_from(source.find("boom").unwrap()).unwrap();
        let diagnostic = Diagnostic::error(MAY_BE_NIL, Span::new(file, start..start + 4), "msg")
            .with_label(Span::new(file, start..start + 4), "this is `boom`");
        insta::assert_snapshot!(diagnostic.render(&db, ColorChoice::Never));
    }
}
