//! Making structs, classes and variants.

use super::shapes::SOME;
use super::{Binding, Checker, Shape};
use crate::ast::{self, ExprKind, Field};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind};
use crate::types::Ty;

type Given = [(String, ast::Expr)];

impl Checker<'_> {
    pub fn object(
        &mut self,
        given: &Given,
        rest: Option<&ast::Expr>,
        want: Option<&Ty>,
        line: u32,
    ) -> Res<Expr> {
        let ty = match want.map(|w| self.bare(w)) {
            Some(ty @ (Ty::Named(..) | Ty::Soa(..))) => ty,
            Some(ty) if !self.is_open(&ty) => {
                return fail(line, format!("this has fields, and it goes where {} is", ty.show()));
            }
            _ => {
                return fail_with(
                    line,
                    "nothing says what type this is",
                    "name it, `Point({ ... })`, or write `const p: Point = { ... }`",
                );
            }
        };
        let Some(Shape::Struct(fields)) = self.shape(&ty, line)? else {
            return fail_with(
                line,
                format!("{} is one of several, and this does not say which", ty.show()),
                "name it: `Circle({ ... })`",
            );
        };
        let rest = match rest {
            Some(rest) => {
                let rest = self.expr(rest, Some(&ty))?;
                self.expect(&rest.ty, &ty, line)?;
                Some(self.hold(rest))
            }
            None => None,
        };
        let (defaults, module) = match &ty {
            Ty::Named(key, _) => {
                let decl = &self.structs[key];
                (decl.ast.fields.clone(), decl.module)
            }
            _ => (Vec::new(), self.f.module),
        };
        let parts =
            self.parts(&ty.show(), &fields, &defaults, module, given, rest.as_ref(), line)?;
        Ok(Expr::new(Kind::Struct(parts), ty, line))
    }

    #[allow(clippy::too_many_arguments)]
    fn parts(
        &mut self,
        shown: &str,
        fields: &[(String, Ty)],
        defaults: &[Field],
        module: usize,
        given: &Given,
        rest: Option<&Expr>,
        line: u32,
    ) -> Res<Vec<Expr>> {
        if let Some((name, value)) =
            given.iter().find(|(name, _)| fields.iter().all(|(f, _)| f != name))
        {
            return fail(value.line, format!("{shown} has no field `{name}`"));
        }
        let mut parts = Vec::new();
        for (at, (name, ty)) in fields.iter().enumerate() {
            let value = given.iter().find(|(given, _)| given == name).map(|(_, value)| value);
            let default =
                defaults.iter().find(|f| f.name == *name).and_then(|f| f.default.as_ref());
            parts.push(match (value, rest, default) {
                (Some(value), ..) => self.value(value, ty)?,
                (None, Some(rest), _) => {
                    let kind = Kind::Field(rest.clone().boxed(), at);
                    let there = self.through(Expr::new(kind, ty.clone(), line));
                    self.own(there)
                }
                (None, None, Some(default)) => {
                    let subst = self.f.subst.clone();
                    let value = self.elsewhere(module, subst, |s| s.value(default, ty))?;
                    Expr { line, ..value }
                }
                _ => return fail(line, format!("{shown} also needs `{name}`")),
            });
        }
        Ok(parts)
    }

    /// `new Queue()`: every field at its default, or empty.
    pub fn new_object(&mut self, ty: &Ty, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let ty = match (ty, want.map(|w| self.bare(w))) {
            // `new Map()` where a `Map<string, u32>` goes.
            (Ty::Named(name, args), Some(Ty::Named(key, given)))
                if args.is_empty() && self.lookup(name).as_ref() == Some(&key) =>
            {
                Ty::Named(key, given)
            }
            (Ty::Named(name, args), _) if args.is_empty() => self.with_open_args(name, line)?,
            (ty, _) => self.resolve(ty, line)?,
        };
        self.empty(&ty, line)
    }

    /// A class named without its types: they are to be found out.
    pub fn with_open_args(&mut self, name: &str, line: u32) -> Res<Ty> {
        match self.lookup(name).filter(|key| self.structs.contains_key(key)) {
            Some(key) => {
                let count = self.structs[&key].ast.generics.len();
                let args = (0..count).map(|_| self.var(super::unify::VarKind::Any)).collect();
                Ok(Ty::Named(key, args))
            }
            None => self.resolve(&Ty::Named(name.into(), Vec::new()), line),
        }
    }

    pub fn empty(&mut self, ty: &Ty, line: u32) -> Res<Expr> {
        let ty = self.find(ty);
        let zero = Expr::new(Kind::Zero, ty.clone(), line);
        match (&ty, self.shape(&ty, line)?) {
            (Ty::Option(_), _) => Ok(zero),
            (Ty::Named(key, args), Some(Shape::Struct(fields))) => {
                let decl = self.structs[key].clone();
                let names = decl.ast.generics.iter().map(|(name, _)| name.clone());
                let subst: std::collections::HashMap<_, _> =
                    names.zip(args.iter().cloned()).collect();
                let mut parts = Vec::new();
                for ((name, field), given) in fields.iter().zip(&decl.ast.fields) {
                    parts.push(match &given.default {
                        Some(default) => {
                            self.elsewhere(decl.module, subst.clone(), |s| s.value(default, field))?
                        }
                        None => self.empty(field, line).map_err(|d| match d.help {
                            Some(_) => d,
                            None => fail_with::<()>(
                                line,
                                format!("`{name}` has no empty value to start with"),
                                format!("give it one: `{name}: {} = ...`", field.show()),
                            )
                            .unwrap_err(),
                        })?,
                    });
                }
                Ok(Expr::new(Kind::Struct(parts), ty, line))
            }
            (_, Some(Shape::Enum(_))) | (Ty::View(_) | Ty::MutRef(_) | Ty::Fn(..), _) => {
                fail(line, format!("{} has no empty value", ty.show()))
            }
            _ => Ok(zero),
        }
    }

    /// The union a variant is of, and which it is: the wanted one first.
    pub fn find_variant(&mut self, name: &str, want: Option<&Ty>) -> Option<(String, usize)> {
        if let Some(Ty::Named(key, _)) = want.map(|w| self.bare(w))
            && let Some(decl) = self.unions.get(&key)
            && let Some(at) = decl.variants.iter().position(|v| v.name == name)
        {
            return Some((key, at));
        }
        let visible = self.program.modules[self.f.module].names.values();
        let mut found: Vec<_> = visible
            .filter_map(|key| {
                let at = self.unions.get(key)?.variants.iter().position(|v| v.name == name)?;
                Some((key.clone(), at))
            })
            .collect();
        found.sort();
        found.into_iter().next()
    }

    pub fn variant(&mut self, union: &str, at: usize, args: &[ast::Arg], line: u32) -> Res<Expr> {
        let ty = Ty::Named(union.to_string(), Vec::new());
        let decl = self.unions[union].clone();
        let Some(Shape::Enum(variants)) = self.shape(&ty, line)? else {
            return fail(line, format!("{} is not a union", ty.show()));
        };
        let (name, fields) = &variants[at];
        let given = match args {
            [] => Vec::new(),
            [ast::Arg { name: None, value }] => match &value.kind {
                ExprKind::Object { fields, rest: None } => fields.clone(),
                _ => {
                    return fail_with(
                        line,
                        format!("{name} takes its fields"),
                        format!("write `{name}({{ ... }})`"),
                    );
                }
            },
            _ => {
                return fail_with(
                    line,
                    format!("{name} takes its fields"),
                    format!("write `{name}({{ ... }})`"),
                );
            }
        };
        let defaults = &decl.variants[at].fields;
        let parts = self.parts(name, fields, defaults, decl.module, &given, None, line)?;
        Ok(Expr::new(Kind::Variant(at, parts), ty, line))
    }

    pub fn null(&mut self, want: Option<&Ty>, line: u32) -> Expr {
        let ty = match want.map(|w| self.find(w)) {
            Some(ty @ Ty::Option(_)) => ty,
            _ => Ty::Option(self.var(super::unify::VarKind::Any).boxed()),
        };
        Expr::new(Kind::Zero, ty, line)
    }

    /// `x` known not to be null from here on.
    pub fn assume(&mut self, names: &[String]) -> Res<()> {
        for name in names {
            let Some(binding) = self.find_name(name).cloned() else { continue };
            let place = match &binding {
                Binding::Local(id) => self.local_place(*id, 0),
                _ => continue,
            };
            if let Ty::Option(_) = self.find(&place.ty) {
                let place = self.payload(&place, SOME, 0, 0)?;
                self.bind_name(name, Binding::Narrowed(place, Box::new(binding)));
            }
        }
        Ok(())
    }
}
