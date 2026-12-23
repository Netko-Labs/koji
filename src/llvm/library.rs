//! The way in from outside: `main`, and what C may call.

use std::fmt::Write;

use super::layout::HEADER;
use super::{Exported, Func, Gen, quoted};
use crate::check::{Checked, ERR, Export, Main, Shape};
use crate::types::Ty;

impl Gen<'_> {
    pub fn main(&mut self, main: &Main) {
        self.f = Func { here: "start".into(), ..Func::default() };
        let fun = &self.checked.funs[main.fun];
        let (symbol, ret) = (quoted(&fun.symbol), fun.ret.clone());
        match main.says {
            Some(says) => {
                let result = self.room_for(&ret);
                self.line(format!("call void @{symbol}(ptr {result})"));
                let tag = self.tag_at(&result, &ret);
                let failed = self.let_(format!("icmp eq i8 {tag}, {ERR}"));
                let (wrong, well) = (self.new_block("wrong"), self.new_block("well"));
                self.choose(&failed, &wrong, &well);
                self.start(&wrong);
                let why = self.payload(&ret, &result, ERR, 0);
                let says = &self.checked.funs[says];
                let (symbol, ty) = (quoted(&says.symbol), says.locals[says.params[0]].ty.clone());
                let why = match &ty {
                    Ty::View(_) => why,
                    ty if self.is_imm(ty) => self.load(ty, &why),
                    _ => why,
                };
                let ty = if self.is_imm(&ty) { self.imm_ty(&ty) } else { "ptr".into() };
                self.line(format!("call void @{symbol}({ty} {why})"));
                self.line("ret i32 1");
                self.f.dead = true;
                self.start(&well);
            }
            None => self.line(format!("call void @{symbol}()")),
        }
        self.line("ret i32 0");
        self.finish("i32", "main", "");
    }

    fn finish(&mut self, ret: &str, name: &str, params: &str) {
        let way = Exported { ret: ret.into(), name: name.into(), params: params.into() };
        let _ = writeln!(
            self.functions,
            "{} nounwind {{\n{}  br label %start\nstart:\n{}}}\n",
            way.head(),
            self.f.entry,
            self.f.body
        );
        self.exported.push(way);
    }

    pub fn exports(&mut self) {
        let checked = self.checked;
        for export in &checked.exports {
            self.export(export);
        }
        for ty in classes(checked) {
            self.f = Func { here: "start".into(), ..Func::default() };
            self.drop_value("%it", &ty);
            self.line("call void @free(ptr %it)");
            self.line("ret void");
            self.finish("void", &format!("{}_free", ty.show()), "ptr noundef %it");
        }
    }

    fn export(&mut self, export: &Export) {
        let fun = &self.checked.funs[export.fun];
        self.f = Func { here: "start".into(), module: fun.module, ..Func::default() };
        let (mut heads, mut args, mut lent) = (Vec::new(), Vec::new(), Vec::new());
        let ret = fun.ret.clone();
        let mut out = String::new();
        if self.needs_drop(&ret) {
            let size = self.layout(&ret).0;
            out = self.let_(format!("call ptr @koji.room(i64 1, i64 {size})"));
        } else if !self.is_imm(&ret) {
            out = "%out".into();
            heads.push("ptr noundef %out".to_string());
        }
        if !out.is_empty() {
            args.push(format!("ptr {out}"));
        }
        for (at, id) in fun.params.iter().enumerate() {
            let ty = &fun.locals[*id].ty;
            match ty {
                Ty::View(of) | Ty::MutRef(of) if Self::is_list(of) => {
                    heads.push(format!("ptr noundef %a{at}, i64 noundef %n{at}"));
                    let list = self.room(HEADER);
                    self.set_header(&list, &format!("%a{at}"), &format!("%n{at}"), "0");
                    args.push(format!("ptr {list}"));
                    if let Ty::MutRef(_) = ty {
                        lent.push((list, at));
                    }
                }
                ty => {
                    heads.push(format!("{} %a{at}", self.c_ty(ty)));
                    args.push(format!(
                        "{} %a{at}",
                        self.c_ty(ty).split(' ').next().unwrap_or("ptr")
                    ));
                }
            }
        }
        let ty = self.returns(&ret);
        let call = format!("call {ty} @{}({})", quoted(&fun.symbol), args.join(", "));
        let mut back = String::new();
        if ty == "void" {
            self.line(call);
        } else {
            back = self.let_(call);
        }
        for (list, at) in lent {
            // A list that grew has left the memory its caller gave.
            let now = self.data_at(&list);
            let length = self.length_at(&list);
            let a = self.let_(format!("icmp eq ptr {now}, %a{at}"));
            let b = self.let_(format!("icmp eq i64 {length}, %n{at}"));
            let same = self.let_(format!("and i1 {a}, {b}"));
            let says =
                format!("`{}` changed the length of an array that is its caller's", export.name);
            self.or_trap(&same, |g| g.trap(&says, fun.line));
        }
        let ret_ty = if self.needs_drop(&ret) { "ptr".into() } else { ty };
        self.line(match ret_ty.as_str() {
            "void" => "ret void".into(),
            "ptr" => format!("ret ptr {out}"),
            ty => format!("ret {ty} {back}"),
        });
        let c = if ret_ty == "ptr" { "ptr".into() } else { self.c_ret(&ret) };
        self.finish(&c, &export.name, &heads.join(", "));
    }

    fn c_ret(&self, ty: &Ty) -> String {
        if !self.is_imm(ty) {
            return "void".into();
        }
        let c = self.c_ty(ty);
        // LLVM wants what is said of a result in front of its type.
        c.split_once(' ').map_or(c.clone(), |(ty, says)| format!("{says} {ty}"))
    }
}

