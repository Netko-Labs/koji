//! Declarations, and a function checked once for each set of types it is used
//! with.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Binding, Checker, ConstDecl, Ctx, FunDecl, Goal, StructDecl, UnionDecl};
use crate::ast::{self, Item, Mode};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Fun, Kind, Stmt};
use crate::types::Ty;

/// A function as a caller sees it, its type parameters filled in.
pub(crate) struct Sig {
    pub params: Vec<SigParam>,
    pub ret: Ty,
}

pub(crate) struct SigParam {
    pub name: String,
    /// What the caller has to have, before borrowing it.
    pub ty: Ty,
    pub mode: Mode,
    pub default: Option<ast::Expr>,
}

impl Checker<'_> {
    pub fn declare(&mut self) -> Res<()> {
        for module in 0..self.program.modules.len() {
            for item in self.program.modules[module].items.clone() {
                self.declare_item(module, item).map_err(|d| d.within(module))?;
            }
        }
        for (key, decl) in self.structs.clone() {
            if decl.ast.generics.is_empty() {
                let line = decl.ast.line;
                self.reach(&Ty::Named(key, vec![]), line, &mut vec![])
                    .map_err(|d| d.within(decl.module))?;
            }
        }
        Ok(())
    }

    fn declare_item(&mut self, module: usize, item: Item) -> Res<()> {
        let key = |name: &str| format!("{name}@{module}");
        match item {
            Item::Import { .. } | Item::Test { .. } => {}
            Item::Const { name, ty, value, line, .. } => {
                self.consts.insert(key(&name), Rc::new(ConstDecl { module, ty, value, line }));
            }
            Item::Alias { name, ty, .. } => {
                self.aliases.insert(key(&name), (module, ty));
            }
            Item::Union { name, variants, .. } => {
                self.unions.insert(key(&name), Rc::new(UnionDecl { module, variants }));
            }
            Item::Function(f) => self.declare_fun(module, key(&f.name), f, None, false)?,
            Item::Extern(f) => self.declare_fun(module, key(&f.name), f, None, true)?,
            Item::Struct(mut s) => {
                let class = key(&s.name);
                let params = s.generics.iter().map(|(g, _)| Ty::Named(g.clone(), vec![])).collect();
                let this = Ty::Named(class.clone(), params);
                for mut method in std::mem::take(&mut s.methods) {
                    let name = method.name.clone();
                    method.generics = [s.generics.clone(), method.generics].concat();
                    let method_key = format!("{class}.{name}");
                    self.methods.insert((class.clone(), name), method_key.clone());
                    self.declare_fun(module, method_key, method, Some(this.clone()), false)?;
                }
                self.structs.insert(class, Rc::new(StructDecl { module, ast: s }));
            }
            Item::Extend { generics, ty, methods } => {
                let head = match &ty {
                    Ty::Named(name, _) => match self.program.lookup(module, name) {
                        Some(key) => key.clone(),
                        None => return fail(0, format!("there is no type `{name}` to extend")),
                    },
                    ty => head(ty).unwrap_or_default(),
                };
                for mut method in methods {
                    let name = method.name.clone();
                    method.generics = [generics.clone(), method.generics].concat();
                    let method_key = format!("{head}.{name}@{module}");
                    self.methods.insert((head.clone(), name), method_key.clone());
                    self.declare_fun(module, method_key, method, Some(ty.clone()), false)?;
                }
            }
        }
        Ok(())
    }

    fn declare_fun(
        &mut self,
        module: usize,
        key: String,
        ast: ast::Function,
        this: Option<Ty>,
        is_extern: bool,
    ) -> Res<()> {
        let this = this.filter(|_| !ast.is_static);
        if self.funs.contains_key(&key) {
            return fail(ast.line, format!("there are two functions named `{}`", ast.name));
        }
        self.funs.insert(key.clone(), Rc::new(FunDecl { key, module, ast, this, is_extern }));
        Ok(())
    }

    /// The function a declaration is with these types: a new one the first time.
    pub fn instance(&mut self, decl: &Rc<FunDecl>, targs: Vec<Ty>) -> Res<usize> {
        let id = (decl.key.clone(), targs.clone());
        if let Some(fun) = self.instances.get(&id) {
            return Ok(*fun);
        }
        let fun = self.out.len();
        self.instances.insert(id, fun);
        let shown = match &decl.this {
            Some(this) => format!("{}.{}", this.show(), decl.ast.name),
            None => decl.ast.name.clone(),
        };
        let symbol =
            if decl.is_extern { decl.ast.name.clone() } else { format!("kome.{shown}.{fun}") };
        self.out.push(Fun {
            symbol,
            module: decl.module,
            line: decl.ast.line,
            params: Vec::new(),
            ret: Ty::Unit,
            locals: Vec::new(),
            body: Vec::new(),
            has_this: decl.this.is_some(),
            changes_this: false,
            is_extern: decl.is_extern,
        });
        self.queue.push_back((fun, decl.clone(), targs));
        Ok(fun)
    }

    /// The parameters and result of a function whose generics are `targs`.
    pub fn sig(&mut self, decl: &FunDecl, targs: &[Ty], line: u32) -> Res<Sig> {
        let names = decl.ast.generics.iter().map(|(name, _)| name.clone());
        let subst: HashMap<_, _> = names.zip(targs.iter().cloned()).collect();
        self.elsewhere(decl.module, subst, |s| {
            let mut params = Vec::new();
            for p in &decl.ast.params {
                let ty = s.resolve(&p.ty, decl.ast.line)?;
                params.push(SigParam {
                    name: p.name.clone(),
                    ty,
                    mode: p.mode,
                    default: p.default.clone(),
                });
            }
            let ret = s.resolve(&decl.ast.ret, decl.ast.line)?;
            let ret = match &decl.ast.throws {
                Some(err) => Ty::Result(ret.boxed(), s.resolve(err, decl.ast.line)?.boxed()),
                None => ret,
            };
            Ok(Sig { params, ret })
        })
        .map_err(|d| if d.line == 0 { crate::diag::Diag { line, ..d } } else { d })
    }

    /// What a parameter is inside its function.
    pub fn param_ty(&mut self, ty: &Ty, mode: Mode) -> Ty {
        match mode {
            Mode::Mut => Ty::MutRef(ty.clone().boxed()),
            Mode::Borrow if !matches!(ty, Ty::View(_)) && !self.is_copy(ty) => {
                Ty::View(ty.clone().boxed())
            }
            _ => ty.clone(),
        }
    }

    fn param(&mut self, name: &str, ty: Ty, line: u32) -> usize {
        // What was moved in is the function's own, to change as it likes.
        let id = self.local(name, ty, true, line);
        self.f.locals[id].is_param = true;
        id
    }

    pub fn body(&mut self, id: usize, decl: &Rc<FunDecl>, targs: Vec<Ty>) -> Res<()> {
        let line = decl.ast.line;
        let sig = self.sig(decl, &targs, line)?;
        let names = decl.ast.generics.iter().map(|(name, _)| name.clone());
        let subst = names.zip(targs.iter().cloned()).collect();
        let closures_from = self.closures.len();
        self.f = Ctx { module: decl.module, subst, closures_from, ..Ctx::default() };
        self.f.scopes.push(HashMap::new());
        self.f.blocks.push(Vec::new());
        let mut params = Vec::new();
        if let Some(this) = &decl.this {
            let this = self.resolve(this, line)?;
            let local = self.param("this", Ty::View(this.boxed()), line);
            self.bind_name("this", Binding::Local(local));
            params.push(local);
        }
        let mut passed = targs.iter().skip(decl.ast.generics.len());
        for p in &sig.params {
            let ty = match &p.ty {
                Ty::Fn(..) => passed.next().cloned().unwrap_or(Ty::Never),
                ty => self.param_ty(ty, p.mode),
            };
            let local = self.param(&p.name, ty, line);
            self.bind_name(&p.name, Binding::Local(local));
            params.push(local);
        }
        let (ret, throws) = match (&decl.ast.throws, &sig.ret) {
            (Some(_), Ty::Result(ok, err)) => ((**ok).clone(), Some((**err).clone())),
            (_, ret) => (ret.clone(), None),
        };
        if !decl.is_extern {
            self.f.goals.push(Goal::Fun { ret: ret.clone(), throws });
            self.stmts(&decl.ast.body)?;
            if !leaves(&decl.ast.body) {
                if ret != Ty::Unit {
                    return fail_with(
                        line,
                        format!(
                            "`{}` can end without giving back its {}",
                            decl.ast.name,
                            ret.show()
                        ),
                        "write a `return` on every way out",
                    );
                }
                let unit = crate::hir::Expr::new(Kind::Unit, Ty::Unit, line);
                let value = self.returned(unit, line)?;
                self.emit(Stmt::Return(Some(value)));
            }
        }
        let body = self.f.blocks.pop().unwrap_or_default();
        self.finish(id, params, sig.ret, body)
    }
}

