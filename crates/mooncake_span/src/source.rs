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
        self.files.push(SourceFile { name, text });
        Ok(FileId(id))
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
    #[should_panic(expected = "does not belong to this SourceDb")]
    fn foreign_file_id_panics() {
        let mut other = SourceDb::new();
        other.add("a.mc", "").unwrap();
        let id = other.add("b.mc", "").unwrap();
        SourceDb::new().text(id);
    }
}
