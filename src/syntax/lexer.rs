//! 字句解析。壊れた入力でも診断を出しながら、最後まで EOF で終わるトークン列を作る。

use unicode_normalization::UnicodeNormalization;

use crate::diag::Diagnostic;
use crate::msg;
use crate::source::{SourceFile, Span};
use crate::syntax::token::*;

pub fn lex(src: &SourceFile) -> (Vec<Token>, Vec<Diagnostic>) {
    let mut lx = Lexer {
        text: &src.text,
        i: 0,
        toks: Vec::new(),
        diags: Vec::new(),
        indents: vec![0],
        depth: 0,
        at_line_start: true,
        line_has_tokens: false,
    };
    lx.run();
    (lx.toks, lx.diags)
}

struct Lexer<'a> {
    text: &'a str,
    i: usize,
    toks: Vec<Token>,
    diags: Vec<Diagnostic>,
    indents: Vec<usize>,
    depth: usize,
    at_line_start: bool,
    line_has_tokens: bool,
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// f 文字列の `{ }` の、`:`・`!`・`}` より前の部分に式がないか（空か、空白と改行だけ）。
pub(crate) fn is_blank_field(text: &str) -> bool {
    text.trim().is_empty()
}

/// 名前として正しいか（1文字目は is_ident_start、残りは is_ident_continue）。
fn is_name(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(is_ident_start) && cs.all(is_ident_continue)
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.text[self.i..].chars().next()
    }

    fn peek_at(&self, off: usize) -> Option<char> {
        self.text.get(self.i + off..)?.chars().next()
    }

    fn byte(&self, off: usize) -> Option<u8> {
        self.text.as_bytes().get(self.i + off).copied()
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        self.toks.push(Token {
            kind,
            span: Span::new(start, end),
        });
        self.line_has_tokens = true;
    }

    fn error(&mut self, message: String, start: usize, end: usize) {
        self.diags
            .push(Diagnostic::error(message, Span::new(start, end)));
    }

    fn run(&mut self) {
        loop {
            if self.at_line_start && self.depth == 0 {
                match self.line_start() {
                    LineStart::Eof => break,
                    LineStart::Skipped => continue,
                    LineStart::Content => {}
                }
            }
            if !self.token() {
                break;
            }
        }
        let end = self.text.len();
        if self.line_has_tokens {
            self.toks.push(Token {
                kind: TokenKind::Newline,
                span: Span::new(end, end),
            });
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            self.toks.push(Token {
                kind: TokenKind::Dedent,
                span: Span::new(end, end),
            });
        }
        self.toks.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(end, end),
        });
    }

    /// 行頭のインデントを処理する。
    fn line_start(&mut self) -> LineStart {
        let start = self.i;
        let mut width = 0;
        let mut has_tab = false;
        while let Some(b) = self.byte(0) {
            match b {
                b' ' => width += 1,
                b'\t' => {
                    has_tab = true;
                    width += 1;
                }
                _ => break,
            }
            self.i += 1;
        }
        match self.byte(0) {
            None => return LineStart::Eof,
            Some(b'\n') => {
                self.i += 1;
                return LineStart::Skipped;
            }
            Some(b'#') => {
                while !matches!(self.byte(0), None | Some(b'\n')) {
                    self.i += 1;
                }
                return LineStart::Skipped;
            }
            _ => {}
        }
        if has_tab {
            self.error(msg::tab_indent(), start, self.i);
        }
        self.at_line_start = false;
        let span = Span::new(start, self.i);
        let top = *self.indents.last().unwrap();
        if width > top {
            self.indents.push(width);
            self.toks.push(Token {
                kind: TokenKind::Indent,
                span,
            });
        } else if width < top {
            while *self.indents.last().unwrap() > width {
                self.indents.pop();
                self.toks.push(Token {
                    kind: TokenKind::Dedent,
                    span,
                });
            }
            if *self.indents.last().unwrap() < width {
                // どの深さとも合わない。Indent と Dedent の数が合うよう、新しい深さとして開く。
                self.error(msg::bad_dedent(), start, self.i);
                self.indents.push(width);
                self.toks.push(Token {
                    kind: TokenKind::Indent,
                    span,
                });
            }
        }
        LineStart::Content
    }

    /// 1つ読む。入力が尽きたら false。
    fn token(&mut self) -> bool {
        while matches!(self.byte(0), Some(b' ' | b'\t')) {
            self.i += 1;
        }
        let Some(c) = self.peek() else { return false };
        let start = self.i;
        match c {
            '\n' => {
                self.i += 1;
                if self.depth == 0 {
                    if self.line_has_tokens {
                        self.toks.push(Token {
                            kind: TokenKind::Newline,
                            span: Span::new(start, self.i),
                        });
                    }
                    self.line_has_tokens = false;
                    self.at_line_start = true;
                }
            }
            '#' => {
                while !matches!(self.byte(0), None | Some(b'\n')) {
                    self.i += 1;
                }
            }
            '\\' if self.byte(1) == Some(b'\n') => self.i += 2,
            '0'..='9' => self.number(),
            '.' if matches!(self.byte(1), Some(b'0'..=b'9')) => self.number(),
            '\'' | '"' => self.string(start, false, false),
            c if is_ident_start(c) => self.name(),
            _ => self.operator(c),
        }
        true
    }

    fn name(&mut self) {
        let start = self.i;
        while self.peek().is_some_and(is_ident_continue) {
            self.i += self.peek().unwrap().len_utf8();
        }
        let word = &self.text[start..self.i];
        if matches!(self.byte(0), Some(b'\'' | b'"')) {
            let lower = word.to_ascii_lowercase();
            let (raw, fmt) = match lower.as_str() {
                "r" => (true, false),
                "f" => (false, true),
                "rf" | "fr" => (true, true),
                _ => (false, false),
            };
            if raw || fmt || lower == "u" {
                self.string(start, raw, fmt);
                return;
            }
            if matches!(lower.as_str(), "b" | "rb" | "br") {
                self.string(start, lower != "b", false);
                // bytes は扱わない。診断を1つだけ出し、空の文字列として構文解析を続ける。
                if let Some(Token {
                    kind: kind @ TokenKind::Str(_),
                    span,
                }) = self.toks.last_mut()
                {
                    *kind = TokenKind::Str(String::new());
                    let span = *span;
                    self.error(msg::unsupported("bytes"), span.start as usize, self.i);
                }
                return;
            }
        }
        // キーワードは書いたままの文字で見分ける（Python と同じく、全角の `ｉｆ` は名前）。
        let kind = match Keyword::from_name(word) {
            Some(k) => TokenKind::Kw(k),
            None => TokenKind::Name(self.normalize_name(start)),
        };
        self.push(kind, start, self.i);
    }

    /// start から今の位置までの名前を、Python と同じく NFKC で正規化する（全角の `ａｎｓ` は
    /// `ans` と同じ名前）。正規化した名前が名前として正しくなければ、その原因の文字に
    /// bad_char を出す。True・False・None になる名前（`Ｔｒｕｅ`）は、Python と同じくエラーにする。
    fn normalize_name(&mut self, start: usize) -> String {
        let word = &self.text[start..self.i];
        if word.is_ascii() {
            return word.to_string();
        }
        let name: String = word.nfkc().collect();
        if !is_name(&name) {
            // 1文字ずつ正規化して、名前を壊す最初の文字を探す。
            let (at, c) = word
                .char_indices()
                .find(|&(k, c)| {
                    let mut n = std::iter::once(c).nfkc();
                    let first = n.next().is_some_and(if k == 0 {
                        is_ident_start
                    } else {
                        is_ident_continue
                    });
                    !first || !n.all(is_ident_continue)
                })
                .unwrap_or_else(|| (0, word.chars().next().unwrap_or(' ')));
            let at = start + at;
            self.error(msg::bad_char(c), at, at + c.len_utf8());
        } else if matches!(name.as_str(), "True" | "False" | "None") {
            let d = Diagnostic::error(
                msg::constant_lookalike(word, &name),
                Span::new(start, self.i),
            )
            .help(msg::constant_lookalike_help(&name));
            self.diags.push(d);
        }
        name
    }

    fn number(&mut self) {
        let start = self.i;
        if self.byte(0) == Some(b'0') {
            let radix = match self.byte(1) {
                Some(b'x' | b'X') => 16,
                Some(b'o' | b'O') => 8,
                Some(b'b' | b'B') => 2,
                _ => 0,
            };
            // Python と同じく、接頭辞の直後に `_` を1つ置ける（`0x_ff`）。
            let skip = (self.byte(2) == Some(b'_')) as usize;
            if radix != 0 && self.peek_at(2 + skip).is_some_and(|c| c.is_digit(radix)) {
                self.i += 2;
                let ds = self.i;
                while self.peek().is_some_and(|c| c == '_' || c.is_digit(radix)) {
                    self.i += 1;
                }
                let digits: String = self.text[ds..self.i]
                    .chars()
                    .filter(|&c| c != '_')
                    .collect();
                let v = u128::from_str_radix(&digits, radix).unwrap_or(u128::MAX);
                self.push(TokenKind::Int(v), start, self.i);
                return;
            }
        }
        let digits = |lx: &mut Lexer| {
            while matches!(lx.byte(0), Some(b'0'..=b'9' | b'_')) {
                lx.i += 1;
            }
        };
        let mut is_float = false;
        digits(self);
        if self.byte(0) == Some(b'.') {
            is_float = true;
            self.i += 1;
            digits(self);
        }
        if matches!(self.byte(0), Some(b'e' | b'E')) {
            let sign = matches!(self.byte(1), Some(b'+' | b'-')) as usize;
            if matches!(self.byte(1 + sign), Some(b'0'..=b'9')) {
                is_float = true;
                self.i += 1 + sign;
                digits(self);
            }
        }
        let t: String = self.text[start..self.i]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        let kind = if is_float {
            TokenKind::Float(t.parse().unwrap_or(0.0))
        } else {
            TokenKind::Int(t.parse().unwrap_or(u128::MAX))
        };
        self.push(kind, start, self.i);
    }

    fn operator(&mut self, c: char) {
        use Op::*;
        let start = self.i;
        let rest = &self.text[start..];
        let table: &[(&str, Op)] = &[
            ("//=", DoubleSlashAssign),
            ("**=", DoubleStarAssign),
            ("<<=", LShiftAssign),
            (">>=", RShiftAssign),
            ("//", DoubleSlash),
            ("**", DoubleStar),
            ("<<", LShift),
            (">>", RShift),
            ("<=", Le),
            (">=", Ge),
            ("==", EqEq),
            ("!=", NotEq),
            ("+=", PlusAssign),
            ("-=", MinusAssign),
            ("*=", StarAssign),
            ("/=", SlashAssign),
            ("%=", PercentAssign),
            ("&=", AmpAssign),
            ("|=", PipeAssign),
            ("^=", CaretAssign),
            ("->", Arrow),
            ("=>", FatArrow),
            ("+", Plus),
            ("-", Minus),
            ("*", Star),
            ("/", Slash),
            ("%", Percent),
            ("&", Amp),
            ("|", Pipe),
            ("^", Caret),
            ("~", Tilde),
            ("<", Lt),
            (">", Gt),
            ("=", Assign),
            ("(", LParen),
            (")", RParen),
            ("[", LBracket),
            ("]", RBracket),
            ("{", LBrace),
            ("}", RBrace),
            (",", Comma),
            (":", Colon),
            (";", Semicolon),
            (".", Dot),
            ("@", At),
        ];
        for (s, op) in table {
            if rest.starts_with(s) {
                self.i += s.len();
                match op {
                    LParen | LBracket | LBrace => self.depth += 1,
                    RParen | RBracket | RBrace => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
                self.push(TokenKind::Op(*op), start, self.i);
                return;
            }
        }
        self.i += c.len_utf8();
        self.error(msg::bad_char(c), start, self.i);
        self.push(TokenKind::Error, start, self.i);
    }

    /// 文字列の先頭（接頭辞の後ろ、引用符の位置）から読む。`start` は接頭辞の先頭。
    fn string(&mut self, start: usize, raw: bool, fmt: bool) {
        let q = self.byte(0).unwrap();
        let triple = self.byte(1) == Some(q) && self.byte(2) == Some(q);
        self.i += if triple { 3 } else { 1 };
        let mut lit = String::new();
        let mut pieces: Vec<FStringPiece> = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return self.unterminated(start);
            };
            if c as u32 == q as u32
                && (!triple || (self.byte(1) == Some(q) && self.byte(2) == Some(q)))
            {
                self.i += if triple { 3 } else { 1 };
                break;
            }
            if c == '\n' && !triple {
                return self.unterminated(start);
            }
            if c == '\\' {
                // f 文字列では、`\` のあとの `{` は式の始まり、`}` は下の `}` と同じ（Python と同じ）。
                if fmt && matches!(self.byte(1), Some(b'{' | b'}')) {
                    lit.push('\\');
                    self.i += 1;
                    continue;
                }
                self.escape(raw, &mut lit);
                continue;
            }
            if fmt && c == '{' {
                if self.byte(1) == Some(b'{') {
                    lit.push('{');
                    self.i += 2;
                    continue;
                }
                if !lit.is_empty() {
                    pieces.push(FStringPiece::Lit(std::mem::take(&mut lit)));
                }
                let brace = self.i;
                match self.fstring_expr(q, triple) {
                    Some(p) => pieces.push(p),
                    None => {
                        // 閉じない { では、そこまでを f 文字列として、残りは普通に読む。
                        let detail = msg::detail_fstring_brace();
                        self.error(msg::syntax(&detail), brace, self.i);
                        break;
                    }
                }
                continue;
            }
            if fmt && c == '}' {
                if self.byte(1) == Some(b'}') {
                    lit.push('}');
                    self.i += 2;
                } else {
                    // 1つだけの `}`（Python では文法エラー）。字は捨てて、続けて読む。
                    let at = self.i;
                    self.i += 1;
                    let detail = msg::detail_fstring_lone_close();
                    self.error(msg::syntax(&detail), at, self.i);
                }
                continue;
            }
            lit.push(c);
            self.i += c.len_utf8();
        }
        let kind = if fmt {
            if !lit.is_empty() {
                pieces.push(FStringPiece::Lit(lit));
            }
            TokenKind::FString(pieces)
        } else {
            TokenKind::Str(lit)
        };
        self.push(kind, start, self.i);
    }

    fn unterminated(&mut self, start: usize) {
        self.error(msg::unterminated_string(), start, self.i);
        self.push(TokenKind::Error, start, self.i);
    }

    /// バックスラッシュの位置から1つ読む。Python と同じく、知らないエスケープ（`\d` など）は
    /// バックスラッシュごと残す。str はバイト列なので、`\u` などで作る ASCII 以外の文字は
    /// UTF-8 のバイトになる（リテラルに直接書いた文字と同じ）。
    fn escape(&mut self, raw: bool, out: &mut String) {
        let start = self.i;
        self.i += 1; // '\\'
        let Some(c) = self.peek() else {
            out.push('\\');
            return;
        };
        if raw {
            out.push('\\');
            out.push(c);
            self.i += c.len_utf8();
            return;
        }
        self.i += c.len_utf8();
        match c {
            '\\' | '\'' | '"' => out.push(c),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            '\n' => {}
            // 8進は3桁まで。\777（511）までなので、いつも文字になる。
            '0'..='7' => {
                let mut v = c as u32 - '0' as u32;
                for _ in 0..2 {
                    match self.peek().and_then(|d| d.to_digit(8)) {
                        Some(d) => {
                            v = v * 8 + d;
                            self.i += 1;
                        }
                        None => break,
                    }
                }
                out.push(char::from_u32(v).expect("8進の3桁は文字の範囲内"));
            }
            'x' | 'u' | 'U' => {
                let n = match c {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let digits = self.text[self.i..]
                    .bytes()
                    .take(n)
                    .take_while(u8::is_ascii_hexdigit)
                    .count();
                if digits < n {
                    self.i += digits;
                    let detail = msg::detail_short_escape(&format!("\\{c}"), n);
                    return self.error(msg::syntax(&detail), start, self.i);
                }
                let v = u32::from_str_radix(&self.text[self.i..self.i + n], 16)
                    .expect("16進の数字だけ");
                self.i += n;
                match char::from_u32(v) {
                    Some(ch) => out.push(ch),
                    None if (0xd800..=0xdfff).contains(&v) => {
                        self.error(msg::unsupported("代用対の文字"), start, self.i)
                    }
                    None => {
                        let detail = msg::detail_escape_range(&self.text[start..self.i]);
                        self.error(msg::syntax(&detail), start, self.i)
                    }
                }
            }
            // \N{名前} は Unicode の文字の名前の表が要るので、まだ扱わない。`}` まで読み飛ばす。
            'N' => {
                if self.peek() == Some('{') {
                    while let Some(d) = self.peek() {
                        if matches!(d, '\n' | '\'' | '"') {
                            break;
                        }
                        self.i += d.len_utf8();
                        if d == '}' {
                            break;
                        }
                    }
                }
                self.error(msg::unsupported("\\N{…} のエスケープ"), start, self.i);
            }
            _ => {
                out.push('\\');
                out.push(c);
            }
        }
    }

    /// `{` の位置から、対応する `}` の次まで読む。閉じなければ None で、f 文字列をそこで終える。
    /// 同じ引用符で f 文字列が終わるときはその引用符の次、行末（三重引用符では文字列の終わり）
    /// に来たときはその位置に `self.i` を置く。
    fn fstring_expr(&mut self, q: u8, triple: bool) -> Option<FStringPiece> {
        self.i += 1; // '{'
        let offset = self.i;
        let mut depth = 0usize;
        let mut colon: Option<usize> = None;
        let mut bang: Option<usize> = None;
        let mut spec_depth = 0usize;
        let mut spec_nested = false;
        loop {
            let c = self.peek()?;
            if c == '\n' && !triple {
                return None;
            }
            if c as u32 == q as u32 {
                if triple {
                    if self.byte(1) == Some(q) && self.byte(2) == Some(q) {
                        self.i += 3;
                        return None;
                    }
                } else if colon.is_some() {
                    self.i += 1;
                    return None;
                }
                if colon.is_none() {
                    // 式の中の引用符は、同じ行で閉じる文字列なら中身ごと読み飛ばす（`f"{d["k"]}"`）。
                    if self.skip_nested_string(q) {
                        continue;
                    }
                    if !triple {
                        self.i += 1;
                        return None;
                    }
                }
            } else if colon.is_none() && matches!(c, '\'' | '"') {
                if self.skip_nested_string(c as u8) {
                    continue;
                }
            } else if colon.is_none() {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' => depth = depth.saturating_sub(1),
                    '}' if depth == 0 => break,
                    '}' => depth -= 1,
                    ':' if depth == 0 => colon = Some(self.i),
                    '!' if depth == 0 && bang.is_none() && self.byte(1) != Some(b'=') => {
                        bang = Some(self.i);
                        let at = self.i;
                        // 式がなければ、下の「式がありません」だけを出す。
                        if !is_blank_field(&self.text[offset..at]) {
                            self.error(msg::unsupported("f 文字列の変換（!r など）"), at, at + 1);
                        }
                    }
                    _ => {}
                }
            } else {
                // 書式の部分。`(` は数えず、`{` は入れ子の書式として、数えて読み飛ばす。
                match c {
                    '{' => {
                        let stop = bang.or(colon).unwrap_or(self.i);
                        if !spec_nested && !is_blank_field(&self.text[offset..stop]) {
                            let at = self.i;
                            self.error(msg::unsupported("書式の中の {}"), at, at + 1);
                        }
                        spec_nested = true;
                        spec_depth += 1;
                    }
                    '}' if spec_depth > 0 => spec_depth -= 1,
                    '}' => break,
                    _ => {}
                }
            }
            self.i += c.len_utf8();
        }
        let end = self.i;
        self.i += 1; // '}'
        let stop = bang.or(colon).unwrap_or(end);
        let text = &self.text[offset..stop];
        if is_blank_field(text) {
            // `{}`・`{:>3}`・`{!r}`（Python では文法エラー）。印は `{` から、式の後に来た文字まで。
            // 構文解析は、この式を読まずに誤りの式にする。
            let detail = msg::detail_fstring_empty();
            self.error(msg::syntax(&detail), offset - 1, stop + 1);
        }
        let spec = colon.map(|k| {
            if spec_nested {
                String::new()
            } else {
                self.text[k + 1..end].to_string()
            }
        });
        Some(FStringPiece::Expr {
            text: text.to_string(),
            offset: offset as u32,
            spec,
        })
    }

    /// 引用符 `c` の位置から、同じ行で閉じる文字列なら、その次まで読み進めて true を返す。
    /// 閉じなければ位置を変えずに false。
    fn skip_nested_string(&mut self, c: u8) -> bool {
        let bytes = self.text.as_bytes();
        let mut j = self.i + 1;
        while let Some(&b) = bytes.get(j) {
            match b {
                b'\n' => return false,
                b'\\' => j += 2,
                b if b == c => {
                    self.i = j + 1;
                    return true;
                }
                _ => j += 1,
            }
        }
        false
    }
}

