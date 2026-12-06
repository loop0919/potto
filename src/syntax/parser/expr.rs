//! 式の構文解析。優先順位の低い順に関数を並べる。

use super::Parser;
use crate::diag::Diagnostic;
use crate::msg;
use crate::source::{SourceFile, Span};
use crate::syntax::ast::*;
use crate::syntax::lexer::{is_blank_field, lex};
use crate::syntax::token::{FStringPiece, Keyword, Op, Token, TokenKind};

impl Parser {
    /// 式の全体。無名関数と if 式を含む。
    pub(crate) fn parse_expr(&mut self) -> Expr {
        if self.at_lambda_arrow() {
            return self.parse_arrow_lambda();
        }
        match self.peek() {
            TokenKind::Kw(Keyword::Lambda) => return self.parse_lambda_habit(),
            TokenKind::Kw(Keyword::If) => return self.parse_if_expr(),
            _ => {}
        }
        let e = self.parse_or();
        if self.at_kw(Keyword::If) {
            return self.parse_ternary_habit(e);
        }
        e
    }

    /// `名前 =>`、または対応する `)` の直後が `=>` の `(`。
    fn at_lambda_arrow(&self) -> bool {
        match self.peek() {
            TokenKind::Name(_) => self.peek_at(1) == &TokenKind::Op(Op::FatArrow),
            TokenKind::Op(Op::LParen) => {
                let mut depth = 0usize;
                let mut i = 0;
                loop {
                    match self.peek_at(i) {
                        TokenKind::Op(Op::LParen) => depth += 1,
                        TokenKind::Op(Op::RParen) => {
                            depth -= 1;
                            if depth == 0 {
                                return self.peek_at(i + 1) == &TokenKind::Op(Op::FatArrow);
                            }
                        }
                        TokenKind::Eof | TokenKind::Newline => return false,
                        _ => {}
                    }
                    i += 1;
                }
            }
            _ => false,
        }
    }

    fn parse_arrow_lambda(&mut self) -> Expr {
        let start = self.span();
        let mut params = Vec::new();
        if self.eat_op(Op::LParen) {
            while let TokenKind::Name(_) = self.peek() {
                params.push(self.take_ident());
                if !self.eat_op(Op::Comma) {
                    break;
                }
            }
            self.expect_op(Op::RParen);
        } else {
            params.push(self.take_ident());
        }
        self.expect_op(Op::FatArrow);
        let body = self.parse_expr();
        let span = start.to(body.span);
        self.mk(
            span,
            ExprKind::Lambda {
                params,
                body: Box::new(body),
            },
        )
    }

    fn take_ident(&mut self) -> Ident {
        let t = self.bump();
        let TokenKind::Name(n) = t.kind else {
            unreachable!("名前の確認のあとで呼ぶ")
        };
        self.ident(n, t.span)
    }

    /// `lambda x, y: e`。読んだうえで診断を出す。
    fn parse_lambda_habit(&mut self) -> Expr {
        let kw = self.bump().span;
        self.diags
            .push(Diagnostic::error(msg::lambda_habit(), kw).help(msg::lambda_habit_help()));
        let mut params = Vec::new();
        while let TokenKind::Name(_) = self.peek() {
            params.push(self.take_ident());
            if !self.eat_op(Op::Comma) {
                break;
            }
        }
        self.expect_op(Op::Colon);
        let body = self.parse_expr();
        let span = kw.to(body.span);
        self.mk(
            span,
            ExprKind::Lambda {
                params,
                body: Box::new(body),
            },
        )
    }

    /// `if c: a elif d: b else: e`。
    fn parse_if_expr(&mut self) -> Expr {
        let start = self.span();
        let mut branches = Vec::new();
        loop {
            self.bump(); // if か elif
            let cond = self.parse_expr();
            self.expect_op(Op::Colon);
            let value = self.parse_expr();
            branches.push((cond, value));
            if !self.at_kw(Keyword::Elif) {
                break;
            }
        }
        self.expect_kw(Keyword::Else);
        self.expect_op(Op::Colon);
        let orelse = self.parse_expr();
        let span = start.to(orelse.span);
        self.mk(
            span,
            ExprKind::IfExpr {
                branches,
                orelse: Box::new(orelse),
            },
        )
    }

