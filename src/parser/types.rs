use super::Parser;
use crate::diag::{Res, fail};
use crate::lexer::Tok;
use crate::types::{Size, Ty};

impl Parser {
    pub(super) fn ty(&mut self) -> Res<Ty> {
        let first = self.ty_postfix()?;
        if self.is("|")
            && matches!(self.tok_at(1), Tok::Ident(w) if w == "null" || w == "undefined")
        {
            self.bump();
            self.bump();
            return Ok(Ty::Option(Box::new(first)));
        }
        Ok(first)
    }

    fn ty_postfix(&mut self) -> Res<Ty> {
        if self.is_word("view") && !matches!(self.tok_at(1), Tok::Punct(_)) {
            self.bump();
            return Ok(Ty::View(Box::new(self.ty_postfix()?)));
        }
        let soa = self.is_word("soa") && matches!(self.tok_at(1), Tok::Ident(_));
        if soa {
            self.bump();
        }
        let line = self.line();
        let mut ty = self.ty_atom()?;
        while self.is("[") && !self.after_newline() {
            self.bump();
            let size = self.size()?;
            self.need("]")?;
            ty = match (soa, ty, size) {
                (true, row @ Ty::Named(..), size) => return Ok(Ty::Soa(row.boxed(), size)),
                (true, other, _) => {
                    return fail(
                        line,
                        format!("`soa` needs a type with fields, not {}", other.show()),
                    );
                }
                (_, ty, None) => Ty::Array(Box::new(ty)),
                (_, ty, Some(size)) => Ty::Fixed(Box::new(ty), size),
            };
        }
        if soa {
            return fail(line, "`soa` needs an array: `soa Box[8]` or `soa Box[]`");
        }
        Ok(ty)
    }

    fn size(&mut self) -> Res<Option<Size>> {
        Ok(match self.tok().clone() {
            Tok::Punct("]") => None,
            Tok::Int(n) => {
                let line = self.line();
                self.bump();
                match n.parse() {
                    Ok(n) => Some(Size::Is(n)),
                    Err(_) => return fail(line, format!("`{n}` is not a length")),
                }
            }
            _ => Some(Size::Const(self.name()?)),
        })
    }

    /// `(x: u32) => u32` or `() => u32`, rather than a type in parentheses.
    fn is_function_type(&self) -> bool {
        matches!(
            (self.tok_at(1), self.tok_at(2)),
            (Tok::Punct(")"), _) | (Tok::Ident(_), Tok::Punct(":") | Tok::Ident(_))
        )
    }

    pub(super) fn ty_atom(&mut self) -> Res<Ty> {
        if self.eat("[") {
            return Ok(Ty::Tuple(self.list("]", Self::ty)?));
        }
        if self.is("(") && self.is_function_type() {
            self.bump();
            let params = self.list(")", |p| {
                let changes = matches!(p.tok_at(1), Tok::Ident(_)) && p.eat_word("mut");
                p.name()?;
                p.need(":")?;
                let ty = p.ty()?;
                Ok(if changes { Ty::MutRef(ty.boxed()) } else { ty })
            })?;
            self.need("=>")?;
            return Ok(Ty::Fn(params, self.ty()?.boxed()));
        }
        if self.eat("(") {
            let ty = self.ty()?;
            self.need(")")?;
            return Ok(ty);
        }
        let name = self.name()?;
        if let Some(number) = Ty::number(&name) {
            return Ok(Ty::Num(number));
        }
        let args = if self.eat("<") { self.list(">", Self::ty)? } else { Vec::new() };
        Ok(match (name.as_str(), args.as_slice()) {
            ("bool" | "boolean", _) => Ty::Bool,
            ("string" | "str", _) => Ty::Str,
            ("void", _) => Ty::Unit,
            ("Array", [of]) => Ty::Array(Box::new(of.clone())),
            _ => Ty::Named(name, args),
        })
    }
}
