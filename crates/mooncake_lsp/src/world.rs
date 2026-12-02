//! The open documents and their analyses.
//!
//! Every query takes and returns byte offsets and [`Span`]s; the server converts them to LSP
//! positions. The declaration files are added and resolved once, when the world is created.

use std::cell::OnceCell;

use mooncake_driver::{Analysis, Context, Declarations, Unsupported};
use mooncake_sema::Hir;
use mooncake_sema::Typeck;
use mooncake_span::{Diagnostic, FileId, FileTooLargeError, SourceDb};
use mooncake_syntax::{FileKind, Parse};
use rustc_hash::FxHashMap;

use crate::completion::Completion;
use crate::index::Index;

/// The text of every open document, the built-in declaration files, and the latest analysis of
/// each document.
#[derive(Debug)]
pub struct World {
    db: SourceDb,
    decls: Declarations,
    docs: FxHashMap<FileId, Document>,
    globals: OnceCell<Vec<Completion>>,
}

#[derive(Debug)]
struct Document {
    context: Option<Context>,
    analysis: Option<FileAnalysis>,
    /// A copy of the document that completion edits, so the document's own analysis stays put.
    scratch: Option<FileId>,
    /// The analysis of the scratch copy, kept until the next completion.
    scratch_analysis: Option<FileAnalysis>,
}

/// One document run through every phase.
#[derive(Debug)]
pub(crate) struct FileAnalysis {
    pub(crate) file: FileId,
    pub(crate) parse: Parse,
    pub(crate) analysis: Analysis,
    /// What code generation doesn't support yet, found when the file has no errors.
    pub(crate) unsupported: Option<Unsupported>,
    pub(crate) index: Index,
}

/// Whether an analysis also runs code generation, to find unsupported features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lowering {
    Run,
    Skip,
}

impl FileAnalysis {
    fn new(
        db: &SourceDb,
        decls: &Declarations,
        file: FileId,
        context: Option<Context>,
        lowering: Lowering,
    ) -> Self {
        let parse = mooncake_syntax::parse(db, file, FileKind::from_file_name(db.name(file)));
        let (analysis, unsupported) = match lowering {
            Lowering::Run => {
                let compiled = mooncake_driver::compile_in(
                    db,
                    decls,
                    file,
                    context,
                    mooncake_driver::LowerOptions::default(),
                );
                let unsupported = match compiled.output {
                    Err(mooncake_driver::CompileError::Unsupported(unsupported)) => {
                        Some(unsupported)
                    }
                    _ => None,
                };
                (compiled.analysis, unsupported)
            }
            Lowering::Skip => (mooncake_driver::analyze_in(db, decls, file, context), None),
        };
        let index = Index::build(db.text(file), &analysis.hir, &analysis.typeck, file);
        Self {
            file,
            parse,
            analysis,
            unsupported,
            index,
        }
    }
}

/// What a query needs: the sources, the declaration files and one document's analysis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ctx<'w> {
    pub(crate) db: &'w SourceDb,
    pub(crate) decls: &'w Declarations,
    pub(crate) fa: &'w FileAnalysis,
    /// The declaration files' globals as completions, built on first use.
    pub(crate) globals: &'w OnceCell<Vec<Completion>>,
}

