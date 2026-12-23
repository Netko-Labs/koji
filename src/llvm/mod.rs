//! Checked functions to LLVM's text form. `clang` optimizes it and writes the
//! machine code; everything before that is decided here.

mod arith;
mod calls;
mod choices;
mod consts;
mod convert;
mod glue;
mod lanes;
mod layout;
mod library;
mod lists;
mod memory;
mod ops;
mod places;
mod runtime;
mod stmts;
mod values;
mod words;
mod write;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write;

use crate::check::Checked;
use crate::hir::{Block, Expr, Kind, Label, Local, LocalId, Stmt};
use crate::types::Ty;

pub use library::header;

/// Something made for a type the first time it is needed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Glue {
    Drop(Ty),
    Clone(Ty),
}

/// What a block has to give back when it ends.
#[derive(Default)]
struct Scope {
    drops: Vec<Drop>,
    label: Option<(Label, String, String)>,
    /// How many choices deep the code being written is, inside this scope.
    choices: usize,
}

#[derive(Clone)]
struct Drop {
    at: String,
    ty: Ty,
    /// Made on some paths only, so what is there may be nothing.
    maybe: bool,
}

/// The function being written.
#[derive(Default)]
struct Func {
    entry: String,
    body: String,
    count: usize,
    /// After a jump: nothing is written until the next block starts.
    dead: bool,
    here: String,
    scopes: Vec<Scope>,
    slots: HashMap<LocalId, String>,
    locals: Vec<Local>,
    ret: Ty_,
    module: usize,
}

/// What clang is given.
pub struct Module {
    pub text: String,
    /// `main`, or what C may call.
    pub exported: Vec<Exported>,
}

pub struct Exported {
    pub ret: String,
    pub name: String,
    pub params: String,
}

impl Exported {
    pub fn head(&self) -> String {
        format!("define {} @{}({})", self.ret, quoted(&self.name), self.params)
    }
}

/// What a function gives back, and how.
#[derive(Default, Clone)]
struct Ty_(Option<Ty>);

pub struct Gen<'a> {
    checked: &'a Checked,
    paths: Vec<String>,
    types: String,
    globals: String,
    functions: String,
    named: HashMap<Ty, String>,
    texts: HashMap<String, usize>,
    glue: HashMap<Glue, usize>,
    waiting: VecDeque<(Glue, usize)>,
    closures: VecDeque<(crate::hir::Closure, Vec<LocalId>, Vec<Local>, usize)>,
    declared: HashSet<String>,
    exported: Vec<Exported>,
    f: Func,
}

/// The whole program as one LLVM module.
pub fn generate(checked: &Checked, paths: Vec<String>) -> Module {
    let mut g = Gen {
        checked,
        paths,
        types: String::new(),
        globals: String::new(),
        functions: String::new(),
        named: HashMap::new(),
        texts: HashMap::new(),
        glue: HashMap::new(),
        waiting: VecDeque::new(),
        closures: VecDeque::new(),
        declared: runtime::DECLARED.iter().map(|name| name.to_string()).collect(),
        exported: Vec::new(),
        f: Func::default(),
    };
    for at in 0..checked.globals.len() {
        g.global(at);
    }
    for fun in 0..checked.funs.len() {
        g.function(fun);
    }
    if let Some(main) = &checked.main {
        g.main(main);
    }
    g.exports();
    while let Some((glue, id)) = g.waiting.pop_front() {
        g.write_glue(&glue, id);
    }
    let text = format!("{}\n{}\n{}\n{}", runtime::RUNTIME, g.types, g.globals, g.functions);
    Module { text, exported: g.exported }
}

