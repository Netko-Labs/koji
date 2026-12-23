use super::Parser;
use crate::ast::{Field, Function, Item, Mode, Param, Struct, Variant};
use crate::diag::{Res, fail};
use crate::lexer::Tok;
use crate::types::Ty;

impl Parser {
    pub(super) fn item(&mut self) -> Res<Item> {
        let export = self.eat_word("export");
        let line = self.line();
        if let Tok::Rust(code) = self.tok().clone() {
            self.bump();
            return Ok(Item::Rust(code));
        }
        match self.name()?.as_str() {
            "import" => self.import(),
            "const" => {
                let name = self.name()?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.need("=")?;
                let value = self.expr()?;
                self.end_of_statement()?;
                Ok(Item::Const { name, ty, value, export })
            }
            "function" => {
                let name = self.name()?;
                Ok(Item::Function(self.function(name, export, false, line)?))
            }
            "type" => self.type_item(export),
            "class" => self.class(export),
            "test" => {
                let Tok::Str(name) = self.bump() else {
                    return fail(line, "a test needs a name: `test 'it adds' { ... }`");
                };
                Ok(Item::Test { name, body: self.block()?, line })
            }
            other => fail(line, format!("`{other}` does not start a declaration")),
        }
    }

    fn import(&mut self) -> Res<Item> {
        self.need("{")?;
        let names = self.list("}", |p| {
            let name = p.name()?;
            Ok(if p.eat_word("as") { format!("{name} as {}", p.name()?) } else { name })
        })?;
        self.need_word("from")?;
        let line = self.line();
        let Tok::Str(from) = self.bump() else {
            return fail(line, "expected where to import from, in quotes");
        };
        self.end_of_statement()?;
        Ok(Item::Import { names, from })
    }

    fn type_item(&mut self, export: bool) -> Res<Item> {
        let name = self.name()?;
        self.need("=")?;
        if self.eat("{") {
            let fields = self.list("}", Self::field)?;
            self.end_of_statement()?;
            return Ok(Item::Struct(Struct { name, fields, methods: Vec::new(), export }));
        }
        let leading_bar = self.eat("|");
        let has_fields = matches!((self.tok(), self.tok_at(1)), (Tok::Ident(_), Tok::Punct("{")));
        if leading_bar || has_fields || matches!(self.tok(), Tok::Str(_)) {
            let mut variants = vec![self.variant()?];
            while self.eat("|") {
                variants.push(self.variant()?);
            }
            self.end_of_statement()?;
            return Ok(Item::Union { name, variants, export });
        }
        let ty = self.ty()?;
        self.end_of_statement()?;
        Ok(Item::Alias { name, ty, export })
    }

    fn variant(&mut self) -> Res<Variant> {
        if let Tok::Str(name) = self.tok().clone() {
            self.bump();
            return Ok(Variant { name, fields: Vec::new() });
        }
        let name = self.name()?;
        let fields = if self.eat("{") { self.list("}", Self::field)? } else { Vec::new() };
        Ok(Variant { name, fields })
    }

    fn field(&mut self) -> Res<Field> {
        let name = self.name()?;
        self.need(":")?;
        let ty = self.ty()?;
        let default = if self.eat("=") { Some(self.expr()?) } else { None };
        Ok(Field { name, ty, default })
    }

    fn class(&mut self, export: bool) -> Res<Item> {
        let name = self.name()?;
        self.need("{")?;
        let (mut fields, mut methods) = (Vec::new(), Vec::new());
        while !self.eat("}") {
            let line = self.line();
            let private = self.eat_word("private");
            let is_static = self.eat_word("static");
            if matches!(self.tok_at(1), Tok::Punct("(" | "<")) {
                let name = self.name()?;
                methods.push(self.function(name, !private, is_static, line)?);
            } else {
                fields.push(self.field()?);
                self.end_of_statement()?;
            }
        }
        Ok(Item::Struct(Struct { name, fields, methods, export }))
    }

    fn function(&mut self, name: String, export: bool, is_static: bool, line: u32) -> Res<Function> {
        let generics = if self.eat("<") {
            self.list(">", |p| {
                let name = p.name()?;
                let bound = if p.eat_word("extends") { Some(p.name()?) } else { None };
                Ok((name, bound))
            })?
        } else {
            Vec::new()
        };
        self.need("(")?;
        let params = self.list(")", Self::param)?;
        let ret = if self.eat(":") { self.ty()? } else { Ty::Unit };
        let throws = if self.eat_word("throws") { Some(self.ty()?) } else { None };
        let body = self.block()?;
        Ok(Function { name, generics, params, ret, throws, body, export, is_static, line })
    }

    fn param(&mut self) -> Res<Param> {
        let named = matches!(self.tok_at(1), Tok::Ident(_));
        let mode = match self.tok() {
            Tok::Ident(word) if named && word == "mut" => Mode::Mut,
            Tok::Ident(word) if named && word == "move" => Mode::Move,
            _ => Mode::Borrow,
        };
        if mode != Mode::Borrow {
            self.bump();
        }
        let name = self.name()?;
        self.need(":")?;
        let ty = self.ty()?;
        let default = if self.eat("=") { Some(self.expr()?) } else { None };
        Ok(Param { name, ty, mode, default })
    }
}
