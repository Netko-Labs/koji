//! Which methods change `this`. Nobody says so: one does if it assigns to it,
//! lends it to be changed, or calls another that does.

use super::Checker;
use super::places::check_mutable;
use crate::diag::{Diag, Res};
use crate::hir::{self, Callee, Expr, Kind, LocalId, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    pub fn effects(&mut self) -> Res<()> {
        // For each method, whether it changes `this`, and whom it hands it to.
        let mut asks: Vec<Vec<usize>> = Vec::new();
        for fun in &mut self.out {
            let mut asked = Vec::new();
            if fun.has_this {
                let this = fun.params[0];
                let mut changes = false;
                assigns(&fun.body, this, &mut changes);
                let mut body = std::mem::take(&mut fun.body);
                hir::visit(&mut body, &mut |e| match &e.kind {
                    Kind::BorrowMut(place) | Kind::Move(place) if root(place) == Some(this) => {
                        changes = true
                    }
                    Kind::Block(block, _) => assigns(block, this, &mut changes),
                    Kind::Closure(closure) => assigns(&closure.body, this, &mut changes),
                    Kind::Call(Callee::Fun(callee), args) => {
                        if let Some(Expr { kind: Kind::Receiver(place), .. }) = args.first()
                            && root(place) == Some(this)
                        {
                            asked.push(*callee);
                        }
                    }
                    _ => {}
                });
                fun.body = body;
                fun.changes_this = changes;
            }
            asks.push(asked);
        }
        loop {
            let mut again = false;
            for (id, asked) in asks.iter().enumerate() {
                if !self.out[id].changes_this
                    && asked.iter().any(|callee| self.out[*callee].changes_this)
                {
                    self.out[id].changes_this = true;
                    again = true;
                }
            }
            if !again {
                break;
            }
        }
        let changing: Vec<bool> = self.out.iter().map(|fun| fun.changes_this).collect();
        for fun in &mut self.out {
            if fun.changes_this
                && let Ty::View(of) = fun.locals[fun.params[0]].ty.clone()
            {
                fun.locals[fun.params[0]].ty = Ty::MutRef(of);
            }
            let mut wrong: Option<Diag> = None;
            let locals = &fun.locals;
            hir::visit(&mut fun.body, &mut |e| {
                // The type of `this` itself just changed.
                if let Kind::Local(id) = &e.kind {
                    e.ty = locals[*id].ty.clone();
                }
                let Kind::Call(Callee::Fun(callee), args) = &mut e.kind else { return };
                let Some(first) = args.first_mut() else { return };
                let Kind::Receiver(place) = &mut first.kind else { return };
                let place = std::mem::replace(place, Box::new(Expr::new(Kind::Unit, Ty::Unit, 0)));
                if changing[*callee] {
                    let at = Expr { line: e.line, ..(*place).clone() };
                    if let Err(diag) = check_mutable(&at, locals) {
                        wrong.get_or_insert(diag);
                    }
                    first.ty = Ty::MutRef(place.ty.clone().boxed());
                    first.kind = Kind::BorrowMut(place);
                } else {
                    first.ty = Ty::View(place.ty.clone().boxed());
                    first.kind = Kind::Borrow(place);
                }
            });
            if let Some(diag) = wrong {
                return Err(diag.within(fun.module));
            }
        }
        Ok(())
    }
}

/// The local a place is part of, or is seen through.
pub(crate) fn root(place: &Expr) -> Option<LocalId> {
    match &place.kind {
        Kind::Local(id) => Some(*id),
        Kind::Deref(of) | Kind::Field(of, _) | Kind::Index(of, ..) | Kind::Payload(of, ..) => {
            root(of)
        }
        _ => None,
    }
}

fn assigns(body: &[Stmt], this: LocalId, changes: &mut bool) {
    for stmt in body {
        match stmt {
            Stmt::Assign(place, _) => *changes |= root(place) == Some(this),
            Stmt::If(_, a, b) => {
                assigns(a, this, changes);
                assigns(b, this, changes);
            }
            Stmt::Loop { body, step, .. } => {
                assigns(body, this, changes);
                assigns(step, this, changes);
            }
            Stmt::Scope { body, .. } => assigns(body, this, changes),
            _ => {}
        }
    }
}
