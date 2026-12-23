//! Giving back what a value holds, and making another of it.

use std::fmt::Write;

use super::{Func, Gen, Glue};
use crate::check::Shape;
use crate::types::Ty;

impl Gen<'_> {
    pub(super) fn write_glue(&mut self, glue: &Glue, id: usize) {
        self.f = Func { here: "start".into(), ..Func::default() };
        self.open();
        let head = match glue {
            Glue::Drop(ty) => {
                self.drop_parts(ty, "%p");
                format!("define internal void @drop.{id}(ptr noalias %p)")
            }
            Glue::Clone(ty) => {
                self.clone_parts(ty, "%to", "%from");
                format!(
                    "define internal void @clone.{id}(ptr noalias %to, ptr noalias readonly %from)"
                )
            }
        };
        self.line("ret void");
        let _ = writeln!(
            self.functions,
            "{head} nounwind {{\n{}  br label %start\nstart:\n{}}}\n",
            self.f.entry, self.f.body
        );
    }

    fn drop_parts(&mut self, ty: &Ty, at: &str) {
        if Self::is_list(ty) {
            let place = self.room_place(at);
            let room = self.let_(format!("load i64, ptr {place}"));
            // No room of its own: it is a literal, moved out, or empty.
            let owned = self.let_(format!("icmp ne i64 {room}, 0"));
            let (free, end) = (self.new_block("free"), self.new_block("end"));
            self.choose(&owned, &free, &end);
            self.start(&free);
            let data = self.data_at(at);
            let element = Self::element(ty);
            if self.needs_drop(&element) {
                let mem = self.mem(&element);
                let length = self.length_at(at);
                self.counted(&length, |g, i| {
                    let item = g.let_(format!("getelementptr inbounds {mem}, ptr {data}, i64 {i}"));
                    g.drop_value(&item, &element);
                });
            }
            self.line(format!("call void @free(ptr {data})"));
            self.jump(&end);
            self.start(&end);
            return;
        }
        if let Ty::Fixed(of, n) = ty {
            let mem = self.mem(of);
            self.counted(&n.get().to_string(), |g, i| {
                let item = g.let_(format!("getelementptr inbounds {mem}, ptr {at}, i64 {i}"));
                g.drop_value(&item, of);
            });
            return;
        }
        match self.shape(ty).cloned() {
            Some(Shape::Struct(fields)) => {
                for (i, (_, field)) in fields.iter().enumerate() {
                    if self.needs_drop(field) {
                        let place = self.field(ty, at, i);
                        self.drop_value(&place, field);
                    }
                }
            }
            Some(Shape::Enum(variants)) => {
                self.each_variant(ty, at, &variants, |g, variant, i, field| {
                    if g.needs_drop(field) {
                        let place = g.payload(ty, at, variant, i);
                        g.drop_value(&place, field);
                    }
                })
            }
            None => {}
        }
    }

    /// Runs `each` on every field of the variant that is there.
    fn each_variant(
        &mut self,
        ty: &Ty,
        at: &str,
        variants: &[(String, Vec<(String, Ty)>)],
        mut each: impl FnMut(&mut Self, usize, usize, &Ty),
    ) {
        let tag = self.tag_at(at, ty);
        for (variant, (_, fields)) in variants.iter().enumerate() {
            if fields.is_empty() {
                continue;
            }
            let is = self.let_(format!("icmp eq i8 {tag}, {variant}"));
            let (then, end) = (self.new_block("then"), self.new_block("end"));
            self.choose(&is, &then, &end);
            self.start(&then);
            for (i, (_, field)) in fields.iter().enumerate() {
                each(self, variant, i, field);
            }
            self.jump(&end);
            self.start(&end);
        }
    }

    fn clone_parts(&mut self, ty: &Ty, to: &str, from: &str) {
        if Self::is_list(ty) {
            let element = Self::element(ty);
            let length = self.length_at(from);
            self.zero(to, ty);
            let some = self.let_(format!("icmp ne i64 {length}, 0"));
            let (fill, end) = (self.new_block("fill"), self.new_block("end"));
            self.choose(&some, &fill, &end);
            self.start(&fill);
            let size = self.layout(&element).0.max(1);
            let data = self.let_(format!("call ptr @koji.room(i64 {length}, i64 {size})"));
            let old = self.data_at(from);
            self.clone_items(&data, &old, &length, &element);
            self.set_header(to, &data, &length, &length);
            self.jump(&end);
            self.start(&end);
            return;
        }
        if let Ty::Fixed(of, n) = ty {
            self.clone_items(to, from, &n.get().to_string(), of);
            return;
        }
        match self.shape(ty).cloned() {
            Some(Shape::Struct(fields)) => {
                for (i, (_, field)) in fields.iter().enumerate() {
                    let (new, old) = (self.field(ty, to, i), self.field(ty, from, i));
                    self.clone_value(&new, &old, field);
                }
            }
            Some(Shape::Enum(variants)) => {
                self.copy_mem(to, from, ty);
                self.each_variant(ty, from, &variants, |g, variant, i, field| {
                    if g.needs_drop(field) {
                        let (new, old) =
                            (g.payload(ty, to, variant, i), g.payload(ty, from, variant, i));
                        g.clone_value(&new, &old, field);
                    }
                });
            }
            None => self.copy_mem(to, from, ty),
        }
    }

    pub fn clone_items(&mut self, to: &str, from: &str, count: &str, element: &Ty) {
        let (size, align) = self.layout(element);
        if !self.needs_drop(element) {
            let bytes = self.let_(format!("mul nuw i64 {count}, {size}"));
            self.copy_bytes(to, from, &bytes, align);
            return;
        }
        let mem = self.mem(element);
        self.counted(count, |g, i| {
            let new = g.let_(format!("getelementptr inbounds {mem}, ptr {to}, i64 {i}"));
            let old = g.let_(format!("getelementptr inbounds {mem}, ptr {from}, i64 {i}"));
            g.clone_value(&new, &old, element);
        });
    }

    pub fn clone_value(&mut self, to: &str, from: &str, ty: &Ty) {
        if self.needs_drop(ty) {
            let glue = self.glue(Glue::Clone(ty.clone()));
            self.line(format!("call void @clone.{glue}(ptr {to}, ptr {from})"));
        } else {
            self.copy_mem(to, from, ty);
        }
    }

    /// Takes a value and leaves nothing, so that dropping it does nothing.
    pub fn move_value(&mut self, to: &str, from: &str, ty: &Ty) {
        self.copy_mem(to, from, ty);
        if self.needs_drop(ty) {
            self.zero(from, ty);
        }
    }
}
