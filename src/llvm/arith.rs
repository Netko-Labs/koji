//! Arithmetic. A sum that does not fit ends the program instead of coming out
//! wrong; lanes wrap, and so do the functions named for it.

use super::Gen;
use crate::hir::Expr;
use crate::types::{Ty, bits};

impl Gen<'_> {
    pub fn unary(&mut self, op: &str, of: &Expr, line: u32) -> String {
        let value = self.imm(of);
        let ty = self.imm_ty(&of.ty);
        match op {
            "!" => {
                let ones = if let Ty::Mask(_) = of.ty { "splat (i1 true)" } else { "true" };
                self.let_(format!("xor {ty} {value}, {ones}"))
            }
            _ if Self::is_float(&of.ty) => self.let_(format!("fneg {ty} {value}")),
            _ => {
                let zero = self.nothing(&of.ty);
                self.binary("-", &zero, &value, &of.ty, line)
            }
        }
    }

    pub fn binary(&mut self, op: &str, a: &str, b: &str, of: &Ty, line: u32) -> String {
        let ty = self.imm_ty(of);
        if let Some(test) = compare(op, of) {
            return self.let_(format!("{test} {ty} {a}, {b}"));
        }
        if Self::is_float(of) {
            let op = match op.trim_start_matches("raw") {
                "+" => "fadd",
                "-" => "fsub",
                "*" => "fmul",
                "/" => "fdiv",
                _ => "frem",
            };
            return self.let_(format!("{op} {ty} {a}, {b}"));
        }
        let checked = matches!(of, Ty::Num(_));
        let plain = match op {
            "raw+" => "add",
            "raw-" => "sub",
            "raw*" => "mul",
            "&" => "and",
            "|" => "or",
            "^" => "xor",
            "+" if !checked => "add",
            "-" if !checked => "sub",
            "*" if !checked => "mul",
            "+" | "-" | "*" => return self.fitting(op, a, b, of, line),
            "/" | "%" => return self.divide(op, a, b, of, line),
            "<<" | ">>" => return self.shift(op, a, b, of, line),
            op => unreachable!("`{op}` is not known"),
        };
        self.let_(format!("{plain} {ty} {a}, {b}"))
    }

    fn fitting(&mut self, op: &str, a: &str, b: &str, of: &Ty, line: u32) -> String {
        let ty = self.imm_ty(of);
        let (name, what) = match op {
            "+" => ("add", "sum"),
            "-" => ("sub", "difference"),
            _ => ("mul", "product"),
        };
        let sign = if Self::is_signed(of) { 's' } else { 'u' };
        let both = self.let_(format!(
            "call {{ {ty}, i1 }} @llvm.{sign}{name}.with.overflow.{ty}({ty} {a}, {ty} {b})"
        ));
        let value = self.let_(format!("extractvalue {{ {ty}, i1 }} {both}, 0"));
        let over = self.let_(format!("extractvalue {{ {ty}, i1 }} {both}, 1"));
        let fits = self.let_(format!("xor i1 {over}, true"));
        self.or_trap(&fits, |g| g.trap(&format!("the {what} does not fit in {}", of.show()), line));
        value
    }

    fn divide(&mut self, op: &str, a: &str, b: &str, of: &Ty, line: u32) -> String {
        let ty = self.imm_ty(of);
        let signed = Self::is_signed(of);
        let known = b.parse::<i128>().ok().filter(|b| *b != 0);
        if let Ty::Lanes(..) = of {
            // No lane may be divided by 0, and only one that is would show.
            let zero = self.let_(format!("icmp eq {ty} {b}, zeroinitializer"));
            let some = self.any_lane(&zero, of);
            let fits = self.let_(format!("xor i1 {some}, true"));
            self.or_trap(&fits, |g| g.trap("a lane is divided by 0", line));
        } else if known.is_none() {
            let fits = self.let_(format!("icmp ne {ty} {b}, 0"));
            self.or_trap(&fits, |g| g.trap("this is divided by 0", line));
            if signed && let Ty::Num(name) = of {
                let least = -(1i128 << (bits(name) - 1));
                let x = self.let_(format!("icmp ne {ty} {a}, {least}"));
                let y = self.let_(format!("icmp ne {ty} {b}, -1"));
                let fits = self.let_(format!("or i1 {x}, {y}"));
                self.or_trap(&fits, |g| {
                    g.trap(&format!("the quotient does not fit in {name}"), line)
                });
            }
        } else if known == Some(-1) {
            return if op == "/" { self.fitting("-", "0", a, of, line) } else { "0".into() };
        }
        let op = match (op, signed) {
            ("/", true) => "sdiv",
            ("/", false) => "udiv",
            (_, true) => "srem",
            (_, false) => "urem",
        };
        self.let_(format!("{op} {ty} {a}, {b}"))
    }

    fn shift(&mut self, op: &str, a: &str, b: &str, of: &Ty, line: u32) -> String {
        let ty = self.imm_ty(of);
        let (Ty::Num(name) | Ty::Lanes(name, _)) = of else { unreachable!("only numbers shift") };
        let width = bits(name);
        let b = if let Ty::Lanes(..) = of {
            // As the machine does: only the low bits of the amount count.
            self.let_(format!("and {ty} {b}, splat (i{width} {})", width - 1))
        } else {
            if !b.parse::<u32>().is_ok_and(|b| b < width) {
                let fits = self.let_(format!("icmp ult {ty} {b}, {width}"));
                self.or_trap(&fits, |g| {
                    g.trap(&format!("{name} has only {width} bits to shift by"), line)
                });
            }
            b.to_string()
        };
        let op = match (op, Self::is_signed(of)) {
            ("<<", _) => "shl",
            (_, true) => "ashr",
            _ => "lshr",
        };
        self.let_(format!("{op} {ty} {a}, {b}"))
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

fn compare(op: &str, of: &Ty) -> Option<String> {
    let at = ["==", "!=", "<", "<=", ">", ">="].iter().position(|o| *o == op)?;
    if Gen::is_float(of) {
        return Some(format!("fcmp {}", ["oeq", "une", "olt", "ole", "ogt", "oge"][at]));
    }
    let test = ["eq", "ne", "lt", "le", "gt", "ge"][at];
    let sign = match at {
        0 | 1 => "",
        _ if Gen::is_signed(of) => "s",
        _ => "u",
    };
    Some(format!("icmp {sign}{test}"))
}

/// How an intrinsic's name spells a type: `f32`, `v8i32`.
pub(crate) fn suffix(ty: &Ty) -> String {
    let number = |name: &str| {
        if name.starts_with('f') { name.to_string() } else { format!("i{}", bits(name)) }
    };
    match ty {
        Ty::Num(name) => number(name),
        Ty::Lanes(name, n) => format!("v{}{}", n.get(), number(name)),
        Ty::Mask(n) => format!("v{}i1", n.get()),
        Ty::Bool => "i1".into(),
        _ => "i64".into(),
    }
}
