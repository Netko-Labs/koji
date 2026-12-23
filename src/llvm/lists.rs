//! Strings and arrays: three words that say where, how many, and room for how
//! many.

use super::Gen;
use crate::check::SOME;
use crate::hir::Expr;
use crate::types::Ty;

impl Gen<'_> {
    /// Does what `name` says to the list `args` start with, if it is about one.
    pub fn list_op(&mut self, name: &str, args: &[Expr], line: u32) -> bool {
        const OPS: &[&str] = &["push", "append", "clear", "truncate", "reserve", "swap"];
        if !OPS.contains(&name) {
            return false;
        }
        let of = Self::element(&args[0].ty);
        let list = self.imm(&args[0]);
        match name {
            "push" => self.push(&list, &of, &args[1]),
            "append" => {
                let more = self.held(&args[1]);
                let (data, count) = (self.data_at(&more), self.length_at(&more));
                let old = self.length_at(&list);
                let need = self.let_(format!("add i64 {old}, {count}"));
                self.reserve(&list, &of, &need);
                let mem = self.mem(&of);
                let to = self.data_at(&list);
                let end = self.let_(format!("getelementptr inbounds {mem}, ptr {to}, i64 {old}"));
                self.clone_items(&end, &data, &count, &of);
                self.set_length(&list, &need);
            }
            "clear" => self.truncate(&list, &of, "0"),
            "truncate" => {
                let to = self.imm(&args[1]);
                self.truncate(&list, &of, &to);
            }
            "reserve" => {
                let more = self.imm(&args[1]);
                let old = self.length_at(&list);
                let need = self.let_(format!("add i64 {old}, {more}"));
                self.reserve(&list, &of, &need);
            }
            _ => self.swap(&list, &of, args, line),
        }
        true
    }

    fn set_length(&mut self, list: &str, length: &str) {
        let place = self.length_place(list);
        self.line(format!("store i64 {length}, ptr {place}"));
    }

    fn reserve(&mut self, list: &str, of: &Ty, need: &str) {
        let place = self.room_place(list);
        let room = self.let_(format!("load i64, ptr {place}"));
        let short = self.let_(format!("icmp ugt i64 {need}, {room}"));
        let (grow, ok) = (self.new_block("grow"), self.new_block("ok"));
        self.line(format!("br i1 {short}, label %{grow}, label %{ok}, !prof !3"));
        self.f.dead = true;
        self.start(&grow);
        let size = self.layout(of).0.max(1);
        self.line(format!("call void @koji.grow(ptr {list}, i64 {size}, i64 {need})"));
        self.jump(&ok);
        self.start(&ok);
    }

    fn push(&mut self, list: &str, of: &Ty, value: &Expr) {
        // Worked out before the list moves to make room for it.
        let (imm, at) = if self.is_imm(of) {
            (Some(self.imm(value)), String::new())
        } else {
            let at = self.room_for(of);
            self.into(value, &at);
            (None, at)
        };
        let old = self.length_at(list);
        let need = self.let_(format!("add nuw i64 {old}, 1"));
        self.reserve(list, of, &need);
        let mem = self.mem(of);
        let data = self.data_at(list);
        let end = self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {old}"));
        match imm {
            Some(value) => self.store(of, &value, &end),
            None => self.copy_mem(&end, &at, of),
        }
        self.set_length(list, &need);
    }

    fn truncate(&mut self, list: &str, of: &Ty, to: &str) {
        let old = self.length_at(list);
        let new = if to == "0" {
            to.to_string()
        } else {
            self.let_(format!("call i64 @llvm.umin.i64(i64 {to}, i64 {old})"))
        };
        if self.needs_drop(of) {
            let mem = self.mem(of);
            let data = self.data_at(list);
            let count = self.let_(format!("sub nuw i64 {old}, {new}"));
            self.counted(&count, |g, i| {
                let at = g.let_(format!("add nuw i64 {new}, {i}"));
                let item = g.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {at}"));
                g.drop_value(&item, of);
            });
        }
        self.set_length(list, &new);
    }

    fn swap(&mut self, list: &str, of: &Ty, args: &[Expr], line: u32) {
        let mem = self.mem(of);
        let mut places = Vec::new();
        let ats = [self.imm(&args[1]), self.imm(&args[2])];
        for at in ats {
            let length = self.length_at(list);
            self.check_index(&at, &length, line);
            let data = self.data_at(list);
            places.push(self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {at}")));
        }
        let (a, b) = (self.room_for(of), self.room_for(of));
        self.copy_mem(&a, &places[0], of);
        self.copy_mem(&b, &places[1], of);
        self.copy_mem(&places[0], &b, of);
        self.copy_mem(&places[1], &a, of);
    }

    /// Operations whose result is not in a register.
    pub fn op_into(&mut self, name: &str, args: &[Expr], e: &Expr, to: &str) {
        match name {
            "pop" => self.pop(args, &e.ty, to),
            "slice" | "sliceText" => {
                let list = self.held(&args[0]);
                self.slice(name, &list, args, e.line, to);
            }
            "asList" => {
                let list = self.imm(&args[0]);
                let n = match &args[0].ty {
                    Ty::View(of) => match &**of {
                        Ty::Fixed(_, n) | Ty::Lanes(_, n) | Ty::Mask(n) => n.get(),
                        _ => 0,
                    },
                    _ => 0,
                };
                self.set_header(to, &list, &n.to_string(), "0");
            }
            // Text and its bytes are laid out alike.
            "bytes" | "text" => {
                let from = self.held(&args[0]);
                self.copy_mem(to, &from, &e.ty);
            }
            "replace" => {
                let place = self.imm(&args[0]);
                let new = self.room_for(&e.ty);
                self.into(&args[1], &new);
                self.copy_mem(to, &place, &e.ty);
                self.copy_mem(&place, &new, &e.ty);
            }
            name => unreachable!("`{name}` gives nothing to keep"),
        }
    }

    fn pop(&mut self, args: &[Expr], option: &Ty, to: &str) {
        let list = self.imm(&args[0]);
        let of = Self::element(&args[0].ty);
        let old = self.length_at(&list);
        let some = self.let_(format!("icmp ne i64 {old}, 0"));
        let (take, none, end) =
            (self.new_block("take"), self.new_block("none"), self.new_block("end"));
        self.choose(&some, &take, &none);
        self.start(&take);
        let last = self.let_(format!("add i64 {old}, -1"));
        self.set_length(&list, &last);
        let mem = self.mem(&of);
        let data = self.data_at(&list);
        let from = self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {last}"));
        let place = self.payload(option, to, SOME, 0);
        self.copy_mem(&place, &from, &of);
        self.line(format!("store i8 {SOME}, ptr {to}"));
        self.jump(&end);
        self.start(&none);
        self.zero(to, option);
        self.jump(&end);
        self.start(&end);
    }

    pub fn slice(&mut self, name: &str, list: &str, args: &[Expr], line: u32, to: &str) {
        let of = Self::element(&args[0].ty);
        let (from, end) = (self.imm(&args[1]), self.imm(&args[2]));
        let length = self.length_at(list);
        let within = self.let_(format!("icmp ule i64 {end}, {length}"));
        let ordered = self.let_(format!("icmp ule i64 {from}, {end}"));
        let fits = self.let_(format!("and i1 {within}, {ordered}"));
        let place = self.source(line);
        self.or_trap(&fits, |g| {
            g.line(format!(
                "call void @koji.no_slice({place}, i64 {from}, i64 {end}, i64 {length})"
            ));
        });
        let mem = self.mem(&of);
        let data = self.data_at(list);
        if name == "sliceText" {
            for at in [&from, &end] {
                self.between_characters(&data, at, &length, line);
            }
        }
        let start = self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {from}"));
        let count = self.let_(format!("sub nuw i64 {end}, {from}"));
        self.set_header(to, &start, &count, "0");
    }

    /// Text is cut between characters, never through one.
    fn between_characters(&mut self, data: &str, at: &str, length: &str, line: u32) {
        if at == "0" || at == length {
            return;
        }
        let inside = self.let_(format!("icmp ult i64 {at}, {length}"));
        let (look, ok) = (self.new_block("look"), self.new_block("ok"));
        self.choose(&inside, &look, &ok);
        self.start(&look);
        let place = self.let_(format!("getelementptr inbounds i8, ptr {data}, i64 {at}"));
        let byte = self.let_(format!("load i8, ptr {place}"));
        let whole = self.let_(format!("icmp sge i8 {byte}, -64"));
        self.or_trap(&whole, |g| g.trap("this cuts through a character", line));
        self.jump(&ok);
        self.start(&ok);
    }
}
