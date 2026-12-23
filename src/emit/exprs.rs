use super::names::{rust_ty, snake};
use super::{Emit, Out, View};
use crate::ast::{Expr, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    /// `want` is what the place this goes to holds, when that is known: it
    /// decides what a bare number, a 'literal' or an `{ object }` becomes.
    pub(super) fn emit_expr(&mut self, expr: &Expr, want: Option<&Ty>) -> Res<Out> {
        let line = expr.line;
        match &expr.kind {
            ExprKind::Int(_) | ExprKind::Float(_) => Ok(self.number(&expr.kind, want)),
            ExprKind::Str(text) => self.string(text, want, line),
            ExprKind::Template(parts) => self.template(parts),
            ExprKind::Bool(b) => Ok(Out::own(b.to_string(), Ty::Bool)),
            ExprKind::Null => Ok(Out::own("None", want.cloned().unwrap_or(Ty::Unknown))),
            ExprKind::Rust(code) => Ok(Out::own(code.clone(), want.cloned().unwrap_or(Ty::Unknown))),
            ExprKind::Name(name) => self.name(name, want, line),
            ExprKind::This => match &self.this {
                Some((class, mutates)) => Ok(Out {
                    code: "self".into(),
                    ty: Ty::Named(class.clone(), vec![]),
                    view: if *mutates { View::RefMut } else { View::Ref },
                }),
                None => fail(line, "there is no `this` outside a class's methods"),
            },
            ExprKind::Array(items) => self.array(items, want),
            ExprKind::Comp { .. } => {
                let (code, item) = self.iterate(expr, false)?;
                Ok(self.collected(code, item))
            }
            ExprKind::Object { fields, rest } => self.object(fields, rest.as_deref(), want, line),
            ExprKind::Field(of, name) => self.field(of, name, want, line),
            ExprKind::OptField(of, name) => self.opt_field(of, name, line),
            ExprKind::Index(of, index) => self.index(of, index, line),
            ExprKind::Slice(of, from, to) => {
                let part = self.slice(of, from.as_deref(), to.as_deref())?;
                Ok(Out { code: format!("(&{})", part.code), view: View::Ref, ty: part.ty })
            }
            ExprKind::Call(callee, args) => self.call(callee, args, want, line),
            ExprKind::New(class) if self.env.structs.contains_key(class) => {
                Ok(Out::own(format!("{class}::new()"), Ty::Named(class.clone(), vec![])))
            }
            ExprKind::New(class) => Ok(Out::unknown(format!("{class}::new()"))),
            ExprKind::Not(of) => self.not(of),
            ExprKind::Neg(of) => {
                let out = self.emit_expr(of, want)?;
                Ok(Out::own(format!("-{}", out.code), out.ty))
            }
            ExprKind::Binary(op, a, b) => self.binary(op, a, b, want, line),
            ExprKind::Chain(first, rest) => self.compare_chain(first, rest),
            ExprKind::In(item, of) => self.contains(item, of),
            ExprKind::Ternary(cond, yes, no) => self.ternary(cond, yes, no, want),
            ExprKind::Range(from, to, inclusive) => {
                let (from, to) = self.pair(from, to)?;
                let dots = if *inclusive { "..=" } else { ".." };
                Ok(Out::own(format!("({}{dots}{})", from.code, to.code), Ty::Range(Box::new(to.ty))))
            }
            ExprKind::Arrow(params, body) => {
                let params: Vec<String> = params
                    .iter()
                    .map(|p| self.bind(p, &super::iter::Item::One(Ty::Unknown, View::Own), line))
                    .collect::<Res<_>>()?;
                let (code, _) = self.arrow_body(body, None)?;
                Ok(Out::unknown(format!("|{}| {code}", params.join(", "))))
            }
            ExprKind::Match(of, arms) => self.match_expr(of, arms, want),
            ExprKind::Mut(of) => {
                let out = match &of.kind {
                    ExprKind::Slice(of, from, to) => self.slice(of, from.as_deref(), to.as_deref())?,
                    _ => self.emit_expr(of, None)?,
                };
                let code = if out.view == View::RefMut { out.code } else { format!("&mut {}", out.code) };
                Ok(Out { code, ty: out.ty, view: View::RefMut })
            }
            ExprKind::Move(of) => Ok(Out { view: View::Own, ..self.emit_expr(of, want)? }),
            ExprKind::Try(of) => {
                let out = self.emit_expr(of, None)?;
                let ty = match out.ty {
                    Ty::Result(of, _) | Ty::Option(of) => *of,
                    _ => Ty::Unknown,
                };
                Ok(Out::own(format!("{}?", out.code), ty))
            }
            ExprKind::Unwrap(of) => {
                let out = self.emit_expr(of, None)?;
                let ty = if let Ty::Option(of) = out.ty { *of } else { Ty::Unknown };
                Ok(Out::own(format!("{}.expect(\"line {line}: null\")", out.code), ty))
            }
        }
    }

    /// `expr` as a value of type `want` that whoever takes it owns.
    pub(super) fn emit_into(&mut self, expr: &Expr, want: &Ty) -> Res<String> {
        if let Ty::Option(of) = want {
            if matches!(expr.kind, ExprKind::Null) {
                return Ok("None".into());
            }
            let out = self.emit_expr(expr, Some(of))?;
            return match out.ty {
                Ty::Option(_) | Ty::Unknown => Ok(self.owned(out)),
                _ => Ok(format!("Some({})", self.fit(out, of, expr.line)?)),
            };
        }
        let out = self.emit_expr(expr, Some(want))?;
        self.fit(out, want, expr.line)
    }

    fn fit(&mut self, out: Out, want: &Ty, line: u32) -> Res<String> {
        match (want, &out.ty) {
            // One number for every lane, as NumPy broadcasts.
            (Ty::Lanes(of, _), Ty::Num(got)) if of == got => Ok(format!("Lanes::splat({})", out.code)),
            (Ty::Lanes(..), Ty::IntLit) => Ok(format!("Lanes::splat({})", out.code)),
            (Ty::Mask(_), Ty::Bool) => Ok(format!("Mask::splat({})", out.code)),
            (Ty::Soa(name, Some(_)), Ty::Named(got, _)) if name == got => {
                Ok(format!("{}::splat({})", super::names::columns(name, true), out.code))
            }
            (Ty::Num(a), Ty::Num(b)) if a != b => fail_with(
                line,
                format!("this is {b}, and it goes where {a} is"),
                format!("say so: `{a}(...)`"),
            ),
            (Ty::Num(_), Ty::Bool | Ty::Str | Ty::Option(_) | Ty::Lanes(..) | Ty::Mask(_))
            | (Ty::Bool, Ty::Num(_) | Ty::Str | Ty::Mask(_))
            | (Ty::Str, Ty::Num(_) | Ty::Bool) => {
                fail(line, format!("this is {}, and it goes where {} is", out.ty.show(), want.show()))
            }
            _ => Ok(self.owned(out)),
        }
    }

    pub(super) fn owned(&self, out: Out) -> String {
        match out.view {
            View::Ref if out.ty == Ty::Str => format!("{}.to_string()", out.code),
            View::Ref | View::RefMut if self.env.is_copy(&out.ty) => format!("*{}", out.code),
            _ => out.code,
        }
    }

    pub(super) fn borrowed(&self, out: Out) -> String {
        match out.view {
            View::Ref => out.code,
            View::RefMut => format!("&*{}", out.code),
            View::Place | View::Own => format!("&{}", out.code),
        }
    }

    fn name(&mut self, name: &str, want: Option<&Ty>, line: u32) -> Res<Out> {
        if let Some(local) = self.local(name) {
            let is_ref = matches!(local.view, View::Ref | View::RefMut);
            if is_ref && self.env.is_value(&local.ty) {
                return Ok(Out::place(format!("(*{})", local.rust), local.ty.clone()));
            }
            let view = if is_ref { local.view } else { View::Place };
            return Ok(Out { code: local.rust.clone(), ty: local.ty.clone(), view });
        }
        if let Some(constant) = self.env.consts.get(name) {
            let value = constant.value.clone();
            return match constant.ty.clone() {
                Some(Ty::Str) => Ok(Out { code: name.into(), ty: Ty::Str, view: View::Ref }),
                Some(ty) => Ok(Out::own(name, ty)),
                None if matches!(value.kind, ExprKind::Int(_) | ExprKind::Float(_)) => {
                    Ok(self.number(&value.kind, want))
                }
                None => Ok(Out { code: name.into(), ..self.emit_expr(&value, want)? }),
            };
        }
        if let Some(union) = self.env.variants.get(name) {
            return Ok(Out::own(self.variant_path(union, name), Ty::Named(union.clone(), vec![])));
        }
        match name {
            "Infinity" | "NaN" => {
                let float = match want {
                    Some(Ty::Num(f @ ("f32" | "f64")) | Ty::Lanes(f @ ("f32" | "f64"), _)) => *f,
                    _ => "f64",
                };
                let name = if name == "NaN" { "NAN" } else { "INFINITY" };
                Ok(Out::own(format!("{float}::{name}"), Ty::Num(float)))
            }
            _ if self.env.functions.contains_key(name) => Ok(Out::unknown(snake(name))),
            _ if self.env.imports.contains(name) || name.starts_with(char::is_uppercase) => {
                Ok(Out::unknown(name))
            }
            _ => fail(line, format!("`{name}` is not defined")),
        }
    }

    fn field(&mut self, of: &Expr, name: &str, want: Option<&Ty>, line: u32) -> Res<Out> {
        if let ExprKind::Name(on) = &of.kind
            && self.local(on).is_none()
        {
            if let Some(number) = Ty::number(on) {
                return Ok(Out::own(format!("{number}::{name}"), Ty::Num(number)));
            }
            if self.env.unions.contains_key(on) {
                return self.string(name, Some(&Ty::Named(on.clone(), vec![])), line);
            }
            if on == "Math" {
                return Ok(Out::own(format!("std::f64::consts::{name}"), Ty::Num("f64")));
            }
        }
        // `boxes[i].minX` reads one column, not a whole box.
        if let ExprKind::Index(rows, index) = &of.kind
            && let rows = self.emit_expr(rows, None)?
            && let Ty::Soa(row, size) = &rows.ty
        {
            let ty = self.column(row, name, size.is_some(), line)?;
            let index = self.index_code(index, &rows)?;
            let element = if let Ty::Lanes(of, _) = ty { Ty::Num(of) } else { ty };
            return Ok(Out::place(format!("{}.{}[{index}]", rows.code, snake(name)), element));
        }
        let out = self.emit_expr(of, None)?;
        if name == "length" {
            let code = match &out.ty {
                Ty::Lanes(_, n) | Ty::Fixed(_, n) | Ty::Mask(n) | Ty::Soa(_, Some(n)) => n.show(),
                _ => format!("{}.len()", out.code),
            };
            return Ok(Out::own(code, Ty::Num("usize")));
        }
        let code = format!("{}.{}", out.code, snake(name));
        match &out.ty {
            Ty::Named(class, _) if self.env.structs.contains_key(class) => {
                let field = self.env.structs[class].fields.iter().find(|f| f.name == name);
                match field {
                    Some(field) => Ok(Out::place(code, field.ty.clone())),
                    None => fail(line, format!("{class} has no field `{name}`")),
                }
            }
            Ty::Soa(row, size) => {
                let ty = self.column(row, name, size.is_some(), line)?;
                let ty = match (ty, size) {
                    (Ty::Num(of), Some(n)) => Ty::Lanes(of, n.clone()),
                    (ty, Some(n)) => Ty::Fixed(Box::new(ty), n.clone()),
                    (ty, None) => Ty::Array(Box::new(ty)),
                };
                Ok(Out::place(code, ty))
            }
            Ty::Option(of) => fail_with(
                line,
                format!("this is {} or null", of.show()),
                format!("check it first, or write `?.{name}`"),
            ),
            _ => {
                let ty = want.filter(|_| out.ty == Ty::Unknown).cloned().unwrap_or(Ty::Unknown);
                Ok(Out::place(code, ty))
            }
        }
    }

    fn opt_field(&mut self, of: &Expr, name: &str, line: u32) -> Res<Out> {
        let out = self.emit_expr(of, None)?;
        let Ty::Option(inner) = &out.ty else {
            return fail(line, format!("this is {}, which is never null", out.ty.show()));
        };
        let ty = match &**inner {
            Ty::Named(class, _) => {
                let fields = self.env.structs.get(class).map(|s| s.fields.as_slice());
                fields.unwrap_or_default().iter().find(|f| f.name == name).map(|f| f.ty.clone())
            }
            _ => None,
        };
        let ty = ty.unwrap_or(Ty::Unknown);
        let clone = if self.env.is_copy(&ty) { "" } else { ".clone()" };
        let code = format!("{}.as_ref().map(|it| it.{}{clone})", out.code, snake(name));
        Ok(Out::own(code, Ty::Option(Box::new(ty))))
    }

    pub(super) fn collected(&self, code: String, item: super::iter::Item) -> Out {
        let (ty, view) = item.whole();
        let own = if view == View::Ref { ".cloned()" } else { "" };
        Out::own(format!("{code}{own}.collect::<Vec<{}>>()", rust_ty(&ty)), Ty::Array(Box::new(ty)))
    }
}