    /// `a if c else b`。読んだうえで診断を出す。
    fn parse_ternary_habit(&mut self, value: Expr) -> Expr {
        self.bump(); // if
        let cond = self.parse_or();
        self.expect_kw(Keyword::Else);
        let orelse = self.parse_expr();
        let span = value.span.to(orelse.span);
        self.diags
            .push(Diagnostic::error(msg::ternary_habit(), span).help(msg::ternary_habit_help()));
        self.mk(
            span,
            ExprKind::IfExpr {
                branches: vec![(cond, value)],
                orelse: Box::new(orelse),
            },
        )
    }

    pub(crate) fn parse_or(&mut self) -> Expr {
        let mut left = self.parse_and();
        while self.eat_kw(Keyword::Or) {
            let right = self.parse_and();
            let span = left.span.to(right.span);
            left = self.mk(span, ExprKind::Or(Box::new(left), Box::new(right)));
        }
        left
    }

    fn parse_and(&mut self) -> Expr {
        let mut left = self.parse_not();
        while self.eat_kw(Keyword::And) {
            let right = self.parse_not();
            let span = left.span.to(right.span);
            left = self.mk(span, ExprKind::And(Box::new(left), Box::new(right)));
        }
        left
    }

    fn parse_not(&mut self) -> Expr {
        if self.at_kw(Keyword::Not) {
            let start = self.bump().span;
            let x = self.parse_not();
            let span = start.to(x.span);
            return self.mk(span, ExprKind::Unary(UnaryOp::Not, Box::new(x)));
        }
        self.parse_comparison()
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        let op = match self.peek() {
            TokenKind::Op(Op::Lt) => CmpOp::Lt,
            TokenKind::Op(Op::Gt) => CmpOp::Gt,
            TokenKind::Op(Op::Le) => CmpOp::Le,
            TokenKind::Op(Op::Ge) => CmpOp::Ge,
            TokenKind::Op(Op::EqEq) => CmpOp::Eq,
            TokenKind::Op(Op::NotEq) => CmpOp::Ne,
            TokenKind::Kw(Keyword::In) => CmpOp::In,
            TokenKind::Kw(Keyword::Not) if self.peek_at(1) == &TokenKind::Kw(Keyword::In) => {
                self.bump();
                CmpOp::NotIn
            }
            TokenKind::Kw(Keyword::Is) => {
                if self.peek_at(1) == &TokenKind::Kw(Keyword::Not) {
                    self.bump();
                    CmpOp::IsNot
                } else {
                    CmpOp::Is
                }
            }
            _ => return None,
        };
        self.bump();
        Some(op)
    }

    fn parse_comparison(&mut self) -> Expr {
        let first = self.parse_bitor();
        let mut rest = Vec::new();
        while let Some(op) = self.cmp_op() {
            rest.push((op, self.parse_bitor()));
        }
        match rest.last() {
            None => first,
            Some((_, last)) => {
                let span = first.span.to(last.span);
                self.mk(span, ExprKind::Compare(Box::new(first), rest))
            }
        }
    }

    fn binary_level(&mut self, ops: &[(Op, BinOp)], next: fn(&mut Parser) -> Expr) -> Expr {
        let mut left = next(self);
        loop {
            let Some(&(_, op)) = ops.iter().find(|(o, _)| self.at_op(*o)) else {
                return left;
            };
            self.bump();
            let right = next(self);
            let span = left.span.to(right.span);
            left = self.mk(span, ExprKind::Binary(op, Box::new(left), Box::new(right)));
        }
    }

    fn parse_bitor(&mut self) -> Expr {
        self.binary_level(&[(Op::Pipe, BinOp::BitOr)], Parser::parse_bitxor)
    }

    fn parse_bitxor(&mut self) -> Expr {
        self.binary_level(&[(Op::Caret, BinOp::BitXor)], Parser::parse_bitand)
    }

    fn parse_bitand(&mut self) -> Expr {
        self.binary_level(&[(Op::Amp, BinOp::BitAnd)], Parser::parse_shift)
    }

    fn parse_shift(&mut self) -> Expr {
        self.binary_level(
            &[(Op::LShift, BinOp::LShift), (Op::RShift, BinOp::RShift)],
            Parser::parse_arith,
        )
    }

    fn parse_arith(&mut self) -> Expr {
        self.binary_level(
            &[(Op::Plus, BinOp::Add), (Op::Minus, BinOp::Sub)],
            Parser::parse_term,
        )
    }

    fn parse_term(&mut self) -> Expr {
        self.binary_level(
            &[
                (Op::Star, BinOp::Mul),
                (Op::Slash, BinOp::Div),
                (Op::DoubleSlash, BinOp::FloorDiv),
                (Op::Percent, BinOp::Mod),
            ],
            Parser::parse_unary,
        )
    }

