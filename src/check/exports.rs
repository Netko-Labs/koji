//! Where a program starts, and what of it a C caller may use.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Checker, Ctx, Export, FunDecl, Main, Shape};
use crate::ast::{Function, Item};
use crate::diag::{Res, fail_with};
use crate::parser::parse;
use crate::types::Ty;

impl Checker<'_> {
    pub fn main_of(&mut self, tests: bool) -> Res<Option<Main>> {
        if tests {
            let decl = self.test_main()?;
            return Ok(Some(Main { fun: self.instance(&decl, Vec::new())?, says: None }));
        }
        let key = format!("main@{}", self.program.main);
        let Some(decl) = self.funs.get(&key).cloned() else { return Ok(None) };
        let line = decl.ast.line;
        let (fun, sig) = (self.instance(&decl, Vec::new())?, self.sig(&decl, &[], line)?);
        let says = match &sig.ret {
            Ty::Result(_, err) => {
                let says = self.funs[self.program.std("printFailure")].clone();
                Some(self.instance(&says, vec![(**err).clone()])?)
            }
            _ => None,
        };
        let plain = matches!(&sig.ret, Ty::Unit)
            || matches!(&sig.ret, Ty::Result(ok, _) if **ok == Ty::Unit);
        if !plain || !sig.params.is_empty() {
            return fail_with(
                line,
                "`main` is given nothing and gives nothing back",
                "write `function main() {`",
            );
        }
        Ok(Some(Main { fun, says }))
    }

    /// What the file asked for says at its top level, checked even where
    /// nothing calls it: a mistake is a mistake.
    pub fn roots(&mut self, library: bool) -> Res<Vec<Export>> {
        let mut exports = Vec::new();
        let main = self.program.main;
        for item in self.program.modules[main].items.clone() {
            match item {
                Item::Function(f) if f.generics.is_empty() => {
                    let decl = self.funs[&format!("{}@{main}", f.name)].clone();
                    if decl.ast.params.iter().any(|p| matches!(p.ty, Ty::Fn(..))) {
                        continue;
                    }
                    let fun = self.instance(&decl, Vec::new())?;
                    if library && f.export {
                        exports.push(Export { name: f.name, fun });
                    }
                }
                Item::Struct(s) if s.generics.is_empty() => {
                    let key = format!("{}@{main}", s.name);
                    if library && s.export {
                        exports.extend(self.maker(&s.name, &key)?);
                    }
                    let mut methods: Vec<_> =
                        self.methods.iter().filter(|((of, _), _)| *of == key).collect();
                    methods.sort();
                    let methods: Vec<_> = methods.into_iter().map(|(_, fun)| fun.clone()).collect();
                    for method in methods {
                        let decl = self.funs[&method].clone();
                        let open = decl.ast.params.iter().any(|p| matches!(p.ty, Ty::Fn(..)));
                        if open || !decl.ast.generics.is_empty() {
                            continue;
                        }
                        let fun = self.instance(&decl, Vec::new())?;
                        if library && s.export && decl.ast.export {
                            exports.push(Export {
                                name: format!("{}_{}", s.name, decl.ast.name),
                                fun,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(exports)
    }

    /// `PaintOrder_new`, for a class that can start empty.
    fn maker(&mut self, name: &str, key: &str) -> Res<Option<Export>> {
        let main = self.program.main;
        let own = Ctx {
            module: main,
            scopes: vec![HashMap::new()],
            blocks: vec![Vec::new()],
            ..Ctx::default()
        };
        let outside = std::mem::replace(&mut self.f, own);
        let starts = self.empty(&Ty::Named(key.into(), vec![]), 0).is_ok();
        self.f = outside;
        if !starts || self.is_copy(&Ty::Named(key.into(), vec![])) {
            return Ok(None);
        }
        let source = format!("function make(): {name} {{ return new {name}() }}");
        let Some(Item::Function(ast)) = parse(&source)?.pop() else { return Ok(None) };
        let ast = Function { line: self.structs[key].ast.line, ..ast };
        let decl =
            FunDecl { key: format!("{key}.new"), module: main, ast, this: None, is_extern: false };
        let fun = self.instance(&Rc::new(decl), Vec::new())?;
        Ok(Some(Export { name: format!("{name}_new"), fun }))
    }

    /// Refuses what C has no way to say.
    pub fn check_exports(&mut self, exports: &[Export]) -> Res<()> {
        for export in exports {
            let fun = &self.out[export.fun];
            let (line, module) = (fun.line, fun.module);
            let params: Vec<Ty> = fun.params.iter().map(|id| fun.locals[*id].ty.clone()).collect();
            let ret = fun.ret.clone();
            for ty in &params {
                let fits = match ty {
                    Ty::View(of) => self.is_c_list(of) || self.is_c_named(of),
                    Ty::MutRef(of) => self.is_c_list(of) && **of != Ty::Str || self.is_c_named(of),
                    ty => self.is_copy(ty) && self.is_c(ty),
                };
                if !fits {
                    return fail_with(
                        line,
                        format!("`{}` takes {}, which C cannot give it", export.name, ty.show()),
                        "take numbers, strings, arrays of numbers, plain structs or a class",
                    )
                    .map_err(|d| d.within(module));
                }
            }
            if ret != Ty::Unit && !self.is_c(&ret) && !self.is_c_named(&ret) {
                return fail_with(
                    line,
                    format!("`{}` gives back {}, which C cannot take", export.name, ret.show()),
                    "give back a number, a plain struct or a class, or fill an array it gave you",
                )
                .map_err(|d| d.within(module));
            }
        }
        Ok(())
    }

    fn is_c_list(&mut self, ty: &Ty) -> bool {
        match ty {
            Ty::Str => true,
            Ty::Array(of) => self.is_copy(of) && self.is_c(of),
            _ => false,
        }
    }

    fn is_c_named(&mut self, ty: &Ty) -> bool {
        matches!(ty, Ty::Named(_, args) if args.is_empty())
            && matches!(self.shape(ty, 0), Ok(Some(Shape::Struct(_))))
            && (!self.is_copy(ty) || self.is_c(ty))
    }

    /// Data that C lays out as we do.
    fn is_c(&mut self, ty: &Ty) -> bool {
        match ty {
            Ty::Num(_) | Ty::Bool | Ty::Lanes(..) | Ty::Mask(_) => true,
            Ty::Fixed(of, _) => self.is_c(of),
            Ty::Named(_, args) if args.is_empty() => match self.shape(ty, 0) {
                Ok(Some(Shape::Struct(fields))) => {
                    !fields.is_empty() && fields.iter().all(|(_, ty)| self.is_c(ty))
                }
                Ok(Some(Shape::Enum(variants))) => {
                    variants.iter().all(|(_, fields)| fields.is_empty())
                }
                _ => false,
            },
            _ => false,
        }
    }
}
