//! Functions passed to functions: written into the loop that calls them when
//! the loop is ours, and a closure when it is somebody's function.

use super::iter::Item;
use super::unify::VarKind;
use super::{Checker, Goal};
use crate::ast::{self, Arg, ArrowBody, ExprKind, Mode, Pattern};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Closure, Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    /// `f(items)`, with the body of `f` written right here.
    pub fn inline(
        &mut self,
        f: &ast::Expr,
        items: Vec<Item>,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let f = self.as_arrow(f, items.len())?;
        let ExprKind::Arrow(params, body) = &f.kind else {
            return fail_with(f.line, "this takes a function", "write `x => ...`");
        };
        if params.len() > items.len() {
            return fail(
                f.line,
                format!("this hands its function {}, not {}", items.len(), params.len()),
            );
        }
        self.f.scopes.push(Default::default());
        let loops = std::mem::take(&mut self.f.loops);
        for (param, item) in params.iter().zip(items) {
            self.bind_item(param, item, false, line)?;
        }
        let got = self.arrow_body(body, want, f.line);
        self.f.loops = loops;
        self.f.scopes.pop();
        got
    }

    fn arrow_body(&mut self, body: &ArrowBody, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let body = match body {
            ArrowBody::Expr(value) if want == Some(&Ty::Bool) => return self.test(value),
            ArrowBody::Expr(value) => return self.expr(value, want),
            ArrowBody::Block(body) => body,
        };
        let ret = want.cloned().unwrap_or_else(|| self.var(VarKind::Any));
        let result = self.local("", ret.clone(), true, line);
        let label = self.label();
        self.f.goals.push(Goal::Inline { ret: ret.clone(), result, label });
        let (body, ()) = self.block(|s| s.stmts(body))?;
        self.f.goals.pop();
        if self.is_open(&ret) {
            self.unify(&ret, &Ty::Unit);
        }
        if self.find(&ret) == Ty::Unit {
            self.emit(Stmt::Scope { label, body: without_result(body, result) });
            return Ok(Expr::new(Kind::Unit, Ty::Unit, line));
        }
        self.emit(Stmt::Declare(result));
        self.emit(Stmt::Scope { label, body });
        let result = self.local_place(result, line);
        Ok(self.moved(result))
    }

    /// `double` where a function goes is `x => double(x)`.
    fn as_arrow(&mut self, f: &ast::Expr, count: usize) -> Res<ast::Expr> {
        if !matches!(f.kind, ExprKind::Name(_) | ExprKind::Field(..)) {
            return Ok(f.clone());
        }
        let line = f.line;
        let names: Vec<_> = (0..count).map(|i| format!("it{i}")).collect();
        let args = names.iter().map(|name| Arg {
            name: None,
            value: ast::Expr { kind: ExprKind::Name(name.clone()), line },
        });
        let call = ast::Expr { kind: ExprKind::Call(Box::new(f.clone()), args.collect()), line };
        let params = names.into_iter().map(Pattern::Name).collect();
        Ok(ast::Expr { kind: ExprKind::Arrow(params, ArrowBody::Expr(Box::new(call))), line })
    }

    /// A function for a parameter of type `(...) => ...`. Its type is a number
    /// of its own, so each one passed makes the callee anew, with it inside.
    pub fn closure(&mut self, f: &ast::Expr, params: &[Ty], ret: &Ty) -> Res<(Expr, Ty)> {
        let line = f.line;
        if let ExprKind::Name(name) = &f.kind
            && self.find_name(name).is_some()
        {
            let got = self.expr(f, None)?;
            let ty @ Ty::Closure(id) = self.find(&got.ty) else {
                let shown = self.settled(&got.ty).show();
                return fail(line, format!("this is {shown}, and it goes where a function is"));
            };
            let (has, gives) = self.closures[id].clone();
            if has.len() != params.len() || !has.iter().zip(params).all(|(a, b)| self.unify(a, b)) {
                return fail(line, "this function takes something else");
            }
            self.expect(&gives, ret, line)?;
            return Ok((Expr::new(Kind::Copy(got.boxed()), ty.clone(), line), ty));
        }
        let f = self.as_arrow(f, params.len())?;
        let ExprKind::Arrow(names, body) = &f.kind else {
            return fail_with(line, "this takes a function", "write `x => ...`");
        };
        if names.len() > params.len() {
            return fail(
                line,
                format!("this function is given {}, not {}", params.len(), names.len()),
            );
        }
        let loops = std::mem::take(&mut self.f.loops);
        self.f.goals.push(Goal::Fun { ret: ret.clone(), throws: None });
        let mut locals = Vec::new();
        let (body, ()) = self.block(|s| {
            for (i, ty) in params.iter().enumerate() {
                let ty = match ty {
                    Ty::MutRef(_) => ty.clone(),
                    ty => s.param_ty(ty, Mode::Borrow),
                };
                let local = s.local("", ty, false, line);
                locals.push(local);
                if let Some(pattern) = names.get(i) {
                    let place = s.local_place(local, line);
                    if let Pattern::Name(name) = pattern {
                        s.f.locals[local].name.clone_from(name);
                        s.bind_name(name, super::Binding::Local(local));
                    } else {
                        s.bind_pattern(pattern, place, false, line)?;
                    }
                }
            }
            match body {
                ArrowBody::Expr(value) => {
                    let got = s.expr(value, Some(ret))?;
                    if s.find(ret) == Ty::Unit {
                        let got = s.look(got);
                        s.emit(Stmt::Expr(got));
                        s.emit(Stmt::Return(None));
                    } else {
                        let got = s.enclosed(|s| s.returned(got, line))?;
                        s.emit(Stmt::Return(Some(got)));
                    }
                    Ok(())
                }
                ArrowBody::Block(body) => {
                    s.stmts(body)?;
                    if s.is_open(ret) {
                        s.unify(ret, &Ty::Unit);
                    }
                    if !super::items::leaves(body) {
                        if s.find(ret) != Ty::Unit {
                            return fail(
                                line,
                                "this function can end without giving anything back",
                            );
                        }
                        s.emit(Stmt::Return(None));
                    }
                    Ok(())
                }
            }
        })?;
        self.f.goals.pop();
        self.f.loops = loops;
        let id = self.closures.len();
        self.closures.push((params.to_vec(), ret.clone()));
        let closure = Closure { id, params: locals, body, ret: ret.clone() };
        Ok((Expr::new(Kind::Closure(Box::new(closure)), Ty::Closure(id), line), Ty::Closure(id)))
    }

    /// `f(x)`, where `f` is a parameter.
    pub fn call_closure(&mut self, f: Expr, args: &[Arg], line: u32) -> Res<Expr> {
        let Ty::Closure(id) = self.find(&f.ty) else {
            let shown = self.settled(&f.ty).show();
            return fail(line, format!("{shown} is not a function"));
        };
        let (params, ret) = self.closures[id].clone();
        if params.len() != args.len() {
            return fail(line, format!("this function takes {}, not {}", params.len(), args.len()));
        }
        let mut given = Vec::new();
        for (arg, ty) in args.iter().zip(&params) {
            given.push(match ty {
                Ty::MutRef(of) => self.argument(&arg.value, Mode::Mut, of, false)?,
                ty => self.argument(&arg.value, Mode::Borrow, ty, false)?,
            });
        }
        Ok(Expr::new(Kind::CallClosure(f.boxed(), given), ret, line))
    }
}

/// The same block, where nobody wants what it gives.
fn without_result(mut body: Vec<Stmt>, result: usize) -> Vec<Stmt> {
    fn drop_sets(body: &mut Vec<Stmt>, result: usize) {
        body.retain(|stmt| !matches!(stmt, Stmt::Set(local, _) if *local == result));
        for stmt in body {
            match stmt {
                Stmt::If(_, a, b) => {
                    drop_sets(a, result);
                    drop_sets(b, result);
                }
                Stmt::Loop { body, .. } | Stmt::Scope { body, .. } => drop_sets(body, result),
                _ => {}
            }
        }
    }
    drop_sets(&mut body, result);
    body
}
