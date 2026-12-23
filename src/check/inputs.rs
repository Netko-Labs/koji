//! What a component hangs on, as one number: while it stays the same, so does
//! what it shows, and nothing in there is looked at (`std/ui.koji`, `same`).

use super::Checker;
use super::shapes::Shape;
use crate::ast;
use crate::diag::Res;
use crate::hir::{Expr, Kind};
use crate::types::Ty;

/// More parts than this take longer to look at than most of what they show.
const MOST: usize = 24;

impl Checker<'_> {
    /// 0, which is never the same, for what is not worth a look: a list may be
    /// as long as it likes.
    pub fn inputs(&mut self, args: &[&ast::Expr], line: u32) -> Res<Expr> {
        let word = Ty::Num("u64");
        let int = |n| Expr::new(Kind::Int(n), word.clone(), line);
        let (mut sum, mut all) = (int(1), 0);
        for arg in args {
            let it = self.expr(arg, None)?;
            let ty = self.find(&it.ty);
            match self.weight(&ty)? {
                Some(count) => all += count,
                None => return Ok(int(0)),
            }
            sum = Expr::new(Kind::Derived("hash", ty.boxed(), vec![it, sum]), word.clone(), line);
        }
        Ok(if all > MOST { int(0) } else { sum })
    }

    fn weight(&mut self, ty: &Ty) -> Res<Option<usize>> {
        Ok(match self.find(ty) {
            Ty::Num(_) | Ty::Bool | Ty::Str => Some(1),
            Ty::View(of) | Ty::MutRef(of) => self.weight(&of)?,
            ty @ (Ty::Named(..) | Ty::Option(_) | Ty::Tuple(_)) => {
                let shape = self.shape(&ty, 0)?.unwrap_or(Shape::Struct(Vec::new()));
                let mut all = 1;
                for part in shape.all() {
                    match self.weight(part)? {
                        Some(count) => all += count,
                        None => return Ok(None),
                    }
                }
                Some(all)
            }
            _ => None,
        })
    }
}