/// Whether nothing after these statements runs.
pub(crate) fn leaves(body: &[ast::Stmt]) -> bool {
    use ast::StmtKind::{Break, Continue, Expr, If, Return, Throw, While};
    match body.last().map(|s| &s.kind) {
        Some(Return(_) | Throw(_) | Break | Continue) => true,
        Some(If { then, other: Some(other), .. }) => leaves(then) && leaves(other),
        Some(While { cond: ast::Cond::Test(test), body }) => {
            matches!(test.kind, ast::ExprKind::Bool(true)) && !breaks(body)
        }
        Some(Expr(e)) => match &e.kind {
            ast::ExprKind::Call(callee, _) => {
                matches!(&callee.kind, ast::ExprKind::Name(name) if name == "panic")
            }
            ast::ExprKind::Match(_, arms) => arms.iter().all(|arm| match &arm.body {
                ast::ArrowBody::Block(body) => leaves(body),
                ast::ArrowBody::Expr(_) => false,
            }),
            _ => false,
        },
        _ => false,
    }
}

fn breaks(body: &[ast::Stmt]) -> bool {
    body.iter().any(|s| match &s.kind {
        ast::StmtKind::Break => true,
        ast::StmtKind::If { then, other, .. } => {
            breaks(then) || other.as_ref().is_some_and(|other| breaks(other))
        }
        _ => false,
    })
}

/// The key of a type's methods, for types that have no class.
pub(crate) fn head(ty: &Ty) -> Option<String> {
    Some(match ty {
        Ty::Str => "string".into(),
        Ty::Array(_) => "[]".into(),
        Ty::Bool => "bool".into(),
        Ty::Num(name) => name.to_string(),
        Ty::Named(key, _) => key.clone(),
        _ => return None,
    })
}
