//! The open documents, the projects they belong to, and their analyses.
//!
//! Every query takes and returns byte offsets and [`Span`]s; the server converts them to LSP
//! positions. The declaration files are added and resolved once, when the world is created.
//!
//! A document under a project's source directory is analyzed with every other source file of
//! the project, read from disk unless it's open too, so its imports resolve (DESIGN.md §3.13).
//! One analysis serves every open document of the project.

use std::cell::OnceCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mooncake_driver::{
    Analysis, CompileError, Context, Declarations, Layout, LowerOptions, Project, ProjectFile,
    Unsupported,
};
use mooncake_sema::Hir;
use mooncake_sema::Typeck;
use mooncake_sema::hir::FileRole;
use mooncake_span::{Diagnostic, FileId, FileTooLargeError, SourceDb};
use mooncake_syntax::{FileKind, Parse};
use rustc_hash::FxHashMap;

use crate::completion::Completion;
use crate::index::Index;

/// The text of every open document and of the other files of their projects, the built-in
/// declaration files, and the latest analysis of each document.
#[derive(Debug)]
pub struct World {
    db: SourceDb,
    decls: Declarations,
    docs: FxHashMap<FileId, Document>,
    projects: Vec<ProjectState>,
    globals: OnceCell<Vec<Completion>>,
}

/// A project some open document belongs to.
#[derive(Debug)]
struct ProjectState {
    project: Project,
    layout: Layout,
    /// Every source file, with its path relative to the project root.
    files: Vec<(PathBuf, FileId)>,
}

#[derive(Debug)]
struct Document {
    context: Option<Context>,
    /// The project it belongs to, an index into `World::projects`.
    project: Option<usize>,
    analysis: Option<FileAnalysis>,
    /// A copy of the document that completion edits, so the document's own analysis stays put.
    scratch: Option<FileId>,
    /// The analysis of the scratch copy, kept until the next completion.
    scratch_analysis: Option<FileAnalysis>,
}

/// One analysis of a set of files, shared by the documents it covers.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) analysis: Analysis,
    /// The parse of every file analyzed.
    parses: FxHashMap<FileId, Parse>,
}

/// One document's view of an analysis.
#[derive(Debug)]
pub(crate) struct FileAnalysis {
    pub(crate) file: FileId,
    shared: Rc<Shared>,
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
    fn new(db: &SourceDb, file: FileId, shared: &Rc<Shared>, lowering: Lowering) -> Self {
        let unsupported = match lowering {
            Lowering::Run => {
                match mooncake_driver::lower(db, &shared.analysis, file, LowerOptions::default()) {
                    Err(CompileError::Unsupported(unsupported)) => Some(unsupported),
                    _ => None,
                }
            }
            Lowering::Skip => None,
        };
        let index = Index::build(
            db.text(file),
            &shared.analysis.hir,
            &shared.analysis.typeck,
            file,
        );
        Self {
            file,
            shared: Rc::clone(shared),
            unsupported,
            index,
        }
    }

    pub(crate) fn analysis(&self) -> &Analysis {
        &self.shared.analysis
    }
}

