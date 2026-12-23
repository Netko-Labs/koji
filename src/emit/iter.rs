use super::{Emit, View};
use crate::ast::{Arg, ArrowBody, Expr, ExprKind, Pattern};
use crate::diag::{Res, fail};
use crate::types::Ty;

/// What a loop gets each time round.
#[derive(Debug, Clone)]
pub(super) enum Item {
    One(Ty, View),
    Pair(Box<Item>, Box<Item>),
}

impl Item {
    pub fn whole(&self) -> (Ty, View) {
        match self {
            Item::One(ty, view) => (ty.clone(), *view),
            Item::Pair(a, b) => (Ty::Tuple(vec![a.whole().0, b.whole().0]), View::Own),
        }
    }
}

const FUSED: &[&str] = &["map", "filter", "entries"];

impl Emit {
    /// The Rust iterator over `over`, and what it yields. A chain such as
    /// `xs.filter(f).map(g)` stays one loop: nothing is built in between.
    pub(super) fn iterate(&mut self, over: &Expr, mutable: bool) -> Res<(String, Item)> {
        match &over.kind {
            ExprKind::Comp { value, pattern, over, cond } => {
                return self.comprehension(value, pattern, over, cond.as_deref());
            }
            ExprKind::Call(callee, args) => {
                if let Some(chain) = self.chain(callee, args, mutable)? {
                    return Ok(chain);
                }
            }
            ExprKind::Move(inner) => {
                let out = self.emit_expr(inner, None)?;
                let item = self.element(&out.ty).unwrap_or(Ty::Unknown);
                return Ok((format!("{}.into_iter()", out.code), Item::One(item, View::Own)));
            }
            _ => {}
        }
        let out = self.emit_expr(over, None)?;
        let code = out.code;
        if mutable {
            let Some(item) = self.element(&out.ty) else {
                return fail(over.line, format!("{} has no elements to edit", out.ty.show()));
            };
            return Ok((format!("{code}.iter_mut()"), Item::One(item, View::RefMut)));
        }
        let own = |code: String, ty: Ty| Ok((code, Item::One(ty, View::Own)));
        match &out.ty {
            Ty::Range(of) => own(code, (**of).clone()),
            Ty::Mask(n) => own(format!("{code}.lanes()"), Ty::Lane(n.clone())),
            Ty::Lanes(of, _) => own(format!("{code}.0.into_iter()"), Ty::Num(of)),
            Ty::Soa(name, None) => own(format!("{code}.iter()"), Ty::Named(name.clone(), vec![])),
            Ty::Array(of) | Ty::Fixed(of, _) | Ty::Set(of) => {
                if self.env.is_value(of) {
                    own(format!("{code}.iter().copied()"), (**of).clone())
                } else {
                    Ok((format!("{code}.iter()"), Item::One((**of).clone(), View::Ref)))
                }
            }
            Ty::Map(k, v) => {
                let side = |ty: &Ty| Box::new(Item::One(ty.clone(), View::Ref));
                Ok((format!("{code}.iter()"), Item::Pair(side(k), side(v))))
            }
            Ty::Unknown | Ty::Named(..) => own(code, Ty::Unknown),
            ty => fail(over.line, format!("{} cannot be looped over", ty.show())),
        }
    }

    pub(super) fn element(&self, ty: &Ty) -> Option<Ty> {
        match ty {
            Ty::Array(of) | Ty::Fixed(of, _) | Ty::Set(of) => Some((**of).clone()),
            Ty::Lanes(of, _) => Some(Ty::Num(of)),
            Ty::Soa(name, _) => Some(Ty::Named(name.clone(), vec![])),
            _ => None,
        }
    }

    fn chain(&mut self, callee: &Expr, args: &[Arg], mutable: bool) -> Res<Option<(String, Item)>> {
        match (&callee.kind, args) {
            (ExprKind::Name(name), [a, b]) if name == "zip" => {
                let (left, a) = self.iterate(&a.value, mutable)?;
                let (right, b) = self.iterate(&b.value, false)?;
                Ok(Some((format!("{left}.zip({right})"), Item::Pair(Box::new(a), Box::new(b)))))
            }
            (ExprKind::Name(name), [of]) if name == "reversed" => {
                let (code, item) = self.iterate(&of.value, mutable)?;
                let code = if code.contains("..") { format!("({code})") } else { code };
                Ok(Some((format!("{code}.rev()"), item)))
            }
            (ExprKind::Name(name), [of]) if name == "enumerate" => self.entries(&of.value, mutable),
            (ExprKind::Field(on, name), _) if FUSED.contains(&name.as_str()) => {
                self.fused(on, name, args, mutable)
            }
            _ => Ok(None),
        }
    }

