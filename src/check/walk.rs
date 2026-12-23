//! Walking what is not a list: the lanes a mask has set, the characters of a
//! string, what a map or a class of one's own gives.

use super::iter::{Item, Sink};
use super::rand::Rand;
use super::{Checker, Shape};
use crate::diag::{Res, fail};
use crate::hir::{Expr, Kind, Label, Stmt};
use crate::types::{Size, Ty};

impl<'a> Checker<'a> {
    pub fn each_other(
        &mut self,
        held: Expr,
        mutable: bool,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        match self.find(&held.ty) {
            Ty::Mask(n) => self.each_lane(held, n, label, sink, line),
            Ty::Str => self.each_char(held, label, sink, line),
            Ty::Named(key, _) if super::walk::is_table(&key) => {
                self.each_entry(held, mutable, label, sink, line)
            }
            ty @ Ty::Named(..) if self.method_key(&ty, "next").is_some() => {
                let held = if held.is_place() { self.hold_mut(held) } else { self.hold(held) };
                let (body, ()) = self.block(|s| {
                    let next = s.method(held, "next", &[], None, line)?;
                    let Ty::Option(_) = s.find(&next.ty) else {
                        return fail(
                            line,
                            "`next` has to give something or null to be looped over",
                        );
                    };
                    let next = s.hold(next);
                    let some = s.holds(&next, super::shapes::SOME, line);
                    s.emit(Stmt::If(some, Vec::new(), vec![Stmt::Break(label)]));
                    let there = s.payload(&next, super::shapes::SOME, 0, line)?;
                    let there =
                        if matches!(there.kind, Kind::Deref(_)) { there } else { s.moved(there) };
                    sink(s, Item::One(there))
                })?;
                self.emit(Stmt::Loop { label, body, step: Vec::new() });
                Ok(())
            }
            ty => {
                let shown = self.settled(&ty).show();
                fail(line, format!("{shown} cannot be looped over"))
            }
        }
    }

    /// The lanes that are set, lowest first.
    pub fn each_lane(
        &mut self,
        mask: Expr,
        n: Size,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        let u64 = Ty::Num("u64");
        let mask = self.own(mask);
        let bits = self.local("", u64.clone(), true, line);
        self.emit(Stmt::Let(bits, Expr::new(Kind::Op("maskbits", vec![mask]), u64.clone(), line)));
        let (body, ()) = self.block(|s| {
            let place = s.local_place(bits, line);
            let bits = s.own(place.clone());
            let zero = Expr::new(Kind::Int(0), u64.clone(), line);
            let done =
                Expr::new(Kind::Binary("==", bits.clone().boxed(), zero.boxed()), Ty::Bool, line);
            s.emit(Stmt::If(done, vec![Stmt::Break(label)], Vec::new()));
            let lane = s.local("", Ty::Lane(n.clone()), false, line);
            let first = Expr::new(Kind::Op("cttz", vec![bits.clone()]), Ty::Lane(n), line);
            s.emit(Stmt::Let(lane, first));
            // The lowest bit set, cleared.
            let less = s.raw_by("raw-", bits.clone(), 1, line);
            let rest = s.raw_op("&", bits, less, line);
            s.emit(Stmt::Assign(place, rest));
            let lane = s.local_place(lane, line);
            sink(s, Item::One(lane))
        })?;
        self.emit(Stmt::Loop { label, body, step: Vec::new() });
        Ok(())
    }

    /// A string's characters, each a view of the few bytes it takes.
    pub fn each_char(
        &mut self,
        text: Expr,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        let usize = Ty::Num("usize");
        let text = self.look(text);
        let local = self.local("", text.ty.clone(), false, line);
        self.emit(Stmt::Let(local, text));
        let text = self.local_place(local, line);
        let at = self.local("", usize.clone(), true, line);
        self.emit(Stmt::Let(at, Expr::new(Kind::Int(0), usize.clone(), line)));
        let (body, ()) = self.block(|s| {
            let place = s.local_place(at, line);
            let from = s.local("", usize.clone(), false, line);
            let value = s.own(place.clone());
            s.emit(Stmt::Let(from, value));
            let from = s.local_place(from, line);
            let from = s.own(from);
            let length = s.length(text.clone(), line);
            let done =
                Expr::new(Kind::Binary(">=", from.clone().boxed(), length.boxed()), Ty::Bool, line);
            s.emit(Stmt::If(done, vec![Stmt::Break(label)], Vec::new()));
            let view = s.borrow(text.clone());
            let end = Expr::new(
                Kind::Op("charEnd", vec![view.clone(), from.clone()]),
                usize.clone(),
                line,
            );
            s.emit(Stmt::Assign(place.clone(), end));
            let end = s.own(place);
            let seen = Ty::View(Ty::Str.boxed());
            let char = Expr::new(Kind::Op("slice", vec![view, from, end]), seen, line);
            let char = s.through(char);
            sink(s, Item::One(char))
        })?;
        self.emit(Stmt::Loop { label, body, step: Vec::new() });
        Ok(())
    }

    /// A map's keys and values, or a set's items, in the order they came.
    pub fn each_entry(
        &mut self,
        table: Expr,
        mutable: bool,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        let ty = self.find(&table.ty);
        let Some(Shape::Struct(fields)) = self.shape(&ty, line)? else {
            return fail(line, "this cannot be looped over");
        };
        let view = if mutable {
            self.check_mutable(&table)?;
            self.borrow_mut(table)
        } else {
            self.look(table)
        };
        let local = self.local("", view.ty.clone(), false, line);
        self.emit(Stmt::Let(local, view));
        let table = self.local_place(local, line);
        let column = |name: &str| {
            let at = fields.iter().position(|(field, _)| field == name)?;
            Some(Expr::new(Kind::Field(table.clone().boxed(), at), fields[at].1.clone(), line))
        };
        let (Some(hashes), Some(keys)) = (column("hashes"), column("keys")) else {
            return fail(line, "this cannot be looped over");
        };
        let values = column("values");
        let rand = Rand::over(self, hashes, line);
        self.walk(
            rand,
            label,
            &mut |s, item| {
                let Item::One(hash) = item else { return Ok(()) };
                let Kind::Index(_, at, _) = &hash.kind else { return Ok(()) };
                let (at, of) = ((**at).clone(), |column: &Expr| match &column.ty {
                    Ty::Array(of) => (**of).clone(),
                    ty => ty.clone(),
                });
                let cell = |column: &Expr| {
                    let kind = Kind::Index(column.clone().boxed(), at.clone().boxed(), false);
                    Expr::new(kind, of(column), line)
                };
                let hash = s.own(hash);
                // One taken out has no hash.
                let zero = Expr::new(Kind::Int(0), Ty::Num("u64"), line);
                let live =
                    Expr::new(Kind::Binary("!=", hash.boxed(), zero.boxed()), Ty::Bool, line);
                let key = Item::One(cell(&keys));
                let item = match &values {
                    Some(values) => Item::Pair(Box::new(key), Box::new(Item::One(cell(values)))),
                    None => key,
                };
                s.when(Some(live), |s| sink(s, item))
            },
            line,
        )
    }
}

pub(crate) fn is_table(key: &str) -> bool {
    matches!(key.split('@').next(), Some("Map" | "Set"))
}
