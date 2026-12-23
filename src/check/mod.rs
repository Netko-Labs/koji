//! From the syntax tree to `hir`: names, types, generics, and every shortcut of
//! the language written out in full.

mod arrows;
mod assign;
mod builtins;
mod calls;
mod coerce;
mod consts;
mod convert;
mod derive;
mod effects;
mod exports;
mod exprs;
mod fails;
mod finish;
mod index;
mod inputs;
mod items;
mod iter;
mod lanes;
mod literals;
mod matching;
mod methods;
mod names;
mod narrow;
mod objects;
mod ops;
mod patterns;
mod places;
mod rand;
mod reduce;
mod shapes;
mod stmts;
mod tests;
mod unify;
mod walk;

use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::ast;
use crate::diag::{Diag, Res};
use crate::hir::{Block, Expr, Fun, Label, Local, LocalId, Stmt};
use crate::program::Program;
use crate::types::Ty;

pub(crate) use effects::root;
pub(crate) use shapes::sees;
pub use shapes::{ERR, SOME, Shape};

/// What a checked program is made of.
pub struct Checked {
    pub funs: Vec<Fun>,
    pub shapes: HashMap<Ty, Shape>,
    pub globals: Vec<Expr>,
    pub main: Option<Main>,
    pub exports: Vec<Export>,
}

/// `main`, and what prints why it failed if it can.
pub struct Main {
    pub fun: usize,
    pub says: Option<usize>,
}

/// A function as C calls it: `PaintOrder_insert`.
pub struct Export {
    pub name: String,
    pub fun: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct FunDecl {
    pub key: String,
    pub module: usize,
    pub ast: ast::Function,
    /// The type a method is on, as its file writes it.
    pub this: Option<Ty>,
    pub is_extern: bool,
}

pub(crate) struct StructDecl {
    pub module: usize,
    pub ast: ast::Struct,
}

pub(crate) struct UnionDecl {
    pub module: usize,
    pub variants: Vec<ast::Variant>,
}

pub(crate) struct ConstDecl {
    pub module: usize,
    pub ty: Option<Ty>,
    pub value: ast::Expr,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub(crate) enum Binding {
    Local(LocalId),
    /// A variable known not to be null here, and what it is besides.
    Narrowed(Expr, Box<Binding>),
    /// `const width = 8`, which has no size until something needs one.
    Literal(ast::Expr),
}

/// Where a `return` goes.
#[derive(Debug, Clone)]
pub(crate) enum Goal {
    Fun {
        ret: Ty,
        throws: Option<Ty>,
    },
    /// Out of an arrow written into a loop: its value, then the way out.
    Inline {
        ret: Ty,
        result: LocalId,
        label: Label,
    },
}

/// The function being checked.
#[derive(Default)]
pub(crate) struct Ctx {
    pub module: usize,
    pub subst: HashMap<String, Ty>,
    pub locals: Vec<Local>,
    pub scopes: Vec<HashMap<String, Binding>>,
    pub blocks: Vec<Block>,
    pub goals: Vec<Goal>,
    /// The loops a person wrote, which are the ones `break` knows.
    pub loops: Vec<Label>,
    pub labels: usize,
    /// The first closure that is this function's.
    pub closures_from: usize,
    /// Constants being worked out, so that one made of itself is found.
    pub constants: Vec<String>,
    /// What a call asked of a type argument: `Ord` of `T`, where.
    pub bounds: Vec<(String, Ty, u32)>,
}

pub(crate) struct Checker<'a> {
    pub program: &'a Program,
    pub funs: HashMap<String, Rc<FunDecl>>,
    pub structs: HashMap<String, Rc<StructDecl>>,
    pub unions: HashMap<String, Rc<UnionDecl>>,
    pub aliases: HashMap<String, (usize, Ty)>,
    pub consts: HashMap<String, Rc<ConstDecl>>,
    /// By the head of a type (`Song@2`, `[]`, `string`) and the method's name.
    pub methods: HashMap<(String, String), String>,
    pub instances: HashMap<(String, Vec<Ty>), usize>,
    pub queue: VecDeque<(usize, Rc<FunDecl>, Vec<Ty>)>,
    pub vars: Vec<unify::Var>,
    pub closures: Vec<(Vec<Ty>, Ty)>,
    pub shapes: HashMap<Ty, Shape>,
    pub reached: HashSet<Ty>,
    pub copying: Vec<Ty>,
    pub globals: Vec<Expr>,
    pub global_keys: HashMap<String, usize>,
    pub out: Vec<Fun>,
    pub f: Ctx,
}

/// Checks a program from its `main`, its tests or its exports.
pub fn check(program: &Program, tests: bool, library: bool) -> Res<Checked> {
    let mut checker = Checker {
        program,
        funs: HashMap::new(),
        structs: HashMap::new(),
        unions: HashMap::new(),
        aliases: HashMap::new(),
        consts: HashMap::new(),
        methods: HashMap::new(),
        instances: HashMap::new(),
        queue: VecDeque::new(),
        vars: Vec::new(),
        closures: Vec::new(),
        shapes: HashMap::new(),
        reached: HashSet::new(),
        copying: Vec::new(),
        globals: Vec::new(),
        global_keys: HashMap::new(),
        out: Vec::new(),
        f: Ctx::default(),
    };
    checker.declare()?;
    let main = checker.main_of(tests)?;
    let exports = checker.roots(library)?;
    checker.drain()?;
    checker.effects()?;
    checker.check_exports(&exports)?;
    Ok(Checked {
        funs: checker.out,
        shapes: checker.shapes,
        globals: checker.globals,
        main,
        exports,
    })
}

impl Checker<'_> {
    /// Checks functions until none is waiting: each may ask for others.
    fn drain(&mut self) -> Res<()> {
        while let Some((id, decl, targs)) = self.queue.pop_front() {
            self.body(id, &decl, targs).map_err(|d| d.within(decl.module))?;
        }
        Ok(())
    }

