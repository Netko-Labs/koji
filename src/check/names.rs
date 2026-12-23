//! What a type written in a file means there.

use super::Checker;
use crate::ast;
use crate::diag::{Res, fail, fail_with};
use crate::types::{MOST_LANES, Size, Ty};

impl Checker<'_> {
    pub fn lookup(&self, name: &str) -> Option<String> {
        self.program.lookup(self.f.module, name).cloned()
    }

    /// The number type a name stands for, a type parameter's too.
    pub fn number_named(&self, name: &str) -> Option<&'static str> {
        match self.f.subst.get(name).map(|ty| self.find(ty)) {
            Some(Ty::Num(number)) => Some(number),
            _ => Ty::number(name),
        }
    }

    /// Names to keys, constants to lengths, type parameters to types. A type
    /// already resolved comes out as it went in.
    pub fn resolve(&mut self, ty: &Ty, line: u32) -> Res<Ty> {
        let one = |s: &mut Self, t: &Ty| s.resolve(t, line).map(Ty::boxed);
        Ok(match ty {
            Ty::Array(of) => Ty::Array(one(self, of)?),
            Ty::Option(of) => Ty::Option(one(self, of)?),
            // Looking at something small is having it.
            Ty::View(of) => match self.resolve(of, line)? {
                of if self.is_copy(&of) => of,
                of => Ty::View(of.boxed()),
            },
            Ty::MutRef(of) => Ty::MutRef(one(self, of)?),
            Ty::Result(of, err) => Ty::Result(one(self, of)?, one(self, err)?),
            Ty::Tuple(of) => Ty::Tuple(self.resolve_all(of, line)?),
            Ty::Fn(params, ret) => Ty::Fn(self.resolve_all(params, line)?, one(self, ret)?),
            Ty::Soa(of, size) => {
                let size = size.as_ref().map(|n| self.size(n, line)).transpose()?;
                let of = self.resolve(of, line)?;
                match &of {
                    Ty::Named(key, _) if self.structs.contains_key(key) => {
                        Ty::Soa(of.boxed(), size.map(Size::Is))
                    }
                    other => {
                        return fail(
                            line,
                            format!("`soa` needs fields, and {} has none", other.show()),
                        );
                    }
                }
            }
            Ty::Fixed(of, size) => {
                let size = self.size(size, line)?;
                match self.resolve(of, line)? {
                    Ty::Num(name) if size <= MOST_LANES => Ty::Lanes(name, Size::Is(size)),
                    Ty::Bool if size <= MOST_LANES => Ty::Mask(Size::Is(size)),
                    of => Ty::Fixed(of.boxed(), Size::Is(size)),
                }
            }
            Ty::Named(name, args) => {
                let args = self.resolve_all(args, line)?;
                self.resolve_name(name, args, line)?
            }
            other => other.clone(),
        })
    }

    fn resolve_all(&mut self, all: &[Ty], line: u32) -> Res<Vec<Ty>> {
        all.iter().map(|t| self.resolve(t, line)).collect()
    }

    fn resolve_name(&mut self, name: &str, args: Vec<Ty>, line: u32) -> Res<Ty> {
        if let Some(ty) = self.f.subst.get(name) {
            return Ok(ty.clone());
        }
        let key = match name.contains('@') {
            true => name.to_string(),
            false => match self.lookup(name) {
                Some(key) => key,
                None => return fail(line, format!("there is no type `{name}`")),
            },
        };
        if let Some((module, ty)) = self.aliases.get(&key).cloned() {
            return self.elsewhere(module, Default::default(), |s| s.resolve(&ty, line));
        }
        let wants = match (self.structs.get(&key), self.unions.contains_key(&key)) {
            (Some(decl), _) => decl.ast.generics.len(),
            (None, true) => 0,
            _ => return fail(line, format!("`{name}` is not a type")),
        };
        if wants != args.len() {
            let shown = name.split('@').next().unwrap_or(name);
            return fail_with(
                line,
                format!("{shown} takes {wants} types, and this gives it {}", args.len()),
                format!("write `{shown}<...>`"),
            );
        }
        Ok(Ty::Named(key, args))
    }

    pub fn size(&mut self, size: &Size, line: u32) -> Res<usize> {
        let name = match size {
            Size::Is(n) => return Ok(*n),
            Size::Const(name) => name,
        };
        let expr = ast::Expr { kind: ast::ExprKind::Name(name.clone()), line };
        match self.const_int(&expr) {
            Some(n) if n >= 0 => Ok(n as usize),
            _ => fail_with(
                line,
                format!("`{name}` is not a length known when compiling"),
                format!("write `const {name} = 8` at the top level"),
            ),
        }
    }

    /// The value of a whole-number expression made of literals and constants.
    pub fn const_int(&mut self, expr: &ast::Expr) -> Option<i128> {
        use ast::ExprKind::{Binary, Int, Name, Neg};
        match &expr.kind {
            Int(text) => super::literals::int(text),
            Neg(of) => Some(-self.const_int(of)?),
            Name(name) => {
                if let Some(super::Binding::Literal(value)) = self.find_name(name).cloned() {
                    return self.const_int(&value);
                }
                let decl = self.consts.get(&self.lookup(name)?)?.clone();
                self.elsewhere(decl.module, Default::default(), |s| Ok(s.const_int(&decl.value)))
                    .ok()?
            }
            Binary(op, a, b) => {
                let (a, b) = (self.const_int(a)?, self.const_int(b)?);
                match *op {
                    "+" => Some(a + b),
                    "-" => Some(a - b),
                    "*" => Some(a * b),
                    "/" => a.checked_div(b),
                    "%" => a.checked_rem(b),
                    "<<" => a.checked_shl(u32::try_from(b).ok()?),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
