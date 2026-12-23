//! Values that fit in a register.

use super::Gen;
use crate::hir::{Expr, Kind};
use crate::types::Ty;

impl Gen<'_> {
    /// Works out `e` and gives the name of what it comes to.
    pub fn imm(&mut self, e: &Expr) -> String {
        match &e.kind {
            Kind::Int(n) => n.to_string(),
            Kind::Float(value) => float(*value, &e.ty),
            Kind::Bool(value) => value.to_string(),
            Kind::Unit => String::new(),
            Kind::Zero => self.nothing(&e.ty),
            Kind::Copy(of) | Kind::Move(of) | Kind::Clone(of) => {
                if let Kind::Temp(value) = &of.kind {
                    return self.imm(value);
                }
                let at = self.place(of);
                self.load(&e.ty, &at)
            }
            Kind::Borrow(of) | Kind::BorrowMut(of) => self.place(of),
            Kind::Variant(variant, _) => variant.to_string(),
            Kind::List(items) => self.lanes_of(e, items),
            Kind::Repeat(one) => {
                let value = self.imm(one);
                self.every_lane(&e.ty, &value)
            }
            Kind::Unary(op, of) => self.unary(op, of, e.line),
            Kind::Binary(op, a, b) => {
                let (x, y) = (self.imm(a), self.imm(b));
                self.binary(op, &x, &y, &a.ty, e.line)
            }
            Kind::Convert(of) => {
                let value = self.imm(of);
                self.convert(&value, &of.ty, &e.ty, e.line)
            }
            Kind::Tag(of) => self.tag(of),
            Kind::If(test, yes, no) => self.pick_one(test, yes, no),
            Kind::Block(body, value) => {
                self.block(body);
                self.revive();
                self.imm(value)
            }
            Kind::Call(..) | Kind::CallClosure(..) => self.call(e, None),
            Kind::Closure(closure) => self.closure(closure),
            Kind::Op(name, args) => self.op(name, args, e),
            _ if e.is_place() => {
                let at = self.place(e);
                self.load(&e.ty, &at)
            }
            kind => unreachable!("{kind:?} was to be gone by now"),
        }
    }

    pub fn nothing(&self, ty: &Ty) -> String {
        match ty {
            Ty::Unit | Ty::Never => String::new(),
            Ty::Bool => "false".into(),
            Ty::Lanes(..) | Ty::Mask(_) => "zeroinitializer".into(),
            Ty::View(_) | Ty::MutRef(_) | Ty::Closure(_) => "null".into(),
            ty if Self::is_float(ty) => "0.0".into(),
            _ => "0".into(),
        }
    }

    fn pick_one(&mut self, test: &Expr, yes: &Expr, no: &Expr) -> String {
        let test = self.imm(test);
        let ty = self.imm_ty(&yes.ty);
        let (then, other, end) =
            (self.new_block("then"), self.new_block("else"), self.new_block("end"));
        self.choose(&test, &then, &other);
        let mut ways = Vec::new();
        for (block, side) in [(&then, yes), (&other, no)] {
            self.start(block);
            let value = self.deeper(|g| g.imm(side));
            ways.push(format!("[ {value}, %{} ]", self.f.here));
            self.jump(&end);
        }
        self.start(&end);
        if ty == "void" {
            return String::new();
        }
        self.let_(format!("phi {ty} {}", ways.join(", ")))
    }

    fn lanes_of(&mut self, e: &Expr, items: &[Expr]) -> String {
        let (whole, of) = (self.imm_ty(&e.ty), self.imm_ty(&Self::element(&e.ty)));
        let mut all = "poison".to_string();
        for (at, item) in items.iter().enumerate() {
            let value = self.imm(item);
            all = self.let_(format!("insertelement {whole} {all}, {of} {value}, i64 {at}"));
        }
        all
    }

    pub fn every_lane(&mut self, ty: &Ty, value: &str) -> String {
        let (whole, of) = (self.imm_ty(ty), self.imm_ty(&Self::element(ty)));
        let (Ty::Lanes(_, n) | Ty::Mask(n)) = ty else {
            unreachable!("only lanes repeat in a register")
        };
        let first = self.let_(format!("insertelement {whole} poison, {of} {value}, i64 0"));
        let n = n.get();
        self.let_(format!(
            "shufflevector {whole} {first}, {whole} poison, <{n} x i32> zeroinitializer"
        ))
    }
}

/// LLVM reads a float exactly only as the bits of a double.
pub(crate) fn float(value: f64, ty: &Ty) -> String {
    let value = match ty {
        Ty::Num("f32") => f64::from(value as f32),
        _ => value,
    };
    format!("0x{:016X}", value.to_bits())
}