enum LineStart {
    Eof,
    Skipped,
    Content,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::msg;

    fn show(src: &str) -> String {
        let f = SourceFile::new("t.potto", src);
        let (toks, _) = lex(&f);
        toks.iter()
            .map(|t| t.kind.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn errs(src: &str) -> (Vec<String>, String) {
        let f = SourceFile::new("t.potto", src);
        let (toks, ds) = lex(&f);
        let last = toks.last().map(|t| t.kind.clone());
        assert_eq!(last, Some(TokenKind::Eof));
        (ds.into_iter().map(|d| d.message).collect(), show(src))
    }

    #[test]
    fn layout() {
        assert_eq!(
            show("if a:\n    b\nc\n"),
            "if $a : NL INDENT $b NL DEDENT $c NL EOF"
        );
        assert_eq!(show("f(1,\n  2)\n"), "$f ( 1 , 2 ) NL EOF");
        assert_eq!(show("x = 1 + \\\n  2\n"), "$x = 1 + 2 NL EOF");
        assert_eq!(show("a\n\n  # c\nb\n"), "$a NL $b NL EOF");
        assert_eq!(
            show("if a:\n  if b:\n    c"),
            "if $a : NL INDENT if $b : NL INDENT $c NL DEDENT DEDENT EOF"
        );
    }

    #[test]
    fn literals() {
        assert_eq!(
            show("1_000 0x1f 0b101 0o17 1.5 .5 1e9 2."),
            "1000 31 5 15 1.5 0.5 1000000000.0 2.0 NL EOF"
        );
        assert_eq!(
            show("'a' \"b\\n\" '''x\ny''' r\"\\d\""),
            "\"a\" \"b\\n\" \"x\\ny\" \"\\\\d\" NL EOF"
        );
        assert_eq!(
            show("a //= b ** -c => d -> e"),
            "$a //= $b ** - $c => $d -> $e NL EOF"
        );
        assert_eq!(
            show("f\"{a} x {b:.2f} {{}}\""),
            "fstr({a},\" x \",{b:.2f},\" {}\") NL EOF"
        );
        assert_eq!(show("変数 = 1"), "$変数 = 1 NL EOF");
        assert_eq!(
            show("99999999999999999999999999999999999999999"),
            format!("{} NL EOF", u128::MAX)
        );
        assert_eq!(show("'\\x41\\u3042\\0'"), "\"A\u{3042}\\0\" NL EOF");
    }

    /// 文字列リテラル1つを字句解析した値と診断。
    fn str_lit(src: &str) -> (String, Vec<String>) {
        let f = SourceFile::new("t.potto", src);
        let (toks, ds) = lex(&f);
        let TokenKind::Str(s) = &toks[0].kind else {
            panic!("文字列でない: {:?}", toks[0].kind)
        };
        (s.clone(), ds.into_iter().map(|d| d.message).collect())
    }

    #[test]
    fn escapes() {
        let ok = |src: &str, want: &str| assert_eq!(str_lit(src), (want.to_string(), vec![]));
        // 8進は1〜3桁。
        ok(r#""\101\102C""#, "ABC");
        ok(r#""\012""#, "\n");
        ok(r#""\0""#, "\0");
        ok(r#""\7\08""#, "\x07\x008");
        ok(r#""\1012""#, "A2");
        ok(r#""\60\061\0062""#, "01\x062");
        ok(r#""\777""#, "\u{1ff}");
        ok(r#""\a\b\f\v\t\r\n""#, "\x07\x08\x0c\x0b\t\r\n");
        ok(r#""\x41\u0042\U00000043""#, "ABC");
        ok(r#""\u3042\U0001F600""#, "\u{3042}\u{1f600}");
        // 知らないエスケープは、バックスラッシュごと残す。
        ok(r#""\d\w\8\9\ ""#, "\\d\\w\\8\\9\\ ");
        ok("\"a\\\nb\"", "ab");
        ok(r#"r"\101\n""#, "\\101\\n");
        ok(r#""\\\'\"""#, "\\'\"");

        let short = |esc: &str, n| msg::syntax(&msg::detail_short_escape(esc, n));
        assert_eq!(str_lit(r#""\x4""#).1, vec![short("\\x", 2)]);
        assert_eq!(str_lit(r#""\xg0""#).1, vec![short("\\x", 2)]);
        assert_eq!(str_lit(r#""\u12""#).1, vec![short("\\u", 4)]);
        assert_eq!(str_lit(r#""\U0001F60""#).1, vec![short("\\U", 8)]);
        assert_eq!(
            str_lit(r#""\U00110000""#).1,
            vec![msg::syntax(&msg::detail_escape_range("\\U00110000"))]
        );
        assert_eq!(
            str_lit(r#""\ud800""#).1,
            vec![msg::unsupported("代用対の文字")]
        );
        // \N{...} は1つの診断だけにし、{...} を式として読まない。
        let n = msg::unsupported("\\N{…} のエスケープ");
        assert_eq!(n, "\\N{…} のエスケープにはまだ対応していません");
        assert_eq!(
            str_lit(r#""a\N{BULLET}b""#),
            ("ab".to_string(), vec![n.clone()])
        );
        assert_eq!(str_lit(r#""\N""#).1, vec![n.clone()]);
        let f = SourceFile::new("t.potto", r#"f"\N{BULLET} {x}""#);
        let (toks, ds) = lex(&f);
        assert_eq!(ds.len(), 1);
        assert_eq!(toks[0].kind.to_string(), "fstr(\" \",{x})");
    }

    #[test]
    fn errors() {
        let (m, s) = errs("if a:\n\tb\n");
        assert_eq!(m, vec![msg::tab_indent()]);
        assert!(s.ends_with("EOF"));
        let (m, _) = errs("if a:\n    b\n  c\n");
        assert_eq!(m, vec![msg::bad_dedent()]);
        let (m, _) = errs("'abc\n");
        assert_eq!(m, vec![msg::unterminated_string()]);
        // f 文字列の { が閉じないときは、診断を1つ出し、次の行は普通に読む。
        let brace = msg::syntax(&msg::detail_fstring_brace());
        for src in [
            "x = f\"{a\"\ny = 1\n",
            "x = f\"{a\ny = 1\n",
            "x = f\"\"\"{a\"\"\"\ny = 1\n",
        ] {
            let (m, s) = errs(src);
            assert_eq!(m, vec![brace.clone()], "{src}");
            assert!(s.ends_with("NL $y = 1 NL EOF"), "{src}: {s}");
        }
        let (m, _) = errs("f\"{a");
        assert_eq!(m, vec![brace]);
        let (m, s) = errs("a $ b");
        assert_eq!(m, vec![msg::bad_char('$')]);
        assert_eq!(s, "$a ERR $b NL EOF");
    }

    #[test]
    fn fstring_lone_close() {
        // f 文字列の文字の部分の } は }} と書く（Python と同じ）。1つだけの } には診断を1つ出し、
        // 続けて読む。\ のあとの } も同じ（\{ と同じく、\ は文字のまま残る）。
        let lone = msg::syntax(&msg::detail_fstring_lone_close());
        for src in [
            "x = f\"a}b\"\ny = 1\n",
            "x = f\"{a}}\"\ny = 1\n",
            "x = f\"}\"\ny = 1\n",
            "x = f\"{{}\"\ny = 1\n",
            "x = f\"{a:}}\"\ny = 1\n",
            "x = f\"\\}\"\ny = 1\n",
            "x = rf\"\\}\"\ny = 1\n",
            "x = f\"\"\"a}\"\"\"\ny = 1\n",
        ] {
            let (m, s) = errs(src);
            assert_eq!(m, vec![lone.clone()], "{src}");
            assert!(s.ends_with("NL $y = 1 NL EOF"), "{src}: {s}");
        }
        let f = SourceFile::new("t.potto", "f\"ab}c\"");
        let (_, ds) = lex(&f);
        assert_eq!(f.slice(ds[0].primary_span()), "}");
        assert_eq!(ds[0].primary_span().start, 4);
        // }} は } の文字。
        assert_eq!(show("f\"a}}b{x}}}\""), "fstr(\"a}b\",{x},\"}\") NL EOF");
        assert_eq!(show("f\"\\}}\""), "fstr(\"\\\\}\") NL EOF");
        // f 文字列でなければ、} はそのまま。
        assert_eq!(errs("\"a}b\"").0, Vec::<String>::new());
    }

    #[test]
    fn fstring_empty_field() {
        // { } の中の、:・!・} より前に式がなければ、診断を1つ出す（Python と同じく文法エラー）。
        // 印は { からその文字まで。
        let empty = msg::syntax(&msg::detail_fstring_empty());
        for (src, at) in [
            ("f\"[{}]\"", "{}"),
            ("f\"{ }\"", "{ }"),
            ("f\"{:>3}\"", "{:"),
            ("f\"{:}\"", "{:"),
            ("f\"{!r}\"", "{!"),
            ("f\"{ !r:>3}\"", "{ !"),
            ("f\"\"\"{\n}\"\"\"", "{\n}"),
        ] {
            let f = SourceFile::new("t.potto", src);
            let (_, ds) = lex(&f);
            let m: Vec<_> = ds.iter().map(|d| d.message.clone()).collect();
            assert_eq!(m, vec![empty.clone()], "{src}");
            assert_eq!(f.slice(ds[0].primary_span()), at, "{src}");
        }
        // 閉じない { は、閉じていないことだけを出す。
        assert_eq!(
            errs("f\"{!r").0,
            vec![msg::syntax(&msg::detail_fstring_brace())]
        );
        // 式があれば、これまでどおり。
        assert_eq!(
            errs("f\"{x!r}\"").0,
            vec![msg::unsupported("f 文字列の変換（!r など）")]
        );
        assert_eq!(errs("f\"{ x }\"").0, Vec::<String>::new());
    }

    #[test]
    fn task1_leftovers() {
        // 引用符を \ で書いた文字列を、f 文字列の式の中に書ける（Python 3.12 から）。
        assert_eq!(show(r#"f"{d['a\'b']}""#), r#"fstr({d['a\'b']}) NL EOF"#);
        // 基数の接頭辞の後の _ は1つだけ。`0x__ff` は 255 と読まず、0 と名前に分かれる（構文解析が
        // 誤りにする。Python も文法エラー）。
        assert_eq!(show("0x__ff"), "0 $x__ff NL EOF");
        // 大文字の接頭辞の bytes も、診断は1つ。
        for src in ["B\"a\"", "Rb\"a\"", "bR\"a\"", "BR\"a\""] {
            assert_eq!(errs(src).0, vec![msg::unsupported("bytes")], "{src}");
        }
    }

    #[test]
    fn names_are_nfkc_normalized() {
        // Python と同じく、名前は NFKC で正規化する。位置は書いたままの文字を指す。
        let text = "ａｎｓ = ﬁ + ｘ１";
        let f = SourceFile::new("t.potto", text);
        let (toks, ds) = lex(&f);
        assert!(ds.is_empty());
        assert_eq!(toks[0].kind, TokenKind::Name("ans".to_string()));
        assert_eq!(f.slice(toks[0].span), "ａｎｓ");
        assert_eq!(f.slice(toks[2].span), "ﬁ");
        assert_eq!(show(text), "$ans = $fi + $x1 NL EOF");
        // キーワードは書いたままの文字で見分ける。全角の ｉｆ は if という名前（Python と同じ）。
        assert_eq!(show("ｉｆ x:"), "$if $x : NL EOF");
        assert_eq!(show("ｒ\"a\""), "$r \"a\" NL EOF");
        // True・False・None になる名前はエラー（Python も ValueError で止まる）。
        let (m, s) = errs("x = Ｔｒｕｅ or Ｎｏｎｅ\n");
        assert_eq!(
            m,
            vec![
                msg::constant_lookalike("Ｔｒｕｅ", "True"),
                msg::constant_lookalike("Ｎｏｎｅ", "None")
            ]
        );
        assert_eq!(s, "$x = $True or $None NL EOF");
        // 正規化すると名前として正しくなくなる文字（U+037A は空白と結合文字になる）。
        let (m, _) = errs("aͺ = 1\n");
        assert_eq!(m, vec![msg::bad_char('ͺ')]);
        let f = SourceFile::new("t.potto", "aͺ = 1\n");
        let (_, ds) = lex(&f);
        assert_eq!(f.slice(ds[0].primary_span()), "ͺ");
        // 名前の始めに来ない文字は、これまでどおり。
        let (m, _) = errs("①x = 1\n");
        assert_eq!(m, vec![msg::bad_char('①')]);
    }

    #[test]
    fn fstring_offset() {
        let text = "x = f\"ab {a} {b:>3}\"";
        let f = SourceFile::new("t.potto", text);
        let (toks, ds) = lex(&f);
        assert!(ds.is_empty());
        let TokenKind::FString(parts) = &toks[2].kind else {
            panic!()
        };
        let exprs: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                FStringPiece::Expr { text, offset, .. } => Some((text.clone(), *offset)),
                _ => None,
            })
            .collect();
        assert_eq!(exprs.len(), 2);
        for (t, o) in exprs {
            assert_eq!(&text[o as usize..o as usize + t.len()], t);
        }
        assert_eq!(exprs_first(text), text.find("{a}").unwrap() as u32 + 1);
    }

    fn exprs_first(text: &str) -> u32 {
        let f = SourceFile::new("t.potto", text);
        let (toks, _) = lex(&f);
        let TokenKind::FString(parts) = &toks[2].kind else {
            panic!()
        };
        parts
            .iter()
            .find_map(|p| match p {
                FStringPiece::Expr { offset, .. } => Some(*offset),
                _ => None,
            })
            .unwrap()
    }
}
