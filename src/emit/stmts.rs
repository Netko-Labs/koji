use super::iter::Item;
use super::names::{pascal, snake};
use super::ops::bare;
use super::{Emit, Local, Out, View};
use crate::ast::{Cond, Expr, ExprKind, Pattern, Stmt, StmtKind};
use crate::diag::{Res, fail, fail_with};
use crate::types::Ty;

impl Emit {
    pub(super) fn block(&mut self, body: &[Stmt]) -> Res<()> {
        self.scopes.push(Default::default());
        self.indent += 1;
        let result = body.iter().try_for_each(|stmt| self.stmt(stmt));
        self.indent -= 1;
        self.scopes.pop();
        result
    }

    fn stmt(&mut self, stmt: &Stmt) -> Res<()> {
        let line = stmt.line;
        match &stmt.kind {
            StmtKind::Let { pattern, ty, value, mutable } => {
                self.let_stmt(pattern, ty.as_ref(), value, *mutable, line)
            }
            StmtKind::Assign { target, op, value } => {
                let code = self.assign(target, op, value)?;
                self.line(line, format!("{code};"));
                Ok(())
            }
            StmtKind::If { cond, then, other } => self.if_stmt(cond, then, other.as_deref(), line),
            StmtKind::While { cond, body } => {
                self.scopes.push(Default::default());
                let head = self.cond(cond)?;
                self.line(line, format!("while {head} {{"));
                self.block(body)?;
                self.scopes.pop();
                self.line(line, "}");
                Ok(())
            }
            StmtKind::For { pattern, mutable, over, body } => {
                let (code, item) = self.iterate(over, *mutable)?;
                self.scopes.push(Default::default());
                let bound = self.bind(pattern, &item, line)?;
                self.line(line, format!("for {bound} in {code} {{"));
                self.block(body)?;
                self.scopes.pop();
                self.line(line, "}");
                Ok(())
            }
            StmtKind::Return(value) => {
                let code = match value {
                    Some(value) => self.returned(value)?,
                    None if self.throws.is_some() => "Ok(())".into(),
                    None => String::new(),
                };
                self.line(line, format!("return {code};").replace(" ;", ";"));
                Ok(())
            }
            StmtKind::Throw(value) => {
                let Some(err) = self.throws.clone() else {
                    return fail_with(
                        line,
                        "this function does not say it throws",
                        "add `throws SomeError` after its return type",
                    );
                };
                let code = self.emit_into(value, &err)?;
                self.line(line, format!("return Err({code});"));
                Ok(())
            }
            StmtKind::Break => {
                self.line(line, "break;");
                Ok(())
            }
            StmtKind::Continue => {
                self.line(line, "continue;");
                Ok(())
            }
            StmtKind::Assert(value) => self.assert(value, line),
            StmtKind::Expr(value) => {
                let out = self.emit_expr(value, None)?;
                if matches!(out.ty, Ty::Result(..)) {
                    return fail_with(line, "this can throw", "write `try` before the call");
                }
                self.line(line, format!("{};", bare(&out.code)));
                Ok(())
            }
        }
    }

    fn returned(&mut self, value: &Expr) -> Res<String> {
        let ret = self.ret.clone();
        let code = match &ret {
            Ty::View(_) => {
                let out = self.emit_expr(value, None)?;
                self.borrowed(out)
            }
            _ => self.emit_into(value, &ret)?,
        };
        let code = bare(&code).to_string();
        Ok(if self.throws.is_some() { format!("Ok({code})") } else { code })
    }

