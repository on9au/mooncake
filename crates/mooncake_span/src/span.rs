use std::ops::Range;

use crate::FileId;

/// A byte range in one source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    file: FileId,
    start: u32,
    end: u32,
}

impl Span {
    /// Creates a span covering the bytes `range` of `file`.
    ///
    /// # Panics
    ///
    /// Panics if `range.start > range.end`.
    pub fn new(file: FileId, range: Range<u32>) -> Self {
        assert!(
            range.start <= range.end,
            "span start {} is after its end {}",
            range.start,
            range.end
        );
        Self {
            file,
            start: range.start,
            end: range.end,
        }
    }

    /// Returns the file the span points into.
    pub fn file(self) -> FileId {
        self.file
    }

    /// Returns the offset of the first byte.
    pub fn start(self) -> u32 {
        self.start
    }

    /// Returns the offset one past the last byte.
    pub fn end(self) -> u32 {
        self.end
    }

    /// Returns the byte range, ready for slicing the file's text.
    pub fn range(self) -> Range<usize> {
        // Offsets are u32, which fits in usize on every supported target.
        self.start as usize..self.end as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceDb;

    #[test]
    fn range_slices_the_spanned_text() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "let answer = 42;").unwrap();
        let span = Span::new(file, 4..10);
        assert_eq!(&db.text(file)[span.range()], "answer");
    }

    #[test]
    #[should_panic(expected = "span start 3 is after its end 2")]
    #[expect(
        clippy::reversed_empty_ranges,
        reason = "the reversed range is what's under test"
    )]
    fn reversed_range_panics() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "abc").unwrap();
        Span::new(file, 3..2);
    }
}
