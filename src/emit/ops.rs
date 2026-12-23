use super::{Emit, Out, View};
use crate::ast::{Expr, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

const COMPARE: &[(&str, &str)] =
    &[("<", "lt"), ("<=", "le"), (">", "gt"), (">=", "ge"), ("==", "eq"), ("!=", "ne")];

impl Emit {
    /// Two operands, each read knowing what the other is.
    pub(super) fn pair(&mut self, a: &Expr, b: &Expr) -> Res<(Out, Out)> {
        let mut left = self.emit_expr(a, None)?;
        let right = self.emit_expr(b, Some(&left.ty))?;
        let named = |ty: &Ty| matches!(ty, Ty::Num(_) | Ty::Lanes(..) | Ty::Named(..));
        let is_loose = left.ty == Ty::IntLit || matches!(a.kind, ExprKind::Str(_) | ExprKind::Name(_));
        if is_loose && named(&right.ty) && right.ty != left.ty {
            left = self.emit_expr(a, Some(&right.ty))?;
        }
        // `let n = 0` takes its size from the first number it meets.
        self.settle(a, &left, &right);
        self.settle(b, &right, &left);
        Ok((left, right))
    }

    fn settle(&mut self, expr: &Expr, out: &Out, other: &Out) {
        if let (ExprKind::Name(name), Ty::IntLit, Ty::Num(_)) = (&expr.kind, &out.ty, &other.ty)
            && let Some(local) = self.scopes.iter_mut().rev().find_map(|s| s.get_mut(name))
        {
            local.ty = other.ty.clone();
        }
    }

    pub(super) fn binary(&mut self, op: &'static str, a: &Expr, b: &Expr, want: Option<&Ty>, line: u32) -> Res<Out> {
        match op {
            "&&" | "||" => return self.logic(op, a, b),
            "??" => return self.coalesce(a, b),
            "==" | "!=" if matches!(b.kind, ExprKind::Null) => {
                let out = self.emit_expr(a, None)?;
                let test = if op == "==" { "is_none" } else { "is_some" };
                return Ok(Out::own(format!("{}.{test}()", out.code), Ty::Bool));
            }
            _ => {}
        }
        let (left, right) = match want {
            Some(ty @ (Ty::Num(_) | Ty::Lanes(..))) if !is_compare(op) => {
                (self.emit_expr(a, Some(ty))?, self.emit_expr(b, Some(ty))?)
            }
            _ => self.pair(a, b)?,
        };
        if is_compare(op) {
            return self.compare(op, left, right, line);
        }
        self.arithmetic(op, left, right, line)
    }

    fn arithmetic(&mut self, op: &'static str, left: Out, right: Out, line: u32) -> Res<Out> {
        if op == "+" && (left.ty == Ty::Str || right.ty == Ty::Str) {
            let (a, b) = (self.holder(&left.ty), self.holder(&right.ty));
            return Ok(Out::own(format!("format!(\"{a}{b}\", {}, {})", left.code, right.code), Ty::Str));
        }
        let (left, right) = splat_both(left, right);
        self.same_numbers(op, &left, &right, line)?;
        let ty = if left.ty == Ty::IntLit { right.ty.clone() } else { left.ty.clone() };
        if op == "**" {
            let power = if right.ty.is_float() { "powf" } else if ty.is_float() { "powi" } else { "pow" };
            return Ok(Out::own(format!("{}.{power}({})", left.code, right.code), ty));
        }
        Ok(Out::own(format!("({} {op} {})", left.code, right.code), ty))
    }

    fn same_numbers(&self, op: &str, left: &Out, right: &Out, line: u32) -> Res<()> {
        let shift = matches!(op, "<<" | ">>" | "**");
        match (&left.ty, &right.ty) {
            (Ty::Num(a), Ty::Num(b)) | (Ty::Lanes(a, _), Ty::Lanes(b, _)) if a != b && !shift => fail_with(
                line,
                format!("`{op}` between {a} and {b}"),
                format!("pick one: `{a}(...)` or `{b}(...)`"),
            ),
            (Ty::Lane(_), Ty::Num(_) | Ty::IntLit) | (Ty::Num(_) | Ty::IntLit, Ty::Lane(_)) => {
                fail_with(line, "a lane is not a number", "write `u32(lane)` or `usize(lane)`")
            }
            _ => Ok(()),
        }
    }

    pub(super) fn compare(&mut self, op: &'static str, left: Out, right: Out, line: u32) -> Res<Out> {
        let (left, right) = splat_both(left, right);
        self.same_numbers(op, &left, &right, line)?;
        if let Ty::Lanes(_, n) = &left.ty {
            let name = COMPARE.iter().find(|(o, _)| *o == op).map_or("eq", |(_, name)| name);
            return Ok(Out::own(format!("{}.{name}({})", left.code, right.code), Ty::Mask(n.clone())));
        }
        let star = |a: &Out, b: &Out| {
            let deref = matches!(a.view, View::Ref | View::RefMut) && a.ty != Ty::Str;
            let other = matches!(b.view, View::Ref | View::RefMut);
            if deref && !other { format!("*{}", a.code) } else { a.code.clone() }
        };
        Ok(Out::own(format!("({} {op} {})", star(&left, &right), star(&right, &left)), Ty::Bool))
    }

    /// `&&` between masks is lane by lane; between bools it stops early.
    fn logic(&mut self, op: &'static str, a: &Expr, b: &Expr) -> Res<Out> {
        let (left, right) = (self.emit_expr(a, Some(&Ty::Bool))?, self.emit_expr(b, Some(&Ty::Bool))?);
        match (&left.ty, &right.ty) {
            (Ty::Mask(n), Ty::Mask(_)) => {
                let op = if op == "&&" { "&" } else { "|" };
                Ok(Out::own(format!("({} {op} {})", left.code, right.code), Ty::Mask(n.clone())))
            }
            (Ty::Mask(_), _) | (_, Ty::Mask(_)) => fail_with(
                a.line,
                format!("`{op}` between a bool and one bool a lane"),
                "write `any(...)` or `all(...)` around the lanes",
            ),
            _ => Ok(Out::own(format!("({} {op} {})", left.code, right.code), Ty::Bool)),
        }
    }

    pub(super) fn not(&mut self, of: &Expr) -> Res<Out> {
        let out = self.emit_expr(of, Some(&Ty::Bool))?;
        match out.ty {
            Ty::Bool | Ty::Mask(_) | Ty::Unknown => Ok(Out::own(format!("!{}", out.code), out.ty)),
            ty => fail(of.line, format!("`!` wants a bool, and this is {}", ty.show())),
        }
    }

    fn coalesce(&mut self, a: &Expr, b: &Expr) -> Res<Out> {
        let left = self.emit_expr(a, None)?;
        let of = match &left.ty {
            Ty::Option(of) | Ty::Result(of, _) => (**of).clone(),
            Ty::Unknown => Ty::Unknown,
            ty => return fail(a.line, format!("this is {}, which is never null", ty.show())),
        };
        let other = self.emit_into(b, &of)?;
        let simple = matches!(b.kind, ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Name(_));
        let code = match (&left.ty, simple) {
            (_, true) => format!("{}.unwrap_or({other})", left.code),
            (Ty::Result(..), _) => format!("{}.unwrap_or_else(|_| {other})", left.code),
            _ => format!("{}.unwrap_or_else(|| {other})", left.code),
        };
        Ok(Out::own(code, of))
    }

    /// `a < b < c`, with `b` worked out once.
    pub(super) fn compare_chain(&mut self, first: &Expr, rest: &[(&'static str, Expr)]) -> Res<Out> {
        let mut parts = Vec::new();
        let mut held = String::new();
        let mut left = first.clone();
        for (i, (op, right)) in rest.iter().enumerate() {
            let is_simple = matches!(right.kind, ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::Float(_));
            let (mut a, mut b) = self.pair(&left, right)?;
            if i > 0 && !matches!(left.kind, ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::Float(_)) {
                a.code = format!("mid{}", i - 1);
            }
            if !is_simple && i + 1 < rest.len() {
                held.push_str(&format!("let mid{i} = {}; ", b.code));
                b.code = format!("mid{i}");
            }
            let part = self.compare(op, a, b, left.line)?;
            parts.push(part);
            left = right.clone();
        }
        let ty = parts[0].ty.clone();
        let join = if matches!(ty, Ty::Mask(_)) { " & " } else { " && " };
        let all = parts.into_iter().map(|p| p.code).collect::<Vec<_>>().join(join);
        Ok(Out::own(if held.is_empty() { format!("({all})") } else { format!("{{ {held}{all} }}") }, ty))
    }

    pub(super) fn contains(&mut self, item: &Expr, of: &Expr) -> Res<Out> {
        let of = self.emit_expr(of, None)?;
        let element = match &of.ty {
            Ty::Range(of) => Some((**of).clone()),
            Ty::Map(key, _) => Some((**key).clone()),
            ty => self.element(ty),
        };
        let item = self.emit_expr(item, element.as_ref())?;
        let item = self.borrowed(item);
        let method = if matches!(of.ty, Ty::Map(..)) { "contains_key" } else { "contains" };
        Ok(Out::own(format!("{}.{method}({item})", of.code), Ty::Bool))
    }

    /// `cond ? a : b`; with a mask, each lane picks for itself.
    pub(super) fn ternary(&mut self, cond: &Expr, yes: &Expr, no: &Expr, want: Option<&Ty>) -> Res<Out> {
        let test = self.emit_expr(cond, Some(&Ty::Bool))?;
        let (a, b) = match want {
            Some(want) if !matches!(want, Ty::Unknown) => {
                let (a, b) = (self.emit_expr(yes, Some(want))?, self.emit_expr(no, Some(want))?);
                (a, b)
            }
            _ => self.pair(yes, no)?,
        };
        if let Ty::Mask(n) = &test.ty {
            let (a, b) = splat_both(a, b);
            let ty = match a.ty {
                Ty::Lanes(..) => a.ty.clone(),
                Ty::Num(of) => Ty::Lanes(of, n.clone()),
                ref ty => return fail(yes.line, format!("lanes hold numbers, not {}", ty.show())),
            };
            let splat = |o: Out| if matches!(o.ty, Ty::Lanes(..)) { o.code } else { format!("Lanes::splat({})", o.code) };
            return Ok(Out::own(format!("Lanes::select({}, {}, {})", test.code, splat(a), splat(b)), ty));
        }
        if !matches!(test.ty, Ty::Bool | Ty::Unknown) {
            return fail(cond.line, format!("a condition is a bool, and this is {}", test.ty.show()));
        }
        let ty = if a.ty == Ty::IntLit || a.ty == Ty::Unknown { b.ty.clone() } else { a.ty.clone() };
        let (a, b) = (self.owned(a), self.owned(b));
        Ok(Out::own(format!("(if {} {{ {} }} else {{ {} }})", bare(&test.code), bare(&a), bare(&b)), ty))
    }
}

/// A number beside lanes is that number in every lane.
fn splat_both(left: Out, right: Out) -> (Out, Out) {
    let splat = |out: Out, ty: &Ty| Out::own(format!("Lanes::splat({})", out.code), ty.clone());
    match (&left.ty, &right.ty) {
        (Ty::Lanes(..), Ty::Num(_) | Ty::IntLit) => {
            let right = splat(right, &left.ty);
            (left, right)
        }
        (Ty::Num(_) | Ty::IntLit, Ty::Lanes(..)) => {
            let left = splat(left, &right.ty);
            (left, right)
        }
        _ => (left, right),
    }
}

fn is_compare(op: &str) -> bool {
    COMPARE.iter().any(|(o, _)| *o == op)
}

/// `code` without the brackets around all of it.
pub(super) fn bare(code: &str) -> &str {
    let Some(inner) = code.strip_prefix('(').and_then(|c| c.strip_suffix(')')) else {
        return code;
    };
    let mut depth = 0i32;
    let has_comma = inner.chars().any(|c| {
        depth += matches!(c, '(' | '[' | '{') as i32 - matches!(c, ')' | ']' | '}') as i32;
        depth < 0 || (depth == 0 && c == ',')
    });
    if has_comma || code.contains('"') || inner.contains("..") { code } else { inner }
}
