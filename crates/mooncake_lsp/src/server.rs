//! The Language Server Protocol side: messages in, answers out.
//!
//! Every handler converts LSP positions (UTF-16 columns) to byte offsets, asks the [`World`],
//! and converts back. Changes are applied as they arrive but analyzed only once the message
//! queue is empty or a request needs the result, so a burst of typing costs one analysis.

use std::path::{Path, PathBuf};

use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
    Notification as LspNotification, PublishDiagnostics,
};
use lsp_types::request::{
    Completion as CompletionRequest, DocumentHighlightRequest, DocumentSymbolRequest,
    GotoDefinition, HoverRequest, References, Request as LspRequest, SemanticTokensFullRequest,
};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemTag, CompletionOptions, CompletionParams,
    CompletionResponse, DiagnosticRelatedInformation, DiagnosticSeverity, DocumentHighlight,
    DocumentHighlightKind, DocumentHighlightParams, DocumentSymbol, DocumentSymbolParams,
    DocumentSymbolResponse, Documentation, GotoDefinitionParams, GotoDefinitionResponse,
    HoverContents, HoverParams, HoverProviderCapability, InitializeParams, Location, MarkupContent,
    MarkupKind, NumberOrString, OneOf, Position, PublishDiagnosticsParams, Range, ReferenceParams,
    SemanticTokenModifier, SemanticTokenType, SemanticTokens, SemanticTokensFullOptions,
    SemanticTokensLegend, SemanticTokensOptions, SemanticTokensParams, SemanticTokensResult,
    SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, TextDocumentIdentifier,
    TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind, Url,
};
use mooncake_driver::{Context, Project};
use mooncake_sema::hir::FileRole;
use mooncake_span::{FileId, LineCol, Severity, SourceDb, Span};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::completion::CompletionKind;
use crate::symbols::{Symbol, SymbolKind};
use crate::tokens::{TokenType, modifier};
use crate::world::World;

/// Why the server stopped before the client asked it to exit.
#[derive(Debug, Error)]
pub enum ServerError {
    /// The client broke the protocol, or the connection failed.
    #[error(transparent)]
    Protocol(#[from] lsp_server::ProtocolError),
    /// The `initialize` request's parameters are malformed.
    #[error("invalid initialize parameters: {0}")]
    Initialize(#[from] serde_json::Error),
    /// The client went away without `shutdown` and `exit`.
    #[error("the client disconnected")]
    Disconnected,
}

/// Runs the server over `connection` until the client shuts it down.
///
/// # Errors
///
/// Returns an error if the client breaks the protocol or disconnects.
pub fn run(connection: &Connection) -> Result<(), ServerError> {
    let (id, params) = connection.initialize_start()?;
    let _params: InitializeParams = serde_json::from_value(params)?;
    let result = serde_json::json!({
        "capabilities": capabilities(),
        "serverInfo": ServerInfo {
            name: "mooncake-lsp".to_owned(),
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        },
    });
    connection.initialize_finish(id, result)?;

    let mut server = Server {
        connection,
        world: World::new(),
        files: FxHashMap::default(),
        uris: FxHashMap::default(),
        dirty: FxHashSet::default(),
        declaration_dir: None,
    };
    for message in &connection.receiver {
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    return Ok(());
                }
                server.flush()?;
                server.request(request)?;
            }
            Message::Notification(notification) => server.notification(notification)?,
            Message::Response(_) => {}
        }
        if connection.receiver.is_empty() {
            server.flush()?;
        }
    }
    Err(ServerError::Disconnected)
}

/// What the server can do.
pub fn capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(vec![".".to_owned()]),
            ..CompletionOptions::default()
        }),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                legend: SemanticTokensLegend {
                    token_types: TokenType::ALL
                        .iter()
                        .map(|ty| SemanticTokenType::new(ty.name()))
                        .collect(),
                    token_modifiers: modifier::NAMES
                        .iter()
                        .map(|&name| SemanticTokenModifier::new(name))
                        .collect(),
                },
                full: Some(SemanticTokensFullOptions::Bool(true)),
                range: None,
                ..SemanticTokensOptions::default()
            },
        )),
        ..ServerCapabilities::default()
    }
}

