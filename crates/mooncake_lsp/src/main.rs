//! `mooncake-lsp`: the language server, speaking LSP over stdin and stdout.

use std::process::ExitCode;

use lsp_server::Connection;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("mooncake-lsp {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let (connection, io_threads) = Connection::stdio();
    let result = mooncake_lsp::run(&connection);
    drop(connection);
    let joined = io_threads.join();
    match (result, joined) {
        (Ok(()), Ok(())) => ExitCode::SUCCESS,
        (Err(error), _) => {
            eprintln!("mooncake-lsp: {error}");
            ExitCode::FAILURE
        }
        (Ok(()), Err(error)) => {
            eprintln!("mooncake-lsp: {error}");
            ExitCode::FAILURE
        }
    }
}
