mod elements;
mod exprs;
mod items;
mod primary;
mod stmts;
mod types;

use crate::ast::Item;
use crate::diag::{Res, fail};
use crate::lexer::{Tok, Token, lex};

pub fn parse(source: &str) -> Res<Vec<Item>> {
    let mut parser = Parser { tokens: lex(source)?, at: 0 };
    let mut items = Vec::new();
    while parser.tok() != &Tok::Eof {
        items.push(parser.item()?);
    }
    Ok(items)
}

pub(crate) struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn tok(&self) -> &Tok {
        &self.tokens[self.at].tok
    }

    fn tok_at(&self, ahead: usize) -> &Tok {
        let last = self.tokens.len() - 1;
        &self.tokens[(self.at + ahead).min(last)].tok
    }

    fn line(&self) -> u32 {
        self.tokens[self.at].line
    }

    fn after_newline(&self) -> bool {
        self.tokens[self.at].after_newline
    }

    fn bump(&mut self) -> Tok {
        let tok = self.tok().clone();
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
        tok
    }

    fn is(&self, punct: &str) -> bool {
        matches!(self.tok(), Tok::Punct(p) if *p == punct)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.tok(), Tok::Ident(w) if w == word)
    }

    fn eat(&mut self, punct: &str) -> bool {
        let is = self.is(punct);
        if is {
            self.bump();
        }
        is
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let is = self.is_word(word);
        if is {
            self.bump();
        }
        is
    }

    fn need(&mut self, punct: &str) -> Res<()> {
        if self.eat(punct) {
            return Ok(());
        }
        fail(self.line(), format!("expected `{punct}`, found {}", self.found()))
    }

    fn need_word(&mut self, word: &str) -> Res<()> {
        if self.eat_word(word) {
            return Ok(());
        }
        fail(self.line(), format!("expected `{word}`, found {}", self.found()))
    }

    fn name(&mut self) -> Res<String> {
        match self.tok().clone() {
            Tok::Ident(name) => {
                self.bump();
                Ok(name)
            }
            _ => fail(self.line(), format!("expected a name, found {}", self.found())),
        }
    }

    fn found(&self) -> String {
        match self.tok() {
            Tok::Ident(w) | Tok::Int(w) | Tok::Float(w) => format!("`{w}`"),
            Tok::Str(s) => format!("'{s}'"),
            Tok::Punct(p) => format!("`{p}`"),
            Tok::Template(_) => "a template".into(),
            Tok::Tag(tag) => format!("`<{}>`", tag.name),
            Tok::Eof => "the end of the file".into(),
        }
    }

    /// Items between brackets, separated by commas, a trailing one allowed.
    fn list<T>(&mut self, close: &str, mut item: impl FnMut(&mut Self) -> Res<T>) -> Res<Vec<T>> {
        let mut items = Vec::new();
        while !self.close(close) {
            items.push(item(self)?);
            if !self.eat(",") {
                if !self.close(close) {
                    self.need(close)?;
                }
                break;
            }
        }
        Ok(items)
    }

    /// `Map<string, Box<T>>` closes twice with one `>>`.
    fn close(&mut self, close: &str) -> bool {
        if close == ">" && self.is(">>") {
            self.tokens[self.at].tok = Tok::Punct(">");
            return true;
        }
        self.eat(close)
    }

    /// A statement ends at `;`, a new line, an `else` or the end of its block.
    fn end_of_statement(&mut self) -> Res<()> {
        let ends = self.is("}") || self.is_word("else") || self.tok() == &Tok::Eof;
        if self.eat(";") || self.after_newline() || ends {
            return Ok(());
        }
        fail(self.line(), format!("expected the statement to end, found {}", self.found()))
    }
}
