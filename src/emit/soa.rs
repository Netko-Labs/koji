use std::collections::BTreeSet;

use super::names::{columns, rust_ty, snake};
use super::{Emit, Out};
use crate::ast::{Expr, ExprKind, Field};
use crate::diag::{Res, fail};
use crate::types::Ty;

impl Emit {
    /// An index as the `usize` Rust wants: from the end when it is negative,
    /// and unchecked when it is a lane of something as long.
    pub(super) fn index_code(&mut self, index: &Expr, of: &Out) -> Res<String> {
        if let ExprKind::Neg(back) = &index.kind
            && matches!(back.kind, ExprKind::Int(_))
        {
            let back = self.emit_expr(back, None)?.code;
            return Ok(format!("{}.len() - {back}", of.code));
        }
        let out = self.emit_expr(index, None)?;
        match &out.ty {
            Ty::Num("usize") | Ty::IntLit | Ty::Unknown => Ok(out.code),
            Ty::Lane(_) => Ok(format!("{}.index()", out.code)),
            Ty::Num(_) if !out.ty.is_float() => Ok(format!("{} as usize", out.code)),
            ty => fail(index.line, format!("an index is a whole number, and this is {}", ty.show())),
        }
    }

    pub(super) fn index(&mut self, of: &Expr, index: &Expr, line: u32) -> Res<Out> {
        let rows = self.emit_expr(of, None)?;
        match rows.ty.clone() {
            Ty::Map(key, value) => {
                let key = self.emit_expr(index, Some(&key))?;
                let key = self.borrowed(key);
                Ok(Out::place(format!("{}[{key}]", rows.code), *value))
            }
            Ty::Tuple(tys) => match &index.kind {
                ExprKind::Int(n) if n.parse::<usize>().is_ok_and(|n| n < tys.len()) => {
                    let ty = tys[n.parse::<usize>().unwrap_or(0)].clone();
                    Ok(Out::place(format!("{}.{n}", rows.code), ty))
                }
                _ => fail(line, format!("this has {} parts, picked by number", tys.len())),
            },
            Ty::Soa(row, _) => {
                let code = self.index_code(index, &rows)?;
                Ok(Out::own(format!("{}.get({code})", rows.code), Ty::Named(row, vec![])))
            }
            Ty::Named(..) | Ty::Unknown => {
                let code = self.index_code(index, &rows)?;
                Ok(Out::place(format!("{}[{code}]", rows.code), Ty::Unknown))
            }
            ty => {
                let Some(element) = self.element(&ty) else {
                    return fail(line, format!("{} has no elements", ty.show()));
                };
                let code = self.index_code(index, &rows)?;
                Ok(Out::place(format!("{}[{code}]", rows.code), element))
            }
        }
    }

    pub(super) fn slice(&mut self, of: &Expr, from: Option<&Expr>, to: Option<&Expr>) -> Res<Out> {
        let of = self.emit_expr(of, None)?;
        let from = from.map(|e| self.index_code(e, &of)).transpose()?.unwrap_or_default();
        let to = to.map(|e| self.index_code(e, &of)).transpose()?.unwrap_or_default();
        let ty = match &of.ty {
            Ty::Fixed(e, _) => Ty::Array(e.clone()),
            Ty::Lanes(e, _) => Ty::Array(Box::new(Ty::Num(e))),
            ty => ty.clone(),
        };
        let of = if matches!(of.ty, Ty::Lanes(..)) { format!("{}.0", of.code) } else { of.code };
        Ok(Out::place(format!("{of}[{from}..{to}]"), ty))
    }

    pub(super) fn assign(&mut self, target: &Expr, op: &'static str, value: &Expr) -> Res<String> {
        if let ExprKind::Index(of, index) = &target.kind {
            let rows = self.emit_expr(of, None)?;
            if let Ty::Soa(row, _) = &rows.ty {
                let index = self.index_code(index, &rows)?;
                let value = self.emit_into(value, &Ty::Named(row.clone(), vec![]))?;
                return Ok(format!("{}.put({index}, {value})", rows.code));
            }
        }
        if let ExprKind::Name(name) = &target.kind
            && let Some(local) = self.local(name).cloned()
        {
            if !local.mutable {
                return fail(target.line, format!("`{name}` is a const; declare it with `let` to change it"));
            }
            if local.ty == Ty::IntLit {
                let out = self.emit_expr(value, None)?;
                if matches!(out.ty, Ty::Num(_)) {
                    self.scopes.iter_mut().rev().find_map(|s| s.get_mut(name)).expect("found above").ty = out.ty;
                }
            }
        }
        let place = self.emit_expr(target, None)?;
        let shifts = matches!(op, "<<=" | ">>=");
        let value = if place.ty == Ty::Str && op == "+=" {
            let more = self.emit_expr(value, None)?;
            return Ok(format!("{}.push_str({})", place.code, self.borrowed(more)));
        } else if shifts {
            self.emit_expr(value, None)?.code
        } else {
            self.emit_into(value, &place.ty)?
        };
        let value = super::ops::bare(&value).to_string();
        // Lanes have no `+=` of their own.
        if let (Ty::Lanes(..), Some(op)) = (&place.ty, op.strip_suffix('=').filter(|o| !o.is_empty())) {
            return Ok(format!("{0} = {0} {op} {value}", place.code));
        }
        let star = if place.view == super::View::RefMut { "*" } else { "" };
        Ok(format!("{star}{} {op} {value}", place.code))
    }

