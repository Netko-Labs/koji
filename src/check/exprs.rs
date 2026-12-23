//! Expressions: each comes out as a place or a value, never a bare borrow.

use super::shapes::{ERR, OK, SOME};
use super::{Checker, Goal};
use crate::ast::{self, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    pub fn expr(&mut self, e: &ast::Expr, want: Option<&Ty>) -> Res<Expr> {
        self.enclosed(|s| s.raw(e, want))
    }

    fn raw(&mut self, e: &ast::Expr, want: Option<&Ty>) -> Res<Expr> {
        let line = e.line;
        match &e.kind {
            ExprKind::Int(text) => self.int_literal(text, want, line),
            ExprKind::Float(text) => self.float_literal(text, want, line),
            ExprKind::Str(text) => self.str_literal(text, want, line),
            ExprKind::Template(parts) => self.template(parts, line),
            ExprKind::Bool(value) => Ok(Expr::new(Kind::Bool(*value), Ty::Bool, line)),
            ExprKind::Null => Ok(self.null(want, line)),
            ExprKind::Name(name) => self.name(name, want, line),
            ExprKind::This => match self.find_name("this") {
                Some(_) => self.name("this", want, line),
                None => fail(line, "there is no `this` here"),
            },
            ExprKind::Array(items) => self.array(items, want, line),
            ExprKind::Comp { .. } => self.collect(e, want, line),
            ExprKind::Object { fields, rest } => self.object(fields, rest.as_deref(), want, line),
            ExprKind::Field(on, name) => self.field(on, name, want, line),
            ExprKind::OptField(on, name) => self.opt(on, line, |s, it| s.field_of(it, name, line)),
            ExprKind::Index(on, at) => self.index(on, at, line),
            ExprKind::Slice(on, from, to) => self.slice(on, from.as_deref(), to.as_deref(), line),
            ExprKind::Call(callee, args) => self.call(e, callee, args, want, line),
            ExprKind::New(ty) => self.new_object(ty, want, line),
            ExprKind::Not(of) => self.not(of, line),
            ExprKind::Neg(of) => self.neg(of, want, line),
            ExprKind::Binary("??", a, b) => self.or_else(a, b, want, line),
            ExprKind::Binary(op @ ("&&" | "||"), a, b) => self.logic(op, a, b, line),
            ExprKind::Binary(op, a, b) => self.binary(op, a, b, want, line),
            ExprKind::Chain(first, rest) => {
                let first = self.expr(first, None)?;
                let first = self.hold(first);
                self.chain(first, rest, line)
            }
            ExprKind::In(it, of) => self.contained(it, of, line),
            ExprKind::Ternary(cond, a, b) => self.ternary(cond, a, b, want, line),
            ExprKind::Range(..) => {
                fail(line, "a range goes in a loop, a comprehension, a `match` or after `in`")
            }
            ExprKind::Arrow(..) => fail(line, "a function goes only where a call asks for one"),
            ExprKind::Match(of, arms) => self.match_expr(of, arms, want, true, line),
            ExprKind::Mut(_) => fail_with(
                line,
                "`mut` says that what is called may change this",
                "write it before an argument, or after `const x =`",
            ),
            ExprKind::Move(of) => {
                let place = self.expr(of, want)?;
                Ok(self.moved(place))
            }
            ExprKind::Try(of) => self.try_expr(of, want, line),
            ExprKind::Unwrap(of) => self.unwrap(of, want, line),
            ExprKind::Element(_) => fail_with(
                line,
                "an element is shown where it stands, and this is not between tags",
                "return it from a function that gives an `Element`, of 'std/ui'",
            ),
        }
    }

    pub fn test(&mut self, e: &ast::Expr) -> Res<Expr> {
        let got = self.expr(e, Some(&Ty::Bool))?;
        let help = match self.find(&got.ty) {
            Ty::Bool => return Ok(self.own(got)),
            ty @ Ty::Mask(_) => return self.mismatch(&ty, &Ty::Bool, e.line),
            Ty::Option(_) => "compare it: `x != null`",
            Ty::Str | Ty::Array(_) => "compare it: `x.length > 0`",
            _ => "compare it: `x != 0`",
        };
        let shown = self.settled(&got.ty).show();
        fail_with(e.line, format!("a condition is a bool, and this is {shown}"), help)
    }

    fn ternary(
        &mut self,
        cond: &ast::Expr,
        a: &ast::Expr,
        b: &ast::Expr,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let facts = self.facts(cond);
        let test = self.expr(cond, Some(&Ty::Bool))?;
        if let Ty::Mask(n) = self.find(&test.ty) {
            return self.pick(test, n, a, b, want, line);
        }
        let test = if self.find(&test.ty) == Ty::Bool { self.own(test) } else { self.test(cond)? };
        let side = |s: &mut Self, e: &ast::Expr, facts: &[String], want: Option<&Ty>| {
            s.f.scopes.push(Default::default());
            s.assume(facts)?;
            let got = s.expr(e, want);
            s.f.scopes.pop();
            got
        };
        let x = side(self, a, &facts.0, want)?;
        let hint = want.cloned().unwrap_or_else(|| x.ty.clone());
        let y = side(self, b, &facts.1, Some(&hint))?;
        let ty = match want {
            Some(want) if !self.is_open(want) => self.find(want),
            _ => match self.join(&x.ty, &y.ty) {
                Some(ty) => ty,
                None => return self.mismatch(&y.ty, &x.ty, line),
            },
        };
        let looks = x.is_place() && y.is_place() && !self.is_copy(&ty);
        let (x, y) = if looks && self.unify(&x.ty, &ty) && self.unify(&y.ty, &ty) {
            (self.look(x), self.look(y))
        } else {
            let x = self.enclosed_as(&ty, |s| s.coerce(x, &ty))?;
            (x, self.enclosed_as(&ty, |s| s.coerce(y, &ty))?)
        };
        let ty = x.ty.clone();
        Ok(Expr::new(Kind::If(test.boxed(), x.boxed(), y.boxed()), ty, line))
    }

    /// `a ?? b`, where `a` may be null or have failed.
    fn or_else(&mut self, a: &ast::Expr, b: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let hint = want.map(|w| Ty::Option(self.bare(w).boxed()));
        let held = self.expr(a, hint.as_ref())?;
        let ty = self.known(&held.ty, line)?;
        let good = match ty {
            Ty::Option(_) => SOME,
            Ty::Result(..) => OK,
            ty => {
                return fail(
                    line,
                    format!("this is {}, and never null: `??` does nothing", ty.show()),
                );
            }
        };
        let owned = !held.is_place() || matches!(held.kind, Kind::Temp(_));
        let held = self.hold(held);
        let test = self.holds(&held, good, line);
        let there = self.payload(&held, good, 0, line)?;
        let inner = there.ty.clone();
        let other = self.expr(b, Some(&inner))?;
        let Some(ty) = self.join(&inner, &other.ty) else {
            return self.mismatch(&other.ty, &inner, b.line);
        };
        // A view can only be looked at, and so can what stands in for it.
        let seen = matches!(there.kind, Kind::Deref(_)) || !owned;
        if seen && !self.is_copy(&ty) && self.unify(&inner, &ty) {
            let (there, other) = (self.borrow(there), self.borrow(other));
            let ty = there.ty.clone();
            return Ok(Expr::new(Kind::If(test.boxed(), there.boxed(), other.boxed()), ty, line));
        }
        let there =
            if owned && !matches!(there.kind, Kind::Deref(_)) { self.moved(there) } else { there };
        let there = self.enclosed(|s| s.coerce(there, &ty))?;
        let other = self.enclosed(|s| s.coerce(other, &ty))?;
        Ok(Expr::new(Kind::If(test.boxed(), there.boxed(), other.boxed()), ty, line))
    }

    /// `a?.b`: null when `a` is.
    pub fn opt(
        &mut self,
        on: &ast::Expr,
        line: u32,
        then: impl FnOnce(&mut Self, Expr) -> Res<Expr>,
    ) -> Res<Expr> {
        let held = self.expr(on, None)?;
        let ty = self.known(&held.ty, line)?;
        let Ty::Option(_) = ty else {
            let shown = ty.show();
            return fail_with(line, format!("this is {shown}, and never null"), "write `.` alone");
        };
        let held = self.hold(held);
        let test = self.holds(&held, SOME, line);
        let there = self.payload(&held, SOME, 0, line)?;
        let got = self.enclosed(|s| {
            let got = then(s, there)?;
            s.one_null(got)
        })?;
        let got = self.look(got);
        if got.ty == Ty::Unit {
            let nothing = Expr::new(Kind::Unit, Ty::Unit, line);
            return Ok(Expr::new(
                Kind::If(test.boxed(), got.boxed(), nothing.boxed()),
                Ty::Unit,
                line,
            ));
        }
        let (some, ty) = match self.find(&got.ty) {
            ty @ Ty::Option(_) => (got, ty),
            ty => {
                let ty = Ty::Option(ty.boxed());
                (Expr::new(Kind::Variant(SOME, vec![got]), ty.clone(), line), ty)
            }
        };
        let none = Expr::new(Kind::Zero, ty.clone(), line);
        Ok(Expr::new(Kind::If(test.boxed(), some.boxed(), none.boxed()), ty, line))
    }

    /// Looks at what may be null itself, so that there is one null to check for:
    /// a look at `T | null` becomes a look at T, or null.
    fn one_null(&mut self, got: Expr) -> Res<Expr> {
        let line = got.line;
        if !got.is_place() || self.is_copy(&got.ty) || !matches!(self.find(&got.ty), Ty::Option(_))
        {
            return Ok(self.look(got));
        }
        let held = self.hold(got);
        let test = self.holds(&held, SOME, line);
        let there = self.payload(&held, SOME, 0, line)?;
        let there = self.look(there);
        let ty = Ty::Option(there.ty.clone().boxed());
        let some = Expr::new(Kind::Variant(SOME, vec![there]), ty.clone(), line);
        let none = Expr::new(Kind::Zero, ty.clone(), line);
        Ok(Expr::new(Kind::If(test.boxed(), some.boxed(), none.boxed()), ty, line))
    }

    /// `x!`: a crash that names its line when it is null after all.
    fn unwrap(&mut self, of: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let hint = want.map(|w| Ty::Option(self.bare(w).boxed()));
        let held = self.expr(of, hint.as_ref())?;
        let (good, says) = match self.known(&held.ty, line)? {
            Ty::Option(_) => (SOME, "this was null"),
            Ty::Result(..) => (OK, "this failed"),
            ty => return fail(line, format!("this is {}, and never null", ty.show())),
        };
        let owned = !held.is_place() || matches!(held.kind, Kind::Temp(_));
        let held = self.hold(held);
        let there = self.holds(&held, good, line);
        let trap = self.trap(says, line);
        self.emit(Stmt::If(there, Vec::new(), vec![Stmt::Expr(trap)]));
        let place = self.payload(&held, good, 0, line)?;
        Ok(if owned && !matches!(place.kind, Kind::Deref(_)) { self.moved(place) } else { place })
    }

    pub fn trap(&self, says: &str, line: u32) -> Expr {
        let text = Expr::new(Kind::Str(says.into()), Ty::Str, line);
        let text = self.borrow(text);
        Expr::new(Kind::Op("trap", vec![text]), Ty::Never, line)
    }

    /// Passes a failure on to whoever called.
    fn try_expr(&mut self, of: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
        // `try f(x) * 2` reads as `(try f(x)) * 2`, and so does the parser.
        let _ = want;
        let got = self.expr(of, None)?;
        let Ty::Result(_, err) = self.known(&got.ty, line)? else {
            let shown = self.settled(&got.ty).show();
            return fail(line, format!("this is {shown}, and never fails: `try` does nothing"));
        };
        let held = self.local("", got.ty.clone(), false, line);
        let got = self.own(got);
        self.emit(Stmt::Let(held, got));
        let held = self.local_place(held, line);
        let failed = self.holds(&held, ERR, line);
        let why = self.payload(&held, ERR, 0, line)?;
        let why = Expr { ty: *err, ..self.moved(why) };
        let (leave, ()) = self.block(|s| s.throw(why, line))?;
        self.emit(Stmt::If(failed, leave, Vec::new()));
        let there = self.payload(&held, OK, 0, line)?;
        Ok(self.moved(there))
    }

    pub fn throw(&mut self, why: Expr, line: u32) -> Res<()> {
        let goal = self.f.goals.iter().rev().find(|goal| matches!(goal, Goal::Fun { .. })).cloned();
        let Some(Goal::Fun { ret, throws: Some(err) }) = goal else {
            let shown = self.settled(&why.ty).show();
            return fail_with(
                line,
                "this function does not say that it can fail",
                format!("write `throws {shown}` after what it returns"),
            );
        };
        let why = self.coerce(why, &err)?;
        let ty = Ty::Result(ret.boxed(), err.boxed());
        let value = Expr::new(Kind::Variant(ERR, vec![why]), ty, line);
        self.emit(Stmt::Return(Some(value)));
        Ok(())
    }

    /// What a function gives back for `value`.
    pub fn returned(&mut self, value: Expr, line: u32) -> Res<Expr> {
        let goal = self.f.goals.iter().rev().find(|goal| matches!(goal, Goal::Fun { .. })).cloned();
        let Some(Goal::Fun { ret, throws }) = goal else {
            return fail(line, "there is nothing to return from");
        };
        let value = self.coerce(value, &ret)?;
        Ok(match throws {
            Some(err) => {
                let ty = Ty::Result(ret.boxed(), err.boxed());
                Expr::new(Kind::Variant(OK, vec![value]), ty, line)
            }
            None => value,
        })
    }
}
