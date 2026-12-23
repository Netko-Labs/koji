use std::collections::{HashMap, HashSet};

use crate::ast::{ArrowBody, Cond, Expr, ExprKind, Function, Stmt, StmtKind, Struct, TemplatePart};

/// Built-in methods that change what they are called on.
pub const MUTATING: &[&str] = &[
    "push", "pop", "clear", "insert", "delete", "set", "add", "truncate", "sort", "sortBy",
    "reverse", "fill", "resize", "reserve", "append", "swap",
];

/// Which methods change `this`, so nobody has to say so: one that assigns to
/// it, calls a built-in that does, or calls another method found to.
pub fn mutating_methods(structs: &HashMap<String, Struct>) -> HashSet<String> {
    let mut found = HashSet::new();
    loop {
        let before = found.len();
        for class in structs.values() {
            for method in class.methods.iter().filter(|m| !m.is_static) {
                if changes_this(method, class, structs, &found) {
                    found.insert(format!("{}.{}", class.name, method.name));
                }
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn changes_this(
    method: &Function,
    class: &Struct,
    structs: &HashMap<String, Struct>,
    found: &HashSet<String>,
) -> bool {
    let mut changes = false;
    walk(&method.body, &mut |node| match node {
        Node::Stmt(StmtKind::Assign { target, .. }) => changes |= is_this(target),
        Node::Stmt(StmtKind::For { mutable: true, over, .. }) => changes |= is_this(over),
        Node::Expr(ExprKind::Mut(inner)) => changes |= is_this(inner),
        Node::Expr(ExprKind::Call(callee, _)) => {
            if let ExprKind::Field(on, name) = &callee.kind
                && is_this(on)
            {
                changes |= match on.kind {
                    ExprKind::This => found.contains(&format!("{}.{name}", class.name)),
                    _ => {
                        MUTATING.contains(&name.as_str())
                            || structs.keys().any(|c| found.contains(&format!("{c}.{name}")))
                    }
                };
            }
        }
        _ => {}
    });
    changes
}

fn is_this(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::This => true,
        ExprKind::Field(of, _) | ExprKind::Index(of, _) | ExprKind::Slice(of, ..) => is_this(of),
        ExprKind::Mut(of) | ExprKind::Unwrap(of) => is_this(of),
        _ => false,
    }
}

pub enum Node<'a> {
    Stmt(&'a StmtKind),
    Expr(&'a ExprKind),
}

pub fn walk(body: &[Stmt], see: &mut impl FnMut(Node)) {
    for stmt in body {
        see(Node::Stmt(&stmt.kind));
        match &stmt.kind {
            StmtKind::Let { value, .. } => walk_expr(value, see),
            StmtKind::Assign { target, value, .. } => {
                walk_expr(target, see);
                walk_expr(value, see);
            }
            StmtKind::If { cond, then, other } => {
                walk_cond(cond, see);
                walk(then, see);
                walk(other.as_deref().unwrap_or_default(), see);
            }
            StmtKind::While { cond, body } => {
                walk_cond(cond, see);
                walk(body, see);
            }
            StmtKind::For { over, body, .. } => {
                walk_expr(over, see);
                walk(body, see);
            }
            StmtKind::Return(Some(e))
            | StmtKind::Throw(e)
            | StmtKind::Assert(e)
            | StmtKind::Expr(e) => walk_expr(e, see),
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => {}
        }
    }
}

fn walk_cond(cond: &Cond, see: &mut impl FnMut(Node)) {
    let (Cond::Test(e) | Cond::Bind(_, e)) = cond;
    walk_expr(e, see);
}

fn walk_body(body: &ArrowBody, see: &mut impl FnMut(Node)) {
    match body {
        ArrowBody::Expr(e) => walk_expr(e, see),
        ArrowBody::Block(b) => walk(b, see),
    }
}

fn walk_expr(expr: &Expr, see: &mut impl FnMut(Node)) {
    use ExprKind::*;
    see(Node::Expr(&expr.kind));
    let mut go = |e: &Expr| walk_expr(e, see);
    match &expr.kind {
        Int(_) | Float(_) | Str(_) | Bool(_) | Null | Name(_) | This | New(_) | Rust(_) => {}
        Template(parts) => parts.iter().for_each(|part| match part {
            TemplatePart::Code(e) => go(e),
            TemplatePart::Text(_) => {}
        }),
        Array(items) => items.iter().for_each(go),
        Comp { value, over, cond, .. } => {
            go(value);
            go(over);
            cond.iter().for_each(|c| go(c));
        }
        Object { fields, rest } => {
            fields.iter().for_each(|(_, e)| go(e));
            rest.iter().for_each(|e| go(e));
        }
        Field(e, _) | OptField(e, _) | Not(e) | Neg(e) | Mut(e) | Move(e) | Try(e) | Unwrap(e) => go(e),
        Index(a, b) | Binary(_, a, b) | In(a, b) | Range(a, b, _) => {
            go(a);
            go(b);
        }
        Slice(of, from, to) => {
            go(of);
            from.iter().chain(to).for_each(|e| go(e));
        }
        Call(callee, args) => {
            go(callee);
            args.iter().for_each(|a| go(&a.value));
        }
        Chain(first, rest) => {
            go(first);
            rest.iter().for_each(|(_, e)| go(e));
        }
        Ternary(a, b, c) => {
            go(a);
            go(b);
            go(c);
        }
        Arrow(_, body) => walk_body(body, see),
        Match(of, arms) => {
            go(of);
            for arm in arms {
                arm.guard.iter().for_each(|g| walk_expr(g, see));
                walk_body(&arm.body, see);
            }
        }
    }
}
