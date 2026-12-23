mod tags;

use crate::diag::{Res, fail};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Int(String),
    Float(String),
    Str(String),
    Template(Vec<Part>),
    Tag(Box<Tag>),
    Punct(&'static str),
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// What `${…}` holds.
    Code(Vec<Token>),
}

/// `<view gap={2}>…</view>`. Between `<>` and `</>` the name is empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub name: String,
    pub props: Vec<(String, Vec<Token>)>,
    pub inside: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
    pub after_newline: bool,
}

// Longest first: the lexer takes the first that matches.
const PUNCT: &[&str] = &[
    "...", "..=", "===", "!==", "<<=", ">>=", "**", "=>", "==", "!=", "<=", ">=", "&&", "||", "??",
    "?.", "..", "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<", ">>", "(", ")", "[", "]",
    "{", "}", ",", ";", ":", ".", "?", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^",
    "~",
];

pub fn lex(source: &str) -> Res<Vec<Token>> {
    let mut lexer = Lexer { src: source.as_bytes(), text: source, at: 0, line: 1 };
    let mut tokens = Vec::new();
    loop {
        let token = lexer.token(tokens.last())?;
        let done = token.tok == Tok::Eof;
        tokens.push(token);
        if done {
            return Ok(tokens);
        }
    }
}

struct Lexer<'a> {
    src: &'a [u8],
    text: &'a str,
    at: usize,
    line: u32,
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> u8 {
        self.src.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn skip_blank(&mut self) -> Res<bool> {
        let mut newline = false;
        loop {
            match self.peek(0) {
                b'\n' => {
                    newline = true;
                    self.line += 1;
                    self.at += 1;
                }
                b' ' | b'\t' | b'\r' => self.at += 1,
                b'/' if self.peek(1) == b'/' => {
                    while !matches!(self.peek(0), b'\n' | 0) {
                        self.at += 1;
                    }
                }
                b'/' if self.peek(1) == b'*' => {
                    let start = self.line;
                    while !(self.peek(0) == b'*' && self.peek(1) == b'/') {
                        match self.peek(0) {
                            0 => return fail(start, "this comment never closes"),
                            b'\n' => {
                                newline = true;
                                self.line += 1;
                            }
                            _ => {}
                        }
                        self.at += 1;
                    }
                    self.at += 2;
                }
                _ => return Ok(newline),
            }
        }
    }

    fn token(&mut self, before: Option<&Token>) -> Res<Token> {
        let after_newline = self.skip_blank()?;
        let line = self.line;
        let tok = if self.starts_tag(before) { self.tag()? } else { self.next()? };
        Ok(Token { tok, line, after_newline })
    }

    /// The tokens between a `{` and the `}` that closes it.
    fn hole(&mut self) -> Res<Vec<Token>> {
        let first = self.line;
        self.at += 1;
        let mut tokens = Vec::new();
        let mut depth = 0;
        loop {
            let mut token = self.token(tokens.last())?;
            match token.tok {
                Tok::Eof => return fail(first, "this `{` never closes"),
                Tok::Punct("{") => depth += 1,
                Tok::Punct("}") if depth == 0 => {
                    token.tok = Tok::Eof;
                    tokens.push(token);
                    return Ok(tokens);
                }
                Tok::Punct("}") => depth -= 1,
                _ => {}
            }
            tokens.push(token);
        }
    }

    fn word(&mut self) -> &str {
        let start = self.at;
        while self.peek(0).is_ascii_alphanumeric() || matches!(self.peek(0), b'_' | b'$') {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    fn next(&mut self) -> Res<Tok> {
        match self.peek(0) {
            0 if self.at >= self.src.len() => Ok(Tok::Eof),
            b'0'..=b'9' => Ok(self.number()),
            b'\'' | b'"' => self.string(),
            b'`' => self.template(),
            c if starts_word(c) => Ok(Tok::Ident(self.word().to_string())),
            _ => {
                let rest = &self.text.as_bytes()[self.at..];
                match PUNCT.iter().find(|p| rest.starts_with(p.as_bytes())) {
                    Some(punct) => {
                        self.at += punct.len();
                        Ok(Tok::Punct(punct))
                    }
                    None => {
                        let c = self.text[self.at..].chars().next().unwrap_or('?');
                        fail(self.line, format!("`{c}` means nothing here"))
                    }
                }
            }
        }
    }

    fn number(&mut self) -> Tok {
        let start = self.at;
        if self.peek(0) == b'0' && matches!(self.peek(1), b'x' | b'b' | b'o') {
            self.at += 2;
            while self.peek(0).is_ascii_hexdigit() || self.peek(0) == b'_' {
                self.at += 1;
            }
            return Tok::Int(self.text[start..self.at].to_string());
        }
        let mut float = false;
        loop {
            match self.peek(0) {
                b'0'..=b'9' | b'_' => self.at += 1,
                // `0..n` is a range, `1.5` is a number.
                b'.' if !float && self.peek(1).is_ascii_digit() => {
                    float = true;
                    self.at += 1;
                }
                b'e' if self.peek(1).is_ascii_digit() || self.peek(1) == b'-' => {
                    float = true;
                    self.at += 2;
                }
                _ => break,
            }
        }
        let text = self.text[start..self.at].to_string();
        if float { Tok::Float(text) } else { Tok::Int(text) }
    }

    fn string(&mut self) -> Res<Tok> {
        let quote = self.peek(0);
        self.at += 1;
        let start = self.at;
        while self.peek(0) != quote {
            match self.peek(0) {
                0 | b'\n' => return fail(self.line, "this string never closes"),
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
        let text = unescape(&self.text[start..self.at], self.line)?;
        self.at += 1;
        Ok(Tok::Str(text))
    }

    fn template(&mut self) -> Res<Tok> {
        let first = self.line;
        self.at += 1;
        let mut parts = Vec::new();
        let mut start = self.at;
        loop {
            match self.peek(0) {
                0 => return fail(first, "this template never closes"),
                b'`' => break,
                b'\\' => self.at += 2,
                b'$' if self.peek(1) == b'{' => {
                    parts.push(Part::Text(unescape(&self.text[start..self.at], self.line)?));
                    self.at += 1;
                    parts.push(Part::Code(self.hole()?));
                    start = self.at;
                }
                c => {
                    if c == b'\n' {
                        self.line += 1;
                    }
                    self.at += 1;
                }
            }
        }
        parts.push(Part::Text(unescape(&self.text[start..self.at], self.line)?));
        self.at += 1;
        Ok(Tok::Template(parts))
    }
}

fn starts_word(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn unescape(text: &str, line: u32) -> Res<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('0') => '\0',
            Some('u') => {
                let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(c) => c,
                    None => return fail(line, format!("`\\u{{{hex}}}` is not a character")),
                }
            }
            Some(c @ ('\\' | '\'' | '"' | '`' | '$')) => c,
            other => {
                return fail(line, format!("`\\{}` means nothing", other.unwrap_or(' ')));
            }
        });
    }
    Ok(out)
}
