//! Places, and turning them into values: copied, cloned, moved or borrowed.

use super::shapes::fixed_len;
use super::{Binding, Checker};
use crate::ast::{self, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Local, Stmt};
use crate::types::{Size, Ty};

impl Checker<'_> {
    /// Looks through a borrow, so nobody after has to.
    pub fn through(&self, e: Expr) -> Expr {
        match self.find(&e.ty) {
            Ty::View(of) | Ty::MutRef(of) => {
                let line = e.line;
                // A borrow just made is the place it was made of.
                match e.kind {
                    Kind::Borrow(place) | Kind::BorrowMut(place) => *place,
                    _ => Expr::new(Kind::Deref(e.boxed()), *of, line),
                }
            }
            _ => e,
        }
    }

    pub fn local_place(&self, id: usize, line: u32) -> Expr {
        self.through(Expr::new(Kind::Local(id), self.f.locals[id].ty.clone(), line))
    }

    pub fn place(&self, e: Expr) -> Expr {
        if e.is_place() {
            return e;
        }
        let (ty, line) = (e.ty.clone(), e.line);
        self.through(Expr::new(Kind::Temp(e.boxed()), ty, line))
    }

    /// A value of its own: what is in a place is copied or cloned.
    pub fn own(&mut self, e: Expr) -> Expr {
        if !e.is_place() {
            return e;
        }
        let (ty, line) = (e.ty.clone(), e.line);
        // A temporary is nobody's yet.
        if let Kind::Temp(value) = e.kind {
            return *value;
        }
        let copy = self.is_copy(&ty);
        let kind = if copy { Kind::Copy(e.boxed()) } else { Kind::Clone(e.boxed()) };
        Expr::new(kind, ty, line)
    }

    /// `own`, except that a local at the end of its life is handed over.
    pub fn take(&mut self, e: Expr) -> Expr {
        match e.kind {
            Kind::Local(_) if !self.is_copy(&e.ty) => self.moved(e),
            _ => self.own(e),
        }
    }

    pub fn moved(&mut self, e: Expr) -> Expr {
        if !e.is_place() {
            return e;
        }
        let (ty, line) = (e.ty.clone(), e.line);
        let kind = if self.is_copy(&ty) { Kind::Copy(e.boxed()) } else { Kind::Move(e.boxed()) };
        Expr::new(kind, ty, line)
    }

    pub fn borrow(&self, e: Expr) -> Expr {
        let place = self.place(e);
        let (ty, line) = (Ty::View(place.ty.clone().boxed()), place.line);
        Expr::new(Kind::Borrow(place.boxed()), ty, line)
    }

    pub fn borrow_mut(&self, e: Expr) -> Expr {
        let place = self.place(e);
        let (ty, line) = (Ty::MutRef(place.ty.clone().boxed()), place.line);
        Expr::new(Kind::BorrowMut(place.boxed()), ty, line)
    }

    /// Something cheap to name twice: a value goes into a local of its own, a
    /// place that takes work to find is borrowed once.
    pub fn hold(&mut self, e: Expr) -> Expr {
        let line = e.line;
        if steady(&e) {
            return e;
        }
        let value = match e {
            e if !e.is_place() || self.is_copy(&e.ty) => self.own(e),
            Expr { kind: Kind::Temp(value), .. } => *value,
            e => self.borrow(e),
        };
        let local = self.local("", value.ty.clone(), false, line);
        self.emit(Stmt::Let(local, value));
        self.local_place(local, line)
    }

    pub fn check_mutable(&self, place: &Expr) -> Res<()> {
        check_mutable(place, &self.f.locals)
    }

    pub fn name(&mut self, name: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        match self.find_name(name).cloned() {
            Some(Binding::Local(id)) => return Ok(self.local_place(id, line)),
            Some(Binding::Narrowed(place, _)) => return Ok(Expr { line, ..place }),
            Some(Binding::Literal(value)) => return self.expr(&value, want),
            None => {}
        }
        match name {
            "Infinity" | "NaN" => {
                let ty = self.float_ty(want);
                let value = if name == "NaN" { f64::NAN } else { f64::INFINITY };
                return Ok(Expr::new(Kind::Float(value), ty, line));
            }
            _ => {}
        }
        let Some(key) = self.lookup(name) else {
            return fail(line, format!("`{name}` is not defined"));
        };
        if self.consts.contains_key(&key) {
            return self.constant(&key, want, line);
        }
        if self.funs.contains_key(&key) {
            return fail_with(line, format!("`{name}` is a function"), format!("call it: `{name}(...)`"));
        }
        fail_with(line, format!("`{name}` is a type"), format!("make one with `{name}({{ ... }})`"))
    }

    pub fn field(&mut self, on: &ast::Expr, name: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        if let ExprKind::Name(owner) = &on.kind
            && self.find_name(owner).is_none()
            && let Some(constant) = self.number_constant(owner, name, want, line)
        {
            return Ok(constant);
        }
        let of = self.expr(on, None)?;
        self.field_of(of, name, line)
    }

    pub fn field_of(&mut self, of: Expr, name: &str, line: u32) -> Res<Expr> {
        let ty = self.known(&of.ty, line)?;
        if let (Kind::Struct(parts), Some(super::Shape::Struct(fields))) = (&of.kind, self.shape(&ty, line)?)
            && parts.iter().all(|part| matches!(part.kind, Kind::Copy(_)))
            && let Some(at) = fields.iter().position(|(field, _)| field == name)
        {
            return Ok(parts[at].clone());
        }
        if name == "length" {
            if let Some(n) = fixed_len(&ty) {
                return Ok(Expr::new(Kind::Int(n as i128), Ty::Num("usize"), line));
            }
            if matches!(ty, Ty::Array(_) | Ty::Str | Ty::Soa(_, None)) {
                return Ok(self.length(of, line));
            }
        }
        match &ty {
            Ty::Option(inner) => {
                return fail_with(
                    line,
                    format!("this may be null, and `.{name}` is on {}", inner.show()),
                    format!("write `?.{name}`, or check it with `if (const x = ...)`"),
                );
            }
            Ty::Result(..) => return self.mismatch(&ty, &Ty::Never, line),
            _ => {}
        }
        if let Some(super::Shape::Struct(fields)) = self.shape(&ty, line)?
            && let Some(at) = fields.iter().position(|(field, _)| field == name)
        {
            let place = self.place(of);
            let field = Expr::new(Kind::Field(place.boxed(), at), fields[at].1.clone(), line);
            return Ok(self.through(field));
        }
        // `map.size` is a method that takes nothing and reads like a field.
        if matches!(name, "size" | "length") && self.method_key(&ty, name).is_some() {
            return self.method(of, name, &[], None, line);
        }
        let shown = self.settled(&ty).show();
        if self.method_key(&ty, name).is_some() {
            return fail_with(line, format!("`{name}` is a method of {shown}"), format!("call it: `.{name}()`"));
        }
        fail(line, format!("{shown} has no field `{name}`"))
    }

    pub fn length(&mut self, of: Expr, line: u32) -> Expr {
        let mut place = self.place(of);
        if let Ty::Soa(_, None) = self.find(&place.ty)
            && let Ok(Some(super::Shape::Struct(fields))) = self.shape(&place.ty.clone(), line)
        {
            place = Expr::new(Kind::Field(place.boxed(), 0), fields[0].1.clone(), line);
        }
        let view = self.borrow(place);
        Expr::new(Kind::Op("length", vec![view]), Ty::Num("usize"), line)
    }

    /// `xs[i]`, and `xs[-1]` for the last.
    pub fn index(&mut self, on: &ast::Expr, at: &ast::Expr, line: u32) -> Res<Expr> {
        let of = self.expr(on, None)?;
        let ty = self.known(&of.ty, line)?;
        let element = match &ty {
            Ty::Array(of) | Ty::Fixed(of, _) => (**of).clone(),
            Ty::Lanes(name, _) => Ty::Num(name),
            Ty::Mask(_) => Ty::Bool,
            Ty::Soa(row, _) => (**row).clone(),
            Ty::Tuple(all) => {
                let Some(i) = self.const_int(at).and_then(|i| usize::try_from(i).ok()).filter(|i| *i < all.len())
                else {
                    return fail(line, format!("{} is indexed by a number below {}", ty.show(), all.len()));
                };
                let place = self.place(of);
                return Ok(self.through(Expr::new(Kind::Field(place.boxed(), i), all[i].clone(), line)));
            }
            Ty::Str => {
                return fail_with(
                    line,
                    "a string has no letters by number: they differ in length",
                    "write `text.bytes()[i]`, or `for (const c of text)`",
                );
            }
            other => {
                let help = "a Map answers `.get(key)`";
                return fail_with(line, format!("{} has nothing to index", other.show()), help);
            }
        };
        let place = self.place(of);
        let place = if steady(&place) { place } else { self.hold(place) };
        let (at, check) = self.position(&place, at, line)?;
        if let Ty::Soa(..) = ty {
            return self.row(place, at, check, line);
        }
        let item = Expr::new(Kind::Index(place.boxed(), at.boxed(), check), element, line);
        Ok(self.through(item))
    }

    /// An index as a `usize`, and whether it has yet to be checked.
    pub fn position(&mut self, of: &Expr, at: &ast::Expr, line: u32) -> Res<(Expr, bool)> {
        let usize = Ty::Num("usize");
        let fixed = fixed_len(&self.find(&of.ty));
        if let ExprKind::Neg(back) = &at.kind
            && let Some(n) = self.const_int(back)
        {
            let length = match fixed {
                Some(n) => Expr::new(Kind::Int(n as i128), usize.clone(), line),
                None => self.length(of.clone(), line),
            };
            let back = Expr::new(Kind::Int(n), usize.clone(), line);
            let kind = Kind::Binary("raw-", length.boxed(), back.boxed());
            return Ok((Expr::new(kind, usize, line), true));
        }
        let at = self.expr(at, Some(&usize))?;
        let ty = self.find(&at.ty);
        if let Ty::Lane(Size::Is(n)) = ty {
            let known = fixed.is_some_and(|len| n <= len);
            let at = self.own(at);
            return Ok((Expr::new(Kind::Convert(at.boxed()), usize, line), !known));
        }
        if !self.is_int(&ty) {
            return fail(line, format!("an index is a whole number, and this is {}", ty.show()));
        }
        let at = self.own(at);
        if let Ty::Var(_) = ty {
            self.unify(&ty, &usize);
            return Ok((at, true));
        }
        let at = if ty == usize { at } else { Expr::new(Kind::Convert(at.boxed()), usize, line) };
        Ok((at, true))
    }
}

