use super::Parser;
use super::exprs::at;
use super::primary::only;
use crate::ast::{Element, Expr, ExprKind, Inside};
use crate::diag::Res;
use crate::lexer::{Part, Tag, Tok};

impl Parser {
    pub(super) fn element(tag: Tag, line: u32) -> Res<Expr> {
        let mut element = Element { name: tag.name, props: Vec::new(), inside: Vec::new() };
        for (name, tokens) in tag.props {
            element.props.push((name, only(tokens, Self::expr)?));
        }
        for part in tag.inside {
            element.inside.push(match part {
                Part::Text(text) => Inside::Text(text),
                // `{/* a comment */}`
                Part::Code(tokens) if tokens[0].tok == Tok::Eof => continue,
                Part::Code(tokens) => Inside::Code(only(tokens, Self::shown)?),
            });
        }
        Ok(at(line, ExprKind::Element(Box::new(element))))
    }

    /// `{<card/> for card of cards}` needs no brackets of its own.
    fn shown(&mut self) -> Res<Expr> {
        let value = self.expr()?;
        if self.is_word("for") { self.comprehension(value) } else { Ok(value) }
    }
}
