//! Where an expression points.

use super::build::Build;
use super::{Event, Path, Step};
use crate::diag::Res;
use crate::hir::{Expr, Kind};

impl Build<'_> {
    /// The path of a place, after doing what it takes to find it. None for what
    /// is part of the program itself, and never changes or ends.
    pub fn place(&mut self, e: &Expr) -> Res<Option<Path>> {
        let line = e.line;
        let inside = |path: Option<Path>, step: Step| {
            path.map(|mut path| {
                path.steps.push(step);
                path
            })
        };
        Ok(match &e.kind {
            Kind::Local(id) => Some(Path { root: *id, steps: Vec::new() }),
            Kind::Global(_) => None,
            Kind::Field(of, at) => inside(self.place(of)?, Step::Field(*at)),
            Kind::Payload(of, variant, at) => inside(self.place(of)?, Step::Payload(*variant, *at)),
            Kind::Index(of, at, _) => {
                let path = self.place(of)?;
                self.expr(at)?;
                inside(path, Step::Index)
            }
            Kind::Deref(of) if of.is_place() => inside(self.place(of)?, Step::Deref),
            Kind::Deref(of) => {
                let from = self.expr(of)?;
                let var = self.unnamed(&of.ty);
                self.say(Event::Hold { var, from, loan: None, line });
                Some(Path { root: var, steps: vec![Step::Deref] })
            }
            Kind::Temp(value) if matches!(value.kind, Kind::Str(_)) => None,
            Kind::Temp(value) => Some(self.made(value)?),
            _ => Some(self.made(e)?),
        })
    }

    /// A value put somewhere until its scope ends.
    fn made(&mut self, value: &Expr) -> Res<Path> {
        let from = self.expr(value)?;
        let var = self.unnamed(&value.ty);
        self.say(Event::New(var));
        self.say(Event::Hold { var, from, loan: None, line: value.line });
        if let Some(scope) = self.scopes.last_mut() {
            scope.made.push(var);
        }
        Ok(Path { root: var, steps: Vec::new() })
    }
}
