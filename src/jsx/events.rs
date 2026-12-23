//! `onPress={() => ...}`: run where it is written, when the event comes.

use super::build::{At, UI};
use super::{Leaves, Lower};
use crate::ast::{ArrowBody, Cond, Expr, ExprKind, Pattern, Stmt, StmtKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

pub fn is_handler(name: &str) -> bool {
    name.strip_prefix("on").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
}

impl Lower {
    /// The body of a handler, with what it is given under the names it gave.
    fn handler(
        &mut self,
        f: Expr,
        gives: Option<usize>,
        given: impl Fn(At, usize) -> Expr,
    ) -> Res<(Vec<Pattern>, Vec<Stmt>)> {
        let at = At(f.line);
        let (params, body) = match f.kind {
            ExprKind::Arrow(params, body) => (params, body),
            // `onPress={save}` is `onPress={() => save()}`.
            ExprKind::Name(_) | ExprKind::Field(..) => {
                let passed_on = match &f.kind {
                    ExprKind::Name(name) => self.callbacks.get(name).copied(),
                    _ => None,
                };
                let Some(count) = passed_on.or(gives) else {
                    return fail_with(at.0, "this takes a function", "write `() => …`");
                };
                let names: Vec<_> = (0..count).map(|_| self.fresh("a")).collect();
                let args = names.iter().map(|name| at.name(name)).collect();
                let call = at.call(f, args);
                let params = names.into_iter().map(Pattern::Name).collect();
                (params, ArrowBody::Expr(Box::new(call)))
            }
            _ => return fail_with(at.0, "this takes a function", "write `() => …`"),
        };
        if let Some(gives) = gives
            && params.len() > gives
        {
            return fail(at.0, format!("this event hands over {gives}, not {}", params.len()));
        }
        let body = match body {
            ArrowBody::Expr(value) => vec![at.stmt(StmtKind::Expr(*value))],
            ArrowBody::Block(body) => body,
        };
        let mut out = Vec::new();
        if gives.is_some() {
            for (i, pattern) in params.iter().enumerate() {
                let (pattern, value) = (pattern.clone(), given(at, i));
                out.push(at.stmt(StmtKind::Let { pattern, ty: None, value, mutable: false }));
            }
        }
        out.extend(self.within(Leaves::Handler, |s| s.stmts(body))?);
        Ok((params, out))
    }

    /// Of a tag, where the host says what happened, and `fields` of it.
    pub fn heard(&mut self, prop: &str, fields: &[(String, Ty)], f: Expr) -> Res<Stmt> {
        let at = At(f.line);
        let event = |at: At| at.field(at.name(UI), "event");
        let given = |at: At, i: usize| at.field(event(at), &fields[i].0);
        let (_, body) = self.handler(f, Some(fields.len()), given)?;
        let kind = prop.trim_start_matches("on").to_lowercase();
        Ok(at.when(at.is("==", at.field(event(at), "type"), at.text(kind)), body))
    }

    /// Of a component, which has left what it was told in `slot`.
    pub fn told(&mut self, slot: &str, f: Expr) -> Res<Stmt> {
        let at = At(f.line);
        let (params, then) = self.handler(f, None, |at, _| at.name(slot))?;
        let cond = if params.is_empty() {
            Cond::Test(at.is("!=", at.name(slot), at.expr(ExprKind::Null)))
        } else {
            Cond::Bind(Pattern::Tuple(params), at.name(slot))
        };
        Ok(at.stmt(StmtKind::If { cond, then, other: None }))
    }
}
