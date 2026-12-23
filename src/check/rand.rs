//! What can be walked by number: lists, ranges, and pairs of them.

use super::Checker;
use super::iter::{Item, Source, is_chain};
use super::shapes::fixed_len;
use super::unify::VarKind;
use crate::ast::{self, ExprKind};
use crate::diag::{Res, fail};
use crate::hir::{Expr, Kind, Label, Stmt};
use crate::types::Ty;

pub(crate) enum Rand {
    /// A place that stays, its length, and whether its items leave it.
    Of {
        place: Expr,
        len: Expr,
        moves: bool,
    },
    Range {
        from: Expr,
        len: Expr,
    },
    Entries(Box<Rand>),
    Zip(Box<Rand>, Box<Rand>, Expr),
    Reversed(Box<Rand>),
}

impl Rand {
    pub fn over(s: &mut Checker, place: Expr, line: u32) -> Rand {
        let len = s.length_of(&place, line);
        let len = s.hold(len);
        Rand::Of { place, len, moves: false }
    }

    fn len(&self) -> Expr {
        match self {
            Rand::Of { len, .. } | Rand::Range { len, .. } | Rand::Zip(_, _, len) => len.clone(),
            Rand::Entries(of) | Rand::Reversed(of) => of.len(),
        }
    }
}

