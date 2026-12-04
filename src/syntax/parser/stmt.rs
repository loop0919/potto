//! 文の構文解析。いまは式だけの文を読む。

use super::Parser;
use crate::syntax::ast::*;
use crate::syntax::token::TokenKind;

impl Parser {
    pub(crate) fn parse_stmt(&mut self) -> Stmt {
        let start = self.span();
        let e = self.parse_expr();
        let kind = StmtKind::Expr(e);
        if !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof) {
            self.error_here("式のあとに読めないものがあります");
            self.skip_line();
        }
        let span = start.to(self.prev_span());
        Stmt {
            id: self.node_id(),
            span,
            kind,
        }
    }

    /// 次の行の頭まで読み飛ばす。
    fn skip_line(&mut self) {
        while !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof) {
            self.bump();
        }
    }
}
