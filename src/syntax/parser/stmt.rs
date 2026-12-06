//! 文の構文解析。複合文はブロックを持ち、単純な文は `;` で並べられる。

use super::Parser;
use crate::diag::Diagnostic;
use crate::msg;
use crate::source::Span;
use crate::syntax::ast::*;
use crate::syntax::token::{Keyword, Op, TokenKind};

impl Parser {
    /// 文を、ブロックの終わり（Dedent）か入力の終わりまで読む。
    /// `top` はモジュールの直下のとき。そこでは余った Dedent を読み捨てる。
    pub(crate) fn parse_body_stmts(&mut self, out: &mut Vec<Stmt>, top: bool) {
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Dedent if !top => break,
                TokenKind::Dedent | TokenKind::Newline => {
                    self.bump();
                }
                TokenKind::Indent => {
                    self.error_here(&msg::detail_unexpected_indent());
                    self.bump();
                    self.parse_body_stmts(out, false);
                    if self.at_dedent() {
                        self.bump();
                    }
                }
                _ => self.parse_statement(out),
            }
        }
    }

    fn at_dedent(&self) -> bool {
        self.peek() == &TokenKind::Dedent
    }

    /// 1つの文（単純な文なら `;` でつないだ1行ぶん）を読む。
    fn parse_statement(&mut self, out: &mut Vec<Stmt>) {
        let start = self.span();
        match self.peek().clone() {
            TokenKind::Kw(Keyword::If) => out.push(self.parse_if()),
            TokenKind::Kw(Keyword::While) => out.push(self.parse_while()),
            TokenKind::Kw(Keyword::For) => out.push(self.parse_for()),
            TokenKind::Kw(Keyword::Def) => out.push(self.parse_def(start, Vec::new())),
            TokenKind::Op(Op::At) => out.push(self.parse_decorated()),
            TokenKind::Kw(Keyword::Class) => out.push(self.parse_class(start, Vec::new())),
            TokenKind::Kw(Keyword::Try) => {
                let s = self.skip_stmt(msg::not_allowed("try"));
                // try の後ろの except・else・finally もまとめて読み飛ばす。
                while matches!(
                    self.peek(),
                    TokenKind::Kw(Keyword::Except | Keyword::Else | Keyword::Finally)
                ) {
                    self.bump();
                    self.skip_stmt_rest();
                }
                out.push(s);
            }
            TokenKind::Kw(Keyword::With) => out.push(self.skip_stmt(msg::not_allowed("with"))),
            TokenKind::Kw(Keyword::Async) => out.push(self.skip_stmt(msg::not_allowed("async"))),
            TokenKind::Name(n)
                if n == "input"
                    && self.peek_at(1) == &TokenKind::Op(Op::Colon)
                    && self.peek_at(2) == &TokenKind::Newline =>
            {
                out.push(self.parse_input_block());
            }
            TokenKind::Name(n) if n == "input" && self.at_input_line() => {
                out.push(self.parse_input_line());
            }
            _ => self.parse_simple_line(out),
        }
    }

    fn mk_stmt(&mut self, start: Span, kind: StmtKind) -> Stmt {
        let span = start.to(self.prev_span());
        Stmt {
            id: self.node_id(),
            span,
            kind,
        }
    }

    fn error_stmt(&mut self, start: Span) -> Stmt {
        self.mk_stmt(start, StmtKind::Error)
    }

    pub(super) fn diag_at(&mut self, message: String, span: Span) {
        self.syntax_errors += 1;
        self.diags.push(Diagnostic::error(message, span));
    }

    /// 次の NEWLINE の手前まで読み飛ばす。
    fn skip_line(&mut self) {
        while !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof) {
            self.bump();
        }
    }

    /// 行の残りを読み飛ばし、行末の NEWLINE と、続くインデントのブロックも読み飛ばす。
    fn skip_stmt_rest(&mut self) {
        self.skip_line();
        if self.peek() == &TokenKind::Newline {
            self.bump();
        }
        if self.peek() == &TokenKind::Indent {
            let mut depth = 0usize;
            loop {
                match self.peek() {
                    TokenKind::Indent => depth += 1,
                    TokenKind::Dedent => depth -= 1,
                    TokenKind::Eof => break,
                    _ => {}
                }
                self.bump();
                if depth == 0 {
                    break;
                }
            }
        }
    }

    /// 先頭のキーワードに診断を出して、その文とブロックを読み飛ばす。
    fn skip_stmt(&mut self, message: String) -> Stmt {
        let start = self.span();
        self.diag_at(message, start);
        self.bump();
        self.skip_stmt_rest();
        self.error_stmt(start)
    }

    /// ヘッダが読めなかった複合文を、ブロックごと読み飛ばして Error にする。
    fn recover_compound(&mut self, start: Span) -> Stmt {
        self.skip_stmt_rest();
        self.error_stmt(start)
    }

    /// if・while・for のヘッダが読めなかったとき。続く elif・else も読み飛ばす。
    fn recover_with_clauses(&mut self, start: Span, elif: bool) -> Stmt {
        self.skip_stmt_rest();
        while self.at_kw(Keyword::Else) || (elif && self.at_kw(Keyword::Elif)) {
            self.bump();
            self.skip_stmt_rest();
        }
        self.error_stmt(start)
    }

    fn at_stmt_end(&self) -> bool {
        matches!(
            self.peek(),
            TokenKind::Newline | TokenKind::Eof | TokenKind::Op(Op::Semicolon)
        )
    }

    fn at_compound_start(&self) -> bool {
        matches!(
            self.peek(),
            TokenKind::Kw(
                Keyword::If
                    | Keyword::While
                    | Keyword::For
                    | Keyword::Def
                    | Keyword::Class
                    | Keyword::Try
                    | Keyword::With
                    | Keyword::Async
            ) | TokenKind::Op(Op::At)
        )
    }

    fn take_name(&mut self) -> Option<Ident> {
        if let TokenKind::Name(_) = self.peek() {
            let t = self.bump();
            let TokenKind::Name(n) = t.kind else {
                unreachable!("名前の確認のあとで呼ぶ")
            };
            Some(self.ident(n, t.span))
        } else {
            self.error_here(&msg::detail_no_name());
            None
        }
    }

    /// `:` のあとのブロック。改行ならインデントされたブロック、同じ行なら単純な文。
    fn parse_suite(&mut self) -> Block {
        let start = self.span();
        let mut stmts = Vec::new();
        if self.peek() == &TokenKind::Newline {
            let nl = self.bump().span;
            if self.peek() == &TokenKind::Indent {
                self.bump();
                self.parse_body_stmts(&mut stmts, false);
                if self.at_dedent() {
                    self.bump();
                }
            } else {
                self.diag_at(msg::expected_block(), nl);
            }
        } else if self.peek() == &TokenKind::Eof {
            self.diag_at(msg::expected_block(), start);
        } else if self.at_compound_start() {
            self.error_here(&msg::detail_compound_in_line());
            self.skip_stmt_rest();
            let s = self.error_stmt(start);
            stmts.push(s);
        } else {
            self.parse_simple_line(&mut stmts);
        }
        Block {
            stmts,
            span: start.to(self.prev_span()),
        }
    }

    fn parse_if(&mut self) -> Stmt {
        let start = self.span();
        let mut branches = Vec::new();
        loop {
            self.bump(); // if か elif
            let n = self.syntax_errors;
            let cond = self.parse_expr();
            self.expect_op(Op::Colon);
            if self.syntax_errors > n {
                return self.recover_with_clauses(start, true);
            }
            let body = self.parse_suite();
            branches.push((cond, body));
            if !self.at_kw(Keyword::Elif) {
                break;
            }
        }
        let mut orelse = None;
        if self.at_kw(Keyword::Else) {
            self.bump();
            let n = self.syntax_errors;
            self.expect_op(Op::Colon);
            if self.syntax_errors > n {
                return self.recover_with_clauses(start, true);
            }
            orelse = Some(self.parse_suite());
        }
        self.mk_stmt(start, StmtKind::If { branches, orelse })
    }

    /// 使えない `else` を診断して、ブロックごと読み飛ばす。
    fn skip_loop_else(&mut self, what: &str) {
        if self.at_kw(Keyword::Else) {
            let span = self.span();
            self.diag_at(msg::not_allowed(what), span);
            self.bump();
            self.skip_stmt_rest();
        }
    }

    fn parse_while(&mut self) -> Stmt {
        let start = self.span();
        self.bump();
        let n = self.syntax_errors;
        let cond = self.parse_expr();
        self.expect_op(Op::Colon);
        if self.syntax_errors > n {
            return self.recover_with_clauses(start, false);
        }
        let body = self.parse_suite();
        // else は診断して読み飛ばし、ループそのものは残す。
        self.skip_loop_else("while の else");
        self.mk_stmt(start, StmtKind::While { cond, body })
    }

    fn parse_for(&mut self) -> Stmt {
        let start = self.span();
        self.bump();
        let n = self.syntax_errors;
        let target = self.parse_target_list();
        self.check_target(&target, true);
        self.expect_kw(Keyword::In);
        let iter = self.parse_exprlist();
        self.expect_op(Op::Colon);
        if self.syntax_errors > n {
            return self.recover_with_clauses(start, false);
        }
        let body = self.parse_suite();
        self.skip_loop_else("for の else");
        self.mk_stmt(start, StmtKind::For { target, iter, body })
    }

    fn parse_decorated(&mut self) -> Stmt {
        let start = self.span();
        let mut decorators = Vec::new();
        while self.eat_op(Op::At) {
            decorators.push(self.parse_expr());
            if self.peek() == &TokenKind::Newline {
                self.bump();
            } else {
                self.error_here(&msg::detail_trailing());
                self.skip_line();
                self.bump();
            }
        }
        if self.at_kw(Keyword::Class) {
            return self.parse_class(start, decorators);
        }
        if !self.at_kw(Keyword::Def) {
            self.error_here(&msg::detail_no_decorated_def());
            return self.error_stmt(start);
        }
        self.parse_def(start, decorators)
    }

    fn parse_class(&mut self, start: Span, decorators: Vec<Expr>) -> Stmt {
        let kw = self.bump().span; // class
        let n = self.syntax_errors;
        let Some(name) = self.take_name() else {
            return self.recover_compound(start);
        };
        if self.at_op(Op::LBracket) {
            self.diag_at(msg::unsupported("型引数のある class"), kw);
            return self.recover_compound(start);
        }
        let mut bases = None;
        if self.eat_op(Op::LParen) {
            let args = self.parse_args();
            self.expect_op(Op::RParen);
            let mut exprs = Vec::new();
            let mut unsupported = false;
            for a in args {
                match a {
                    Arg::Positional(e) => exprs.push(e),
                    _ => unsupported = true,
                }
            }
            if unsupported {
                self.diag_at(msg::unsupported("継承"), kw);
            }
            bases = Some(exprs);
        }
        self.expect_op(Op::Colon);
        if self.syntax_errors > n {
            return self.recover_compound(start);
        }
        let body = self.parse_suite();
        let class = ClassDef {
            name,
            bases,
            decorators,
            body,
        };
        self.mk_stmt(start, StmtKind::Class(class))
    }

    fn parse_def(&mut self, start: Span, decorators: Vec<Expr>) -> Stmt {
        self.bump(); // def
        let n = self.syntax_errors;
        let Some(name) = self.take_name() else {
            return self.recover_compound(start);
        };
        let mut params = Vec::new();
        if self.expect_op(Op::LParen) {
            while !self.at_op(Op::RParen)
                && !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof)
            {
                let Some(pname) = self.take_param_name() else {
                    break;
                };
                let ann = self.eat_op(Op::Colon).then(|| self.parse_type());
                let default = self.eat_op(Op::Assign).then(|| self.parse_expr());
                params.push(Param {
                    name: pname,
                    ann,
                    default,
                });
                if !self.eat_op(Op::Comma) {
                    break;
                }
            }
            self.expect_op(Op::RParen);
        }
        let ret = self.eat_op(Op::Arrow).then(|| self.parse_type());
        self.expect_op(Op::Colon);
        if self.syntax_errors > n {
            return self.recover_compound(start);
        }
        let body = self.parse_suite();
        let def = FuncDef {
            name,
            params,
            ret,
            body,
            decorators,
        };
        self.mk_stmt(start, StmtKind::Def(def))
    }

    fn take_param_name(&mut self) -> Option<Ident> {
        if let TokenKind::Name(_) = self.peek() {
            return self.take_name();
        }
        self.error_here(&msg::detail_bad_param());
        None
    }

    /// 型注釈。`int`・`list[int]`・`tuple[int, str]` の形。
    fn parse_type(&mut self) -> TypeExpr {
        // `tuple[int, ...]` の `...`。名前 "..." として持つ。
        if self.at_op(Op::Dot)
            && matches!(self.peek_at(1), TokenKind::Op(Op::Dot))
            && matches!(self.peek_at(2), TokenKind::Op(Op::Dot))
        {
            let start = self.span();
            self.bump();
            self.bump();
            let end = self.bump().span;
            let span = Span::new(start.start as usize, end.end as usize);
            return TypeExpr::Name(self.ident("...".to_string(), span));
        }
        let t = match self.peek().clone() {
            TokenKind::Name(n) => self.bump_type_name(n),
            TokenKind::Kw(Keyword::None) => self.bump_type_name("None".to_string()),
            _ => {
                let span = self.span();
                self.error_here(&msg::detail_no_type());
                return TypeExpr::Error(Span::new(span.start as usize, span.start as usize));
            }
        };
        if !self.eat_op(Op::LBracket) {
            return TypeExpr::Name(t);
        }
        let mut args = Vec::new();
        loop {
            args.push(self.parse_type());
            if !self.eat_op(Op::Comma) || self.at_op(Op::RBracket) {
                break;
            }
        }
        self.expect_op(Op::RBracket);
        TypeExpr::Generic(t, args)
    }

    fn bump_type_name(&mut self, name: String) -> Ident {
        let span = self.bump().span;
        self.ident(name, span)
    }

    /// 単純な文を `;` でつないだ1行。行末の NEWLINE まで読む。
    fn parse_simple_line(&mut self, out: &mut Vec<Stmt>) {
        loop {
            let start = self.span();
            let n = self.syntax_errors;
            let kind = self.parse_simple();
            let mut ok = self.syntax_errors == n;
            if ok && !self.at_stmt_end() {
                self.error_here(&msg::detail_trailing());
                ok = false;
            }
            if !ok {
                self.skip_line();
                // 式だけの文は、読めた形のまま残す（式の中に Error が入っている）。
                let s = if matches!(kind, StmtKind::Expr(_)) {
                    self.mk_stmt(start, kind)
                } else {
                    self.error_stmt(start)
                };
                out.push(s);
                break;
            }
            let s = self.mk_stmt(start, kind);
            out.push(s);
            if !self.eat_op(Op::Semicolon) || self.at_stmt_end() {
                break;
            }
        }
        if self.peek() == &TokenKind::Newline {
            self.bump();
        }
    }

    fn parse_simple(&mut self) -> StmtKind {
        match self.peek().clone() {
            TokenKind::Kw(Keyword::Pass) => {
                self.bump();
                StmtKind::Pass
            }
            TokenKind::Kw(Keyword::Break) => {
                self.bump();
                StmtKind::Break
            }
            TokenKind::Kw(Keyword::Continue) => {
                self.bump();
                StmtKind::Continue
            }
            TokenKind::Kw(Keyword::Return) => {
                self.bump();
                let value = (!self.at_stmt_end()).then(|| self.parse_exprlist());
                StmtKind::Return(value)
            }
            TokenKind::Kw(Keyword::Global) => {
                self.bump();
                StmtKind::Global(self.parse_name_list())
            }
            TokenKind::Kw(Keyword::Nonlocal) => {
                self.bump();
                StmtKind::Nonlocal(self.parse_name_list())
            }
            TokenKind::Kw(Keyword::Import) => self.parse_import(),
            TokenKind::Kw(Keyword::From) => self.parse_from_import(),
            TokenKind::Kw(Keyword::Assert) => {
                self.bump();
                let test = self.parse_expr();
                let msg = self.eat_op(Op::Comma).then(|| self.parse_expr());
                StmtKind::Assert { test, msg }
            }
            TokenKind::Kw(Keyword::Del) => {
                self.bump();
                let mut targets = vec![self.parse_expr()];
                while self.eat_op(Op::Comma) && !self.at_end_of_line() {
                    targets.push(self.parse_expr());
                }
                StmtKind::Del(targets)
            }
            TokenKind::Kw(Keyword::Raise) => self.skip_simple(msg::not_allowed("raise")),
            TokenKind::Kw(Keyword::Yield) => self.skip_simple(msg::not_allowed("yield")),
            TokenKind::Kw(Keyword::Await) => self.skip_simple(msg::not_allowed("await")),
            _ => self.parse_expr_stmt(),
        }
    }

    /// 単純な文に診断を出して、行の残りを読み飛ばす。
    fn skip_simple(&mut self, message: String) -> StmtKind {
        let span = self.span();
        self.diag_at(message, span);
        self.skip_line();
        StmtKind::Error
    }

    fn parse_name_list(&mut self) -> Vec<Ident> {
        let mut names = Vec::new();
        while let Some(n) = self.take_name() {
            names.push(n);
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        names
    }

    /// `a.b.c` を1つの名前として読む。
    fn parse_dotted(&mut self) -> Option<Ident> {
        let first = self.take_name()?;
        let mut name = first.name.clone();
        let mut span = first.span;
        while self.at_op(Op::Dot) && matches!(self.peek_at(1), TokenKind::Name(_)) {
            self.bump();
            let part = self.take_name()?;
            name.push('.');
            name.push_str(&part.name);
            span = span.to(part.span);
        }
        Some(self.ident(name, span))
    }

    fn parse_import(&mut self) -> StmtKind {
        self.bump();
        let mut modules = Vec::new();
        while let Some(m) = self.parse_dotted() {
            modules.push(m);
            if self.eat_kw(Keyword::As) {
                self.take_name();
            }
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        StmtKind::Import { modules }
    }

    fn parse_from_import(&mut self) -> StmtKind {
        self.bump();
        let module = self.parse_dotted();
        self.expect_kw(Keyword::Import);
        let paren = self.eat_op(Op::LParen);
        loop {
            if self.take_name().is_none() {
                break;
            }
            if self.eat_kw(Keyword::As) {
                self.take_name();
            }
            if !self.eat_op(Op::Comma) || (paren && self.at_op(Op::RParen)) {
                break;
            }
        }
        if paren {
            self.expect_op(Op::RParen);
        }
        StmtKind::Import {
            modules: module.into_iter().collect(),
        }
    }

    /// 式、代入、型注釈つきの代入、累算代入のどれか。
    fn parse_expr_stmt(&mut self) -> StmtKind {
        let first = self.parse_exprlist();
        if self.at_op(Op::Assign) {
            let mut targets = Vec::new();
            let mut cur = first;
            while self.eat_op(Op::Assign) {
                targets.push(cur);
                cur = self.parse_exprlist();
            }
            for t in &targets {
                self.check_target(t, true);
            }
            return StmtKind::Assign {
                targets,
                value: cur,
            };
        }
        if let Some(op) = self.aug_op() {
            self.bump();
            self.check_target(&first, false);
            let value = self.parse_exprlist();
            return StmtKind::AugAssign {
                target: first,
                op,
                value,
            };
        }
        if self.eat_op(Op::Colon) {
            self.check_target(&first, false);
            let ann = self.parse_type();
            let value = self.eat_op(Op::Assign).then(|| self.parse_exprlist());
            return StmtKind::AnnAssign {
                target: first,
                ann,
                value,
            };
        }
        StmtKind::Expr(first)
    }

    fn aug_op(&self) -> Option<BinOp> {
        let TokenKind::Op(op) = self.peek() else {
            return None;
        };
        Some(match op {
            Op::PlusAssign => BinOp::Add,
            Op::MinusAssign => BinOp::Sub,
            Op::StarAssign => BinOp::Mul,
            Op::SlashAssign => BinOp::Div,
            Op::DoubleSlashAssign => BinOp::FloorDiv,
            Op::PercentAssign => BinOp::Mod,
            Op::DoubleStarAssign => BinOp::Pow,
            Op::LShiftAssign => BinOp::LShift,
            Op::RShiftAssign => BinOp::RShift,
            Op::AmpAssign => BinOp::BitAnd,
            Op::PipeAssign => BinOp::BitOr,
            Op::CaretAssign => BinOp::BitXor,
            _ => return None,
        })
    }

    /// `,` で並べた式。2つ以上、または末尾に `,` があればタプルにする。
    fn parse_exprlist(&mut self) -> Expr {
        let first = self.parse_item();
        if !self.at_op(Op::Comma) {
            return first;
        }
        let start = first.span;
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.at_list_end() {
                break;
            }
            items.push(self.parse_item());
        }
        let span = start.to(self.prev_span());
        self.mk(span, ExprKind::Tuple(items))
    }

    fn at_list_end(&self) -> bool {
        self.at_stmt_end()
            || self.at_kw(Keyword::In)
            || self.at_op(Op::Assign)
            || self.at_op(Op::Colon)
            || self.aug_op().is_some()
    }

    /// 代入先に書けるのは、名前・タプル・リスト・添字・属性。`seq` が偽ならタプルとリストも不可。
    fn check_target(&mut self, e: &Expr, seq: bool) {
        match &e.kind {
            ExprKind::Name(_)
            | ExprKind::Attribute(..)
            | ExprKind::Subscript(..)
            | ExprKind::Error => {}
            ExprKind::Tuple(xs) | ExprKind::List(xs) if seq => {
                for x in xs {
                    self.check_target(x, true);
                }
            }
            ExprKind::Starred(_) if seq => {
                self.diag_at(msg::unsupported("* による展開"), e.span);
            }
            _ => self.diag_at(msg::syntax(&msg::detail_bad_target()), e.span),
        }
    }

    fn parse_input_block(&mut self) -> Stmt {
        let start = self.span();
        self.bump(); // input
        self.bump(); // :
        let nl = self.bump().span;
        let mut decls = Vec::new();
        if self.peek() == &TokenKind::Indent {
            self.bump();
            let mut extra = 0usize;
            loop {
                match self.peek() {
                    TokenKind::Eof => break,
                    TokenKind::Newline => {
                        self.bump();
                    }
                    TokenKind::Indent => {
                        self.error_here(&msg::detail_unexpected_indent());
                        self.bump();
                        extra += 1;
                    }
                    TokenKind::Dedent => {
                        self.bump();
                        if extra == 0 {
                            break;
                        }
                        extra -= 1;
                    }
                    _ => decls.extend(self.parse_input_decl()),
                }
            }
        } else {
            self.diag_at(msg::expected_block(), nl);
        }
        self.mk_stmt(start, StmtKind::Input(decls))
    }

    /// `input:` の後が `名前, 名前:` で始まるか。`input: int = 3`（`input` という
    /// 変数への注釈つき代入）は、名前の後が `:` ではないので当たらない。
    fn at_input_line(&self) -> bool {
        if self.peek_at(1) != &TokenKind::Op(Op::Colon) {
            return false;
        }
        let mut i = 2;
        loop {
            let TokenKind::Name(_) = self.peek_at(i) else {
                return false;
            };
            match self.peek_at(i + 1) {
                TokenKind::Op(Op::Comma) => i += 2,
                TokenKind::Op(Op::Colon) => return true,
                _ => return false,
            }
        }
    }

    /// `input: s: str` のように、1つの宣言を同じ行に書いた形。
    fn parse_input_line(&mut self) -> Stmt {
        let start = self.span();
        self.bump(); // input
        self.bump(); // :
        let decls: Vec<InputDecl> = self.parse_input_decl().into_iter().collect();
        let stmt = self.mk_stmt(start, StmtKind::Input(decls));
        if self.peek() == &TokenKind::Newline {
            self.bump();
        }
        stmt
    }

    /// `名前, 名前: 型` の1行。
    fn parse_input_decl(&mut self) -> Option<InputDecl> {
        let start = self.span();
        let mut names = Vec::new();
        loop {
            let TokenKind::Name(_) = self.peek() else {
                self.error_here(&msg::detail_bad_input_line());
                self.skip_line();
                return None;
            };
            names.extend(self.take_name());
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        if !self.expect_op(Op::Colon) {
            self.skip_line();
            return None;
        }
        let ty = self.parse_input_type();
        if !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof) {
            self.error_here(&msg::detail_trailing());
            self.skip_line();
        }
        let span = start.to(self.prev_span());
        Some(InputDecl { names, ty, span })
    }

    /// `list[int]` の `[...]` を、行の終わりを越えずに読み飛ばす。中が input: で使える
    /// 型の名前1つだけなら、その名前を返す（ヒントの例に使う）。
    fn skip_type_args(&mut self) -> Option<&'static str> {
        if !self.at_op(Op::LBracket) {
            return None;
        }
        let mut depth = 0;
        let mut names = Vec::new();
        loop {
            match self.peek().clone() {
                TokenKind::Op(Op::LBracket) => depth += 1,
                TokenKind::Op(Op::RBracket) => {
                    depth -= 1;
                    if depth == 0 {
                        self.bump();
                        break;
                    }
                }
                TokenKind::Name(n) => names.push(n),
                TokenKind::Newline | TokenKind::Eof => break,
                _ => {}
            }
            self.bump();
        }
        match names.as_slice() {
            [n] => match n.as_str() {
                "int" => Some("int"),
                "int1" => Some("int1"),
                "float" => Some("float"),
                "str" => Some("str"),
                _ => None,
            },
            _ => None,
        }
    }

    fn parse_input_type(&mut self) -> InputType {
        let span = self.span();
        match self.peek().clone() {
            TokenKind::Name(n) => {
                self.bump();
                match n.as_str() {
                    "int" => InputType::Int,
                    "int1" => InputType::Int1,
                    "float" => InputType::Float,
                    "str" => InputType::Str,
                    _ => {
                        // Python の型注釈の書き方（`list[int]`）なら `[...]` まで読み、
                        // エラーを1つにして、input: の書き方をヒントで案内する。
                        let elem = self.skip_type_args();
                        let whole = span.to(self.prev_span());
                        let mut d = Diagnostic::error(msg::bad_input_type(&n), whole);
                        match n.as_str() {
                            "list" | "List" => {
                                d = d.help(msg::input_list_help(elem.unwrap_or("int")));
                            }
                            "tuple" | "Tuple" => d = d.help(msg::input_tuple_help()),
                            _ => {}
                        }
                        self.syntax_errors += 1;
                        self.diags.push(d);
                        InputType::Error
                    }
                }
            }
            TokenKind::Op(Op::LBracket) => {
                self.bump();
                let elem = self.parse_input_type();
                self.expect_op(Op::Semicolon);
                let len = self.parse_expr();
                self.expect_op(Op::RBracket);
                InputType::Array(Box::new(elem), Box::new(len))
            }
            TokenKind::Op(Op::LParen) => {
                self.bump();
                let mut items = Vec::new();
                while !self.at_op(Op::RParen)
                    && !matches!(self.peek(), TokenKind::Newline | TokenKind::Eof)
                {
                    items.push(self.parse_input_type());
                    if !self.eat_op(Op::Comma) {
                        break;
                    }
                }
                self.expect_op(Op::RParen);
                InputType::Tuple(items)
            }
            _ => {
                self.error_here(&msg::detail_no_type());
                InputType::Error
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::msg;
    use crate::source::SourceFile;
    use crate::syntax::ast::dump_module;
    use crate::syntax::parser::parse;

    /// モジュールを読み、dump と診断の文言の列を返す。
    fn md(src: &str) -> (String, Vec<String>) {
        let file = SourceFile::new("t.pto", src);
        let (m, ds) = parse(&file);
        (dump_module(&m), ds.into_iter().map(|d| d.message).collect())
    }

    fn syntax_msg(detail: &str) -> String {
        format!("書き方が正しくありません：{detail}")
    }

    #[test]
    fn assignments() {
        assert_eq!(md("a, b = b, a").0, "(assign (tuple a b) (tuple b a))");
        assert_eq!(md("a = b = 0").0, "(assign a b 0)");
        assert_eq!(
            md("x: int = 0\ny: list[int]").0,
            "(annassign x int 0)\n(annassign y list[int])"
        );
        assert_eq!(md("x //= 2").0, "(augassign // x 2)");
        assert_eq!(md("x = 1; y = 2").0, "(assign x 1)\n(assign y 2)");
    }

    #[test]
    fn unparenthesised_tuples() {
        assert_eq!(md("x = 1, 2").0, "(assign x (tuple 1 2))");
        assert_eq!(md("a, b").0, "(tuple a b)");
        assert_eq!(md("return a, b").0, "(return (tuple a b))");
        assert_eq!(
            md("for i, x in enumerate(a): pass").0,
            "(for (tuple i x) (call enumerate a) [(pass)])"
        );
        assert_eq!(md("[a, b] = c").0, "(assign (list a b) c)");
        assert_eq!(
            md("a[i], b.x = 1, 2").0,
            "(assign (tuple (index a i) (. b x)) (tuple 1 2))"
        );
        assert_eq!(md("x: tuple[int, str] = 1, 'a'").1, Vec::<String>::new());
    }

    #[test]
    fn augmented_operators() {
        let table = [
            ("+=", "+"),
            ("-=", "-"),
            ("*=", "*"),
            ("//=", "//"),
            ("%=", "%"),
            ("**=", "**"),
            ("<<=", "<<"),
            (">>=", ">>"),
            ("&=", "&"),
            ("|=", "|"),
            ("^=", "^"),
            ("/=", "/"),
        ];
        for (src, sym) in table {
            let (d, ds) = md(&format!("x {src} 1"));
            assert_eq!(d, format!("(augassign {sym} x 1)"), "{src}");
            assert!(ds.is_empty(), "{src}: {ds:?}");
        }
    }

    #[test]
    fn if_while_for() {
        assert_eq!(
            md("if a:\n  x = 1\nelif b:\n  x = 2\nelse:\n  x = 3\n").0,
            "(if a [(assign x 1)] elif b [(assign x 2)] else [(assign x 3)])"
        );
        assert_eq!(md("while a:\n  break\n").0, "(while a [(break)])");
        assert_eq!(md("for i in a:\n  continue\n").0, "(for i a [(continue)])");
        assert_eq!(
            md("if a: x = 1; y = 2\nz = 3").0,
            "(if a [(assign x 1) (assign y 2)])\n(assign z 3)"
        );
        assert_eq!(
            md("if a:\n  while b:\n    pass\n  x = 1\ny = 2\n").0,
            "(if a [(while b [(pass)]) (assign x 1)])\n(assign y 2)"
        );
        assert_eq!(
            md("def f():\n  if a:\n    for i in b:\n      pass\nx = 1\n").0,
            "(def f () [(if a [(for i b [(pass)])])])\n(assign x 1)"
        );
    }

    #[test]
    fn one_line_block_rejects_compound() {
        let (d, ds) = md("if a: if b: x\ny = 1\n");
        assert_eq!(d, "(if a [<error>])\n(assign y 1)");
        assert_eq!(ds.len(), 1);
        assert!(ds[0].starts_with("書き方が正しくありません："), "{ds:?}");
    }

    #[test]
    fn defs() {
        assert_eq!(
            md("def f(a, b: int = 1) -> int:\n  return a + b\n").0,
            "(def f (a b:int=1) -> int [(return (+ a b))])"
        );
        assert_eq!(
            md("@cache\ndef f(n):\n  return n\n").0,
            "(def @cache f (n) [(return n)])"
        );
        assert_eq!(md("def f(): return").0, "(def f () [(return)])");
        assert_eq!(md("def f() -> None: pass").0, "(def f () -> None [(pass)])");
        assert_eq!(
            md("def f(a=1, b: int,): pass").0,
            "(def f (a=1 b:int) [(pass)])"
        );
    }

    #[test]
    fn simple_statements() {
        assert_eq!(
            md("from collections import deque, Counter").0,
            "(import collections)"
        );
        assert_eq!(md("import sys").0, "(import sys)");
        assert_eq!(md("import a.b").0, "(import a.b)");
        assert_eq!(md("from a.b import c").0, "(import a.b)");
        assert_eq!(md("assert x > 0, \"m\"").0, "(assert (cmp x > 0) \"m\")");
        assert_eq!(md("assert x").0, "(assert x)");
        assert_eq!(md("global a, b").0, "(global a b)");
        assert_eq!(md("nonlocal a").0, "(nonlocal a)");
        assert_eq!(md("return").0, "(return)");
        assert_eq!(md("pass; break; continue").0, "(pass)\n(break)\n(continue)");
    }

    #[test]
    fn input_block() {
        assert_eq!(
            md("input:\n  n, m: int\n  a: [int; n]\n  e: [(int1, int1); m]\n  s: str\n").0,
            "(input (n m: int) (a: [int; n]) (e: [(int1, int1); m]) (s: str))"
        );
        assert_eq!(
            md("input:\n  n: long\n").1,
            vec!["input: に書ける型ではありません：long".to_string()]
        );
        assert_eq!(md("input: int = 3").0, "(annassign input int 3)");
        assert_eq!(md("input()").0, "(call input)");
    }

    /// Python の型注釈の書き方（`list[int]`）で書いたときは、エラーを1つだけ出して、
    /// input: の書き方をヒントで案内する。
    #[test]
    fn input_python_style_types() {
        let hints = |src: &str| {
            let file = SourceFile::new("t.pto", src);
            let (_, ds) = parse(&file);
            ds.into_iter()
                .map(|d| (d.message, d.help))
                .collect::<Vec<_>>()
        };
        let bad = |name: &str| msg::bad_input_type(name);
        let list_help = |elem: &str| {
            Some(format!(
                "配列は [{elem}; N] のように、要素の型と個数を書きます"
            ))
        };
        assert_eq!(
            hints("input:\n  n: int\n  a: list[int]\n"),
            vec![(bad("list"), list_help("int"))]
        );
        assert_eq!(
            hints("input:\n  s: list[str]\n"),
            vec![(bad("list"), list_help("str"))]
        );
        assert_eq!(
            hints("input:\n  g: list[list[int]]\n  a: list\n"),
            vec![
                (bad("list"), list_help("int")),
                (bad("list"), list_help("int"))
            ]
        );
        assert_eq!(
            hints("input: p: tuple[int, str]\n"),
            vec![(
                bad("tuple"),
                Some("タプルは (int, str) のように書きます".to_string())
            )]
        );
        assert_eq!(
            hints("input:\n  x: dict[int, int]\n"),
            vec![(bad("dict"), None)]
        );
    }

    #[test]
    fn input_one_line() {
        assert_eq!(md("input: s: str").0, "(input (s: str))");
        assert_eq!(md("input: n, m: int\n").0, "(input (n m: int))");
        assert_eq!(md("input: a: [int; 3]").0, "(input (a: [int; 3]))");
        assert_eq!(
            md("input: n: int\nprint(n)").0,
            "(input (n: int))\n(call print n)"
        );
        assert_eq!(
            md("input: x: int = 3").1,
            vec![syntax_msg(&crate::msg::detail_trailing())]
        );
        // `input` という名前の変数への注釈つき代入は、今までどおり
        assert_eq!(md("input: int = 3").0, "(annassign input int 3)");
    }

    #[test]
    fn skipped_statements() {
        assert_eq!(
            md("class A:\n  pass\nx = 1\n").0,
            "(class A [(pass)])\n(assign x 1)"
        );
        assert_eq!(
            md("@dataclass\nclass S:\n  a: int\n  b: int = 0\n").0,
            "(class @dataclass S [(annassign a int) (annassign b int 0)])"
        );
        assert_eq!(
            md("class A():\n  def f(self):\n    return 1\n").0,
            "(class A () [(def f (self) [(return 1)])])"
        );
        assert_eq!(md("class A(B, C): pass").0, "(class A (B C) [(pass)])");
        assert_eq!(
            md("class A(metaclass=M): pass").1,
            vec![msg::unsupported("継承")]
        );
        assert_eq!(
            md("class A[T]: pass").1,
            vec![msg::unsupported("型引数のある class")]
        );
        assert_eq!(
            md("@dataclass\nx = 1\n").1,
            vec![syntax_msg(&msg::detail_no_decorated_def())]
        );
        let (d, errs) = md("class A:\nx = 1\n");
        assert_eq!(errs.len(), 1, "{errs:?}"); // ブロックがない（def と同じ診断）
        assert!(d.ends_with("(assign x 1)"), "{d}");
        assert_eq!(
            md("try:\n  x = 1\nexcept E:\n  y = 2\nfinally:\n  z = 3\nw = 4\n"),
            (
                "<error>\n(assign w 4)".into(),
                vec!["try は使えません".into()]
            )
        );
        let (d, errs) = md("x = f\"{a\"\ny = 1");
        assert_eq!(errs, vec![msg::syntax(&msg::detail_fstring_brace())]);
        assert!(d.ends_with("(assign y 1)"), "{d}"); // 次の行は崩れない
        assert_eq!(md("del a[i], d[k]").0, "(del (index a i) (index d k))");
        assert_eq!(md("del x").0, "(del x)"); // 拒むのは型検査
        assert_eq!(
            md("with a as b:\n  pass\nx = 1").1,
            vec!["with は使えません".to_string()]
        );
        assert_eq!(md("raise E\nx = 1").0, "<error>\n(assign x 1)");
        assert_eq!(md("yield 1").1, vec!["yield は使えません".to_string()]);
        assert_eq!(
            md("async def f():\n  pass\nx = 1").0,
            "<error>\n(assign x 1)"
        );
        assert_eq!(
            md("while a:\n  pass\nelse:\n  x = 1\ny = 2\n"),
            (
                "(while a [(pass)])\n(assign y 2)".into(),
                vec!["while の else は使えません".into()]
            )
        );
        assert_eq!(
            md("for i in a:\n  pass\nelse:\n  x = 1\ny = 2\n"),
            (
                "(for i a [(pass)])\n(assign y 2)".into(),
                vec!["for の else は使えません".into()]
            )
        );
    }

    #[test]
    fn errors_recover_at_next_line() {
        assert_eq!(md("x = = 1\ny = 2\n").0, "<error>\n(assign y 2)");
        assert_eq!(
            md("if a:\nb\n").1,
            vec!["インデントされたブロックがありません".to_string()]
        );
        assert_eq!(md("if a:\nb\n").0, "(if a [])\nb");
        let (d, ds) = md("f() = 1\nx = 2");
        assert_eq!(d, "<error>\n(assign x 2)");
        assert_eq!(ds, vec![syntax_msg("代入できない式です")]);
        assert_eq!(md("1 += 2").1, vec![syntax_msg("代入できない式です")]);
        assert_eq!(md("a, b += 1").1, vec![syntax_msg("代入できない式です")]);
        let (d, ds) = md("x = (1,\n  2) 3\ny = 1");
        assert_eq!(d, "<error>\n(assign y 1)");
        assert_eq!(ds.len(), 1);
        let (d, ds) = md("if a b:\n  x = 1\ny = 2");
        assert_eq!(d, "<error>\n(assign y 2)");
        assert_eq!(ds.len(), 1, "{ds:?}");
    }

    #[test]
    fn habits_do_not_break_statements() {
        assert_eq!(
            md("x = lambda y: y\nprint(x)"),
            (
                "(assign x (lambda (y) y))\n(call print x)".into(),
                vec!["lambda は使えません".into()]
            )
        );
        assert_eq!(
            md("y = a if c else b"),
            (
                "(assign y (if c a else b))".into(),
                vec!["a if c else b の形は使えません".into()]
            )
        );
        let (d, ds) = md("if (a if c else b):\n  z = 1\n");
        assert_eq!(d, "(if (if c a else b) [(assign z 1)])");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("while (a if c else b):\n  z = 1\n");
        assert_eq!(d, "(while (if c a else b) [(assign z 1)])");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("for i in (a if c else b):\n  z = 1\n");
        assert_eq!(d, "(for i (if c a else b) [(assign z 1)])");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("def f(a=(x if c else y)):\n  z = 1\n");
        assert_eq!(d, "(def f (a=(if c x else y)) [(assign z 1)])");
        assert_eq!(ds.len(), 1, "{ds:?}");
    }

    #[test]
    fn one_diagnostic_per_failure() {
        let (d, ds) = md("if a: for i in b:\n  x\ny = 1\n");
        assert_eq!(d, "(if a [<error>])\n(assign y 1)");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("if a b:\n  x\nelse:\n  y\nz = 1\n");
        assert_eq!(d, "<error>\n(assign z 1)");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("if a:\n  x\nelif b c:\n  y\nelse:\n  w\nz = 1\n");
        assert_eq!(d, "<error>\n(assign z 1)");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("while a b:\n  x\nelse:\n  y\nz = 1\n");
        assert_eq!(d, "<error>\n(assign z 1)");
        assert_eq!(ds.len(), 1, "{ds:?}");
        let (d, ds) = md("for i in a b:\n  x\nelse:\n  y\nz = 1\n");
        assert_eq!(d, "<error>\n(assign z 1)");
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(md("if a: raise E\nz = 1").1.len(), 1);
        assert_eq!(md("if a: del x\nz = 1").0, "(if a [(del x)])\n(assign z 1)");
        assert_eq!(
            md("if a: raise E\nz = 1").0,
            "(if a [<error>])\n(assign z 1)"
        );
    }

    #[test]
    fn eof_in_unfinished_constructs() {
        assert_eq!(md("if a:\n  x").0, "(if a [x])");
        assert!(md("if a:\n  x").1.is_empty());
        assert_eq!(
            md("def f():").1,
            vec!["インデントされたブロックがありません".to_string()]
        );
        assert_eq!(md("@cache").1.len(), 1);
        assert_eq!(md("@").1.len(), 2);
        assert_eq!(md("@cache\nx = 1").1.len(), 1);
    }
}
