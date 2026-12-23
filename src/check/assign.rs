//! `const`, `let`, and changing what is there.

use super::{Binding, Checker};
use crate::ast::{self, ExprKind, Pattern};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    pub fn declare_let(
        &mut self,
        pattern: &Pattern,
        ty: Option<&Ty>,
        value: &ast::Expr,
        mutable: bool,
        line: u32,
    ) -> Res<()> {
        let want = ty.map(|ty| self.resolve(ty, line)).transpose()?;
        if let ExprKind::Mut(inner) = &value.kind {
            let Pattern::Name(name) = pattern else {
                return fail(line, "`mut` gives one thing to change, so it takes one name");
            };
            let place = self.expr(inner, want.as_ref())?;
            self.check_mutable(&place)?;
            let value = self.borrow_mut(place);
            self.keep(name, value, false, line);
            return Ok(());
        }
        // A whole-number constant has no size until something needs one.
        if let (Pattern::Name(name), None, false) = (pattern, ty, mutable)
            && let Some(n) = self.const_int(value)
        {
            let digits = ast::Expr { kind: ExprKind::Int(n.unsigned_abs().to_string()), line };
            let kind = if n < 0 { ExprKind::Neg(Box::new(digits)) } else { digits.kind };
            self.bind_name(name, Binding::Literal(ast::Expr { kind, line }));
            return Ok(());
        }
        // `[a, b] = [x, y]` needs no array.
        let got = match (&value.kind, pattern, &want) {
            (ExprKind::Array(items), Pattern::Tuple(_), None) => {
                self.enclosed(|s| s.tuple(items, line))?
            }
            _ => self.expr(value, want.as_ref())?,
        };
        let got = match &want {
            Some(want) if !(got.is_place() && self.unify(&got.ty, want)) => {
                self.enclosed(|s| s.coerce(got, want))?
            }
            _ => got,
        };
        if got.ty == Ty::Unit {
            return fail(line, "this gives nothing to keep");
        }
        self.bind_pattern(pattern, got, mutable, line)
    }

    pub fn assign(
        &mut self,
        target: &ast::Expr,
        op: &str,
        value: &ast::Expr,
        line: u32,
    ) -> Res<()> {
        if let ExprKind::Name(name) = &target.kind {
            match self.find_name(name).cloned() {
                Some(Binding::Literal(_)) => {
                    return fail_with(
                        line,
                        format!("`{name}` is a const, and this changes it"),
                        "declare it with `let` to change it",
                    );
                }
                Some(Binding::Narrowed(..)) if op == "=" => {
                    let place = self.expr(target, None)?;
                    let inner = place.ty.clone();
                    let value = self.expr(value, Some(&inner))?;
                    self.widen(name);
                    let place = self.expr(target, None)?;
                    let ty = place.ty.clone();
                    let value = self.enclosed(|s| s.coerce(value, &ty))?;
                    self.check_mutable(&Expr { line, ..place.clone() })?;
                    self.emit(Stmt::Assign(place, value));
                    return Ok(());
                }
                _ => {}
            }
        }
        // A row of columns is not one place.
        if let ExprKind::Index(on, at) = &target.kind {
            let ty = self.peek(on)?;
            if let Ty::Soa(row, _) = ty {
                if op != "=" {
                    return fail(line, "change a row's fields one at a time");
                }
                let value = self.value(value, &row)?;
                return self.assign_row(on, at, value, line);
            }
        }
        let place = self.expr(target, None)?;
        self.check_mutable(&Expr { line, ..place.clone() })?;
        if op == "=" {
            let ty = place.ty.clone();
            let value = self.value(value, &ty)?;
            self.emit(Stmt::Assign(place, value));
            return Ok(());
        }
        let ty = place.ty.clone();
        let hint = if self.find(&ty) == Ty::Str { None } else { Some(&ty) };
        let value = self.expr(value, hint)?;
        if self.find(&ty) == Ty::Str && op == "+=" {
            let out = self.hold_mut(place);
            let local = self.local("", Ty::MutRef(Ty::Str.boxed()), false, line);
            let out = self.borrow_mut(out);
            // What is added may read the text it is added to.
            let value = if value.is_place() { self.own(value) } else { value };
            let value = self.hold(value);
            self.emit(Stmt::Let(local, out));
            return self.write_to(local, value, line);
        }
        // The value first: it may use what is about to change.
        let value = self.own(value);
        let value = if simple(&value) { value } else { self.hold(value) };
        let place = if repeats(&place) { place } else { self.hold_mut(place) };
        let new = self.combined(op, &place, value, line)?;
        self.emit(Stmt::Assign(place, new));
        Ok(())
    }
}

/// Whether working this out changes nothing.
fn simple(e: &Expr) -> bool {
    matches!(e.kind, Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Str(_))
        || matches!(&e.kind, Kind::Copy(of) if super::places::steady(of))
}

/// Whether finding this place twice finds the same one.
fn repeats(e: &Expr) -> bool {
    match &e.kind {
        Kind::Index(of, at, _) => {
            repeats(of) && (simple(at) || matches!(&at.kind, Kind::Convert(at) if simple(at)))
        }
        Kind::Field(of, _) | Kind::Payload(of, ..) | Kind::Deref(of) => repeats(of),
        _ => super::places::steady(e),
    }
}
