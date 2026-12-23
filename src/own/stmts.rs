//! Statements, and scopes that end where the generated code ends them.

use super::build::Build;
use super::{Event, How, Path, Var};
use crate::check::sees;
use crate::diag::Res;
use crate::hir::{Label, Stmt};

#[derive(Default)]
pub(super) struct Scope {
    /// In the order they came to be.
    pub made: Vec<Var>,
    /// Where `break` and `continue` of a loop go.
    label: Option<(Label, usize, usize)>,
}

impl Build<'_> {
    pub fn block(&mut self) -> usize {
        self.graph.blocks.push(Default::default());
        self.graph.blocks.len() - 1
    }

    pub fn goes(&mut self, to: usize) {
        self.graph.blocks[self.here].next.push(to);
    }

    pub fn stmts(&mut self, body: &[Stmt]) -> Res<()> {
        body.iter().try_for_each(|stmt| self.stmt(stmt))
    }

    fn ends(&mut self, made: &[Var], line: u32) {
        for var in made.iter().rev() {
            let path = Path { root: *var, steps: Vec::new() };
            self.say(Event::Use { path, how: How::End, line });
        }
    }

    pub fn close(&mut self, line: u32) {
        if let Some(scope) = self.scopes.pop() {
            self.ends(&scope.made, line);
        }
    }

    fn scoped(
        &mut self,
        body: &[Stmt],
        label: Option<(Label, usize, usize)>,
        line: u32,
    ) -> Res<()> {
        self.scopes.push(Scope { made: Vec::new(), label });
        self.stmts(body)?;
        self.close(line);
        Ok(())
    }

    fn one(&mut self, line: u32, work: impl FnOnce(&mut Self) -> Res<()>) -> Res<()> {
        self.scopes.push(Scope::default());
        work(self)?;
        self.close(line);
        Ok(())
    }

    fn stmt(&mut self, stmt: &Stmt) -> Res<()> {
        match stmt {
            Stmt::Declare(id) => {
                self.say(Event::New(*id));
                self.keep(*id);
            }
            Stmt::Set(id, value) => self.one(value.line, |b| {
                let from = b.expr(value)?;
                b.say(Event::Hold { var: *id, from, loan: None, line: value.line });
                Ok(())
            })?,
            Stmt::Let(id, value) => {
                self.scopes.push(Scope::default());
                let from = self.expr(value)?;
                self.say(Event::New(*id));
                self.say(Event::Hold { var: *id, from, loan: None, line: value.line });
                let made = self.scopes.pop().unwrap_or_default().made;
                if sees(&self.graph.vars[*id].ty) {
                    // What it looks at stays for as long as it does.
                    made.into_iter().for_each(|var| self.keep(var));
                } else {
                    self.ends(&made, value.line);
                }
                self.keep(*id);
            }
            Stmt::Assign(place, value) => self.one(value.line, |b| {
                let mut from = b.expr(value)?;
                let Some(path) = b.place(place)? else { return Ok(()) };
                b.say(Event::Use { path: path.clone(), how: How::Change, line: value.line });
                if sees(&place.ty) {
                    if !path.steps.is_empty() {
                        from.push(path.root);
                    }
                    b.say(Event::Hold { var: path.root, from, loan: None, line: value.line });
                }
                Ok(())
            })?,
            Stmt::Expr(value) => self.one(value.line, |b| b.expr(value).map(|_| ()))?,
            Stmt::If(test, yes, no) => {
                self.one(test.line, |b| b.expr(test).map(|_| ()))?;
                let from = self.here;
                let end = self.block();
                for side in [yes, no] {
                    self.here = self.block();
                    self.graph.blocks[from].next.push(self.here);
                    self.scoped(side, None, test.line)?;
                    self.goes(end);
                }
                self.here = end;
            }
            Stmt::Loop { label, body, step } => {
                let (top, next, end) = (self.block(), self.block(), self.block());
                self.goes(top);
                self.here = top;
                self.scoped(body, Some((*label, end, next)), 0)?;
                self.goes(next);
                self.here = next;
                self.scoped(step, None, 0)?;
                self.goes(top);
                self.here = end;
            }
            Stmt::Scope { label, body } => {
                let end = self.block();
                self.scoped(body, Some((*label, end, end)), 0)?;
                self.goes(end);
                self.here = end;
            }
            Stmt::Break(label) => self.leave(*label, false),
            Stmt::Continue(label) => self.leave(*label, true),
            Stmt::Return(value) => {
                self.scopes.push(Scope::default());
                let (vars, line) = match value {
                    Some(value) => (self.expr(value)?, value.line),
                    None => (Vec::new(), 0),
                };
                for at in (0..self.scopes.len()).rev() {
                    let made = self.scopes[at].made.clone();
                    self.ends(&made, line);
                }
                self.scopes.pop();
                self.say(Event::Give { vars, line });
                self.here = self.block();
            }
        }
        Ok(())
    }

    fn keep(&mut self, var: Var) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.made.push(var);
        }
    }

    fn leave(&mut self, label: Label, again: bool) {
        for at in (0..self.scopes.len()).rev() {
            let made = self.scopes[at].made.clone();
            self.ends(&made, 0);
            if let Some((found, end, next)) = self.scopes[at].label
                && found == label
            {
                self.goes(if again { next } else { end });
                break;
            }
        }
        self.here = self.block();
    }
}