    /// `const` looks at what is there; `let` makes a copy of its own.
    fn let_stmt(&mut self, pattern: &Pattern, ty: Option<&Ty>, value: &Expr, mutable: bool, line: u32) -> Res<()> {
        let ty = ty.map(|ty| self.env.resolve(ty));
        let out = match &ty {
            Some(ty) => Out::own(self.emit_into(value, ty)?, ty.clone()),
            None => self.emit_expr(value, None)?,
        };
        if let (Ty::Array(of), ExprKind::Array(items)) = (&out.ty, &value.kind)
            && items.is_empty()
            && **of == Ty::Unknown
        {
            return fail_with(line, "an empty array needs a type", "write `let xs: u32[] = []`");
        }
        if matches!(out.ty, Ty::Result(..)) {
            return fail_with(line, "this can throw", "write `try` before the call");
        }
        let (code, view) = match out.view {
            View::Place if self.env.is_value(&out.ty) || out.ty == Ty::Unknown => (out.code, View::Own),
            View::Place if mutable => (format!("{}.clone()", out.code), View::Own),
            View::Place => (format!("&{}", out.code), View::Ref),
            View::Ref if mutable && out.ty == Ty::Str => (format!("{}.to_string()", out.code), View::Own),
            view => (out.code, view),
        };
        let item = Item::One(out.ty.clone(), view);
        let bound = self.bind_as(pattern, &item, mutable, line)?;
        let annotation = match (&ty, pattern) {
            (Some(ty), Pattern::Name(_)) => format!(": {}", super::names::rust_ty(ty)),
            _ => String::new(),
        };
        self.line(line, format!("let {bound}{annotation} = {};", bare(&code)));
        Ok(())
    }

    pub(super) fn bind(&mut self, pattern: &Pattern, item: &Item, line: u32) -> Res<String> {
        self.bind_as(pattern, item, false, line)
    }

    /// The Rust pattern that takes `item` apart, its names declared.
    fn bind_as(&mut self, pattern: &Pattern, item: &Item, mutable: bool, line: u32) -> Res<String> {
        match (pattern, item) {
            (Pattern::Name(name), _) if name == "_" => Ok("_".into()),
            (Pattern::Name(name), _) => {
                let rust = snake(name);
                let (ty, view) = item.whole();
                let local = Local { rust: rust.clone(), ty, view, mutable: mutable || view == View::RefMut };
                self.declare(name, local);
                Ok(if mutable { format!("mut {rust}") } else { rust })
            }
            (Pattern::Tuple(names), Item::Pair(a, b)) if names.len() == 2 => {
                let first = self.bind_as(&names[0], a, mutable, line)?;
                Ok(format!("({first}, {})", self.bind_as(&names[1], b, mutable, line)?))
            }
            (Pattern::Tuple(names), Item::One(Ty::Tuple(tys), view)) if names.len() == tys.len() => {
                let mut parts = Vec::new();
                for (name, ty) in names.iter().zip(tys) {
                    parts.push(self.bind_as(name, &Item::One(ty.clone(), *view), mutable, line)?);
                }
                Ok(format!("({},)", parts.join(", ")))
            }
            (Pattern::Tuple(names), Item::One(Ty::Unknown, _)) => {
                let mut parts = Vec::new();
                for name in names {
                    parts.push(self.bind_as(name, item, mutable, line)?);
                }
                Ok(format!("({})", parts.join(", ")))
            }
            (Pattern::Object(names), Item::One(Ty::Named(of, _), view)) => {
                let Some(s) = self.env.structs.get(of).cloned() else {
                    return fail(line, format!("nothing is known of the fields of {of}"));
                };
                for name in names {
                    let Some(field) = s.fields.iter().find(|f| f.name == *name) else {
                        return fail(line, format!("{of} has no field `{name}`"));
                    };
                    self.bind_as(&Pattern::Name(name.clone()), &Item::One(field.ty.clone(), *view), mutable, line)?;
                }
                let names: Vec<String> = names.iter().map(|n| snake(n)).collect();
                Ok(format!("{of} {{ {}, .. }}", names.join(", ")))
            }
            _ => fail(line, format!("{} does not come apart like this", item.whole().0.show())),
        }
    }

