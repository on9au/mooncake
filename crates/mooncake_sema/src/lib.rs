//! Semantic analysis: name resolution into the HIR (DESIGN.md §3.7, §6.2).
//!
//! [`resolve`] turns parsed files into a [`Hir`] in which every name points at its definition.
//! Type checking builds on it.

mod codes;
mod dump;
pub mod hir;
mod resolve;

pub use codes::CODES;
pub use dump::dump_file;
pub use hir::Hir;
pub use resolve::{Resolved, resolve};
