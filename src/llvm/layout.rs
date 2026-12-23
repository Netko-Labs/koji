//! How a type is laid out in memory, and which ones travel in registers.

use std::fmt::Write;

use super::Gen;
use crate::check::Shape;
use crate::types::{Ty, bits, is_float};

pub(crate) const HEADER: &str = "%hdr";

impl Gen<'_> {
    pub fn shape(&self, ty: &Ty) -> Option<&Shape> {
        self.checked.shapes.get(ty)
    }

    /// A string or an array: where, how many, and room for how many. No room
    /// means that it is not ours to free.
    pub fn is_list(ty: &Ty) -> bool {
        matches!(ty, Ty::Str | Ty::Array(_))
    }

    /// Variants without fields are one byte.
    pub fn is_bare(&self, ty: &Ty) -> bool {
        match self.shape(ty) {
            Some(Shape::Enum(variants)) => variants.iter().all(|(_, fields)| fields.is_empty()),
            _ => false,
        }
    }

    pub fn is_imm(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Num(_) | Ty::Bool | Ty::Lanes(..) | Ty::Mask(_) | Ty::Lane(_) => true,
            Ty::MutRef(_) | Ty::Closure(_) | Ty::Unit | Ty::Never => true,
            Ty::View(of) => !Self::is_list(of),
            ty => self.is_bare(ty),
        }
    }

    pub fn number(name: &str) -> String {
        match name {
            "f32" => "float".into(),
            "f64" => "double".into(),
            name => format!("i{}", bits(name)),
        }
    }

    /// The type of a value in a register.
    pub fn imm_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Num(name) => Self::number(name),
            Ty::Bool => "i1".into(),
            Ty::Lanes(name, n) => format!("<{} x {}>", n.get(), Self::number(name)),
            Ty::Mask(n) => format!("<{} x i1>", n.get()),
            Ty::Lane(_) => "i64".into(),
            Ty::MutRef(_) | Ty::Closure(_) | Ty::View(_) => "ptr".into(),
            Ty::Unit | Ty::Never => "void".into(),
            _ => "i8".into(),
        }
    }

    /// The type of a value in memory.
    pub fn mem(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Num(name) => Self::number(name),
            Ty::Bool => "i8".into(),
            Ty::Str | Ty::Array(_) => HEADER.into(),
            Ty::Lanes(name, n) => format!("[{} x {}]", n.get(), Self::number(name)),
            Ty::Mask(n) => format!("[{} x i8]", n.get()),
            Ty::Fixed(of, n) => format!("[{} x {}]", n.get(), self.mem(of)),
            Ty::Lane(_) => "i64".into(),
            Ty::View(of) if Self::is_list(of) => HEADER.into(),
            Ty::View(_) | Ty::MutRef(_) | Ty::Closure(_) => "ptr".into(),
            Ty::Unit | Ty::Never => "[0 x i8]".into(),
            ty if self.is_bare(ty) => "i8".into(),
            ty => self.named(ty),
        }
    }

    fn named(&mut self, ty: &Ty) -> String {
        if let Some(name) = self.named.get(ty) {
            return name.clone();
        }
        let name = format!("%t{}", self.named.len());
        self.named.insert(ty.clone(), name.clone());
        let body = match self.shape(ty).cloned() {
            Some(Shape::Struct(fields)) => {
                let parts: Vec<_> = fields.iter().map(|(_, ty)| self.mem(ty)).collect();
                format!("{{ {} }}", parts.join(", "))
            }
            Some(Shape::Enum(variants)) => {
                let (mut size, mut align) = (0, 1);
                for (_, fields) in &variants {
                    let (s, a) = self.lay(fields.iter().map(|(_, ty)| ty));
                    (size, align) = (size.max(s), align.max(a));
                }
                format!("{{ i8, [{} x i{}] }}", size.div_ceil(align), align * 8)
            }
            None => unreachable!("{} has no layout", ty.show()),
        };
        let _ = writeln!(self.types, "{name} = type {body}");
        name
    }

    /// What a variant carries, as a struct.
    pub fn variant_ty(&mut self, ty: &Ty, variant: usize) -> String {
        let Some(Shape::Enum(variants)) = self.shape(ty).cloned() else {
            unreachable!("{} has no variants", ty.show())
        };
        let parts: Vec<_> = variants[variant].1.iter().map(|(_, ty)| self.mem(ty)).collect();
        format!("{{ {} }}", parts.join(", "))
    }

    fn lay<'t>(&self, fields: impl Iterator<Item = &'t Ty>) -> (usize, usize) {
        let (mut size, mut align) = (0usize, 1);
        for field in fields {
            let (s, a) = self.layout(field);
            size = size.next_multiple_of(a) + s;
            align = align.max(a);
        }
        (size.next_multiple_of(align), align)
    }

    /// Size and alignment, by the same rules LLVM follows for these types.
    pub fn layout(&self, ty: &Ty) -> (usize, usize) {
        let number = |name: &str| (bits(name) as usize / 8, bits(name) as usize / 8);
        match ty {
            Ty::Num(name) => number(name),
            Ty::Bool => (1, 1),
            Ty::Str | Ty::Array(_) => (24, 8),
            Ty::Lanes(name, n) => (number(name).0 * n.get(), number(name).1),
            Ty::Mask(n) => (n.get(), 1),
            Ty::Fixed(of, n) => {
                let (size, align) = self.layout(of);
                (size * n.get(), align)
            }
            Ty::View(of) if Self::is_list(of) => (24, 8),
            Ty::Lane(_) | Ty::View(_) | Ty::MutRef(_) | Ty::Closure(_) => (8, 8),
            Ty::Unit | Ty::Never => (0, 1),
            ty if self.is_bare(ty) => (1, 1),
            ty => match self.shape(ty) {
                Some(Shape::Struct(fields)) => self.lay(fields.iter().map(|(_, ty)| ty)),
                Some(Shape::Enum(variants)) => {
                    let (mut size, mut align) = (0, 1);
                    for (_, fields) in variants {
                        let (s, a) = self.lay(fields.iter().map(|(_, ty)| ty));
                        (size, align) = (size.max(s), align.max(a));
                    }
                    // The tag, then what it carries.
                    (align + size.next_multiple_of(align), align)
                }
                None => unreachable!("{} has no layout", ty.show()),
            },
        }
    }

    pub fn needs_drop(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Str | Ty::Array(_) => true,
            Ty::Fixed(of, _) => self.needs_drop(of),
            Ty::Named(..) | Ty::Option(_) | Ty::Result(..) | Ty::Tuple(_) | Ty::Soa(..) => self
                .shape(ty)
                .is_some_and(|shape| shape.all().into_iter().any(|ty| self.needs_drop(ty))),
            _ => false,
        }
    }

    /// How a function gives a value back: in a register, or through `%ret`.
    pub fn returns(&self, ty: &Ty) -> String {
        if self.is_imm(ty) { self.imm_ty(ty) } else { "void".into() }
    }

    /// How a parameter comes in. A borrow to change is the only way to what
    /// it points at while it lasts, and one to look at never writes.
    pub fn param(&self, ty: &Ty) -> String {
        match ty {
            Ty::MutRef(of) => format!("ptr noalias noundef nonnull align {}", self.layout(of).1),
            Ty::View(of) if !Self::is_list(of) => {
                let (size, align) = self.layout(of);
                let size = size.max(1);
                format!("ptr noalias noundef readonly align {align} dereferenceable({size})")
            }
            Ty::Closure(_) => "ptr noalias noundef readonly".into(),
            ty if self.is_imm(ty) => format!("{} noundef", self.imm_ty(ty)),
            ty if self.needs_drop(ty) => "ptr noalias noundef nonnull".into(),
            ty => {
                let (size, align) = self.layout(ty);
                format!(
                    "ptr noalias noundef readonly align {align} dereferenceable({})",
                    size.max(1)
                )
            }
        }
    }

    pub fn is_float(ty: &Ty) -> bool {
        matches!(ty, Ty::Num(name) | Ty::Lanes(name, _) if is_float(name))
    }

    pub fn is_signed(ty: &Ty) -> bool {
        matches!(ty, Ty::Num(name) | Ty::Lanes(name, _) if crate::types::is_signed(name))
    }

    /// The type of what a list holds.
    pub fn element(ty: &Ty) -> Ty {
        match ty {
            Ty::Str => Ty::Num("u8"),
            Ty::Array(of) | Ty::Fixed(of, _) => (**of).clone(),
            Ty::Lanes(name, _) => Ty::Num(name),
            Ty::Mask(_) => Ty::Bool,
            Ty::View(of) | Ty::MutRef(of) => Self::element(of),
            ty => unreachable!("{} holds no list", ty.show()),
        }
    }
}
