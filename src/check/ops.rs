//! Operators, on numbers, text, lanes and everything that can be compared.

use super::Checker;
use super::literals::Piece;
use super::shapes::SOME;
use crate::ast;
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind};
use crate::types::{Ty, is_float};

pub(crate) const COMPARES: &[&str] = &["==", "!=", "<", "<=", ">", ">="];

impl Checker<'_> {
    pub fn not(&mut self, of: &ast::Expr, line: u32) -> Res<Expr> {
        let got = self.expr(of, Some(&Ty::Bool))?;
        let ty = self.find(&got.ty);
        let got = match ty {
            Ty::Bool | Ty::Mask(_) => self.own(got),
            _ => self.test(of)?,
        };
        let ty = got.ty.clone();
        Ok(Expr::new(Kind::Unary("!", got.boxed()), ty, line))
    }

    pub fn neg(&mut self, of: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let got = self.expr(of, want)?;
        let ty = self.find(&got.ty);
        let got = self.own(got);
        match (&got.kind, &ty) {
            (Kind::Int(n), _) => return Ok(Expr::new(Kind::Int(-n), ty, line)),
            (Kind::Float(n), _) => return Ok(Expr::new(Kind::Float(-n), ty, line)),
            (_, Ty::Num(name)) if name.starts_with('u') => {
                return fail(line, format!("{name} has no numbers below 0"));
            }
            (_, Ty::Lanes(..)) => {}
            _ if self.is_number(&ty) => {}
            _ => return fail(line, format!("{} has no `-`", ty.show())),
        }
        Ok(Expr::new(Kind::Unary("-", got.boxed()), ty, line))
    }

    pub fn logic(
        &mut self,
        op: &'static str,
        a: &ast::Expr,
        b: &ast::Expr,
        line: u32,
    ) -> Res<Expr> {
        let facts = self.facts(a);
        let left = self.expr(a, Some(&Ty::Bool))?;
        if let ty @ Ty::Mask(_) = self.find(&left.ty) {
            let left = self.own(left);
            let right = self.expr(b, Some(&ty))?;
            let right = self.coerce(right, &ty)?;
            let op = if op == "&&" { "&" } else { "|" };
            return Ok(Expr::new(Kind::Binary(op, left.boxed(), right.boxed()), ty, line));
        }
        let left = if self.find(&left.ty) == Ty::Bool { self.own(left) } else { self.test(a)? };
        self.f.scopes.push(Default::default());
        self.assume(if op == "&&" { &facts.0 } else { &facts.1 })?;
        let right = self.test(b);
        self.f.scopes.pop();
        Ok(both(op, left, right?, line))
    }

    pub fn binary(
        &mut self,
        op: &'static str,
        a: &ast::Expr,
        b: &ast::Expr,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let compares = COMPARES.contains(&op);
        let hint = if compares { None } else { want };
        let mut left = self.expr(a, hint)?;
        // A literal takes its type from the other side, whichever that is.
        let open =
            matches!(self.find(&left.ty), Ty::Var(_)) || matches!(a.kind, ast::ExprKind::Null);
        let ty = left.ty.clone();
        let right = self.expr(b, if open { hint } else { Some(&ty) })?;
        if open && matches!(a.kind, ast::ExprKind::Str(_)) {
            left = self.expr(a, Some(&right.ty.clone()))?;
        }
        if matches!(a.kind, ast::ExprKind::Str(_)) && matches!(self.find(&right.ty), Ty::Named(..))
        {
            left = self.expr(a, Some(&right.ty.clone()))?;
        }
        if compares {
            return self.compare(op, left, right, line);
        }
        self.arithmetic(op, left, right, line)
    }

    pub fn arithmetic(&mut self, op: &'static str, a: Expr, b: Expr, line: u32) -> Res<Expr> {
        let (x, y) = (self.find(&a.ty), self.find(&b.ty));
        if op == "+" && (x == Ty::Str || y == Ty::Str) {
            return self.joined(vec![Piece::Value(a), Piece::Value(b)], line);
        }
        if let (Ty::Mask(_), "&" | "|" | "^") = (&x, op) {
            let b = self.coerce(b, &x)?;
            let a = self.own(a);
            return Ok(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), x, line));
        }
        let of_number =
            |s: &Self, ty: &Ty| s.is_number(ty) || matches!(ty, Ty::Lanes(..) | Ty::Lane(_));
        for ty in [&x, &y] {
            if !of_number(self, ty) {
                self.known(ty, line)?;
                return fail(line, format!("{} has no `{op}`", self.settled(ty).show()));
            }
        }
        if matches!(op, "<<" | ">>") && !matches!(x, Ty::Lanes(..)) {
            return self.shift(op, a, b, line);
        }
        let Some(ty) = self.join(&x, &y) else {
            return self.mismatch(&y, &x, line);
        };
        let of = match &ty {
            Ty::Lanes(name, _) => Ty::Num(name),
            ty => self.find(ty),
        };
        if let (Ty::Num(name), "&" | "|" | "^" | "<<" | ">>") = (&of, op)
            && is_float(name)
        {
            return fail(line, format!("{name} has no `{op}`"));
        }
        let (a, b) = (self.coerce(a, &ty)?, self.coerce(b, &ty)?);
        if op == "**" {
            return self.power(a, b, line);
        }
        Ok(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), ty, line))
    }

    fn shift(&mut self, op: &'static str, a: Expr, b: Expr, line: u32) -> Res<Expr> {
        for ty in [&a.ty, &b.ty] {
            if !self.is_int(ty) {
                return fail(line, format!("{} has no `{op}`", self.settled(ty).show()));
            }
        }
        let ty = self.find(&a.ty);
        let (a, b) = (self.own(a), self.own(b));
        let b = match self.find(&b.ty) {
            Ty::Var(_) => {
                self.unify(&b.ty, &ty);
                b
            }
            from if from == ty => b,
            _ => Expr::new(Kind::Convert(b.boxed()), ty.clone(), line),
        };
        Ok(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), ty, line))
    }

    pub fn compare(&mut self, op: &'static str, a: Expr, b: Expr, line: u32) -> Res<Expr> {
        let (x, y) = (self.find(&a.ty), self.find(&b.ty));
        // `x == null` asks one byte.
        for (null, other) in [(&a, &b), (&b, &a)] {
            if matches!(null.kind, Kind::Zero) && matches!(op, "==" | "!=") {
                let Ty::Option(_) = self.find(&other.ty) else {
                    let shown = self.settled(&other.ty).show();
                    return fail(line, format!("this is {shown}, and never null"));
                };
                let place = self.place(other.clone());
                let some = self.holds(&place, SOME, line);
                return Ok(match op {
                    "!=" => some,
                    _ => Expr::new(Kind::Unary("!", some.boxed()), Ty::Bool, line),
                });
            }
        }
        let Some(ty) = self.join(&x, &y) else {
            return self.mismatch(&y, &x, line);
        };
        if let Ty::Lanes(_, n) = &ty {
            let mask = Ty::Mask(n.clone());
            let (a, b) = (self.coerce(a, &ty)?, self.coerce(b, &ty)?);
            return Ok(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), mask, line));
        }
        if self.is_number(&ty) || ty == Ty::Bool {
            let (a, b) = (self.coerce(a, &ty)?, self.coerce(b, &ty)?);
            return Ok(Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), Ty::Bool, line));
        }
        let fit =
            |s: &mut Self, e: Expr| if s.unify(&e.ty, &ty) { Ok(e) } else { s.coerce(e, &ty) };
        let (a, b) = (fit(self, a)?, fit(self, b)?);
        if let "==" | "!=" = op {
            let same = Expr::new(Kind::Derived("eq", ty.boxed(), vec![a, b]), Ty::Bool, line);
            return Ok(if op == "==" {
                same
            } else {
                Expr::new(Kind::Unary("!", same.boxed()), Ty::Bool, line)
            });
        }
        let order = Expr::new(Kind::Derived("cmp", ty.boxed(), vec![a, b]), Ty::Num("i32"), line);
        let zero = Expr::new(Kind::Int(0), Ty::Num("i32"), line);
        Ok(Expr::new(Kind::Binary(op, order.boxed(), zero.boxed()), Ty::Bool, line))
    }

    /// `0 <= i < n`: what is in the middle is worked out once, and what comes
    /// after a `false` not at all.
    pub fn chain(
        &mut self,
        left: Expr,
        rest: &[(&'static str, ast::Expr)],
        line: u32,
    ) -> Res<Expr> {
        let Some(((op, right), rest)) = rest.split_first() else {
            return fail(line, "a comparison needs two sides");
        };
        let hint = left.ty.clone();
        let open = matches!(self.find(&hint), Ty::Var(_));
        let right = self.expr(right, if open { None } else { Some(&hint) })?;
        let right = self.hold(right);
        let test = self.compare(op, left, right.clone(), line)?;
        if rest.is_empty() {
            return Ok(test);
        }
        let more = self.enclosed(|s| s.chain(right, rest, line))?;
        let ty = self.find(&test.ty);
        if let Ty::Mask(_) = ty {
            return Ok(Expr::new(Kind::Binary("&", test.boxed(), more.boxed()), ty, line));
        }
        Ok(both("&&", test, more, line))
    }

    pub fn contained(&mut self, it: &ast::Expr, of: &ast::Expr, line: u32) -> Res<Expr> {
        if let ast::ExprKind::Range(from, to, inclusive) = &of.kind {
            let it = self.expr(it, None)?;
            let it = self.hold(it);
            let hint = Some(it.ty.clone()).filter(|ty| !matches!(self.find(ty), Ty::Var(_)));
            let from = self.expr(from, hint.as_ref())?;
            let to = self.expr(to, hint.as_ref())?;
            let above = self.compare(">=", it.clone(), from, line)?;
            let below = self.compare(if *inclusive { "<=" } else { "<" }, it, to, line)?;
            return Ok(both("&&", above, below, line));
        }
        let of = self.expr(of, None)?;
        let name = match self.known(&of.ty, line)? {
            Ty::Named(..) => "has",
            _ => "includes",
        };
        let args = [ast::Arg { name: None, value: it.clone() }];
        self.method(of, name, &args, None, line)
    }

    /// `x += y`, on a target already found.
    pub fn combined(&mut self, op: &str, target: &Expr, value: Expr, line: u32) -> Res<Expr> {
        const OPS: &[&str] = &["+", "-", "*", "/", "%", "|", "&", "^", "<<", ">>"];
        let Some(op) = OPS.iter().find(|o| op.strip_suffix('=') == Some(o)) else {
            return fail_with(line, format!("`{op}` is not known"), "write `x = x + 1`");
        };
        let ty = target.ty.clone();
        let result = self.arithmetic(op, target.clone(), value, line)?;
        self.coerce(result, &ty)
    }
}

pub(crate) fn both(op: &str, a: Expr, b: Expr, line: u32) -> Expr {
    let known = |value| Expr::new(Kind::Bool(value), Ty::Bool, line).boxed();
    let kind = match op {
        "&&" => Kind::If(a.boxed(), b.boxed(), known(false)),
        _ => Kind::If(a.boxed(), known(true), b.boxed()),
    };
    Expr::new(kind, Ty::Bool, line)
}
