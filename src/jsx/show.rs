//! What stands between tags, or is returned: shown, one thing after another.

use super::build::{At, UI};
use super::{Leaves, Lower};
use crate::ast::{Arm, ArrowBody, Cond, Expr, ExprKind, Inside, Pattern, Stmt, StmtKind};
use crate::diag::{Res, fail, fail_with};

impl Lower {
    pub fn stmts(&mut self, body: Vec<Stmt>) -> Res<Vec<Stmt>> {
        let mut out = Vec::new();
        for Stmt { kind, line } in body {
            let kind = match kind {
                StmtKind::Return(value) if self.leaves != Leaves::Handler => {
                    if let Some(value) = value {
                        self.show(value, &mut out)?;
                    }
                    self.leave(line)?
                }
                StmtKind::If { cond, then, other } => {
                    let then = self.stmts(then)?;
                    StmtKind::If { cond, then, other: other.map(|o| self.stmts(o)).transpose()? }
                }
                StmtKind::While { cond, body } => {
                    StmtKind::While { cond, body: self.looped(body)? }
                }
                StmtKind::For { pattern, mutable, over, body } => {
                    StmtKind::For { pattern, mutable, over, body: self.looped(body)? }
                }
                StmtKind::Expr(value) => self.expr_stmt(value)?,
                kind => kind,
            };
            out.push(Stmt { kind, line });
        }
        Ok(out)
    }

    fn leave(&self, line: u32) -> Res<StmtKind> {
        match self.leaves {
            Leaves::Each => Ok(StmtKind::Continue),
            Leaves::LoopInEach => fail_with(
                line,
                "this `return` is in a loop inside a function that is itself a loop here",
                "make what it shows a function of its own",
            ),
            _ => Ok(StmtKind::Return(None)),
        }
    }

    fn looped(&mut self, body: Vec<Stmt>) -> Res<Vec<Stmt>> {
        let each = self.leaves == Leaves::Each;
        self.within(if each { Leaves::LoopInEach } else { self.leaves }, |s| s.stmts(body))
    }

    pub fn within<T>(&mut self, leaves: Leaves, f: impl FnOnce(&mut Self) -> Res<T>) -> Res<T> {
        let before = std::mem::replace(&mut self.leaves, leaves);
        let got = f(self);
        self.leaves = before;
        got
    }

    /// `onPick(3)` says so to whoever shows this, which is where it is heard.
    fn expr_stmt(&mut self, value: Expr) -> Res<StmtKind> {
        let at = At(value.line);
        match value.kind {
            ExprKind::Call(callee, args) => {
                if let ExprKind::Name(name) = &callee.kind
                    && self.callbacks.contains_key(name)
                {
                    let given = args.into_iter().map(|arg| {
                        let line = At(arg.value.line);
                        line.call(line.field(arg.value, "clone"), Vec::new())
                    });
                    let value = at.expr(ExprKind::Array(given.collect()));
                    return Ok(StmtKind::Assign { target: *callee, op: "=", value });
                }
                Ok(StmtKind::Expr(at.expr(ExprKind::Call(callee, args))))
            }
            ExprKind::Match(of, arms) => {
                let arms = arms.into_iter().map(|arm| {
                    let body = match arm.body {
                        ArrowBody::Block(body) => self.stmts(body)?,
                        ArrowBody::Expr(value) => {
                            let line = value.line;
                            vec![Stmt { kind: self.expr_stmt(*value)?, line }]
                        }
                    };
                    Ok(Arm { body: ArrowBody::Block(body), ..arm })
                });
                Ok(StmtKind::Expr(at.expr(ExprKind::Match(of, arms.collect::<Res<_>>()?))))
            }
            kind => Ok(StmtKind::Expr(at.expr(kind))),
        }
    }

    pub fn all(&mut self, inside: Vec<Inside>, line: u32) -> Res<Vec<Stmt>> {
        let mut out = Vec::new();
        for part in inside {
            match part {
                Inside::Text(_) => return text_goes_in_text(line),
                Inside::Code(value) => self.show(value, &mut out)?,
            }
        }
        Ok(out)
    }

    fn shown(&mut self, value: Expr) -> Res<Vec<Stmt>> {
        let mut out = Vec::new();
        self.show(value, &mut out)?;
        Ok(out)
    }

