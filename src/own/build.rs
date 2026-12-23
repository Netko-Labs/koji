//! An expression as the things it does to places, in the order they happen.

use std::collections::HashSet;

use super::stmts::Scope;
use super::{Event, Graph, How, Known, Loan, LoanId, Path, Step, Var, flow, judge};
use crate::check::Checked;
use crate::diag::{Diag, Res};
use crate::hir::{Callee, Closure, Expr, Fun, Kind, LocalId, Stmt};
use crate::types::Ty;

pub(super) struct Build<'a> {
    pub checked: &'a Checked,
    pub fun: &'a Fun,
    pub trusted: bool,
    pub graph: Graph,
    pub here: usize,
    pub scopes: Vec<Scope>,
    /// What a closure declares. Everything else it uses is from around it.
    own: Option<HashSet<LocalId>>,
}

pub(super) fn function(checked: &Checked, fun: &Fun, trusted: bool) -> Res<()> {
    let mut b = Build::new(checked, fun, trusted, None);
    let this = fun.params.first().filter(|_| fun.has_this);
    b.graph.this = this.copied();
    b.body(&fun.params, &fun.body)?;
    finish(checked, &b.graph)
}

fn finish(checked: &Checked, graph: &Graph) -> Res<()> {
    let flow = flow::Flow::of(graph);
    judge::judge(checked, graph, &flow)
}