    fn entries(&mut self, of: &Expr, mutable: bool) -> Res<Option<(String, Item)>> {
        let (code, item) = self.iterate(of, mutable)?;
        let index = Box::new(Item::One(Ty::Num("usize"), View::Own));
        Ok(Some((format!("{code}.enumerate()"), Item::Pair(index, Box::new(item)))))
    }

    fn fused(&mut self, on: &Expr, name: &str, args: &[Arg], mutable: bool) -> Res<Option<(String, Item)>> {
        if name == "entries" {
            return self.entries(on, mutable);
        }
        let [Arg { value: Expr { kind: ExprKind::Arrow(params, body), line }, .. }] = args else {
            return Ok(None);
        };
        let [param] = params.as_slice() else {
            return fail(*line, format!("`{name}` hands its function one value"));
        };
        let (code, item) = self.iterate(on, mutable)?;
        if name == "filter" {
            let test = self.closure(param, body, &item, true)?.0;
            return Ok(Some((format!("{code}.filter({test})"), item)));
        }
        let (map, ty) = self.closure(param, body, &item, false)?;
        Ok(Some((format!("{code}.map({map})"), Item::One(ty, View::Own))))
    }

    fn comprehension(&mut self, value: &Expr, pattern: &Pattern, over: &Expr, cond: Option<&Expr>) -> Res<(String, Item)> {
        let (mut code, item) = self.iterate(over, false)?;
        if let Some(cond) = cond {
            let body = ArrowBody::Expr(Box::new(cond.clone()));
            let test = self.closure(pattern, &body, &item, true)?.0;
            code = format!("{code}.filter({test})");
        }
        // `[x for x of xs if ok(x)]` keeps what it is given.
        if let (ExprKind::Name(name), Pattern::Name(same)) = (&value.kind, pattern)
            && name == same
        {
            return Ok((code, item));
        }
        let body = ArrowBody::Expr(Box::new(value.clone()));
        let (map, ty) = self.closure(pattern, &body, &item, false)?;
        Ok((format!("{code}.map({map})"), Item::One(ty, View::Own)))
    }

    /// `x => body` for an iterator that yields `item` (behind one more `&`
    /// when it only looks, as `filter` does), and the type it gives.
    pub(super) fn closure(&mut self, param: &Pattern, body: &ArrowBody, item: &Item, peeks: bool) -> Res<(String, Ty)> {
        self.scopes.push(Default::default());
        let line = match body {
            ArrowBody::Expr(e) => e.line,
            ArrowBody::Block(b) => b.first().map_or(0, |s| s.line),
        };
        let copies = self.is_copied(item);
        let seen = match item {
            Item::One(ty, View::Own) if peeks && !copies => Item::One(ty.clone(), View::Ref),
            other => other.clone(),
        };
        let bound = self.bind(param, &seen, line)?;
        let bound = if peeks && copies { format!("&{bound}") } else { bound };
        let (code, ty) = self.arrow_body(body, if peeks { Some(&Ty::Bool) } else { None })?;
        self.scopes.pop();
        Ok((format!("|{bound}| {code}"), ty))
    }

    fn is_copied(&self, item: &Item) -> bool {
        match item {
            Item::One(_, View::Ref) => true,
            Item::One(ty, View::Own) => self.env.is_copy(ty),
            Item::One(..) => false,
            Item::Pair(a, b) => self.is_copied(a) && self.is_copied(b),
        }
    }

    pub(super) fn arrow_body(&mut self, body: &ArrowBody, want: Option<&Ty>) -> Res<(String, Ty)> {
        match body {
            ArrowBody::Expr(value) => {
                let out = match want {
                    Some(Ty::Bool) => return Ok((self.test(value)?, Ty::Bool)),
                    Some(want) => return Ok((self.emit_into(value, want)?, want.clone())),
                    None => self.emit_expr(value, None)?,
                };
                let ty = out.ty.clone();
                Ok((self.owned(out), ty))
            }
            ArrowBody::Block(stmts) => {
                let ret = std::mem::replace(&mut self.ret, want.cloned().unwrap_or(Ty::Unknown));
                let throws = self.throws.take();
                let (code, ()) = self.captured(|emit| emit.block(stmts))?;
                self.ret = ret;
                self.throws = throws;
                Ok((format!("{{\n{code}\n}}"), want.cloned().unwrap_or(Ty::Unknown)))
            }
        }
    }
}