    /// The type one row has in a column.
    pub(super) fn column(&self, row: &str, name: &str, _fixed: bool, line: u32) -> Res<Ty> {
        let fields = self.env.structs.get(row).map(|s| s.fields.as_slice()).unwrap_or_default();
        match fields.iter().find(|f| f.name == name) {
            Some(field) => Ok(field.ty.clone()),
            None => fail(line, format!("{row} has no field `{name}`")),
        }
    }

    /// The structs of columns behind each `soa` the file names.
    pub(super) fn soa_types(&mut self) -> Res<()> {
        let text: String = self.lines.iter().map(|(text, _)| text.as_str()).collect();
        let mut names: BTreeSet<String> = self.env.structs.keys().cloned().collect();
        names.retain(|name| text.contains(&columns(name, true)) || text.contains(&columns(name, false)));
        for name in names {
            let fields = self.env.structs[&name].fields.clone();
            if text.contains(&columns(&name, true)) {
                self.fixed_columns(&name, &fields);
            }
            if text.contains(&columns(&name, false)) {
                self.growing_columns(&name, &fields);
            }
        }
        Ok(())
    }

    fn fixed_columns(&mut self, name: &str, fields: &[Field]) {
        let all = columns(name, true);
        let per = |f: &dyn Fn(&str, &Ty) -> String, glue: &str| {
            fields.iter().map(|field| f(&snake(&field.name), &field.ty)).collect::<Vec<_>>().join(glue)
        };
        let held = per(&|n, ty| match ty {
            Ty::Num(num) => format!("    {n}: Lanes<{num}, N>,"),
            ty => format!("    {n}: [{}; N],", rust_ty(ty)),
        }, "\n");
        let splat = per(&|n, ty| match ty {
            Ty::Num(_) => format!("{n}: Lanes::splat(row.{n})"),
            _ => format!("{n}: [row.{n}; N]"),
        }, ", ");
        let get = per(&|n, _| format!("{n}: self.{n}[at]"), ", ");
        let put = per(&|n, _| format!("        self.{n}[at] = row.{n};"), "\n");
        self.line(0, format!(
            "/// `N` of {name}, each field in lanes of its own.\n\
             #[derive(Clone, Copy, Debug, PartialEq)]\nstruct {all}<const N: usize> {{\n{held}\n}}\n\n\
             #[allow(dead_code)]\nimpl<const N: usize> {all}<N> {{\n    \
             #[inline(always)]\n    const fn splat(row: {name}) -> Self {{\n        Self {{ {splat} }}\n    }}\n\n    \
             #[inline(always)]\n    fn get(&self, at: usize) -> {name} {{\n        {name} {{ {get} }}\n    }}\n\n    \
             #[inline(always)]\n    fn put(&mut self, at: usize, row: {name}) {{\n{put}\n    }}\n}}\n"
        ));
    }

    fn growing_columns(&mut self, name: &str, fields: &[Field]) {
        let all = columns(name, false);
        let per = |f: &dyn Fn(&str, &Ty) -> String, glue: &str| {
            fields.iter().map(|field| f(&snake(&field.name), &field.ty)).collect::<Vec<_>>().join(glue)
        };
        let held = per(&|n, ty| format!("    {n}: Vec<{}>,", rust_ty(ty)), "\n");
        let get = per(&|n, _| format!("{n}: self.{n}[at].clone()"), ", ");
        let put = per(&|n, _| format!("        self.{n}[at] = row.{n};"), "\n");
        let push = per(&|n, _| format!("        self.{n}.push(row.{n});"), "\n");
        let clear = per(&|n, _| format!("        self.{n}.clear();"), "\n");
        let first = fields.first().map_or(String::new(), |f| snake(&f.name));
        self.line(0, format!(
            "/// Any number of {name}, each field in an array of its own.\n\
             #[derive(Clone, Debug, Default, PartialEq)]\nstruct {all} {{\n{held}\n}}\n\n\
             #[allow(dead_code)]\nimpl {all} {{\n    \
             fn len(&self) -> usize {{\n        self.{first}.len()\n    }}\n\n    \
             fn get(&self, at: usize) -> {name} {{\n        {name} {{ {get} }}\n    }}\n\n    \
             fn put(&mut self, at: usize, row: {name}) {{\n{put}\n    }}\n\n    \
             fn push(&mut self, row: {name}) {{\n{push}\n    }}\n\n    \
             fn clear(&mut self) {{\n{clear}\n    }}\n\n    \
             fn iter(&self) -> impl DoubleEndedIterator<Item = {name}> + ExactSizeIterator + '_ {{\n        (0..self.len()).map(|at| self.get(at))\n    }}\n}}\n"
        ));
    }
}
