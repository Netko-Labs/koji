//! Calls, and what each argument gives up.

use super::iter::LOOPED;
use super::reduce::REDUCES;
use super::unify::VarKind;
use super::{Binding, Checker, FunDecl};
use crate::ast::{self, Arg, ExprKind, Mode};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Callee, Expr, Kind};
use crate::jsx::UI;
use crate::types::Ty;
use std::rc::Rc;

impl Checker<'_> {
    pub fn call(
        &mut self,
        whole: &ast::Expr,
        callee: &ast::Expr,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        match &callee.kind {
            ExprKind::Name(name) => self.call_name(whole, name, args, want, line),
            ExprKind::Field(on, name) => {
                if let ExprKind::Name(owner) = &on.kind
                    && self.find_name(owner).is_none()
                {
                    if owner == "console" {
                        return self.print(name, args, line);
                    }
                    if owner == "Math" {
                        return match self.builtin(name, args, want, line)? {
                            Some(got) => Ok(got),
                            None => fail(line, format!("Math has no `{name}`")),
                        };
                    }
                    if let Some(number) = self.number_named(owner) {
                        return match (name.as_str(), args) {
                            ("fromBits", _) => self.of_bits(number, args, line),
                            ("wrap", [arg]) => self.wrapped(Ty::Num(number), &arg.value, line),
                            _ => fail(line, format!("{owner} has no `{name}`")),
                        };
                    }
                    if let Some(key) = self.lookup(owner)
                        && self.structs.contains_key(&key)
                    {
                        return self.call_static(&key, owner, name, args, want, line);
                    }
                }
                self.method_call(whole, on, name, args, want, line)
            }
            ExprKind::OptField(on, name) => {
                self.opt(on, line, |s, it| s.method(it, name, args, None, line))
            }
            _ => fail_with(line, "this is not a function", "give the function a name first"),
        }
    }

    fn call_static(
        &mut self,
        key: &str,
        owner: &str,
        name: &str,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let found = self.methods.get(&(key.to_string(), name.to_string())).cloned();
        match found.map(|fun| self.funs[&fun].clone()) {
            Some(decl) if decl.ast.is_static => self.signed_call(&decl, None, args, want, line),
            Some(_) => fail_with(
                line,
                format!("`{name}` is asked of one {owner}, not of the class"),
                format!("write `static {name}` if it needs none"),
            ),
            None => fail(line, format!("{owner} has no `{name}`")),
        }
    }

    fn call_name(
        &mut self,
        whole: &ast::Expr,
        name: &str,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        if let Some(binding) = self.find_name(name).cloned() {
            let Binding::Local(id) = binding else {
                return fail(line, format!("`{name}` is not a function"));
            };
            let place = self.local_place(id, line);
            return self.call_closure(place, args, line);
        }
        let key = self.lookup(name);
        let test = format!("{name}@{}", self.f.module);
        if let Some(decl) =
            key.as_ref().and_then(|key| self.funs.get(key)).or_else(|| self.funs.get(&test))
        {
            let decl = decl.clone();
            return self.signed_call(&decl, None, args, want, line);
        }
        if let (Some(to), [arg]) = (self.number_named(name), args) {
            return self.convert(to, &arg.value, line);
        }
        if name == "string" {
            return match args {
                [arg] => self.template(&[ast::TemplatePart::Code(arg.value.clone())], line),
                _ => fail(line, "`string` takes one value"),
            };
        }
        if let Some((union, at)) = self.find_variant(name, want) {
            return self.variant(&union, at, args, line);
        }
        if key
            .as_ref()
            .is_some_and(|key| self.structs.contains_key(key) || self.aliases.contains_key(key))
        {
            let ty = self.with_open_args(name, line)?;
            if let [Arg { name: None, value }] = args
                && let ExprKind::Object { fields, rest } = &value.kind
            {
                return self.object(fields, rest.as_deref(), Some(&ty), line);
            }
            return fail_with(
                line,
                format!("{name} takes its fields"),
                format!("write `{name}({{ ... }})`"),
            );
        }
        if LOOPED.contains(&name) {
            return self.collect(whole, want, line);
        }
        if let (Some(name), [arg]) = (REDUCES.iter().find(|r| **r == name), args) {
            return self.reduce(name, &arg.value, line);
        }
        if let Some(got) = self.builtin(name, args, want, line)? {
            return Ok(got);
        }
        fail(line, format!("`{name}` is not defined"))
    }

    /// `f(a, radius: 4)`: by place, then by name, then the defaults.
    pub fn signed_call(
        &mut self,
        decl: &Rc<FunDecl>,
        this: Option<Expr>,
        args: &[Arg],
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let name = &decl.ast.name;
        let generics = &decl.ast.generics;
        let targs: Vec<Ty> = generics.iter().map(|_| self.var(VarKind::Any)).collect();
        let sig = self.sig(decl, &targs, line)?;
        let mut given = Vec::new();
        if let (Some(place), Some(ty)) = (this, &decl.this) {
            let names = generics.iter().map(|(name, _)| name.clone());
            let subst = names.zip(targs.iter().cloned()).collect();
            let ty = self.elsewhere(decl.module, subst, |s| s.resolve(ty, line))?;
            self.expect(&place.ty, &ty, line)?;
            let view = Ty::View(place.ty.clone().boxed());
            let place = self.place(place);
            given.push(Expr::new(Kind::Receiver(place.boxed()), view, line));
        }
        // What goes in may depend on what is wanted out: `const n: u32 = text.parse() ?? 0`.
        if let (Some(want), false) = (want, generics.is_empty()) {
            let (ret, want) = (self.bare(&sig.ret), self.bare(want));
            if self.is_open(&ret) && !self.is_open(&want) {
                self.unify(&ret, &want);
            }
        }
        let placed = args.iter().take_while(|arg| arg.name.is_none()).count();
        if placed > sig.params.len() {
            return fail(line, format!("`{name}` takes {}, not {placed}", sig.params.len()));
        }
        for arg in args {
            if let Some(given) = &arg.name
                && sig.params.iter().all(|p| p.name != *given)
            {
                if given == UI {
                    let message = format!("`{name}` does not give an Element");
                    return fail_with(line, message, "text goes in `<text>…</text>`");
                }
                return fail(line, format!("`{name}` has no parameter `{given}`"));
            }
        }
        let mut closures = Vec::new();
        let stores = self.program.modules[decl.module].path.starts_with("std/");
        for (i, param) in sig.params.iter().enumerate() {
            let by_name = args.iter().find(|arg| arg.name.as_ref() == Some(&param.name));
            let value =
                args.get(i).filter(|arg| arg.name.is_none()).or(by_name).map(|arg| &arg.value);
            given.push(match (value, &param.default) {
                (Some(value), _) => {
                    if let Ty::Fn(params, ret) = self.find(&param.ty) {
                        let (value, ty) = self.closure(value, &params, &ret)?;
                        closures.push(ty);
                        value
                    } else {
                        self.argument(value, param.mode, &param.ty, stores)?
                    }
                }
                (None, Some(default)) => {
                    let names = generics.iter().map(|(name, _)| name.clone());
                    let subst = names.zip(targs.iter().cloned()).collect();
                    let ty = param.ty.clone();
                    let value = self.elsewhere(decl.module, subst, |s| s.value(default, &ty))?;
                    let value = Expr { line, ..value };
                    if param.mode == Mode::Borrow { self.lend(value, &ty)? } else { value }
                }
                (None, None) if param.name == UI => {
                    let message = format!("`{name}` gives an Element, and nothing here shows it");
                    return fail_with(
                        line,
                        message,
                        format!("return it, or write `{{{name}(…)}}` between tags"),
                    );
                }
                (None, None) => return fail(line, format!("`{name}` also needs `{}`", param.name)),
            });
        }
        for ((_, bound), ty) in generics.iter().zip(&targs) {
            if let Some(bound) = bound {
                self.f.bounds.push((bound.clone(), ty.clone(), line));
            }
        }
        let ret = if generics.is_empty() { sig.ret } else { self.sig(decl, &targs, line)?.ret };
        let callee = Callee::Decl(decl.key.clone(), [targs, closures].concat());
        Ok(Expr::new(Kind::Call(callee, given), ret, line))
    }

    /// A call says when it lets the callee change or keep something, so a
    /// reader need not look the callee up to know.
    /// What the library stores is copied, as `push` copies.
    pub fn argument(&mut self, value: &ast::Expr, mode: Mode, ty: &Ty, stores: bool) -> Res<Expr> {
        let line = value.line;
        match (mode, &value.kind) {
            (Mode::Mut, ExprKind::Mut(inner)) => {
                let place = self.expr(inner, Some(ty))?;
                self.check_mutable(&place)?;
                self.expect(&place.ty, ty, line)?;
                Ok(self.borrow_mut(place))
            }
            (Mode::Mut, _) => {
                fail_with(line, "this function changes what it is given", "write `mut` before it")
            }
            (_, ExprKind::Mut(_)) => {
                fail_with(line, "this function does not change what it is given", "leave `mut` out")
            }
            (Mode::Move, _) => {
                let got = self.expr(value, Some(ty))?;
                let is_new = !got.is_place() || matches!(got.kind, Kind::Temp(_));
                if !is_new && !stores && !self.is_copy(&got.ty) {
                    return fail_with(
                        line,
                        "this function keeps what it is given",
                        "write `move` before it, or `.clone()` after",
                    );
                }
                self.enclosed(|s| s.coerce(got, ty))
            }
            (Mode::Borrow, _) => {
                let got = self.expr(value, Some(ty))?;
                let lent = self.enclosed(|s| s.lend(got, ty))?;
                Ok(if self.is_copy(&lent.ty) { self.own(lent) } else { self.borrow(lent) })
            }
        }
    }
}
