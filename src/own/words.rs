//! Saying what is wrong in terms of what was written.

use super::build::Build;
use super::{Graph, How, Loan, Path, Step};
use crate::check::{Checked, Shape, sees};
use crate::diag::{Diag, Res, fail_with};
use crate::hir::Fun;
use crate::types::Ty;

pub(super) struct Words<'a> {
    pub checked: &'a Checked,
    pub graph: &'a Graph,
}

impl Build<'_> {
    pub fn describe(&self, path: &Path) -> String {
        Words { checked: self.checked, graph: &self.graph }.path(path)
    }
}

impl Words<'_> {
    pub fn path(&self, path: &Path) -> String {
        let known = &self.graph.vars[path.root];
        if known.name.is_empty() {
            return "this value".into();
        }
        let mut ty = known.ty.clone();
        let mut out = known.name.clone();
        for step in &path.steps {
            ty = match (step, &ty) {
                (Step::Deref, Ty::View(of) | Ty::MutRef(of)) => (**of).clone(),
                (Step::Index, Ty::Array(of) | Ty::Fixed(of, _)) => {
                    out.push_str("[...]");
                    (**of).clone()
                }
                (Step::Field(at), _) => match self.checked.shapes.get(&ty) {
                    Some(Shape::Struct(fields)) => {
                        let (name, of) = &fields[*at];
                        match &ty {
                            Ty::Tuple(_) => out.push_str(&format!("[{name}]")),
                            _ => out.push_str(&format!(".{name}")),
                        }
                        of.clone()
                    }
                    _ => break,
                },
                (Step::Payload(variant, at), _) => match self.checked.shapes.get(&ty) {
                    Some(Shape::Enum(variants)) => variants[*variant].1[*at].1.clone(),
                    _ => break,
                },
                _ => break,
            };
        }
        format!("`{out}`")
    }

    pub fn conflict(
        &self,
        path: &Path,
        how: &How,
        loan: &Loan,
        line: u32,
        later: Option<u32>,
    ) -> Diag {
        let (shown, lent) = (self.path(path), self.path(&loan.path));
        let does = if loan.mutable { "may change" } else { "looks at" };
        let message = match how {
            How::End if self.graph.vars[path.root].name.is_empty() => {
                "this looks into a value that nobody keeps".to_string()
            }
            How::End => format!("this looks into {shown}, which ends with the block it is in"),
            How::Look => format!("{shown} is read here while something else may still change it"),
            How::Change | How::Lend(_) if loan.mutable => {
                format!("{shown} is changed here from two sides at once")
            }
            How::Change | How::Lend(_) => {
                format!("{shown} changes here while something still looks at it")
            }
            How::Move => format!("{shown} is moved here while something still looks at it"),
        };
        if *how == How::End {
            let line = if line == 0 || loan.line > 0 { loan.line } else { line };
            let help = match self.graph.vars[path.root].name.is_empty() {
                true => "give it a name first: `const it = ...`",
                false => "give back a copy, `.clone()`",
            };
            return Diag { module: None, line, message, help: Some(help.into()) };
        }
        let since =
            if loan.line == line { "this line".to_string() } else { format!("line {}", loan.line) };
        let until = match later {
            Some(later) if later != loan.line && later != line => {
                format!(", and line {later} still needs that")
            }
            _ => String::new(),
        };
        let help = format!("{since} {does} {lent}{until}: do one after the other, or `.clone()`");
        Diag { module: None, line, message, help: Some(help) }
    }
}

/// Nothing that lasts may keep a view: nobody could say for how long.
pub(super) fn no_kept_views(checked: &Checked, fun: &Fun) -> Res<()> {
    for local in &fun.locals {
        if let Some(keeper) = keeps(checked, &local.ty) {
            return fail_with(
                local.line,
                format!("{} would keep a view, which is only for looking", keeper.show()),
                "keep a copy, `.clone()`",
            );
        }
    }
    Ok(())
}

fn keeps(checked: &Checked, ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::View(of) | Ty::MutRef(of) => {
            keeps(checked, of).or_else(|| sees(of).then(|| ty.clone()))
        }
        Ty::Array(of) | Ty::Fixed(of, _) | Ty::Soa(of, _) if sees(of) => Some(ty.clone()),
        Ty::Array(of) | Ty::Fixed(of, _) => keeps(checked, of),
        Ty::Named(_, args) if args.iter().any(|arg| sees(arg)) => Some(ty.clone()),
        Ty::Option(of) => keeps(checked, of),
        Ty::Result(a, b) => keeps(checked, a).or_else(|| keeps(checked, b)),
        Ty::Tuple(all) => all.iter().find_map(|ty| keeps(checked, ty)),
        _ => None,
    }
}