    fn parse_unary(&mut self) -> Expr {
        let op = match self.peek() {
            TokenKind::Op(Op::Minus) => UnaryOp::Neg,
            TokenKind::Op(Op::Plus) => UnaryOp::Pos,
            TokenKind::Op(Op::Tilde) => UnaryOp::Invert,
            _ => return self.parse_power(),
        };
        let start = self.bump().span;
        let x = self.parse_unary();
        let span = start.to(x.span);
        self.mk(span, ExprKind::Unary(op, Box::new(x)))
    }

    /// `**` は右結合で、右辺は単項を含む。
    fn parse_power(&mut self) -> Expr {
        let base = self.parse_postfix();
        if self.eat_op(Op::DoubleStar) {
            let exp = self.parse_unary();
            let span = base.span.to(exp.span);
            return self.mk(
                span,
                ExprKind::Binary(BinOp::Pow, Box::new(base), Box::new(exp)),
            );
        }
        base
    }

    fn parse_postfix(&mut self) -> Expr {
        let mut e = self.parse_atom();
        loop {
            match self.peek() {
                TokenKind::Op(Op::LParen) => {
                    self.bump();
                    let args = self.parse_args();
                    let close = self.span();
                    self.expect_op(Op::RParen);
                    let span = e.span.to(close);
                    e = self.mk(
                        span,
                        ExprKind::Call {
                            func: Box::new(e),
                            args,
                        },
                    );
                }
                TokenKind::Op(Op::LBracket) => {
                    self.bump();
                    let index = self.parse_subscript();
                    let close = self.span();
                    self.expect_op(Op::RBracket);
                    let span = e.span.to(close);
                    e = self.mk(span, ExprKind::Subscript(Box::new(e), Box::new(index)));
                }
                TokenKind::Op(Op::Dot) => {
                    self.bump();
                    if let TokenKind::Name(_) = self.peek() {
                        let name = self.take_ident();
                        let span = e.span.to(name.span);
                        e = self.mk(span, ExprKind::Attribute(Box::new(e), name));
                    } else {
                        self.error_here(&msg::detail_no_attr_name());
                        return e;
                    }
                }
                _ => return e,
            }
        }
    }

    /// 呼び出しの引数。括弧のないジェネレータ式（`sum(x for x in a)`）は、ただ1つの引数のときだけ
    /// 書ける（Python と同じく、後ろに `,` も置けない）。
    ///
    /// 名前つき引数の後の位置引数は、1つの呼び出しで最初の1つだけを誤りにする（Python と同じく
    /// 1つの誤り）。その引数が括弧のないジェネレータ式なら、ジェネレータ式の誤りだけを出す（Python と
    /// 同じ）。
    pub(super) fn parse_args(&mut self) -> Vec<Arg> {
        let mut args = Vec::new();
        let mut seen_keyword = false;
        let mut order_reported = false;
        while !self.at_op(Op::RParen) && !self.at_end_of_line() {
            let mut bare_genexp = None;
            let keyword = matches!(self.peek(), TokenKind::Name(_))
                && self.peek_at(1) == &TokenKind::Op(Op::Assign);
            let prefixed = matches!(self.peek(), TokenKind::Op(Op::Assign | Op::Star));
            let after_keyword =
                (!keyword && !prefixed && seen_keyword && !order_reported).then(|| self.span());
            let arg = if self.eat_op(Op::Assign) {
                Arg::Inclusive(self.parse_expr())
            } else if self.eat_op(Op::Star) {
                Arg::Star(self.parse_expr())
            } else if keyword {
                let name = self.take_ident();
                self.bump();
                seen_keyword = true;
                Arg::Keyword(name, self.parse_expr())
            } else {
                let e = self.parse_expr();
                if self.at_kw(Keyword::For) {
                    let gens = self.parse_comprehensions();
                    let span = e.span.to(self.prev_span());
                    bare_genexp = Some(span);
                    Arg::Positional(self.mk(
                        span,
                        ExprKind::GenExp {
                            elt: Box::new(e),
                            gens,
                        },
                    ))
                } else {
                    Arg::Positional(e)
                }
            };
            let alone = args.is_empty();
            args.push(arg);
            let comma = self.eat_op(Op::Comma);
            if let Some(span) = bare_genexp
                && (!alone || comma)
            {
                self.diag_at(msg::genexp_needs_parens(), span);
            } else if let Some(span) = after_keyword {
                self.diag_at(msg::syntax(&msg::detail_positional_after_keyword()), span);
            }
            order_reported |= after_keyword.is_some();
            if !comma {
                break;
            }
        }
        args
    }

