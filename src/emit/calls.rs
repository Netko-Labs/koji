use super::env::Sig;
use super::iter::Item;
use super::names::snake;
use super::{Emit, Out, View};
use crate::ast::{Arg, Expr, ExprKind, Mode};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    pub(super) fn call(&mut self, callee: &Expr, args: &[Arg], want: Option<&Ty>, line: u32) -> Res<Out> {
        match &callee.kind {
            ExprKind::Name(name) if self.local(name).is_none() => self.named_call(name, args, want, line),
            ExprKind::Field(on, method) => match &on.kind {
                ExprKind::Name(owner) if owner == "Math" => self.builtin(method, args, want, line)?.ok_or_else(|| {
                    crate::diag::Diag { line, message: format!("Math has no `{method}`"), help: None }
                }),
                ExprKind::Name(owner) if owner == "console" => self.print(args),
                ExprKind::Name(owner) if self.env.structs.contains_key(owner) => {
                    let Some((sig, _)) = self.env.method(owner, method) else {
                        return fail(line, format!("{owner} has no static `{method}`"));
                    };
                    self.signed_call(&format!("{owner}::{}", snake(method)), &sig, args, line)
                }
                ExprKind::Name(owner)
                    if owner.starts_with(char::is_uppercase) && self.local(owner).is_none()
                        || Ty::number(owner).is_some() =>
                {
                    let args = self.rust_args(args)?;
                    Ok(Out::unknown(format!("{owner}::{}({args})", snake(method))))
                }
                _ => self.method_call(on, method, args, want, line),
            },
            _ => {
                let callee = self.emit_expr(callee, None)?;
                let args = self.rust_args(args)?;
                Ok(Out::unknown(format!("({})({args})", callee.code)))
            }
        }
    }

    fn named_call(&mut self, name: &str, args: &[Arg], want: Option<&Ty>, line: u32) -> Res<Out> {
        if let Some(sig) = self.env.functions.get(name).cloned() {
            return self.signed_call(&snake(name), &sig, args, line);
        }
        if let (Some(to), [arg]) = (Ty::number(name), args) {
            return self.convert(to, &arg.value);
        }
        if let [Arg { value: Expr { kind: ExprKind::Object { fields, rest }, .. }, .. }] = args {
            if let Some(union) = self.env.variants.get(name).cloned() {
                return self.variant(&union, name, fields, line);
            }
            let ty = Ty::Named(name.to_string(), vec![]);
            return self.object(fields, rest.as_deref(), Some(&ty), line);
        }
        if let Some(out) = self.builtin(name, args, want, line)? {
            return Ok(out);
        }
        if self.env.imports.contains(name) {
            let args = self.rust_args(args)?;
            return Ok(Out::unknown(format!("{}({args})", snake(name))));
        }
        fail(line, format!("`{name}` is not defined"))
    }

    /// `f(a, radius: 4)`: by place, then by name, then the defaults.
    pub(super) fn signed_call(&mut self, callee: &str, sig: &Sig, args: &[Arg], line: u32) -> Res<Out> {
        let placed = args.iter().filter(|a| a.name.is_none()).count();
        if placed > sig.params.len() {
            return fail(line, format!("{callee} takes {}, not {placed}", sig.params.len()));
        }
        for arg in args {
            if let Some(name) = &arg.name
                && sig.params.iter().all(|p| p.name != *name)
            {
                return fail(line, format!("{callee} has no parameter `{name}`"));
            }
        }
        let mut codes = Vec::new();
        for (i, param) in sig.params.iter().enumerate() {
            let by_name = args.iter().find(|a| a.name.as_ref() == Some(&param.name));
            let given = args.get(i).filter(|a| a.name.is_none()).or(by_name).map(|a| &a.value);
            let Some(value) = given.or(param.default.as_ref()) else {
                return fail(line, format!("{callee} also needs `{}`", param.name));
            };
            codes.push(self.argument(value, param.mode, &param.ty)?);
        }
        let ty = match &sig.throws {
            Some(err) => Ty::Result(Box::new(sig.ret.clone()), Box::new(err.clone())),
            None => sig.ret.clone(),
        };
        let code = format!("{callee}({})", codes.join(", "));
        Ok(match ty {
            Ty::View(of) => Out { code, ty: *of, view: View::Ref },
            ty => Out::own(code, ty),
        })
    }

    /// A call says when it lets the callee change or keep something, so a
    /// reader need not look up the callee to know.
    fn argument(&mut self, value: &Expr, mode: Mode, ty: &Ty) -> Res<String> {
        let line = value.line;
        match (mode, &value.kind) {
            (Mode::Mut, ExprKind::Mut(_)) => Ok(self.emit_expr(value, Some(ty))?.code),
            (Mode::Mut, _) => fail_with(line, "this function changes what it is given", "write `mut` before it"),
            (Mode::Move, ExprKind::Move(inner)) => self.emit_into(inner, ty),
            (Mode::Move, ExprKind::Name(_) | ExprKind::Field(..)) if !self.env.is_copy(ty) => {
                fail_with(line, "this function keeps what it is given", "write `move` before it, or `.clone()` after")
            }
            (Mode::Move, _) => self.emit_into(value, ty),
            (Mode::Borrow, _) if self.env.is_value(ty) => self.emit_into(value, ty),
            (Mode::Borrow, _) => {
                let out = self.emit_expr(value, Some(ty))?;
                if out.ty.is_scalar() && *ty != Ty::Unknown && !matches!(ty, Ty::Named(..)) {
                    return fail(line, format!("this is {}, and it goes where {} is", out.ty.show(), ty.show()));
                }
                Ok(self.borrowed(out))
            }
        }
    }

    /// Arguments of a Rust function, whose signature we do not see: borrowed
    /// like any other unless `move` or `mut` says otherwise.
    pub(super) fn rust_args(&mut self, args: &[Arg]) -> Res<String> {
        let mut codes = Vec::new();
        for arg in args {
            let out = self.emit_expr(&arg.value, None)?;
            let is_place = out.view == View::Place && !self.env.is_value(&out.ty) && out.ty != Ty::Unknown;
            codes.push(if is_place { format!("&{}", out.code) } else { out.code });
        }
        Ok(codes.join(", "))
    }

    fn convert(&mut self, to: &'static str, value: &Expr) -> Res<Out> {
        let out = self.emit_expr(value, None)?;
        let code = match &out.ty {
            Ty::Num(from) if *from == to => out.code,
            Ty::IntLit if matches!(value.kind, ExprKind::Int(_)) => {
                return self.emit_expr(value, Some(&Ty::Num(to)));
            }
            Ty::Lane(_) if to == "usize" => format!("{}.index()", out.code),
            Ty::Lane(_) => format!("({}.index() as {to})", out.code),
            Ty::Lanes(from, n) => {
                let ty = Ty::Lanes(to, n.clone());
                return Ok(Out::own(format!("Lanes(std::array::from_fn(|i| {}.0[i] as {from} as {to}))", out.code), ty));
            }
            _ => format!("({} as {to})", out.code),
        };
        Ok(Out::own(code, Ty::Num(to)))
    }

    fn print(&mut self, args: &[Arg]) -> Res<Out> {
        let (mut format, mut codes) = (Vec::new(), String::new());
        for arg in args {
            let out = self.emit_expr(&arg.value, None)?;
            format.push(self.holder(&out.ty));
            codes.push_str(&format!(", {}", out.code));
        }
        Ok(Out::own(format!("println!(\"{}\"{codes})", format.join(" ")), Ty::Unit))
    }

    fn builtin(&mut self, name: &str, args: &[Arg], want: Option<&Ty>, line: u32) -> Res<Option<Out>> {
        let values: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        Ok(Some(match (name, values.as_slice()) {
            ("min" | "max", [a, b]) => {
                let (left, right) = match want {
                    Some(ty @ (Ty::Num(_) | Ty::Lanes(..))) => (self.emit_expr(a, Some(ty))?, self.emit_expr(b, Some(ty))?),
                    _ => self.pair(a, b)?,
                };
                let ty = match (&left.ty, &right.ty) {
                    (Ty::IntLit | Ty::Num(_), Ty::Lanes(..)) | (Ty::IntLit, _) => right.ty.clone(),
                    _ => left.ty.clone(),
                };
                let fit = |o: &Out| match (&ty, &o.ty) {
                    (Ty::Lanes(..), Ty::Num(_) | Ty::IntLit) => format!("Lanes::splat({})", o.code),
                    _ => o.code.clone(),
                };
                // A bare literal has no methods until its size is known.
                let (on, other) = if left.ty == Ty::IntLit { (fit(&right), fit(&left)) } else { (fit(&left), fit(&right)) };
                Out::own(format!("{on}.{name}({other})"), ty)
            }
            ("min" | "max", [of]) => return self.reduce(name, of).map(Some),
            ("sum" | "any" | "all" | "count", [of]) => return self.reduce(name, of).map(Some),
            ("abs" | "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos" | "trunc", [x]) => {
                let out = self.emit_expr(x, want)?;
                let code = match &out.ty {
                    Ty::Lanes(of, _) => format!("{}.map({of}::{name})", out.code),
                    _ => format!("{}.{name}()", out.code),
                };
                Out::own(code, out.ty)
            }
            ("clamp", [x, lo, hi]) => {
                let x = self.emit_expr(x, want)?;
                let (lo, hi) = (self.emit_into(lo, &x.ty)?, self.emit_into(hi, &x.ty)?);
                Out::own(format!("{}.clamp({lo}, {hi})", x.code), x.ty)
            }
            ("zip" | "enumerate" | "reversed", _) => {
                return fail(line, format!("`{name}` is for loops and comprehensions"));
            }
            _ => return Ok(None),
        }))
    }

    /// `sum(xs)`, `max(x.w for x of xs)`, `any(mask)`: many values to one.
    fn reduce(&mut self, name: &str, of: &Expr) -> Res<Out> {
        let usize = Ty::Num("usize");
        if !matches!(of.kind, ExprKind::Comp { .. }) {
            let out = self.emit_expr(of, None)?;
            match (&out.ty, name) {
                (Ty::Lanes(of, _), "max") => return Ok(Out::own(format!("{}.greatest()", out.code), Ty::Num(of))),
                (Ty::Lanes(of, _), "min") => return Ok(Out::own(format!("{}.least()", out.code), Ty::Num(of))),
                (Ty::Mask(_), "any" | "all") => return Ok(Out::own(format!("{}.{name}()", out.code), Ty::Bool)),
                (Ty::Mask(_), "count") => return Ok(Out::own(format!("{}.count()", out.code), usize)),
                _ => {}
            }
        }
        let (code, item) = self.iterate(of, false)?;
        let (ty, _) = item.whole();
        let option = |ty: Ty| Ty::Option(Box::new(ty));
        Ok(match name {
            "count" => Out::own(format!("{code}.count()"), usize),
            "any" | "all" => {
                let find = if name == "any" { "any(|it| it)" } else { "all(|it| it)" };
                Out::own(format!("{}.{find}", iterator(&code)), Ty::Bool)
            }
            "sum" => {
                let ty = if ty == Ty::IntLit { Ty::Num("i32") } else { ty };
                Out::own(format!("{code}.sum::<{}>()", super::names::rust_ty(&ty)), ty)
            }
            _ if ty.is_float() => {
                let keep = if name == "max" { ">" } else { "<" };
                Out::own(format!("{code}.reduce(|a, b| if b {keep} a {{ b }} else {{ a }})"), option(ty))
            }
            _ => {
                let copied = if matches!(item, Item::One(_, View::Ref)) { ".cloned()" } else { "" };
                Out::own(format!("{code}{copied}.{name}()"), option(ty))
            }
        })
    }
}

/// `any` and `all` want `&mut`, which a fresh iterator gives in place.
fn iterator(code: &str) -> String {
    if code.starts_with('(') { code.to_string() } else { format!("({code})") }
}
