use std::collections::{HashMap, HashSet};

use super::mutation::mutating_methods;
use super::names::pascal;
use crate::ast::{Expr, Field, Function, Item, Param, Struct, Variant};
use crate::types::Ty;

/// What the file declares, by name, with aliases already resolved.
#[derive(Default)]
pub struct Env {
    pub structs: HashMap<String, Struct>,
    pub unions: HashMap<String, Vec<Variant>>,
    /// The union each variant with a type-like name belongs to.
    pub variants: HashMap<String, String>,
    pub functions: HashMap<String, Sig>,
    pub consts: HashMap<String, Const>,
    pub imports: HashSet<String>,
    /// `Class.method` for each method that changes `this`.
    pub mutating: HashSet<String>,
    aliases: HashMap<String, Ty>,
}

#[derive(Clone)]
pub struct Sig {
    pub params: Vec<Param>,
    pub ret: Ty,
    pub throws: Option<Ty>,
}

pub struct Const {
    pub ty: Option<Ty>,
    pub value: Expr,
}

impl Env {
    pub fn new(items: &[Item]) -> Self {
        let mut env = Env::default();
        for item in items {
            if let Item::Alias { name, ty, .. } = item {
                env.aliases.insert(name.clone(), ty.clone());
            }
        }
        for item in items {
            env.add(item);
        }
        env.mutating = mutating_methods(&env.structs);
        env
    }

    fn add(&mut self, item: &Item) {
        match item {
            Item::Import { names, .. } => {
                let local = |n: &String| n.rsplit(" as ").next().unwrap_or(n).to_string();
                self.imports.extend(names.iter().map(local));
            }
            Item::Const { name, ty, value, .. } => {
                let ty = ty.as_ref().map(|ty| self.resolve(ty));
                self.consts.insert(name.clone(), Const { ty, value: value.clone() });
            }
            Item::Function(f) => {
                self.functions.insert(f.name.clone(), self.sig(f));
            }
            Item::Struct(s) => {
                let mut s = s.clone();
                self.resolve_fields(&mut s.fields);
                self.structs.insert(s.name.clone(), s);
            }
            Item::Union { name, variants, .. } => {
                let mut variants = variants.clone();
                for variant in &mut variants {
                    self.resolve_fields(&mut variant.fields);
                    self.variants.insert(variant.name.clone(), name.clone());
                }
                self.unions.insert(name.clone(), variants);
            }
            Item::Alias { .. } | Item::Test { .. } | Item::Rust(_) => {}
        }
    }

    fn resolve_fields(&self, fields: &mut [Field]) {
        for field in fields {
            field.ty = self.resolve(&field.ty);
        }
    }

    pub fn sig(&self, f: &Function) -> Sig {
        let mut params = f.params.clone();
        for param in &mut params {
            param.ty = self.resolve(&param.ty);
        }
        let throws = f.throws.as_ref().map(|ty| self.resolve(ty));
        Sig { params, ret: self.resolve(&f.ret), throws }
    }

    pub fn method(&self, class: &str, name: &str) -> Option<(Sig, bool)> {
        let method = self.structs.get(class)?.methods.iter().find(|m| m.name == name)?;
        Some((self.sig(method), method.is_static))
    }

    pub fn resolve(&self, ty: &Ty) -> Ty {
        let inner = |ty: &Ty| Box::new(self.resolve(ty));
        match ty {
            Ty::Named(name, _) if self.aliases.contains_key(name) => {
                self.resolve(&self.aliases[name])
            }
            Ty::Named(name, args) => {
                Ty::Named(name.clone(), args.iter().map(|a| self.resolve(a)).collect())
            }
            Ty::Array(of) => Ty::Array(inner(of)),
            Ty::Fixed(of, n) => Ty::Fixed(inner(of), n.clone()),
            Ty::Option(of) => Ty::Option(inner(of)),
            Ty::Set(of) => Ty::Set(inner(of)),
            Ty::View(of) => Ty::View(inner(of)),
            Ty::Map(k, v) => Ty::Map(inner(k), inner(v)),
            Ty::Tuple(of) => Ty::Tuple(of.iter().map(|t| self.resolve(t)).collect()),
            other => other.clone(),
        }
    }

    /// A union whose variants carry nothing: a byte, copied like a number.
    pub fn is_plain_union(&self, name: &str) -> bool {
        self.unions.get(name).is_some_and(|vs| vs.iter().all(|v| v.fields.is_empty()))
    }

    pub fn has_variant(&self, union: &str, literal: &str) -> bool {
        let name = pascal(literal);
        self.unions.get(union).is_some_and(|vs| vs.iter().any(|v| pascal(&v.name) == name))
    }

    /// Passed and bound by value, not by reference.
    pub fn is_value(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(name, _) => self.is_plain_union(name),
            Ty::Option(of) => self.is_value(of),
            Ty::Tuple(of) => of.iter().all(|t| self.is_value(t)),
            Ty::View(_) => true,
            _ => ty.is_scalar(),
        }
    }

    pub fn is_copy(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(name, _) => match (self.structs.get(name), self.unions.get(name)) {
                (Some(s), _) => s.fields.iter().all(|f| self.is_copy(&f.ty)),
                (_, Some(vs)) => vs.iter().flat_map(|v| &v.fields).all(|f| self.is_copy(&f.ty)),
                _ => false,
            },
            Ty::Fixed(of, _) | Ty::Option(of) => self.is_copy(of),
            Ty::Tuple(of) => of.iter().all(|t| self.is_copy(t)),
            Ty::Soa(_, size) => size.is_some(),
            _ => self.is_value(ty),
        }
    }

    /// Whether we know everything the type holds, so its traits can be derived.
    pub fn is_known(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(name, _) => self.structs.contains_key(name) || self.unions.contains_key(name),
            Ty::Array(of) | Ty::Fixed(of, _) | Ty::Option(of) | Ty::Set(of) => self.is_known(of),
            Ty::Map(k, v) => self.is_known(k) && self.is_known(v),
            Ty::Tuple(of) => of.iter().all(|t| self.is_known(t)),
            Ty::Unknown => false,
            _ => true,
        }
    }
}
