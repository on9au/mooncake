//! Runs the compiler pipeline and collects outputs and diagnostics.
//!
//! The pipeline is the lexer and parser so far; later phases add themselves to [`check`].

use mooncake_span::{CodeDoc, Diagnostic, FileId, SourceDb};
use mooncake_syntax::FileKind;

/// Every diagnostic code the compiler can report, with its explanation, across all phases.
pub fn codes() -> impl Iterator<Item = &'static CodeDoc> {
    mooncake_syntax::CODES.iter()
}

/// Looks up a code's explanation for `mooncake explain`. The case of `code` doesn't matter.
pub fn explain(code: &str) -> Option<&'static CodeDoc> {
    codes().find(|doc| doc.code().as_str().eq_ignore_ascii_case(code))
}

/// Runs every phase that exists over one file and returns its diagnostics in source order.
///
/// The grammar follows the file name: `.d.mc` files are declaration files.
///
/// # Panics
///
/// Panics if `file` came from a different database.
pub fn check(db: &SourceDb, file: FileId) -> Vec<Diagnostic> {
    let kind = FileKind::from_file_name(db.name(file));
    mooncake_syntax::parse(db, file, kind)
        .diagnostics()
        .to_vec()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn codes_are_unique() {
        let mut seen = HashSet::new();
        for doc in codes() {
            assert!(
                seen.insert(doc.code()),
                "{} is registered twice",
                doc.code()
            );
        }
    }

    #[test]
    fn every_explanation_has_a_title() {
        for doc in codes() {
            assert!(
                !doc.title().is_empty(),
                "{} doesn't start with `# Title`",
                doc.code()
            );
        }
    }

    #[test]
    fn explain_ignores_case() {
        let doc = explain("e0006").expect("E0006 is registered");
        assert_eq!(doc.code().as_str(), "E0006");
        assert!(explain("E9999").is_none());
    }
}