/// The classes that C is handed, and so has to give back.
fn classes(checked: &Checked) -> Vec<Ty> {
    let mut all = Vec::new();
    for export in &checked.exports {
        let fun = &checked.funs[export.fun];
        if matches!(&fun.ret, Ty::Named(..)) && owns(checked, &fun.ret) && !all.contains(&fun.ret) {
            all.push(fun.ret.clone());
        }
    }
    all
}

fn owns(checked: &Checked, ty: &Ty) -> bool {
    match ty {
        Ty::Str | Ty::Array(_) => true,
        Ty::Fixed(of, _) => owns(checked, of),
        ty => checked
            .shapes
            .get(ty)
            .is_some_and(|shape| shape.all().into_iter().any(|ty| owns(checked, ty))),
    }
}

/// What a C or C++ program includes to call the library.
pub fn header(checked: &Checked, file: &str) -> String {
    let mut c = Header { checked, types: String::new(), said: Vec::new() };
    let mut functions = String::new();
    for export in &checked.exports {
        let fun = &checked.funs[export.fun];
        let mut params = Vec::new();
        let mut ret = "void".to_string();
        if matches!(&fun.ret, Ty::Named(..)) && !c.is_bare(&fun.ret) {
            let name = c.name(&fun.ret);
            if owns(checked, &fun.ret) {
                ret = format!("{name} *");
            } else {
                params.push(format!("{name} *out"));
            }
        } else if matches!(&fun.ret, Ty::Lanes(..) | Ty::Mask(_) | Ty::Fixed(..)) {
            params.push(c.member(&fun.ret, "out"));
        } else if fun.ret != Ty::Unit {
            ret = c.name(&fun.ret);
        }
        for id in &fun.params {
            let local = &fun.locals[*id];
            params.extend(c.param(&local.ty, &local.name));
        }
        let params = if params.is_empty() { "void".into() } else { params.join(", ") };
        let space = if ret.ends_with('*') { "" } else { " " };
        let _ = writeln!(functions, "{ret}{space}{}({params});", export.name);
    }
    for ty in classes(checked) {
        let name = ty.show();
        let _ = writeln!(functions, "void {name}_free({name} *it);");
    }
    let types = c.types;
    format!(
        "// Written by koji from {file}.\n#pragma once\n\n#include <stdbool.h>\n#include <stddef.h>\n\
         #include <stdint.h>\n\n#ifdef __cplusplus\nextern \"C\" {{\n#endif\n\n{types}{functions}\n\
         #ifdef __cplusplus\n}}\n#endif\n"
    )
}

