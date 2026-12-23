use super::Emit;
use super::names::{columns, snake};
use crate::ast::Struct;
use crate::diag::Res;
use crate::types::Ty;

impl Emit {
    /// `new Tree()`: the initializers, and nothing for what has none.
    pub(super) fn default_impl(&mut self, s: &Struct) -> Res<()> {
        let mut parts = Vec::new();
        for field in &s.fields {
            let value = match &field.default {
                Some(value) => self.emit_into(value, &field.ty)?,
                None => match self.zero(&field.ty) {
                    Some(zero) => zero,
                    None => return Ok(()),
                },
            };
            parts.push(format!("            {}: {value},", snake(&field.name)));
        }
        let (name, body) = (&s.name, parts.join("\n"));
        self.line(0, format!(
            "impl Default for {name} {{\n    fn default() -> Self {{\n        Self {{\n{body}\n        }}\n    }}\n}}\n"
        ));
        if !s.methods.is_empty() {
            let vis = super::items::vis(s.export);
            self.line(0, format!(
                "impl {name} {{\n    {vis}fn new() -> Self {{\n        Self::default()\n    }}\n}}\n"
            ));
        }
        Ok(())
    }

    /// The empty value of a type, when it has an obvious one.
    fn zero(&self, ty: &Ty) -> Option<String> {
        Some(match ty {
            Ty::Num("f32" | "f64") => "0.0".into(),
            Ty::Num(_) | Ty::IntLit => "0".into(),
            Ty::Bool => "false".into(),
            Ty::Str => "String::new()".into(),
            Ty::Array(_) => "Vec::new()".into(),
            Ty::Option(_) => "None".into(),
            Ty::Lanes(of, _) => format!("Lanes::splat({})", self.zero(&Ty::Num(of))?),
            Ty::Mask(_) => "Mask::NONE".into(),
            Ty::Map(..) | Ty::Set(_) | Ty::Soa(_, None) => "Default::default()".into(),
            Ty::Fixed(of, n) if self.env.is_copy(of) => format!("[{}; {}]", self.zero(of)?, n.show()),
            Ty::Soa(name, Some(_)) => {
                format!("{}::splat({})", columns(name, true), self.zero(&Ty::Named(name.clone(), vec![]))?)
            }
            Ty::Named(name, _) => {
                let s = self.env.structs.get(name)?;
                let all = s.fields.iter().all(|f| f.default.is_some() || self.zero(&f.ty).is_some());
                all.then(|| format!("{name}::default()"))?
            }
            Ty::Tuple(of) => {
                let parts: Option<Vec<String>> = of.iter().map(|ty| self.zero(ty)).collect();
                format!("({},)", parts?.join(", "))
            }
            _ => return None,
        })
    }
}
