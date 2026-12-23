//! Values too big for a register, made right where they are to be.

use super::Gen;
use crate::hir::{Expr, Kind};
use crate::types::Ty;

impl Gen<'_> {
    /// Works out `e` and leaves it at `to`, where nothing was.
    pub fn into(&mut self, e: &Expr, to: &str) {
        if self.is_imm(&e.ty) {
            let value = self.imm(e);
            self.store(&e.ty, &value, to);
            return;
        }
        match &e.kind {
            Kind::Str(text) => {
                let data = self.text(text);
                self.set_header(to, &data, &text.len().to_string(), "0");
            }
            Kind::Zero | Kind::Unit => self.zero(to, &e.ty),
            Kind::Copy(of) => {
                let from = self.place(of);
                self.copy_mem(to, &from, &e.ty);
            }
            Kind::Move(of) => {
                let from = self.place(of);
                self.move_value(to, &from, &e.ty);
            }
            Kind::Clone(of) => {
                let from = self.place(of);
                self.clone_value(to, &from, &e.ty);
            }
            // The header of a list, for looking at it.
            Kind::Borrow(of) => {
                let from = self.place(of);
                self.copy_mem(to, &from, &e.ty);
            }
            Kind::Struct(parts) if let Some(width) = self.word(&e.ty) => {
                self.word_into(&e.ty, parts, to, width);
            }
            Kind::Struct(parts) => {
                for (at, part) in parts.iter().enumerate() {
                    let field = self.field(&e.ty, to, at);
                    self.into(part, &field);
                }
            }
            Kind::Variant(variant, parts) => {
                for (at, part) in parts.iter().enumerate() {
                    let field = self.payload(&e.ty, to, *variant, at);
                    self.into(part, &field);
                }
                self.line(format!("store i8 {variant}, ptr {to}"));
            }
            Kind::List(items) => self.list(e, items, to),
            Kind::Repeat(one) => self.repeated(e, one, to),
            Kind::If(test, yes, no) => {
                let test = self.imm(test);
                self.either(&test, |g| g.into(yes, to), |g| g.into(no, to));
            }
            Kind::Block(body, value) => {
                self.block(body);
                self.revive();
                self.into(value, to);
            }
            Kind::Call(..) | Kind::CallClosure(..) => {
                self.call(e, Some(to));
            }
            Kind::Op(name, args) => self.op_into(name, args, e, to),
            _ if e.is_place() => {
                let from = self.place(e);
                self.copy_mem(to, &from, &e.ty);
            }
            kind => unreachable!("{kind:?} is not in memory"),
        }
    }

    /// Two ways to go on, meeting again after.
    pub fn either(&mut self, test: &str, yes: impl FnOnce(&mut Self), no: impl FnOnce(&mut Self)) {
        let (then, other, end) =
            (self.new_block("then"), self.new_block("else"), self.new_block("end"));
        self.choose(test, &then, &other);
        self.start(&then);
        self.deeper(yes);
        self.jump(&end);
        self.start(&other);
        self.deeper(no);
        self.jump(&end);
        self.start(&end);
    }

    /// Code that runs on some paths only: what it makes may not be there.
    pub fn deeper<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let at = self.f.scopes.len() - 1;
        self.f.scopes[at].choices += 1;
        let result = work(self);
        self.f.scopes[at].choices -= 1;
        result
    }

    fn list(&mut self, e: &Expr, items: &[Expr], to: &str) {
        let element = Self::element(&e.ty);
        let mem = self.mem(&element);
        if let Ty::Array(_) = e.ty {
            let size = self.layout(&element).0.max(1);
            let data = self.let_(format!("call ptr @koji.room(i64 {}, i64 {size})", items.len()));
            for (at, item) in items.iter().enumerate() {
                let place =
                    self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {at}"));
                self.into(item, &place);
            }
            let length = items.len().to_string();
            self.set_header(to, &data, &length, &length);
            return;
        }
        for (at, item) in items.iter().enumerate() {
            let place = self.let_(format!("getelementptr inbounds {mem}, ptr {to}, i64 {at}"));
            self.into(item, &place);
        }
    }

    fn repeated(&mut self, e: &Expr, one: &Expr, to: &str) {
        let Ty::Fixed(of, n) = &e.ty else { unreachable!("only a fixed list repeats in memory") };
        let mem = self.mem(of);
        let first = self.room_for(of);
        self.into(one, &first);
        self.counted(&n.get().to_string(), |g, at| {
            let place = g.let_(format!("getelementptr inbounds {mem}, ptr {to}, i64 {at}"));
            g.clone_value(&place, &first, of);
        });
        self.drop_value(&first, of);
    }

    /// A loop from 0, for what the generator writes itself.
    pub fn counted(&mut self, count: &str, body: impl FnOnce(&mut Self, &str)) {
        let (top, inside, end) =
            (self.new_block("loop"), self.new_block("do"), self.new_block("end"));
        let from = self.f.here.clone();
        self.jump(&top);
        self.start(&top);
        let (at, next) = (self.fresh(), self.fresh());
        let mark = self.f.body.len();
        self.line(format!("{at} = phi i64 [ 0, %{from} ], [ {next}, %BACK ]"));
        let more = self.let_(format!("icmp ult i64 {at}, {count}"));
        self.choose(&more, &inside, &end);
        self.start(&inside);
        body(self, &at);
        self.line(format!("{next} = add nuw i64 {at}, 1"));
        let back = self.f.here.clone();
        self.jump(&top);
        let tail = self.f.body.split_off(mark).replacen("%BACK", &format!("%{back}"), 1);
        self.f.body.push_str(&tail);
        self.start(&end);
    }
}
