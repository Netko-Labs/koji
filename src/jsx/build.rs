//! Pieces of a program, for what JSX is written out as.

use crate::ast::{Arg, Cond, Expr, ExprKind, Pattern, Stmt, StmtKind};
use crate::types::Ty;

/// The `Ui` that a function giving an `Element` tells what it shows.
pub const UI: &str = "__ui";

/// All that a component hangs on, as one number (`src/check/inputs.rs`).
pub const INPUTS: &str = "__inputs";

#[derive(Clone, Copy)]
pub struct At(pub u32);

impl At {
    pub fn expr(self, kind: ExprKind) -> Expr {
        Expr { kind, line: self.0 }
    }

    pub fn stmt(self, kind: StmtKind) -> Stmt {
        Stmt { kind, line: self.0 }
    }

    pub fn name(self, name: impl Into<String>) -> Expr {
        self.expr(ExprKind::Name(name.into()))
    }

    pub fn text(self, text: impl Into<String>) -> Expr {
        self.expr(ExprKind::Str(text.into()))
    }

    pub fn int(self, value: u64) -> Expr {
        self.expr(ExprKind::Int(value.to_string()))
    }

    pub fn field(self, of: Expr, name: &str) -> Expr {
        self.expr(ExprKind::Field(Box::new(of), name.into()))
    }

    pub fn call(self, callee: Expr, args: Vec<Expr>) -> Expr {
        let args = args.into_iter().map(|value| Arg { name: None, value }).collect();
        self.expr(ExprKind::Call(Box::new(callee), args))
    }

    /// `__ui.method(args)`
    pub fn ui(self, method: &str, args: Vec<Expr>) -> Expr {
        self.call(self.field(self.name(UI), method), args)
    }

    /// `__ui.patch.method(args)`: what to write.
    pub fn patch(self, method: &str, args: Vec<Expr>) -> Expr {
        let patch = self.field(self.name(UI), "patch");
        self.call(self.field(patch, method), args)
    }

    pub fn is(self, op: &'static str, a: Expr, b: Expr) -> Expr {
        self.expr(ExprKind::Binary(op, Box::new(a), Box::new(b)))
    }

    /// `mut name`
    pub fn lend(self, name: &str) -> Expr {
        self.expr(ExprKind::Mut(Box::new(self.name(name))))
    }

    /// `__ui: mut __ui`, by name so that it can go last whatever came before.
    pub fn lend_ui(self) -> Arg {
        Arg { name: Some(UI.into()), value: self.lend(UI) }
    }

    pub fn keep(self, name: &str, ty: Option<Ty>, value: Expr) -> Stmt {
        let pattern = Pattern::Name(name.into());
        self.stmt(StmtKind::Let { pattern, ty, value, mutable: false })
    }

    pub fn when(self, test: Expr, then: Vec<Stmt>) -> Stmt {
        self.stmt(StmtKind::If { cond: Cond::Test(test), then, other: None })
    }

    pub fn leave(self) -> Stmt {
        self.stmt(StmtKind::Return(None))
    }
}