impl Gen<'_> {
    fn function(&mut self, id: usize) {
        let fun = &self.checked.funs[id];
        if fun.is_extern {
            self.declare_extern(id);
            return;
        }
        let head = format!("define internal {} @{}", self.returns(&fun.ret), quoted(&fun.symbol));
        let func = Func {
            locals: fun.locals.clone(),
            ret: Ty_(Some(fun.ret.clone())),
            module: fun.module,
            ..Func::default()
        };
        self.write_function(&head, func, &fun.params.clone(), &[], &fun.body);
        while let Some((closure, captured, locals, module)) = self.closures.pop_front() {
            let head =
                format!("define internal {} @closure.{}", self.returns(&closure.ret), closure.id);
            let ret = Ty_(Some(closure.ret.clone()));
            let func = Func { locals, ret, module, ..Func::default() };
            self.write_function(&head, func, &closure.params, &captured, &closure.body);
        }
    }

    fn write_function(
        &mut self,
        head: &str,
        func: Func,
        params: &[LocalId],
        captured: &[LocalId],
        body: &Block,
    ) {
        self.f = Func { here: "start".into(), ..func };
        self.open();
        let mut heads = Vec::new();
        let ret = self.f.ret.0.clone().unwrap_or(Ty::Unit);
        if !self.is_imm(&ret) {
            heads.push("ptr noalias %ret".to_string());
        }
        if head.contains("@closure.") {
            heads.push("ptr noalias readonly %env".into());
            for (at, id) in captured.iter().enumerate() {
                let place = self.let_(format!("getelementptr ptr, ptr %env, i64 {at}"));
                let slot = self.let_(format!("load ptr, ptr {place}, !nonnull !0, !noundef !0"));
                self.f.slots.insert(*id, slot);
            }
        }
        let changed = changed_params(body, params);
        for (at, id) in params.iter().enumerate() {
            let ty = self.f.locals[*id].ty.clone();
            heads.push(format!("{} %a{at}", self.param(&ty)));
            if !self.is_imm(&ty) && (self.needs_drop(&ty) || !changed.contains(id)) {
                self.f.slots.insert(*id, format!("%a{at}"));
            } else {
                let slot = self.slot(*id);
                if self.is_imm(&ty) {
                    self.store(&ty, &format!("%a{at}"), &slot);
                } else {
                    self.copy_mem(&slot, &format!("%a{at}"), &ty);
                }
            }
            let slot = self.slot(*id);
            self.drop_later(&slot, &ty);
        }
        self.block(body);
        self.close();
        if !self.f.dead {
            // The checker knows better: every path has returned by now.
            self.line(if ret == Ty::Unit { "ret void" } else { "unreachable" });
        }
        let _ = writeln!(
            self.functions,
            "{head}({}) nounwind {{\n{}  br label %start\nstart:\n{}}}\n",
            heads.join(", "),
            self.f.entry,
            self.f.body
        );
    }
}

/// Parameters a function writes to, which it must not do to the caller's.
fn changed_params(body: &Block, params: &[LocalId]) -> HashSet<LocalId> {
    use crate::check::root;
    let mut changed = HashSet::new();
    let mut body = body.clone();
    fn assigned(body: &[Stmt], changed: &mut HashSet<LocalId>) {
        for stmt in body {
            match stmt {
                Stmt::Assign(place, _) => changed.extend(root(place)),
                Stmt::If(_, a, b) => {
                    assigned(a, changed);
                    assigned(b, changed);
                }
                Stmt::Loop { body, step, .. } => {
                    assigned(body, changed);
                    assigned(step, changed);
                }
                Stmt::Scope { body, .. } => assigned(body, changed),
                _ => {}
            }
        }
    }
    assigned(&body, &mut changed);
    crate::hir::visit(&mut body, &mut |e: &mut Expr| match &e.kind {
        Kind::BorrowMut(place) => changed.extend(root(place)),
        Kind::Block(block, _) => assigned(block, &mut changed),
        Kind::Closure(closure) => assigned(&closure.body, &mut changed),
        _ => {}
    });
    changed.retain(|id| params.contains(id));
    changed
}

pub(crate) fn quoted(symbol: &str) -> String {
    let mut out = String::from("\"");
    for byte in symbol.bytes() {
        match byte {
            b'"' | b'\\' | 0..0x20 | 0x7f.. => {
                let _ = write!(out, "\\{byte:02X}");
            }
            byte => out.push(byte.into()),
        }
    }
    out.push('"');
    out
}
