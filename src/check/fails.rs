//! What can fail: `try`, `throw`, and what a function gives back.

use super::shapes::{ERR, OK};
use super::{Checker, Goal};
use crate::ast;
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    /// Passes a failure on to whoever called.
    pub fn try_expr(&mut self, of: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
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
