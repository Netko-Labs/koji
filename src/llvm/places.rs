//! Where things are, and moving bytes there and back.

use super::Gen;
use super::layout::HEADER;
use crate::check::Shape;
use crate::hir::{Expr, Kind};
use crate::types::Ty;

impl Gen<'_> {
    /// The address of a place.
    pub fn place(&mut self, e: &Expr) -> String {
        match &e.kind {
            Kind::Local(id) => self.slot(*id),
            // A borrowed list is its header, wherever that is kept.
            Kind::Deref(of) if matches!(&of.ty, Ty::View(inner) if Self::is_list(inner)) => {
                self.held(of)
            }
            Kind::Deref(of) => self.imm(of),
            Kind::Field(of, at) => {
                let from = self.place(of);
                self.field(&of.ty, &from, *at)
            }
            Kind::Payload(of, variant, field) => {
                let from = self.place(of);
                self.payload(&of.ty, &from, *variant, *field)
            }
            Kind::Index(of, at, check) => self.element_at(of, at, *check, e.line),
            Kind::Temp(value) => {
                let at = self.held(value);
                self.drop_later(&at, &value.ty);
                at
            }
            Kind::Global(at) => format!("@global.{at}"),
            _ => self.held(e),
        }
    }

    /// Where a value is in memory, put there if it is nowhere yet.
    pub fn held(&mut self, e: &Expr) -> String {
        if e.is_place() {
            return self.place(e);
        }
        // Looking at a list copies nothing but where it is.
        if let Kind::Borrow(of) = &e.kind
            && Self::is_list(&of.ty)
        {
            return self.place(of);
        }
        let at = self.room_for(&e.ty);
        self.into(e, &at);
        at
    }

    pub fn field(&mut self, ty: &Ty, from: &str, at: usize) -> String {
        let mem = self.mem(ty);
        self.let_(format!("getelementptr inbounds {mem}, ptr {from}, i64 0, i32 {at}"))
    }

    pub fn payload(&mut self, ty: &Ty, from: &str, variant: usize, field: usize) -> String {
        let (whole, inner) = (self.mem(ty), self.variant_ty(ty, variant));
        let inside = self.let_(format!("getelementptr inbounds {whole}, ptr {from}, i64 0, i32 1"));
        self.let_(format!("getelementptr inbounds {inner}, ptr {inside}, i64 0, i32 {field}"))
    }

    fn element_at(&mut self, of: &Expr, at: &Expr, check: bool, line: u32) -> String {
        let list = self.place(of);
        let at = self.imm(at);
        let element = Self::element(&of.ty);
        let mem = self.mem(&element);
        if Self::is_list(&of.ty) {
            if check {
                let length = self.length_at(&list);
                self.check_index(&at, &length, line);
            }
            let data = self.data_at(&list);
            return self.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {at}"));
        }
        let length = match &of.ty {
            Ty::Fixed(_, n) | Ty::Lanes(_, n) | Ty::Mask(n) => n.get(),
            _ => 0,
        };
        if check && at.parse::<usize>().is_ok_and(|at| at < length) {
        } else if check {
            self.check_index(&at, &length.to_string(), line);
        }
        self.let_(format!("getelementptr inbounds [{length} x {mem}], ptr {list}, i64 0, i64 {at}"))
    }

    pub fn check_index(&mut self, at: &str, length: &str, line: u32) {
        let fits = self.let_(format!("icmp ult i64 {at}, {length}"));
        let place = self.source(line);
        self.or_trap(&fits, |g| {
            g.line(format!("call void @koji.no_index({place}, i64 {at}, i64 {length})"));
        });
    }

    /// Goes on if `fits`, and otherwise ends the program with `trap`.
    pub fn or_trap(&mut self, fits: &str, trap: impl FnOnce(&mut Self)) {
        let (ok, wrong) = (self.new_block("ok"), self.new_block("trap"));
        self.line(format!("br i1 {fits}, label %{ok}, label %{wrong}, !prof !1"));
        self.f.dead = true;
        self.start(&wrong);
        trap(self);
        self.line("unreachable");
        self.start(&ok);
    }

    pub fn trap(&mut self, says: &str, line: u32) {
        let place = self.source(line);
        let text = self.text(says);
        self.line(format!("call void @koji.trap({place}, ptr {text}, i64 {})", says.len()));
    }

    /// The file and the line, as the runtime takes them.
    pub fn source(&mut self, line: u32) -> String {
        let path = format!("{}\0", self.paths[self.f.module]);
        let path = self.text(&path);
        format!("ptr {path}, i32 {line}")
    }

    /// The bytes of a string, once in the program however often it is used.
    pub fn text(&mut self, text: &str) -> String {
        use std::fmt::Write;
        if let Some(at) = self.texts.get(text) {
            return format!("@text.{at}");
        }
        let at = self.texts.len();
        self.texts.insert(text.to_string(), at);
        let bytes = super::quoted(text);
        let _ = writeln!(
            self.globals,
            "@text.{at} = private unnamed_addr constant [{} x i8] c{bytes}",
            text.len()
        );
        format!("@text.{at}")
    }

    pub fn data_at(&mut self, list: &str) -> String {
        self.let_(format!("load ptr, ptr {list}"))
    }

    pub fn length_at(&mut self, list: &str) -> String {
        let at = self.length_place(list);
        self.let_(format!("load i64, ptr {at}"))
    }

    pub fn length_place(&mut self, list: &str) -> String {
        self.let_(format!("getelementptr inbounds {HEADER}, ptr {list}, i64 0, i32 1"))
    }

    pub fn room_place(&mut self, list: &str) -> String {
        self.let_(format!("getelementptr inbounds {HEADER}, ptr {list}, i64 0, i32 2"))
    }

    pub fn set_header(&mut self, at: &str, data: &str, length: &str, room: &str) {
        self.line(format!("store ptr {data}, ptr {at}"));
        let place = self.length_place(at);
        self.line(format!("store i64 {length}, ptr {place}"));
        let place = self.room_place(at);
        self.line(format!("store i64 {room}, ptr {place}"));
    }

    pub fn copy_mem(&mut self, to: &str, from: &str, ty: &Ty) {
        if let Some(width) = self.word(ty) {
            return self.copy_word(to, from, ty, width);
        }
        let (size, align) = self.layout(ty);
        if size > 0 && to != from {
            self.copy_bytes(to, from, &size.to_string(), align);
        }
    }

    pub fn copy_bytes(&mut self, to: &str, from: &str, size: &str, align: usize) {
        self.line(format!(
            "call void @llvm.memcpy.p0.p0.i64(ptr align {align} {to}, ptr align {align} {from}, i64 {size}, i1 false)"
        ));
    }

    pub fn zero(&mut self, at: &str, ty: &Ty) {
        let (size, align) = self.layout(ty);
        if size > 0 {
            self.line(format!(
                "call void @llvm.memset.p0.i64(ptr align {align} {at}, i8 0, i64 {size}, i1 false)"
            ));
        }
    }

    /// A value out of memory and into a register.
    pub fn load(&mut self, ty: &Ty, at: &str) -> String {
        let imm = self.imm_ty(ty);
        match ty {
            Ty::Unit | Ty::Never => String::new(),
            Ty::Bool => {
                let byte = self.let_(format!("load i8, ptr {at}, !range !2, !noundef !0"));
                self.let_(format!("trunc nuw i8 {byte} to i1"))
            }
            Ty::Mask(n) => {
                let bytes = self.let_(format!("load <{} x i8>, ptr {at}, align 1", n.get()));
                self.let_(format!("trunc <{} x i8> {bytes} to {imm}", n.get()))
            }
            Ty::View(_) | Ty::MutRef(_) | Ty::Closure(_) => {
                self.let_(format!("load ptr, ptr {at}, !nonnull !0, !noundef !0"))
            }
            _ => {
                let align = self.layout(ty).1;
                self.let_(format!("load {imm}, ptr {at}, align {align}"))
            }
        }
    }

    pub fn store(&mut self, ty: &Ty, value: &str, at: &str) {
        let imm = self.imm_ty(ty);
        match ty {
            Ty::Unit | Ty::Never => {}
            Ty::Bool => {
                let byte = self.let_(format!("zext i1 {value} to i8"));
                self.line(format!("store i8 {byte}, ptr {at}"));
            }
            Ty::Mask(n) => {
                let bytes = self.let_(format!("zext {imm} {value} to <{} x i8>", n.get()));
                self.line(format!("store <{} x i8> {bytes}, ptr {at}, align 1", n.get()));
            }
            _ => {
                let align = self.layout(ty).1;
                self.line(format!("store {imm} {value}, ptr {at}, align {align}"));
            }
        }
    }

    /// Which variant is there. An option's value may be a borrow, and the byte
    /// in front says so all the same.
    pub fn tag(&mut self, of: &Expr) -> String {
        let at = self.place(of);
        self.tag_at(&at, &of.ty)
    }

    pub fn tag_at(&mut self, at: &str, ty: &Ty) -> String {
        let count = match self.shape(ty) {
            Some(Shape::Enum(variants)) => variants.len(),
            _ => 1,
        };
        if count == 2 {
            return self.let_(format!("load i8, ptr {at}, !range !2, !noundef !0"));
        }
        self.let_(format!("load i8, ptr {at}"))
    }
}