/// Analyzes `files` together.
fn analyze(db: &SourceDb, decls: &Declarations, files: &[ProjectFile]) -> Rc<Shared> {
    let parses = files
        .iter()
        .map(|input| {
            let kind = FileKind::from_file_name(db.name(input.file));
            (input.file, mooncake_syntax::parse(db, input.file, kind))
        })
        .collect();
    let analysis = mooncake_driver::analyze_project(db, decls, files);
    Rc::new(Shared { analysis, parses })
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
        &self.fa.shared.analysis.hir
    }

    pub(crate) fn typeck(&self) -> &'w Typeck {
        &self.fa.shared.analysis.typeck
    }

    pub(crate) fn text(&self) -> &'w str {
        self.db.text(self.fa.file)
    }

    /// The parse of the file `file`: the document, another file of its project, or a
    /// declaration file.
    pub(crate) fn parse_of(&self, file: FileId) -> Option<&'w Parse> {
        self.fa
            .shared
            .parses
            .get(&file)
            .or_else(|| self.decls.parse(file))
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
        Self::with_declarations(db, decls)
    }

    /// Creates a world from declaration files already added to `db` and resolved, such as a
    /// copy of another world's.
    pub fn with_declarations(db: SourceDb, decls: Declarations) -> Self {
        Self {
            db,
            decls,
            docs: FxHashMap::default(),
            projects: Vec::new(),
            globals: OnceCell::new(),
        }
    }

    /// The sources: the declaration files, every document opened so far and the other files of
    /// their projects.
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

    /// Where a project's file is on disk.
    pub fn path(&self, file: FileId) -> Option<PathBuf> {
        self.projects.iter().find_map(|state| {
            state
                .files
                .iter()
                .find(|&&(_, f)| f == file)
                .map(|(rel, _)| state.project.root.join(rel))
        })
    }

    /// Adds a document outside any project and analyzes it. `name` decides the file's kind and
    /// role, as in a build: `.d.mc`, `.server.mc` and `.client.mc` suffixes count. `context` is
    /// the module context `mooncake.toml` maps the file to.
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
        self.docs.insert(file, Document::new(context, None));
        self.analyze(file);
        Ok(file)
    }

    /// Adds the document at `path` with its editor text. A file under a project's source
    /// directory joins the project, whose other files are read from disk; any other file is
    /// analyzed on its own, with the context `mooncake.toml` gives it.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is too large for a source file.
    pub fn open_path(&mut self, path: &Path, text: String) -> Result<FileId, FileTooLargeError> {
        let project = path.parent().and_then(|dir| Project::discover(dir).ok());
        let rel = project
            .as_ref()
            .and_then(|project| path.strip_prefix(&project.root).ok())
            .map(Path::to_path_buf);
        let (Some(project), Some(rel)) = (project, rel) else {
            let name = path.to_string_lossy().replace('\\', "/");
            return self.open(&name, text, None);
        };
        let name = slash(&rel);
        if project.paths_of(&rel).is_none() {
            let context = match FileRole::from_file_name(&name) {
                FileRole::Module => project.manifest.contexts.context_of(&rel),
                _ => None,
            };
            return self.open(&name, text, context);
        }
        let index = self.project_index(project);
        let state = &mut self.projects[index];
        let file = match state.files.iter().find(|(p, _)| *p == rel) {
            Some(&(_, file)) => {
                self.db.set_text(file, text)?;
                file
            }
            None => {
                let file = self.db.add(&name, text)?;
                state.files.push((rel, file));
                file
            }
        };
        self.docs.insert(file, Document::new(None, Some(index)));
        self.invalidate(file);
        self.analyze(file);
        Ok(file)
    }

    /// The project at `project.root`, loading its source files the first time.
    fn project_index(&mut self, project: Project) -> usize {
        if let Some(index) = self
            .projects
            .iter()
            .position(|state| state.project.root == project.root)
        {
            return index;
        }
        let layout = Layout::load(&project.root, &project.manifest.build.out)
            .unwrap_or_else(|_| Layout::rojo_init(&project.manifest.build.out));
        let mut files = Vec::new();
        for rel in project.source_files().unwrap_or_default() {
            let Ok(text) = fs::read_to_string(project.root.join(&rel)) else {
                continue;
            };
            if let Ok(file) = self.db.add(slash(&rel), text) {
                files.push((rel, file));
            }
        }
        self.projects.push(ProjectState {
            project,
            layout,
            files,
        });
        self.projects.len() - 1
    }

    /// The open documents whose analysis depends on `file`: itself, and the open documents of
    /// its project.
    pub fn affected(&self, file: FileId) -> Vec<FileId> {
        let project = self.docs.get(&file).and_then(|doc| doc.project);
        match project {
            None => vec![file],
            Some(index) => self
                .docs
                .iter()
                .filter(|(_, doc)| doc.project == Some(index))
                .map(|(&f, _)| f)
                .collect(),
        }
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

    /// Like [`World::change`], without analyzing; [`World::analyze`] catches up later. Every
    /// document in [`World::affected`] needs analyzing again.
    ///
    /// # Errors
    ///
    /// Returns an error if the text is too large for a source file.
    pub fn set_text(&mut self, file: FileId, text: String) -> Result<(), FileTooLargeError> {
        self.db.set_text(file, text)?;
        self.invalidate(file);
        Ok(())
    }

    /// Drops the analyses that depend on `file`.
    fn invalidate(&mut self, file: FileId) {
        for affected in self.affected(file) {
            if let Some(doc) = self.docs.get_mut(&affected) {
                doc.analysis = None;
            }
        }
    }

    /// Changes the module context of a document outside a project.
    pub fn set_context(&mut self, file: FileId, context: Option<Context>) {
        if let Some(doc) = self.docs.get_mut(&file) {
            doc.context = context;
            doc.analysis = None;
        }
        self.analyze(file);
    }

    /// What the project knows about each of a project's files, with `file` standing in for
    /// `instead`, if given.
    fn project_files(&self, index: usize, swap: Option<(FileId, FileId)>) -> Vec<ProjectFile> {
        let state = &self.projects[index];
        state
            .files
            .iter()
            .map(|(rel, file)| {
                let file = match swap {
                    Some((instead, scratch)) if instead == *file => scratch,
                    _ => *file,
                };
                state.project.project_file(&state.layout, file, rel)
            })
            .collect()
    }

    /// Analyzes a document whose analysis is out of date, and the other open documents of its
    /// project with it.
    pub fn analyze(&mut self, file: FileId) {
        let Some(doc) = self.docs.get(&file) else {
            return;
        };
        if doc.analysis.is_some() {
            return;
        }
        match doc.project {
            None => {
                let mut input = ProjectFile::standalone(file);
                input.context = doc.context;
                let shared = analyze(&self.db, &self.decls, &[input]);
                let fa = FileAnalysis::new(&self.db, file, &shared, Lowering::Run);
                if let Some(doc) = self.docs.get_mut(&file) {
                    doc.analysis = Some(fa);
                }
            }
            Some(index) => {
                let files = self.project_files(index, None);
                let shared = analyze(&self.db, &self.decls, &files);
                for affected in self.affected(file) {
                    let fa = FileAnalysis::new(&self.db, affected, &shared, Lowering::Run);
                    if let Some(doc) = self.docs.get_mut(&affected) {
                        doc.analysis = Some(fa);
                    }
                }
            }
        }
    }

    /// The diagnostics of a document's latest analysis, and what code generation doesn't
    /// support yet when the file has no errors. The diagnostics may include other files'.
    pub fn diagnostics(&self, file: FileId) -> (&[Diagnostic], Option<&Unsupported>) {
        match self.docs.get(&file).and_then(|doc| doc.analysis.as_ref()) {
            Some(fa) => (&fa.analysis().diagnostics, fa.unsupported.as_ref()),
            None => (&[], None),
        }
    }

    /// Drops a closed document's analysis. Its id stays valid for reopening it. A project file
    /// goes back to its text on disk, which the project's other documents then see, or leaves
    /// the project if it was never saved.
    pub fn close(&mut self, file: FileId) {
        let Some(path) = self.path(file) else {
            if let Some(doc) = self.docs.get_mut(&file) {
                doc.analysis = None;
            }
            return;
        };
        self.invalidate(file);
        match fs::read_to_string(path) {
            Ok(text) => {
                let _ = self.db.set_text(file, text);
            }
            Err(_) => {
                for state in &mut self.projects {
                    state.files.retain(|&(_, f)| f != file);
                }
            }
        }
        self.docs.remove(&file);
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
        let project = doc.project;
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
        let files = match project {
            Some(index) => self.project_files(index, Some((file, scratch))),
            None => {
                let mut input = ProjectFile::standalone(scratch);
                input.context = context;
                vec![input]
            }
        };
        let shared = analyze(&self.db, &self.decls, &files);
        let fa = FileAnalysis::new(&self.db, scratch, &shared, Lowering::Skip);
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

impl Document {
    fn new(context: Option<Context>, project: Option<usize>) -> Self {
        Self {
            context,
            project,
            analysis: None,
            scratch: None,
            scratch_analysis: None,
        }
    }
}

fn slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
