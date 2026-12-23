//! A checked function: every type known, every shortcut spelled out, and every
//! use of a place saying whether it copies, moves, clones or borrows it. The
//! ownership checker and the code generator read nothing else.

use std::collections::HashSet;

use crate::types::Ty;

pub type LocalId = usize;
/// A loop or a scope that a `Break` leaves.
pub type Label = usize;
pub type Block = Vec<Stmt>;

#[derive(Debug, Clone)]
pub struct Local {
    pub name: String,
    pub ty: Ty,
    pub mutable: bool,
    pub is_param: bool,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub struct Fun {
    /// What the linker sees.
    pub symbol: String,
    pub module: usize,
    pub line: u32,
    pub params: Vec<LocalId>,
    pub ret: Ty,
    pub locals: Vec<Local>,
    pub body: Block,
    /// Its first parameter is `this`, and whether it changes it.
    pub has_this: bool,
    pub changes_this: bool,
    /// A C function: no body, called as it is named.
    pub is_extern: bool,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    /// A local with nothing in it yet; `Set` fills it, once on each path.
    Declare(LocalId),
    Set(LocalId, Expr),
    Let(LocalId, Expr),
    /// Drops what was there.
    Assign(Expr, Expr),
    Expr(Expr),
    If(Expr, Block, Block),
    /// `step` runs before each next round, `Continue` included.
    Loop {
        label: Label,
        body: Block,
        step: Block,
    },
    /// Runs once; `Break` leaves it early.
    Scope {
        label: Label,
        body: Block,
    },
    Break(Label),
    Continue(Label),
    Return(Option<Expr>),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: Kind,
    pub ty: Ty,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub struct Closure {
    pub id: usize,
    pub params: Vec<LocalId>,
    pub body: Block,
    pub ret: Ty,
}

#[derive(Debug, Clone)]
pub enum Callee {
    /// A function by key with its type arguments, until it is checked.
    Decl(String, Vec<Ty>),
    Fun(usize),
}

#[derive(Debug, Clone)]
pub enum Kind {
    Int(i128),
    Float(f64),
    Bool(bool),
    Str(String),
    Unit,

    // Places.
    Local(LocalId),
    Deref(Box<Expr>),
    Field(Box<Expr>, usize),
    /// The flag asks for a bounds check.
    Index(Box<Expr>, Box<Expr>, bool),
    /// A field of a variant already known to be the one there.
    Payload(Box<Expr>, usize, usize),
    /// A value put somewhere, until its statement ends.
    Temp(Box<Expr>),
    /// A top-level array or string, laid out when compiling.
    Global(usize),

    // What is done with a place.
    Copy(Box<Expr>),
    Move(Box<Expr>),
    Clone(Box<Expr>),
    Borrow(Box<Expr>),
    BorrowMut(Box<Expr>),
    /// A method's `this`: a `BorrowMut` if the method turns out to change it.
    Receiver(Box<Expr>),

    // Values built of others.
    Struct(Vec<Expr>),
    Variant(usize, Vec<Expr>),
    List(Vec<Expr>),
    /// One value in every lane or element.
    Repeat(Box<Expr>),
    /// The empty value: all zeros is one for every type that has one.
    Zero,

    Unary(&'static str, Box<Expr>),
    /// On numbers, bools, lanes and masks alone. `raw+` wraps unchecked.
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Convert(Box<Expr>),
    /// Which variant a place holds.
    Tag(Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Block(Block, Box<Expr>),
    Call(Callee, Vec<Expr>),
    /// The closure's id is in the first one's type.
    CallClosure(Box<Expr>, Vec<Expr>),
    Closure(Box<Closure>),
    /// `eq`, `cmp`, `hash` or `show` of a type, until its function is written.
    Derived(&'static str, Box<Ty>, Vec<Expr>),
    /// What only the code generator can do: `push`, `slice`, `reduce.max`.
    Op(&'static str, Vec<Expr>),
}

impl Expr {
    pub fn new(kind: Kind, ty: Ty, line: u32) -> Expr {
        Expr { kind, ty, line }
    }

    pub fn is_place(&self) -> bool {
        matches!(
            self.kind,
            Kind::Local(_)
                | Kind::Deref(_)
                | Kind::Field(..)
                | Kind::Index(..)
                | Kind::Payload(..)
                | Kind::Temp(_)
                | Kind::Global(_)
        )
    }

    /// The expressions right below this one, in the order they run.
    pub fn parts(&mut self) -> Vec<&mut Expr> {
        use Kind::*;
        match &mut self.kind {
            Int(_) | Float(_) | Bool(_) | Str(_) | Unit | Local(_) | Global(_) | Zero => vec![],
            Closure(_) => vec![],
            Deref(a)
            | Field(a, _)
            | Payload(a, ..)
            | Temp(a)
            | Copy(a)
            | Move(a)
            | Clone(a)
            | Borrow(a)
            | BorrowMut(a)
            | Receiver(a)
            | Repeat(a)
            | Unary(_, a)
            | Convert(a)
            | Tag(a)
            | Block(_, a) => vec![a],
            Index(a, b, _) | Binary(_, a, b) => vec![a, b],
            If(a, b, c) => vec![a, b, c],
            Struct(all)
            | Variant(_, all)
            | List(all)
            | Call(_, all)
            | Derived(_, _, all)
            | Op(_, all) => all.iter_mut().collect(),
            CallClosure(f, all) => {
                let mut parts = vec![&mut **f];
                parts.extend(all.iter_mut());
                parts
            }
        }
    }
}

/// Every local a closure has of its own: its parameters, and all that it and
/// those inside it declare.
pub fn declared(closure: &Closure) -> HashSet<LocalId> {
    let mut own: HashSet<LocalId> = closure.params.iter().copied().collect();
    declared_in(&closure.body, &mut own);
    visit(&mut closure.body.clone(), &mut |e| match &e.kind {
        Kind::Block(block, _) => declared_in(block, &mut own),
        Kind::Closure(inner) => own.extend(declared(inner)),
        _ => {}
    });
    own
}

fn declared_in(body: &Block, own: &mut HashSet<LocalId>) {
    for stmt in body {
        match stmt {
            Stmt::Declare(id) | Stmt::Let(id, _) => {
                own.insert(*id);
            }
            Stmt::If(_, a, b) => {
                declared_in(a, own);
                declared_in(b, own);
            }
            Stmt::Loop { body, step, .. } => {
                declared_in(body, own);
                declared_in(step, own);
            }
            Stmt::Scope { body, .. } => declared_in(body, own),
            _ => {}
        }
    }
}

/// Visits every expression of a block, those inside closures too, a parent
/// after its parts.
pub fn visit(block: &mut Block, each: &mut dyn FnMut(&mut Expr)) {
    for stmt in block {
        match stmt {
            Stmt::Declare(_) | Stmt::Break(_) | Stmt::Continue(_) | Stmt::Return(None) => {}
            Stmt::Set(_, e) | Stmt::Let(_, e) | Stmt::Expr(e) | Stmt::Return(Some(e)) => {
                visit_expr(e, each);
            }
            Stmt::Assign(a, b) => {
                visit_expr(a, each);
                visit_expr(b, each);
            }
            Stmt::If(cond, then, other) => {
                visit_expr(cond, each);
                visit(then, each);
                visit(other, each);
            }
            Stmt::Loop { body, step, .. } => {
                visit(body, each);
                visit(step, each);
            }
            Stmt::Scope { body, .. } => visit(body, each),
        }
    }
}

fn visit_expr(expr: &mut Expr, each: &mut dyn FnMut(&mut Expr)) {
    match &mut expr.kind {
        Kind::Block(block, _) => visit(block, each),
        Kind::Closure(closure) => visit(&mut closure.body, each),
        _ => {}
    }
    for part in expr.parts() {
        visit_expr(part, each);
    }
    each(expr);
}
