//! Many values to one: `sum(...)`, `max(...)`, `xs.some(...)`.

use super::Checker;
use super::iter::{Item, is_chain};
use super::shapes::SOME;
use super::unify::VarKind;
use crate::ast::{self, Arg, ExprKind};
use crate::diag::{Res, fail};
use crate::hir::{Expr, Kind, LocalId, Stmt};
use crate::types::Ty;

pub(crate) const REDUCES: &[&str] = &["sum", "min", "max", "any", "all", "count"];
pub(crate) const ASKS: &[&str] = &["some", "every", "find", "findIndex", "reduce", "forEach"];

impl Checker<'_> {
    pub fn reduce(&mut self, name: &'static str, of: &ast::Expr, line: u32) -> Res<Expr> {
        if !is_chain(of) && !matches!(of.kind, ExprKind::Call(..)) {
            let held = self.expr(of, None)?;
            let ty = self.known(&held.ty, line)?;
            let result = match (&ty, name) {
                (Ty::Lanes(of, _), "sum" | "min" | "max") => Ty::Num(of),
                (Ty::Mask(_), "any" | "all") => Ty::Bool,
                (Ty::Mask(_), "count") => Ty::Num("usize"),
                (Ty::Lanes(..), _) => {
                    return fail(line, format!("`{name}` asks a bool a lane: `{name}(xs > 0)`"));
                }
                _ => return self.reduce_list(name, of, line),
            };
            let held = self.own(held);
            return Ok(Expr::new(Kind::Op(name, vec![held]), result, line));
        }
        // A call may still give lanes.
        if !is_chain(of) {
            let ty = self.peek(of)?;
            if let Ty::Lanes(..) | Ty::Mask(_) = ty {
                let value = self.expr(of, None)?;
                let value = self.own(value);
                let held = self.in_local(value, line);
                let result = match (&ty, name) {
                    (Ty::Lanes(of, _), "sum" | "min" | "max") => Ty::Num(of),
                    (Ty::Mask(_), "any" | "all") => Ty::Bool,
                    (Ty::Mask(_), "count") => Ty::Num("usize"),
                    _ => return fail(line, format!("`{name}` does not take {}", ty.show())),
                };
                let held = self.own(held);
                return Ok(Expr::new(Kind::Op(name, vec![held]), result, line));
            }
        }
        self.reduce_list(name, of, line)
    }

    fn start(&mut self, value: Expr) -> LocalId {
        let line = value.line;
        let local = self.local("", value.ty.clone(), true, line);
        self.emit(Stmt::Let(local, value));
        local
    }

    fn reduce_list(&mut self, name: &'static str, of: &ast::Expr, line: u32) -> Res<Expr> {
        let label = self.label();
        match name {
            "sum" => {
                let ty = self.var(VarKind::Any);
                let total = self.start(Expr::new(Kind::Zero, ty.clone(), line));
                self.each(of, false, label, &mut |s, item| {
                    let it = s.whole(item, line);
                    if !s.is_number(&it.ty) {
                        let shown = s.settled(&it.ty).show();
                        return fail(line, format!("`sum` adds numbers, and this is {shown}"));
                    }
                    let it = s.coerce(it, &ty)?;
                    let place = s.local_place(total, line);
                    let new = s.arithmetic("+", place.clone(), it, line)?;
                    s.emit(Stmt::Assign(place, new));
                    Ok(())
                })?;
                Ok(self.result(total, line))
            }
            "count" => {
                let total = self.start(Expr::new(Kind::Int(0), Ty::Num("usize"), line));
                self.each(of, false, label, &mut |s, item| {
                    let it = s.whole(item, line);
                    s.expect(&it.ty, &Ty::Bool, line)?;
                    let it = s.own(it);
                    s.when(Some(it), |s| {
                        let place = s.local_place(total, line);
                        let one = Expr::new(Kind::Int(1), Ty::Num("usize"), line);
                        let next = s.own(place.clone());
                        let next = s.raw_op("raw+", next, one, line);
                        s.emit(Stmt::Assign(place, next));
                        Ok(())
                    })
                })?;
                Ok(self.result(total, line))
            }
            "any" | "all" => {
                let stops = name == "any";
                let found = self.start(Expr::new(Kind::Bool(!stops), Ty::Bool, line));
                self.each(of, false, label, &mut |s, item| {
                    let it = s.whole(item, line);
                    s.expect(&it.ty, &Ty::Bool, line)?;
                    let it = s.own(it);
                    s.stop_when(it, stops, found, label, line);
                    Ok(())
                })?;
                Ok(self.result(found, line))
            }
            _ => self.extreme(name, of, line),
        }
    }

    fn result(&mut self, local: LocalId, line: u32) -> Expr {
        let place = self.local_place(local, line);
        self.moved(place)
    }

    /// Sets `found` to `value` and ends the loop once `test` is `value`.
    fn stop_when(&mut self, test: Expr, value: bool, found: LocalId, label: usize, line: u32) {
        let answer = Expr::new(Kind::Bool(value), Ty::Bool, line);
        let stop = vec![Stmt::Assign(self.local_place(found, line), answer), Stmt::Break(label)];
        let (yes, no) = if value { (stop, Vec::new()) } else { (Vec::new(), stop) };
        self.emit(Stmt::If(test, yes, no));
    }

    /// The least or the most, and null of nothing.
    fn extreme(&mut self, name: &'static str, of: &ast::Expr, line: u32) -> Res<Expr> {
        let ty = self.var(VarKind::Any);
        let has = self.start(Expr::new(Kind::Bool(false), Ty::Bool, line));
        let best = self.start(Expr::new(Kind::Zero, ty.clone(), line));
        let label = self.label();
        self.each(of, false, label, &mut |s, item| {
            let it = s.whole(item, line);
            let it = s.coerce(it, &ty)?;
            let (it, best) = (s.hold(it), s.local_place(best, line));
            let op = if name == "min" { "<" } else { ">" };
            let better = s.compare(op, it.clone(), best.clone(), line)?;
            let (has, yes) =
                (s.local_place(has, line), Expr::new(Kind::Bool(true), Ty::Bool, line));
            let had = s.own(has.clone());
            let first = Expr::new(Kind::Unary("!", had.boxed()), Ty::Bool, line);
            let take = super::ops::both("||", first, better, line);
            if s.is_number(&ty) {
                let (new, old) = (s.own(it), s.own(best.clone()));
                let pick = Expr::new(Kind::Op("select", vec![take, new, old]), ty.clone(), line);
                s.emit(Stmt::Assign(best, pick));
                s.emit(Stmt::Assign(has, yes));
                return Ok(());
            }
            let new = s.moved(it);
            s.emit(Stmt::If(
                take,
                vec![Stmt::Assign(best, new), Stmt::Assign(has, yes)],
                Vec::new(),
            ));
            Ok(())
        })?;
        let option = Ty::Option(ty.boxed());
        let has = self.local_place(has, line);
        let has = self.own(has);
        let best = self.result(best, line);
        let some = Expr::new(Kind::Variant(SOME, vec![best]), option.clone(), line);
        let none = Expr::new(Kind::Zero, option.clone(), line);
        Ok(Expr::new(Kind::If(has.boxed(), some.boxed(), none.boxed()), option, line))
    }

    /// `xs.some(f)` and the like, with `f` written into the loop.
    pub fn ask(
        &mut self,
        on: &ast::Expr,
        name: &str,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let label = self.label();
        let Some(f) = args.first().map(|arg| &arg.value) else {
            return fail(line, format!("`{name}` takes a function"));
        };
        match name {
            "some" | "every" => {
                let stops = name == "some";
                let found = self.start(Expr::new(Kind::Bool(!stops), Ty::Bool, line));
                self.each(on, false, label, &mut |s, item| {
                    let test = s.inline(f, vec![item], Some(&Ty::Bool), line)?;
                    let test = s.own(test);
                    s.stop_when(test, stops, found, label, line);
                    Ok(())
                })?;
                Ok(self.result(found, line))
            }
            "forEach" => {
                self.each(on, false, label, &mut |s, item| {
                    let done = s.inline(f, vec![item], None, line)?;
                    let done = s.look(done);
                    s.emit(Stmt::Expr(done));
                    Ok(())
                })?;
                Ok(Expr::new(Kind::Unit, Ty::Unit, line))
            }
            "reduce" => {
                let Some(first) = args.get(1) else {
                    return fail(line, "`reduce` also needs what to start with");
                };
                let first = self.expr(&first.value, want)?;
                let first = self.own(first);
                let ty = first.ty.clone();
                let total = self.start(first);
                self.each(on, false, label, &mut |s, item| {
                    let place = s.local_place(total, line);
                    let so_far = s.moved(place.clone());
                    let next = s.inline(f, vec![Item::One(so_far), item], Some(&ty), line)?;
                    let next = s.coerce(next, &ty)?;
                    s.emit(Stmt::Assign(place, next));
                    Ok(())
                })?;
                Ok(self.result(total, line))
            }
            _ => self.search(on, name == "findIndex", f, line),
        }
    }

    fn search(&mut self, on: &ast::Expr, number: bool, f: &ast::Expr, line: u32) -> Res<Expr> {
        let label = self.label();
        let of = if number { Ty::Num("usize") } else { self.var(VarKind::Any) };
        let option = Ty::Option(of.clone().boxed());
        let found = self.start(Expr::new(Kind::Zero, option.clone(), line));
        let entries = ast::Expr {
            kind: ExprKind::Call(
                Box::new(ast::Expr {
                    kind: ExprKind::Field(Box::new(on.clone()), "entries".into()),
                    line,
                }),
                Vec::new(),
            ),
            line,
        };
        let over = if number { &entries } else { on };
        self.each(over, false, label, &mut |s, item| {
            let (at, item) = match item {
                Item::Pair(at, it) if number => (Some(*at), *it),
                item => (None, item),
            };
            let it = s.whole(item, line);
            let it = s.hold(it);
            let test = s.inline(f, vec![Item::One(it.clone())], Some(&Ty::Bool), line)?;
            let test = s.own(test);
            let value = match at {
                Some(at) => s.whole(at, line),
                None => it,
            };
            // What is found is seen where it is, not copied.
            let value =
                if s.is_copy(&value.ty) || !lasts(&value) { s.own(value) } else { s.look(value) };
            s.expect(&value.ty, &of, line)?;
            let some = Expr::new(Kind::Variant(SOME, vec![value]), option.clone(), line);
            let place = s.local_place(found, line);
            s.emit(Stmt::If(test, vec![Stmt::Assign(place, some), Stmt::Break(label)], Vec::new()));
            Ok(())
        })?;
        Ok(self.result(found, line))
    }
}

/// Whether a place is part of what is walked, and so outlives its turn.
fn lasts(e: &Expr) -> bool {
    match &e.kind {
        Kind::Index(..) => true,
        Kind::Deref(of) | Kind::Field(of, _) | Kind::Payload(of, ..) => lasts(of),
        _ => false,
    }
}
