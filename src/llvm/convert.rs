//! A number as another type.

use super::Gen;
use super::arith::suffix;
use super::values::float;
use crate::hir::{Expr, Kind};
use crate::types::{Ty, bits};

impl Gen<'_> {
    /// `u8(round(x))` and the like, on x86 without SSE4 the difference between
    /// a call for every number and none at all.
    pub fn convert_expr(&mut self, of: &Expr, to: &Ty, line: u32) -> String {
        let small = matches!(to, Ty::Num(name) | Ty::Lanes(name, _) if bits(name) <= 16);
        if small && !Self::is_float(to) && Self::is_float(&of.ty) {
            match &of.kind {
                Kind::Op("round", args) => {
                    let value = self.imm(&args[0]);
                    let value = self.bounded(&value, &of.ty, to);
                    return self.nearest(&value, &of.ty, to);
                }
                Kind::Op("trunc", args) => return self.convert_expr(&args[0], to, line),
                Kind::Op("floor", args) if !Self::is_signed(to) => {
                    return self.convert_expr(&args[0], to, line);
                }
                _ => {}
            }
        }
        let value = self.imm(of);
        self.convert(&value, &of.ty, to, line)
    }

    /// A float as a whole number of 16 bits or fewer: the closest there is,
    /// and 0 for NaN. `llvm.fptoui.sat` says the same and is slower in lanes.
    fn narrow(&mut self, value: &str, from: &Ty, to: &Ty) -> String {
        let value = self.bounded(value, from, to);
        self.whole(&value, from, to)
    }

    fn bounded(&mut self, value: &str, from: &Ty, to: &Ty) -> String {
        let (Ty::Num(name) | Ty::Lanes(name, _)) = to else { unreachable!("only to numbers") };
        let signed = Self::is_signed(to);
        let most = (1i64 << (bits(name) - u32::from(signed))) - 1;
        let least = if signed { -most - 1 } else { 0 };
        let mut value = value.to_string();
        if signed {
            let whole = self.imm_ty(from);
            let is = self.let_(format!("fcmp ord {whole} {value}, zeroinitializer"));
            let test = match from {
                Ty::Lanes(_, n) => format!("<{} x i1>", n.get()),
                _ => "i1".into(),
            };
            value =
                self.let_(format!("select {test} {is}, {whole} {value}, {whole} zeroinitializer"));
        }
        let (low, high) = (self.same(least as f64, from), self.same(most as f64, from));
        let value = self.better("max", &value, &low, from);
        self.better("min", &value, &high, from)
    }

    /// Rounded as `round` does, halves away from 0: half a step more and then
    /// cut, with a half just short of one so that 0.49999997 stays below it.
    fn nearest(&mut self, value: &str, from: &Ty, to: &Ty) -> String {
        let short = match from {
            Ty::Num("f32") | Ty::Lanes("f32", _) => f64::from(0.5f32.next_down()),
            _ => 0.5f64.next_down(),
        };
        let (whole, name) = (self.imm_ty(from), suffix(from));
        let mut half = self.same(short, from);
        if Self::is_signed(to) {
            half = self.let_(format!(
                "call {whole} @llvm.copysign.{name}({whole} {half}, {whole} {value})"
            ));
        }
        let value = self.let_(format!("fadd {whole} {value}, {half}"));
        self.whole(&value, from, to)
    }

    /// Cut to a whole number known to fit.
    fn whole(&mut self, value: &str, from: &Ty, to: &Ty) -> String {
        let middle = match to {
            Ty::Lanes(_, n) => format!("<{} x i32>", n.get()),
            _ => "i32".into(),
        };
        let (a, b) = (self.imm_ty(from), self.imm_ty(to));
        let wide = self.let_(format!("fptosi {a} {value} to {middle}"));
        self.let_(format!("trunc {middle} {wide} to {b}"))
    }

    /// A float, in every lane if there are any.
    fn same(&self, value: f64, ty: &Ty) -> String {
        match ty {
            Ty::Lanes(name, _) => {
                format!("splat ({} {})", Self::number(name), float(value, &Ty::Num(name)))
            }
            ty => float(value, ty),
        }
    }

    /// A number as another type. What does not fit ends the program, except
    /// that lanes wrap and a float too large is the largest there is.
    pub fn convert(&mut self, value: &str, from: &Ty, to: &Ty, line: u32) -> String {
        let (a, b) = (self.imm_ty(from), self.imm_ty(to));
        let (old, new) = (Self::is_float(from), Self::is_float(to));
        let of_bool = matches!(from, Ty::Bool | Ty::Mask(_));
        let signed = Self::is_signed(from);
        let size = |ty: &Ty| match ty {
            Ty::Num(name) | Ty::Lanes(name, _) => bits(name),
            Ty::Bool | Ty::Mask(_) => 1,
            _ => 64,
        };
        let (was, is) = (size(from), size(to));
        match (old, new) {
            (true, true) if was < is => self.let_(format!("fpext {a} {value} to {b}")),
            (true, true) if was > is => self.let_(format!("fptrunc {a} {value} to {b}")),
            (true, true) => value.to_string(),
            (false, true) => {
                let op = if signed { "sitofp" } else { "uitofp" };
                self.let_(format!("{op} {a} {value} to {b}"))
            }
            (true, false) if is <= 16 => self.narrow(value, from, to),
            (true, false) => {
                let op = if Self::is_signed(to) { "fptosi" } else { "fptoui" };
                let (x, y) = (suffix(from), suffix(to));
                self.let_(format!("call {b} @llvm.{op}.sat.{y}.{x}({a} {value})"))
            }
            (false, false) => {
                let extend = if signed { "sext" } else { "zext" };
                let Ty::Num(name) = to else {
                    return self.resize(value, was, is, extend, &a, &b);
                };
                // A lane and a bool are small enough for anything.
                if of_bool || matches!(from, Ty::Lane(_)) {
                    return self.resize(value, was, is, extend, &a, &b);
                }
                let result = self.resize(value, was, is, extend, &a, &b);
                let to_signed = Self::is_signed(to);
                let always = was < is && (!signed || to_signed) || was == is && signed == to_signed;
                if always {
                    return result;
                }
                let fits = if was > is {
                    let back = if to_signed { "sext" } else { "zext" };
                    let again = self.let_(format!("{back} {b} {result} to {a}"));
                    let same = self.let_(format!("icmp eq {a} {again}, {value}"));
                    // Same bits, and the same sign too.
                    match (signed, to_signed) {
                        (false, true) => {
                            let above = self.let_(format!("icmp sge {b} {result}, 0"));
                            self.let_(format!("and i1 {same}, {above}"))
                        }
                        _ => same,
                    }
                } else if signed {
                    self.let_(format!("icmp sge {a} {value}, 0"))
                } else {
                    self.let_(format!("icmp sge {b} {result}, 0"))
                };
                let says = format!("this {} does not fit in {name}", from.show());
                self.or_trap(&fits, |g| g.trap(&says, line));
                result
            }
        }
    }

    pub fn resize(
        &mut self,
        value: &str,
        was: u32,
        is: u32,
        extend: &str,
        a: &str,
        b: &str,
    ) -> String {
        match was.cmp(&is) {
            std::cmp::Ordering::Less => self.let_(format!("{extend} {a} {value} to {b}")),
            std::cmp::Ordering::Greater => self.let_(format!("trunc {a} {value} to {b}")),
            std::cmp::Ordering::Equal => value.to_string(),
        }
    }
}
