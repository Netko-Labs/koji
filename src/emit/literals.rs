use super::names::{rust_ty, pascal, snake};
use super::{Emit, Out, View};
use crate::ast::{Expr, ExprKind, TemplatePart};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    pub(super) fn new_value(&mut self, ty: &Ty, want: Option<&Ty>, line: u32) -> Res<Out> {
        Ok(match ty {
            Ty::Map(..) | Ty::Set(_) => Out::own(format!("<{}>::default()", rust_ty(ty)), ty.clone()),
            Ty::Named(name, args) if args.is_empty() && matches!(name.as_str(), "Map" | "Set") => match want {
                Some(want @ (Ty::Map(..) | Ty::Set(_))) => return self.new_value(want, None, line),
                _ => return fail_with(line, "nothing says what goes in it", format!("write `new {name}<...>()`")),
            },
            Ty::Named(name, _) if self.env.structs.contains_key(name) => {
                Out::own(format!("{name}::new()"), ty.clone())
            }
            Ty::Named(..) => Out::unknown(format!("<{}>::new()", rust_ty(ty))),
            _ => return fail(line, format!("{} is not a class", ty.show())),
        })
    }

    pub(super) fn number(&self, literal: &ExprKind, want: Option<&Ty>) -> Out {
        let want = match want {
            Some(Ty::Num(n) | Ty::Lanes(n, _)) => Some(*n),
            _ => None,
        };
        let is_float = matches!(want, Some("f32" | "f64"));
        match literal {
            ExprKind::Int(n) if is_float && !n.starts_with("0x") => {
                Out::own(format!("{n}.0"), Ty::Num(want.unwrap_or("f64")))
            }
            ExprKind::Int(n) => Out::own(n.clone(), want.map_or(Ty::IntLit, Ty::Num)),
            ExprKind::Float(n) => {
                Out::own(n.clone(), Ty::Num(want.filter(|_| is_float).unwrap_or("f64")))
            }
            _ => Out::unknown("0"),
        }
    }

    /// A string, or one of a union's names where the union is wanted.
    pub(super) fn string(&self, text: &str, want: Option<&Ty>, line: u32) -> Res<Out> {
        if let Some(Ty::Named(union, _)) = want
            && let Some(variants) = self.env.unions.get(union)
        {
            if self.env.has_variant(union, text) {
                return Ok(Out::own(self.variant_path(union, text), Ty::Named(union.clone(), vec![])));
            }
            let names: Vec<String> = variants.iter().map(|v| format!("'{}'", v.name)).collect();
            return fail_with(
                line,
                format!("'{text}' is not a {union}"),
                format!("it is one of {}", names.join(", ")),
            );
        }
        Ok(Out { code: format!("\"{text}\""), ty: Ty::Str, view: View::Ref })
    }

    pub(super) fn template(&mut self, parts: &[TemplatePart]) -> Res<Out> {
        let (mut format, mut args) = (String::new(), String::new());
        for part in parts {
            match part {
                TemplatePart::Text(text) => {
                    let text = text.replace('{', "{{").replace('}', "}}");
                    format.push_str(&text.replace('"', "\\\"").replace('\n', "\\n"));
                }
                TemplatePart::Code(value) => {
                    let out = self.emit_expr(value, None)?;
                    format.push_str(self.holder(&out.ty));
                    args.push_str(&format!(", {}", out.code));
                }
            }
        }
        Ok(Out::own(format!("format!(\"{format}\"{args})"), Ty::Str))
    }

    /// What prints a value in `format!`: as people read it when it has such a
    /// form, else as a debugger shows it.
    pub(super) fn holder(&self, ty: &Ty) -> &'static str {
        match ty {
            Ty::Num(_) | Ty::IntLit | Ty::Bool | Ty::Str | Ty::Unknown => "{}",
            _ => "{:?}",
        }
    }

    pub(super) fn array(&mut self, items: &[Expr], want: Option<&Ty>) -> Res<Out> {
        if let Some(Ty::Tuple(tys)) = want
            && tys.len() == items.len()
        {
            let parts: Vec<String> =
                items.iter().zip(tys).map(|(e, ty)| self.emit_into(e, ty)).collect::<Res<_>>()?;
            return Ok(Out::own(format!("({},)", parts.join(", ")), Ty::Tuple(tys.clone())));
        }
        let element = match want {
            Some(Ty::Array(of) | Ty::Fixed(of, _)) => Some((**of).clone()),
            Some(Ty::Lanes(of, _)) => Some(Ty::Num(of)),
            _ => None,
        };
        let element = match (element, items.first()) {
            (Some(ty), _) => ty,
            (None, Some(first)) => self.emit_expr(first, None)?.ty,
            (None, None) => Ty::Unknown,
        };
        let parts: Vec<String> =
            items.iter().map(|e| self.emit_into(e, &element)).collect::<Res<_>>()?;
        let list = parts.join(", ");
        Ok(match want {
            Some(ty @ Ty::Lanes(..)) => Out::own(format!("Lanes([{list}])"), ty.clone()),
            Some(ty @ Ty::Fixed(..)) => Out::own(format!("[{list}]"), ty.clone()),
            _ if items.is_empty() => Out::own("Vec::new()", Ty::Array(Box::new(element))),
            _ => Out::own(format!("vec![{list}]"), Ty::Array(Box::new(element))),
        })
    }

    pub(super) fn object(
        &mut self,
        fields: &[(String, Expr)],
        rest: Option<&Expr>,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Out> {
        if let Some(Ty::Soa(row, Some(_))) = want {
            return self.object(fields, rest, Some(&Ty::Named(row.clone(), vec![])), line);
        }
        let Some(Ty::Named(name, args)) = want else {
            return fail_with(
                line,
                "nothing here says what type this object is",
                "name it, `Box({ ... })`, or give the variable a type",
            );
        };
        let Some(known) = self.env.structs.get(name).map(|s| s.fields.clone()) else {
            let parts: Vec<String> = fields
                .iter()
                .map(|(f, e)| Ok(format!("{}: {}", snake(f), self.emit_into(e, &Ty::Unknown)?)))
                .collect::<Res<_>>()?;
            return Ok(Out::own(format!("{name} {{ {} }}", parts.join(", ")), want.cloned().unwrap_or(Ty::Unknown)));
        };
        let code = self.fields(name, &known, fields, rest, line)?;
        Ok(Out::own(format!("{name} {code}"), Ty::Named(name.clone(), args.clone())))
    }

    /// `Circle({ r: 2 })`: a variant that carries fields.
    pub(super) fn variant(&mut self, union: &str, name: &str, fields: &[(String, Expr)], line: u32) -> Res<Out> {
        let known = self.env.unions[union].iter().find(|v| v.name == name).cloned();
        let known = known.map(|v| v.fields).unwrap_or_default();
        let code = self.fields(name, &known, fields, None, line)?;
        Ok(Out::own(format!("{union}::{} {code}", pascal(name)), Ty::Named(union.into(), vec![])))
    }

    fn fields(
        &mut self,
        of: &str,
        known: &[crate::ast::Field],
        given: &[(String, Expr)],
        rest: Option<&Expr>,
        line: u32,
    ) -> Res<String> {
        if let Some((name, value)) = given.iter().find(|(n, _)| known.iter().all(|f| f.name != *n)) {
            return fail(value.line, format!("{of} has no field `{name}`"));
        }
        let (mut parts, mut missing) = (Vec::new(), Vec::new());
        for field in known {
            let value = given.iter().find(|(name, _)| *name == field.name).map(|(_, value)| value);
            match (value, &field.default) {
                (Some(value), _) => {
                    parts.push(format!("{}: {}", snake(&field.name), self.emit_into(value, &field.ty)?));
                }
                (None, _) if rest.is_some() => {}
                (None, Some(default)) => {
                    parts.push(format!("{}: {}", snake(&field.name), self.emit_into(default, &field.ty)?));
                }
                (None, None) => missing.push(format!("`{}`", field.name)),
            }
        }
        if !missing.is_empty() {
            return fail(line, format!("{of} also needs {}", missing.join(", ")));
        }
        if let Some(rest) = rest {
            let out = self.emit_expr(rest, None)?;
            let copied = if self.env.is_copy(&out.ty) || out.view == View::Own { "" } else { ".clone()" };
            let star = if self.env.is_copy(&out.ty) && matches!(out.view, View::Ref | View::RefMut) { "*" } else { "" };
            parts.push(format!("..{star}{}{copied}", out.code));
        }
        Ok(format!("{{ {} }}", parts.join(", ")))
    }
}