    /// `if (x != null)` narrows `x` inside, and `if (x == null) return`
    /// narrows it from there on, as TypeScript does.
    fn if_stmt(&mut self, cond: &Cond, then: &[Stmt], other: Option<&[Stmt]>, line: u32) -> Res<()> {
        if let Cond::Test(test) = cond
            && let Some((name, "==")) = null_check(test)
            && other.is_none()
            && leaves(then)
            && let Some(local) = self.local(name).cloned()
            && let Ty::Option(of) = &local.ty
        {
            let (bound, code) = self.narrow(name, &local, of);
            self.line(line, format!("let Some({bound}) = {code} else {{"));
            self.block(then)?;
            self.line(line, "};");
            return Ok(());
        }
        self.scopes.push(Default::default());
        let head = self.cond(cond)?;
        self.line(line, format!("if {head} {{"));
        self.block(then)?;
        self.scopes.pop();
        match other {
            Some([Stmt { kind: StmtKind::If { cond, then, other }, .. }]) => {
                self.line(line, "} else {");
                self.indent += 1;
                self.if_stmt(cond, then, other.as_deref(), line)?;
                self.indent -= 1;
            }
            Some(other) => {
                self.line(line, "} else {");
                self.block(other)?;
            }
            None => {}
        }
        self.line(line, "}");
        Ok(())
    }

    /// The condition; a name it narrows is declared in the innermost scope.
    fn cond(&mut self, cond: &Cond) -> Res<String> {
        match cond {
            Cond::Bind(pattern, value) => {
                let out = self.emit_expr(value, None)?;
                let of = match &out.ty {
                    Ty::Option(of) => (**of).clone(),
                    Ty::Unknown => Ty::Unknown,
                    ty => return fail(value.line, format!("this is {}, which is never null", ty.show())),
                };
                let own = out.view == View::Own || self.env.is_value(&of);
                let (code, view) = if own { (out.code, View::Own) } else { (self.borrowed(out), View::Ref) };
                let bound = self.bind(pattern, &Item::One(of, view), value.line)?;
                Ok(format!("let Some({bound}) = {code}"))
            }
            Cond::Test(test) => {
                if let Some((name, "!=")) = null_check(test)
                    && let Some(local) = self.local(name).cloned()
                    && let Ty::Option(of) = &local.ty
                {
                    let (bound, code) = self.narrow(name, &local, of);
                    return Ok(format!("let Some({bound}) = {code}"));
                }
                self.test(test)
            }
        }
    }

    fn narrow(&mut self, name: &str, local: &Local, of: &Ty) -> (String, String) {
        let value = self.env.is_value(of);
        let view = if value { View::Own } else { View::Ref };
        let code = if value || local.view == View::Ref { local.rust.clone() } else { format!("&{}", local.rust) };
        self.declare(name, Local { ty: of.clone(), view, ..local.clone() });
        (local.rust.clone(), code)
    }

    /// A condition for `if`: a bool, never a number or an array by accident.
    pub(super) fn test(&mut self, test: &Expr) -> Res<String> {
        let out = self.emit_expr(test, Some(&Ty::Bool))?;
        match &out.ty {
            Ty::Bool | Ty::Unknown => Ok(bare(&out.code).to_string()),
            Ty::Mask(_) => fail_with(test.line, "this is one bool a lane", "write `any(...)` or `all(...)`"),
            ty => fail(test.line, format!("a condition is a bool, and this is {}", ty.show())),
        }
    }

    fn assert(&mut self, value: &Expr, line: u32) -> Res<()> {
        if let ExprKind::Binary(op @ ("==" | "!="), a, b) = &value.kind {
            let (left, right) = self.pair(a, b)?;
            let name = if *op == "==" { "assert_eq" } else { "assert_ne" };
            self.line(line, format!("{name}!({}, {});", left.code, right.code));
            return Ok(());
        }
        let code = self.test(value)?;
        self.line(line, format!("assert!({code});"));
        Ok(())
    }

    pub(super) fn variant_path(&self, union: &str, name: &str) -> String {
        format!("{union}::{}", pascal(name))
    }
}

fn null_check(test: &Expr) -> Option<(&str, &'static str)> {
    let ExprKind::Binary(op @ ("==" | "!="), a, b) = &test.kind else {
        return None;
    };
    match (&a.kind, &b.kind) {
        (ExprKind::Name(name), ExprKind::Null) => Some((name, op)),
        _ => None,
    }
}

fn leaves(body: &[Stmt]) -> bool {
    use StmtKind::{Break, Continue, Return, Throw};
    matches!(body.last().map(|s| &s.kind), Some(Return(_) | Throw(_) | Break | Continue))
}
