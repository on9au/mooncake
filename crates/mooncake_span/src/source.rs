use thiserror::Error;

/// Identifies one file in a [`SourceDb`].
///
/// A `FileId` is only meaningful for the database that issued it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId(u32);

impl FileId {
    fn index(self) -> usize {
        // A u32 always fits in usize on the 32- and 64-bit targets the compiler supports.
        self.0 as usize
    }
}

/// Owns the text of every file in a compilation.
#[derive(Debug, Clone, Default)]
pub struct SourceDb {
    files: Vec<SourceFile>,
}

#[derive(Debug, Clone)]
struct SourceFile {
    name: String,
    text: String,
    /// The byte offset where each line starts; the first is always 0.
    line_starts: Vec<u32>,
}

/// A position in a file as a 0-based line and column.
///
/// The column counts UTF-16 code units, as source maps and the Language Server Protocol do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineCol {
    /// The 0-based line.
    pub line: u32,
    /// The 0-based column, in UTF-16 code units.
    pub col: u32,
}

impl SourceDb {
    /// Creates an empty database.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file and returns its id.
    ///
    /// `name` is the path shown in diagnostics, such as `src/rename.mc`.
    ///
    /// # Errors
    ///
    /// Returns [`FileTooLargeError`] if `text` is longer than `u32::MAX` bytes, because spans
    /// store offsets as `u32`.
    pub fn add(
        &mut self,
        name: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<FileId, FileTooLargeError> {
        let name = name.into();
        let text = text.into();
        if u32::try_from(text.len()).is_err() {
            return Err(FileTooLargeError {
                name,
                len: text.len(),
            });
        }
        let id = u32::try_from(self.files.len()).expect("fewer than 2^32 source files");
        let line_starts = line_starts(&text);
        self.files.push(SourceFile {
            name,
            text,
            line_starts,
        });
        Ok(FileId(id))
    }

    /// Replaces a file's text, as an editor does on every change. Spans into the old text are
    /// meaningless afterwards.
    ///
    /// # Errors
    ///
    /// Returns [`FileTooLargeError`] if `text` is longer than `u32::MAX` bytes; the file keeps
    /// its old text.
    ///
    /// # Panics
    ///
    /// Panics if `file` came from a different database.
    pub fn set_text(
        &mut self,
        file: FileId,
        text: impl Into<String>,
    ) -> Result<(), FileTooLargeError> {
        let text = text.into();
        if u32::try_from(text.len()).is_err() {
            return Err(FileTooLargeError {
                name: self.name(file).to_owned(),
                len: text.len(),
            });
        }
        let line_starts = line_starts(&text);
        let entry = self
            .files
            .get_mut(file.index())
            .unwrap_or_else(|| panic!("{file:?} does not belong to this SourceDb"));
        entry.text = text;
        entry.line_starts = line_starts;
        Ok(())
    }

    /// Returns the display name the file was added with.
    ///
    /// # Panics
    ///
    /// Panics if `file` came from a different database.
    pub fn name(&self, file: FileId) -> &str {
        &self.file(file).name
    }

    /// Returns the file's full text.
    ///
    /// # Panics
    ///
    /// Panics if `file` came from a different database.
    pub fn text(&self, file: FileId) -> &str {
        &self.file(file).text
    }

    /// Converts a byte offset into a line and a UTF-16 column. An offset inside a multi-byte
    /// character counts as that character's start, and offsets past the end count as the end.
    ///
    /// # Panics
    ///
    /// Panics if `file` came from a different database.
    pub fn line_col(&self, file: FileId, offset: u32) -> LineCol {
        let file = self.file(file);
        let line = file.line_starts.partition_point(|&start| start <= offset) - 1;
        let start = file.line_starts[line] as usize;
        let end = (offset as usize).min(file.text.len());
        let col: usize = file.text[start..]
            .char_indices()
            .take_while(|&(at, _)| start + at < end)
            .map(|(_, c)| c.len_utf16())
            .sum();
        LineCol {
            line: u32::try_from(line).expect("a file has fewer than 2^32 lines"),
            col: u32::try_from(col).expect("a line has fewer than 2^32 columns"),
        }
    }

    /// Converts a line and UTF-16 column back into a byte offset, the inverse of
    /// [`SourceDb::line_col`]. A column inside a surrogate pair counts as the character's start;
    /// columns past the line's end count as its end, and lines past the end as the file's end.
    ///
    /// # Panics
    ///
    /// Panics if `file` came from a different database.
    pub fn offset(&self, file: FileId, at: LineCol) -> u32 {
        let file = self.file(file);
        let Some(&start) = file.line_starts.get(at.line as usize) else {
            return u32::try_from(file.text.len()).expect("the length check keeps offsets in u32");
        };
        let line = &file.text[start as usize..];
        let line = line.split_inclusive('\n').next().unwrap_or("");
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut units = 0;
        let mut bytes = line.len();
        for (at_byte, c) in line.char_indices() {
            units += c.len_utf16();
            if units > at.col as usize {
                bytes = at_byte;
                break;
            }
        }
        start + u32::try_from(bytes).expect("the length check keeps offsets in u32")
    }

    /// Returns the ids of all files, in the order they were added.
    pub fn files(&self) -> impl ExactSizeIterator<Item = FileId> + use<> {
        let count = u32::try_from(self.files.len()).expect("fewer than 2^32 source files");
        (0..count).map(FileId)
    }

    fn file(&self, file: FileId) -> &SourceFile {
        self.files
            .get(file.index())
            .unwrap_or_else(|| panic!("{file:?} does not belong to this SourceDb"))
    }
}

/// The byte offset where each line of `text` starts. `text` fits in `u32`.
fn line_starts(text: &str) -> Vec<u32> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(at, _)| {
            u32::try_from(at + 1).expect("the length check keeps offsets within u32")
        }))
        .collect()
}

