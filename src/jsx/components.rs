//! `<Card card={card} onPick={…}/>` is `Card(card: card, …)`.

use super::Lower;
use super::build::{At, UI};
use super::events::is_handler;
use super::show::done;
use crate::ast::{Arg, ArrowBody, Element, ExprKind, Pattern, Stmt, StmtKind};
use crate::diag::Res;

impl Lower {
    pub fn element(&mut self, mut element: Element, at: At, out: &mut Vec<Stmt>) -> Res<()> {
        let key = element.props.iter().position(|(name, _)| name == "key");
        let key = key.map(|key| element.props.remove(key).1);
        // Until the element is shown, what it is called has its key in it.
        let before = key.map(|key| {
            let before = self.fresh("k");
            let sum = at.call(at.name("__mixed"), vec![key, at.int(0)]);
            out.push(at.keep(&before, None, at.ui("keyed", vec![sum])));
            before
        });
        if element.name.is_empty() {
            out.extend(self.all(element.inside, at.0)?);
        } else if element.name.starts_with(|c: char| c.is_ascii_uppercase()) {
            self.component(element, at, out)?;
        } else {
            self.view(element, at, out)?;
        }
        if let Some(before) = before {
            let target = at.field(at.field(at.name(UI), "here"), "scope");
            out.push(at.stmt(StmtKind::Assign { target, op: "=", value: at.name(before) }));
        }
        Ok(())
    }

    fn component(&mut self, element: Element, at: At, out: &mut Vec<Stmt>) -> Res<()> {
        let mut args = Vec::new();
        let mut told = Vec::new();
        for (name, value) in element.props {
            let value = if is_handler(&name) {
                let slot = self.fresh("f");
                let (pattern, null) = (Pattern::Name(slot.clone()), at.expr(ExprKind::Null));
                let kind = StmtKind::Let { pattern, ty: None, value: null, mutable: true };
                out.push(at.stmt(kind));
                told.push(self.told(&slot, value)?);
                at.lend(&slot)
            } else {
                value
            };
            args.push(Arg { name: Some(name), value });
        }
        if !element.inside.is_empty() {
            let body = self.within(super::Leaves::View, |s| s.all(element.inside, at.0))?;
            let ui = vec![Pattern::Name(UI.into())];
            let value = at.expr(ExprKind::Arrow(ui, ArrowBody::Block(body)));
            args.push(Arg { name: Some("children".into()), value });
        }
        args.push(at.lend_ui());
        let callee = Box::new(at.name(element.name));
        out.push(at.stmt(StmtKind::Expr(at.expr(ExprKind::Call(callee, args)))));
        told.push(at.leave());
        out.push(at.when(done(at), told));
        Ok(())
    }
}
