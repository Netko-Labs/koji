//! Functions the compiler writes itself: math, conversions, printing.

use super::literals::Piece;
use super::{Checker, Shape};
use crate::ast::{self, Arg};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Callee, Expr, Kind, Stmt};
use crate::types::{Ty, bits, is_float, is_signed};

const FLOAT_MATH: &[&str] = &[
    "sqrt", "floor", "ceil", "round", "trunc", "sin", "cos", "tan", "asin", "acos", "atan", "exp", "log",
    "log2", "log10",
];
const BITS: &[(&str, &str)] =
    &[("countOnes", "ctpop"), ("trailingZeros", "cttz"), ("leadingZeros", "ctlz")];
const WRAPS: &[(&str, &str)] = &[("wrapAdd", "raw+"), ("wrapSub", "raw-"), ("wrapMul", "raw*")];

impl Checker<'_> {
    pub fn builtin(&mut self, name: &str, args: &[Arg], want: Option<&Ty>, line: u32) -> Res<Option<Expr>> {
        let values: Vec<&ast::Expr> = args.iter().map(|arg| &arg.value).collect();
        if name.starts_with("__") {
            return self.internal(name, &values, line).map(Some);
        }
        let find = |list: &[(&str, &'static str)]| list.iter().find(|(n, _)| *n == name).map(|(_, op)| *op);
        if let (Some(op), [a, b]) = (find(WRAPS), values.as_slice()) {
            let (a, b, ty) = self.pair(a, b, want, line)?;
            return Ok(Some(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), ty, line)));
        }
        if let (Some(op), [x]) = (find(BITS), values.as_slice()) {
            let x = self.expr(x, None)?;
            if !self.is_int(&x.ty) {
                let shown = self.settled(&x.ty).show();
                return fail(line, format!("`{name}` takes a whole number, and this is {shown}"));
            }
            let x = self.own(x);
            return Ok(Some(Expr::new(Kind::Op(op, vec![x]), Ty::Num("u32"), line)));
        }
        if let (Some(op), [x]) = (FLOAT_MATH.iter().find(|op| **op == name), values.as_slice()) {
            let hint = want.cloned().unwrap_or(Ty::Num("f64"));
            let x = self.expr(x, Some(&hint))?;
            let ty = self.find(&x.ty);
            let float = match &ty {
                Ty::Num(name) | Ty::Lanes(name, _) => is_float(name),
                ty => self.is_number(ty) && !self.is_int(ty),
            };
            if !float {
                let shown = self.settled(&ty).show();
                return fail(line, format!("`{name}` takes an f32 or an f64, and this is {shown}"));
            }
            let x = self.own(x);
            return Ok(Some(Expr::new(Kind::Op(op, vec![x]), ty, line)));
        }
        Ok(Some(match (name, values.as_slice()) {
            ("min", [a, b]) | ("max", [a, b]) | ("atan2", [a, b]) | ("copysign", [a, b]) => {
                let op = ["min", "max", "atan2", "copysign"].into_iter().find(|op| *op == name).unwrap_or("min");
                let (a, b, ty) = self.pair(a, b, want, line)?;
                Expr::new(Kind::Op(op, vec![a, b]), ty, line)
            }
            ("min" | "max", [_, _, _, ..]) => {
                // `min(a, b, c)` is `min(min(a, b), c)`.
                let callee = ast::Expr { kind: ast::ExprKind::Name(name.into()), line };
                let (last, rest) = args.split_last().expect("there are three");
                let kind = ast::ExprKind::Call(Box::new(callee), rest.to_vec());
                let first = Arg { name: None, value: ast::Expr { kind, line } };
                return self.builtin(name, &[first, last.clone()], want, line);
            }
            ("pow", [a, b]) => {
                let (a, b, _) = self.pair(a, b, want, line)?;
                self.power(a, b, line)?
            }
            ("hypot", [a, b]) => {
                let (a, b, ty) = self.pair(a, b, want, line)?;
                let (a, b) = (self.hold(a), self.hold(b));
                let aa = self.arithmetic("*", a.clone(), a, line)?;
                let bb = self.arithmetic("*", b.clone(), b, line)?;
                let sum = self.arithmetic("+", aa, bb, line)?;
                Expr::new(Kind::Op("sqrt", vec![sum]), ty, line)
            }
            ("clamp", [x, low, high]) => {
                let (x, low, ty) = self.pair(x, low, want, line)?;
                let high = self.value(high, &ty)?;
                let floor = Expr::new(Kind::Op("max", vec![x, low]), ty.clone(), line);
                Expr::new(Kind::Op("min", vec![floor, high]), ty, line)
            }
            ("abs", [x]) => {
                let x = self.expr(x, want)?;
                let ty = self.find(&x.ty);
                if !self.is_number(&ty) && !matches!(ty, Ty::Lanes(..)) {
                    return fail(line, format!("{} has no size to measure", self.settled(&ty).show()));
                }
                let x = self.own(x);
                Expr::new(Kind::Op("abs", vec![x]), ty, line)
            }
            ("rotateLeft", [x, by]) => {
                let x = self.expr(x, want)?;
                let ty = x.ty.clone();
                let (x, by) = (self.own(x), self.value(by, &ty)?);
                Expr::new(Kind::Op("rotateLeft", vec![x, by]), ty, line)
            }
            ("panic", [why]) => {
                let why = self.expr(why, Some(&Ty::Str))?;
                let why = self.lend(why, &Ty::Str)?;
                Expr::new(Kind::Op("trap", vec![why]), Ty::Never, line)
            }
            // `replace(mut slot, with)`: what was there, and something else in its place.
            ("replace", [slot, with]) => {
                let ast::ExprKind::Mut(slot) = &slot.kind else {
                    return fail_with(line, "this function changes what it is given", "write `mut` before it");
                };
                let place = self.expr(slot, None)?;
                self.check_mutable(&place)?;
                let ty = place.ty.clone();
                let with = self.value(with, &ty)?;
                let place = self.borrow_mut(place);
                Expr::new(Kind::Op("replace", vec![place, with]), ty, line)
            }
            _ => return Ok(None),
        }))
    }

    /// Two numbers, or lanes of them, of one type.
    fn pair(&mut self, a: &ast::Expr, b: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<(Expr, Expr, Ty)> {
        let a = self.expr(a, want)?;
        let hint = if matches!(self.find(&a.ty), Ty::Var(_)) { want.cloned() } else { Some(a.ty.clone()) };
        let b = self.expr(b, hint.as_ref())?;
        let Some(ty) = self.join(&a.ty, &b.ty) else {
            return self.mismatch(&b.ty, &a.ty, line);
        };
        if !self.is_number(&ty) && !matches!(ty, Ty::Lanes(..)) {
            self.known(&ty, line)?;
            return fail(line, format!("this takes numbers, and it is given {}", self.settled(&ty).show()));
        }
        Ok((self.coerce(a, &ty)?, self.coerce(b, &ty)?, ty))
    }

    pub fn power(&mut self, a: Expr, b: Expr, line: u32) -> Res<Expr> {
        let ty = self.find(&a.ty);
        let whole = match &ty {
            Ty::Lanes(name, _) => !is_float(name),
            ty => self.is_int(ty),
        };
        if !whole {
            return Ok(Expr::new(Kind::Op("pow", vec![a, b]), ty, line));
        }
        let callee = Callee::Decl(self.program.std("powInt").into(), vec![ty.clone()]);
        Ok(Expr::new(Kind::Call(callee, vec![a, b]), ty, line))
    }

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
                return fail_with(line, "text is not a number until it is read", "write `text.parse() ?? 0`");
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

    pub fn from_bits(&mut self, to: &'static str, args: &[Arg], line: u32) -> Res<Expr> {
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

    pub fn number_constant(&mut self, owner: &str, name: &str, want: Option<&Ty>, line: u32) -> Option<Expr> {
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
                "MAX" => if small { f32::MAX.into() } else { f64::MAX },
                "MIN" => if small { f32::MIN.into() } else { f64::MIN },
                "EPSILON" => if small { f32::EPSILON.into() } else { f64::EPSILON },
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

    pub fn print(&mut self, name: &str, args: &[Arg], line: u32) -> Res<Expr> {
        let to = match name {
            "log" | "info" => "printText",
            "error" | "warn" => "printError",
            _ => return fail(line, format!("console has no `{name}`")),
        };
        let mut pieces = Vec::new();
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                pieces.push(Piece::Text(" ".into()));
            }
            pieces.push(match &arg.value.kind {
                ast::ExprKind::Str(text) => Piece::Text(text.clone()),
                _ => Piece::Value(self.expr(&arg.value, None)?),
            });
        }
        pieces.push(Piece::Text("\n".into()));
        let text = self.joined(pieces, line)?;
        let text = self.borrow(text);
        let callee = Callee::Decl(self.program.std(to).into(), Vec::new());
        Ok(Expr::new(Kind::Call(callee, vec![text]), Ty::Unit, line))
    }

    /// What only the standard library and derived functions may use.
    fn internal(&mut self, name: &str, args: &[&ast::Expr], line: u32) -> Res<Expr> {
        let path = &self.program.modules[self.f.module].path;
        if !path.starts_with("std/") {
            return fail(line, format!("`{name}` is not defined"));
        }
        let unit = |kind| Ok(Expr::new(kind, Ty::Unit, line));
        match (name, args) {
            // `__part(x, variant, field)` of a struct, a tuple or a union.
            ("__part", [of, variant, field]) => {
                let of = self.expr(of, None)?;
                let (Some(variant), Some(field)) = (self.const_int(variant), self.const_int(field)) else {
                    return fail(line, "`__part` takes numbers");
                };
                let (variant, field) = (variant as usize, field as usize);
                match self.shape(&of.ty.clone(), line)? {
                    Some(Shape::Struct(fields)) => {
                        let ty = fields[field].1.clone();
                        Ok(Expr::new(Kind::Field(of.boxed(), field), ty, line))
                    }
                    _ => self.payload(&of, variant, field, line),
                }
            }
            ("__tag", [of]) => {
                let of = self.expr(of, None)?;
                Ok(Expr::new(Kind::Tag(of.boxed()), Ty::Num("u8"), line))
            }
            // Text inside something else is shown in quotes.
            ("__show", [it, out]) => {
                let (it, out) = (self.expr(it, None)?, self.expr(out, None)?);
                let quotes = match self.shape(&it.ty.clone(), line)? {
                    Some(Shape::Enum(variants)) if matches!(self.find(&it.ty), Ty::Named(..)) => {
                        variants.iter().all(|(_, fields)| fields.is_empty())
                    }
                    _ => false,
                };
                let quote = |s: &mut Self, out: &Expr| {
                    let text = Expr::new(Kind::Str("'".into()), Ty::Str, line);
                    let kind = Kind::Op("append", vec![s.borrow_mut(out.clone()), s.borrow(text)]);
                    s.emit(Stmt::Expr(Expr::new(kind, Ty::Unit, line)));
                };
                if quotes {
                    quote(self, &out);
                }
                let ty = it.ty.clone();
                let show = Kind::Derived("show", ty.boxed(), vec![it, self.borrow_mut(out.clone())]);
                self.emit(Stmt::Expr(Expr::new(show, Ty::Unit, line)));
                if quotes {
                    quote(self, &out);
                }
                unit(Kind::Unit)
            }
            ("__hash", [it, so_far]) => {
                let it = self.expr(it, None)?;
                let so_far = self.value(so_far, &Ty::Num("u64"))?;
                let ty = it.ty.clone();
                Ok(Expr::new(Kind::Derived("hash", ty.boxed(), vec![it, so_far]), Ty::Num("u64"), line))
            }
            ("__compare", [a, b]) => {
                let (a, b) = (self.expr(a, None)?, self.expr(b, None)?);
                let ty = a.ty.clone();
                Ok(Expr::new(Kind::Derived("cmp", ty.boxed(), vec![a, b]), Ty::Num("i32"), line))
            }
            // Text and its bytes are one thing in memory.
            ("__text", [of]) => {
                let of = self.expr(of, None)?;
                let view = self.borrow(of);
                Ok(Expr::new(Kind::Op("text", vec![view]), Ty::View(Ty::Str.boxed()), line))
            }
            ("__bytes", [of]) => {
                let of = self.expr(of, None)?;
                let list = Ty::MutRef(Ty::Array(Ty::Num("u8").boxed()).boxed());
                let place = self.borrow_mut(of);
                Ok(Expr::new(Kind::Op("bytesMut", vec![place]), list, line))
            }
            // Nothing there, and nothing to drop: what a table keeps in a free slot.
            ("__zero", []) => {
                let ty = self.var(super::unify::VarKind::Any);
                Ok(Expr::new(Kind::Zero, ty, line))
            }
            _ => fail(line, format!("`{name}` is not defined")),
        }
    }
}

pub(crate) fn range(number: &str) -> (i128, i128) {
    let bits = bits(number);
    match is_signed(number) {
        true => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
        false => (0, (1 << bits) - 1),
    }
}
