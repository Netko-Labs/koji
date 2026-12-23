//! What a type is made of, once its type arguments are known.

use std::collections::HashMap;

use super::Checker;
use crate::diag::{Res, fail_with};
use crate::types::{Size, Ty};

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Struct(Vec<(String, Ty)>),
    /// One of several, and what each carries.
    Enum(Vec<(String, Vec<(String, Ty)>)>),
}

impl Shape {
    pub fn all(&self) -> Vec<&Ty> {
        match self {
            Shape::Struct(fields) => fields.iter().map(|(_, ty)| ty).collect(),
            Shape::Enum(variants) => {
                variants.iter().flat_map(|(_, fields)| fields.iter().map(|(_, ty)| ty)).collect()
            }
        }
    }
}

impl super::Checked {
    /// Whether a value of this type looks at something that is somewhere else.
    pub fn sees(&self, ty: &Ty) -> bool {
        match ty {
            Ty::View(_) | Ty::MutRef(_) | Ty::Closure(_) => true,
            Ty::Option(of) => self.sees(of),
            Ty::Result(a, b) => self.sees(a) || self.sees(b),
            Ty::Tuple(all) => all.iter().any(|ty| self.sees(ty)),
            _ => false,
        }
    }
}

/// `null` and a value, or a value and why there is none.
pub const SOME: usize = 1;
pub const OK: usize = 0;
pub const ERR: usize = 1;

impl Checker<'_> {
    pub fn shape(&mut self, ty: &Ty, line: u32) -> Res<Option<Shape>> {
        let ty = self.settled(ty);
        if let Some(shape) = self.shapes.get(&ty) {
            return Ok(Some(shape.clone()));
        }
        let one = |ty: &Ty| vec![("it".to_string(), ty.clone())];
        let shape = match &ty {
            Ty::Tuple(all) => {
                let fields = all.iter().enumerate().map(|(i, t)| (i.to_string(), t.clone()));
                Shape::Struct(fields.collect())
            }
            Ty::Option(of) => Shape::Enum(vec![("null".into(), vec![]), ("it".into(), one(of))]),
            Ty::Result(of, err) => Shape::Enum(vec![("ok".into(), one(of)), ("err".into(), one(err))]),
            Ty::Soa(row, size) => {
                let Some(Shape::Struct(fields)) = self.shape(row, line)? else { return Ok(None) };
                let column = |ty: Ty| match (size, ty) {
                    (None, ty) => Ty::Array(ty.boxed()),
                    (Some(n), Ty::Num(name)) => Ty::Lanes(name, n.clone()),
                    (Some(n), Ty::Bool) => Ty::Mask(n.clone()),
                    (Some(n), ty) => Ty::Fixed(ty.boxed(), n.clone()),
                };
                Shape::Struct(fields.into_iter().map(|(name, ty)| (name, column(ty))).collect())
            }
            Ty::Named(key, args) => {
                if let Some(decl) = self.structs.get(key).cloned() {
                    let names = decl.ast.generics.iter().map(|(name, _)| name.clone());
                    let subst: HashMap<_, _> = names.zip(args.iter().cloned()).collect();
                    let fields = self.elsewhere(decl.module, subst, |s| s.fields(&decl.ast.fields, line))?;
                    Shape::Struct(fields)
                } else if let Some(decl) = self.unions.get(key).cloned() {
                    let variants = self.elsewhere(decl.module, HashMap::new(), |s| {
                        let each = decl.variants.iter();
                        each.map(|v| Ok((v.name.clone(), s.fields(&v.fields, line)?))).collect()
                    })?;
                    Shape::Enum(variants)
                } else {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        };
        if !has_var(&ty) {
            self.shapes.insert(ty, shape.clone());
        }
        Ok(Some(shape))
    }

    fn fields(&mut self, fields: &[crate::ast::Field], line: u32) -> Res<Vec<(String, Ty)>> {
        fields.iter().map(|f| Ok((f.name.clone(), self.resolve(&f.ty, line)?))).collect()
    }

    /// Makes sure the code generator will find the shape of everything in `ty`.
    pub fn reach(&mut self, ty: &Ty, line: u32, inside: &mut Vec<Ty>) -> Res<()> {
        match ty {
            Ty::Array(of) | Ty::View(of) | Ty::MutRef(of) => {
                // What is behind a pointer may hold more of the same.
                if !self.reached.contains(of) {
                    self.reach(of, line, &mut Vec::new())?;
                }
            }
            Ty::Fixed(of, _) => self.reach(of, line, inside)?,
            _ => {}
        }
        if inside.contains(ty) {
            return fail_with(
                line,
                format!("{} holds itself, so it would never end", ty.show()),
                "keep the inner one in an array",
            );
        }
        if !self.reached.insert(ty.clone()) {
            return Ok(());
        }
        if let Some(shape) = self.shape(ty, line)? {
            inside.push(ty.clone());
            for part in shape.all() {
                self.reach(part, line, inside)?;
            }
            inside.pop();
        }
        Ok(())
    }

    /// Copied bit for bit, and nothing to give back when it goes.
    pub fn is_copy(&mut self, ty: &Ty) -> bool {
        match self.find(ty) {
            Ty::Str | Ty::Array(_) | Ty::MutRef(_) | Ty::Fn(..) | Ty::Soa(_, None) => false,
            Ty::Fixed(of, _) => self.is_copy(&of),
            ty @ (Ty::Named(..) | Ty::Option(_) | Ty::Result(..) | Ty::Tuple(_) | Ty::Soa(..)) => {
                // A type that holds itself is refused elsewhere.
                if self.copying.contains(&ty) {
                    return true;
                }
                let shape = self.shape(&ty, 0);
                self.copying.push(ty);
                let copy = match shape {
                    Ok(Some(shape)) => shape.all().into_iter().all(|t| self.is_copy(t)),
                    _ => false,
                };
                self.copying.pop();
                copy
            }
            Ty::Var(id) => self.vars[id].kind != super::unify::VarKind::Any,
            _ => true,
        }
    }
}

fn has_var(ty: &Ty) -> bool {
    match ty {
        Ty::Var(_) => true,
        Ty::Array(a) | Ty::Option(a) | Ty::View(a) | Ty::MutRef(a) | Ty::Fixed(a, _) | Ty::Soa(a, _) => {
            has_var(a)
        }
        Ty::Result(a, b) => has_var(a) || has_var(b),
        Ty::Named(_, all) | Ty::Tuple(all) => all.iter().any(has_var),
        _ => false,
    }
}

/// How many a type of fixed length holds.
pub(crate) fn fixed_len(ty: &Ty) -> Option<usize> {
    match ty {
        Ty::Fixed(_, Size::Is(n)) | Ty::Lanes(_, Size::Is(n)) | Ty::Mask(Size::Is(n)) => Some(*n),
        Ty::Soa(_, Some(Size::Is(n))) => Some(*n),
        _ => None,
    }
}
