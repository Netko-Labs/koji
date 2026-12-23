//! Koji compiles itself: TypeScript's syntax and Python's shortcuts, checked,
//! owned and written out as LLVM's text by this crate, which `clang` turns
//! into machine code.

mod ast;
mod check;
mod cpus;
mod diag;
mod driver;
mod hir;
mod jsx;
mod lexer;
mod llvm;
mod own;
mod parser;
mod program;
mod types;

pub use driver::{Built, Cpu, Kind, Options, build, check};
