use super::Parser;
use crate::ast::{Cond, ExprKind, Pattern, Stmt, StmtKind};
use crate::diag::{Res, fail};
use crate::lexer::Tok;

const ASSIGN: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>="];

impl Parser {
    pub(super) fn block(&mut self) -> Res<Vec<Stmt>> {
        self.need("{")?;
        let mut body = Vec::new();
        while !self.eat("}") {
            if self.tok() == &Tok::Eof {
                return fail(self.line(), "expected `}`, found the end of the file");
            }
            body.push(self.stmt()?);
        }
        Ok(body)
    }

    /// A block, or one statement without braces: `if (done) return`.
    fn body(&mut self) -> Res<Vec<Stmt>> {
        if self.is("{") { self.block() } else { Ok(vec![self.stmt()?]) }
    }

    pub(super) fn pattern(&mut self) -> Res<Pattern> {
        if self.eat("[") {
            return Ok(Pattern::Tuple(self.list("]", Self::pattern)?));
        }
        if self.eat("{") {
            return Ok(Pattern::Object(self.list("}", |p| {
                let field = p.name()?;
                let name = if p.eat(":") { p.name()? } else { field.clone() };
                Ok((field, name))
            })?));
        }
        Ok(Pattern::Name(self.name()?))
    }

    fn cond(&mut self) -> Res<Cond> {
        self.need("(")?;
        let cond = if self.eat_word("const") {
            let pattern = self.pattern()?;
            self.need("=")?;
            Cond::Bind(pattern, self.expr()?)
        } else {
            Cond::Test(self.expr()?)
        };
        self.need(")")?;
        Ok(cond)
    }

    fn stmt(&mut self) -> Res<Stmt> {
        let line = self.line();
        let word = match self.tok() {
            Tok::Ident(word) => word.clone(),
            _ => String::new(),
        };
        let kind = match word.as_str() {
            "const" | "let" => {
                self.bump();
                let pattern = self.pattern()?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.need("=")?;
                let value = self.expr()?;
                StmtKind::Let { pattern, ty, value, mutable: word == "let" }
            }
            "if" => {
                self.bump();
                let cond = self.cond()?;
                let then = self.body()?;
                let other = if self.eat_word("else") { Some(self.body()?) } else { None };
                return Ok(Stmt { kind: StmtKind::If { cond, then, other }, line });
            }
            "while" => {
                self.bump();
                let cond = self.cond()?;
                return Ok(Stmt { kind: StmtKind::While { cond, body: self.body()? }, line });
            }
            "for" => {
                self.bump();
                return self.for_loop(line);
            }
            "return" => {
                self.bump();
                let bare = self.after_newline() || self.is("}") || self.is(";");
                StmtKind::Return(if bare { None } else { Some(self.expr()?) })
            }
            "throw" => {
                self.bump();
                StmtKind::Throw(self.expr()?)
            }
            "assert" => {
                self.bump();
                StmtKind::Assert(self.expr()?)
            }
            "break" => {
                self.bump();
                StmtKind::Break
            }
            "continue" => {
                self.bump();
                StmtKind::Continue
            }
            _ => self.expr_stmt()?,
        };
        self.end_of_statement()?;
        Ok(Stmt { kind, line })
    }

    pub(super) fn expr_stmt(&mut self) -> Res<StmtKind> {
        let target = self.expr()?;
        let op = match self.tok() {
            Tok::Punct(p) => ASSIGN.iter().find(|a| *a == p).copied(),
            _ => None,
        };
        let Some(op) = op else {
            return Ok(StmtKind::Expr(target));
        };
        let settable =
            matches!(target.kind, ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::Index(..));
        if !settable {
            return fail(target.line, "only a variable, a field or an element can be assigned");
        }
        self.bump();
        Ok(StmtKind::Assign { target, op, value: self.expr()? })
    }

    fn for_loop(&mut self, line: u32) -> Res<Stmt> {
        self.need("(")?;
        let mutable = self.eat_word("mut");
        if !mutable && !self.eat_word("const") {
            return fail(
                line,
                "a loop reads `for (const x of xs)`, or `for (mut x of xs)` to edit",
            );
        }
        let pattern = self.pattern()?;
        self.need_word("of")?;
        let over = self.expr()?;
        self.need(")")?;
        let body = self.body()?;
        Ok(Stmt { kind: StmtKind::For { pattern, mutable, over, body }, line })
    }
}
