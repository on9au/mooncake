//! Source files, spans and diagnostics shared by every compiler phase.
//!
//! Every phase reports user errors as [`Diagnostic`]s instead of failing, so this crate is the
//! common currency between the lexer, parser, checker and driver.

mod diagnostic;
mod registry;
mod source;
mod span;

pub use diagnostic::{Code, ColorChoice, Diagnostic, Label, Severity};
pub use registry::CodeDoc;
pub use source::{FileId, FileTooLargeError, LineCol, SourceDb};
pub use span::Span;
