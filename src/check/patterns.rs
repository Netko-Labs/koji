//! Names for what is there, or for its parts.

use super::iter::Item;
use super::{Binding, Checker};
use crate::ast::{self, Pattern};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    /// Gives a value a name.
    pub fn keep(&mut self, name: &str, value: Expr, mutable: bool, line: u32) {
        let local = self.local(name, value.ty.clone(), mutable, line);
        self.emit(Stmt::Let(local, value));
        self.bind_name(name, Binding::Local(local));
    }

    pub fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        e: Expr,
        mutable: bool,
        line: u32,
    ) -> Res<()> {
        match pattern {
            Pattern::Name(name) => {
                let value = if mutable { self.own(e) } else { self.look(e) };
                if name == "_" {
                    self.emit(Stmt::Expr(value));
                } else {
                    self.keep(name, value, mutable, line);
                }
                Ok(())
            }
            Pattern::Tuple(parts) => {
                let ty = self.known(&e.ty, line)?;
                let Ty::Tuple(tys) = &ty else {
                    return fail(line, format!("{} does not come apart as `[a, b]`", ty.show()));
                };
                if tys.len() != parts.len() {
                    return fail(line, format!("{} names for {} parts", parts.len(), tys.len()));
                }
                // Values just made are named where they are made.
                if let Kind::Struct(values) = e.kind {
                    let values: Vec<_> =
                        values.into_iter().map(|value| self.settle(value)).collect();
                    for (part, value) in parts.iter().zip(values) {
                        self.bind_pattern(part, value, mutable, line)?;
                    }
                    return Ok(());
                }
                let owned = !e.is_place();
                let held = self.hold(e);
                for (at, (part, ty)) in parts.iter().zip(tys).enumerate() {
                    let field = Expr::new(Kind::Field(held.clone().boxed(), at), ty.clone(), line);
                    let field = self.through(field);
                    let field = if owned { self.moved(field) } else { field };
                    self.bind_pattern(part, field, mutable, line)?;
                }
                Ok(())
            }
            Pattern::Object(names) => {
                let owned = !e.is_place();
                let held = self.hold(e);
                for (field, name) in names {
                    let field = self.field_of(held.clone(), field, line)?;
                    let field = if owned { self.moved(field) } else { field };
                    self.bind_pattern(&Pattern::Name(name.clone()), field, mutable, line)?;
                }
                Ok(())
            }
            Pattern::Mut(_) => fail_with(
                line,
                "only what a view maps over can be `mut` here",
                "write a loop: `for (mut x of xs)`",
            ),
        }
    }

    /// A value worked out now, before the names around it change.
    fn settle(&mut self, value: Expr) -> Expr {
        if matches!(value.kind, Kind::Int(_) | Kind::Float(_) | Kind::Bool(_)) {
            return value;
        }
        let line = value.line;
        let local = self.local("", value.ty.clone(), false, line);
        self.emit(Stmt::Let(local, value));
        let place = self.local_place(local, line);
        self.moved(place)
    }

    pub fn bind_item(
        &mut self,
        pattern: &Pattern,
        item: Item,
        mutable: bool,
        line: u32,
    ) -> Res<()> {
        match (pattern, item) {
            (Pattern::Tuple(parts), Item::Pair(a, b)) => {
                let [first, second] = parts.as_slice() else {
                    return fail(line, format!("{} names for 2 parts", parts.len()));
                };
                self.bind_item(first, *a, mutable, line)?;
                self.bind_item(second, *b, mutable, line)
            }
            (pattern, Item::One(e))
                if mutable && e.is_place() && !matches!(e.kind, Kind::Local(_)) =>
            {
                let Pattern::Name(name) = pattern else {
                    return fail_with(
                        line,
                        "`mut` names one thing to change",
                        "write `for (mut x of xs)`",
                    );
                };
                let value = self.borrow_mut(e);
                self.keep(name, value, false, line);
                Ok(())
            }
            (pattern, item) => {
                let whole = self.whole(item, line);
                self.bind_pattern(pattern, whole, false, line)
            }
        }
    }

    /// Both sides of a pair as one value.
    pub fn whole(&mut self, item: Item, line: u32) -> Expr {
        match item {
            Item::One(e) => e,
            Item::Pair(a, b) => {
                let parts = [*a, *b].map(|side| {
                    let side = self.whole(side, line);
                    self.look(side)
                });
                let ty = Ty::Tuple(parts.iter().map(|p| p.ty.clone()).collect());
                Expr::new(Kind::Struct(parts.into()), ty, line)
            }
        }
    }

    /// The type of an expression, checked for that alone.
    pub fn peek(&mut self, e: &ast::Expr) -> Res<Ty> {
        let (locals, closures) = (self.f.locals.len(), self.closures.len());
        let bounds = self.f.bounds.len();
        self.f.blocks.push(Vec::new());
        let got = self.expr(e, None);
        self.f.blocks.pop();
        self.f.locals.truncate(locals);
        self.closures.truncate(closures);
        self.f.bounds.truncate(bounds);
        got.map(|got| self.find(&got.ty))
    }

    pub fn assert_compare(
        &mut self,
        op: &'static str,
        a: &ast::Expr,
        b: &ast::Expr,
        line: u32,
    ) -> Res<()> {
        let mut left = self.expr(a, None)?;
        let hint = left.ty.clone();
        let open = matches!(self.find(&hint), Ty::Var(_));
        let right = self.expr(b, if open { None } else { Some(&hint) })?;
        if matches!(a.kind, ast::ExprKind::Str(_)) && matches!(self.find(&right.ty), Ty::Named(..))
        {
            left = self.expr(a, Some(&right.ty.clone()))?;
        }
        let (left, right) = (self.hold(left), self.hold(right));
        let same = self.compare(op, left.clone(), right.clone(), line)?;
        if let ty @ Ty::Mask(_) = self.find(&same.ty) {
            return self.mismatch(&ty, &Ty::Bool, line);
        }
        let (fails, ()) = self.block(|s| {
            use super::literals::Piece;
            let pieces = vec![
                Piece::Text(format!("assertion failed: left {op} right\n  left:  ")),
                Piece::Value(left),
                Piece::Text("\n  right: ".into()),
                Piece::Value(right),
            ];
            let text = s.joined(pieces, line)?;
            let text = s.borrow(text);
            let trap = Expr::new(Kind::Op("trap", vec![text]), Ty::Never, line);
            s.emit(Stmt::Expr(trap));
            Ok(())
        })?;
        self.emit(Stmt::If(same, Vec::new(), fails));
        Ok(())
    }
}
