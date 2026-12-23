//! What a condition says about which variables are not null.

use super::{Binding, Checker};
use crate::ast::{Expr, ExprKind, Stmt, StmtKind};

/// Names not null when it holds, and names not null when it does not.
type Facts = (Vec<String>, Vec<String>);

impl Checker<'_> {
    pub fn facts(&self, cond: &Expr) -> Facts {
        let name = |a: &Expr, b: &Expr| match (&a.kind, &b.kind) {
            (ExprKind::Name(name), ExprKind::Null) | (ExprKind::Null, ExprKind::Name(name)) => {
                vec![name.clone()]
            }
            _ => Vec::new(),
        };
        match &cond.kind {
            ExprKind::Binary("!=", a, b) => (name(a, b), Vec::new()),
            ExprKind::Binary("==", a, b) => (Vec::new(), name(a, b)),
            ExprKind::Binary("&&", a, b) => {
                ([self.facts(a).0, self.facts(b).0].concat(), Vec::new())
            }
            ExprKind::Binary("||", a, b) => {
                (Vec::new(), [self.facts(a).1, self.facts(b).1].concat())
            }
            ExprKind::Not(of) => {
                let (yes, no) = self.facts(of);
                (no, yes)
            }
            _ => (Vec::new(), Vec::new()),
        }
    }

    /// Forgets that `name` is not null: something else goes in it.
    pub fn widen(&mut self, name: &str) {
        for scope in self.f.scopes.iter_mut().rev() {
            if let Some(Binding::Narrowed(_, was)) = scope.get(name) {
                let was = (**was).clone();
                scope.insert(name.to_string(), was);
            }
        }
    }

    /// What a loop assigns may be null when it comes round again.
    pub fn widen_assigned(&mut self, body: &[Stmt]) {
        let mut names = Vec::new();
        assigned(body, &mut names);
        for name in names {
            self.widen(&name);
        }
    }
}

fn assigned(body: &[Stmt], names: &mut Vec<String>) {
    for stmt in body {
        match &stmt.kind {
            StmtKind::Assign {
                target: Expr { kind: ExprKind::Name(name), .. }, op: "=", ..
            } => {
                names.push(name.clone());
            }
            StmtKind::If { then, other, .. } => {
                assigned(then, names);
                assigned(other.as_deref().unwrap_or_default(), names);
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => assigned(body, names),
            StmtKind::Expr(Expr { kind: ExprKind::Match(_, arms), .. }) => {
                for arm in arms {
                    if let crate::ast::ArrowBody::Block(body) = &arm.body {
                        assigned(body, names);
                    }
                }
            }
            _ => {}
        }
    }
}
