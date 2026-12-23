mod calls;
mod conds;
mod env;
mod exprs;
mod items;
mod iter;
mod literals;
mod matching;
mod methods;
mod mutation;
mod names;
mod ops;
mod soa;
mod stmts;
mod zero;

use std::collections::HashMap;

use crate::ast::Item;
use crate::diag::Res;
use crate::rt;
use crate::types::Ty;
use env::Env;

/// Rust source, and the `.kome` line each of its lines came from.
pub struct Output {
    pub rust: String,
    pub lines: Vec<u32>,
}

/// How a Rust expression holds its value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum View {
    /// A fresh value nobody else holds.
    Own,
    /// A variable, a field or an element: reading it is not yet a borrow.
    Place,
    Ref,
    RefMut,
}

#[derive(Debug, Clone)]
pub(crate) struct Out {
    pub code: String,
    pub ty: Ty,
    pub view: View,
}

#[derive(Debug, Clone)]
pub(crate) struct Local {
    pub rust: String,
    pub ty: Ty,
    pub view: View,
    pub mutable: bool,
}

pub(crate) struct Emit {
    env: Env,
    scopes: Vec<HashMap<String, Local>>,
    lines: Vec<(String, u32)>,
    indent: usize,
    ret: Ty,
    throws: Option<Ty>,
    this: Option<(String, bool)>,
}

/// The `.kome` source of a module as one Rust file that needs nothing else.
pub fn emit(items: &[Item]) -> Res<Output> {
    let mut emit = Emit {
        env: Env::new(items),
        scopes: Vec::new(),
        lines: Vec::new(),
        indent: 0,
        ret: Ty::Unit,
        throws: None,
        this: None,
    };
    for item in items.iter().filter(|i| !matches!(i, Item::Test { .. })) {
        emit.item(item)?;
    }
    emit.soa_types()?;
    emit.tests(items)?;
    emit.runtime();
    let lines = emit.lines.iter().flat_map(|(text, line)| text.split('\n').map(|_| *line)).collect();
    let rust = emit.lines.iter().map(|(text, _)| format!("{text}\n")).collect();
    Ok(Output { rust, lines })
}

impl Emit {
    fn line(&mut self, line: u32, text: impl AsRef<str>) {
        // An empty line still counts as one for the line map.
        let text = format!("{}{}", "    ".repeat(self.indent), text.as_ref());
        self.lines.push((if text.trim().is_empty() { " ".into() } else { text }, line));
    }

    fn runtime(&mut self) {
        let has = |words: &[&str]| {
            self.lines.iter().any(|(text, _)| words.iter().any(|word| text.contains(word)))
        };
        let parts = [
            ("lanes", "Lane, Lanes, Mask", rt::LANES, has(&["Lanes<", "Lanes::", "Mask<", "Lane<"])),
            ("maps", "Map, Set", rt::MAPS, has(&["Map<", "Set<", "Map::", "Set::"])),
        ];
        for (module, names, source, _) in parts.into_iter().filter(|part| part.3) {
            self.line(0, format!("use {module}::{{{names}}};\n"));
            self.line(0, "#[allow(dead_code)]");
            self.line(0, format!("mod {module} {{"));
            for text in source.lines() {
                // An inner doc comment is only allowed first, where it lands.
                self.line(0, format!("    {text}"));
            }
            self.line(0, "}");
        }
    }

    fn local(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn declare(&mut self, name: &str, local: Local) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), local);
        }
    }

    /// Runs `body` with what it writes kept apart, and gives that back.
    fn captured<T>(&mut self, body: impl FnOnce(&mut Self) -> Res<T>) -> Res<(String, T)> {
        let outer = std::mem::take(&mut self.lines);
        let result = body(self);
        let inner = std::mem::replace(&mut self.lines, outer);
        let text = inner.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n");
        Ok((text, result?))
    }
}

impl Out {
    fn own(code: impl Into<String>, ty: Ty) -> Self {
        Out { code: code.into(), ty, view: View::Own }
    }

    fn place(code: impl Into<String>, ty: Ty) -> Self {
        Out { code: code.into(), ty, view: View::Place }
    }

    fn unknown(code: impl Into<String>) -> Self {
        Out::own(code, Ty::Unknown)
    }
}