struct Header<'a> {
    checked: &'a Checked,
    types: String,
    said: Vec<Ty>,
}

impl Header<'_> {
    fn is_bare(&self, ty: &Ty) -> bool {
        matches!(self.checked.shapes.get(ty), Some(Shape::Enum(_)))
    }

    fn name(&mut self, ty: &Ty) -> String {
        match ty {
            Ty::Num(name) => match *name {
                "f32" => "float".into(),
                "f64" => "double".into(),
                "usize" => "size_t".into(),
                "isize" => "ptrdiff_t".into(),
                name if name.starts_with('u') => format!("uint{}_t", &name[1..]),
                name => format!("int{}_t", &name[1..]),
            },
            Ty::Bool => "bool".into(),
            ty => {
                self.declare(ty);
                ty.show()
            }
        }
    }

    fn declare(&mut self, ty: &Ty) {
        if self.said.contains(ty) {
            return;
        }
        self.said.push(ty.clone());
        let name = ty.show();
        let text = match self.checked.shapes.get(ty) {
            Some(Shape::Enum(variants)) => {
                let each = variants.iter().enumerate().map(|(at, (variant, _))| {
                    let variant: String = variant
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                        .collect();
                    format!("  {name}_{variant} = {at},\n")
                });
                format!("typedef uint8_t {name};\nenum {{\n{}}};\n\n", each.collect::<String>())
            }
            Some(Shape::Struct(fields)) if !owns(self.checked, ty) => {
                let fields: Vec<_> = fields.clone();
                let each =
                    fields.iter().map(|(name, ty)| format!("  {};\n", self.member(ty, name)));
                let body: String = each.collect();
                format!("typedef struct {name} {{\n{body}}} {name};\n\n")
            }
            _ => format!("typedef struct {name} {name};\n\n"),
        };
        self.types.push_str(&text);
    }

    fn member(&mut self, ty: &Ty, name: &str) -> String {
        match ty {
            Ty::Lanes(of, n) => format!("{}[{}]", self.member(&Ty::Num(of), name), n.get()),
            Ty::Mask(n) => format!("bool {name}[{}]", n.get()),
            Ty::Fixed(of, n) => self.member(of, &format!("{name}[{}]", n.get())),
            ty => format!("{} {name}", self.name(ty)),
        }
    }

    fn param(&mut self, ty: &Ty, name: &str) -> Vec<String> {
        let name = if name == "this" { "it" } else { name };
        match ty {
            Ty::View(of) | Ty::MutRef(of) => {
                let held = if let Ty::View(_) = ty { "const " } else { "" };
                match &**of {
                    Ty::Str => vec![format!("{held}char *{name}"), format!("size_t {name}Length")],
                    Ty::Array(of) => {
                        vec![
                            format!("{held}{} *{name}", self.name(of)),
                            format!("size_t {name}Length"),
                        ]
                    }
                    of => vec![format!("{held}{} *{name}", self.name(of))],
                }
            }
            Ty::Num(_) | Ty::Bool => vec![format!("{} {name}", self.name(ty))],
            ty if self.is_bare(ty) => vec![format!("{} {name}", self.name(ty))],
            Ty::Lanes(..) | Ty::Mask(_) | Ty::Fixed(..) => {
                vec![format!("const {}", self.member(ty, name))]
            }
            ty => vec![format!("const {} *{name}", self.name(ty))],
        }
    }
}
