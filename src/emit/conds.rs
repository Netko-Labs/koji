use super::iter::Item;
use super::ops::bare;
use super::{Emit, Local, View};
use crate::ast::{Cond, Expr, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    /// The condition; a name it narrows is declared in the innermost scope.
    pub(super) fn cond(&mut self, cond: &Cond) -> Res<String> {
        match cond {
            Cond::Bind(pattern, value) => {
                let out = self.emit_expr(value, None)?;
                let of = match &out.ty {
                    Ty::Option(of) => (**of).clone(),
                    Ty::Unknown => Ty::Unknown,
                    ty => return fail(value.line, format!("this is {}, which is never null", ty.show())),
                };
                let own = out.view == View::Own || self.env.is_value(&of);
                let (code, view) = if own { (out.code, View::Own) } else { (self.borrowed(out), View::Ref) };
                let bound = self.bind(pattern, &Item::One(of, view), value.line)?;
                Ok(format!("let Some({bound}) = {code}"))
            }
            Cond::Test(test) => {
                if let Some((name, "!=")) = null_check(test)
                    && let Some(local) = self.local(name).cloned()
                    && let Ty::Option(of) = &local.ty
                {
                    let (bound, code) = self.narrow(name, &local, of);
                    return Ok(format!("let Some({bound}) = {code}"));
                }
                self.test(test)
            }
        }
    }

    pub(super) fn narrow(&mut self, name: &str, local: &Local, of: &Ty) -> (String, String) {
        let value = self.env.is_value(of);
        let view = if value { View::Own } else { View::Ref };
        let code = if value || local.view == View::Ref { local.rust.clone() } else { format!("&{}", local.rust) };
        self.declare(name, Local { ty: of.clone(), view, ..local.clone() });
        (local.rust.clone(), code)
    }

    /// A condition for `if`: a bool, never a number or an array by accident.
    pub(super) fn test(&mut self, test: &Expr) -> Res<String> {
        let out = self.emit_expr(test, Some(&Ty::Bool))?;
        match &out.ty {
            Ty::Bool | Ty::Unknown => Ok(bare(&out.code).to_string()),
            Ty::Mask(_) => fail_with(test.line, "this is one bool a lane", "write `any(...)` or `all(...)`"),
            ty => fail(test.line, format!("a condition is a bool, and this is {}", ty.show())),
        }
    }
}

pub(super) fn null_check(test: &Expr) -> Option<(&str, &'static str)> {
    let ExprKind::Binary(op @ ("==" | "!="), a, b) = &test.kind else {
        return None;
    };
    match (&a.kind, &b.kind) {
        (ExprKind::Name(name), ExprKind::Null) => Some((name, op)),
        _ => None,
    }
}
