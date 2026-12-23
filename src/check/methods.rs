//! Methods: a class's own, those the standard library gives to arrays, text
//! and numbers, and the few only the compiler can write.

use super::items::head;
use super::reduce::ASKS;
use super::shapes::fixed_len;
use super::{Checker, iter};
use crate::ast::{self, Arg, ExprKind};
use crate::diag::{Res, fail};
use crate::hir::{Expr, Kind};
use crate::types::Ty;

impl Checker<'_> {
    pub fn method_key(&self, ty: &Ty, name: &str) -> Option<String> {
        self.methods.get(&(head(ty)?, name.to_string())).cloned()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn method_call(
        &mut self,
        whole: &ast::Expr,
        on: &ast::Expr,
        name: &str,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let fuses = matches!(name, "map" | "filter" | "entries" | "keys" | "values");
        if fuses || ASKS.contains(&name) {
            let ty = if iter::is_chain(on) { None } else { Some(self.peek(on)?) };
            let own = match &ty {
                Some(ty @ Ty::Named(key, _)) => {
                    self.method_key(ty, name).is_some()
                        || !matches!(key.split('@').next(), Some("Map" | "Set"))
                }
                Some(Ty::Array(_) | Ty::Fixed(..) | Ty::Lanes(..) | Ty::Mask(_) | Ty::Soa(..))
                | None => false,
                Some(_) => true,
            };
            if !own {
                return match fuses {
                    true => self.collect(whole, want, line),
                    false => self.ask(on, name, args, want, line),
                };
            }
        }
        // A list written in place is a list of whatever it is then asked for.
        let of = self.expr(on, None)?;
        self.method(of, name, args, want, line)
    }

    pub fn method(
        &mut self,
        of: Expr,
        name: &str,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let mut ty = self.known(&of.ty, line)?;
        // A method belongs to one type, so a literal has to be of one by now.
        if let Ty::Var(_) = ty {
            let default = Ty::Num(if self.is_int(&ty) { "i32" } else { "f64" });
            self.unify(&ty, &default);
            ty = default;
        }
        if name == "clone" && args.is_empty() {
            return Ok(self.own(of));
        }
        let name = if name == "sort" && args.len() == 1 { "sortWith" } else { name };
        if let Some(key) = self.method_key(&ty, name) {
            let decl = self.funs[&key].clone();
            return self.signed_call(&decl, Some(of), args, want, line);
        }
        if let Some(got) = self.compiled_method(&of, &ty, name, args, line)? {
            return Ok(got);
        }
        // A fixed list is a list, seen from here on as one.
        if fixed_len(&ty).is_some() && !matches!(ty, Ty::Soa(..) | Ty::Mask(_)) {
            let element = match &ty {
                Ty::Lanes(name, _) => Ty::Num(name),
                Ty::Fixed(of, _) => (**of).clone(),
                _ => Ty::Bool,
            };
            let view = self.borrow(of);
            let list = Ty::View(Ty::Array(element.boxed()).boxed());
            let list = self.through(Expr::new(Kind::Op("asList", vec![view]), list, line));
            return self.method(list, name, args, want, line);
        }
        if name == "toString" && args.is_empty() {
            return self.joined(vec![super::literals::Piece::Value(of)], line);
        }
        // `x.sqrt()` reads as well as `sqrt(x)`.
        if self.is_number(&ty) || matches!(ty, Ty::Lanes(..)) {
            let this = self.hold(of);
            self.f.scopes.push(Default::default());
            self.bind_name(
                "it",
                super::Binding::Narrowed(this, Box::new(super::Binding::Local(0))),
            );
            let it =
                Arg { name: None, value: ast::Expr { kind: ExprKind::Name("it".into()), line } };
            let all: Vec<_> = std::iter::once(it).chain(args.iter().cloned()).collect();
            let got = self.builtin(name, &all, want, line);
            self.f.scopes.pop();
            if let Some(got) = got? {
                return Ok(got);
            }
        }
        if let Ty::Option(inner) = &ty {
            let help = format!("write `?.{name}(...)`, or check it with `if (const x = ...)`");
            return crate::diag::fail_with(
                line,
                format!("this may be null, and `.{name}` is on {}", inner.show()),
                help,
            );
        }
        fail(line, format!("{} has no method `{name}`", self.settled(&ty).show()))
    }

    /// Methods made of one instruction, or of the layout itself.
    fn compiled_method(
        &mut self,
        of: &Expr,
        ty: &Ty,
        name: &str,
        args: &[Arg],
        line: u32,
    ) -> Res<Option<Expr>> {
        let usize = Ty::Num("usize");
        let values: Vec<&ast::Expr> = args.iter().map(|arg| &arg.value).collect();
        let unit = |kind| Ok(Some(Expr::new(kind, Ty::Unit, line)));
        // Changing what it is called on, as any method that says so would.
        let changed = |s: &mut Self| {
            s.check_mutable(&Expr { line, ..of.clone() })?;
            Ok(s.borrow_mut(of.clone()))
        };
        match (ty, name, values.as_slice()) {
            (Ty::Array(of), "push", [value]) => {
                let of = (**of).clone();
                let list = changed(self)?;
                let value = self.value(value, &of)?;
                unit(Kind::Op("push", vec![list, value]))
            }
            (Ty::Soa(row, None), "push", [value]) => {
                changed(self)?;
                let value = self.value(value, row)?;
                let value = self.hold(value);
                for (i, column) in self.columns(of, line)?.into_iter().enumerate() {
                    let cell =
                        Expr::new(Kind::Field(value.clone().boxed(), i), element(&column.ty), line);
                    let cell = self.moved(cell);
                    let push = Kind::Op("push", vec![self.borrow_mut(column), cell]);
                    self.emit(crate::hir::Stmt::Expr(Expr::new(push, Ty::Unit, line)));
                }
                unit(Kind::Unit)
            }
            (Ty::Soa(_, None), "clear", []) => {
                changed(self)?;
                for column in self.columns(of, line)? {
                    let clear = Kind::Op("clear", vec![self.borrow_mut(column)]);
                    self.emit(crate::hir::Stmt::Expr(Expr::new(clear, Ty::Unit, line)));
                }
                unit(Kind::Unit)
            }
            (Ty::Array(of), "pop", []) => {
                let ty = Ty::Option(of.clone());
                let list = changed(self)?;
                Ok(Some(Expr::new(Kind::Op("pop", vec![list]), ty, line)))
            }
            (Ty::Array(_) | Ty::Str, "clear", []) => unit(Kind::Op("clear", vec![changed(self)?])),
            (Ty::Array(_) | Ty::Str, "reserve" | "truncate", [n]) => {
                let op = if name == "reserve" { "reserve" } else { "truncate" };
                let list = changed(self)?;
                let n = self.value(n, &usize)?;
                unit(Kind::Op(op, vec![list, n]))
            }
            (Ty::Array(_) | Ty::Str, "append", [more]) => {
                let list = changed(self)?;
                let more = self.expr(more, Some(ty))?;
                let more = self.lend(more, ty)?;
                unit(Kind::Op("append", vec![list, more]))
            }
            (Ty::Array(_), "swap", [a, b]) => {
                let list = changed(self)?;
                let (a, b) = (self.value(a, &usize)?, self.value(b, &usize)?);
                unit(Kind::Op("swap", vec![list, a, b]))
            }
            (Ty::Str, "bytes", []) => {
                let view = self.borrow(of.clone());
                let bytes = Ty::View(Ty::Array(Ty::Num("u8").boxed()).boxed());
                Ok(Some(Expr::new(Kind::Op("bytes", vec![view]), bytes, line)))
            }
            (Ty::Str, "parse", []) => {
                let to = self.var(super::unify::VarKind::Any);
                let ty = Ty::Option(to.clone().boxed());
                let text = self.borrow(of.clone());
                Ok(Some(Expr::new(Kind::Derived("parse", to.boxed(), vec![text]), ty, line)))
            }
            (Ty::Array(_), "slice", [_] | [_, _]) => self
                .sliced(of.clone(), values.first().copied(), values.get(1).copied(), line)
                .map(Some),
            (Ty::Num(to), "toBits", []) => {
                let ty = Ty::Num(if crate::types::bits(to) == 32 { "u32" } else { "u64" });
                let value = self.own(of.clone());
                Ok(Some(Expr::new(Kind::Op("bits", vec![value]), ty, line)))
            }
            _ => Ok(None),
        }
    }

    /// `xs[1:3]`, `text[2:]`: a view, not a copy.
    pub fn slice(
        &mut self,
        on: &ast::Expr,
        from: Option<&ast::Expr>,
        to: Option<&ast::Expr>,
        line: u32,
    ) -> Res<Expr> {
        let of = self.expr(on, None)?;
        self.sliced(of, from, to, line)
    }

    /// `xs[from:to]` to be changed in place, for a loop and nobody else: what
    /// it is part of would not see it grow.
    pub fn part(
        &mut self,
        on: &ast::Expr,
        from: Option<&ast::Expr>,
        to: Option<&ast::Expr>,
        line: u32,
    ) -> Res<Expr> {
        let of = self.expr(on, None)?;
        let ty = self.known(&of.ty, line)?;
        let Ty::Array(_) = ty else {
            return fail(line, format!("{} has no part to change in place", ty.show()));
        };
        self.check_mutable(&of)?;
        let of = self.hold_mut(of);
        let (from, to) = self.ends(&of, from, to, line)?;
        let lent = self.borrow_mut(of);
        let ty = lent.ty.clone();
        Ok(Expr::new(Kind::Op("part", vec![lent, from, to]), ty, line))
    }

    fn ends(
        &mut self,
        of: &Expr,
        from: Option<&ast::Expr>,
        to: Option<&ast::Expr>,
        line: u32,
    ) -> Res<(Expr, Expr)> {
        let from = match from {
            Some(at) => self.position(of, at, line)?.0,
            None => Expr::new(Kind::Int(0), Ty::Num("usize"), line),
        };
        let to = match to {
            Some(at) => self.position(of, at, line)?.0,
            None => self.length(of.clone(), line),
        };
        Ok((from, to))
    }

    pub fn sliced(
        &mut self,
        of: Expr,
        from: Option<&ast::Expr>,
        to: Option<&ast::Expr>,
        line: u32,
    ) -> Res<Expr> {
        let ty = self.known(&of.ty, line)?;
        let of = match &ty {
            Ty::Array(_) | Ty::Str => of,
            Ty::Fixed(..) | Ty::Lanes(..) => {
                let element = element(&ty);
                let view = self.borrow(of);
                let list = Ty::View(Ty::Array(element.boxed()).boxed());
                self.through(Expr::new(Kind::Op("asList", vec![view]), list, line))
            }
            ty => return fail(line, format!("{} has nothing to slice", ty.show())),
        };
        let of = self.hold(of);
        let (from, to) = self.ends(&of, from, to, line)?;
        let ty = Ty::View(of.ty.clone().boxed());
        let op = if self.find(&of.ty) == Ty::Str { "sliceText" } else { "slice" };
        let view = self.borrow(of);
        Ok(Expr::new(Kind::Op(op, vec![view, from, to]), ty, line))
    }
}

pub(crate) fn element(ty: &Ty) -> Ty {
    match ty {
        Ty::Array(of) | Ty::Fixed(of, _) => (**of).clone(),
        Ty::Lanes(name, _) => Ty::Num(name),
        Ty::Mask(_) => Ty::Bool,
        ty => ty.clone(),
    }
}
