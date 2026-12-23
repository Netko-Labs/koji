//! Statements.

use super::items::leaves;
use super::ops::COMPARES;
use super::shapes::{OK, SOME};
use super::shapes::sees;
use super::{Binding, Checker, Goal};
use crate::ast::{self, Cond, ExprKind, Pattern, StmtKind};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    pub fn stmts(&mut self, body: &[ast::Stmt]) -> Res<()> {
        for (at, stmt) in body.iter().enumerate() {
            self.stmt(stmt)?;
            if at + 1 < body.len() && leaves(&body[at..=at]) {
                return fail(body[at + 1].line, "nothing gets here");
            }
        }
        Ok(())
    }

    fn stmt(&mut self, stmt: &ast::Stmt) -> Res<()> {
        let line = stmt.line;
        match &stmt.kind {
            StmtKind::Let { pattern, ty, value, mutable } => {
                self.declare_let(pattern, ty.as_ref(), value, *mutable, line)
            }
            StmtKind::Assign { target, op, value } => self.assign(target, op, value, line),
            StmtKind::If { cond, then, other } => {
                self.branch(cond, then, other.as_deref().unwrap_or_default(), line)
            }
            StmtKind::While { cond, body } => self.while_loop(cond, body, line),
            StmtKind::For { pattern, mutable, over, body } => {
                let label = self.label();
                self.widen_assigned(body);
                self.each(over, *mutable, label, &mut |s, item| {
                    s.f.loops.push(label);
                    s.f.scopes.push(Default::default());
                    s.bind_item(pattern, item, *mutable, line)?;
                    s.stmts(body)?;
                    s.f.scopes.pop();
                    s.f.loops.pop();
                    Ok(())
                })
            }
            StmtKind::Return(value) => self.leave(value.as_ref(), line),
            StmtKind::Throw(why) => {
                let want = self.f.goals.iter().rev().find_map(|goal| match goal {
                    Goal::Fun { throws, .. } => Some(throws.clone()),
                    Goal::Inline { .. } => None,
                });
                let why = self.expr(why, want.flatten().as_ref())?;
                self.throw(why, line)
            }
            StmtKind::Break | StmtKind::Continue => {
                let leaves = stmt.kind == StmtKind::Break;
                let Some(&label) = self.f.loops.last() else {
                    return fail(line, "there is no loop here to leave");
                };
                self.emit(if leaves { Stmt::Break(label) } else { Stmt::Continue(label) });
                Ok(())
            }
            StmtKind::Assert(test) => self.assert(test, line),
            StmtKind::Expr(e) => {
                if let ExprKind::Match(of, arms) = &e.kind {
                    let done = self.enclosed(|s| s.match_expr(of, arms, Some(&Ty::Unit), false, line))?;
                    self.emit(Stmt::Expr(done));
                    return Ok(());
                }
                let got = self.expr(e, None)?;
                if let ty @ Ty::Result(..) = self.find(&got.ty) {
                    return self.mismatch(&ty, &Ty::Unit, line).or_else(|_: crate::diag::Diag| {
                        fail_with(
                            line,
                            "this can fail, and nothing here says what then",
                            "write `try` before it to pass the failure on, or `?? ...` after it to answer it",
                        )
                    });
                }
                let got = self.look(got);
                self.emit(Stmt::Expr(got));
                Ok(())
            }
        }
    }

    fn declare_let(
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
            (ExprKind::Array(items), Pattern::Tuple(_), None) => self.enclosed(|s| s.tuple(items, line))?,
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

    fn assign(&mut self, target: &ast::Expr, op: &str, value: &ast::Expr, line: u32) -> Res<()> {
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

    fn branch(&mut self, cond: &Cond, then: &[ast::Stmt], other: &[ast::Stmt], line: u32) -> Res<()> {
        match cond {
            Cond::Test(test) => {
                let facts = self.facts(test);
                let test = self.test(test)?;
                let mut side = |body: &[ast::Stmt], facts: &[String]| {
                    self.block(|s| {
                        s.assume(facts)?;
                        s.stmts(body)
                    })
                };
                let (yes, ()) = side(then, &facts.0)?;
                let (no, ()) = side(other, &facts.1)?;
                self.emit(Stmt::If(test, yes, no));
                if leaves(then) {
                    self.assume(&facts.1)?;
                } else if leaves(other) {
                    self.assume(&facts.0)?;
                }
                Ok(())
            }
            Cond::Bind(pattern, value) => {
                let (test, there) = self.maybe(value, line)?;
                let (yes, ()) = self.block(|s| {
                    s.bind_pattern(pattern, there, false, line)?;
                    s.stmts(then)
                })?;
                let (no, ()) = self.block(|s| s.stmts(other))?;
                self.emit(Stmt::If(test, yes, no));
                Ok(())
            }
        }
    }

    /// Whether `value` is there, and what it is then: moved out if nobody else
    /// has it.
    fn maybe(&mut self, value: &ast::Expr, line: u32) -> Res<(Expr, Expr)> {
        let held = self.expr(value, None)?;
        let good = match self.known(&held.ty, line)? {
            Ty::Option(_) => SOME,
            Ty::Result(..) => OK,
            ty => return fail(line, format!("this is {}, and never null", ty.show())),
        };
        let owned = !held.is_place() || matches!(held.kind, Kind::Temp(_));
        let held = self.hold(held);
        let test = self.holds(&held, good, line);
        let there = self.payload(&held, good, 0, line)?;
        let there = if owned && !matches!(there.kind, Kind::Deref(_)) { self.moved(there) } else { there };
        Ok((test, there))
    }

    fn while_loop(&mut self, cond: &Cond, body: &[ast::Stmt], line: u32) -> Res<()> {
        let label = self.label();
        self.widen_assigned(body);
        let (body, ()) = self.block(|s| {
            match cond {
                Cond::Test(test) => {
                    let facts = s.facts(test);
                    let test = s.test(test)?;
                    if !matches!(test.kind, Kind::Bool(true)) {
                        s.emit(Stmt::If(test, Vec::new(), vec![Stmt::Break(label)]));
                    }
                    s.assume(&facts.0)?;
                }
                Cond::Bind(pattern, value) => {
                    let (test, there) = s.maybe(value, line)?;
                    s.emit(Stmt::If(test, Vec::new(), vec![Stmt::Break(label)]));
                    s.bind_pattern(pattern, there, false, line)?;
                }
            }
            s.f.loops.push(label);
            s.stmts(body)?;
            s.f.loops.pop();
            Ok(())
        })?;
        self.emit(Stmt::Loop { label, body, step: Vec::new() });
        Ok(())
    }

    fn leave(&mut self, value: Option<&ast::Expr>, line: u32) -> Res<()> {
        let goal = self.f.goals.last().cloned();
        let ret = match &goal {
            Some(Goal::Fun { ret, .. } | Goal::Inline { ret, .. }) => ret.clone(),
            None => return fail(line, "there is nothing to return from"),
        };
        let value = match value {
            Some(value) => {
                let got = self.expr(value, Some(&ret))?;
                // The end of a local's life: hand it over.
                let got = if sees(&self.settled(&ret)) { got } else { self.take(got) };
                if self.find(&got.ty) == Ty::Unit {
                    self.emit(Stmt::Expr(got));
                    Expr::new(Kind::Unit, Ty::Unit, line)
                } else {
                    got
                }
            }
            None => Expr::new(Kind::Unit, Ty::Unit, line),
        };
        if let Some(Goal::Inline { ret, result, label }) = goal {
            let value = self.enclosed_as(&ret, |s| s.coerce(value, &ret))?;
            self.emit(Stmt::Set(result, value));
            self.emit(Stmt::Break(label));
            return Ok(());
        }
        let value = self.enclosed_as(&ret, |s| s.returned(value, line))?;
        self.emit(Stmt::Return(Some(value)));
        Ok(())
    }

    fn assert(&mut self, test: &ast::Expr, line: u32) -> Res<()> {
        // Two sides that differ are worth seeing.
        if let ExprKind::Binary(op, a, b) = &test.kind
            && COMPARES.contains(op)
            && !matches!((&a.kind, &b.kind), (ExprKind::Null, _) | (_, ExprKind::Null))
        {
            return self.assert_compare(op, a, b, line);
        }
        let test = self.test(test)?;
        let trap = self.trap("assertion failed", line);
        self.emit(Stmt::If(test, Vec::new(), vec![Stmt::Expr(trap)]));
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
        Kind::Index(of, at, _) => repeats(of) && (simple(at) || matches!(&at.kind, Kind::Convert(at) if simple(at))),
        Kind::Field(of, _) | Kind::Payload(of, ..) | Kind::Deref(of) => repeats(of),
        _ => super::places::steady(e),
    }
}
