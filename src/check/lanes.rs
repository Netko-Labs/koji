//! Numbers side by side, and structs kept by column.

use super::unify::VarKind;
use super::{Checker, Shape};
use crate::ast;
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::{Size, Ty};

impl Checker<'_> {
    /// `mask ? a : b`, lane by lane.
    pub fn pick(
        &mut self,
        mask: Expr,
        n: Size,
        a: &ast::Expr,
        b: &ast::Expr,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let want = want.map(|w| self.bare(w)).filter(|w| matches!(w, Ty::Lanes(..) | Ty::Mask(_)));
        let a = self.expr(a, want.as_ref())?;
        let hint = want.clone().unwrap_or_else(|| a.ty.clone());
        let b = self.expr(b, Some(&hint))?;
        let ty = match want {
            Some(ty) => ty,
            None => match self.join(&a.ty, &b.ty) {
                Some(ty @ (Ty::Lanes(..) | Ty::Mask(_))) => ty,
                Some(ty) => match self.find(&ty) {
                    Ty::Num(name) => Ty::Lanes(name, n.clone()),
                    Ty::Bool => Ty::Mask(n.clone()),
                    Ty::Var(id) if self.vars[id].kind != VarKind::Any => {
                        return fail_with(
                            line,
                            "nothing says what number is in each lane",
                            "write it: `const xs: u32[8] = mask ? 1 : 0`",
                        );
                    }
                    ty => return fail(line, format!("{} does not go in lanes", ty.show())),
                },
                None => return self.mismatch(&b.ty, &a.ty, line),
            },
        };
        let (Ty::Lanes(_, m) | Ty::Mask(m)) = &ty else { return self.mismatch(&ty, &a.ty, line) };
        if *m != n {
            return fail(
                line,
                format!("the condition has {} lanes and this has {}", n.show(), m.show()),
            );
        }
        let (a, b) = (self.coerce(a, &ty)?, self.coerce(b, &ty)?);
        let mask = self.own(mask);
        Ok(Expr::new(Kind::Op("select", vec![mask, a, b]), ty, line))
    }

    /// A row of a `soa`, read out of each column. One bounds check is enough.
    pub fn row(&mut self, place: Expr, at: Expr, check: bool, line: u32) -> Res<Expr> {
        let Ty::Soa(row, _) = self.find(&place.ty) else {
            return fail(line, "this has no rows");
        };
        let at = self.hold(at);
        let mut parts = Vec::new();
        for (i, column) in self.columns(&place, line)?.into_iter().enumerate() {
            let cell = self.cell(column, at.clone(), check && i == 0, line);
            parts.push(self.own(cell));
        }
        Ok(Expr::new(Kind::Struct(parts), *row, line))
    }

    /// Each column of a `soa`, as a place.
    pub fn columns(&mut self, place: &Expr, line: u32) -> Res<Vec<Expr>> {
        let ty = place.ty.clone();
        let Some(Shape::Struct(fields)) = self.shape(&ty, line)? else {
            return fail(line, "this has no columns");
        };
        let column = |(i, (_, ty)): (usize, (String, Ty))| {
            Expr::new(Kind::Field(place.clone().boxed(), i), ty, line)
        };
        Ok(fields.into_iter().enumerate().map(column).collect())
    }

    pub fn cell(&self, column: Expr, at: Expr, check: bool, line: u32) -> Expr {
        let ty = match self.find(&column.ty) {
            Ty::Array(of) | Ty::Fixed(of, _) => *of,
            Ty::Lanes(name, _) => Ty::Num(name),
            _ => Ty::Bool,
        };
        Expr::new(Kind::Index(column.boxed(), at.boxed(), check), ty, line)
    }

    /// `boxes[3] = box`, a field at a time.
    pub fn assign_row(
        &mut self,
        on: &ast::Expr,
        at: &ast::Expr,
        value: Expr,
        line: u32,
    ) -> Res<()> {
        let place = self.expr(on, None)?;
        self.check_mutable(&place)?;
        let Ty::Soa(row, _) = self.find(&place.ty) else {
            return fail(line, "this has no rows");
        };
        let value = self.coerce(value, &row)?;
        let value = self.hold(value);
        let place = self.hold_mut(place);
        let (at, check) = self.position(&place, at, line)?;
        let at = self.hold(at);
        for (i, column) in self.columns(&place, line)?.into_iter().enumerate() {
            let kind = Kind::Field(value.clone().boxed(), i);
            let cell = self.cell(column, at.clone(), check && i == 0, line);
            let new = Expr::new(kind, cell.ty.clone(), line);
            let new = self.moved(new);
            self.emit(Stmt::Assign(cell, new));
        }
        Ok(())
    }

    /// The same row everywhere.
    pub fn every_row(&mut self, e: Expr, to: &Ty) -> Res<Expr> {
        let line = e.line;
        let held = self.hold(e);
        let Some(Shape::Struct(columns)) = self.shape(to, line)? else {
            return fail(line, "this has no columns");
        };
        let mut parts = Vec::new();
        for (i, (name, column)) in columns.into_iter().enumerate() {
            let one = match &held.kind {
                Kind::Struct(parts) => parts[i].clone(),
                _ => self.field_of(held.clone(), &name, line)?,
            };
            parts.push(self.coerce(one, &column)?);
        }
        Ok(Expr::new(Kind::Struct(parts), to.clone(), line))
    }

    /// `[a, b]` into columns.
    pub fn soa_list(&mut self, items: &[ast::Expr], ty: &Ty, line: u32) -> Res<Expr> {
        let Ty::Soa(row, size) = ty else { return fail(line, "this has no columns") };
        if let Some(Size::Is(n)) = size
            && *n != items.len()
        {
            return fail(line, format!("{} values for {n} rows", items.len()));
        }
        if items.is_empty() {
            return Ok(Expr::new(Kind::Zero, ty.clone(), line));
        }
        let mut rows = Vec::new();
        for item in items {
            let value = self.value(item, row)?;
            rows.push(self.hold(value));
        }
        let Some(Shape::Struct(columns)) = self.shape(ty, line)? else {
            return fail(line, "this has no columns");
        };
        let mut parts = Vec::new();
        for (i, (_, column)) in columns.into_iter().enumerate() {
            let mut cells = Vec::new();
            for held in &rows {
                let of = self.shape(row, line)?;
                let Some(Shape::Struct(fields)) = of else { continue };
                let cell =
                    Expr::new(Kind::Field(held.clone().boxed(), i), fields[i].1.clone(), line);
                cells.push(self.moved(cell));
            }
            parts.push(Expr::new(Kind::List(cells), column, line));
        }
        Ok(Expr::new(Kind::Struct(parts), ty.clone(), line))
    }

    /// Like `hold`, for a place about to change.
    pub fn hold_mut(&mut self, e: Expr) -> Expr {
        let line = e.line;
        if super::places::steady(&e) {
            return e;
        }
        let value = self.borrow_mut(e);
        let local = self.local("", value.ty.clone(), false, line);
        self.emit(Stmt::Let(local, value));
        self.local_place(local, line)
    }
}
