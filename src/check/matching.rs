//! `match`: the first arm that fits, and none left out.

use super::items::leaves;
use super::ops::both;
use super::shapes::SOME;
use super::unify::VarKind;
use super::{Checker, Shape};
use crate::ast::{self, Arm, ArrowBody, ExprKind, MatchPattern, Pattern};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::Ty;

/// What an arm asks of the value, and the names it gives to parts of it.
struct Fit {
    /// Nothing when it always fits.
    test: Option<Expr>,
    names: Vec<(String, Expr)>,
    covers: Covers,
}

enum Covers {
    All,
    Variant(usize),
    Bool(bool),
    Some,
}

impl Checker<'_> {
    pub fn match_expr(
        &mut self,
        of: &ast::Expr,
        arms: &[Arm],
        want: Option<&Ty>,
        used: bool,
        line: u32,
    ) -> Res<Expr> {
        let of = self.expr(of, None)?;
        self.known(&of.ty, line)?;
        let of = self.look(of);
        let of = self.hold(of);
        let ty = match want {
            Some(want) if !self.is_open(want) => self.find(want),
            _ => self.var(VarKind::Any),
        };
        let used = used && self.find(&ty) != Ty::Unit;
        let result = self.local("", ty.clone(), true, line);
        if used {
            self.emit(Stmt::Declare(result));
        }
        let label = self.label();
        let mut left = self.uncovered(&of, line)?;
        let mut all = false;
        let (body, ()) = self.block(|s| {
            for arm in arms {
                if all {
                    return fail(
                        arm.patterns.first().and_then(line_of).unwrap_or(line),
                        "no value gets to this arm",
                    );
                }
                let mut fits =
                    arm.patterns.iter().map(|p| s.fit(p, &of, line)).collect::<Res<Vec<_>>>()?;
                if arm.guard.is_none() {
                    for fit in &fits {
                        match fit.covers {
                            Covers::All if fit.test.is_none() => all = true,
                            Covers::All => {}
                            Covers::Variant(at) => left.retain(|(i, _)| *i != at),
                            Covers::Bool(value) => left.retain(|(i, _)| *i != usize::from(value)),
                            Covers::Some => left.retain(|(i, _)| *i != SOME),
                        }
                    }
                }
                let names =
                    if fits.len() == 1 { std::mem::take(&mut fits[0].names) } else { Vec::new() };
                if fits.iter().any(|fit| !fit.names.is_empty()) {
                    return fail(line, "patterns joined by `|` cannot name what they find");
                }
                let tests = fits.into_iter().map(|fit| fit.test);
                let test = tests.reduce(|a, b| Some(both("||", a?, b?, line))).flatten();
                let (run, ()) = s.block(|s| {
                    for (name, place) in names {
                        s.bind_pattern(&Pattern::Name(name), place, false, line)?;
                    }
                    if let Some(guard) = &arm.guard {
                        let guard = s.test(guard)?;
                        let (run, ()) =
                            s.block(|s| s.arm(arm, &ty, used.then_some(result), label, line))?;
                        s.emit(Stmt::If(guard, run, Vec::new()));
                        return Ok(());
                    }
                    s.arm(arm, &ty, used.then_some(result), label, line)
                })?;
                let stmt = match test {
                    Some(test) => Stmt::If(test, run, Vec::new()),
                    None => Stmt::Scope { label: s.label(), body: run },
                };
                s.emit(stmt);
            }
            Ok(())
        })?;
        if !all && !left.is_empty() {
            let names: Vec<_> = left.iter().map(|(_, name)| name.clone()).collect();
            return fail_with(
                line,
                format!("this does not say what to do with {}", names.join(", ")),
                "add an arm for it, or `_ => ...` for the rest",
            );
        }
        self.emit(Stmt::Scope { label, body });
        if !used {
            return Ok(Expr::new(Kind::Unit, Ty::Unit, line));
        }
        let result = self.local_place(result, line);
        // A view is given on, and what it looks at stays where it is.
        Ok(if let Kind::Deref(_) = result.kind { result } else { self.moved(result) })
    }

    fn arm(
        &mut self,
        arm: &Arm,
        ty: &Ty,
        result: Option<usize>,
        label: usize,
        line: u32,
    ) -> Res<()> {
        match (&arm.body, result) {
            (ArrowBody::Block(body), result) => {
                self.stmts(body)?;
                if leaves(body) {
                    return Ok(());
                }
                if result.is_some() {
                    return fail_with(
                        line,
                        "this arm gives no value",
                        "write `=> value`, without braces",
                    );
                }
            }
            (ArrowBody::Expr(value), Some(result)) => {
                let value = self.value(value, ty)?;
                self.emit(Stmt::Set(result, value));
            }
            (ArrowBody::Expr(value), None) => {
                let value = self.expr(value, None)?;
                let value = self.look(value);
                self.emit(Stmt::Expr(value));
            }
        }
        self.emit(Stmt::Break(label));
        Ok(())
    }

    /// Everything the value may be, when that is a short list.
    fn uncovered(&mut self, of: &Expr, line: u32) -> Res<Vec<(usize, String)>> {
        let ty = self.find(&of.ty);
        Ok(match (&ty, self.shape(&ty, line)?) {
            (Ty::Option(_), _) => vec![(0, "null".into()), (SOME, "a value".into())],
            (Ty::Bool, _) => vec![(0, "false".into()), (1, "true".into())],
            (_, Some(Shape::Enum(variants))) => {
                let quoted = |(name, fields): &(String, Vec<_>)| {
                    let upper = !fields.is_empty() || name.starts_with(char::is_uppercase);
                    if upper { name.clone() } else { format!("'{name}'") }
                };
                variants.iter().map(quoted).enumerate().collect()
            }
            _ => vec![(usize::MAX, format!("any other {}", ty.show()))],
        })
    }

    fn fit(&mut self, pattern: &MatchPattern, of: &Expr, line: u32) -> Res<Fit> {
        let always = |names| Fit { test: None, names, covers: Covers::All };
        let ty = self.find(&of.ty);
        let inner = match &ty {
            Ty::Option(_) => Some(self.payload(of, SOME, 0, line)?),
            _ => None,
        };
        Ok(match pattern {
            MatchPattern::Any => always(Vec::new()),
            MatchPattern::Null => {
                let test = Some(self.holds(of, 0, line));
                Fit { test, names: Vec::new(), covers: Covers::Variant(0) }
            }
            MatchPattern::Name(name) => match inner {
                Some(there) => {
                    let test = Some(self.holds(of, SOME, line));
                    Fit { test, names: vec![(name.clone(), there)], covers: Covers::Some }
                }
                None => always(vec![(name.clone(), of.clone())]),
            },
            // A pattern for what is inside also says that there is something.
            _ if inner.is_some() => {
                let there = inner.unwrap_or_else(|| of.clone());
                let fit = self.fit(pattern, &there, line)?;
                let some = self.holds(of, SOME, line);
                let test = match fit.test {
                    Some(test) => both("&&", some, test, line),
                    None => some,
                };
                Fit { test: Some(test), names: fit.names, covers: Covers::All }
            }
            MatchPattern::Literal(literal) => self.fit_literal(literal, of, &ty)?,
            MatchPattern::Variant(name, fields) => {
                let Some(Shape::Enum(variants)) = self.shape(&ty, line)? else {
                    let named = ast::Expr { kind: ExprKind::Name(name.clone()), line };
                    let is_const =
                        self.lookup(name).is_some_and(|key| self.consts.contains_key(&key));
                    if fields.is_empty() && is_const {
                        return self.fit_literal(&named, of, &ty);
                    }
                    return fail(line, format!("{} has no `{name}`", ty.show()));
                };
                let Some(at) = variants.iter().position(|(n, _)| n == name) else {
                    return fail(line, format!("{} has no `{name}`", ty.show()));
                };
                let mut names = Vec::new();
                for field in fields {
                    let Some(i) = variants[at].1.iter().position(|(f, _)| f == field) else {
                        return fail(line, format!("{name} has no field `{field}`"));
                    };
                    names.push((field.clone(), self.payload(of, at, i, line)?));
                }
                Fit { test: Some(self.holds(of, at, line)), names, covers: Covers::Variant(at) }
            }
        })
    }

    fn fit_literal(&mut self, literal: &ast::Expr, of: &Expr, ty: &Ty) -> Res<Fit> {
        let line = literal.line;
        let fit = |test, covers| Fit { test: Some(test), names: Vec::new(), covers };
        if let ExprKind::Range(from, to, inclusive) = &literal.kind {
            let from = self.value(from, ty)?;
            let to = self.value(to, ty)?;
            let above = self.compare(">=", of.clone(), from, line)?;
            let below = self.compare(if *inclusive { "<=" } else { "<" }, of.clone(), to, line)?;
            return Ok(fit(both("&&", above, below, line), Covers::All));
        }
        let value = self.value(literal, ty)?;
        Ok(match value.kind {
            Kind::Variant(at, _) => fit(self.holds(of, at, line), Covers::Variant(at)),
            Kind::Bool(yes) => {
                let test = self.compare("==", of.clone(), value, line)?;
                fit(test, Covers::Bool(yes))
            }
            _ => {
                let test = self.compare("==", of.clone(), value, line)?;
                fit(test, Covers::All)
            }
        })
    }
}

fn line_of(pattern: &MatchPattern) -> Option<u32> {
    match pattern {
        MatchPattern::Literal(literal) => Some(literal.line),
        _ => None,
    }
}
