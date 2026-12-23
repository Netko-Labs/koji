//! Kome compiles to plain Rust: TypeScript's syntax, Python's shortcuts, and
//! rustc for the ownership checks and the machine code.

mod ast;
pub mod diag;
mod emit;
mod lexer;
mod parser;
pub mod rt;
mod types;

pub use emit::Output;

/// Compiles the source of one `.kome` file.
pub fn compile(source: &str) -> diag::Res<Output> {
    emit::emit(&parser::parse(source)?)
}