impl<'w> Ctx<'w> {
    pub(crate) fn hir(&self) -> &'w Hir {
        &self.fa.analysis.hir
    }

    pub(crate) fn typeck(&self) -> &'w Typeck {
        &self.fa.analysis.typeck
    }

    pub(crate) fn text(&self) -> &'w str {
        self.db.text(self.fa.file)
    }

    /// The parse of the file `file`: the document or a declaration file.
    pub(crate) fn parse_of(&self, file: FileId) -> Option<&'w Parse> {
        if file == self.fa.file {
            Some(&self.fa.parse)
        } else {
            self.decls.parse(file)
        }
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// Creates a world with the built-in declaration files and no documents.
    pub fn new() -> Self {
        let mut db = SourceDb::new();
        let decls = mooncake_driver::add_declarations(&mut db);
        Self {
            db,
            decls,
            docs: FxHashMap::default(),
            globals: OnceCell::new(),
        }
    }

    /// Creates a world from declaration files already added to `db` and resolved, such as a
    /// copy of another world's.
    pub fn with_declarations(db: SourceDb, decls: Declarations) -> Self {
        Self {
            db,
            decls,
            docs: FxHashMap::default(),
            globals: OnceCell::new(),
        }
    }

    /// The sources: the declaration files and every document opened so far.
    pub fn db(&self) -> &SourceDb {
        &self.db
    }

    /// Whether `file` is one of the built-in declaration files.
    pub fn is_declaration(&self, file: FileId) -> bool {
        self.decls.contains(file)
    }

    /// The built-in declaration files, by name.
    pub fn declaration_files(&self) -> impl Iterator<Item = (FileId, &str)> {
        self.db
            .files()
            .filter(|&file| self.decls.contains(file))
            .map(|file| (file, self.db.name(file)))
    }

    /// Adds a document and analyzes it. `name` decides the file's kind and role, as in a build:
    /// `.d.mc`, `.server.mc` and `.client.mc` suffixes count. `context` is the module context
    /// `mooncake.toml` maps the file to.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is too large for a source file.
    pub fn open(
        &mut self,
        name: &str,
        text: String,
        context: Option<Context>,
    ) -> Result<FileId, FileTooLargeError> {
        let file = self.db.add(name, text)?;
        self.docs.insert(
            file,
            Document {
                context,
                analysis: None,
                scratch: None,
                scratch_analysis: None,
            },
        );
        self.analyze(file);
        Ok(file)
    }

    /// Replaces a document's text and analyzes it again.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is too large for a source file; the document keeps its old
    /// text.
    pub fn change(&mut self, file: FileId, text: String) -> Result<(), FileTooLargeError> {
        self.set_text(file, text)?;
        self.analyze(file);
        Ok(())
    }

    /// Like [`World::change`], without analyzing; [`World::analyze`] catches up later.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is too large for a source file.
    pub fn set_text(&mut self, file: FileId, text: String) -> Result<(), FileTooLargeError> {
        self.db.set_text(file, text)?;
        if let Some(doc) = self.docs.get_mut(&file) {
            doc.analysis = None;
        }
        Ok(())
    }

    /// Changes the module context of a document.
    pub fn set_context(&mut self, file: FileId, context: Option<Context>) {
        if let Some(doc) = self.docs.get_mut(&file) {
            doc.context = context;
        }
        self.analyze(file);
    }

    /// Analyzes a document whose analysis is out of date.
    pub fn analyze(&mut self, file: FileId) {
        let Some(doc) = self.docs.get_mut(&file) else {
            return;
        };
        if doc.analysis.is_none() {
            doc.analysis = Some(FileAnalysis::new(
                &self.db,
                &self.decls,
                file,
                doc.context,
                Lowering::Run,
            ));
        }
    }

    /// The diagnostics of a document's latest analysis, and what code generation doesn't
    /// support yet when the file has no errors.
    pub fn diagnostics(&self, file: FileId) -> (&[Diagnostic], Option<&Unsupported>) {
        match self.docs.get(&file).and_then(|doc| doc.analysis.as_ref()) {
            Some(fa) => (&fa.analysis.diagnostics, fa.unsupported.as_ref()),
            None => (&[], None),
        }
    }

    /// Drops a closed document's analysis. Its id stays valid for reopening it.
    pub fn close(&mut self, file: FileId) {
        if let Some(doc) = self.docs.get_mut(&file) {
            doc.analysis = None;
        }
    }

    pub(crate) fn ctx(&self, file: FileId) -> Option<Ctx<'_>> {
        let fa = self.docs.get(&file)?.analysis.as_ref()?;
        Some(Ctx {
            db: &self.db,
            decls: &self.decls,
            fa,
            globals: &self.globals,
        })
    }

    /// Analyzes `text` as if it were `file`'s, in a scratch copy, for completion.
    pub(crate) fn scratch(&mut self, file: FileId, text: String) -> Option<Ctx<'_>> {
        let doc = self.docs.get(&file)?;
        let context = doc.context;
        let scratch = match doc.scratch {
            Some(scratch) => {
                self.db.set_text(scratch, text).ok()?;
                scratch
            }
            None => {
                let name = self.db.name(file).to_owned();
                let scratch = self.db.add(name, text).ok()?;
                self.docs.get_mut(&file)?.scratch = Some(scratch);
                scratch
            }
        };
        let fa = FileAnalysis::new(&self.db, &self.decls, scratch, context, Lowering::Skip);
        let doc = self.docs.get_mut(&file)?;
        let fa = &*doc.scratch_analysis.insert(fa);
        Some(Ctx {
            db: &self.db,
            decls: &self.decls,
            fa,
            globals: &self.globals,
        })
    }
}