impl<'a> Checker<'a> {
    pub fn source(&mut self, over: &ast::Expr, mutable: bool) -> Res<Source> {
        let line = over.line;
        match &over.kind {
            ExprKind::Range(from, to, inclusive) => {
                return self.range(from, to, *inclusive, line).map(Source::Rand);
            }
            ExprKind::Call(callee, args) => {
                let values: Vec<_> = args.iter().map(|arg| &arg.value).collect();
                let name = match &callee.kind {
                    ExprKind::Name(name) if self.find_name(name).is_none() => name.as_str(),
                    ExprKind::Field(on, name)
                        if name == "entries" && args.is_empty() && !is_chain(on) =>
                    {
                        if !matches!(self.peek(on)?, Ty::Named(..)) {
                            let of = self.rand(on, mutable)?;
                            return Ok(Source::Rand(Rand::Entries(Box::new(of))));
                        }
                        ""
                    }
                    _ => "",
                };
                match (name, values.as_slice()) {
                    ("enumerate", [of]) => {
                        let of = self.rand(of, mutable)?;
                        return Ok(Source::Rand(Rand::Entries(Box::new(of))));
                    }
                    ("reversed", [of]) => {
                        let of = self.rand(of, mutable)?;
                        return Ok(Source::Rand(Rand::Reversed(Box::new(of))));
                    }
                    ("zip", [a, b]) => {
                        let (a, b) = (self.rand(a, mutable)?, self.rand(b, false)?);
                        let len = Kind::Op("min", vec![a.len(), b.len()]);
                        let len = self.hold(Expr::new(len, Ty::Num("usize"), line));
                        return Ok(Source::Rand(Rand::Zip(Box::new(a), Box::new(b), len)));
                    }
                    ("enumerate" | "reversed" | "zip", _) => {
                        let takes = if name == "zip" { "two lists" } else { "one list" };
                        return fail(line, format!("`{name}` takes {takes}"));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if let (true, ExprKind::Slice(on, from, to)) = (mutable, &over.kind) {
            let part = self.part(on, from.as_deref(), to.as_deref(), line)?;
            let place = self.in_local(part, line);
            return Ok(Source::Rand(Rand::over(self, place, line)));
        }
        let moves = matches!(over.kind, ExprKind::Move(_));
        let held = self.expr(over, None)?;
        let ty = self.known(&held.ty, line)?;
        if fixed_len(&ty).is_none() && !matches!(ty, Ty::Array(_) | Ty::Soa(..))
            || matches!(ty, Ty::Mask(_))
        {
            return Ok(Source::Other(held));
        }
        let place = if mutable {
            self.check_mutable(&held)?;
            let view = self.borrow_mut(held);
            self.in_local(view, line)
        } else if held.is_place() && !matches!(held.kind, Kind::Temp(_)) {
            let view = self.borrow(held);
            self.in_local(view, line)
        } else {
            let value = self.own(held);
            self.in_local(value, line)
        };
        let len = self.length_of(&place, line);
        let len = self.hold(len);
        let moves = moves && !self.is_copy(&ty);
        Ok(Source::Rand(Rand::Of { place, len, moves }))
    }

    pub fn in_local(&mut self, value: Expr, line: u32) -> Expr {
        let local = self.local("", value.ty.clone(), true, line);
        self.emit(Stmt::Let(local, value));
        self.local_place(local, line)
    }

    pub fn length_of(&mut self, place: &Expr, line: u32) -> Expr {
        match fixed_len(&self.find(&place.ty)) {
            Some(n) => Expr::new(Kind::Int(n as i128), Ty::Num("usize"), line),
            None => self.length(place.clone(), line),
        }
    }

    /// Something that can be asked for its nth item: an array if need be.
    fn rand(&mut self, over: &ast::Expr, mutable: bool) -> Res<Rand> {
        let line = over.line;
        if matches!(over.kind, ExprKind::Comp { .. }) || is_mapped(over) {
            let list = self.collect(over, None, line)?;
            let place = self.in_local(list, line);
            return Ok(Rand::over(self, place, line));
        }
        match self.source(over, mutable)? {
            Source::Rand(rand) => Ok(rand),
            Source::Other(held) => {
                let shown = self.settled(&held.ty).show();
                fail(line, format!("{shown} has no first and last to count from"))
            }
        }
    }

    fn range(&mut self, from: &ast::Expr, to: &ast::Expr, inclusive: bool, line: u32) -> Res<Rand> {
        let mut low = self.expr(from, None)?;
        let open = matches!(self.find(&low.ty), Ty::Var(_));
        let ty = low.ty.clone();
        let high = self.expr(to, if open { None } else { Some(&ty) })?;
        if !self.is_int(&low.ty) || !self.is_int(&high.ty) {
            let odd = if self.is_int(&low.ty) { &high.ty } else { &low.ty };
            if !matches!(self.find(odd), Ty::Lane(_)) {
                let shown = self.settled(odd).show();
                return fail(line, format!("a range counts whole numbers, and this is {shown}"));
            }
        }
        let Some(ty) = self.join(&low.ty, &high.ty) else {
            return self.mismatch(&high.ty, &low.ty, line);
        };
        // `0..n` alone says nothing, and an index is the likeliest use.
        if let Ty::Var(id) = self.find(&ty)
            && self.vars[id].kind == VarKind::Int
            && matches!(low.kind, Kind::Int(0..))
        {
            self.unify(&ty, &Ty::Num("usize"));
        }
        low = self.coerce(low, &ty)?;
        let low = self.hold(low);
        let high = self.coerce(high, &ty)?;
        let high = self.hold(high);
        let kind = Kind::Op(
            if inclusive { "spanTo" } else { "span" },
            vec![self.own(low.clone()), self.own(high)],
        );
        let len = self.hold(Expr::new(kind, Ty::Num("usize"), line));
        Ok(Rand::Range { from: low, len })
    }

    fn item(&mut self, rand: &Rand, at: Expr, line: u32) -> Item {
        match rand {
            Rand::Of { place, moves, .. } => {
                if let Ty::Soa(..) = self.find(&place.ty)
                    && let Ok(row) = self.row(place.clone(), at.clone(), false, line)
                {
                    return Item::One(row);
                }
                let cell = self.cell(place.clone(), at, false, line);
                let cell = self.through(cell);
                Item::One(if *moves { self.moved(cell) } else { cell })
            }
            Rand::Range { from, .. } => {
                let (ty, from) = (from.ty.clone(), self.own(from.clone()));
                let at = Expr::new(Kind::Op("wrap", vec![at]), ty.clone(), line);
                let value = if matches!(from.kind, Kind::Int(0)) {
                    at
                } else {
                    Expr::new(Kind::Binary("raw+", from.boxed(), at.boxed()), ty, line)
                };
                Item::One(value)
            }
            Rand::Entries(of) => {
                let it = self.item(of, at.clone(), line);
                Item::Pair(Box::new(Item::One(at)), Box::new(it))
            }
            Rand::Zip(a, b, _) => {
                let (a, b) = (self.item(a, at.clone(), line), self.item(b, at, line));
                Item::Pair(Box::new(a), Box::new(b))
            }
            Rand::Reversed(of) => {
                let last = self.raw_op(
                    "raw-",
                    of.len(),
                    Expr::new(Kind::Int(1), Ty::Num("usize"), line),
                    line,
                );
                let at = self.raw_op("raw-", last, at, line);
                let at = self.hold(at);
                self.item(of, at, line)
            }
        }
    }

    pub fn walk(
        &mut self,
        rand: Rand,
        label: Label,
        sink: &mut dyn FnMut(&mut Checker<'a>, Item) -> Res<()>,
        line: u32,
    ) -> Res<()> {
        let usize = Ty::Num("usize");
        let count = self.local("", usize.clone(), true, line);
        self.emit(Stmt::Let(count, Expr::new(Kind::Int(0), usize.clone(), line)));
        let place = self.local_place(count, line);
        let at = self.own(place.clone());
        let len = self.own(rand.len());
        let (body, ()) = self.block(|s| {
            let more =
                Expr::new(Kind::Binary("<", at.clone().boxed(), len.boxed()), Ty::Bool, line);
            s.emit(Stmt::If(more, Vec::new(), vec![Stmt::Break(label)]));
            let item = s.item(&rand, at.clone(), line);
            sink(s, item)
        })?;
        let one = Expr::new(Kind::Int(1), usize, line);
        let step = vec![Stmt::Assign(place, self.raw_op("raw+", at, one, line))];
        self.emit(Stmt::Loop { label, body, step });
        Ok(())
    }
}

/// A chain that changes what it walks, and so has no nth item.
fn is_mapped(e: &ast::Expr) -> bool {
    match &e.kind {
        ExprKind::Call(callee, _) => match &callee.kind {
            ExprKind::Field(on, name) => {
                matches!(name.as_str(), "map" | "filter") || name == "entries" && is_mapped(on)
            }
            _ => false,
        },
        _ => false,
    }
}
