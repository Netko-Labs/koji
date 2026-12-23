use super::names::{pascal, rust_ty, rust_view, snake};
use super::{Emit, Local, View};
use crate::ast::{Expr, Function, Item, Mode, Param, StmtKind, Struct, Variant};
use crate::diag::Res;
use crate::types::Ty;

impl Emit {
    pub(super) fn item(&mut self, item: &Item) -> Res<()> {
        match item {
            Item::Import { names, from } => self.import(names, from),
            Item::Const { name, ty, value, export } => {
                let line = value.line;
                self.constant(name, ty.as_ref(), value, *export, line)?;
            }
            Item::Function(f) => self.function(f, None)?,
            Item::Struct(s) => self.structure(s)?,
            Item::Union { name, variants, export } => self.union(name, variants, *export),
            Item::Alias { name, ty, export } => {
                let ty = rust_ty(&self.env.resolve(ty));
                self.line(0, format!("{}type {name} = {ty};", vis(*export)));
            }
            Item::Rust(code) => self.line(0, code.trim()),
            Item::Test { .. } => return Ok(()),
        }
        self.line(0, "");
        Ok(())
    }

    fn import(&mut self, names: &[String], from: &str) {
        let path = match from.strip_prefix("./") {
            Some(sibling) => format!("super::{}", snake(&sibling.replace('-', "_"))),
            None => from.replace('/', "::"),
        };
        self.line(0, format!("use {path}::{{{}}};", names.join(", ")));
    }

    /// Without a type, a number has none until it is used, as in Go: each use
    /// writes the number, and Rust callers see one that fits an index.
    fn constant(&mut self, name: &str, ty: Option<&Ty>, value: &Expr, export: bool, line: u32) -> Res<()> {
        let (ty, code) = match ty {
            Some(ty) => {
                let ty = self.env.resolve(ty);
                let code = self.emit_into(value, &ty)?;
                (ty, code)
            }
            None => {
                let out = self.emit_expr(value, None)?;
                let ty = if out.ty == Ty::IntLit { Ty::Num("usize") } else { out.ty };
                (ty, out.code)
            }
        };
        let ty = if ty == Ty::Str { "&str".to_string() } else { rust_ty(&ty) };
        self.line(line, format!("{}const {name}: {ty} = {code};", vis(export)));
        Ok(())
    }

    fn derives(&self, tys: &[&Ty]) -> String {
        if !tys.iter().all(|ty| self.env.is_known(ty)) {
            return String::new();
        }
        let copy = if tys.iter().all(|ty| self.env.is_copy(ty)) { "Copy, " } else { "" };
        format!("#[derive(Clone, {copy}Debug, PartialEq)]")
    }

    fn structure(&mut self, s: &Struct) -> Res<()> {
        let s = Struct { fields: self.env.structs[&s.name].fields.clone(), ..s.clone() };
        let derives = self.derives(&s.fields.iter().map(|f| &f.ty).collect::<Vec<_>>());
        if !derives.is_empty() {
            self.line(0, derives);
        }
        self.line(0, format!("{}struct {} {{", vis(s.export), s.name));
        // A class keeps its fields to itself; a type is its fields.
        let field_vis = if s.export && s.methods.is_empty() { "pub " } else { "" };
        for field in &s.fields {
            self.line(0, format!("    {field_vis}{}: {},", snake(&field.name), rust_ty(&field.ty)));
        }
        self.line(0, "}\n");
        self.default_impl(&s)?;
        if s.methods.is_empty() {
            return Ok(());
        }
        self.line(0, format!("impl {} {{", s.name));
        self.indent += 1;
        for method in &s.methods {
            self.function(method, Some(&s.name))?;
            self.line(0, "");
        }
        self.indent -= 1;
        self.line(0, "}");
        Ok(())
    }

