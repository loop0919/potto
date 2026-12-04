//! 構文解析。式は expr.rs、文は stmt.rs。

mod expr;
mod stmt;

use crate::diag::Diagnostic;
use crate::msg;
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;
use crate::syntax::lexer::lex;
use crate::syntax::token::{Keyword, Op, Token, TokenKind};

/// 字句解析の診断も含めて返す。
pub fn parse(src: &SourceFile) -> (Module, Vec<Diagnostic>) {
    let (toks, mut diags) = lex(src);
    let mut p = Parser::new(toks);
    let module = p.parse_module();
    diags.append(&mut p.diags);
    (module, diags)
}

pub(crate) struct Parser {
    toks: Vec<Token>,
    pos: usize,
    diags: Vec<Diagnostic>,
    next_id: u32,
}

impl Parser {
    fn new(mut toks: Vec<Token>) -> Parser {
        if toks.last().map(|t| &t.kind) != Some(&TokenKind::Eof) {
            let end = toks.last().map_or(0, |t| t.span.end as usize);
            toks.push(Token {
                kind: TokenKind::Eof,
                span: Span::new(end, end),
            });
        }
        Parser {
            toks,
            pos: 0,
            diags: Vec::new(),
            next_id: 0,
        }
    }

    pub(crate) fn node_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    pub(crate) fn mk(&mut self, span: Span, kind: ExprKind) -> Expr {
        Expr {
            id: self.node_id(),
            span,
            kind,
        }
    }

    pub(crate) fn ident(&mut self, name: String, span: Span) -> Ident {
        Ident {
            id: self.node_id(),
            name,
            span,
        }
    }

    pub(crate) fn peek(&self) -> &TokenKind {
        &self.toks[self.pos].kind
    }

    pub(crate) fn peek_at(&self, n: usize) -> &TokenKind {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].kind
    }

    pub(crate) fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    /// 直前に読んだトークンの位置。
    pub(crate) fn prev_span(&self) -> Span {
        self.toks[self.pos.saturating_sub(1)].span
    }

    pub(crate) fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    pub(crate) fn at_op(&self, op: Op) -> bool {
        self.peek() == &TokenKind::Op(op)
    }

    pub(crate) fn at_kw(&self, kw: Keyword) -> bool {
        self.peek() == &TokenKind::Kw(kw)
    }

    pub(crate) fn eat_op(&mut self, op: Op) -> bool {
        let hit = self.at_op(op);
        if hit {
            self.bump();
        }
        hit
    }

    pub(crate) fn eat_kw(&mut self, kw: Keyword) -> bool {
        let hit = self.at_kw(kw);
        if hit {
            self.bump();
        }
        hit
    }

    pub(crate) fn error_here(&mut self, detail: &str) {
        let span = self.span();
        self.diags
            .push(Diagnostic::error(msg::syntax(detail), span));
    }

    pub(crate) fn expect_op(&mut self, op: Op) -> bool {
        if self.eat_op(op) {
            return true;
        }
        self.error_here(&format!("`{}` がありません", op.as_str()));
        false
    }

    pub(crate) fn expect_kw(&mut self, kw: Keyword) -> bool {
        if self.eat_kw(kw) {
            return true;
        }
        self.error_here(&format!("`{}` がありません", kw.as_str()));
        false
    }

    fn parse_module(&mut self) -> Module {
        let mut body = Vec::new();
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Newline => {
                    self.bump();
                }
                _ => body.push(self.parse_stmt()),
            }
        }
        Module { body }
    }
}
