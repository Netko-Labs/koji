use super::Parser;
use crate::ast::{Expr, ExprKind};
use crate::diag::{Res, fail};
use crate::lexer::Tok;

const COMPARE: &[&str] = &["<", "<=", ">", ">=", "==", "!=", "===", "!=="];

/// Tighter binds later. Unlike JS, `a & b == c` compares last.
const LEVELS: &[&[&str]] =
    &[&["|"], &["^"], &["&"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"], &["**"]];

/// The first level in `LEVELS` that binds tighter than `|`, `^` and `&`.
pub(super) const SHIFT: usize = 3;

impl Parser {
    pub(super) fn expr(&mut self) -> Res<Expr> {
        if self.is_arrow() {
            return self.arrow();
        }
        let cond = self.coalesce()?;
        if !self.eat("?") {
            return Ok(cond);
        }
        let then = self.expr()?;
        self.need(":")?;
        let other = self.expr()?;
        let line = cond.line;
        Ok(at(line, ExprKind::Ternary(Box::new(cond), Box::new(then), Box::new(other))))
    }

    fn coalesce(&mut self) -> Res<Expr> {
        let mut left = self.logic("||")?;
        while self.eat("??") {
            left = binary("??", left, self.logic("||")?);
        }
        Ok(left)
    }

    fn logic(&mut self, op: &'static str) -> Res<Expr> {
        let next = |p: &mut Self| if op == "||" { p.logic("&&") } else { p.compare() };
        let mut left = next(self)?;
        while self.eat(op) {
            left = binary(op, left, next(self)?);
        }
        Ok(left)
    }

    fn compare(&mut self) -> Res<Expr> {
        let first = self.range()?;
        if self.is_word("in") {
            self.bump();
            let line = first.line;
            return Ok(at(line, ExprKind::In(Box::new(first), Box::new(self.range()?))));
        }
        let mut rest = Vec::new();
        while let Tok::Punct(p) = self.tok()
            && let Some(op) = COMPARE.iter().find(|c| *c == p)
        {
            self.bump();
            // One kind of equality: `===` is `==` with an accent.
            let op = match *op {
                "===" => "==",
                "!==" => "!=",
                op => op,
            };
            rest.push((op, self.range()?));
        }
        let line = first.line;
        Ok(match rest.len() {
            0 => first,
            1 => {
                let (op, right) = rest.remove(0);
                binary(op, first, right)
            }
            _ => at(line, ExprKind::Chain(Box::new(first), rest)),
        })
    }

    fn range(&mut self) -> Res<Expr> {
        let from = self.level(0)?;
        let inclusive = self.is("..=");
        if !inclusive && !self.is("..") {
            return Ok(from);
        }
        self.bump();
        let to = self.level(0)?;
        let line = from.line;
        Ok(at(line, ExprKind::Range(Box::new(from), Box::new(to), inclusive)))
    }

    pub(super) fn level(&mut self, depth: usize) -> Res<Expr> {
        let Some(ops) = LEVELS.get(depth) else {
            return self.unary();
        };
        let mut left = self.level(depth + 1)?;
        while let Tok::Punct(p) = self.tok()
            && let Some(op) = ops.iter().find(|o| *o == p)
        {
            // A line that starts with `-` is a new statement, not a subtraction.
            if *op == "-" && self.after_newline() {
                break;
            }
            self.bump();
            left = binary(op, left, self.level(depth + 1)?);
        }
        Ok(left)
    }

    fn unary(&mut self) -> Res<Expr> {
        let line = self.line();
        if self.eat("!") {
            return Ok(at(line, ExprKind::Not(Box::new(self.unary()?))));
        }
        if self.eat("-") {
            return Ok(at(line, ExprKind::Neg(Box::new(self.unary()?))));
        }
        let prefix: Option<fn(Box<Expr>) -> ExprKind> = match self.tok() {
            Tok::Ident(w) if w == "mut" => Some(ExprKind::Mut),
            Tok::Ident(w) if w == "move" => Some(ExprKind::Move),
            Tok::Ident(w) if w == "try" => Some(ExprKind::Try),
            _ => None,
        };
        if let Some(prefix) = prefix {
            self.bump();
            return Ok(at(line, prefix(Box::new(self.unary()?))));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Res<Expr> {
        let mut expr = self.primary()?;
        loop {
            let line = expr.line;
            let same_line = !self.after_newline();
            if self.eat(".") {
                expr = at(line, ExprKind::Field(Box::new(expr), self.name()?));
            } else if self.eat("?.") {
                expr = at(line, ExprKind::OptField(Box::new(expr), self.name()?));
            } else if same_line && self.eat("(") {
                expr = at(line, ExprKind::Call(Box::new(expr), self.args()?));
            } else if same_line && self.eat("[") {
                expr = self.index(expr)?;
            } else if same_line && self.is("!") && !matches!(self.tok_at(1), Tok::Punct("=")) {
                self.bump();
                expr = at(line, ExprKind::Unwrap(Box::new(expr)));
            } else {
                return Ok(expr);
            }
        }
    }

    /// `xs[i]`, or a Python slice: `xs[1:]`, `xs[:-1]`, `xs[a:b]`.
    fn index(&mut self, of: Expr) -> Res<Expr> {
        let line = of.line;
        let from = if self.is(":") { None } else { Some(Box::new(self.expr()?)) };
        if self.eat(":") {
            let to = if self.is("]") { None } else { Some(Box::new(self.expr()?)) };
            self.need("]")?;
            return Ok(at(line, ExprKind::Slice(Box::new(of), from, to)));
        }
        self.need("]")?;
        match from {
            Some(index) => Ok(at(line, ExprKind::Index(Box::new(of), index))),
            None => fail(line, "expected an index"),
        }
    }
}

pub(super) fn at(line: u32, kind: ExprKind) -> Expr {
    Expr { kind, line }
}

fn binary(op: &'static str, left: Expr, right: Expr) -> Expr {
    at(left.line, ExprKind::Binary(op, Box::new(left), Box::new(right)))
}
