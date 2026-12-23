//! `==`, `<`, showing and hashing for a type nobody wrote them for. They are
//! written in Koji and checked like the rest.

use std::rc::Rc;

use super::{Checker, FunDecl, Shape};
use crate::ast::Item;
use crate::diag::{Res, fail, fail_with};
use crate::parser::parse;
use crate::types::Ty;

impl Checker<'_> {
    /// The function that does `what` for `ty`.
    pub fn derived(&mut self, what: &str, ty: &Ty, line: u32) -> Res<usize> {
        // A number's or a string's is in the library.
        let library = match (what, ty) {
            ("show", Ty::Num(n)) if crate::types::is_float(n) => Some("showFloat"),
            ("show", Ty::Num(_) | Ty::Lane(_)) => Some("showInt"),
            ("show", Ty::Bool) => Some("showBool"),
            ("show", Ty::Str) => Some("showText"),
            ("parse", Ty::Num(n)) if crate::types::is_float(n) => Some("parseFloat"),
            ("parse", Ty::Num(_)) => Some("parseInt"),
            ("parse", ty) => return fail(line, format!("text does not read as {}", ty.show())),
            ("eq", Ty::Str) => Some("sameText"),
            ("cmp", Ty::Str) => Some("compareText"),
            ("cmp", Ty::Num(_) | Ty::Lane(_) | Ty::Bool) => Some("compareNumbers"),
            ("hash", Ty::Str) => Some("hashText"),
            ("hash", Ty::Num(n)) if crate::types::is_float(n) => Some("hashFloat"),
            ("hash", Ty::Num(_) | Ty::Bool | Ty::Lane(_)) => Some("hashInt"),
            _ => None,
        };
        if let Some(name) = library {
            let decl = self.funs[self.program.std(name)].clone();
            let targs = if decl.ast.generics.is_empty() { Vec::new() } else { vec![ty.clone()] };
            return self.instance(&decl, targs);
        }
        let key = format!("{what} {ty:?}");
        if let Some(fun) = self.instances.get(&(key.clone(), Vec::new())) {
            return Ok(*fun);
        }
        let body = self.derived_body(what, ty, line)?;
        let head = match what {
            "show" => "show(a: u8, mut out: string)",
            "eq" => "eq(a: u8, b: u8): bool",
            "cmp" => "cmp(a: u8, b: u8): i32",
            _ => "hash(a: u8, h: u64): u64",
        };
        let source = format!("function {head} {{\n{body}\n}}");
        let mut items = parse(&source).map_err(|d| crate::diag::Diag { line, ..d })?;
        let Some(Item::Function(mut ast)) = items.pop() else {
            return fail(line, "a derived function did not parse");
        };
        let sides = if matches!(what, "eq" | "cmp") { 2 } else { 1 };
        for param in &mut ast.params[..sides] {
            param.ty = ty.clone();
        }
        ast.name = format!("{what} of {}", ty.show());
        let module = self.program.module("std/show").unwrap_or_default();
        let decl = Rc::new(FunDecl { key, module, ast, this: None, is_extern: false });
        self.instance(&decl, Vec::new())
    }

    fn derived_body(&mut self, what: &str, ty: &Ty, line: u32) -> Res<String> {
        let own = match what {
            "show" => ["show", "toString"].as_slice(),
            "eq" => &["equals"],
            "cmp" => &["compare"],
            _ => &["hash"],
        };
        for name in own {
            if self.method_key(ty, name).is_some() {
                return Ok(match *name {
                    "show" => "a.show(mut out)".into(),
                    "toString" => "out.append(a.toString())".into(),
                    "hash" => "return a.hash(h)".into(),
                    name => format!("return a.{name}(b)"),
                });
            }
        }
        let list =
            matches!(ty, Ty::Array(_) | Ty::Fixed(..) | Ty::Lanes(..) | Ty::Mask(_) | Ty::Soa(..));
        if list {
            return Ok(match what {
                "show" => {
                    "out.append('[')\nfor (const i of 0..a.length) {\nif (i > 0) out.append(', ')\n\
                     __show(a[i], out)\n}\nout.append(']')"
                }
                "eq" => {
                    "if (a.length != b.length) return false\nfor (const i of 0..a.length) {\n\
                     if (a[i] != b[i]) return false\n}\nreturn true"
                }
                "cmp" => {
                    "for (const i of 0..min(a.length, b.length)) {\nconst c = __compare(a[i], b[i])\n\
                     if (c != 0) return c\n}\nreturn __compare(a.length, b.length)"
                }
                _ => {
                    "let sum = __hash(a.length, h)\nfor (const i of 0..a.length) sum = __hash(a[i], sum)\n\
                     return sum"
                }
            }
            .into());
        }
        let verb = match what {
            "show" => "shown",
            "eq" => "compared with `==`",
            "cmp" => "put in order",
            _ => "a key",
        };
        match self.shape(ty, line)? {
            Some(Shape::Struct(fields)) => {
                let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
                let mut body = String::new();
                let (open, close, named) = match ty {
                    Ty::Tuple(_) => ("[".to_string(), "]", false),
                    Ty::Named(key, _)
                        if !self.structs[key].ast.methods.is_empty() || self.is_class(key) =>
                    {
                        (format!("{} {{ ", ty.show()), " }", true)
                    }
                    _ => ("{ ".to_string(), " }", true),
                };
                if what == "show" {
                    body += &format!("out.append('{open}')\n");
                }
                body += &each_part(what, 0, &names, named);
                body += finish(what);
                if what == "show" {
                    body += &format!("out.append('{close}')\n");
                }
                Ok(body)
            }
            Some(Shape::Enum(variants)) => {
                let mut body = String::from(match what {
                    "eq" => "if (__tag(a) != __tag(b)) return false\n",
                    "cmp" => "if (__tag(a) != __tag(b)) return __compare(__tag(a), __tag(b))\n",
                    "hash" => "let h = __hash(__tag(a), h)\n",
                    _ => "",
                });
                let option = matches!(ty, Ty::Option(_));
                for (at, (name, fields)) in variants.iter().enumerate() {
                    if fields.is_empty() && what != "show" {
                        continue;
                    }
                    body += &format!("if (__tag(a) == {at}) {{\n");
                    let names: Vec<_> = fields.iter().map(|(name, _)| name.as_str()).collect();
                    match (what, fields.is_empty()) {
                        ("show", true) => body += &format!("out.append('{name}')\n"),
                        ("show", false) if option => body += "__show(__part(a, 1, 0), out)\n",
                        ("show", false) => {
                            body += &format!("out.append('{name} {{ ')\n");
                            body += &each_part(what, at, &names, true);
                            body += "out.append(' }')\n";
                        }
                        _ => body += &(each_part(what, at, &names, true) + finish(what)),
                    }
                    body += "}\n";
                }
                Ok(body + if what == "hash" { "return h\n" } else { finish(what) })
            }
            None => fail_with(
                line,
                format!("{} cannot be {verb}", ty.show()),
                "give what holds it a method for that",
            ),
        }
    }

    fn is_class(&self, key: &str) -> bool {
        self.methods.keys().any(|(of, _)| of == key)
    }
}

/// `what` on each field in turn.
fn each_part(what: &str, variant: usize, names: &[&str], named: bool) -> String {
    let mut body = String::new();
    for (i, name) in names.iter().enumerate() {
        let (a, b) = (format!("__part(a, {variant}, {i})"), format!("__part(b, {variant}, {i})"));
        body += &match what {
            "show" => {
                let comma = if i > 0 { ", " } else { "" };
                let label = if named { format!("{name}: ") } else { String::new() };
                format!("out.append('{comma}{label}')\n__show({a}, out)\n")
            }
            "eq" => format!("if ({a} != {b}) return false\n"),
            "cmp" => format!("const c{i} = __compare({a}, {b})\nif (c{i} != 0) return c{i}\n"),
            _ if i == 0 => format!("let sum = __hash({a}, h)\n"),
            _ => format!("sum = __hash({a}, sum)\n"),
        };
    }
    if what == "hash" {
        body += if names.is_empty() { "return h\n" } else { "return sum\n" };
    }
    body
}

fn finish(what: &str) -> &'static str {
    match what {
        "eq" => "return true\n",
        "cmp" => "return 0\n",
        _ => "",
    }
}
