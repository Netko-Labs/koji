//! `a ? b : c`, `&&` and `||`.

use super::Gen;
use crate::hir::{Expr, Kind};
use crate::types::{Ty, bits};

/// The most work that is done for nothing rather than jumped over.
const LITTLE: u32 = 8;

impl Gen<'_> {
    pub fn pick_one(&mut self, test: &Expr, yes: &Expr, no: &Expr) -> String {
        let test = self.imm(test);
        let ty = self.imm_ty(&yes.ty);
        // Without a jump there is nothing to foresee, and a loop can be lanes.
        if matches!(yes.ty, Ty::Num(_) | Ty::Bool)
            && let (Some(a), Some(b)) = (work(yes), work(no))
            && a + b <= LITTLE
        {
            let (yes, no) = (self.imm(yes), self.imm(no));
            return self.let_(format!("select i1 {test}, {ty} {yes}, {ty} {no}"));
        }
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
}

/// How much there is to work out, if it can be done where nobody asked for it:
/// it changes nothing, cannot end the program and reads only what is there.
fn work(e: &Expr) -> Option<u32> {
    let float = |ty: &Ty| Gen::is_float(ty);
    let all = |parts: &[&Expr]| parts.iter().map(|part| work(part)).sum::<Option<u32>>();
    Some(match &e.kind {
        Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Local(_) => 0,
        Kind::Copy(of) | Kind::Field(of, _) => work(of)?,
        Kind::Deref(of) => 1 + work(of)?,
        Kind::Unary("!", of) => 1 + work(of)?,
        Kind::Unary(_, of) if float(&of.ty) => 1 + work(of)?,
        Kind::Binary("/", a, b) if float(&a.ty) => 4 + all(&[a, b])?,
        Kind::Binary("%", ..) => return None,
        Kind::Binary(op, a, b) => {
            let fits = float(&a.ty) || op.starts_with("raw");
            let plain = ["==", "!=", "<", "<=", ">", ">=", "&", "|", "^"].contains(op);
            if !matches!(a.ty, Ty::Num(_) | Ty::Bool) || !(fits || plain) {
                return None;
            }
            1 + all(&[a, b])?
        }
        Kind::Convert(of) => {
            let fits = match (&of.ty, &e.ty) {
                (from, to) if float(from) || float(to) => true,
                (Ty::Num(from), Ty::Num(to)) => from.starts_with('u') && bits(from) < bits(to),
                _ => false,
            };
            if fits { 1 + work(of)? } else { return None }
        }
        Kind::If(test, yes, no) => 1 + all(&[test, yes, no])?,
        Kind::Op("min" | "max", args) if args.len() == 2 => 1 + all(&[&args[0], &args[1]])?,
        Kind::Op("abs", args) if float(&args[0].ty) => 1 + work(&args[0])?,
        Kind::Op("sqrt", args) => 4 + work(&args[0])?,
        _ => return None,
    })
}