impl<'a> Build<'a> {
    fn new(checked: &'a Checked, fun: &'a Fun, trusted: bool, own: Option<HashSet<LocalId>>) -> Build<'a> {
        let vars = fun.locals.iter().map(|l| Known { name: l.name.clone(), ty: l.ty.clone() }).collect();
        let mut graph = Graph { vars, ..Graph::default() };
        graph.blocks.push(Default::default());
        Build { checked, fun, trusted, graph, here: 0, scopes: Vec::new(), own }
    }

    fn body(&mut self, params: &[LocalId], body: &[Stmt]) -> Res<()> {
        self.scopes.push(Scope::default());
        for id in params {
            self.scopes[0].made.push(*id);
            if self.sees(&self.graph.vars[*id].ty) {
                let path = Path { root: *id, steps: vec![Step::Deref] };
                let line = self.fun.line;
                let loan = self.loan(Loan { path, mutable: false, line, param: Some(*id) });
                self.say(Event::Hold { var: *id, from: vec![], loan: Some(loan), line });
            }
        }
        self.stmts(body)?;
        self.close(self.fun.line);
        Ok(())
    }

    pub fn sees(&self, ty: &Ty) -> bool {
        self.checked.sees(ty)
    }

    pub fn say(&mut self, event: Event) {
        self.graph.blocks[self.here].events.push(event);
    }

    pub fn loan(&mut self, loan: Loan) -> LoanId {
        self.graph.loans.push(loan);
        self.graph.loans.len() - 1
    }

    pub fn unnamed(&mut self, ty: &Ty) -> Var {
        self.graph.vars.push(Known { name: String::new(), ty: ty.clone() });
        self.graph.vars.len() - 1
    }

    /// Somebody new who has what `from` have.
    fn holder(&mut self, ty: &Ty, from: Vec<Var>, loan: Option<LoanId>, line: u32) -> Vec<Var> {
        if !self.sees(ty) {
            return Vec::new();
        }
        let var = self.unnamed(ty);
        self.say(Event::Hold { var, from, loan, line });
        vec![var]
    }

    /// What `e` does. Gives those who have the views that its value holds.
    pub fn expr(&mut self, e: &Expr) -> Res<Vec<Var>> {
        let line = e.line;
        match &e.kind {
            Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Str(_) | Kind::Unit | Kind::Zero => {
                Ok(Vec::new())
            }
            Kind::Copy(of) | Kind::Clone(of) => self.taken(of, How::Look, &e.ty, line),
            Kind::Move(of) => self.taken(of, How::Move, &e.ty, line),
            Kind::Borrow(of) => self.borrow(of, false, &e.ty, line),
            Kind::BorrowMut(of) => self.borrow(of, true, &e.ty, line),
            Kind::Unary(_, of) | Kind::Convert(of) | Kind::Repeat(of) => self.expr(of),
            Kind::Binary(_, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                Ok(Vec::new())
            }
            Kind::Tag(of) => {
                self.taken(of, How::Look, &e.ty, line)?;
                Ok(Vec::new())
            }
            Kind::Struct(parts) | Kind::Variant(_, parts) | Kind::List(parts) => {
                let mut all = Vec::new();
                for part in parts {
                    all.extend(self.expr(part)?);
                }
                Ok(all)
            }
            Kind::If(test, yes, no) => self.either(test, yes, no, e),
            Kind::Block(body, value) => {
                self.stmts(body)?;
                self.expr(value)
            }
            Kind::Call(callee, args) => {
                // A method gives back views of `this`, and any other function
                // of whatever it was lent.
                let of_this = match callee {
                    Callee::Fun(id) => self.checked.funs[*id].has_this,
                    Callee::Decl(..) => false,
                };
                self.call(args, of_this, Vec::new(), e)
            }
            Kind::CallClosure(f, args) => {
                let f = self.expr(f)?;
                self.call(args, false, f, e)
            }
            Kind::Op(_, args) => self.call(args, false, Vec::new(), e),
            Kind::Closure(closure) => self.closure(closure, &e.ty, line),
            _ => self.taken(e, How::Look, &e.ty, line),
        }
    }

    fn taken(&mut self, of: &Expr, how: How, ty: &Ty, line: u32) -> Res<Vec<Var>> {
        let Some(path) = self.place(of)? else { return Ok(Vec::new()) };
        let root = path.root;
        if how == How::Move {
            self.may_move(&path, line)?;
            // Which elements are gone is not known here, so whoever takes them
            // one by one, a loop or the library, has to know.
            if path.steps.iter().any(|s| matches!(s, Step::Index | Step::Deref)) {
                self.say(Event::Use { path, how: How::Change, line });
                return Ok(self.holder(ty, vec![root], None, line));
            }
        }
        self.say(Event::Use { path, how, line });
        Ok(self.holder(ty, vec![root], None, line))
    }

    fn borrow(&mut self, of: &Expr, mutable: bool, ty: &Ty, line: u32) -> Res<Vec<Var>> {
        let Some(path) = self.place(of)? else { return Ok(Vec::new()) };
        let how = if mutable { How::Lend(None) } else { How::Look };
        self.say(Event::Use { path: path.clone(), how, line });
        let from = vec![path.root];
        let loan = self.loan(Loan { path, mutable, line, param: None });
        Ok(self.holder(ty, from, Some(loan), line))
    }

    fn either(&mut self, test: &Expr, yes: &Expr, no: &Expr, e: &Expr) -> Res<Vec<Var>> {
        self.expr(test)?;
        let result = self.unnamed(&e.ty);
        let from = self.here;
        let end = self.block();
        for side in [yes, no] {
            self.here = self.block();
            self.graph.blocks[from].next.push(self.here);
            let vars = self.expr(side)?;
            self.say(Event::Hold { var: result, from: vars, loan: None, line: side.line });
            self.goes(end);
        }
        self.here = end;
        Ok(if self.sees(&e.ty) { vec![result] } else { Vec::new() })
    }

    /// What is lent to be changed changes once every argument is there, so
    /// `xs.push(xs.length)` is fine. Until then it has to stay where it is.
    fn call(&mut self, args: &[Expr], of_this: bool, f: Vec<Var>, e: &Expr) -> Res<Vec<Var>> {
        let line = e.line;
        let mut lent = Vec::new();
        let mut all = vec![f];
        for arg in args {
            let Kind::BorrowMut(of) = &arg.kind else {
                let vars = self.expr(arg)?;
                all.push(vars);
                continue;
            };
            let Some(path) = self.place(of)? else {
                all.push(Vec::new());
                continue;
            };
            self.say(Event::Use { path: path.clone(), how: How::Look, line });
            let loan = self.loan(Loan { path: path.clone(), mutable: false, line, param: None });
            all.push(self.holder(&arg.ty, vec![path.root], Some(loan), line));
            lent.push((all.len() - 1, path, loan));
        }
        for (at, path, loan) in lent {
            self.say(Event::Use { path: path.clone(), how: How::Lend(Some(loan)), line });
            if self.sees(&e.ty) {
                let loan = self.loan(Loan { path, mutable: true, line, param: None });
                let from = all[at].clone();
                all[at] = self.holder(&args[at - 1].ty, from, Some(loan), line);
            }
        }
        self.say(Event::Touch { vars: all.concat(), line });
        if e.ty == Ty::Never {
            self.here = self.block();
            return Ok(Vec::new());
        }
        let from = if of_this { all.get(1).cloned().unwrap_or_default() } else { all.concat() };
        Ok(self.holder(&e.ty, from, None, line))
    }

    /// Checked on its own, and here the looks it takes at what is around it.
    fn closure(&mut self, closure: &Closure, ty: &Ty, line: u32) -> Res<Vec<Var>> {
        let mut own: HashSet<LocalId> = closure.params.iter().copied().collect();
        crate::llvm::declared(&closure.body, &mut own);
        let around: Vec<Var> = (0..self.fun.locals.len()).filter(|id| !own.contains(id)).collect();
        let mut inner = Build::new(self.checked, self.fun, self.trusted, Some(own));
        inner.graph.captured = around;
        inner.body(&closure.params, &closure.body)?;
        finish(self.checked, &inner.graph)?;

        let mut from = Vec::new();
        for (path, mutable) in inner.captures() {
            let how = if mutable { How::Lend(None) } else { How::Look };
            self.say(Event::Use { path: path.clone(), how, line });
            let root = path.root;
            let loan = self.loan(Loan { path, mutable, line, param: None });
            from.extend(self.holder(ty, vec![root], Some(loan), line));
        }
        Ok(self.holder(ty, from, None, line))
    }

    /// The places from around it that a closure uses, as far as the first
    /// element: which one that is, only it knows.
    fn captures(&self) -> Vec<(Path, bool)> {
        let Some(own) = &self.own else { return Vec::new() };
        let mut all: Vec<(Path, bool)> = Vec::new();
        for event in self.graph.blocks.iter().flat_map(|block| &block.events) {
            let Event::Use { path, how, .. } = event else { continue };
            if path.root >= self.fun.locals.len() || own.contains(&path.root) || *how == How::End {
                continue;
            }
            let cut = path.steps.iter().position(|s| *s == Step::Index).unwrap_or(path.steps.len());
            let path = Path { root: path.root, steps: path.steps[..cut].to_vec() };
            let changes = *how != How::Look;
            match all.iter_mut().find(|(known, _)| *known == path) {
                Some((_, mutable)) => *mutable |= changes,
                None => all.push((path, changes)),
            }
        }
        all
    }

    fn may_move(&self, path: &Path, line: u32) -> Res<()> {
        if self.trusted {
            return Ok(());
        }
        let named = !self.graph.vars[path.root].name.is_empty();
        let captured = self.own.as_ref().is_some_and(|own| {
            path.root < self.fun.locals.len() && !own.contains(&path.root)
        });
        let shown = self.describe(path);
        if captured {
            return Err(Diag {
                module: None,
                line,
                message: format!("this function may run many times, and {shown} can be moved only once"),
                help: Some("give it a `.clone()`".into()),
            });
        }
        let away = path.steps.contains(&Step::Deref) || named && path.steps.contains(&Step::Index);
        if !away {
            return Ok(());
        }
        Err(Diag {
            module: None,
            line,
            message: format!("{shown} is part of something that stays, and moving it would leave a hole"),
            help: Some("`.clone()` it, or put something in its place: `replace(mut it, other)`".into()),
        })
    }
}
