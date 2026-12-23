use super::Parser;
use super::exprs::{SHIFT, at};
use crate::ast::{
    Arg, Arm, ArrowBody, Expr, ExprKind, MatchPattern, Pattern, Stmt, StmtKind, TemplatePart,
};
use crate::diag::{Res, fail};
use crate::lexer::{Part, Tok, Token};

impl Parser {
    pub(super) fn primary(&mut self) -> Res<Expr> {
        let line = self.line();
        let kind = match self.bump() {
            Tok::Int(n) => ExprKind::Int(n),
            Tok::Float(n) => ExprKind::Float(n),
            Tok::Str(s) => ExprKind::Str(s),
            Tok::Template(parts) => ExprKind::Template(template(parts)?),
            Tok::Tag(tag) => return Self::element(*tag, line),
            Tok::Punct("(") => {
                let inner = self.expr()?;
                self.need(")")?;
                return Ok(inner);
            }
            Tok::Punct("[") => return self.array(line),
            Tok::Punct("{") => return self.object(line),
            Tok::Ident(word) => match word.as_str() {
                "true" => ExprKind::Bool(true),
                "false" => ExprKind::Bool(false),
                "null" | "undefined" => ExprKind::Null,
                "this" => ExprKind::This,
                "new" => {
                    let ty = self.ty_atom()?;
                    self.need("(")?;
                    self.need(")")?;
                    ExprKind::New(ty)
                }
                "match" if self.is("(") => return self.match_expr(line),
                _ => ExprKind::Name(word),
            },
            _ => {
                self.at -= 1;
                return fail(line, format!("expected a value, found {}", self.found()));
            }
        };
        Ok(at(line, kind))
    }

    fn array(&mut self, line: u32) -> Res<Expr> {
        if self.eat("]") {
            return Ok(at(line, ExprKind::Array(Vec::new())));
        }
        let first = self.expr()?;
        if self.is_word("for") {
            let comp = self.comprehension(first)?;
            self.need("]")?;
            return Ok(comp);
        }
        let mut items = vec![first];
        if self.eat(",") {
            items.extend(self.list("]", Self::expr)?);
        } else {
            self.need("]")?;
        }
        Ok(at(line, ExprKind::Array(items)))
    }

    pub(super) fn comprehension(&mut self, value: Expr) -> Res<Expr> {
        self.need_word("for")?;
        let pattern = self.pattern()?;
        self.need_word("of")?;
        let over = Box::new(self.expr()?);
        let cond = if self.eat_word("if") { Some(Box::new(self.expr()?)) } else { None };
        let line = value.line;
        Ok(at(line, ExprKind::Comp { value: Box::new(value), pattern, over, cond }))
    }

    fn object(&mut self, line: u32) -> Res<Expr> {
        let mut fields = Vec::new();
        let mut rest = None;
        while !self.eat("}") {
            if self.eat("...") {
                rest = Some(Box::new(self.expr()?));
            } else {
                let line = self.line();
                let name = self.name()?;
                let value = if self.eat(":") {
                    self.expr()?
                } else {
                    at(line, ExprKind::Name(name.clone()))
                };
                fields.push((name, value));
            }
            if !self.eat(",") {
                self.need("}")?;
                break;
            }
        }
        Ok(at(line, ExprKind::Object { fields, rest }))
    }

    /// Arguments, by place or by name (`draw(box, radius: 4)`), or one bare
    /// comprehension (`sum(x.w for x of xs)`).
    pub(super) fn args(&mut self) -> Res<Vec<Arg>> {
        self.list(")", |p| {
            let named = matches!((p.tok(), p.tok_at(1)), (Tok::Ident(_), Tok::Punct(":")));
            let name = if named { Some(p.name()?) } else { None };
            if named {
                p.need(":")?;
            }
            let value = p.expr()?;
            let value = if p.is_word("for") { p.comprehension(value)? } else { value };
            Ok(Arg { name, value })
        })
    }