struct Server<'c> {
    connection: &'c Connection,
    world: World,
    /// Every document opened so far, by URI. A reopened document keeps its id.
    files: FxHashMap<Url, FileId>,
    uris: FxHashMap<FileId, Url>,
    /// Open documents changed since their diagnostics were last published.
    dirty: FxHashSet<FileId>,
    /// Where the built-in declaration files were written for go to definition, once they
    /// have been: `Some(None)` if writing them failed.
    declaration_dir: Option<Option<PathBuf>>,
}

impl Server<'_> {
    fn send(&self, message: Message) -> Result<(), ServerError> {
        self.connection
            .sender
            .send(message)
            .map_err(|_| ServerError::Disconnected)
    }

    // ---- documents --------------------------------------------------------------------------

    fn notification(&mut self, notification: Notification) -> Result<(), ServerError> {
        match notification.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let Some(params) =
                    parse::<lsp_types::DidOpenTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                let doc = params.text_document;
                self.open(doc.uri, doc.text);
            }
            DidChangeTextDocument::METHOD => {
                let Some(params) =
                    parse::<lsp_types::DidChangeTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                // Full sync: the last change holds the whole text.
                if let (Some(&file), Some(change)) = (
                    self.files.get(&params.text_document.uri),
                    params.content_changes.into_iter().last(),
                ) && self.world.set_text(file, change.text).is_ok()
                {
                    self.dirty.insert(file);
                }
            }
            DidCloseTextDocument::METHOD => {
                let Some(params) =
                    parse::<lsp_types::DidCloseTextDocumentParams>(notification.params)
                else {
                    return Ok(());
                };
                let uri = params.text_document.uri;
                if let Some(&file) = self.files.get(&uri) {
                    self.world.close(file);
                    self.dirty.remove(&file);
                    self.publish(uri, Vec::new())?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn open(&mut self, uri: Url, text: String) {
        let path = uri.to_file_path().ok();
        // A built-in declaration file opened through go to definition is shown as is.
        if let (Some(path), Some(Some(dir))) = (&path, &self.declaration_dir)
            && path.starts_with(dir)
        {
            return;
        }
        let (name, context) = match &path {
            Some(path) => name_and_context(path),
            None => (
                uri.path_segments()
                    .and_then(|mut segments| segments.next_back())
                    .unwrap_or("untitled.mc")
                    .to_owned(),
                None,
            ),
        };
        let file = match self.files.get(&uri) {
            Some(&file) => {
                if self.world.set_text(file, text).is_err() {
                    return;
                }
                self.world.set_context(file, context);
                file
            }
            None => {
                let Ok(file) = self.world.open(&name, text, context) else {
                    return;
                };
                self.files.insert(uri.clone(), file);
                self.uris.insert(file, uri);
                file
            }
        };
        self.dirty.insert(file);
    }

    /// Analyzes changed documents and publishes their diagnostics.
    fn flush(&mut self) -> Result<(), ServerError> {
        let dirty: Vec<FileId> = self.dirty.drain().collect();
        for file in dirty {
            self.world.analyze(file);
            let Some(uri) = self.uris.get(&file).cloned() else {
                continue;
            };
            let diagnostics = self.diagnostics(file, &uri);
            self.publish(uri, diagnostics)?;
        }
        Ok(())
    }

    fn publish(
        &self,
        uri: Url,
        diagnostics: Vec<lsp_types::Diagnostic>,
    ) -> Result<(), ServerError> {
        let params = PublishDiagnosticsParams {
            uri,
            diagnostics,
            version: None,
        };
        self.send(Message::Notification(Notification::new(
            PublishDiagnostics::METHOD.to_owned(),
            params,
        )))
    }

    fn diagnostics(&self, file: FileId, uri: &Url) -> Vec<lsp_types::Diagnostic> {
        let db = self.world.db();
        let (diagnostics, unsupported) = self.world.diagnostics(file);
        let mut out: Vec<lsp_types::Diagnostic> = diagnostics
            .iter()
            .filter(|d| d.span().file() == file)
            .map(|d| {
                let mut message = d.message().to_owned();
                for note in d.notes() {
                    message.push_str(&format!("\nnote: {note}"));
                }
                for help in d.helps() {
                    message.push_str(&format!("\nhelp: {help}"));
                }
                let related: Vec<DiagnosticRelatedInformation> = d
                    .labels()
                    .iter()
                    .filter(|label| label.span() != d.span() && label.span().file() == file)
                    .map(|label| DiagnosticRelatedInformation {
                        location: Location {
                            uri: uri.clone(),
                            range: range(db, label.span()),
                        },
                        message: label.message().to_owned(),
                    })
                    .collect();
                lsp_types::Diagnostic {
                    range: range(db, d.span()),
                    severity: Some(match d.severity() {
                        Severity::Error => DiagnosticSeverity::ERROR,
                        Severity::Warning => DiagnosticSeverity::WARNING,
                    }),
                    code: Some(NumberOrString::String(d.code().as_str().to_owned())),
                    source: Some("mooncake".to_owned()),
                    message,
                    related_information: (!related.is_empty()).then_some(related),
                    ..lsp_types::Diagnostic::default()
                }
            })
            .collect();
        if let Some(unsupported) = unsupported {
            out.push(lsp_types::Diagnostic {
                range: range(db, unsupported.span),
                severity: Some(DiagnosticSeverity::ERROR),
                source: Some("mooncake".to_owned()),
                message: unsupported.to_string(),
                ..lsp_types::Diagnostic::default()
            });
        }
        out
    }

    // ---- requests ---------------------------------------------------------------------------

    fn request(&mut self, request: Request) -> Result<(), ServerError> {
        match request.method.as_str() {
            HoverRequest::METHOD => self.handle::<HoverRequest>(request, Self::hover),
            GotoDefinition::METHOD => self.handle::<GotoDefinition>(request, Self::definition),
            References::METHOD => self.handle::<References>(request, Self::references),
            DocumentHighlightRequest::METHOD => {
                self.handle::<DocumentHighlightRequest>(request, Self::highlights)
            }
            DocumentSymbolRequest::METHOD => {
                self.handle::<DocumentSymbolRequest>(request, Self::symbols)
            }
            SemanticTokensFullRequest::METHOD => {
                self.handle::<SemanticTokensFullRequest>(request, Self::semantic_tokens)
            }
            CompletionRequest::METHOD => {
                self.handle::<CompletionRequest>(request, Self::completion)
            }
            _ => self.send(Message::Response(Response::new_err(
                request.id,
                ErrorCode::MethodNotFound as i32,
                format!("unknown request {}", request.method),
            ))),
        }
    }

    fn handle<R>(
        &mut self,
        request: Request,
        handler: impl FnOnce(&mut Self, R::Params) -> R::Result,
    ) -> Result<(), ServerError>
    where
        R: LspRequest,
        R::Params: DeserializeOwned,
        R::Result: Serialize,
    {
        let id: RequestId = request.id;
        let response = match serde_json::from_value::<R::Params>(request.params) {
            Ok(params) => {
                let result = handler(self, params);
                Response::new_ok(id, result)
            }
            Err(error) => Response::new_err(id, ErrorCode::InvalidParams as i32, error.to_string()),
        };
        self.send(Message::Response(response))
    }

    /// The document and byte offset a position names.
    fn locate(&self, at: &TextDocumentPositionParams) -> Option<(FileId, u32)> {
        let file = *self.files.get(&at.text_document.uri)?;
        let offset = self.world.db().offset(
            file,
            LineCol {
                line: at.position.line,
                col: at.position.character,
            },
        );
        Some((file, offset))
    }

    fn file(&self, doc: &TextDocumentIdentifier) -> Option<FileId> {
        self.files.get(&doc.uri).copied()
    }

    fn hover(&mut self, params: HoverParams) -> Option<lsp_types::Hover> {
        let (file, offset) = self.locate(&params.text_document_position_params)?;
        let hover = self.world.hover(file, offset)?;
        Some(lsp_types::Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: hover.markdown,
            }),
            range: Some(range(self.world.db(), hover.span)),
        })
    }

    fn definition(&mut self, params: GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
        let (file, offset) = self.locate(&params.text_document_position_params)?;
        let span = self.world.definition(file, offset)?;
        let location = self.location(span)?;
        Some(GotoDefinitionResponse::Scalar(location))
    }

    fn references(&mut self, params: ReferenceParams) -> Option<Vec<Location>> {
        let (file, offset) = self.locate(&params.text_document_position)?;
        let include_decl = params.context.include_declaration;
        let mut locations: Vec<Location> = self
            .world
            .references(file, offset)
            .into_iter()
            .filter(|r| include_decl || !r.decl)
            .filter_map(|r| self.location(r.span))
            .collect();
        // The declaration may be in a declaration file.
        if include_decl
            && let Some(decl) = self.world.definition(file, offset)
            && decl.file() != file
            && let Some(location) = self.location(decl)
        {
            locations.insert(0, location);
        }
        Some(locations)
    }

    fn highlights(&mut self, params: DocumentHighlightParams) -> Option<Vec<DocumentHighlight>> {
        let (file, offset) = self.locate(&params.text_document_position_params)?;
        let db = self.world.db();
        Some(
            self.world
                .references(file, offset)
                .into_iter()
                .map(|r| DocumentHighlight {
                    range: range(db, r.span),
                    kind: Some(if r.decl {
                        DocumentHighlightKind::WRITE
                    } else {
                        DocumentHighlightKind::READ
                    }),
                })
                .collect(),
        )
    }

    fn symbols(&mut self, params: DocumentSymbolParams) -> Option<DocumentSymbolResponse> {
        let file = self.file(&params.text_document)?;
        let db = self.world.db();
        let symbols = self
            .world
            .symbols(file)
            .into_iter()
            .map(|symbol| document_symbol(db, symbol))
            .collect();
        Some(DocumentSymbolResponse::Nested(symbols))
    }

    fn semantic_tokens(&mut self, params: SemanticTokensParams) -> Option<SemanticTokensResult> {
        let file = self.file(&params.text_document)?;
        let db = self.world.db();
        let mut data = Vec::new();
        let (mut line, mut col) = (0, 0);
        for token in self.world.semantic_tokens(file) {
            let start = db.line_col(file, token.span.start());
            let end = db.line_col(file, token.span.end());
            let delta_line = start.line - line;
            let delta_start = if delta_line == 0 {
                start.col - col
            } else {
                start.col
            };
            data.push(lsp_types::SemanticToken {
                delta_line,
                delta_start,
                length: end.col - start.col,
                token_type: TokenType::ALL
                    .iter()
                    .position(|&ty| ty == token.ty)
                    .and_then(|index| u32::try_from(index).ok())
                    .unwrap_or_default(),
                token_modifiers_bitset: token.modifiers,
            });
            (line, col) = (start.line, start.col);
        }
        Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        }))
    }

    fn completion(&mut self, params: CompletionParams) -> Option<CompletionResponse> {
        let (file, offset) = self.locate(&params.text_document_position)?;
        let items = self
            .world
            .completions(file, offset)
            .into_iter()
            .map(|item| CompletionItem {
                label: item.label,
                kind: Some(completion_kind(item.kind)),
                detail: item.detail,
                documentation: item.docs.map(|docs| {
                    Documentation::MarkupContent(MarkupContent {
                        kind: MarkupKind::Markdown,
                        value: docs,
                    })
                }),
                tags: item.deprecated.then(|| vec![CompletionItemTag::DEPRECATED]),
                ..CompletionItem::default()
            })
            .collect();
        Some(CompletionResponse::Array(items))
    }

    // ---- locations --------------------------------------------------------------------------

    /// Where a span is, for the client: an open document, or a built-in declaration file
    /// written out to a cache directory.
    fn location(&mut self, span: Span) -> Option<Location> {
        let uri = match self.uris.get(&span.file()) {
            Some(uri) => uri.clone(),
            None if self.world.is_declaration(span.file()) => {
                let dir = self.declaration_dir()?;
                let path = dir.join(self.world.db().name(span.file()));
                Url::from_file_path(path).ok()?
            }
            None => return None,
        };
        Some(Location {
            uri,
            range: range(self.world.db(), span),
        })
    }

    fn declaration_dir(&mut self) -> Option<PathBuf> {
        if self.declaration_dir.is_none() {
            self.declaration_dir = Some(write_declarations(&self.world));
        }
        self.declaration_dir.clone().flatten()
    }
}

