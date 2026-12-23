//! Types not known yet, and making two types one.

use super::Checker;
use crate::diag::{Res, fail, fail_with};
use crate::types::{Ty, is_float};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum VarKind {
    Any,
    /// A whole-number literal: any number type will do.
    Int,
    Float,
}

pub(crate) struct Var {
    pub bound: Option<Ty>,
    pub kind: VarKind,
}

impl Checker<'_> {
    pub fn var(&mut self, kind: VarKind) -> Ty {
        self.vars.push(Var { bound: None, kind });
        Ty::Var(self.vars.len() - 1)
    }

    /// The type itself, if it is known by now. Its parts may not be.
    pub fn find(&self, ty: &Ty) -> Ty {
        let mut ty = ty;
        while let Ty::Var(id) = ty
            && let Some(bound) = &self.vars[*id].bound
        {
            ty = bound;
        }
        ty.clone()
    }

    pub fn is_number(&self, ty: &Ty) -> bool {
        match self.find(ty) {
            Ty::Num(_) => true,
            Ty::Var(id) => self.vars[id].kind != VarKind::Any,
            _ => false,
        }
    }

    pub fn is_int(&self, ty: &Ty) -> bool {
        match self.find(ty) {
            Ty::Num(n) => !is_float(n),
            Ty::Var(id) => self.vars[id].kind == VarKind::Int,
            _ => false,
        }
    }

    pub fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        match (&a, &b) {
            _ if a == b => true,
            (Ty::Var(x), Ty::Var(y)) => {
                // The one that asks for less gives way.
                let gives = |k: VarKind| match k {
                    VarKind::Any => 0,
                    VarKind::Int => 1,
                    VarKind::Float => 2,
                };
                let (from, to) = match gives(self.vars[*x].kind) <= gives(self.vars[*y].kind) {
                    true => (*x, b),
                    false => (*y, a),
                };
                self.vars[from].bound = Some(to);
                true
            }
            (Ty::Var(x), other) | (other, Ty::Var(x)) => {
                let fits = match (self.vars[*x].kind, other) {
                    (VarKind::Any, _) => !self.mentions(other, *x),
                    (VarKind::Int, Ty::Num(_)) => true,
                    (VarKind::Float, Ty::Num(n)) => is_float(n),
                    _ => false,
                };
                if fits {
                    self.vars[*x].bound = Some(other.clone());
                }
                fits
            }
            (Ty::Array(a), Ty::Array(b))
            | (Ty::Option(a), Ty::Option(b))
            | (Ty::View(a), Ty::View(b))
            | (Ty::MutRef(a), Ty::MutRef(b)) => self.unify(a, b),
            (Ty::Fixed(a, n), Ty::Fixed(b, m)) => n == m && self.unify(a, b),
            (Ty::Soa(a, n), Ty::Soa(b, m)) => n == m && self.unify(a, b),
            (Ty::Result(a, e), Ty::Result(b, f)) => self.unify(a, b) && self.unify(e, f),
            (Ty::Named(a, xs), Ty::Named(b, ys)) => a == b && self.unify_all(xs, ys),
            (Ty::Tuple(xs), Ty::Tuple(ys)) => self.unify_all(xs, ys),
            _ => false,
        }
    }

    fn unify_all(&mut self, xs: &[Ty], ys: &[Ty]) -> bool {
        xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| self.unify(x, y))
    }

    fn mentions(&self, ty: &Ty, var: usize) -> bool {
        let mut found = false;
        self.map(ty, &mut |t| {
            found |= *t == Ty::Var(var);
            None
        });
        found
    }

    /// Every part known replaced by what it is.
    pub fn settled(&self, ty: &Ty) -> Ty {
        self.map(ty, &mut |_| None)
    }

    /// Rebuilds a type, `with` having the first say on every part.
    pub fn map(&self, ty: &Ty, with: &mut dyn FnMut(&Ty) -> Option<Ty>) -> Ty {
        let ty = self.find(ty);
        if let Some(new) = with(&ty) {
            return new;
        }
        let mut one = |t: &Ty| self.map(t, with).boxed();
        match &ty {
            Ty::Array(a) => Ty::Array(one(a)),
            Ty::Fixed(a, n) => Ty::Fixed(one(a), n.clone()),
            Ty::Soa(a, n) => Ty::Soa(one(a), n.clone()),
            Ty::Option(a) => Ty::Option(one(a)),
            Ty::View(a) => Ty::View(one(a)),
            Ty::MutRef(a) => Ty::MutRef(one(a)),
            Ty::Result(a, b) => Ty::Result(one(a), one(b)),
            Ty::Named(name, args) => {
                Ty::Named(name.clone(), args.iter().map(|a| *one(a)).collect())
            }
            Ty::Tuple(all) => Ty::Tuple(all.iter().map(|a| *one(a)).collect()),
            Ty::Fn(params, ret) => {
                Ty::Fn(params.iter().map(|a| *one(a)).collect(), one(ret))
            }
            _ => ty,
        }
    }

    /// Makes `got` be `want`, or says why it cannot.
    pub fn expect(&mut self, got: &Ty, want: &Ty, line: u32) -> Res<()> {
        if self.unify(got, want) || self.find(got) == Ty::Never {
            return Ok(());
        }
        self.mismatch(got, want, line)
    }

    pub fn mismatch<T>(&self, got: &Ty, want: &Ty, line: u32) -> Res<T> {
        let (got, want) = (self.settled(got), self.settled(want));
        let message = format!("this is {}, and it goes where {} is", got.show(), want.show());
        match (&got, &want) {
            (Ty::Result(ok, _), _) if **ok == want => fail_with(
                line,
                "this can fail, and nothing here says what then",
                "write `try` before it to pass the failure on, or `?? ...` after it to answer it",
            ),
            (Ty::Option(of), _) if **of == want => fail_with(
                line,
                format!("this may be null, and it goes where {} is", want.show()),
                "write `?? ...` after it, or check it with `if (const x = ...)`",
            ),
            (Ty::Num(_), Ty::Num(to)) => {
                fail_with(line, message, format!("say so: `{to}(...)`"))
            }
            (Ty::Mask(_), Ty::Bool) => {
                fail_with(line, "this is one bool a lane", "write `any(...)` or `all(...)`")
            }
            _ => fail(line, message),
        }
    }

    /// The type, when what comes next cannot do without it.
    pub fn known(&self, ty: &Ty, line: u32) -> Res<Ty> {
        match self.find(ty) {
            Ty::Var(id) if self.vars[id].kind == VarKind::Any => {
                fail_with(line, "nothing says what type this is yet", "write it: `const x: T = ...`")
            }
            ty => Ok(ty),
        }
    }
}
