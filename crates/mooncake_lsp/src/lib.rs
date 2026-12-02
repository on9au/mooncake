//! The mooncake language server (DESIGN.md §13.1).
//!
//! [`World`] answers editor questions about open documents in byte offsets, reusing the
//! compiler's pipeline; [`run`] speaks the Language Server Protocol over a connection.

mod completion;
mod describe;
pub mod editors;
mod index;
mod navigation;
mod server;
mod symbols;
mod tokens;
mod world;

#[cfg(test)]
mod tests;

pub use completion::{Completion, CompletionKind};
pub use navigation::{Hover, Reference};
pub use server::{ServerError, capabilities, run};
pub use symbols::{Symbol, SymbolKind};
pub use tokens::{SemanticToken, TokenType, modifier};
pub use world::World;
