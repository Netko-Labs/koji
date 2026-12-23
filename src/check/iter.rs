//! Loops. A chain such as `xs.filter(f).map(g)` is one loop, with what comes
//! after written into it: nothing is built in between.

use super::rand::Rand;
use super::unify::VarKind;
use super::{Checker, Shape};
use crate::ast::{self, Arg, ExprKind};
use crate::diag::{Res, fail};
use crate::hir::{Expr, Kind, Label, Stmt};
use crate::types::{Size, Ty};

/// What a loop gets each time round.
#[derive(Debug, Clone)]
pub(crate) enum Item {
    One(Expr),
    Pair(Box<Item>, Box<Item>),
}

type Sink<'s, 'a> = &'s mut dyn FnMut(&mut Checker<'a>, Item) -> Res<()>;

pub(crate) enum Source {
    Rand(Rand),
    /// Something else that can be walked, already worked out.
    Other(Expr),
}

const FUSED: &[&str] = &["map", "filter", "entries", "keys", "values"];

/// `zip`, `reversed` and `enumerate` read like functions and are loops.
pub(crate) const LOOPED: &[&str] = &["zip", "reversed", "enumerate"];

impl<'a> Checker<'a> {
    /// Writes a loop over `over`, and `sink` into it. `Break(label)` ends it.
    pub fn each(&mut self, over: &ast::Expr, mutable: bool, label: Label, sink: Sink<'_, 'a>) -> Res<()> {
        let line = over.line;
        match &over.kind {
            ExprKind::Comp { value, pattern, over, cond } => {
                return self.each(over, false, label, &mut |s, item| {
                    s.f.scopes.push(Default::default());
                    s.bind_item(pattern, item, false, line)?;
                    let test = cond.as_ref().map(|cond| s.test(cond)).transpose()?;
                    s.when(test, |s| {
                        let value = s.expr(value, None)?;
                        sink(s, Item::One(value))
                    })?;
                    s.f.scopes.pop();
                    Ok(())
                });
            }
            ExprKind::Call(callee, args) => {
                if let ExprKind::Field(on, name) = &callee.kind
                    && FUSED.contains(&name.as_str())
                    && self.is_walked(on)?
                {
                    return self.fused(on, name, args, mutable, label, sink, line);
                }
            }
            _ => {}
        }
        match self.source(over, mutable)? {
            Source::Rand(rand) => self.walk(rand, label, sink, line),
            Source::Other(held) => self.each_other(held, mutable, label, sink, line),
        }
    }