    pub(crate) fn at_end_of_line(&self) -> bool {
        matches!(self.peek(), TokenKind::Newline | TokenKind::Eof)
    }

    /// `[` の中。添字か、`:` を含むスライス、`,` で並べたタプル。
    fn parse_subscript(&mut self) -> Expr {
        let start = self.span();
        let first = self.parse_index_item();
        if !self.at_op(Op::Comma) {
            return first;
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.at_op(Op::RBracket) {
                break;
            }
            items.push(self.parse_index_item());
        }
        let span = start.to(self.prev_span());
        self.mk(span, ExprKind::Tuple(items))
    }

    fn parse_index_item(&mut self) -> Expr {
        let start = self.span();
        let lo = if self.at_op(Op::Colon) {
            None
        } else {
            let e = self.parse_expr();
            if !self.at_op(Op::Colon) {
                return e;
            }
            Some(Box::new(e))
        };
        self.bump(); // :
        let hi = self.slice_part();
        let step = if self.eat_op(Op::Colon) {
            self.slice_part()
        } else {
            None
        };
        let span = start.to(self.prev_span());
        self.mk(span, ExprKind::Slice { lo, hi, step })
    }

    fn slice_part(&mut self) -> Option<Box<Expr>> {
        if matches!(
            self.peek(),
            TokenKind::Op(Op::Colon | Op::Comma | Op::RBracket)
        ) || self.at_end_of_line()
        {
            None
        } else {
            Some(Box::new(self.parse_expr()))
        }
    }

