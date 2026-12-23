//! Constants at the top level: numbers and text go where they are used, and a
//! list is laid out once.

use super::{Checker, Ctx};
use crate::diag::{Res, fail_with};
use crate::hir::{self, Expr, Kind, Stmt};
use crate::types::Ty;

impl Checker<'_> {
    pub fn constant(&mut self, key: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let decl = self.consts[key].clone();
        if self.f.constants.iter().any(|name| name == key) {
            let name = key.split('@').next().unwrap_or(key);
            return fail_with(
                line,
                format!("`{name}` is made of itself"),
                "give it a value of its own",
            );
        }
        self.f.constants.push(key.to_string());
        let got = self.constant_value(key, &decl, want, line);
        self.f.constants.pop();
        got
    }

    fn constant_value(
        &mut self,
        key: &str,
        decl: &super::ConstDecl,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let ty = match &decl.ty {
            Some(ty) => {
                Some(self.elsewhere(decl.module, Default::default(), |s| s.resolve(ty, decl.line))?)
            }
            None => None,
        };
        let is_list =
            Self::is_list(&decl.value) || matches!(ty, Some(Ty::Array(_) | Ty::Fixed(..)));
        if is_list {
            return self.global(key, decl, ty.as_ref(), line);
        }
        let hint = ty.as_ref().or(want).cloned();
        let mut value = self.elsewhere(decl.module, Default::default(), |s| match &ty {
            Some(ty) => s.value(&decl.value, ty),
            None => s.expr(&decl.value, hint.as_ref()),
        })?;
        if runs(&mut value) {
            return has_to_run(decl.line).map_err(|d| d.within(decl.module));
        }
        Ok(Expr { line, ..value })
    }

    /// Laid out when compiling, and never copied by whoever reads it.
    fn global(
        &mut self,
        key: &str,
        decl: &super::ConstDecl,
        ty: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        if let Some(&at) = self.global_keys.get(key) {
            return Ok(Expr::new(Kind::Global(at), self.globals[at].ty.clone(), line));
        }
        let closures_from = self.closures.len();
        let constants = self.f.constants.clone();
        let own = Ctx { module: decl.module, constants, closures_from, ..Ctx::default() };
        let outside = std::mem::replace(&mut self.f, own);
        let got = self.global_value(decl, ty).map_err(|d| d.within(decl.module));
        self.f = outside;
        let value = got?;
        let at = self.globals.len();
        let ty = value.ty.clone();
        self.globals.push(value);
        self.global_keys.insert(key.to_string(), at);
        Ok(Expr::new(Kind::Global(at), ty, line))
    }

    fn global_value(&mut self, decl: &super::ConstDecl, ty: Option<&Ty>) -> Res<Expr> {
        self.f.scopes.push(Default::default());
        self.f.blocks.push(Vec::new());
        let value = match ty {
            Some(ty) => self.value(&decl.value, ty)?,
            None => {
                let got = self.expr(&decl.value, None)?;
                self.own(got)
            }
        };
        let mut body = vec![Stmt::Expr(value)];
        self.close_all(&mut body)?;
        let Some(Stmt::Expr(mut value)) = body.pop() else { unreachable!("it was just put there") };
        if !is_laid_out(&mut value) {
            return has_to_run(decl.line);
        }
        Ok(value)
    }
}

fn has_to_run(line: u32) -> Res<Expr> {
    fail_with(
        line,
        "a const at the top level is known when compiling, and this has to run",
        "make it a function that gives it back",
    )
}

/// Each use of a constant works it out again, which only sums may do.
fn runs(e: &mut Expr) -> bool {
    let runs_itself = matches!(
        e.kind,
        Kind::Call(..) | Kind::CallClosure(..) | Kind::Block(..) | Kind::Derived(..)
    );
    runs_itself || e.parts().into_iter().any(runs)
}

fn is_laid_out(e: &mut Expr) -> bool {
    use hir::Kind::{Bool, Float, Int, List, Repeat, Str, Struct, Variant, Zero};
    let plain = match &e.kind {
        Int(_) | Float(_) | Bool(_) | Str(_) | Zero | List(_) | Struct(_) | Repeat(_) => true,
        // Nor one that may be null: only the generated code packs those.
        Variant(_, parts) => parts.is_empty() && !matches!(e.ty, Ty::Option(_) | Ty::Result(..)),
        _ => false,
    };
    plain && e.parts().into_iter().all(is_laid_out)
}
