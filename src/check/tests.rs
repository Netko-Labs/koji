//! `kome test`: every `test` becomes a function, and one more runs them.

use std::fmt::Write;
use std::rc::Rc;

use super::{Checker, FunDecl};
use crate::ast::{Function, Item};
use crate::diag::{Res, fail};
use crate::parser::parse;
use crate::program::TESTS;
use crate::types::Ty;

impl Checker<'_> {
    pub fn test_main(&mut self) -> Res<Rc<FunDecl>> {
        let main = self.program.main;
        let Some(module) = self.program.module(TESTS) else {
            return fail(0, "the test library is missing");
        };
        let mut body = String::from("function main() {\nlet run = new TestRun()\n");
        let tests = self.program.modules[main].items.iter().filter_map(|item| match item {
            Item::Test { name, body, line } => Some((name.clone(), body.clone(), *line)),
            _ => None,
        });
        let tests: Vec<_> = tests.collect();
        for (at, (name, code, line)) in tests.into_iter().enumerate() {
            let ast = Function {
                name: format!("test '{name}'"),
                generics: Vec::new(),
                params: Vec::new(),
                ret: Ty::Unit,
                throws: None,
                body: code,
                export: false,
                is_static: false,
                line,
            };
            let key = format!("test{at}@{module}");
            let decl =
                FunDecl { key: key.clone(), module: main, ast, this: None, is_extern: false };
            self.funs.insert(key, Rc::new(decl));
            let name = name.replace('\\', "\\\\").replace('\'', "\\'").replace('\n', "\\n");
            let _ = write!(body, "if (run.starts('{name}')) {{\ntest{at}()\nrun.ends()\n}}\n");
        }
        body.push_str("run.finish()\n}\n");
        let Some(Item::Function(ast)) = parse(&body)?.pop() else {
            return fail(0, "the test runner did not parse");
        };
        Ok(Rc::new(FunDecl {
            key: format!("main@{module}"),
            module,
            ast,
            this: None,
            is_extern: false,
        }))
    }
}
