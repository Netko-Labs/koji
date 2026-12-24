//! What only the generator can do.

use super::Gen;
use super::arith::suffix;
use crate::hir::{Expr, Kind};
use crate::types::{Ty, bits};

const MATH: &[&str] = &[
    "sqrt", "floor", "ceil", "round", "trunc", "sin", "cos", "tan", "asin", "acos", "atan", "exp",
    "log", "log2", "log10", "pow", "atan2", "copysign",
];

impl Gen<'_> {
    pub fn op(&mut self, name: &str, args: &[Expr], e: &Expr) -> String {
        if self.list_op(name, args, e.line) {
            return String::new();
        }
        let ty = args.first().map_or(Ty::Unit, |arg| arg.ty.clone());
        match name {
            "trap" => {
                let text = self.held(&args[0]);
                let (data, length) = (self.data_at(&text), self.length_at(&text));
                let place = self.source(e.line);
                self.line(format!("call void @koji.trap({place}, ptr {data}, i64 {length})"));
                self.line("unreachable");
                self.f.dead = true;
                self.revive();
                return self.nothing(&e.ty);
            }
            "length" => {
                let list = self.held(&args[0]);
                return self.length_at(&list);
            }
            "bytesMut" => return self.imm(&args[0]),
            "part" => {
                let (list, at) = (self.imm(&args[0]), self.room(super::layout::HEADER));
                self.slice(name, &list, args, e.line, &at);
                return at;
            }
            "charEnd" => return self.char_end(args),
            "replace" => {
                let place = self.imm(&args[0]);
                let new = self.imm(&args[1]);
                let old = self.load(&e.ty, &place);
                self.store(&e.ty, &new, &place);
                return old;
            }
            _ => {}
        }
        if let ("min" | "max", [Expr { kind: Kind::Op("select", sides), .. }]) = (name, args)
            && let [mask, yes, Expr { kind: Kind::Repeat(none), .. }] = sides.as_slice()
            && matches!(none.kind, Kind::Int(_) | Kind::Float(_))
        {
            return self.best_of_some(name, mask, yes, none);
        }
        let values: Vec<String> = args.iter().map(|arg| self.imm(arg)).collect();
        let (whole, lanes) = (self.imm_ty(&ty), if let Ty::Mask(n) = &ty { n.get() } else { 0 });
        let a = values[0].as_str();
        match name {
            "select" => {
                let of = self.imm_ty(&args[1].ty);
                self.let_(format!("select {whole} {a}, {of} {}, {of} {}", values[1], values[2]))
            }
            "min" | "max" if values.len() == 2 => self.better(name, a, &values[1], &ty),
            "min" | "max" => self.best_lane(name, a, &ty),
            "sum" => self.sum_lanes(a, &ty),
            "any" => self.any_lane(a, &ty),
            "all" => self.all_lanes(a, lanes),
            "count" => self.count_lanes(a, lanes),
            "maskbits" => self.mask_bits(a, lanes),
            "ctpop" | "cttz" | "ctlz" => self.count_bits(name, a, &ty, &e.ty),
            "abs" => self.size_of(a, &ty, e.line),
            "rotateLeft" => {
                let name = suffix(&ty);
                self.let_(format!(
                    "call {whole} @llvm.fshl.{name}({whole} {a}, {whole} {a}, {whole} {})",
                    values[1]
                ))
            }
            "bits" => {
                let to = self.imm_ty(&e.ty);
                self.let_(format!("bitcast {whole} {a} to {to}"))
            }
            "wrap" => {
                let extend = if Self::is_signed(&ty) { "sext" } else { "zext" };
                let size = |ty: &Ty| if let Ty::Num(name) = ty { bits(name) } else { 64 };
                let to = self.imm_ty(&e.ty);
                self.resize(a, size(&ty), size(&e.ty), extend, &whole, &to)
            }
            "span" | "spanTo" => self.span(a, &values[1], &ty, name == "spanTo"),
            _ if MATH.contains(&name) => {
                let args: Vec<_> = values.iter().map(|value| format!("{whole} {value}")).collect();
                self.let_(format!("call {whole} @llvm.{name}.{}({})", suffix(&ty), args.join(", ")))
            }
            name => unreachable!("`{name}` is not an operation"),
        }
    }

    /// `max(hit ? keys : 0)`. Most searches hit nothing most of the time, and
    /// then the answer is known without waiting for the lanes: what comes next
    /// can start before the comparison that led here is done.
    fn best_of_some(&mut self, name: &str, mask: &Expr, yes: &Expr, none: &Expr) -> String {
        let ty = &yes.ty;
        let (test, lanes, none) = (self.imm(mask), self.imm(yes), self.imm(none));
        let any = self.any_lane(&test, &mask.ty);
        let before = self.f.here.clone();
        let (some, end) = (self.new_block("some"), self.new_block("end"));
        self.choose(&any, &some, &end);
        self.start(&some);
        let rest = self.every_lane(ty, &none);
        let (masks, whole) = (self.imm_ty(&mask.ty), self.imm_ty(ty));
        let held = self.let_(format!("select {masks} {test}, {whole} {lanes}, {whole} {rest}"));
        let best = self.best_lane(name, &held, ty);
        let after = self.f.here.clone();
        self.jump(&end);
        self.start(&end);
        let one = self.imm_ty(&Self::element(ty));
        self.let_(format!("phi {one} [ {none}, %{before} ], [ {best}, %{after} ]"))
    }

    fn count_bits(&mut self, name: &str, value: &str, from: &Ty, to: &Ty) -> String {
        let ty = self.imm_ty(from);
        // Of 0, every bit: only a mask's walk knows that there is one set.
        let last = match (name, to) {
            ("ctpop", _) => "",
            (_, Ty::Lane(_)) => ", i1 true",
            _ => ", i1 false",
        };
        let count = self.let_(format!("call {ty} @llvm.{name}.{ty}({ty} {value}{last})"));
        let size = |ty: &Ty| if let Ty::Num(name) = ty { bits(name) } else { 64 };
        let out = self.imm_ty(to);
        self.resize(&count, size(from), size(to), "zext", &ty, &out)
    }

    fn size_of(&mut self, value: &str, ty: &Ty, line: u32) -> String {
        let whole = self.imm_ty(ty);
        let name = suffix(ty);
        if Self::is_float(ty) {
            return self.let_(format!("call {whole} @llvm.fabs.{name}({whole} {value})"));
        }
        if !Self::is_signed(ty) {
            return value.to_string();
        }
        if let Ty::Num(number) = ty {
            let least = -(1i128 << (bits(number) - 1));
            let fits = self.let_(format!("icmp ne {whole} {value}, {least}"));
            self.or_trap(&fits, |g| {
                g.trap(&format!("the size of this does not fit in {number}"), line)
            });
        }
        self.let_(format!("call {whole} @llvm.abs.{name}({whole} {value}, i1 false)"))
    }

    /// How many numbers a range has.
    fn span(&mut self, from: &str, to: &str, ty: &Ty, inclusive: bool) -> String {
        let (whole, signed) = (self.imm_ty(ty), Self::is_signed(ty));
        let sign = if signed { 's' } else { 'u' };
        let test = if inclusive { "ge" } else { "gt" };
        let some = self.let_(format!("icmp {sign}{test} {whole} {to}, {from}"));
        let extend = if signed { "sext" } else { "zext" };
        let size = if let Ty::Num(name) = ty { bits(name) } else { 64 };
        let a = self.resize(from, size, 64, extend, &whole, "i64");
        let b = self.resize(to, size, 64, extend, &whole, "i64");
        let mut count = self.let_(format!("sub i64 {b}, {a}"));
        if inclusive {
            count = self.let_(format!("add i64 {count}, 1"));
        }
        self.let_(format!("select i1 {some}, i64 {count}, i64 0"))
    }

    /// Where the character that starts at a byte ends.
    fn char_end(&mut self, args: &[Expr]) -> String {
        let text = self.held(&args[0]);
        let from = self.imm(&args[1]);
        let (data, length) = (self.data_at(&text), self.length_at(&text));
        let at = self.let_(format!("getelementptr inbounds i8, ptr {data}, i64 {from}"));
        let byte = self.let_(format!("load i8, ptr {at}"));
        let mut size = "1".to_string();
        for (least, bytes) in [(0xc0, 2), (0xe0, 3), (0xf0, 4)] {
            let more = self.let_(format!("icmp uge i8 {byte}, {least}"));
            size = self.let_(format!("select i1 {more}, i64 {bytes}, i64 {size}"));
        }
        let end = self.let_(format!("add i64 {from}, {size}"));
        self.let_(format!("call i64 @llvm.umin.i64(i64 {end}, i64 {length})"))
    }
}
