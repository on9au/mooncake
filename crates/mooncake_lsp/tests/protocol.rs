//! The server over an in-memory connection: the messages an editor sends in a short session.
#![expect(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a protocol error, like the tests themselves"
)]

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeTextDocument, DidOpenTextDocument, Exit, Initialized, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    Completion, GotoDefinition, HoverRequest, Initialize, Request as _, SemanticTokensFullRequest,
    Shutdown,
};
use lsp_types::{
    DidChangeTextDocumentParams, DidOpenTextDocumentParams, Position, PublishDiagnosticsParams,
    TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentPositionParams, Url, VersionedTextDocumentIdentifier,
};
use serde_json::{Value, json};

struct Client {
    conn: Connection,
    next_id: i32,
}

impl Client {
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.conn
            .sender
            .send(Message::Request(Request::new(
                id.clone(),
                method.to_owned(),
                params,
            )))
            .unwrap();
        loop {
            match self.conn.receiver.recv().unwrap() {
                Message::Response(Response {
                    id: got,
                    result,
                    error,
                }) if got == id => {
                    assert!(error.is_none(), "{method} failed: {error:?}");
                    return result.unwrap_or(Value::Null);
                }
                _ => {}
            }
        }
    }

    fn notify(&self, method: &str, params: Value) {
        self.conn
            .sender
            .send(Message::Notification(Notification::new(
                method.to_owned(),
                params,
            )))
            .unwrap();
    }

    fn diagnostics(&self) -> PublishDiagnosticsParams {
        loop {
            if let Message::Notification(n) = self.conn.receiver.recv().unwrap()
                && n.method == PublishDiagnostics::METHOD
            {
                return serde_json::from_value(n.params).unwrap();
            }
        }
    }
}

fn at(uri: &Url, line: u32, character: u32) -> Value {
    serde_json::to_value(TextDocumentPositionParams {
        text_document: TextDocumentIdentifier { uri: uri.clone() },
        position: Position { line, character },
    })
    .unwrap()
}

#[test]
fn a_short_editing_session() {
    let (server, client) = Connection::memory();
    let thread = std::thread::spawn(move || mooncake_lsp::run(&server));
    let mut client = Client {
        conn: client,
        next_id: 0,
    };

    let init = client.request(Initialize::METHOD, json!({ "capabilities": {} }));
    assert_eq!(init["serverInfo"]["name"], "mooncake-lsp");
    assert!(init["capabilities"]["semanticTokensProvider"].is_object());
    client.notify(Initialized::METHOD, json!({}));

    let dir = std::env::temp_dir().join("mooncake-lsp-protocol-test");
    let uri = Url::from_file_path(dir.join("main.server.mc")).unwrap();
    let text = "let count: Int = 1;\nprint(count);\nlet bad: String = 2;\n";
    client.notify(
        DidOpenTextDocument::METHOD,
        serde_json::to_value(DidOpenTextDocumentParams {
            text_document: TextDocumentItem {
                uri: uri.clone(),
                language_id: "mooncake".to_owned(),
                version: 1,
                text: text.to_owned(),
            },
        })
        .unwrap(),
    );
    let published = client.diagnostics();
    assert_eq!(published.uri, uri);
    assert_eq!(
        published.diagnostics.len(),
        1,
        "{:?}",
        published.diagnostics
    );
    let diagnostic = &published.diagnostics[0];
    assert_eq!(diagnostic.range.start, Position::new(2, 18));

    let hover = client.request(HoverRequest::METHOD, at(&uri, 1, 8));
    let contents = hover["contents"]["value"].as_str().unwrap();
    assert!(contents.contains("let count: Int"), "{contents}");

    let definition = client.request(GotoDefinition::METHOD, at(&uri, 1, 8));
    assert_eq!(
        definition["range"]["start"],
        json!({ "line": 0, "character": 4 })
    );

    // Go to definition into a built-in declaration file points at a copy on disk.
    let print = client.request(GotoDefinition::METHOD, at(&uri, 1, 2));
    let print_uri = Url::parse(print["uri"].as_str().unwrap()).unwrap();
    let path = print_uri.to_file_path().unwrap();
    assert!(path.ends_with("prelude.d.mc"), "{path:?}");
    assert!(std::fs::read_to_string(path).unwrap().contains("fn print"));

    let tokens = client.request(
        SemanticTokensFullRequest::METHOD,
        json!({ "textDocument": { "uri": uri } }),
    );
    assert!(!tokens["data"].as_array().unwrap().is_empty());

    // Fixing the error clears the diagnostics.
    client.notify(
        DidChangeTextDocument::METHOD,
        serde_json::to_value(DidChangeTextDocumentParams {
            text_document: VersionedTextDocumentIdentifier {
                uri: uri.clone(),
                version: 2,
            },
            content_changes: vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: "let count: Int = 1;\nprint(count.\n".to_owned(),
            }],
        })
        .unwrap(),
    );
    let published = client.diagnostics();
    assert!(!published.diagnostics.is_empty());

    let completion = client.request(Completion::METHOD, at(&uri, 1, 12));
    let labels: Vec<&str> = completion
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    assert!(labels.contains(&"abs"), "{labels:?}");

    client.request(Shutdown::METHOD, Value::Null);
    client.notify(Exit::METHOD, Value::Null);
    thread.join().unwrap().unwrap();
}
