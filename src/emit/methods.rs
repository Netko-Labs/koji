use super::iter::Item;
use super::mutation::MUTATING;
use super::names::snake;
use super::{Emit, Out, View};
use crate::ast::{Arg, ArrowBody, Expr, ExprKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    pub(super) fn method_call(&mut self, on: &Expr, name: &str, args: &[Arg], want: Option<&Ty>, line: u32) -> Res<Out> {
        if matches!(name, "map" | "filter" | "entries") {
            let whole = Expr { kind: ExprKind::Call(Box::new(Expr { kind: ExprKind::Field(Box::new(on.clone()), name.into()), line }), args.to_vec()), line };
            if matches!(self.emit_expr(on, None)?.ty, Ty::Array(_) | Ty::Fixed(..) | Ty::Lanes(..) | Ty::Soa(..) | Ty::Range(_) | Ty::Set(_)) {
                let (code, item) = self.iterate(&whole, false)?;
                return Ok(self.collected(code, item));
            }
        }
        let out = self.emit_expr(on, None)?;
        if MUTATING.contains(&name) {
            self.check_mutable(on, line)?;
        }
        match out.ty.clone() {
            Ty::Named(class, _) if self.env.structs.contains_key(&class) => {
                if let Some((sig, _)) = self.env.method(&class, name) {
                    if self.env.mutating.contains(&format!("{class}.{name}")) {
                        self.check_mutable(on, line)?;
                    }
                    return self.signed_call(&format!("{}.{}", out.code, snake(name)), &sig, args, line);
                }
                if name == "clone" {
                    return Ok(Out::own(format!("{}.clone()", out.code), out.ty));
                }
                fail(line, format!("{class} has no method `{name}`"))
            }
            Ty::Array(of) => self.array_method(out, &of, name, args, line),
            Ty::Soa(row, None) => self.columns_method(out, &row, name, args, line),
            Ty::Map(k, v) => self.map_method(out, &k, &v, name, args),
            Ty::Set(of) => {
                let rust = match name {
                    "add" => "insert",
                    "has" => "contains",
                    "delete" => "remove",
                    other => other,
                };
                let args = self.key_args(args, &of, rust == "insert")?;
                Ok(Out::own(format!("{}.{rust}({args})", out.code), if name == "clear" { Ty::Unit } else { Ty::Bool }))
            }
            Ty::Str if name == "clone" => Ok(Out::own(format!("{}.to_string()", out.code), Ty::Str)),
            _ => {
                let args = self.rust_args(args)?;
                let ty = match name {
                    "clone" => out.ty.clone(),
                    _ => want.cloned().unwrap_or(Ty::Unknown),
                };
                Ok(Out::own(format!("{}.{}({args})", out.code, snake(name)), ty))
            }
        }
    }

    fn check_mutable(&self, on: &Expr, line: u32) -> Res<()> {
        if let ExprKind::Name(name) = &on.kind
            && let Some(local) = self.local(name)
            && !local.mutable
        {
            let help = match local.view {
                View::Ref => format!("take it as `mut {name}`"),
                _ => format!("declare it with `let {name}`"),
            };
            return fail_with(line, format!("`{name}` is only looked at here, and this changes it"), help);
        }
        Ok(())
    }

    fn array_method(&mut self, out: Out, of: &Ty, name: &str, args: &[Arg], line: u32) -> Res<Out> {
        let code = &out.code;
        let values: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        let item = if self.env.is_value(of) { Item::One(of.clone(), View::Own) } else { Item::One(of.clone(), View::Ref) };
        let walk = if self.env.is_value(of) { ".iter().copied()" } else { ".iter()" };
        let option = |ty: &Ty| Ty::Option(Box::new(ty.clone()));
        Ok(match (name, values.as_slice()) {
            ("push", [value]) => Out::own(format!("{code}.push({})", self.emit_into(value, of)?), Ty::Unit),
            ("pop", []) => Out::own(format!("{code}.pop()"), option(of)),
            ("clear" | "reverse", []) => Out::own(format!("{code}.{name}()"), Ty::Unit),
            ("clone", []) => Out::own(format!("{code}.to_vec()"), out.ty),
            ("sort", []) if of.is_float() => Out::own(format!("{code}.sort_unstable_by({}::total_cmp)", super::names::rust_ty(of)), Ty::Unit),
            ("sort", []) => Out::own(format!("{code}.sort_unstable()"), Ty::Unit),
            ("sortBy", [Expr { kind: ExprKind::Arrow(params, body), .. }]) if params.len() == 1 => {
                let key = self.closure(&params[0], body, &Item::One(of.clone(), View::Ref), false)?.0;
                Out::own(format!("{code}.sort_by_key({key})"), Ty::Unit)
            }
            ("truncate" | "reserve", [n]) => {
                let n = self.emit_into(n, &Ty::Num("usize"))?;
                Out::own(format!("{code}.{name}({n})"), Ty::Unit)
            }
            ("resize", [n, value]) => {
                let (n, value) = (self.emit_into(n, &Ty::Num("usize"))?, self.emit_into(value, of)?);
                Out::own(format!("{code}.resize({n}, {value})"), Ty::Unit)
            }
            ("fill", [value]) => Out::own(format!("{code}.fill({})", self.emit_into(value, of)?), Ty::Unit),
            ("append", [more]) => {
                let more = self.emit_expr(more, None)?;
                let more = self.borrowed(more);
                Out::own(format!("{code}.extend_from_slice({more})"), Ty::Unit)
            }
            ("at", [index]) => {
                let index = self.index_code(index, &out)?;
                let copied = if self.env.is_value(of) { ".copied()" } else { ".cloned()" };
                Out::own(format!("{code}.get({index}){copied}"), option(of))
            }
            ("includes", [value]) => {
                let value = self.emit_expr(value, Some(of))?;
                let value = self.borrowed(value);
                Out::own(format!("{code}.contains({value})"), Ty::Bool)
            }
            ("indexOf", [value]) => {
                let value = self.emit_into(value, of)?;
                Out::own(format!("{code}.iter().position(|it| *it == {value})"), option(&Ty::Num("usize")))
            }
            ("some" | "every" | "findIndex", [Expr { kind: ExprKind::Arrow(params, body), .. }]) if params.len() == 1 => {
                let (test, _) = self.test_closure(&params[0], body, &item)?;
                let (rust, ty) = match name {
                    "some" => ("any", Ty::Bool),
                    "every" => ("all", Ty::Bool),
                    _ => ("position", option(&Ty::Num("usize"))),
                };
                Out::own(format!("{code}{walk}.{rust}({test})"), ty)
            }
            ("reduce", [Expr { kind: ExprKind::Arrow(params, body), .. }, first]) if params.len() == 2 => {
                let first_out = self.emit_expr(first, Some(of))?;
                let ty = first_out.ty.clone();
                self.scopes.push(Default::default());
                let acc = self.bind(&params[0], &Item::One(ty.clone(), View::Own), line)?;
                let it = self.bind(&params[1], &item, line)?;
                let (body, _) = self.arrow_body(body, Some(&ty))?;
                self.scopes.pop();
                Out::own(format!("{code}{walk}.fold({}, |{acc}, {it}| {body})", first_out.code), ty)
            }
            _ => {
                let args = self.rust_args(args)?;
                Out::unknown(format!("{code}.{}({args})", snake(name)))
            }
        })
    }

    fn test_closure(&mut self, param: &crate::ast::Pattern, body: &ArrowBody, item: &Item) -> Res<(String, Ty)> {
        self.scopes.push(Default::default());
        let bound = self.bind(param, item, 0)?;
        let (code, ty) = self.arrow_body(body, Some(&Ty::Bool))?;
        self.scopes.pop();
        Ok((format!("|{bound}| {code}"), ty))
    }

    fn columns_method(&mut self, out: Out, row: &str, name: &str, args: &[Arg], line: u32) -> Res<Out> {
        let row = Ty::Named(row.to_string(), vec![]);
        match (name, args) {
            ("push", [value]) => {
                let value = self.emit_into(&value.value, &row)?;
                Ok(Out::own(format!("{}.push({value})", out.code), Ty::Unit))
            }
            ("clear", []) => Ok(Out::own(format!("{}.clear()", out.code), Ty::Unit)),
            _ => fail(line, format!("`soa` arrays have no `{name}` yet")),
        }
    }

    fn map_method(&mut self, out: Out, key: &Ty, value: &Ty, name: &str, args: &[Arg]) -> Res<Out> {
        let code = &out.code;
        let option = Ty::Option(Box::new(value.clone()));
        Ok(match (name, args) {
            ("set", [k, v]) => {
                let (k, v) = (self.emit_into(&k.value, key)?, self.emit_into(&v.value, value)?);
                Out::own(format!("{code}.insert({k}, {v})"), Ty::Unknown)
            }
            ("get", [_]) => {
                let copied = if self.env.is_copy(value) { ".copied()" } else { ".cloned()" };
                Out::own(format!("{code}.get({}){copied}", self.key_args(args, key, false)?), option)
            }
            ("has", [_]) => Out::own(format!("{code}.contains_key({})", self.key_args(args, key, false)?), Ty::Bool),
            ("delete", [_]) => Out::own(format!("{code}.remove({})", self.key_args(args, key, false)?), option),
            ("clear", []) => Out::own(format!("{code}.clear()"), Ty::Unit),
            _ => Out::unknown(format!("{code}.{}({})", snake(name), self.rust_args(args)?)),
        })
    }

    fn key_args(&mut self, args: &[Arg], key: &Ty, keeps: bool) -> Res<String> {
        let mut codes = Vec::new();
        for arg in args {
            codes.push(if keeps {
                self.emit_into(&arg.value, key)?
            } else {
                let out = self.emit_expr(&arg.value, Some(key))?;
                self.borrowed(out)
            });
        }
        Ok(codes.join(", "))
    }
}
