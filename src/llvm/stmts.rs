//! Statements, and what is given back when a block ends.

use super::{Gen, Scope};
use crate::hir::{Block, Expr, Label, Stmt};
use crate::types::Ty;

impl Gen<'_> {
    /// Statements in the scope that is open.
    pub fn block(&mut self, body: &Block) {
        for stmt in body {
            if self.f.dead {
                return;
            }
            self.stmt(stmt);
        }
    }

    fn scoped(&mut self, body: &Block) {
        self.open();
        self.block(body);
        self.close();
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Declare(id) => {
                let (slot, ty) = (self.slot(*id), self.f.locals[*id].ty.clone());
                if self.needs_drop(&ty) {
                    self.zero(&slot, &ty);
                    self.drop_later(&slot, &ty);
                }
            }
            Stmt::Set(id, value) => {
                let slot = self.slot(*id);
                self.one(|g| g.into(value, &slot));
            }
            Stmt::Let(id, value) => {
                let (slot, ty) = (self.slot(*id), self.f.locals[*id].ty.clone());
                self.open();
                self.into(value, &slot);
                let made = self.f.scopes.pop().unwrap_or_default();
                if self.sees(&ty) {
                    // What it looks at has to last as long as it does.
                    let maybe = self.f.scopes.last().is_some_and(|scope| scope.choices > 0);
                    for drop in made.drops {
                        if maybe && !drop.maybe {
                            self.drop_later(&drop.at, &drop.ty);
                        } else if let Some(scope) = self.f.scopes.last_mut() {
                            scope.drops.push(drop);
                        }
                    }
                } else {
                    self.drop_all(&made.drops);
                }
                self.drop_later(&slot, &ty);
            }
            Stmt::Assign(place, value) => self.one(|g| g.assign(place, value)),
            Stmt::Expr(value) => self.one(|g| {
                if g.is_imm(&value.ty) {
                    g.imm(value);
                } else {
                    let at = g.room_for(&value.ty);
                    g.into(value, &at);
                    g.drop_value(&at, &value.ty);
                }
                if value.ty == Ty::Never {
                    g.line("unreachable");
                    g.f.dead = true;
                }
            }),
            Stmt::If(test, yes, no) => self.branch(test, yes, no),
            Stmt::Loop { label, body, step } => self.repeat(*label, body, step),
            Stmt::Scope { label, body } => {
                let end = self.new_block("end");
                self.f.scopes.push(Scope {
                    label: Some((*label, end.clone(), end.clone())),
                    ..Scope::default()
                });
                self.block(body);
                self.close();
                self.jump(&end);
                self.start(&end);
            }
            Stmt::Break(label) => self.leave(*label, false),
            Stmt::Continue(label) => self.leave(*label, true),
            Stmt::Return(value) => self.give_back(value.as_ref()),
        }
    }

    /// One statement's work, and then what it made only for itself goes.
    fn one(&mut self, work: impl FnOnce(&mut Self)) {
        self.open();
        work(self);
        self.close();
    }

    /// Whether a value looks at something that is somewhere else.
    pub fn sees(&self, ty: &Ty) -> bool {
        match ty {
            Ty::View(_) | Ty::MutRef(_) => true,
            Ty::Option(_) | Ty::Tuple(_) | Ty::Result(..) => {
                self.shape(ty).is_some_and(|shape| shape.all().into_iter().any(|ty| self.sees(ty)))
            }
            _ => false,
        }
    }

    fn assign(&mut self, place: &Expr, value: &Expr) {
        let ty = &place.ty;
        if self.is_imm(ty) {
            let value = self.imm(value);
            let at = self.place(place);
            self.store(ty, &value, &at);
            return;
        }
        // Whole before any of it is written: it may read what it replaces.
        let new = self.room_for(ty);
        self.into(value, &new);
        let at = self.place(place);
        self.drop_value(&at, ty);
        self.copy_mem(&at, &new, ty);
    }

    fn branch(&mut self, test: &Expr, yes: &Block, no: &Block) {
        self.open();
        let test = self.imm(test);
        self.close();
        let (then, other, end) = (self.new_block("then"), self.new_block("else"), self.new_block("end"));
        let empty = no.is_empty();
        self.choose(&test, &then, if empty { &end } else { &other });
        self.start(&then);
        self.scoped(yes);
        let mut ends = !self.f.dead;
        self.jump(&end);
        if !empty {
            self.start(&other);
            self.scoped(no);
            ends |= !self.f.dead;
            self.jump(&end);
        }
        if ends || empty {
            self.start(&end);
        }
    }

    fn repeat(&mut self, label: Label, body: &Block, step: &Block) {
        let (top, next, end) = (self.new_block("loop"), self.new_block("next"), self.new_block("end"));
        self.jump(&top);
        self.start(&top);
        self.f.scopes.push(Scope {
            label: Some((label, end.clone(), next.clone())),
            ..Scope::default()
        });
        self.block(body);
        self.close();
        self.jump(&next);
        self.start(&next);
        self.scoped(step);
        self.jump(&top);
        self.start(&end);
    }

    /// Out of a loop or a scope, giving back what was made on the way in.
    fn leave(&mut self, label: Label, again: bool) {
        let mut to = String::new();
        for at in (0..self.f.scopes.len()).rev() {
            let drops = self.f.scopes[at].drops.clone();
            self.drop_all(&drops);
            if let Some((found, end, next)) = &self.f.scopes[at].label
                && *found == label
            {
                to = if again { next.clone() } else { end.clone() };
                break;
            }
        }
        self.jump(&to);
    }

    fn give_back(&mut self, value: Option<&Expr>) {
        let ret = self.f.ret.0.clone().unwrap_or(Ty::Unit);
        self.open();
        let line = match value {
            Some(value) if !self.is_imm(&ret) => {
                self.into(value, "%ret");
                "ret void".to_string()
            }
            Some(value) => {
                let value = self.imm(value);
                match self.returns(&ret).as_str() {
                    "void" => "ret void".into(),
                    ty => format!("ret {ty} {value}"),
                }
            }
            None => "ret void".into(),
        };
        for at in (0..self.f.scopes.len()).rev() {
            let drops = self.f.scopes[at].drops.clone();
            self.drop_all(&drops);
        }
        self.f.scopes.pop();
        self.line(line);
        self.f.dead = true;
    }
}