/// Writes the built-in declaration files to a cache directory named after the compiler's
/// version and their contents, and returns it.
fn write_declarations(world: &World) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (file, _) in world.declaration_files() {
        world.db().text(file).hash(&mut hasher);
    }
    let name = format!(
        "declarations-{}-{:016x}",
        env!("CARGO_PKG_VERSION"),
        hasher.finish()
    );
    let caches = [
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(|home| Path::new(&home).join(".cache")),
        Some(std::env::temp_dir()),
    ];
    caches
        .into_iter()
        .flatten()
        .map(|cache| cache.join("mooncake").join(&name))
        .find(|dir| write_into(world, dir).is_ok())
}

fn write_into(world: &World, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (file, name) in world.declaration_files() {
        let path = dir.join(name);
        if !path.is_file() {
            std::fs::write(&path, world.db().text(file))?;
        }
    }
    Ok(())
}

/// A document's name in the compiler, relative to its project, and the context
/// `mooncake.toml` maps it to.
fn name_and_context(path: &Path) -> (String, Option<Context>) {
    let project = path.parent().and_then(|dir| Project::discover(dir).ok());
    let rel = project
        .as_ref()
        .and_then(|project| path.strip_prefix(&project.root).ok())
        .unwrap_or(path);
    let name = rel.to_string_lossy().replace('\\', "/");
    let context = match FileRole::from_file_name(&name) {
        FileRole::Module => project.and_then(|project| project.manifest.contexts.context_of(rel)),
        _ => None,
    };
    (name, context)
}