    pub fn show(&mut self, value: Expr, out: &mut Vec<Stmt>) -> Res<()> {
        let at = At(value.line);
        let kind = match value.kind {
            ExprKind::Element(element) => return self.element(*element, at, out),
            ExprKind::Null | ExprKind::Bool(false) => return Ok(()),
            ExprKind::Ternary(cond, a, b) => {
                let (then, other) = (self.shown(*a)?, self.shown(*b)?);
                let other = (!other.is_empty()).then_some(other);
                StmtKind::If { cond: Cond::Test(*cond), then, other }
            }
            ExprKind::Binary("&&", cond, value) => {
                StmtKind::If { cond: Cond::Test(*cond), then: self.shown(*value)?, other: None }
            }
            ExprKind::Comp { value, pattern, over, cond } => {
                let mut body = self.shown(*value)?;
                if let Some(cond) = cond {
                    body = vec![at.when(*cond, body)];
                }
                StmtKind::For { pattern, mutable: false, over: *over, body }
            }
            ExprKind::Array(items) => {
                return items.into_iter().try_for_each(|item| self.show(item, out));
            }
            ExprKind::Match(of, arms) => {
                let arms = arms.into_iter().map(|arm| {
                    let body = match arm.body {
                        ArrowBody::Block(body) => self.stmts(body)?,
                        ArrowBody::Expr(value) => self.shown(*value)?,
                    };
                    Ok(Arm { body: ArrowBody::Block(body), ..arm })
                });
                StmtKind::Expr(at.expr(ExprKind::Match(of, arms.collect::<Res<_>>()?)))
            }
            ExprKind::Name(name) if self.slots.contains(&name) => {
                out.push(at.stmt(StmtKind::Expr(at.call(at.name(name), vec![at.lend(UI)]))));
                out.push(at.when(done(at), vec![at.leave()]));
                return Ok(());
            }
            ExprKind::Call(callee, mut args) => match callee.kind {
                ExprKind::Field(over, name) if name == "map" => {
                    let f = args.pop().filter(|_| args.is_empty()).map(|arg| arg.value.kind);
                    let Some(ExprKind::Arrow(params, body)) = f else {
                        return fail_with(at.0, "`map` takes a function", "write `x => <view/>`");
                    };
                    self.each(*over, params, body, at)?
                }
                _ => {
                    args.push(at.lend_ui());
                    out.push(at.stmt(StmtKind::Expr(at.expr(ExprKind::Call(callee, args)))));
                    out.push(at.when(done(at), vec![at.leave()]));
                    return Ok(());
                }
            },
            _ => return text_goes_in_text(at.0),
        };
        out.push(at.stmt(kind));
        Ok(())
    }

    /// `xs.map((x, i) => <view/>)` is a loop.
    fn each(&mut self, over: Expr, params: Vec<Pattern>, body: ArrowBody, at: At) -> Res<StmtKind> {
        let mut mutable = false;
        let mut params = params.into_iter().map(|pattern| match pattern {
            Pattern::Mut(name) => {
                mutable = true;
                Pattern::Name(name)
            }
            pattern => pattern,
        });
        let (item, index, more) = (params.next(), params.next(), params.next());
        drop(params);
        let item = item.unwrap_or(Pattern::Name("_".into()));
        let (pattern, over) = match (index, more) {
            (_, Some(_)) => return fail(at.0, "`map` hands its function an item and its number"),
            (Some(index), _) => {
                let entries = at.call(at.field(over, "entries"), Vec::new());
                (Pattern::Tuple(vec![index, item]), entries)
            }
            (None, _) => (item, over),
        };
        let body = match body {
            ArrowBody::Expr(value) => self.shown(*value)?,
            ArrowBody::Block(body) => self.within(Leaves::Each, |s| s.stmts(body))?,
        };
        Ok(StmtKind::For { pattern, mutable, over, body })
    }
}

/// `__ui.done`: an event has been heard, and what is left to show can wait.
pub fn done(at: At) -> Expr {
    at.field(at.name(UI), "done")
}

fn text_goes_in_text<T>(line: u32) -> Res<T> {
    let help = "text goes in `<text>…</text>`, and an element comes from a function: `{head()}`";
    fail_with(line, "this is not an element", help)
}
