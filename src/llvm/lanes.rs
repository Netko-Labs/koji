//! Lanes brought back to one value.

use super::Gen;
use super::arith::suffix;
use crate::types::Ty;

impl Gen<'_> {
    /// A mask as the bits of a number, the first lane lowest.
    fn as_bits(&mut self, mask: &str, n: usize) -> String {
        self.let_(format!("bitcast <{n} x i1> {mask} to i{n}"))
    }

    pub fn any_lane(&mut self, mask: &str, ty: &Ty) -> String {
        let (Ty::Lanes(_, n) | Ty::Mask(n)) = ty else { unreachable!("only lanes have lanes") };
        let bits = self.as_bits(mask, n.get());
        self.let_(format!("icmp ne i{} {bits}, 0", n.get()))
    }

    pub fn all_lanes(&mut self, mask: &str, n: usize) -> String {
        let bits = self.as_bits(mask, n);
        self.let_(format!("icmp eq i{n} {bits}, -1"))
    }

    pub fn mask_bits(&mut self, mask: &str, n: usize) -> String {
        let bits = self.as_bits(mask, n);
        if n == 64 { bits } else { self.let_(format!("zext i{n} {bits} to i64")) }
    }

    pub fn count_lanes(&mut self, mask: &str, n: usize) -> String {
        let bits = self.mask_bits(mask, n);
        self.let_(format!("call i64 @llvm.ctpop.i64(i64 {bits})"))
    }

    pub fn sum_lanes(&mut self, value: &str, ty: &Ty) -> String {
        let (whole, one) = (self.imm_ty(ty), self.imm_ty(&Self::element(ty)));
        let name = suffix(ty);
        if Self::is_float(ty) {
            // Pairs, not one by one: another rounding, and as good a one.
            let zero = self.let_(format!("fneg {one} 0.0"));
            return self.let_(format!(
                "call reassoc {one} @llvm.vector.reduce.fadd.{name}({one} {zero}, {whole} {value})"
            ));
        }
        self.let_(format!("call {one} @llvm.vector.reduce.add.{name}({whole} {value})"))
    }

    /// The least or the most of all lanes, half against half.
    pub fn best_lane(&mut self, op: &str, value: &str, ty: &Ty) -> String {
        let Ty::Lanes(name, n) = ty else { unreachable!("only lanes have lanes") };
        let one = Self::number(name);
        if !Self::is_float(ty) {
            let sign = if Self::is_signed(ty) { 's' } else { 'u' };
            let (whole, name) = (self.imm_ty(ty), suffix(ty));
            return self.let_(format!(
                "call {one} @llvm.vector.reduce.{sign}{op}.{name}({whole} {value})"
            ));
        }
        let mut n = n.get();
        let mut value = value.to_string();
        while n > 1 && n.is_multiple_of(2) {
            let half = n / 2;
            let side = |from: usize| {
                (from..from + half).map(|i| format!("i32 {i}")).collect::<Vec<_>>().join(", ")
            };
            let whole = format!("<{n} x {one}>");
            let low = self.let_(format!(
                "shufflevector {whole} {value}, {whole} poison, <{half} x i32> <{}>",
                side(0)
            ));
            let high = self.let_(format!(
                "shufflevector {whole} {value}, {whole} poison, <{half} x i32> <{}>",
                side(half)
            ));
            value = self.better(op, &low, &high, &Ty::Lanes(name, crate::types::Size::Is(half)));
            n = half;
        }
        let whole = format!("<{n} x {one}>");
        let mut best = self.let_(format!("extractelement {whole} {value}, i64 0"));
        for at in 1..n {
            let next = self.let_(format!("extractelement {whole} {value}, i64 {at}"));
            best = self.better(op, &best, &next, &Ty::Num(name));
        }
        best
    }

    /// `min` and `max` of two. For floats it is the comparison and nothing
    /// more, so with a NaN the second one wins.
    pub fn better(&mut self, op: &str, a: &str, b: &str, ty: &Ty) -> String {
        let whole = self.imm_ty(ty);
        if Self::is_float(ty) {
            let test = if op == "min" { "olt" } else { "ogt" };
            let first = self.let_(format!("fcmp {test} {whole} {a}, {b}"));
            let test = match ty {
                Ty::Lanes(_, n) => format!("<{} x i1>", n.get()),
                _ => "i1".into(),
            };
            return self.let_(format!("select {test} {first}, {whole} {a}, {whole} {b}"));
        }
        let sign = if Self::is_signed(ty) { 's' } else { 'u' };
        let name = suffix(ty);
        self.let_(format!("call {whole} @llvm.{sign}{op}.{name}({whole} {a}, {whole} {b})"))
    }
}
