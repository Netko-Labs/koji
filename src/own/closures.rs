//! A function inside another, and what it uses of it.

use std::collections::HashSet;

use super::build::{Build, finish};
use super::{Event, How, Loan, Path, Step, Var};
use crate::diag::Res;
use crate::hir::{Closure, LocalId};
use crate::types::Ty;

impl Build<'_> {
    /// Checked on its own, and here the looks it takes at what is around it.
    pub fn closure(&mut self, closure: &Closure, ty: &Ty, line: u32) -> Res<Vec<Var>> {
        let mut own: HashSet<LocalId> = closure.params.iter().copied().collect();
        crate::llvm::declared(&closure.body, &mut own);
        let around: Vec<Var> = (0..self.fun.locals.len()).filter(|id| !own.contains(id)).collect();
        let mut inner = Build::new(self.checked, self.fun, self.trusted, Some(own));
        inner.graph.captured = around;
        inner.body(&closure.params, &closure.body)?;
        finish(self.checked, &inner.graph)?;

        let mut from = Vec::new();
        for (path, mutable) in inner.captures() {
            let how = if mutable { How::Lend(None) } else { How::Look };
            self.say(Event::Use { path: path.clone(), how, line });
            let root = path.root;
            let loan = self.loan(Loan { path, mutable, line, param: None });
            from.extend(self.holder(ty, vec![root], Some(loan), line));
        }
        Ok(self.holder(ty, from, None, line))
    }

    /// The places from around it that a closure uses, as far as the first
    /// element: which one that is, only it knows.
    fn captures(&self) -> Vec<(Path, bool)> {
        let Some(own) = &self.own else { return Vec::new() };
        let mut all: Vec<(Path, bool)> = Vec::new();
        for event in self.graph.blocks.iter().flat_map(|block| &block.events) {
            let Event::Use { path, how, .. } = event else { continue };
            if path.root >= self.fun.locals.len() || own.contains(&path.root) || *how == How::End {
                continue;
            }
            let cut = path.steps.iter().position(|s| *s == Step::Index).unwrap_or(path.steps.len());
            let path = Path { root: path.root, steps: path.steps[..cut].to_vec() };
            let changes = *how != How::Look;
            match all.iter_mut().find(|(known, _)| *known == path) {
                Some((_, mutable)) => *mutable |= changes,
                None => all.push((path, changes)),
            }
        }
        all
    }
}