/// A source file is too long for its offsets to fit in a [`Span`](crate::Span).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{name} is {len} bytes, more than the {max} bytes a source file can have", max = u32::MAX)]
pub struct FileTooLargeError {
    name: String,
    len: usize,
}

impl FileTooLargeError {
    /// Returns the name of the rejected file.
    pub fn name(&self) -> &str {
        &self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_keep_their_name_and_text() {
        let mut db = SourceDb::new();
        let a = db.add("a.mc", "let x = 1;").unwrap();
        let b = db.add("b.mc", "").unwrap();
        assert_ne!(a, b);
        assert_eq!(db.name(a), "a.mc");
        assert_eq!(db.text(a), "let x = 1;");
        assert_eq!(db.text(b), "");
        assert_eq!(db.files().collect::<Vec<_>>(), [a, b]);
    }

    #[test]
    fn line_col_counts_lines_and_utf16_columns() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "ab\nh\u{e9}\u{1F600}x\n").unwrap();
        let at = |offset| {
            let lc = db.line_col(file, offset);
            (lc.line, lc.col)
        };
        assert_eq!(at(0), (0, 0));
        assert_eq!(at(2), (0, 2));
        assert_eq!(at(3), (1, 0));
        // `é` is 2 bytes and 1 UTF-16 unit; the emoji is 4 bytes and 2 units.
        assert_eq!(at(6), (1, 2));
        assert_eq!(at(10), (1, 4));
        assert_eq!(at(12), (2, 0));
        assert_eq!(at(99), (2, 0));
    }

    #[test]
    fn offset_inverts_line_col() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "ab\r\nh\u{e9}\u{1F600}x\n").unwrap();
        for offset in [0, 1, 2, 4, 5, 7, 11, 12, 13] {
            assert_eq!(db.offset(file, db.line_col(file, offset)), offset);
        }
        let at = |line, col| db.offset(file, LineCol { line, col });
        // Inside the surrogate pair, past the line's end (before `\r\n`), past the last line.
        assert_eq!(at(1, 3), 7);
        assert_eq!(at(0, 99), 2);
        assert_eq!(at(9, 0), 13);
    }

    #[test]
    fn set_text_replaces_text_and_lines() {
        let mut db = SourceDb::new();
        let file = db.add("a.mc", "one").unwrap();
        db.set_text(file, "a\nb").unwrap();
        assert_eq!(db.text(file), "a\nb");
        assert_eq!(db.line_col(file, 2), LineCol { line: 1, col: 0 });
    }

    #[test]
    #[should_panic(expected = "does not belong to this SourceDb")]
    fn foreign_file_id_panics() {
        let mut other = SourceDb::new();
        other.add("a.mc", "").unwrap();
        let id = other.add("b.mc", "").unwrap();
        SourceDb::new().text(id);
    }
}