    pub fn emit(&mut self, stmt: Stmt) {
        self.f.blocks.last_mut().expect("a block to write in").push(stmt);
    }

    pub fn label(&mut self) -> Label {
        self.f.labels += 1;
        self.f.labels
    }

    /// Runs `write` with a block and a scope of its own.
    pub fn block<T>(&mut self, write: impl FnOnce(&mut Self) -> Res<T>) -> Res<(Block, T)> {
        self.f.blocks.push(Vec::new());
        self.f.scopes.push(HashMap::new());
        let result = write(self);
        self.f.scopes.pop();
        let block = self.f.blocks.pop().unwrap_or_default();
        Ok((block, result?))
    }

    pub fn local(&mut self, name: &str, ty: Ty, mutable: bool, line: u32) -> LocalId {
        self.f.locals.push(Local { name: name.into(), ty, mutable, is_param: false, line });
        self.f.locals.len() - 1
    }

    pub fn bind_name(&mut self, name: &str, binding: Binding) {
        let scope = self.f.scopes.last_mut().expect("a scope to name in");
        scope.insert(name.to_string(), binding);
    }

    pub fn find_name(&self, name: &str) -> Option<&Binding> {
        self.f.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    /// Runs `write` as if in another file, with that file's names and `subst`.
    pub fn elsewhere<T>(
        &mut self,
        module: usize,
        subst: HashMap<String, Ty>,
        write: impl FnOnce(&mut Self) -> Res<T>,
    ) -> Res<T> {
        let module = std::mem::replace(&mut self.f.module, module);
        let subst = std::mem::replace(&mut self.f.subst, subst);
        let scopes = std::mem::replace(&mut self.f.scopes, vec![HashMap::new()]);
        let result = write(self);
        let there = std::mem::replace(&mut self.f.module, module);
        self.f.subst = subst;
        self.f.scopes = scopes;
        result.map_err(|d: Diag| if there == module { d } else { d.within(there) })
    }
}