    pub fn when(&mut self, test: Option<Expr>, then: impl FnOnce(&mut Self) -> Res<()>) -> Res<()> {
        let Some(test) = test else { return then(self) };
        let (body, ()) = self.block(then)?;
        self.emit(Stmt::If(test, body, Vec::new()));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fused(
        &mut self,
        on: &ast::Expr,
        name: &str,
        args: &[Arg],
        mutable: bool,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        let [Arg { value: f, .. }] = args else {
            let pairs = |s: &mut Self, sink: Sink<'_, 'a>| s.entries(on, mutable, label, sink, line);
            return match name {
                "entries" => pairs(self, sink),
                "keys" => pairs(self, &mut |s, item| sink(s, first(item))),
                "values" => pairs(self, &mut |s, item| sink(s, second(item))),
                _ => fail(line, format!("`{name}` takes one function")),
            };
        };
        let numbered = matches!(&f.kind, ExprKind::Arrow(params, _) if params.len() == 2);
        let run = |s: &mut Self, item: Item, want: Option<&Ty>| {
            let items = match (numbered, item) {
                (true, Item::Pair(at, it)) => vec![*it, *at],
                (_, item) => vec![item],
            };
            s.inline(f, items, want, line)
        };
        let mut each = |s: &mut Self, item: Item| {
            if name == "map" {
                let value = run(s, item, None)?;
                return sink(s, Item::One(value));
            }
            let item = s.held_item(item, line);
            let test = run(s, looked(&item), Some(&Ty::Bool))?;
            s.expect(&test.ty, &Ty::Bool, line)?;
            let test = s.own(test);
            let item = if numbered { second(item) } else { item };
            s.when(Some(test), |s| sink(s, item))
        };
        if numbered { self.numbered(on, label, &mut each, line) } else { self.each(on, mutable, label, &mut each) }
    }

    /// `[i, x]` for a list, `[key, value]` for a map.
    fn entries(
        &mut self,
        on: &ast::Expr,
        mutable: bool,
        label: Label,
        sink: Sink<'_, 'a>,
        line: u32,
    ) -> Res<()> {
        if !is_chain(on)
            && let Ty::Named(..) = self.peek(on)?
        {
            return self.each(on, mutable, label, sink);
        }
        if !is_chain(on)
            && let Source::Rand(rand) = self.source(on, mutable)?
        {
            return self.walk(Rand::Entries(Box::new(rand)), label, sink, line);
        }
        self.numbered(on, label, sink, line)
    }

    fn numbered(&mut self, on: &ast::Expr, label: Label, sink: Sink<'_, 'a>, line: u32) -> Res<()> {
        let usize = Ty::Num("usize");
        let count = self.local("", usize.clone(), true, line);
        self.emit(Stmt::Let(count, Expr::new(Kind::Int(0), usize.clone(), line)));
        self.each(on, false, label, &mut |s, item| {
            let place = s.local_place(count, line);
            let value = s.own(place.clone());
            let at = s.local("", usize.clone(), false, line);
            s.emit(Stmt::Let(at, value.clone()));
            let next = s.raw_by("raw+", value, 1, line);
            s.emit(Stmt::Assign(place, next));
            let at = s.local_place(at, line);
            sink(s, Item::Pair(Box::new(Item::One(at)), Box::new(item)))
        })
    }

    pub fn raw_op(&self, op: &'static str, a: Expr, b: Expr, line: u32) -> Expr {
        let ty = a.ty.clone();
        Expr::new(Kind::Binary(op, a.boxed(), b.boxed()), ty, line)
    }

    fn raw_by(&self, op: &'static str, a: Expr, b: i128, line: u32) -> Expr {
        let b = Expr::new(Kind::Int(b), a.ty.clone(), line);
        self.raw_op(op, a, b, line)
    }

    /// An item two places can use: the second takes it over.
    fn held_item(&mut self, item: Item, line: u32) -> Item {
        match item {
            Item::Pair(a, b) => {
                Item::Pair(Box::new(self.held_item(*a, line)), Box::new(self.held_item(*b, line)))
            }
            Item::One(e) if e.is_place() => Item::One(e),
            Item::One(e) => {
                let place = self.hold(e);
                Item::One(self.moved(place))
            }
        }
    }

    /// Whether `.map` on this is ours, and not a method of some class.
    fn is_walked(&mut self, on: &ast::Expr) -> Res<bool> {
        if is_chain(on) {
            return Ok(true);
        }
        Ok(match self.peek(on)? {
            Ty::Array(_) | Ty::Fixed(..) | Ty::Lanes(..) | Ty::Mask(_) | Ty::Soa(..) => true,
            Ty::Named(key, _) => is_table(&key),
            _ => false,
        })
    }

    fn each_other(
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
            Ty::Named(key, _) if is_table(&key) => self.each_entry(held, mutable, label, sink, line),
            ty @ Ty::Named(..) if self.method_key(&ty, "next").is_some() => {
                let held = if held.is_place() { self.hold_mut(held) } else { self.hold(held) };
                let (body, ()) = self.block(|s| {
                    let next = s.method(held, "next", &[], None, line)?;
                    let Ty::Option(_) = s.find(&next.ty) else {
                        return fail(line, "`next` has to give something or null to be looped over");
                    };
                    let next = s.hold(next);
                    let some = s.holds(&next, super::shapes::SOME, line);
                    s.emit(Stmt::If(some, Vec::new(), vec![Stmt::Break(label)]));
                    let there = s.payload(&next, super::shapes::SOME, 0, line)?;
                    let there = if matches!(there.kind, Kind::Deref(_)) { there } else { s.moved(there) };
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
    fn each_lane(&mut self, mask: Expr, n: Size, label: Label, sink: Sink<'_, 'a>, line: u32) -> Res<()> {
        let u64 = Ty::Num("u64");
        let mask = self.own(mask);
        let bits = self.local("", u64.clone(), true, line);
        self.emit(Stmt::Let(bits, Expr::new(Kind::Op("maskbits", vec![mask]), u64.clone(), line)));
        let (body, ()) = self.block(|s| {
            let place = s.local_place(bits, line);
            let bits = s.own(place.clone());
            let zero = Expr::new(Kind::Int(0), u64.clone(), line);
            let done = Expr::new(Kind::Binary("==", bits.clone().boxed(), zero.boxed()), Ty::Bool, line);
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
    fn each_char(&mut self, text: Expr, label: Label, sink: Sink<'_, 'a>, line: u32) -> Res<()> {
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
            let done = Expr::new(Kind::Binary(">=", from.clone().boxed(), length.boxed()), Ty::Bool, line);
            s.emit(Stmt::If(done, vec![Stmt::Break(label)], Vec::new()));
            let view = s.borrow(text.clone());
            let end = Expr::new(Kind::Op("charEnd", vec![view.clone(), from.clone()]), usize.clone(), line);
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
    fn each_entry(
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
        self.walk(rand, label, &mut |s, item| {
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
            let live = Expr::new(Kind::Binary("!=", hash.boxed(), zero.boxed()), Ty::Bool, line);
            let key = Item::One(cell(&keys));
            let item = match &values {
                Some(values) => Item::Pair(Box::new(key), Box::new(Item::One(cell(values)))),
                None => key,
            };
            s.when(Some(live), |s| sink(s, item))
        }, line)
    }

    /// A chain or a comprehension as an array of its own.
    pub fn collect(&mut self, e: &ast::Expr, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let of = match want.map(|w| self.bare(w)) {
            Some(Ty::Array(of)) => *of,
            _ => self.var(VarKind::Any),
        };
        let ty = Ty::Array(of.clone().boxed());
        let out = self.local("", ty.clone(), true, line);
        self.emit(Stmt::Let(out, Expr::new(Kind::Zero, ty, line)));
        let label = self.label();
        self.each(e, false, label, &mut |s, item| {
            let value = s.whole(item, line);
            let value = s.enclosed(|s| s.coerce(value, &of))?;
            let place = s.local_place(out, line);
            let push = Kind::Op("push", vec![s.borrow_mut(place), value]);
            s.emit(Stmt::Expr(Expr::new(push, Ty::Unit, line)));
            Ok(())
        })?;
        let out = self.local_place(out, line);
        Ok(self.moved(out))
    }
}

/// Written as something that is walked, whatever its type.
pub(crate) fn is_chain(e: &ast::Expr) -> bool {
    match &e.kind {
        ExprKind::Comp { .. } | ExprKind::Range(..) => true,
        ExprKind::Call(callee, _) => match &callee.kind {
            ExprKind::Field(on, name) => FUSED.contains(&name.as_str()) && is_chain(on),
            ExprKind::Name(name) => LOOPED.contains(&name.as_str()),
            _ => false,
        },
        _ => false,
    }
}

fn is_table(key: &str) -> bool {
    matches!(key.split('@').next(), Some("Map" | "Set"))
}

fn first(item: Item) -> Item {
    match item {
        Item::Pair(a, _) => *a,
        one => one,
    }
}

fn second(item: Item) -> Item {
    match item {
        Item::Pair(_, b) => *b,
        one => one,
    }
}

/// The same item, to look at and leave.
fn looked(item: &Item) -> Item {
    match item {
        Item::Pair(a, b) => Item::Pair(Box::new(looked(a)), Box::new(looked(b))),
        Item::One(Expr { kind: Kind::Move(place) | Kind::Copy(place), .. }) => Item::One((**place).clone()),
        one => one.clone(),
    }
}
