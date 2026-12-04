//! Semantic analysis: name resolution into the HIR and type checking (DESIGN.md §3, §6.2).
//!
//! [`resolve`] turns parsed files into a [`Hir`] in which every name points at its definition, and
//! [`check`] gives every expression a type.

mod builtin;
mod check;
mod codes;
mod dump;
pub mod hierarchy;
pub mod hir;
mod resolve;
pub mod ty;

pub use builtin::Builtin;
pub use check::{
    BodyTypes, CallRes, Checked, ClassMethod, Context, Dispatch, FnSig, Intrinsic, LoopKind,
    ResultMap, ScopeRef, TestKind, TestSite, Try, TypeTest, Typeck, ValueTest, check,
};
pub use codes::CODES;
pub use dump::dump_file;
pub use hir::Hir;
pub use resolve::{Resolved, ResolvedDeclarations, SourceInput, resolve, resolve_declarations};
