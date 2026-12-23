//! Writing lines, blocks and room for things, and keeping count of what has to
//! be given back.

use std::fmt::Write;

use super::{Drop, Gen, Glue, Scope};
use crate::hir::LocalId;
use crate::types::Ty;

impl Gen<'_> {
    /// One line, unless nothing gets here.
    pub(super) fn line(&mut self, text: impl AsRef<str>) {
        if !self.f.dead {
            self.f.body.push_str("  ");
            self.f.body.push_str(text.as_ref());
            self.f.body.push('\n');
        }
    }

    pub(super) fn fresh(&mut self) -> String {
        self.f.count += 1;
        format!("%v{}", self.f.count)
    }

    /// An instruction and the name of what it gives.
    pub(super) fn let_(&mut self, text: impl AsRef<str>) -> String {
        let name = self.fresh();
        self.line(format!("{name} = {}", text.as_ref()));
        name
    }

    pub(super) fn new_block(&mut self, name: &str) -> String {
        self.f.count += 1;
        format!("{name}{}", self.f.count)
    }

    pub(super) fn start(&mut self, block: &str) {
        let _ = writeln!(self.f.body, "{block}:");
        self.f.dead = false;
        self.f.here = block.to_string();
    }

    pub(super) fn jump(&mut self, block: &str) {
        self.line(format!("br label %{block}"));
        self.f.dead = true;
    }

    /// The rest of an expression is written even where nothing gets to it: what
    /// follows may name what it gives.
    pub(super) fn revive(&mut self) {
        if self.f.dead {
            let block = self.new_block("never");
            self.start(&block);
        }
    }

    pub(super) fn choose(&mut self, test: &str, yes: &str, no: &str) {
        self.line(format!("br i1 {test}, label %{yes}, label %{no}"));
        self.f.dead = true;
    }

    /// Room for a value, all of it at the start of the function.
    pub(super) fn room(&mut self, ty: &str) -> String {
        self.f.count += 1;
        let name = format!("%s{}", self.f.count);
        let _ = writeln!(self.f.entry, "  {name} = alloca {ty}");
        name
    }

    pub(super) fn room_for(&mut self, ty: &Ty) -> String {
        let ty = self.mem(ty);
        self.room(&ty)
    }

    /// Has `at` dropped when the innermost scope ends.
    pub(super) fn drop_later(&mut self, at: &str, ty: &Ty) {
        if !self.needs_drop(ty) {
            return;
        }
        let maybe = self.f.scopes.last().is_some_and(|scope| scope.choices > 0);
        if maybe {
            let mem = self.mem(ty);
            let _ = writeln!(self.f.entry, "  store {mem} zeroinitializer, ptr {at}");
        }
        if let Some(scope) = self.f.scopes.last_mut() {
            scope.drops.push(Drop { at: at.to_string(), ty: ty.clone(), maybe });
        }
    }

    pub(super) fn drop_all(&mut self, drops: &[Drop]) {
        for drop in drops.iter().rev() {
            self.drop_value(&drop.at, &drop.ty);
            if drop.maybe {
                let mem = self.mem(&drop.ty);
                self.line(format!("store {mem} zeroinitializer, ptr {}", drop.at));
            }
        }
    }

    pub(super) fn drop_value(&mut self, at: &str, ty: &Ty) {
        if self.needs_drop(ty) {
            let glue = self.glue(Glue::Drop(ty.clone()));
            self.line(format!("call void @drop.{glue}(ptr {at})"));
        }
    }

    pub(super) fn open(&mut self) {
        self.f.scopes.push(Scope::default());
    }

    pub(super) fn close(&mut self) {
        if let Some(scope) = self.f.scopes.pop() {
            self.drop_all(&scope.drops);
        }
    }

    pub(super) fn glue(&mut self, glue: Glue) -> usize {
        if let Some(id) = self.glue.get(&glue) {
            return *id;
        }
        let id = self.glue.len();
        self.glue.insert(glue.clone(), id);
        self.waiting.push_back((glue, id));
        id
    }

    /// Where a local lives.
    pub(super) fn slot(&mut self, id: LocalId) -> String {
        if let Some(slot) = self.f.slots.get(&id) {
            return slot.clone();
        }
        let ty = self.f.locals[id].ty.clone();
        let slot = self.room_for(&ty);
        self.f.slots.insert(id, slot.clone());
        slot
    }
}
