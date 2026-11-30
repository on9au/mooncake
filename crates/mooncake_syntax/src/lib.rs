//! Lexer, lossless syntax tree and parser for mooncake source.
//!
//! The lexer is in place; the parser arrives in milestone M2.

mod kind;
mod lexer;

pub use kind::SyntaxKind;
pub use lexer::{Lexed, Token, dump_tokens, lex};