    /// 内包表記の `for` の対象。`in` を比較として読まないよう、比較より上の段で読む。
    pub(crate) fn parse_target_list(&mut self) -> Expr {
        let start = self.span();
        let first = self.parse_bitor();
        if !self.at_op(Op::Comma) {
            return first;
        }
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.at_kw(Keyword::In) || self.at_op(Op::Assign) {
                break;
            }
            items.push(self.parse_bitor());
        }
        let span = start.to(self.prev_span());
        self.mk(span, ExprKind::Tuple(items))
    }

    fn parse_comprehensions(&mut self) -> Vec<Comprehension> {
        let mut gens = Vec::new();
        while self.eat_kw(Keyword::For) {
            let target = self.parse_target_list();
            self.expect_kw(Keyword::In);
            let iter = self.parse_or();
            let mut ifs = Vec::new();
            while self.eat_kw(Keyword::If) {
                ifs.push(self.parse_or());
            }
            gens.push(Comprehension { target, iter, ifs });
        }
        gens
    }

    /// 集まりの要素。`*x` を含む。
    pub(crate) fn parse_item(&mut self) -> Expr {
        if self.at_op(Op::Star) {
            let start = self.bump().span;
            let x = self.parse_or();
            let span = start.to(x.span);
            return self.mk(span, ExprKind::Starred(Box::new(x)));
        }
        self.parse_expr()
    }

    /// 閉じ括弧の手前まで、`,` 区切りで要素を読む。
    fn parse_items_until(&mut self, first: Expr, close: Op) -> Vec<Expr> {
        let mut items = vec![first];
        while self.eat_op(Op::Comma) {
            if self.at_op(close) || self.at_end_of_line() {
                break;
            }
            items.push(self.parse_item());
        }
        items
    }

    fn parse_atom(&mut self) -> Expr {
        let span = self.span();
        match self.peek().clone() {
            TokenKind::Int(v) => {
                self.bump();
                self.mk(span, ExprKind::Int(v))
            }
            TokenKind::Float(v) => {
                self.bump();
                self.mk(span, ExprKind::Float(v))
            }
            TokenKind::Str(_) | TokenKind::FString(_) => self.parse_strings(),
            TokenKind::Name(n) => {
                self.bump();
                self.mk(span, ExprKind::Name(n))
            }
            TokenKind::Kw(Keyword::True) => {
                self.bump();
                self.mk(span, ExprKind::Bool(true))
            }
            TokenKind::Kw(Keyword::False) => {
                self.bump();
                self.mk(span, ExprKind::Bool(false))
            }
            TokenKind::Kw(Keyword::None) => {
                self.bump();
                self.mk(span, ExprKind::None)
            }
            TokenKind::Op(Op::LParen) => self.parse_paren(),
            TokenKind::Op(Op::LBracket) => self.parse_list(),
            TokenKind::Op(Op::LBrace) => self.parse_brace(),
            _ => {
                self.error_here(&msg::detail_no_expr());
                self.mk(
                    Span::new(span.start as usize, span.start as usize),
                    ExprKind::Error,
                )
            }
        }
    }

    fn parse_paren(&mut self) -> Expr {
        let open = self.bump().span;
        if self.at_op(Op::RParen) {
            let close = self.bump().span;
            return self.mk(open.to(close), ExprKind::Tuple(Vec::new()));
        }
        let first = self.parse_item();
        if self.at_kw(Keyword::For) {
            let gens = self.parse_comprehensions();
            let close = self.span();
            self.expect_op(Op::RParen);
            return self.mk(
                open.to(close),
                ExprKind::GenExp {
                    elt: Box::new(first),
                    gens,
                },
            );
        }
        if self.at_op(Op::Comma) {
            let items = self.parse_items_until(first, Op::RParen);
            let close = self.span();
            self.expect_op(Op::RParen);
            return self.mk(open.to(close), ExprKind::Tuple(items));
        }
        self.expect_op(Op::RParen);
        first
    }

    fn parse_list(&mut self) -> Expr {
        let open = self.bump().span;
        if self.at_op(Op::RBracket) {
            let close = self.bump().span;
            return self.mk(open.to(close), ExprKind::List(Vec::new()));
        }
        let first = self.parse_item();
        if self.at_kw(Keyword::For) {
            let gens = self.parse_comprehensions();
            let close = self.span();
            self.expect_op(Op::RBracket);
            return self.mk(
                open.to(close),
                ExprKind::ListComp {
                    elt: Box::new(first),
                    gens,
                },
            );
        }
        let items = self.parse_items_until(first, Op::RBracket);
        let close = self.span();
        self.expect_op(Op::RBracket);
        self.mk(open.to(close), ExprKind::List(items))
    }

    fn parse_brace(&mut self) -> Expr {
        let open = self.bump().span;
        if self.at_op(Op::RBrace) {
            let close = self.bump().span;
            return self.mk(open.to(close), ExprKind::Dict(Vec::new()));
        }
        let first = self.parse_item();
        if self.eat_op(Op::Colon) {
            let value = self.parse_expr();
            if self.at_kw(Keyword::For) {
                let gens = self.parse_comprehensions();
                let close = self.span();
                self.expect_op(Op::RBrace);
                return self.mk(
                    open.to(close),
                    ExprKind::DictComp {
                        key: Box::new(first),
                        value: Box::new(value),
                        gens,
                    },
                );
            }
            let mut pairs = vec![(first, value)];
            while self.eat_op(Op::Comma) {
                if self.at_op(Op::RBrace) || self.at_end_of_line() {
                    break;
                }
                let k = self.parse_expr();
                self.expect_op(Op::Colon);
                let v = self.parse_expr();
                pairs.push((k, v));
            }
            let close = self.span();
            self.expect_op(Op::RBrace);
            return self.mk(open.to(close), ExprKind::Dict(pairs));
        }
        if self.at_kw(Keyword::For) {
            let gens = self.parse_comprehensions();
            let close = self.span();
            self.expect_op(Op::RBrace);
            return self.mk(
                open.to(close),
                ExprKind::SetComp {
                    elt: Box::new(first),
                    gens,
                },
            );
        }
        let items = self.parse_items_until(first, Op::RBrace);
        let close = self.span();
        self.expect_op(Op::RBrace);
        self.mk(open.to(close), ExprKind::Set(items))
    }

    /// 並んだ文字列リテラルを1つにつなぐ。1つでも f 文字列があれば f 文字列になる。
    fn parse_strings(&mut self) -> Expr {
        let first = self.span();
        let mut last = first;
        let mut parts: Vec<FStringPart> = Vec::new();
        let mut is_fstring = false;
        loop {
            let new = match self.peek().clone() {
                TokenKind::Str(s) => vec![FStringPart::Lit(s)],
                TokenKind::FString(pieces) => {
                    is_fstring = true;
                    self.parse_fstring_pieces(&pieces)
                }
                _ => break,
            };
            last = self.span();
            self.bump();
            for p in new {
                match (parts.last_mut(), p) {
                    (_, FStringPart::Lit(s)) if s.is_empty() => {}
                    (Some(FStringPart::Lit(prev)), FStringPart::Lit(s)) => prev.push_str(&s),
                    (_, p) => parts.push(p),
                }
            }
        }
        let kind = if is_fstring {
            ExprKind::FString(parts)
        } else {
            let text = parts
                .into_iter()
                .map(|p| match p {
                    FStringPart::Lit(s) => s,
                    FStringPart::Expr { .. } => unreachable!("f 文字列でなければ式はない"),
                })
                .collect();
            ExprKind::Str(text)
        };
        self.mk(first.to(last), kind)
    }

    fn parse_fstring_pieces(&mut self, pieces: &[FStringPiece]) -> Vec<FStringPart> {
        pieces
            .iter()
            .map(|p| match p {
                FStringPiece::Lit(s) => FStringPart::Lit(s.clone()),
                FStringPiece::Expr { text, offset, spec } => FStringPart::Expr {
                    expr: self.parse_fstring_expr(text, *offset),
                    spec: spec.clone(),
                },
            })
            .collect()
    }

    /// f 文字列の `{}` の中を読む。位置はファイルの中を指すようにずらす。
    /// 前後の空白や改行を許すため、丸括弧で包んで字句解析する（位置は1つ戻す）。
    /// 式がなければ（`{}`、`{:>3}`）、包むと空のタプルになるので読まずに誤りの式にする。診断は
    /// 字句解析が出した。
    fn parse_fstring_expr(&mut self, text: &str, offset: u32) -> Expr {
        if is_blank_field(text) {
            return self.mk(Span::new(offset as usize, offset as usize), ExprKind::Error);
        }
        let wrapped = SourceFile::new("", &format!("({text})"));
        let (mut toks, mut diags) = lex(&wrapped);
        let shift = offset as i64 - 1;
        for t in &mut toks {
            shift_token(t, shift);
        }
        for d in &mut diags {
            for l in &mut d.labels {
                l.span = shift_span(l.span, shift);
            }
        }
        self.diags.append(&mut diags);
        let saved_toks = std::mem::replace(&mut self.toks, toks);
        let saved_pos = std::mem::replace(&mut self.pos, 0);
        let e = self.parse_expr();
        if !self.at_end_of_line() {
            self.error_here(&msg::detail_trailing());
        }
        self.toks = saved_toks;
        self.pos = saved_pos;
        e
    }
}

