use super::iter::Item;
use super::names::{pascal, snake};
use super::{Emit, Out, View};
use crate::ast::{Arm, Expr, ExprKind, MatchPattern, Pattern};
use crate::diag::Res;
use crate::types::Ty;

impl Emit {
    pub(super) fn match_expr(&mut self, of: &Expr, arms: &[Arm], want: Option<&Ty>) -> Res<Out> {
        let of = self.emit_expr(of, None)?;
        let by_value = self.env.is_value(&of.ty) || matches!(of.ty, Ty::Unknown);
        let view = if by_value { View::Own } else { View::Ref };
        let ty = of.ty.clone();
        let head = match (&ty, by_value) {
            (Ty::Str, _) if of.view != View::Ref => format!("{}.as_str()", of.code),
            (_, true) => of.code,
            _ => self.borrowed(of),
        };
        let mut result = want.cloned().unwrap_or(Ty::Unknown);
        let mut code = format!("match {head} {{\n");
        for arm in arms {
            self.scopes.push(Default::default());
            let patterns: Vec<String> =
                arm.patterns.iter().map(|p| self.arm_pattern(p, &ty, view)).collect::<Res<_>>()?;
            let guard = match &arm.guard {
                Some(guard) => format!(" if {}", self.test(guard)?),
                None => String::new(),
            };
            let (body, got) = self.arrow_body(&arm.body, want)?;
            if result == Ty::Unknown {
                result = got;
            }
            self.scopes.pop();
            code.push_str(&format!("{}{guard} => {body},\n", patterns.join(" | ")));
        }
        code.push('}');
        Ok(Out::own(code, result))
    }

    fn arm_pattern(&mut self, pattern: &MatchPattern, ty: &Ty, view: View) -> Res<String> {
        Ok(match pattern {
            MatchPattern::Any => "_".into(),
            MatchPattern::Null => "None".into(),
            MatchPattern::Literal(literal) => match (&literal.kind, ty) {
                (ExprKind::Str(text), Ty::Str) => format!("{text:?}"),
                (ExprKind::Range(a, b, inclusive), _) => {
                    let (a, b) = (self.emit_expr(a, Some(ty))?, self.emit_expr(b, Some(ty))?);
                    format!("{}{}{}", a.code, if *inclusive { "..=" } else { ".." }, b.code)
                }
                _ => self.emit_expr(literal, Some(ty))?.code,
            },
            MatchPattern::Name(name) => {
                let (inner, wrap) = match ty {
                    Ty::Option(of) => ((**of).clone(), true),
                    ty => (ty.clone(), false),
                };
                let item = Item::One(inner, view);
                let bound = self.bind(&Pattern::Name(name.clone()), &item, 0)?;
                if wrap { format!("Some({bound})") } else { bound }
            }
            MatchPattern::Variant(name, fields) => {
                let Some(union) = self.env.variants.get(name).cloned() else {
                    return Ok(name.clone());
                };
                let known = self.env.unions[&union].iter().find(|v| v.name == *name).cloned();
                for field in fields {
                    let ty = known.iter().flat_map(|v| &v.fields).find(|f| f.name == *field);
                    let ty = ty.map_or(Ty::Unknown, |f| f.ty.clone());
                    let item = Item::One(ty, view);
                    self.bind(&Pattern::Name(field.clone()), &item, 0)?;
                }
                let fields: Vec<String> = fields.iter().map(|f| snake(f)).collect();
                match (fields.is_empty(), known.is_some_and(|v| !v.fields.is_empty())) {
                    (true, true) => format!("{union}::{} {{ .. }}", pascal(name)),
                    (true, false) => format!("{union}::{}", pascal(name)),
                    _ => format!("{union}::{} {{ {}, .. }}", pascal(name), fields.join(", ")),
                }
            }
        })
    }
}
