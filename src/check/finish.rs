//! The last pass over a function: every type settled, every call given the one
//! function it goes to.

use super::Checker;
use super::convert::range;
use super::unify::VarKind;
use crate::diag::{Diag, Res, fail, fail_with};
use crate::hir::{self, Block, Callee, Expr, Kind, LocalId, Stmt};
use crate::types::{Ty, is_float};

impl Checker<'_> {
    pub fn finish(&mut self, id: usize, params: Vec<LocalId>, ret: Ty, mut body: Block) -> Res<()> {
        let line = self.out[id].line;
        self.close_all(&mut body)?;
        for (bound, ty, line) in std::mem::take(&mut self.f.bounds) {
            self.check_bound(&bound, &ty, line)?;
        }
        let ret = self.close(&ret, line)?;
        self.reach(&ret, line, &mut Vec::new())?;
        let fun = &mut self.out[id];
        fun.params = params;
        fun.ret = ret;
        fun.locals = std::mem::take(&mut self.f.locals);
        fun.body = body;
        Ok(())
    }

    /// Settles every type in `body` and in the locals it uses.
    pub fn close_all(&mut self, body: &mut Block) -> Res<()> {
        for id in self.f.closures_from..self.closures.len() {
            let (params, ret) = self.closures[id].clone();
            let params = params.iter().map(|ty| self.close(ty, 0)).collect::<Res<_>>()?;
            self.closures[id] = (params, self.close(&ret, 0)?);
        }
        let mut used = vec![false; self.f.locals.len()];
        mark(body, &mut used);
        for (id, used) in used.iter().enumerate() {
            let local = self.f.locals[id].clone();
            // What a loop over nothing gave no type has none.
            if !used && !local.is_param {
                self.f.locals[id].ty = Ty::Unit;
                continue;
            }
            let ty = self.close(&local.ty, local.line)?;
            self.reach(&ty, local.line, &mut Vec::new())?;
            self.f.locals[id].ty = ty;
        }
        let mut wrong: Option<Diag> = None;
        hir::visit(body, &mut |e| {
            if wrong.is_none()
                && let Err(diag) = self.close_expr(e)
            {
                wrong = Some(diag);
            }
        });
        wrong.map_or(Ok(()), Err)
    }

    fn close_expr(&mut self, e: &mut Expr) -> Res<()> {
        let line = e.line;
        e.ty = self.close(&e.ty, line)?;
        self.reach(&e.ty.clone(), line, &mut Vec::new())?;
        let kind = std::mem::replace(&mut e.kind, Kind::Unit);
        e.kind = match kind {
            Kind::Int(n) => match &e.ty {
                Ty::Num(name) if is_float(name) => Kind::Float(n as f64),
                Ty::Num(name) => {
                    let (low, high) = range(name);
                    if n < low || n > high {
                        return fail(line, format!("{n} does not fit in {name}"));
                    }
                    Kind::Int(n)
                }
                _ => Kind::Int(n),
            },
            Kind::Clone(of) | Kind::Move(of) | Kind::Copy(of) if self.is_copy(&of.ty) => {
                Kind::Copy(of)
            }
            Kind::Convert(of) if of.ty == e.ty => return self.replace(e, *of),
            Kind::Derived(what, ty, args) => {
                let ty = self.close(&ty, line)?;
                let args = args.into_iter().map(|arg| match &arg.ty {
                    Ty::MutRef(_) | Ty::View(_) => arg,
                    ty if self.is_copy(&ty.clone()) => self.own(arg),
                    _ => self.borrow(arg),
                });
                let args = args.collect();
                Kind::Call(Callee::Fun(self.derived(what, &ty, line)?), args)
            }
            Kind::Call(Callee::Decl(key, targs), args) => {
                let targs = targs.iter().map(|ty| self.close(ty, line)).collect::<Res<Vec<_>>>()?;
                let decl = self.funs[&key].clone();
                Kind::Call(Callee::Fun(self.instance(&decl, targs)?), args)
            }
            Kind::Closure(mut closure) => {
                closure.ret = self.close(&closure.ret, line)?;
                Kind::Closure(closure)
            }
            kind => kind,
        };
        Ok(())
    }

    fn replace(&mut self, e: &mut Expr, with: Expr) -> Res<()> {
        *e = with;
        Ok(())
    }

    /// The type with nothing left open: a number nobody sized is an `i32`, or
    /// an `f64` if it has a point.
    fn close(&mut self, ty: &Ty, line: u32) -> Res<Ty> {
        loop {
            let mut open = None;
            let settled = self.map(ty, &mut |part| {
                if let Ty::Var(id) = part {
                    open.get_or_insert(*id);
                }
                None
            });
            let Some(id) = open else { return Ok(settled) };
            let default = match self.vars[id].kind {
                VarKind::Int => "i32",
                VarKind::Float => "f64",
                VarKind::Any => {
                    return fail_with(
                        line,
                        "nothing says what type this is",
                        "write it: `const x: T = ...`",
                    );
                }
            };
            self.vars[id].bound = Some(Ty::Num(default));
        }
    }

    fn check_bound(&mut self, bound: &str, ty: &Ty, line: u32) -> Res<()> {
        let ty = self.close(ty, line)?;
        let fits = match bound {
            "Number" => matches!(ty, Ty::Num(_)),
            "Copy" => self.is_copy(&ty),
            // Compared where it stands, without a function for it.
            "Eq" if matches!(ty, Ty::Num(_) | Ty::Bool) => true,
            "Eq" => self.derived("eq", &ty, line).is_ok(),
            "Ord" => self.derived("cmp", &ty, line).is_ok(),
            "Hash" => self.derived("hash", &ty, line).is_ok(),
            "Show" => self.derived("show", &ty, line).is_ok(),
            other => {
                return fail_with(
                    line,
                    format!("there is no `{other}` to extend"),
                    "it is one of Eq, Ord, Hash, Number, Show, Copy",
                );
            }
        };
        if fits {
            Ok(())
        } else {
            fail(line, format!("{} is not {bound}, and this asks for it", ty.show()))
        }
    }
}

fn mark(body: &mut Block, used: &mut Vec<bool>) {
    fn stmts(body: &Block, used: &mut Vec<bool>) {
        for stmt in body {
            match stmt {
                Stmt::Declare(id) | Stmt::Set(id, _) | Stmt::Let(id, _) => used[*id] = true,
                Stmt::If(_, a, b) => {
                    stmts(a, used);
                    stmts(b, used);
                }
                Stmt::Loop { body, step, .. } => {
                    stmts(body, used);
                    stmts(step, used);
                }
                Stmt::Scope { body, .. } => stmts(body, used),
                _ => {}
            }
        }
    }
    stmts(body, used);
    hir::visit(body, &mut |e| match &e.kind {
        Kind::Local(id) => used[*id] = true,
        Kind::Block(block, _) => stmts(block, used),
        Kind::Closure(closure) => {
            closure.params.iter().for_each(|id| used[*id] = true);
            stmts(&closure.body, used);
        }
        _ => {}
    });
}
