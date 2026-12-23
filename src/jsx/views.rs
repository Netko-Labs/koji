//! A tag of the host's: `<view>`, `<text>`, `<input>`.

use super::Lower;
use super::build::At;
use super::events::is_handler;
use super::tags::{self, escaped, is_color, json, literal};
use crate::ast::{Cond, Element, Expr, ExprKind, Inside, Stmt, StmtKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

/// What `open` says of an element (`std/ui.koji`): the host has to hear of
/// it, and the event is its own. Below `ELSEWHERE`, what is inside is next.
const NEWS: u64 = 1;
const ELSEWHERE: u64 = 2;
const HEARD: u64 = 3;

/// What wakes the app without the host, and how often or by what. The host is
/// told of neither.
const WAKES: [(&str, &str); 2] = [("onTick", "every"), ("onReady", "file")];

/// What an element says, as far as only running it can tell.
#[derive(Default)]
struct Said {
    /// A number of it all: while that stays, so does what the host has.
    sum: Option<Expr>,
    /// How to write it, when it does not.
    write: Vec<Stmt>,
}

impl Said {
    fn mix(&mut self, at: At, name: &str) {
        let so_far = self.sum.take().unwrap_or(at.int(0));
        self.sum = Some(at.call(at.name("__mixed"), vec![at.name(name), so_far]));
    }

    fn say(&mut self, at: At, method: &str, args: Vec<Expr>) {
        self.write.push(at.stmt(StmtKind::Expr(at.patch(method, args))));
    }
}

impl Lower {
    pub fn view(&mut self, element: Element, at: At, out: &mut Vec<Stmt>) -> Res<()> {
        let site = self.root.take().unwrap_or_else(|| self.site());
        let name = element.name;
        let Some(takes) = tags::tag(&name) else {
            return fail_with(
                at.0,
                format!("there is no `<{name}>`"),
                format!("there are {}, and one of yours starts with a capital", tags::names()),
            );
        };
        let mut said = Said::default();
        let hears = if matches!(&*name, "view" | "input") { tags::access() } else { &[] };
        let (mut fixed, mut moving) = (Vec::new(), Vec::new());
        let mut head = format!("{{\"type\":{},\"props\":{{", json(&name));
        let mut heard = Vec::new();
        let mut seen = Vec::new();
        for (prop, value) in element.props {
            let line = At(value.line);
            let Some((_, ty)) = takes.iter().chain(hears).find(|(known, _)| *known == prop) else {
                let message = format!("`<{name}>` takes no `{prop}`");
                return match tags::nearest(&prop, takes.iter().chain(hears)) {
                    Some(near) => fail_with(line.0, message, format!("did you mean `{near}`?")),
                    None => fail(line.0, message),
                };
            };
            if seen.contains(&prop) {
                return fail(line.0, format!("`{prop}` is here twice"));
            }
            if is_handler(&prop) {
                if WAKES.iter().all(|(on, _)| *on != prop) {
                    head.push_str(&format!("{}:true,", json(&prop)));
                }
                heard.push(self.heard(&prop, tags::hands_over(ty), value)?);
            } else if WAKES.iter().any(|(_, by)| *by == prop)
                || (&*name, &*prop) == ("input", "value")
            {
                let p = self.keep(ty.clone(), value, &mut said, out);
                let line = line.stmt(StmtKind::Expr(line.ui(&prop, vec![line.name(p)])));
                said.write.push(line);
            } else if hears.iter().any(|(known, _)| *known == prop) {
                let before = said.write.len();
                match literal(ty, &value) {
                    Some(value) => fixed.push(format!("{}:{value}", json(&prop))),
                    None if value.kind == ExprKind::Null => {}
                    None => self.prop(&prop, ty, value, &mut said, out)?,
                }
                moving.extend(said.write.drain(before..));
            } else if let Some(value) = literal(ty, &value) {
                head.push_str(&format!("{}:{value},", json(&prop)));
            } else if value.kind != ExprKind::Null {
                self.prop(&prop, ty, value, &mut said, out)?;
            }
            seen.push(prop);
        }
        for (on, by) in WAKES {
            let has = |prop| seen.iter().any(|known| known == prop);
            if has(on) != has(by) {
                let (this, that) = if has(on) { (on, by) } else { (by, on) };
                return fail(at.0, format!("`{this}` is nothing without `{that}`"));
            }
        }
        let access = format!("\"access\":{{{}", fixed.join(","));
        if !moving.is_empty() {
            let around = if fixed.is_empty() { ["opens", "shuts"] } else { ["raw", "raw"] };
            said.say(at, around[0], vec![at.text(format!(",{access}"))]);
            said.write.extend(moving);
            said.say(at, around[1], vec![at.text("}")]);
        } else if !fixed.is_empty() {
            head.push_str(&format!("{access}}},"));
        }
        head.push_str("\"id\":\"");
        said.write.insert(0, at.stmt(StmtKind::Expr(at.patch("head", vec![at.text(head)]))));

        let mut inside = Vec::new();
        let mut opens = "leaf";
        match name.as_str() {
            "text" => self.words(element.inside, at, &mut said, out)?,
            "view" if !element.inside.is_empty() => {
                opens = "open";
                inside = self.all(element.inside, at.0)?;
                inside.push(at.stmt(StmtKind::Expr(at.ui("close", Vec::new()))));
                said.say(at, "inside", Vec::new());
            }
            "view" => said.say(at, "ends", vec![at.text("},\"children\":[]}")]),
            _ if element.inside.is_empty() => said.say(at, "ends", vec![at.text("}}")]),
            _ => return fail(at.0, format!("nothing goes inside `<{name}>`")),
        }

        let state = self.fresh("s");
        let site = at.int(site);
        let sum = said.sum.unwrap_or(at.int(0));
        out.push(at.keep(&state, None, at.ui(opens, vec![site, sum])));
        let is = |op, what| at.is(op, at.name(&state), at.int(what));
        out.push(at.when(is("==", NEWS), said.write));
        if !heard.is_empty() {
            heard.push(at.leave());
            out.push(at.when(is("==", HEARD), heard));
        }
        if !inside.is_empty() {
            out.push(at.when(is("<", ELSEWHERE), inside));
        }
        Ok(())
    }

    fn prop(
        &mut self,
        prop: &str,
        ty: &Ty,
        value: Expr,
        said: &mut Said,
        out: &mut Vec<Stmt>,
    ) -> Res<()> {
        let at = At(value.line);
        // `on ? '#fff' : '#000'` hangs on `on`, and is written out both ways.
        if let ExprKind::Ternary(cond, a, b) = &value.kind
            && let (Some(a), Some(b)) = (literal(ty, a), literal(ty, b))
        {
            let write = |value| format!(",{}:{value}", json(prop));
            self.either(*cond.clone(), [write(a), write(b)], at, said, out);
            return Ok(());
        }
        let (method, ty) = match ty {
            Ty::Num(_) => ("number", ty.clone()),
            Ty::Bool => ("flag", Ty::Bool),
            Ty::Named(kind, _) if kind != "Color" => {
                ("kind", Ty::Named(format!("__{kind}"), Vec::new()))
            }
            Ty::Named(..) => {
                if let ExprKind::Str(text) = &value.kind
                    && !is_color(text)
                {
                    let message = format!("'{text}' is not a colour");
                    return fail_with(at.0, message, "write '#rgb', '#rrggbb' or '#rrggbbaa'");
                }
                ("string", Ty::Str)
            }
            _ => ("string", Ty::Str),
        };
        let name = self.keep(ty, value, said, out);
        said.say(at, method, vec![at.text(format!(",{}:", json(prop))), at.name(name)]);
        Ok(())
    }

    /// A value, under a name, and part of the sum.
    fn keep(&mut self, ty: Ty, value: Expr, said: &mut Said, out: &mut Vec<Stmt>) -> String {
        let at = At(value.line);
        let name = self.fresh("p");
        out.push(at.keep(&name, Some(Ty::Option(ty.boxed())), value));
        said.mix(at, &name);
        name
    }

    fn either(
        &mut self,
        cond: Expr,
        [a, b]: [String; 2],
        at: At,
        said: &mut Said,
        out: &mut Vec<Stmt>,
    ) {
        let name = self.fresh("c");
        out.push(at.keep(&name, Some(Ty::Bool), cond));
        said.mix(at, &name);
        let raw =
            |text: String| vec![at.stmt(StmtKind::Expr(at.patch("raw", vec![at.text(text)])))];
        let (cond, other) = (Cond::Test(at.name(name)), Some(raw(b)));
        said.write.push(at.stmt(StmtKind::If { cond, then: raw(a), other }));
    }

    /// Everything inside `<text>` is text, side by side.
    fn words(
        &mut self,
        inside: Vec<Inside>,
        at: At,
        said: &mut Said,
        out: &mut Vec<Stmt>,
    ) -> Res<()> {
        let mut fixed = String::from("},\"children\":[\"");
        for part in inside {
            let value = match part {
                Inside::Text(text) => {
                    fixed.push_str(&escaped(&text));
                    continue;
                }
                Inside::Code(value) => value,
            };
            let line = At(value.line);
            let value = match value.kind {
                ExprKind::Null | ExprKind::Bool(false) => continue,
                ExprKind::Str(text) => {
                    fixed.push_str(&escaped(&text));
                    continue;
                }
                ExprKind::Element(_) => {
                    return fail(line.0, "`<text>` holds text, and this is an element");
                }
                // `{count > 0 && 'some'}`
                ExprKind::Binary("&&", cond, value) => {
                    let nothing = Box::new(line.text(""));
                    line.expr(ExprKind::Ternary(cond, value, nothing))
                }
                kind => line.expr(kind),
            };
            let name = self.fresh("t");
            out.push(line.keep(&name, None, value));
            said.mix(line, &name);
            let before = std::mem::take(&mut fixed);
            said.say(line, "words", vec![line.text(before), line.name(name)]);
        }
        fixed.push_str("\"]}");
        said.say(at, "ends", vec![at.text(fixed)]);
        Ok(())
    }
}
