//! JSX: what stands between tags is text, not tokens, so the lexer has to
//! know that it is in one.

use super::{Lexer, Part, Tag, Tok, Token, starts_word};
use crate::diag::{Res, fail, fail_with};

const ENTITIES: &[(&str, &str)] = &[
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&quot;", "\""),
    ("&apos;", "'"),
    ("&nbsp;", "\u{a0}"),
    ("&amp;", "&"),
];

impl Lexer<'_> {
    /// A `<` where a value goes. After a value it compares, or lists types.
    pub fn starts_tag(&self, before: Option<&Token>) -> bool {
        let wants_value = match before.map(|token| &token.tok) {
            None => true,
            Some(Tok::Ident(word)) => word == "return",
            Some(Tok::Punct(p)) => !matches!(*p, ")" | "]" | "}" | "!"),
            Some(_) => false,
        };
        let named = starts_word(self.peek(1)) || self.peek(1) == b'>';
        wants_value && self.peek(0) == b'<' && named
    }

    pub fn tag(&mut self) -> Res<Tok> {
        let first = self.line;
        self.at += 1;
        let name = self.word().to_string();
        let mut props = Vec::new();
        loop {
            self.skip_blank()?;
            match (self.peek(0), self.peek(1)) {
                (b'/', b'>') => {
                    self.at += 2;
                    return Ok(Tok::Tag(Box::new(Tag { name, props, inside: Vec::new() })));
                }
                (b'>', _) => {
                    self.at += 1;
                    let inside = self.inside(&name, first)?;
                    return Ok(Tok::Tag(Box::new(Tag { name, props, inside })));
                }
                (c, _) if starts_word(c) => props.push(self.prop()?),
                (0, _) => return fail(first, format!("this `<{name}` never closes")),
                (b'{', _) => {
                    return fail_with(
                        self.line,
                        "a tag takes its props by name",
                        "write each one: `gap={style.gap}`",
                    );
                }
                _ => {
                    let c = self.text[self.at..].chars().next().unwrap_or('?');
                    return fail(self.line, format!("`{c}` means nothing in a tag"));
                }
            }
        }
    }

    /// `gap={2}`, `color="#fff"`, or `fill`, which is `fill={true}`.
    fn prop(&mut self) -> Res<(String, Vec<Token>)> {
        let line = self.line;
        let name = self.word().to_string();
        let token = |tok| Token { tok, line, after_newline: false };
        if self.peek(0) != b'=' {
            return Ok((name, vec![token(Tok::Ident("true".into())), token(Tok::Eof)]));
        }
        self.at += 1;
        match self.peek(0) {
            b'{' => Ok((name, self.hole()?)),
            quote @ (b'"' | b'\'') => {
                let start = self.at + 1;
                let Some(size) = self.src[start..].iter().position(|c| *c == quote) else {
                    return fail(line, "this string never closes");
                };
                let text = &self.text[start..start + size];
                self.line += text.matches('\n').count() as u32;
                self.at = start + size + 1;
                Ok((name, vec![token(Tok::Str(plain(text))), token(Tok::Eof)]))
            }
            _ => fail_with(
                line,
                format!("`{name}=` is followed by a value"),
                format!("write `{name}={{…}}`, or `{name}=\"…\"`"),
            ),
        }
    }

    /// Text, `{…}` and other tags, up to `</name>`.
    fn inside(&mut self, name: &str, first: u32) -> Res<Vec<Part>> {
        let mut parts = Vec::new();
        let mut start = self.at;
        loop {
            let here = self.peek(0);
            if matches!(here, b'<' | b'{' | b'}') {
                parts.extend(spoken(&self.text[start..self.at]).map(Part::Text));
            }
            match here {
                0 if self.at >= self.src.len() => {
                    return fail(first, format!("this `<{name}>` never closes"));
                }
                b'{' => parts.push(Part::Code(self.hole()?)),
                b'}' => {
                    return fail_with(
                        self.line,
                        format!("`}}` comes before `</{name}>`"),
                        "close the tag first, or write `{'}'}` to show one",
                    );
                }
                b'<' if self.peek(1) == b'/' => {
                    let line = self.line;
                    self.at += 2;
                    let closes = self.word().to_string();
                    self.skip_blank()?;
                    if closes != name || self.peek(0) != b'>' {
                        return fail(line, format!("`</{closes}` where `</{name}>` should be"));
                    }
                    self.at += 1;
                    return Ok(parts);
                }
                b'<' if starts_word(self.peek(1)) || self.peek(1) == b'>' => {
                    let line = self.line;
                    let token = |tok| Token { tok, line, after_newline: false };
                    parts.push(Part::Code(vec![token(self.tag()?), token(Tok::Eof)]));
                }
                b'<' => {
                    return fail_with(
                        self.line,
                        "`<` opens a tag here",
                        "to show one, write `&lt;`",
                    );
                }
                c => {
                    self.line += u32::from(c == b'\n');
                    self.at += 1;
                    continue;
                }
            }
            start = self.at;
        }
    }
}

/// Text as JSX reads it: a line break and the blanks around it are how the
/// source is laid out, and count as one space between two lines with words.
fn spoken(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    let trimmed = lines.iter().enumerate().map(|(i, line)| {
        let line = if i > 0 { line.trim_start_matches([' ', '\t', '\r']) } else { line };
        if i < last { line.trim_end_matches([' ', '\t', '\r']) } else { line }
    });
    let text = trimmed.filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| plain(&text))
}

fn plain(text: &str) -> String {
    ENTITIES.iter().fold(text.to_string(), |text, (name, c)| text.replace(name, c))
}