/// Whether a person may change this place, or why not.
pub(crate) fn check_mutable(place: &Expr, locals: &[Local]) -> Res<()> {
    let line = place.line;
    let refuse = |local: &Local| {
        fail_with(
            line,
            format!("`{}` is a const, and this changes it", local.name),
            "declare it with `let` to change it",
        )
    };
    match &place.kind {
        Kind::Field(of, _) | Kind::Index(of, ..) | Kind::Payload(of, ..) => {
            check_mutable(&Expr { line, ..(**of).clone() }, locals)
        }
        Kind::Deref(of) => match &of.kind {
            Kind::Local(id) => {
                let local = &locals[*id];
                if matches!(local.ty, Ty::MutRef(_)) || local.name == "this" {
                    return Ok(());
                }
                if local.name.is_empty() {
                    return fail(line, "this is only a view, and this changes it");
                }
                if !local.is_param {
                    return refuse(local);
                }
                fail_with(
                    line,
                    format!("`{}` is only looked at here, and this changes it", local.name),
                    format!("take it as `mut {}`", local.name),
                )
            }
            _ if matches!(of.ty, Ty::View(_)) => fail(line, "this is only a view, and this changes it"),
            _ => Ok(()),
        },
        Kind::Local(id) => {
            let local = &locals[*id];
            if local.mutable || local.name.is_empty() { Ok(()) } else { refuse(local) }
        }
        Kind::Global(_) => fail(line, "a const at the top level never changes"),
        _ => Ok(()),
    }
}

/// Whether finding this place again costs nothing and finds the same one.
pub(crate) fn steady(e: &Expr) -> bool {
    match &e.kind {
        Kind::Local(_) | Kind::Global(_) | Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) => true,
        Kind::Deref(of) | Kind::Field(of, _) | Kind::Payload(of, ..) | Kind::Copy(of) => steady(of),
        _ => false,
    }
}

impl Expr {
    pub fn boxed(self) -> Box<Expr> {
        Box::new(self)
    }
}
