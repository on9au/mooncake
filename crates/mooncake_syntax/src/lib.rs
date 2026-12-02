//! Lexer, lossless syntax tree and parser for mooncake source (DESIGN.md §1, §2, Q22).

pub mod ast;
mod codes;
mod grammar;
mod kind;
mod lexer;
mod parser;
mod tree;

pub use codes::CODES;
pub use kind::{SyntaxKind, is_reserved};
pub use lexer::{Lexed, Token, dump_tokens, lex};
pub use parser::parse;
pub use tree::{FileKind, Mooncake, Parse, SyntaxElement, SyntaxNode, SyntaxToken, dump_tree};

/// Rounds for a randomized test: `default`, or `MOONCAKE_FUZZ_ROUNDS` for a longer local run.
#[cfg(test)]
fn fuzz_rounds(default: u32) -> u32 {
    std::env::var("MOONCAKE_FUZZ_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(default)
}
