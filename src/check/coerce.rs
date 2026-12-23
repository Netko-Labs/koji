//! Making what is there fit where it goes: a value in an `| null`, a number in
//! every lane, a view copied out.

use super::Checker;
use super::shapes::SOME;
use super::unify::VarKind;
use crate::ast;
use crate::diag::Res;
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    /// Runs `make` with a block of its own, and puts what it wrote there in
    /// front of the value it gave.
    pub fn enclosed(&mut self, make: impl FnOnce(&mut Self) -> Res<Expr>) -> Res<Expr> {
        self.f.blocks.push(Vec::new());
        let got = make(self);
        let block = self.f.blocks.pop().unwrap_or_default();
        let got = self.through(got?);
        if block.is_empty() {
            return Ok(got);
        }
        let got = self.look(got);
        let (ty, line) = (got.ty.clone(), got.line);
        Ok(self.through(Expr::new(Kind::Block(block, got.boxed()), ty, line)))
    }

    /// What is made for a place of type `want`: a borrow, if that is a view.
    pub fn enclosed_as(
        &mut self,
        want: &Ty,
        make: impl FnOnce(&mut Self) -> Res<Expr>,
    ) -> Res<Expr> {
        let got = self.enclosed(make)?;
        Ok(if let Ty::View(_) = self.find(want) { self.borrow(got) } else { got })
    }

    /// An owned value for a place of type `want`.
    pub fn value(&mut self, e: &ast::Expr, want: &Ty) -> Res<Expr> {
        self.enclosed_as(want, |s| {
            let got = s.expr(e, Some(want))?;
            s.coerce(got, want)
        })
    }

    /// What `const` keeps: a view of what exists, or a new value itself.
    pub fn look(&mut self, e: Expr) -> Expr {
        match e.kind {
            Kind::Temp(value) => *value,
            _ if !e.is_place() || self.is_copy(&e.ty) => self.own(e),
            _ => self.borrow(e),
        }
    }

    /// What a parameter that only looks is given.
    pub fn lend(&mut self, e: Expr, ty: &Ty) -> Res<Expr> {
        let ty = match self.find(ty) {
            Ty::View(of) => *of,
            ty => ty,
        };
        let e = if self.unify(&e.ty, &ty) { e } else { self.coerce(e, &ty)? };
        if self.is_copy(&ty) { Ok(self.own(e)) } else { Ok(self.borrow(e)) }
    }

    pub fn coerce(&mut self, e: Expr, want: &Ty) -> Res<Expr> {
        let (got, to, line) = (self.find(&e.ty), self.find(want), e.line);
        let repeat = |one: Expr, to: Ty| Ok(Expr::new(Kind::Repeat(one.boxed()), to, line));
        match (&to, &got) {
            (_, Ty::Never) => {
                let never = Expr::new(Kind::Zero, to.clone(), line);
                return Ok(Expr::new(Kind::Block(vec![Stmt::Expr(e)], never.boxed()), to, line));
            }
            (Ty::View(of), _) => {
                let e = if self.unify(&got, of) { e } else { self.coerce(e, of)? };
                return Ok(self.borrow(e));
            }
            (Ty::Option(inner), Ty::Option(have)) => {
                if let (Ty::View(_), false) =
                    (self.find(have), matches!(self.find(inner), Ty::View(_)))
                {
                    return self.cloned_option(e, inner, &to);
                }
            }
            (Ty::Option(inner), got) if !self.is_open(got) => {
                let some = self.coerce(e, inner)?;
                return Ok(Expr::new(Kind::Variant(SOME, vec![some]), to, line));
            }
            (Ty::Lanes(name, _), got) if self.is_number(got) => {
                let one = self.coerce(e, &Ty::Num(name))?;
                return repeat(one, to);
            }
            (Ty::Mask(_), Ty::Bool) => return repeat(self.own(e), to),
            (Ty::Soa(row, Some(_)), got) if **row == *got => return self.every_row(e, &to),
            (Ty::Num(_), Ty::Lane(_)) => {
                let lane = Expr::new(Kind::Convert(self.own(e).boxed()), Ty::Num("usize"), line);
                return self.coerce(lane, &to);
            }
            (Ty::Fixed(of, _), got) if !matches!(got, Ty::Fixed(..)) => {
                let one = self.coerce(e, of)?;
                return repeat(one, to);
            }
            _ => {}
        }
        if self.unify(&got, &to) {
            return Ok(self.own(e));
        }
        self.mismatch(&got, &to, line)
    }

    /// Nothing at all is known of it yet.
    pub fn is_open(&self, ty: &Ty) -> bool {
        matches!(self.find(ty), Ty::Var(id) if self.vars[id].kind == VarKind::Any)
    }

    fn cloned_option(&mut self, e: Expr, inner: &Ty, to: &Ty) -> Res<Expr> {
        let line = e.line;
        let held = self.hold(e);
        let seen = self.payload(&held, SOME, 0, line)?;
        let copy = self.coerce(seen, inner)?;
        let some = Expr::new(Kind::Variant(SOME, vec![copy]), to.clone(), line);
        let none = Expr::new(Kind::Zero, to.clone(), line);
        let test = self.holds(&held, SOME, line);
        Ok(Expr::new(Kind::If(test.boxed(), some.boxed(), none.boxed()), to.clone(), line))
    }

    /// Whether a place holds this variant.
    pub fn holds(&self, place: &Expr, variant: usize, line: u32) -> Expr {
        let tag = Expr::new(Kind::Tag(place.clone().boxed()), Ty::Num("u8"), line);
        let want = Expr::new(Kind::Int(variant as i128), Ty::Num("u8"), line);
        Expr::new(Kind::Binary("==", tag.boxed(), want.boxed()), Ty::Bool, line)
    }

    /// A field of a variant already checked to be there.
    pub fn payload(&mut self, place: &Expr, variant: usize, field: usize, line: u32) -> Res<Expr> {
        let ty = match self.find(&place.ty) {
            Ty::Option(of) => *of,
            Ty::Result(of, err) => {
                if variant == super::shapes::OK {
                    *of
                } else {
                    *err
                }
            }
            ty => match self.shape(&ty, line)? {
                Some(super::Shape::Enum(variants)) => variants[variant].1[field].1.clone(),
                _ => return self.mismatch(&ty, &Ty::Never, line),
            },
        };
        let kind = Kind::Payload(place.clone().boxed(), variant, field);
        Ok(self.through(Expr::new(kind, ty, line)))
    }

    /// The type two sides of a choice have in common, if they do.
    pub fn join(&mut self, a: &Ty, b: &Ty) -> Option<Ty> {
        let (a, b) = (self.find(a), self.find(b));
        match (&a, &b) {
            (Ty::Never, _) => return Some(b),
            (_, Ty::Never) => return Some(a),
            (Ty::Option(x), Ty::Option(y)) => {
                // Views and values meet as values.
                let bare = |t: Ty| match t {
                    Ty::View(of) => *of,
                    t => t,
                };
                let (x, y) = (self.find(x), self.find(y));
                let both = matches!((&x, &y), (Ty::View(_), Ty::View(_)));
                let (inner, other) = if both { (x, y) } else { (bare(x), bare(y)) };
                return self.unify(&inner, &other).then(|| Ty::Option(inner.boxed()));
            }
            (Ty::Option(x), y) | (y, Ty::Option(x)) if !self.is_open(y) => {
                let inner = match self.find(x) {
                    Ty::View(of) => *of,
                    x => x,
                };
                return self.unify(&inner, y).then(|| Ty::Option(inner.boxed()));
            }
            (Ty::Lanes(name, _), y) if self.is_number(y) => {
                return self.unify(y, &Ty::Num(name)).then_some(a);
            }
            (x, Ty::Lanes(name, _)) if self.is_number(x) => {
                return self.unify(x, &Ty::Num(name)).then_some(b);
            }
            (Ty::Mask(_), Ty::Bool) => return Some(a),
            (Ty::Bool, Ty::Mask(_)) => return Some(b),
            (Ty::Lane(_), _) => return self.join(&Ty::Num("usize"), &b),
            (_, Ty::Lane(_)) => return self.join(&a, &Ty::Num("usize")),
            _ => {}
        }
        self.unify(&a, &b).then_some(a)
    }
}
