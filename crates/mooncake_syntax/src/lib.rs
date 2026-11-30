//! Lexer, lossless syntax tree and parser for mooncake source (DESIGN.md §1, §2, Q22).

mod codes;
mod grammar;
mod kind;
mod lexer;
mod parser;
mod tree;

pub use codes::CODES;
pub use kind::SyntaxKind;
pub use lexer::{Lexed, Token, dump_tokens, lex};
pub use parser::parse;
pub use tree::{FileKind, Mooncake, Parse, SyntaxElement, SyntaxNode, SyntaxToken, dump_tree};
