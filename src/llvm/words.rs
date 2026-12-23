//! Structs of a few small whole numbers, like a pixel, move as one number.
//! LLVM turns a loop over `{ u8, u8, u8, u8 }` into lanes only if it sees one
//! load, some shifts and one store; a load a field costs more than it saves.

use super::Gen;
use crate::check::Shape;
use crate::hir::{Expr, Kind};
use crate::types::{Ty, bits};

impl Gen<'_> {
    /// How many bits it is as one number, if it is to move as one.
    pub fn word(&self, ty: &Ty) -> Option<u32> {
        let Some(Shape::Struct(fields)) = self.shape(ty) else { return None };
        let small = |ty: &Ty| match ty {
            Ty::Num(name) => bits(name) <= 16,
            Ty::Bool => true,
            _ => false,
        };
        let sizes: usize = fields.iter().map(|(_, ty)| self.layout(ty).0).sum();
        let (size, _) = self.layout(ty);
        let packed = fields.len() > 1 && size == sizes && matches!(size, 2 | 4 | 8);
        (packed && fields.iter().all(|(_, ty)| small(ty))).then_some(size as u32 * 8)
    }

    /// Where a field starts and how wide it is, in bits from the low end:
    /// every machine Koji writes for keeps the first byte there.
    fn bits_of(&self, ty: &Ty, at: usize) -> (u32, u32) {
        let Some(Shape::Struct(fields)) = self.shape(ty) else { return (0, 0) };
        let size = |ty: &Ty| self.layout(ty).0 as u32 * 8;
        (fields[..at].iter().map(|(_, ty)| size(ty)).sum(), size(&fields[at].1))
    }

    /// Reads a place that fits in a register.
    pub fn read(&mut self, place: &Expr) -> String {
        if let Kind::Field(of, at) = &place.kind
            && let Some(width) = self.word(&of.ty)
        {
            let from = self.place(of);
            let mut word = self.load_word(&of.ty, &from, width);
            let (start, _) = self.bits_of(&of.ty, *at);
            if start > 0 {
                word = self.let_(format!("lshr i{width} {word}, {start}"));
            }
            let small = self.imm_ty(&place.ty);
            return self.let_(format!("trunc i{width} {word} to {small}"));
        }
        let at = self.place(place);
        self.load(&place.ty, &at)
    }

    /// Changes one field: the others are written back as they were, and what
    /// is left of that when all of them change is one store.
    pub fn write_field(&mut self, place: &Expr, value: &str) -> bool {
        let Kind::Field(of, at) = &place.kind else { return false };
        let Some(width) = self.word(&of.ty) else { return false };
        let to = self.place(of);
        let old = self.load_word(&of.ty, &to, width);
        let (start, size) = self.bits_of(&of.ty, *at);
        let rest = !(((1u128 << size) - 1) << start) & ((1u128 << width) - 1);
        let kept = self.let_(format!("and i{width} {old}, {rest}"));
        let new = self.shifted(&place.ty, value, start, width);
        let word = self.let_(format!("or disjoint i{width} {kept}, {new}"));
        self.store_word(&of.ty, &word, &to, width);
        true
    }

    /// All the fields at once.
    pub fn word_into(&mut self, ty: &Ty, parts: &[Expr], to: &str, width: u32) {
        let mut word = "0".to_string();
        for (at, part) in parts.iter().enumerate() {
            let value = self.imm(part);
            let (start, _) = self.bits_of(ty, at);
            let part = self.shifted(&part.ty, &value, start, width);
            word = self.let_(format!("or disjoint i{width} {word}, {part}"));
        }
        self.store_word(ty, &word, to, width);
    }

    fn shifted(&mut self, ty: &Ty, value: &str, start: u32, width: u32) -> String {
        let small = self.imm_ty(ty);
        let wide = self.let_(format!("zext {small} {value} to i{width}"));
        if start == 0 { wide } else { self.let_(format!("shl nuw i{width} {wide}, {start}")) }
    }

    fn load_word(&mut self, ty: &Ty, at: &str, width: u32) -> String {
        let align = self.layout(ty).1;
        self.let_(format!("load i{width}, ptr {at}, align {align}"))
    }

    fn store_word(&mut self, ty: &Ty, word: &str, at: &str, width: u32) {
        let align = self.layout(ty).1;
        self.line(format!("store i{width} {word}, ptr {at}, align {align}"));
    }

    /// The same bytes somewhere else.
    pub fn copy_word(&mut self, to: &str, from: &str, ty: &Ty, width: u32) {
        let word = self.load_word(ty, from, width);
        self.store_word(ty, &word, to, width);
    }
}
