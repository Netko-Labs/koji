//! From one number to another: `u32(x)`, `u8.wrap(x)`, `f32.fromBits(x)`, and
//! what each type says of itself.

use super::{Checker, Shape};
use crate::ast::{self, Arg};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind};
use crate::types::{Ty, bits, is_float, is_signed};

impl Checker<'_> {
    pub fn convert(&mut self, to: &'static str, value: &ast::Expr, line: u32) -> Res<Expr> {
        let ty = Ty::Num(to);
        let got = self.expr(value, None)?;
        let from = self.find(&got.ty);
        let got = self.own(got);
        let ty = match &from {
            from if *from == ty => return Ok(got),
            Ty::Var(_) if self.unify(&from, &ty) => return Ok(got),
            Ty::Lanes(_, n) | Ty::Mask(n) => Ty::Lanes(to, n.clone()),
            Ty::Num(_) | Ty::Var(_) | Ty::Bool | Ty::Lane(_) => ty,
            Ty::Str => {
                return fail_with(
                    line,
                    "text is not a number until it is read",
                    "write `text.parse() ?? 0`",
                );
            }
            Ty::Named(..) => match self.shape(&from, line)? {
                Some(Shape::Enum(_)) if self.is_copy(&from) => {
                    let place = self.place(got);
                    let tag = Expr::new(Kind::Tag(place.boxed()), Ty::Num("u8"), line);
                    return Ok(Expr::new(Kind::Convert(tag.boxed()), ty, line));
                }
                _ => return self.mismatch(&from, &ty, line),
            },
            _ => return self.mismatch(&from, &ty, line),
        };
        Ok(Expr::new(Kind::Convert(got.boxed()), ty, line))
    }

    pub fn of_bits(&mut self, to: &'static str, args: &[Arg], line: u32) -> Res<Expr> {
        let ([arg], true) = (args, is_float(to)) else {
            return fail(line, format!("`{to}.fromBits` is for f32 and f64, and takes one number"));
        };
        let from = Ty::Num(if bits(to) == 32 { "u32" } else { "u64" });
        let value = self.wrapped(from, &arg.value, line)?;
        Ok(Expr::new(Kind::Op("bits", vec![value]), Ty::Num(to), line))
    }

    /// `u8.wrap(n)`: the low bits, whatever is lost.
    pub fn wrapped(&mut self, ty: Ty, value: &ast::Expr, line: u32) -> Res<Expr> {
        let got = self.expr(value, None)?;
        if self.find(&got.ty) == Ty::Bool {
            let got = self.own(got);
            return Ok(Expr::new(Kind::Convert(got.boxed()), ty, line));
        }
        if !self.is_int(&got.ty) {
            let shown = self.settled(&got.ty).show();
            return fail(line, format!("`wrap` takes a whole number, and this is {shown}"));
        }
        let got = self.own(got);
        if matches!(self.find(&got.ty), Ty::Var(_)) {
            self.unify(&got.ty, &ty);
        }
        Ok(Expr::new(Kind::Op("wrap", vec![got]), ty, line))
    }

    pub fn number_constant(
        &mut self,
        owner: &str,
        name: &str,
        want: Option<&Ty>,
        line: u32,
    ) -> Option<Expr> {
        use std::f64::consts as math;
        let float = |s: &mut Self, value: f64| {
            let ty = s.float_ty(want);
            Some(Expr::new(Kind::Float(value), ty, line))
        };
        if owner == "Math" {
            return match name {
                "PI" => float(self, math::PI),
                "E" => float(self, math::E),
                "SQRT2" => float(self, math::SQRT_2),
                "LN2" => float(self, math::LN_2),
                _ => None,
            };
        }
        let number = self.number_named(owner)?;
        let ty = Ty::Num(number);
        if name == "BITS" {
            return Some(Expr::new(Kind::Int(bits(number).into()), Ty::Num("u32"), line));
        }
        if is_float(number) {
            let small = number == "f32";
            let value = match name {
                "MAX" => {
                    if small {
                        f32::MAX.into()
                    } else {
                        f64::MAX
                    }
                }
                "MIN" => {
                    if small {
                        f32::MIN.into()
                    } else {
                        f64::MIN
                    }
                }
                "EPSILON" => {
                    if small {
                        f32::EPSILON.into()
                    } else {
                        f64::EPSILON
                    }
                }
                _ => return None,
            };
            return Some(Expr::new(Kind::Float(value), ty, line));
        }
        let (low, high) = range(number);
        let value = match name {
            "MAX" => high,
            "MIN" => low,
            _ => return None,
        };
        Some(Expr::new(Kind::Int(value), ty, line))
    }
}

pub(crate) fn range(number: &str) -> (i128, i128) {
    let bits = bits(number);
    match is_signed(number) {
        true => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
        false => (0, (1 << bits) - 1),
    }
}
