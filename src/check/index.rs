//! `xs[i]`, whatever `xs` is.

use super::Checker;
use super::places::steady;
use super::shapes::fixed_len;
use crate::ast::{self, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind};
use crate::types::{Size, Ty};

impl Checker<'_> {
    /// `xs[i]`, and `xs[-1]` for the last.
    pub fn index(&mut self, on: &ast::Expr, at: &ast::Expr, line: u32) -> Res<Expr> {
        let of = self.expr(on, None)?;
        let ty = self.known(&of.ty, line)?;
        let element = match &ty {
            Ty::Array(of) | Ty::Fixed(of, _) => (**of).clone(),
            Ty::Lanes(name, _) => Ty::Num(name),
            Ty::Mask(_) => Ty::Bool,
            Ty::Soa(row, _) => (**row).clone(),
            Ty::Tuple(all) => {
                let Some(i) = self
                    .const_int(at)
                    .and_then(|i| usize::try_from(i).ok())
                    .filter(|i| *i < all.len())
                else {
                    return fail(
                        line,
                        format!("{} is indexed by a number below {}", ty.show(), all.len()),
                    );
                };
                let place = self.place(of);
                return Ok(self.through(Expr::new(
                    Kind::Field(place.boxed(), i),
                    all[i].clone(),
                    line,
                )));
            }
            Ty::Str => {
                return fail_with(
                    line,
                    "a string has no letters by number: they differ in length",
                    "write `text.bytes()[i]`, or `for (const c of text)`",
                );
            }
            other => {
                let help = "a Map answers `.get(key)`";
                return fail_with(line, format!("{} has nothing to index", other.show()), help);
            }
        };
        let place = self.place(of);
        let place = if steady(&place) { place } else { self.hold(place) };
        let (at, check) = self.position(&place, at, line)?;
        if let Ty::Soa(..) = ty {
            return self.row(place, at, check, line);
        }
        let item = Expr::new(Kind::Index(place.boxed(), at.boxed(), check), element, line);
        Ok(self.through(item))
    }

    /// An index as a `usize`, and whether it has yet to be checked.
    pub fn position(&mut self, of: &Expr, at: &ast::Expr, line: u32) -> Res<(Expr, bool)> {
        let usize = Ty::Num("usize");
        let fixed = fixed_len(&self.find(&of.ty));
        if let ExprKind::Neg(back) = &at.kind
            && let Some(n) = self.const_int(back)
        {
            let length = match fixed {
                Some(n) => Expr::new(Kind::Int(n as i128), usize.clone(), line),
                None => self.length(of.clone(), line),
            };
            let back = Expr::new(Kind::Int(n), usize.clone(), line);
            let kind = Kind::Binary("raw-", length.boxed(), back.boxed());
            return Ok((Expr::new(kind, usize, line), true));
        }
        let at = self.expr(at, Some(&usize))?;
        let ty = self.find(&at.ty);
        if let Ty::Lane(Size::Is(n)) = ty {
            let known = fixed.is_some_and(|len| n <= len);
            let at = self.own(at);
            return Ok((Expr::new(Kind::Convert(at.boxed()), usize, line), !known));
        }
        if !self.is_int(&ty) {
            return fail(line, format!("an index is a whole number, and this is {}", ty.show()));
        }
        let at = self.own(at);
        if let Ty::Var(_) = ty {
            self.unify(&ty, &usize);
            return Ok((at, true));
        }
        let at = if ty == usize { at } else { Expr::new(Kind::Convert(at.boxed()), usize, line) };
        Ok((at, true))
    }
}
