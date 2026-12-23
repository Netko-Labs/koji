//! Numbers, strings, templates and arrays as written.

use super::unify::VarKind;
use super::{Checker, Shape};
use crate::ast::{self, ExprKind, TemplatePart};
use crate::diag::{Res, fail, fail_with};
use crate::hir::{Expr, Kind, Stmt};
use crate::types::{Size, Ty, is_float};

/// `1_000`, `0xff`, `0b101`.
pub(crate) fn int(text: &str) -> Option<i128> {
    let text = text.replace('_', "");
    let radix = |prefix: &str, base| {
        text.strip_prefix(prefix).map(|digits| i128::from_str_radix(digits, base).ok())
    };
    radix("0x", 16)
        .or_else(|| radix("0b", 2))
        .or_else(|| radix("0o", 8))
        .unwrap_or_else(|| text.parse().ok())
}

pub(crate) enum Piece {
    Text(String),
    Value(Expr),
}

impl Checker<'_> {
    /// The number type wanted, if it is one, and a new unknown if not.
    fn number_ty(&mut self, want: Option<&Ty>, kind: VarKind) -> Ty {
        match want.map(|w| self.find(w)) {
            Some(Ty::Option(of) | Ty::View(of)) => self.number_ty(Some(&of), kind),
            Some(Ty::Num(name)) if kind == VarKind::Int || is_float(name) => Ty::Num(name),
            Some(Ty::Lanes(name, _)) if kind == VarKind::Int || is_float(name) => Ty::Num(name),
            Some(Ty::Var(id))
                if self.vars[id].kind == VarKind::Float || self.vars[id].kind == kind =>
            {
                Ty::Var(id)
            }
            _ => self.var(kind),
        }
    }

    pub fn float_ty(&mut self, want: Option<&Ty>) -> Ty {
        self.number_ty(want, VarKind::Float)
    }

    pub fn int_literal(&mut self, text: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let Some(value) = int(text) else {
            return fail(line, format!("`{text}` is not a number"));
        };
        let ty = self.number_ty(want, VarKind::Int);
        Ok(Expr::new(Kind::Int(value), ty, line))
    }

    pub fn float_literal(&mut self, text: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let Ok(value) = text.replace('_', "").parse() else {
            return fail(line, format!("`{text}` is not a number"));
        };
        let ty = self.float_ty(want);
        Ok(Expr::new(Kind::Float(value), ty, line))
    }

    /// Text, or one of a union's names when that is what is wanted.
    pub fn str_literal(&mut self, text: &str, want: Option<&Ty>, line: u32) -> Res<Expr> {
        let want = want.map(|w| self.bare(w));
        if let Some(ty @ Ty::Named(..)) = &want
            && let Some(Shape::Enum(variants)) = self.shape(ty, line)?
        {
            let Some(at) = variants.iter().position(|(name, _)| name == text) else {
                let names: Vec<_> = variants.iter().map(|(name, _)| format!("'{name}'")).collect();
                return fail_with(
                    line,
                    format!("'{text}' is not a {}", ty.show()),
                    format!("it is one of {}", names.join(", ")),
                );
            };
            return Ok(Expr::new(Kind::Variant(at, Vec::new()), ty.clone(), line));
        }
        Ok(Expr::new(Kind::Str(text.to_string()), Ty::Str, line))
    }

    /// The type itself, for something that may also be null or only seen.
    pub fn bare(&self, ty: &Ty) -> Ty {
        match self.find(ty) {
            Ty::Option(of) | Ty::View(of) => self.bare(&of),
            ty => ty,
        }
    }

    pub fn template(&mut self, parts: &[TemplatePart], line: u32) -> Res<Expr> {
        if let [] | [TemplatePart::Text(_)] = parts {
            let text = match parts {
                [TemplatePart::Text(text)] => text.clone(),
                _ => String::new(),
            };
            return Ok(Expr::new(Kind::Str(text), Ty::Str, line));
        }
        let mut pieces = Vec::new();
        for part in parts {
            pieces.push(match part {
                TemplatePart::Text(text) => Piece::Text(text.clone()),
                TemplatePart::Code(e) => Piece::Value(self.expr(e, None)?),
            });
        }
        self.joined(pieces, line)
    }

    /// One string of many pieces, each written after the last.
    pub fn joined(&mut self, pieces: Vec<Piece>, line: u32) -> Res<Expr> {
        let out = self.local("", Ty::Str, true, line);
        self.emit(Stmt::Let(out, Expr::new(Kind::Zero, Ty::Str, line)));
        for piece in pieces {
            let value = match piece {
                Piece::Text(text) if text.is_empty() => continue,
                Piece::Text(text) => Expr::new(Kind::Str(text), Ty::Str, line),
                Piece::Value(value) => value,
            };
            self.write_to(out, value, line)?;
        }
        let out = self.local_place(out, line);
        Ok(self.moved(out))
    }

    pub fn write_to(&mut self, out: usize, value: Expr, line: u32) -> Res<()> {
        let ty = self.find(&value.ty);
        if let Ty::Never | Ty::Unit | Ty::Closure(_) = ty {
            return fail(line, format!("{} has nothing to show", ty.show()));
        }
        let out = self.local_place(out, line);
        let out = self.borrow_mut(out);
        let kind = match ty {
            Ty::Str => Kind::Op("append", vec![out, self.borrow(value)]),
            ty => Kind::Derived("show", ty.boxed(), vec![value, out]),
        };
        self.emit(Stmt::Expr(Expr::new(kind, Ty::Unit, line)));
        Ok(())
    }

    pub fn array(&mut self, items: &[ast::Expr], want: Option<&Ty>, line: u32) -> Res<Expr> {
        let want = want.map(|w| self.bare(w));
        let exact = |n: usize, of: &str| match items.len() == n {
            true => Ok(()),
            false => fail(line, format!("{} values for {n} {of}", items.len())),
        };
        let (of, ty) = match &want {
            Some(Ty::Tuple(tys)) => {
                exact(tys.len(), "places")?;
                let parts = items.iter().zip(tys).map(|(item, ty)| self.value(item, ty));
                let parts = parts.collect::<Res<Vec<_>>>()?;
                return Ok(Expr::new(Kind::Struct(parts), Ty::Tuple(tys.clone()), line));
            }
            Some(ty @ Ty::Lanes(name, Size::Is(n))) => {
                exact(*n, "lanes")?;
                (Ty::Num(name), ty.clone())
            }
            Some(ty @ Ty::Mask(Size::Is(n))) => {
                exact(*n, "lanes")?;
                (Ty::Bool, ty.clone())
            }
            Some(ty @ Ty::Fixed(of, Size::Is(n))) => {
                exact(*n, "places")?;
                ((**of).clone(), ty.clone())
            }
            Some(ty @ Ty::Array(of)) => ((**of).clone(), ty.clone()),
            Some(ty @ Ty::Soa(..)) => return self.soa_list(items, ty, line),
            _ => {
                let of = self.var(VarKind::Any);
                (of.clone(), Ty::Array(of.boxed()))
            }
        };
        if items.is_empty() {
            return Ok(Expr::new(Kind::Zero, ty, line));
        }
        let values = items.iter().map(|item| self.value(item, &of)).collect::<Res<Vec<_>>>()?;
        Ok(Expr::new(Kind::List(values), ty, line))
    }

    /// `[a, b]` where nothing asked for an array: a tuple, for a pattern.
    pub fn tuple(&mut self, items: &[ast::Expr], line: u32) -> Res<Expr> {
        let mut parts = Vec::new();
        for item in items {
            let value = self.enclosed(|s| {
                let got = s.expr(item, None)?;
                Ok(s.own(got))
            })?;
            parts.push(value);
        }
        let ty = Ty::Tuple(parts.iter().map(|p| p.ty.clone()).collect());
        Ok(Expr::new(Kind::Struct(parts), ty, line))
    }

    /// Whether this is written as a list, whatever it turns out to hold.
    pub fn is_list(e: &ast::Expr) -> bool {
        matches!(e.kind, ExprKind::Array(_) | ExprKind::Comp { .. })
    }
}