fn shift_span(s: Span, by: i64) -> Span {
    Span {
        start: (s.start as i64 + by).max(0) as u32,
        end: (s.end as i64 + by).max(0) as u32,
    }
}

fn shift_token(t: &mut Token, by: i64) {
    t.span = shift_span(t.span, by);
    if let TokenKind::FString(pieces) = &mut t.kind {
        for p in pieces {
            if let FStringPiece::Expr { offset, .. } = p {
                *offset = (*offset as i64 + by).max(0) as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::msg;
    use crate::source::SourceFile;
    use crate::syntax::ast::*;
    use crate::syntax::parser::parse;

    /// 1文だけのモジュールを読み、dump と診断の文言の列を返す。
    fn ex(src: &str) -> (String, Vec<String>) {
        let file = SourceFile::new("t.pto", &format!("{src}\n"));
        let (m, ds) = parse(&file);
        assert_eq!(m.body.len(), 1, "{src}");
        let StmtKind::Expr(e) = &m.body[0].kind else {
            panic!("not an expression statement: {src}");
        };
        (dump_expr(e), ds.into_iter().map(|d| d.message).collect())
    }

    #[test]
    fn carry_overs() {
        assert_eq!(ex(r#""a" "b""#).0, r#""ab""#);
        assert_eq!(ex(r#""a" f"{x}" 'c'"#).0, r#"(fstr "a" x "c")"#);
        assert_eq!(ex(r#"u"a""#).0, r#""a""#);
        assert_eq!(ex(r#"b"a""#).1, vec![msg::unsupported("bytes")]);
        assert_eq!(ex(r#"rb"a""#).1, vec![msg::unsupported("bytes")]);
        assert_eq!(ex("0x_ff").0, "255");
        assert_eq!(ex("0o_17").0, "15");
        assert_eq!(ex("0b_1").0, "1");
        assert_eq!(
            ex("f(k=1, 2)").1,
            vec![msg::syntax(&msg::detail_positional_after_keyword())]
        );
        assert!(ex("f(k=1, *a)").1.is_empty()); // Python でも書ける
        assert_eq!(ex(r#"f"{d["k"]}""#).0, r#"(fstr (index d "k"))"#); // Python 3.12 からの書き方
        assert_eq!(ex(r#"f"{x:(}""#).0, r#"(fstr (fmt x "("))"#);
        assert_eq!(ex(r#"f"\{x}""#).0, r#"(fstr "\\" x)"#); // Python と同じく \ のあとの { は式の始まり
        assert_eq!(
            ex(r#"f"{x!r}""#).1,
            vec![msg::unsupported("f 文字列の変換（!r など）")]
        );
        assert_eq!(
            ex(r#"f"{x:{w}}""#).1,
            vec![msg::unsupported("書式の中の {}")]
        );
        assert!(ex(r#"f"{a != b}""#).1.is_empty());
        // 大文字の接頭辞の bytes と、bytes とほかの文字列の並置も、診断は1つ（Python は並置も誤り）。
        for src in [r#"B"a""#, r#"Rb"a""#, r#"bR"a""#, r#"BR"a""#, r#"b"a" "c""#] {
            assert_eq!(ex(src).1, vec![msg::unsupported("bytes")], "{src}");
        }
        // 基数の接頭辞の後の _ は1つだけ（Python と同じく、`0x__ff` は誤り）。
        assert_eq!(ex("0x__ff").1.len(), 1);
    }

    #[test]
    fn fstring_empty_field() {
        // { } の中に式がなければ、字句解析の診断1つだけ。( ) で包んで空のタプルとは読まない。
        let empty = msg::syntax(&msg::detail_fstring_empty());
        for src in [r#"f"[{}]""#, r#"f"{ }""#, r#"f"{:>3}""#, r#"f"{!r}""#] {
            let (dump, ds) = ex(src);
            assert_eq!(ds, vec![empty.clone()], "{src}");
            assert!(!dump.contains("tuple"), "{src}: {dump}");
        }
        assert_eq!(ex(r#"f"[{}]""#).0, r#"(fstr "[" <error> "]")"#);
    }

    #[test]
    fn positional_after_keyword_once() {
        // 名前つき引数の後の位置引数は、1つの呼び出しで1回だけ出す（Python と同じく最初の1つ）。
        let order = msg::syntax(&msg::detail_positional_after_keyword());
        assert_eq!(ex("f(k=1, 2, 3)").1, vec![order.clone()]);
        assert_eq!(ex("f(k=1, *a, 2, 3)").1, vec![order.clone()]);
        // 呼び出しごとには出す。
        assert_eq!(ex("f(k=1, 2) + g(k=1, 2)").1, vec![order.clone(), order]);
        // 括弧のないジェネレータ式なら、そちらだけ（Python と同じ）。
        assert_eq!(
            ex("sum(key=1, x for x in a)").1,
            vec![msg::genexp_needs_parens()]
        );
    }

    #[test]
    fn precedence() {
        assert_eq!(ex("1 + 2 * 3").0, "(+ 1 (* 2 3))");
        assert_eq!(ex("-2 ** 2").0, "(neg (** 2 2))");
        assert_eq!(ex("2 ** -1").0, "(** 2 (neg 1))");
        assert_eq!(ex("2 ** 3 ** 2").0, "(** 2 (** 3 2))");
        assert_eq!(ex("a < b <= c").0, "(cmp a < b <= c)");
        assert_eq!(ex("not a == b").0, "(not (cmp a == b))");
        assert_eq!(ex("a and b or c").0, "(or (and a b) c)");
        assert_eq!(
            ex("x in s and y not in t").0,
            "(and (cmp x in s) (cmp y not-in t))"
        );
        assert_eq!(ex("a | b ^ c & d << 1").0, "(| a (^ b (& c (<< d 1))))");
        assert_eq!(ex("a is not None").0, "(cmp a is-not None)");
        assert_eq!(ex("~a // b % c").0, "(% (// (inv a) b) c)");
        assert_eq!(ex("a - b - c").0, "(- (- a b) c)");
    }

    #[test]
    fn postfix_and_calls() {
        assert_eq!(ex("f(1, k=2, *a)").0, "(call f 1 (kw k 2) (star a))");
        assert_eq!(
            ex("range(=n, =1, -1)").0,
            "(call range (incl n) (incl 1) (neg 1))"
        );
        assert_eq!(ex("a.b(c)[d]").0, "(index (call (. a b) c) d)");
        assert_eq!(ex("a[::-1]").0, "(index a (slice _ _ (neg 1)))");
        assert_eq!(ex("a[1:n]").0, "(index a (slice 1 n _))");
        assert_eq!(ex("a[i, j]").0, "(index a (tuple i j))");
    }

    #[test]
    fn collections() {
        assert_eq!(ex("(1,)").0, "(tuple 1)");
        assert_eq!(ex("()").0, "(tuple)");
        assert_eq!(ex("{}").0, "(dict)");
        assert_eq!(ex("(1)").0, "1");
        assert_eq!(ex("[1, 2]").0, "(list 1 2)");
        assert_eq!(ex("{1, 2}").0, "(set 1 2)");
        assert_eq!(ex("{1: 2, 3: 4}").0, "(dict (1 2) (3 4))");
        assert_eq!(ex("[*a, 1]").0, "(list (starred a) 1)");
    }

    #[test]
    fn comprehensions() {
        assert_eq!(
            ex("[x * 2 for x in a if x > 0]").0,
            "(listcomp (* x 2) (for x a (if (cmp x > 0))))"
        );
        assert_eq!(ex("sum(x for x in a)").0, "(call sum (genexp x (for x a)))");
        assert_eq!(
            ex("{k: v for k, v in d}").0,
            "(dictcomp (k v) (for (tuple k v) d))"
        );
        assert_eq!(ex("{x for x in a}").0, "(setcomp x (for x a))");
        assert_eq!(
            ex("[x for x in a for y in b]").0,
            "(listcomp x (for x a) (for y b))"
        );
        // 括弧のないジェネレータ式は、ただ1つの引数のときだけ書ける（Python と同じ）。
        for src in [
            "sorted(x for x in a, reverse=True)",
            "f(1, x for x in a)",
            "sum(x for x in a,)",
        ] {
            assert_eq!(ex(src).1, vec![msg::genexp_needs_parens()], "{src}");
        }
        for src in [
            "sorted((x for x in a), reverse=True)",
            "f(1, (x for x in a))",
            "sum(x for x in a)",
        ] {
            assert!(ex(src).1.is_empty(), "{src}");
        }
    }

    #[test]
    fn lambda_and_if_expr() {
        assert_eq!(ex("(a, b) => a + b").0, "(lambda (a b) (+ a b))");
        assert_eq!(ex("x => x * 2").0, "(lambda (x) (* x 2))");
        assert_eq!(ex("() => 1").0, "(lambda () 1)");
        assert_eq!(
            ex("f(if c: 1 elif d: 2 else: 3)").0,
            "(call f (if c 1 elif d 2 else 3))"
        );
    }

    #[test]
    fn fstring() {
        assert_eq!(
            ex("f\"{a} x {b:.2f}\"").0,
            "(fstr a \" x \" (fmt b \".2f\"))"
        );
    }

    #[test]
    fn fstring_spans_point_into_file() {
        let file = SourceFile::new("t.pto", "0\nf\"ab {  foo + 1 } z\"\n");
        let (m, ds) = parse(&file);
        assert!(ds.is_empty(), "{ds:?}");
        let StmtKind::Expr(e) = &m.body[1].kind else {
            panic!()
        };
        let ExprKind::FString(parts) = &e.kind else {
            panic!()
        };
        let FStringPart::Expr { expr, .. } = &parts[1] else {
            panic!()
        };
        assert_eq!(file.slice(expr.span), "foo + 1");
        let ExprKind::Binary(_, a, _) = &expr.kind else {
            panic!()
        };
        assert_eq!(file.slice(a.span), "foo");
    }

    #[test]
    fn habits() {
        assert_eq!(
            ex("lambda x: x + 1"),
            (
                "(lambda (x) (+ x 1))".into(),
                vec!["lambda は使えません".into()]
            )
        );
        assert_eq!(
            ex("a if c else b"),
            (
                "(if c a else b)".into(),
                vec!["a if c else b の形は使えません".into()]
            )
        );
    }

    #[test]
    fn errors() {
        let (d, ds) = ex("1 +");
        assert_eq!(d, "(+ 1 <error>)");
        assert_eq!(ds.len(), 1);
        assert!(ds[0].starts_with("書き方が正しくありません："));
    }

    #[test]
    fn ids_start_at_zero_and_are_unique() {
        let file = SourceFile::new("t.pto", "a + b\n");
        let (m, _) = parse(&file);
        let StmtKind::Expr(e) = &m.body[0].kind else {
            panic!()
        };
        let ExprKind::Binary(_, a, b) = &e.kind else {
            panic!()
        };
        let mut ids = vec![e.id.0, a.id.0, b.id.0];
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], 0);
    }
}