fn parse<P: DeserializeOwned>(params: serde_json::Value) -> Option<P> {
    serde_json::from_value(params).ok()
}

fn range(db: &SourceDb, span: Span) -> Range {
    let start = db.line_col(span.file(), span.start());
    let end = db.line_col(span.file(), span.end());
    Range {
        start: Position {
            line: start.line,
            character: start.col,
        },
        end: Position {
            line: end.line,
            character: end.col,
        },
    }
}

fn document_symbol(db: &SourceDb, symbol: Symbol) -> DocumentSymbol {
    #[expect(
        deprecated,
        reason = "`deprecated` is a required field of the LSP type"
    )]
    DocumentSymbol {
        name: symbol.name,
        detail: None,
        kind: match symbol.kind {
            SymbolKind::Function => lsp_types::SymbolKind::FUNCTION,
            SymbolKind::Method => lsp_types::SymbolKind::METHOD,
            SymbolKind::Class => lsp_types::SymbolKind::CLASS,
            SymbolKind::Interface => lsp_types::SymbolKind::INTERFACE,
            SymbolKind::Impl => lsp_types::SymbolKind::OBJECT,
            SymbolKind::Field => lsp_types::SymbolKind::FIELD,
            SymbolKind::Variable => lsp_types::SymbolKind::VARIABLE,
            SymbolKind::Namespace => lsp_types::SymbolKind::NAMESPACE,
            SymbolKind::Constructor => lsp_types::SymbolKind::CONSTRUCTOR,
            SymbolKind::Operator => lsp_types::SymbolKind::OPERATOR,
        },
        tags: None,
        deprecated: None,
        range: range(db, symbol.span),
        selection_range: range(db, symbol.name_span),
        children: Some(
            symbol
                .children
                .into_iter()
                .map(|child| document_symbol(db, child))
                .collect(),
        ),
    }
}

fn completion_kind(kind: CompletionKind) -> CompletionItemKind {
    match kind {
        CompletionKind::Function => CompletionItemKind::FUNCTION,
        CompletionKind::Method => CompletionItemKind::METHOD,
        CompletionKind::Class => CompletionItemKind::CLASS,
        CompletionKind::Enum => CompletionItemKind::ENUM,
        CompletionKind::Interface => CompletionItemKind::INTERFACE,
        CompletionKind::Field => CompletionItemKind::FIELD,
        CompletionKind::Property => CompletionItemKind::PROPERTY,
        CompletionKind::EnumMember => CompletionItemKind::ENUM_MEMBER,
        CompletionKind::Variable => CompletionItemKind::VARIABLE,
        CompletionKind::Namespace => CompletionItemKind::MODULE,
        CompletionKind::Keyword => CompletionItemKind::KEYWORD,
        CompletionKind::TypeParameter => CompletionItemKind::TYPE_PARAMETER,
    }
}
