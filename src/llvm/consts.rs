//! Lists at the top level, laid out in the program itself.

use std::fmt::Write;

use super::Gen;
use super::values::float;
use crate::hir::{Expr, Kind};
use crate::types::Ty;

impl Gen<'_> {
    pub fn global(&mut self, at: usize) {
        let value = self.checked.globals[at].clone();
        let (ty, text) = (self.mem(&value.ty), self.constant(&value));
        let _ = writeln!(self.globals, "@global.{at} = private unnamed_addr constant {ty} {text}");
    }

    fn constant(&mut self, e: &Expr) -> String {
        let each = |g: &mut Self, items: &[Expr]| {
            let parts: Vec<_> = items
                .iter()
                .map(|item| format!("{} {}", g.mem(&item.ty), g.constant(item)))
                .collect();
            parts.join(", ")
        };
        match &e.kind {
            Kind::Int(n) => n.to_string(),
            Kind::Float(value) => float(*value, &e.ty),
            Kind::Bool(value) => u8::from(*value).to_string(),
            Kind::Str(text) => {
                let at = self.text(text);
                format!("{{ ptr {at}, i64 {}, i64 0 }}", text.len())
            }
            Kind::Variant(variant, _) => variant.to_string(),
            Kind::Struct(parts) => format!("{{ {} }}", each(self, parts)),
            Kind::List(items) if matches!(e.ty, Ty::Array(_)) => {
                let of = self.mem(&Self::element(&e.ty));
                let items_text = each(self, items);
                self.f.count += 1;
                let name = format!("@items.{}.{}", self.texts.len(), self.f.count);
                let _ = writeln!(
                    self.globals,
                    "{name} = private unnamed_addr constant [{} x {of}] [{items_text}]",
                    items.len()
                );
                format!("{{ ptr {name}, i64 {}, i64 0 }}", items.len())
            }
            Kind::List(items) => format!("[{}]", each(self, items)),
            Kind::Repeat(one) => {
                let (Ty::Fixed(_, n) | Ty::Lanes(_, n) | Ty::Mask(n)) = &e.ty else {
                    unreachable!("only a fixed list repeats")
                };
                let one = format!("{} {}", self.mem(&one.ty), self.constant(one));
                format!("[{}]", vec![one; n.get()].join(", "))
            }
            _ if matches!(e.ty, Ty::Num(_)) => self.nothing(&e.ty),
            _ => "zeroinitializer".into(),
        }
    }
}
