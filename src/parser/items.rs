use super::Parser;
use crate::ast::{Field, Function, Generic, Item, Mode, Param, Struct, Variant};
use crate::diag::{Res, fail};
use crate::lexer::Tok;
use crate::types::Ty;

impl Parser {
    pub(super) fn item(&mut self) -> Res<Item> {
        let export = self.eat_word("export");
        let line = self.line();
        match self.name()?.as_str() {
            "import" => self.import(line),
            "extend" => {
                let generics = self.generics()?;
                let ty = self.ty()?;
                self.need("{")?;
                let (_, methods) = self.members()?;
                Ok(Item::Extend { generics, ty, methods })
            }
            "extern" => {
                self.need_word("function")?;
                let name = self.name()?;
                self.need("(")?;
                let params = self.list(")", Self::param)?;
                let ret = if self.eat(":") { self.ty()? } else { Ty::Unit };
                self.end_of_statement()?;
                let (generics, throws, body) = (Vec::new(), None, Vec::new());
                Ok(Item::Extern(Function {
                    name,
                    generics,
                    params,
                    ret,
                    throws,
                    body,
                    export,
                    is_static: false,
                    line,
                }))
            }
            "const" => {
                let name = self.name()?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.need("=")?;
                let value = self.expr()?;
                self.end_of_statement()?;
                Ok(Item::Const { name, ty, value, export, line })
            }
            "function" => {
                let name = self.name()?;
                Ok(Item::Function(self.function(name, export, false, line)?))
            }
            "type" => self.type_item(export, line),
            "class" => self.class(export, line),
            "test" => {
                let Tok::Str(name) = self.bump() else {
                    return fail(line, "a test needs a name: `test 'it adds' { ... }`");
                };
                Ok(Item::Test { name, body: self.block()?, line })
            }
            other => fail(line, format!("`{other}` does not start a declaration")),
        }
    }

    fn import(&mut self, line: u32) -> Res<Item> {
        // `import './rim.c'`: what goes into the program with this file, and has no names.
        if let Tok::Str(from) = self.tok() {
            let from = from.clone();
            self.bump();
            self.end_of_statement()?;
            return Ok(Item::Import { names: Vec::new(), from, line });
        }
        self.need("{")?;
        let names = self.list("}", |p| {
            let name = p.name()?;
            let local = if p.eat_word("as") { p.name()? } else { name.clone() };
            Ok((name, local))
        })?;
        self.need_word("from")?;
        let Tok::Str(from) = self.bump() else {
            return fail(line, "expected where to import from, in quotes");
        };
        self.end_of_statement()?;
        Ok(Item::Import { names, from, line })
    }

    fn type_item(&mut self, export: bool, line: u32) -> Res<Item> {
        let name = self.name()?;
        let generics = self.generics()?;
        self.need("=")?;
        if self.eat("{") {
            let fields = self.list("}", Self::field)?;
            self.end_of_statement()?;
            return Ok(Item::Struct(Struct {
                name,
                generics,
                fields,
                methods: Vec::new(),
                export,
                line,
            }));
        }
        let leading_bar = self.eat("|");
        let is_variant = match (self.tok(), self.tok_at(1)) {
            (Tok::Str(_), _) | (Tok::Ident(_), Tok::Punct("{")) => true,
            // `Name | null` is a type that may be missing.
            (Tok::Ident(name), Tok::Punct("|")) => {
                name.starts_with(char::is_uppercase)
                    && !matches!(self.tok_at(2), Tok::Ident(next) if next == "null" || next == "undefined")
            }
            _ => false,
        };
        if leading_bar || is_variant {
            let mut variants = vec![self.variant()?];
            while self.eat("|") {
                variants.push(self.variant()?);
            }
            self.end_of_statement()?;
            if !generics.is_empty() {
                return fail(line, "a union cannot take types yet");
            }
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

    fn class(&mut self, export: bool, line: u32) -> Res<Item> {
        let name = self.name()?;
        let generics = self.generics()?;
        self.need("{")?;
        let (fields, methods) = self.members()?;
        Ok(Item::Struct(Struct { name, generics, fields, methods, export, line }))
    }

    fn members(&mut self) -> Res<(Vec<Field>, Vec<Function>)> {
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
        Ok((fields, methods))
    }

    fn generics(&mut self) -> Res<Vec<Generic>> {
        if !self.eat("<") {
            return Ok(Vec::new());
        }
        self.list(">", |p| {
            let name = p.name()?;
            let bound = if p.eat_word("extends") { Some(p.name()?) } else { None };
            Ok((name, bound))
        })
    }

    fn function(
        &mut self,
        name: String,
        export: bool,
        is_static: bool,
        line: u32,
    ) -> Res<Function> {
        let generics = self.generics()?;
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