    fn union(&mut self, name: &str, variants: &[Variant], export: bool) {
        let variants = self.env.unions.get(name).cloned().unwrap_or_else(|| variants.to_vec());
        if self.env.is_plain_union(name) {
            self.line(0, "#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]");
        } else {
            let tys: Vec<&Ty> = variants.iter().flat_map(|v| &v.fields).map(|f| &f.ty).collect();
            let derives = self.derives(&tys);
            self.line(0, derives);
        }
        self.line(0, format!("{}enum {name} {{", vis(export)));
        for variant in &variants {
            let fields: Vec<String> = variant
                .fields
                .iter()
                .map(|f| format!("{}: {}", snake(&f.name), rust_ty(&f.ty)))
                .collect();
            let fields = if fields.is_empty() { String::new() } else { format!(" {{ {} }}", fields.join(", ")) };
            self.line(0, format!("    {}{fields},", pascal(&variant.name)));
        }
        self.line(0, "}");
    }

    fn function(&mut self, f: &Function, class: Option<&str>) -> Res<()> {
        let sig = self.env.sig(f);
        let mutates = class.is_some_and(|c| self.env.mutating.contains(&format!("{c}.{}", f.name)));
        let mut params = Vec::new();
        if class.is_some() && !f.is_static {
            params.push(if mutates { "&mut self".to_string() } else { "&self".to_string() });
        }
        self.scopes.push(Default::default());
        for param in &sig.params {
            params.push(self.param(param));
        }
        let generics: Vec<String> = f
            .generics
            .iter()
            .map(|(name, bound)| match bound {
                Some(bound) => format!("{name}: {bound}"),
                None => name.clone(),
            })
            .collect();
        let generics = if generics.is_empty() { String::new() } else { format!("<{}>", generics.join(", ")) };
        let full_ret = match &sig.throws {
            Some(err) => Ty::Result(Box::new(sig.ret.clone()), Box::new(err.clone())),
            None => sig.ret.clone(),
        };
        let ret = if full_ret == Ty::Unit { String::new() } else { format!(" -> {}", rust_ty(&full_ret)) };
        let name = snake(&f.name);
        self.line(f.line, format!("{}fn {name}{generics}({}){ret} {{", vis(f.export), params.join(", ")));
        self.ret = sig.ret.clone();
        self.throws = sig.throws.clone();
        self.this = class.filter(|_| !f.is_static).map(|c| (c.to_string(), mutates));
        self.block(&f.body)?;
        let falls_through = !matches!(
            f.body.last().map(|s| &s.kind),
            Some(StmtKind::Return(_) | StmtKind::Throw(_))
        );
        if sig.throws.is_some() && sig.ret == Ty::Unit && falls_through {
            self.line(f.line, "    Ok(())");
        }
        self.this = None;
        self.scopes.pop();
        self.line(f.line, "}");
        Ok(())
    }

    fn param(&mut self, param: &Param) -> String {
        let rust = snake(&param.name);
        let by_value = self.env.is_value(&param.ty);
        let (ty, view) = match param.mode {
            Mode::Move => (rust_ty(&param.ty), View::Own),
            Mode::Borrow if by_value => (rust_ty(&param.ty), View::Own),
            Mode::Borrow => (rust_view(&param.ty), View::Ref),
            Mode::Mut => (format!("&mut {}", rust_ty(&param.ty)), View::RefMut),
        };
        let mutable = param.mode != Mode::Borrow;
        let prefix = if param.mode == Mode::Move { "mut " } else { "" };
        let local = Local { rust: rust.clone(), ty: param.ty.clone(), view, mutable };
        self.declare(&param.name, local);
        format!("{prefix}{rust}: {ty}")
    }

    pub(super) fn tests(&mut self, items: &[Item]) -> Res<()> {
        let tests: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                Item::Test { name, body, line } => Some((name, body, *line)),
                _ => None,
            })
            .collect();
        if tests.is_empty() {
            return Ok(());
        }
        self.line(0, "#[cfg(test)]\nmod tests {\n    use super::*;");
        self.indent += 1;
        for (name, body, line) in tests {
            let words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
            let name = words.map(str::to_lowercase).collect::<Vec<_>>().join("_");
            self.line(line, format!("\n    #[test]\n    fn {name}() {{"));
            self.ret = Ty::Unit;
            self.throws = None;
            self.block(body)?;
            self.line(line, "}");
        }
        self.indent -= 1;
        self.line(0, "}\n");
        Ok(())
    }
}

pub(super) fn vis(export: bool) -> &'static str {
    if export { "pub " } else { "" }
}
