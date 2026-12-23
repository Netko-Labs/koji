//! Calls: small things in registers, large ones by where they are.

use std::collections::BTreeSet;
use std::fmt::Write;

use super::{Gen, quoted};
use crate::hir::{self, Block, Callee, Closure, Expr, Kind, LocalId, Stmt};
use crate::types::Ty;

impl Gen<'_> {
    pub fn call(&mut self, e: &Expr, to: Option<&str>) -> String {
        let (name, args) = match &e.kind {
            Kind::Call(Callee::Fun(id), args) => {
                let fun = &self.checked.funs[*id];
                if fun.is_extern {
                    return self.call_extern(*id, args);
                }
                (format!("@{}", quoted(&fun.symbol)), args)
            }
            Kind::CallClosure(f, args) => {
                let Ty::Closure(id) = f.ty else { unreachable!("only a closure is called so") };
                (format!("@closure.{id}"), args)
            }
            _ => unreachable!("this is not a call"),
        };
        let mut given = Vec::new();
        let ret = &e.ty;
        if !self.is_imm(ret) {
            let place = to.map_or_else(|| self.room_for(ret), str::to_string);
            given.push(format!("ptr {place}"));
        }
        if let Kind::CallClosure(f, _) = &e.kind {
            let env = self.imm(f);
            given.push(format!("ptr {env}"));
        }
        // Handing over where something is, and not a copy, is only right when
        // the call changes nothing it could be part of.
        let changes =
            args.iter().any(|arg| matches!(arg.ty, Ty::MutRef(_) | Ty::Closure(_)) || runs(arg));
        for arg in args {
            let ty = &arg.ty;
            if self.is_imm(ty) {
                let value = self.imm(arg);
                given.push(format!("{} {value}", self.imm_ty(ty)));
                continue;
            }
            let at = match &arg.kind {
                _ if matches!(ty, Ty::View(_)) => self.held(arg),
                Kind::Copy(of) if !changes => self.place(of),
                _ => {
                    let at = self.room_for(ty);
                    self.into(arg, &at);
                    at
                }
            };
            given.push(format!("ptr {at}"));
        }
        let ty = self.returns(ret);
        let call = format!("call {ty} {name}({})", given.join(", "));
        if ty == "void" {
            self.line(call);
            return String::new();
        }
        self.let_(call)
    }

    /// The C type of a parameter or a result, small ones widened as C expects.
    pub fn c_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Bool => "i1 zeroext".into(),
            Ty::Num("u8" | "u16") => format!("{} zeroext", self.imm_ty(ty)),
            Ty::Num("i8" | "i16") => format!("{} signext", self.imm_ty(ty)),
            ty if self.is_imm(ty) => self.imm_ty(ty),
            _ => "ptr".into(),
        }
    }

    pub fn declare_extern(&mut self, id: usize) {
        let fun = &self.checked.funs[id];
        if !self.declared.insert(fun.symbol.clone()) {
            return;
        }
        let params: Vec<_> = fun.params.iter().map(|id| self.c_ty(&fun.locals[*id].ty)).collect();
        let ret = self.c_ty(&fun.ret);
        let (ty, attribute) = ret.split_once(' ').unwrap_or((&ret, ""));
        let _ = writeln!(
            self.globals,
            "declare {attribute} {ty} @{}({}) nounwind",
            quoted(&fun.symbol),
            params.join(", ")
        );
    }

    /// C is given where a list's items are, and nothing else about it.
    fn call_extern(&mut self, id: usize, args: &[Expr]) -> String {
        let fun = &self.checked.funs[id];
        let mut given = Vec::new();
        for arg in args {
            let list = matches!(&arg.ty, Ty::View(of) | Ty::MutRef(of) if Self::is_list(of));
            let value = if list {
                let at = if self.is_imm(&arg.ty) { self.imm(arg) } else { self.held(arg) };
                self.data_at(&at)
            } else if self.is_imm(&arg.ty) {
                self.imm(arg)
            } else {
                self.held(arg)
            };
            given.push(format!("{} {value}", self.c_ty(&arg.ty)));
        }
        let ret = self.c_ty(&fun.ret);
        let ty = ret.split(' ').next().unwrap_or("void");
        let call = format!("call {ty} @{}({})", quoted(&fun.symbol), given.join(", "));
        if ty == "void" {
            self.line(call);
            return String::new();
        }
        self.let_(call)
    }

    /// A function and the places of what it uses from around it. It never
    /// outlives them: nothing can keep one.
    pub fn closure(&mut self, closure: &Closure) -> String {
        let captured: Vec<LocalId> = free(closure).into_iter().collect();
        let env = self.room(&format!("[{} x ptr]", captured.len()));
        for (at, id) in captured.iter().enumerate() {
            let slot = self.slot(*id);
            let place = self.let_(format!("getelementptr inbounds ptr, ptr {env}, i64 {at}"));
            self.line(format!("store ptr {slot}, ptr {place}"));
        }
        self.closures.push_back((closure.clone(), captured, self.f.locals.clone(), self.f.module));
        env
    }
}

/// Whether working this out may change something.
fn runs(e: &Expr) -> bool {
    match &e.kind {
        Kind::Call(..)
        | Kind::CallClosure(..)
        | Kind::Block(..)
        | Kind::BorrowMut(_)
        | Kind::Move(_) => true,
        _ => e.clone().parts().into_iter().any(|part| runs(part)),
    }
}

/// What a closure uses and does not declare.
pub(crate) fn free(closure: &Closure) -> BTreeSet<LocalId> {
    let mut body = closure.body.clone();
    let (mut used, mut own) = (BTreeSet::new(), BTreeSet::new());
    own.extend(closure.params.iter().copied());
    declared(&body, &mut own);
    hir::visit(&mut body, &mut |e| match &e.kind {
        Kind::Local(id) => {
            used.insert(*id);
        }
        Kind::Block(block, _) => declared(block, &mut own),
        Kind::Closure(inner) => {
            own.extend(inner.params.iter().copied());
            declared(&inner.body, &mut own);
        }
        _ => {}
    });
    used.difference(&own).copied().collect()
}

pub(crate) fn declared(body: &Block, own: &mut impl Extend<LocalId>) {
    for stmt in body {
        match stmt {
            Stmt::Declare(id) | Stmt::Let(id, _) => {
                own.extend([*id]);
            }
            Stmt::If(_, a, b) => {
                declared(a, own);
                declared(b, own);
            }
            Stmt::Loop { body, step, .. } => {
                declared(body, own);
                declared(step, own);
            }
            Stmt::Scope { body, .. } => declared(body, own),
            _ => {}
        }
    }
}