    /// Whether what comes is `x =>` or `(a, b) =>`.
    pub(super) fn is_arrow(&self) -> bool {
        match self.tok() {
            Tok::Ident(_) => matches!(self.tok_at(1), Tok::Punct("=>")),
            Tok::Punct("(") => {
                let mut depth = 0;
                for ahead in 0.. {
                    match self.tok_at(ahead) {
                        Tok::Punct("(" | "[" | "{") => depth += 1,
                        Tok::Punct(")" | "]" | "}") => depth -= 1,
                        Tok::Eof => return false,
                        _ => {}
                    }
                    if depth == 0 {
                        return matches!(self.tok_at(ahead + 1), Tok::Punct("=>"));
                    }
                }
                false
            }
            _ => false,
        }
    }

    pub(super) fn arrow(&mut self) -> Res<Expr> {
        let line = self.line();
        let params =
            if self.eat("(") { self.list(")", Self::taken)? } else { vec![self.pattern()?] };
        self.need("=>")?;
        Ok(at(line, ExprKind::Arrow(params, self.arrow_body()?)))
    }

    fn taken(&mut self) -> Res<Pattern> {
        let changes = self.is_word("mut") && matches!(self.tok_at(1), Tok::Ident(_));
        if !changes {
            return self.pattern();
        }
        self.bump();
        Ok(Pattern::Mut(self.name()?))
    }

    fn arrow_body(&mut self) -> Res<ArrowBody> {
        Ok(if self.is("{") {
            ArrowBody::Block(self.block()?)
        } else {
            let line = self.line();
            match self.expr_stmt()? {
                StmtKind::Expr(value) => ArrowBody::Expr(Box::new(value)),
                kind => ArrowBody::Block(vec![Stmt { kind, line }]),
            }
        })
    }

    fn match_expr(&mut self, line: u32) -> Res<Expr> {
        self.need("(")?;
        let of = Box::new(self.expr()?);
        self.need(")")?;
        self.need("{")?;
        let mut arms = Vec::new();
        while !self.eat("}") {
            let mut patterns = vec![self.match_pattern()?];
            while self.eat("|") {
                patterns.push(self.match_pattern()?);
            }
            let guard = if self.eat_word("if") { Some(self.expr()?) } else { None };
            self.need("=>")?;
            arms.push(Arm { patterns, guard, body: self.arrow_body()? });
            self.eat(",");
        }
        Ok(at(line, ExprKind::Match(of, arms)))
    }

    /// A literal or a range of them. `|` splits patterns here, so it is not
    /// read as an operator.
    fn pattern_value(&mut self) -> Res<Expr> {
        let from = self.level(SHIFT)?;
        let inclusive = self.is("..=");
        if !inclusive && !self.is("..") {
            return Ok(from);
        }
        self.bump();
        let to = self.level(SHIFT)?;
        Ok(at(from.line, ExprKind::Range(Box::new(from), Box::new(to), inclusive)))
    }

    fn match_pattern(&mut self) -> Res<MatchPattern> {
        let Tok::Ident(word) = self.tok().clone() else {
            return Ok(MatchPattern::Literal(self.pattern_value()?));
        };
        self.bump();
        Ok(match word.as_str() {
            "_" => MatchPattern::Any,
            "null" => MatchPattern::Null,
            "true" | "false" => {
                MatchPattern::Literal(at(self.line(), ExprKind::Bool(word == "true")))
            }
            _ if self.eat("{") => MatchPattern::Variant(word, self.list("}", Self::name)?),
            _ if word.starts_with(char::is_uppercase) => MatchPattern::Variant(word, Vec::new()),
            _ => MatchPattern::Name(word),
        })
    }
}

fn template(parts: Vec<Part>) -> Res<Vec<TemplatePart>> {
    let part = |part| {
        Ok(match part {
            Part::Text(text) => TemplatePart::Text(text),
            Part::Code(tokens) => TemplatePart::Code(only(tokens, Parser::expr)?),
        })
    };
    parts.into_iter().map(part).collect()
}

/// What tokens of their own say, all of them.
pub(super) fn only(tokens: Vec<Token>, read: fn(&mut Parser) -> Res<Expr>) -> Res<Expr> {
    let mut inner = Parser { tokens, at: 0 };
    let value = read(&mut inner)?;
    if inner.tok() != &Tok::Eof {
        return fail(inner.line(), format!("expected `}}`, found {}", inner.found()));
    }
    Ok(value)
}
